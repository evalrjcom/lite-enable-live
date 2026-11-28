use crate::engine::{ArrangementBar, Engine, Playback, MAX_BARS};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SizedSample,
};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    mpsc::Receiver,
    Arc,
};

#[derive(Default)]
pub struct Monitor {
    pub step: AtomicUsize,
    pub scenes: AtomicUsize,
    pub failed: AtomicBool,
    pub clip_steps: AtomicUsize,
    pub jam_count: AtomicUsize,
    pub jam_finished: AtomicU64,
    jam: [AtomicU32; MAX_BARS],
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

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    rx: Receiver<Playback>,
    monitor: Arc<Monitor>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let mut engine = Engine::new(config.sample_rate.0);
    let channels = usize::from(config.channels);
    let errors = monitor.clone();
    let mut recording = None;
    let mut count = 0;
    device.build_output_stream(
        config,
        move |buffer: &mut [T], _| {
            // A bounded queue lets the audio callback consume snapshots without waiting.
            while let Ok(update) = rx.try_recv() {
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
            for frame in buffer.chunks_exact_mut(channels) {
                let [left, right] = engine.frame();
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
        },
        move |_| errors.failed.store(true, Ordering::Relaxed),
        None,
    )
}
