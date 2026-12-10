use midir::{MidiInput, MidiInputConnection, MidiInputPort};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    Arc,
};
use std::time::Instant;

#[derive(Clone, Copy)]
pub enum Event {
    Note(usize, usize, u8),
    Bend(i16),
    Mod(u8),
    Clear(usize),
    ResetWheels,
}

#[derive(Clone, Copy)]
pub struct Timed {
    pub generation: u64,
    pub at: Instant,
    pub event: Event,
}

pub struct Keys {
    channels: [[u8; 128]; 16],
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            channels: [[0; 128]; 16],
        }
    }
}

impl Keys {
    pub fn apply(
        &mut self,
        event: Event,
        notes: &mut [u8; 128],
        bend: &mut i16,
        modulation: &mut u8,
    ) {
        match event {
            Event::Note(channel, note, velocity) => {
                self.channels[channel][note] = velocity;
                notes[note] = self
                    .channels
                    .iter()
                    .map(|keys| keys[note])
                    .max()
                    .unwrap_or(0);
            }
            Event::Clear(channel) => {
                self.channels[channel] = [0; 128];
                for (note, velocity) in notes.iter_mut().enumerate() {
                    *velocity = self
                        .channels
                        .iter()
                        .map(|keys| keys[note])
                        .max()
                        .unwrap_or(0);
                }
            }
            Event::Bend(value) => *bend = value,
            Event::Mod(value) => *modulation = value,
            Event::ResetWheels => {
                *bend = 0;
                *modulation = 0;
            }
        }
    }
}

fn decode(bytes: &[u8]) -> Option<Event> {
    let &[status, a, b, ..] = bytes else {
        return None;
    };
    if a > 127 || b > 127 {
        return None;
    }
    let channel = usize::from(status & 15);
    Some(match status & 0xf0 {
        0x80 => Event::Note(channel, a as usize, 0),
        0x90 => Event::Note(channel, a as usize, b),
        0xe0 => Event::Bend((i16::from(b) << 7 | i16::from(a)) - 8192),
        0xb0 => match a {
            1 => Event::Mod(b),
            120 | 123 => Event::Clear(channel),
            121 => Event::ResetWheels,
            _ => return None,
        },
        _ => return None,
    })
}

pub struct Input {
    _connection: MidiInputConnection<()>,
    receiver: Receiver<Timed>,
    keys: Keys,
    overflowed: Arc<AtomicBool>,
}

impl Input {
    pub fn ports() -> Result<(MidiInput, Vec<(MidiInputPort, String)>), String> {
        let input = MidiInput::new("lite-enable-live").map_err(|e| e.to_string())?;
        let ports = input
            .ports()
            .into_iter()
            .filter_map(|port| input.port_name(&port).ok().map(|name| (port, name)))
            .collect();
        Ok((input, ports))
    }

    pub fn connect(
        input: MidiInput,
        port: &MidiInputPort,
        generation: u64,
        audio: SyncSender<Timed>,
    ) -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel(1024);
        let overflowed = Arc::new(AtomicBool::new(false));
        let callback_overflow = overflowed.clone();
        let connection = input
            .connect(
                port,
                "Performance keyboard",
                move |_, bytes, _| {
                    if let Some(event) = decode(bytes) {
                        let timed = Timed {
                            generation,
                            at: Instant::now(),
                            event,
                        };
                        // Both consumers are bounded. On a lost event, release the port
                        // instead of keeping a note whose release might have been dropped.
                        let monitor_result = sender.try_send(timed);
                        let audio_result = audio.try_send(timed);
                        if matches!(monitor_result, Err(TrySendError::Full(_)))
                            || matches!(audio_result, Err(TrySendError::Full(_)))
                        {
                            callback_overflow.store(true, Ordering::Release);
                        }
                    }
                },
                (),
            )
            .map_err(|error| error.to_string())?;
        Ok(Self {
            _connection: connection,
            receiver,
            keys: Keys::default(),
            overflowed,
        })
    }

    pub fn read(
        &mut self,
        notes: &mut [u8; 128],
        bend: &mut i16,
        modulation: &mut u8,
        mut observe: impl FnMut(Instant, &[u8; 128]),
    ) -> Result<bool, &'static str> {
        if self.overflowed.load(Ordering::Acquire) {
            return Err("MIDI input overflow · reconnect the controller");
        }
        let mut changed = false;
        for _ in 0..512 {
            match self.receiver.try_recv() {
                Ok(timed) => {
                    self.keys.apply(timed.event, notes, bend, modulation);
                    observe(timed.at, notes);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Err("MIDI connection ended"),
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decodes_keyboard_and_wheel_messages() {
        assert!(matches!(
            decode(&[0x92, 60, 110]),
            Some(Event::Note(2, 60, 110))
        ));
        assert!(matches!(
            decode(&[0x92, 60, 0]),
            Some(Event::Note(2, 60, 0))
        ));
        assert!(matches!(
            decode(&[0x84, 60, 64]),
            Some(Event::Note(4, 60, 0))
        ));
        assert!(matches!(decode(&[0xe0, 0, 64]), Some(Event::Bend(0))));
        assert!(matches!(decode(&[0xe2, 127, 127]), Some(Event::Bend(8191))));
        assert!(matches!(decode(&[0xb1, 1, 127]), Some(Event::Mod(127))));
        assert!(matches!(decode(&[0xb1, 123, 0]), Some(Event::Clear(1))));
        assert!(decode(&[0x90, 60]).is_none());
        assert!(decode(&[0x90, 255, 64]).is_none());
    }
}
