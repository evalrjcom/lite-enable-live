use crate::engine::{ArrangementBar, Engine, Playback, MAX_BARS};
use crate::midi::{self, Timed};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, Sample as _, SizedSample,
};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    mpsc::{self, Receiver, SyncSender},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

pub struct Monitor {
    pub step: AtomicUsize,
    pub scenes: AtomicUsize,
    pub failed: AtomicBool,
    pub clip_steps: AtomicUsize,
    pub chord: [AtomicU64; 2],
    pub jam_count: AtomicUsize,
    pub jam_finished: AtomicU64,
    jam: [AtomicU32; MAX_BARS],
    pub peak: [[AtomicU32; 2]; 6],
    pub rms: [[AtomicU32; 2]; 6],
    pub midi_tx: SyncSender<Timed>,
    midi_rx: Mutex<Option<Receiver<Timed>>>,
}

impl Default for Monitor {
    fn default() -> Self {
        let (midi_tx, midi_rx) = mpsc::sync_channel(1024);
        Self {
            step: 0.into(),
            scenes: 0.into(),
            failed: false.into(),
            clip_steps: 0.into(),
            chord: Default::default(),
            jam_count: 0.into(),
            jam_finished: 0.into(),
            jam: Default::default(),
            peak: Default::default(),
            rms: Default::default(),
            midi_tx,
            midi_rx: Mutex::new(Some(midi_rx)),
        }
    }
}

impl Monitor {
    pub fn jam_bar(&self, index: usize) -> ArrangementBar {
        self.jam[index].load(Ordering::Relaxed).to_le_bytes()
    }
}

pub fn start(rx: Receiver<Playback>, monitor: Arc<Monitor>) -> Result<cpal::Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("No output device")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    if config.channels == 0 || config.sample_rate.0 == 0 {
        return Err("Invalid audio output configuration".into());
    }
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => stream::<f32>(&device, &config, rx, monitor),
        cpal::SampleFormat::F64 => stream::<f64>(&device, &config, rx, monitor),
        cpal::SampleFormat::I8 => stream::<i8>(&device, &config, rx, monitor),
        cpal::SampleFormat::I16 => stream::<i16>(&device, &config, rx, monitor),
        cpal::SampleFormat::I32 => stream::<i32>(&device, &config, rx, monitor),
        cpal::SampleFormat::I64 => stream::<i64>(&device, &config, rx, monitor),
        cpal::SampleFormat::U8 => stream::<u8>(&device, &config, rx, monitor),
        cpal::SampleFormat::U16 => stream::<u16>(&device, &config, rx, monitor),
        cpal::SampleFormat::U32 => stream::<u32>(&device, &config, rx, monitor),
        cpal::SampleFormat::U64 => stream::<u64>(&device, &config, rx, monitor),
        _ => return Err("Unsupported audio sample format".into()),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

// Negative means the device snapshot has not arrived; positive means a stale port.
fn midi_generation_age(current: u64, event: u64) -> i64 {
    current.wrapping_sub(event) as i64
}

fn midi_deadline(at: Instant, start: Instant, rate: f32) -> usize {
    (at.saturating_duration_since(start).as_secs_f64() * f64::from(rate)) as usize
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    rx: Receiver<Playback>,
    monitor: Arc<Monitor>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let mut engine = Engine::new(config.sample_rate.0);
    let config_rate = config.sample_rate.0 as f32;
    let channels = usize::from(config.channels);
    let errors = monitor.clone();
    let mut recording = None;
    let mut count = 0;
    let mut smooth_rms = [[0_f32; 2]; 6];
    let mut peak_hold = [[0_f32; 2]; 6];
    let midi_rx = monitor.midi_rx.lock().ok().and_then(|mut slot| slot.take());
    let mut keys = midi::Keys::default();
    let mut generation = 0;
    let mut pending = None::<Timed>;
    let mut count_in = None;
    device.build_output_stream(
        config,
        move |buffer: &mut [T], _| {
            // A bounded queue lets the audio callback consume snapshots without waiting.
            // Bound work per callback even if the UI is continuously dragging controls.
            for _ in 0..8 {
                let Ok(mut update) = rx.try_recv() else {
                    break;
                };
                if update.midi_generation != generation {
                    generation = update.midi_generation;
                    keys = midi::Keys::default();
                }
                count_in = update.count_in;
                engine.merge_midi_state(&mut update);
                let previous = recording;
                recording = (update.recording && update.playing && !update.arrangement)
                    .then_some(update.restart);
                if previous != recording {
                    if let Some(id) = previous {
                        monitor.jam_finished.store(id, Ordering::Release);
                    }
                    if recording.is_some() {
                        count = 0;
                        monitor.jam_count.store(0, Ordering::Release);
                    }
                }
                engine.update(update);
            }
            let mut peaks = [[0_f32; 2]; 6];
            let mut sums = [[0_f32; 2]; 6];
            let count_frames = buffer.len() / channels;
            // Render against the prior buffer interval so multiple events arriving
            // between callbacks keep their original spacing.
            let span = Duration::from_secs_f64(count_frames as f64 / f64::from(config_rate));
            let now = Instant::now();
            let start = now.checked_sub(span).unwrap_or(now);
            // Cache the frame deadline for the pending MIDI event within this buffer.
            let mut deadline = None;
            for (index, frame) in buffer.chunks_exact_mut(channels).enumerate() {
                if let Some(receiver) = &midi_rx {
                    for _ in 0..8 {
                        if pending.is_none() {
                            pending = receiver.try_recv().ok();
                        }
                        let Some(event) = pending else {
                            break;
                        };
                        // A newly connected port can send before its UI snapshot arrives.
                        let age = midi_generation_age(generation, event.generation);
                        if age > 0 {
                            pending = None;
                            deadline = None;
                            continue;
                        }
                        if age < 0 {
                            break;
                        }
                        let due = *deadline
                            .get_or_insert_with(|| midi_deadline(event.at, start, config_rate));
                        if index >= due {
                            engine.apply_midi(&mut keys, event.event);
                            pending = None;
                            deadline = None;
                        }
                        // One event per frame preserves short late-arriving taps.
                        break;
                    }
                }
                let [mut left, mut right] = engine.frame();
                if let Some((at, bpm)) = count_in {
                    let elapsed = start
                        .checked_add(Duration::from_secs_f64(
                            index as f64 / f64::from(config_rate),
                        ))
                        .and_then(|now| now.checked_duration_since(at));
                    if let Some(elapsed) = elapsed {
                        let beat = elapsed.as_secs_f32() * f32::from(bpm) / 60.;
                        if beat >= 4. {
                            count_in = None;
                        } else {
                            let age = beat.fract() * 60. / f32::from(bpm);
                            if age < 0.028 {
                                let frequency = if beat < 1. { 1750. } else { 1260. };
                                let click = (age * frequency * std::f32::consts::TAU).sin()
                                    * (1. - age / 0.028)
                                    * 0.16;
                                left = (left + click).clamp(-1., 1.);
                                right = (right + click).clamp(-1., 1.);
                            }
                        }
                    }
                }
                for (t, meter) in engine.meters.iter().enumerate() {
                    for ch in 0..2 {
                        peaks[t][ch] = peaks[t][ch].max(meter[ch].abs());
                        sums[t][ch] += meter[ch] * meter[ch];
                    }
                }
                if let Some((id, bar)) = recording
                    .zip(engine.recorded_bar.take())
                    .filter(|_| count < MAX_BARS)
                {
                    monitor.jam[count].store(u32::from_le_bytes(bar), Ordering::Relaxed);
                    count += 1;
                    monitor.jam_count.store(count, Ordering::Release);
                    if count == MAX_BARS {
                        monitor.jam_finished.store(id, Ordering::Release);
                    }
                }
                for (i, sample) in frame.iter_mut().enumerate() {
                    *sample = T::from_sample(match (channels, i) {
                        (1, _) => (left + right) * 0.5,
                        (_, 0) => left,
                        (_, 1) => right,
                        _ => 0.,
                    });
                }
            }
            let seconds = count_frames as f32 / config_rate;
            for t in 0..6 {
                for ch in 0..2 {
                    peak_hold[t][ch] = peaks[t][ch].max(peak_hold[t][ch] * (-seconds * 3.).exp());
                    smooth_rms[t][ch] += (sums[t][ch] / count_frames.max(1) as f32
                        - smooth_rms[t][ch])
                        * (1. - (-seconds / 0.3).exp());
                    monitor.peak[t][ch].store(peak_hold[t][ch].to_bits(), Ordering::Relaxed);
                    monitor.rms[t][ch].store(smooth_rms[t][ch].sqrt().to_bits(), Ordering::Relaxed);
                }
            }
            monitor.clip_steps.store(
                engine
                    .clip_steps
                    .iter()
                    .enumerate()
                    .map(|(t, step)| step << (t * 6))
                    .sum(),
                Ordering::Relaxed,
            );
            monitor.scenes.store(engine.scene_mask(), Ordering::Relaxed);
            monitor.step.store(engine.position, Ordering::Relaxed);
            let chord = engine.held_chord();
            monitor.chord[0].store(chord as u64, Ordering::Relaxed);
            monitor.chord[1].store((chord >> 64) as u64, Ordering::Relaxed);
        },
        move |_| errors.failed.store(true, Ordering::Relaxed),
        None,
    )
}

pub struct Capture {
    _stream: cpal::Stream,
    frames: Arc<std::sync::Mutex<Vec<[i16; 2]>>>,
    rate: u32,
    captured: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
}

impl Capture {
    pub fn start() -> Result<Self, String> {
        let input = cpal::default_host()
            .default_input_device()
            .ok_or("No default audio input")?;
        let supported = input.default_input_config().map_err(|e| e.to_string())?;
        let config = supported.config();
        let rate = config.sample_rate.0;
        if !(8000..=192000).contains(&rate) || config.channels == 0 {
            return Err("Unsupported input configuration".into());
        }
        let frames = Arc::new(std::sync::Mutex::new(Vec::with_capacity(
            rate as usize * 16,
        )));
        let failed = Arc::new(AtomicBool::new(false));
        let captured = Arc::new(AtomicUsize::new(0));
        let build = |kind| match kind {
            cpal::SampleFormat::F32 => capture_stream::<f32>(
                &input,
                &config,
                frames.clone(),
                failed.clone(),
                captured.clone(),
            ),
            cpal::SampleFormat::F64 => capture_stream::<f64>(
                &input,
                &config,
                frames.clone(),
                failed.clone(),
                captured.clone(),
            ),
            cpal::SampleFormat::I16 => capture_stream::<i16>(
                &input,
                &config,
                frames.clone(),
                failed.clone(),
                captured.clone(),
            ),
            cpal::SampleFormat::I32 => capture_stream::<i32>(
                &input,
                &config,
                frames.clone(),
                failed.clone(),
                captured.clone(),
            ),
            cpal::SampleFormat::U16 => capture_stream::<u16>(
                &input,
                &config,
                frames.clone(),
                failed.clone(),
                captured.clone(),
            ),
            _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        };
        let stream = build(supported.sample_format()).map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _stream: stream,
            frames,
            rate,
            captured,
            failed,
        })
    }
    pub fn interrupted(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
    pub fn complete(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
            || self.captured.load(Ordering::Relaxed) >= self.rate as usize * 16
    }
    pub fn finish(self) -> Result<crate::samples::Sample, String> {
        drop(self._stream);
        let mut frames = self
            .frames
            .lock()
            .map_err(|_| "Input capture interrupted")?;
        if frames.is_empty() {
            return Err(if self.failed.load(Ordering::Relaxed) {
                "Input device stopped"
            } else {
                "No input frames captured"
            }
            .into());
        }
        Ok(crate::samples::Sample::recorded(
            self.rate,
            std::mem::take(&mut *frames),
        ))
    }
}
fn capture_stream<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    frames: Arc<std::sync::Mutex<Vec<[i16; 2]>>>,
    failed: Arc<AtomicBool>,
    captured: Arc<AtomicUsize>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    i16: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let limit = config.sample_rate.0 as usize * 16;
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            if let Ok(mut frames) = frames.try_lock() {
                let left = limit.saturating_sub(frames.len());
                frames.extend(data.chunks_exact(channels).take(left).map(|frame| {
                    [
                        i16::from_sample(frame[0]),
                        i16::from_sample(frame.get(1).copied().unwrap_or(frame[0])),
                    ]
                }));
                // UI completion polling never takes the recording buffer's lock.
                captured.store(frames.len(), Ordering::Relaxed);
            }
        },
        move |_| failed.store(true, Ordering::Relaxed),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midi_deadlines_preserve_spacing_and_accept_late_events() {
        let start = Instant::now();
        assert_eq!(
            midi_deadline(start + Duration::from_millis(1), start, 48_000.),
            48
        );
        assert_eq!(
            midi_deadline(start + Duration::from_millis(2), start, 48_000.),
            96
        );
        assert_eq!(
            midi_deadline(start, start + Duration::from_millis(1), 48_000.),
            0
        );
        assert_eq!(midi_generation_age(8, 8), 0);
        assert!(midi_generation_age(8, 7) > 0);
        assert!(midi_generation_age(8, 9) < 0);
        assert!(midi_generation_age(0, u64::MAX) > 0);
    }
}
