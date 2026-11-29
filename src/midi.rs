use midir::{MidiInput, MidiInputConnection, MidiInputPort};
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub enum Event {
    Note(usize, usize, u8),
    Bend(i16),
    Mod(u8),
    Clear(usize),
    ResetWheels,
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
    receiver: Receiver<Event>,
    channels: [[u8; 128]; 16],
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

    pub fn connect(input: MidiInput, port: &MidiInputPort) -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel();
        let connection = input
            .connect(
                port,
                "Performance keyboard",
                move |_, bytes, _| {
                    if let Some(event) = decode(bytes) {
                        let _ = sender.send(event);
                    }
                },
                (),
            )
            .map_err(|error| error.to_string())?;
        Ok(Self {
            _connection: connection,
            receiver,
            channels: [[0; 128]; 16],
        })
    }

    pub fn read(&mut self, notes: &mut [u8; 128], bend: &mut i16, modulation: &mut u8) -> bool {
        let mut changed = false;
        let mut notes_changed = false;
        for _ in 0..512 {
            match self.receiver.try_recv() {
                Ok(Event::Note(channel, note, velocity)) => {
                    self.channels[channel][note] = velocity;
                    notes_changed = true;
                }
                Ok(Event::Clear(channel)) => {
                    self.channels[channel] = [0; 128];
                    notes_changed = true;
                }
                Ok(Event::Bend(value)) => {
                    *bend = value;
                    changed = true;
                }
                Ok(Event::Mod(value)) => {
                    *modulation = value;
                    changed = true;
                }
                Ok(Event::ResetWheels) => {
                    *bend = 0;
                    *modulation = 0;
                    changed = true;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if notes_changed {
            *notes = std::array::from_fn(|note| {
                self.channels
                    .iter()
                    .map(|channel| channel[note])
                    .max()
                    .unwrap_or(0)
            });
        }
        changed || notes_changed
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
