use std::{
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

const MAX_RATE: u32 = 192_000;
const MAX_FRAMES: usize = MAX_RATE as usize * 16;
pub const SAMPLE_BUDGET: usize = 8_000_000;

#[derive(Clone, PartialEq)]
pub struct Sample {
    pub name: Arc<str>,
    rate: u32,
    frames: Arc<[[i16; 2]]>,
}

pub fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Invalid lite-enable-live project or unsupported audio data",
    )
}

impl Sample {
    pub fn load(path: &Path) -> Result<Self, hound::Error> {
        let mut wav = hound::WavReader::open(path)?;
        let spec = wav.spec();
        if !(1..=2).contains(&spec.channels)
            || !(8000..=MAX_RATE).contains(&spec.sample_rate)
            || wav.duration() == 0
            || wav.duration() as usize > MAX_FRAMES
            || wav.duration() > spec.sample_rate * 16
        {
            return Err(hound::Error::FormatError(
                "Use a mono or stereo WAV, up to 16 seconds",
            ));
        }
        let mut frames = Vec::with_capacity(wav.duration() as usize);
        fn collect<T: hound::Sample>(
            samples: impl Iterator<Item = Result<T, hound::Error>>,
            stereo: bool,
            convert: impl Fn(T) -> i16,
            frames: &mut Vec<[i16; 2]>,
        ) -> Result<(), hound::Error> {
            let mut samples = samples;
            while let Some(sample) = samples.next() {
                let l = convert(sample?);
                let r = if stereo {
                    convert(
                        samples
                            .next()
                            .ok_or(hound::Error::FormatError("Incomplete stereo frame"))??,
                    )
                } else {
                    l
                };
                frames.push([l, r]);
            }
            Ok(())
        }
        if spec.sample_format == hound::SampleFormat::Float {
            collect(
                wav.samples::<f32>(),
                spec.channels == 2,
                |x| (x.clamp(-1., 1.) * 32767.) as i16,
                &mut frames,
            )?;
        } else {
            let scale = 32768. / 2_f64.powi(i32::from(spec.bits_per_sample) - 1);
            collect(
                wav.samples::<i32>(),
                spec.channels == 2,
                |x| (f64::from(x) * scale) as i16,
                &mut frames,
            )?;
        }
        let name: String = path
            .file_stem()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .chars()
            .take(60)
            .collect();
        Ok(Self {
            name: name.into(),
            rate: spec.sample_rate,
            frames: frames.into(),
        })
    }
    pub fn recorded(rate: u32, frames: Vec<[i16; 2]>) -> Self {
        Self {
            name: "Recorded take".into(),
            rate,
            frames: frames.into(),
        }
    }
    pub fn slice(&self, start: f32, end: f32, fade: f32) -> Option<Self> {
        if !start.is_finite()
            || !end.is_finite()
            || !fade.is_finite()
            || start < 0.
            || end <= start
            || fade < 0.
        {
            return None;
        }
        let lo = (start * self.rate as f32).round() as usize;
        let hi = ((end * self.rate as f32).round() as usize).min(self.frames.len());
        let mut frames = self.frames.get(lo..hi)?.to_vec();
        if frames.is_empty() {
            return None;
        }
        let fade = (fade * self.rate as f32).min(frames.len() as f32 * 0.5);
        if fade > 0. {
            let last = frames.len() - 1;
            for (index, frame) in frames.iter_mut().enumerate() {
                let gain = (index.min(last - index) as f32 / fade).min(1.);
                *frame = frame.map(|x| (f32::from(x) * gain).round() as i16);
            }
        }
        Some(Self {
            name: self.name.clone(),
            rate: self.rate,
            frames: frames.into(),
        })
    }
    // Compare repeated waveform cycles on the body of an isolated hit.
    pub fn pitch(&self) -> Option<f32> {
        let stride = (self.rate as usize / 4000).max(1);
        let rate = self.rate as f32 / stride as f32;
        let from = (self.rate as usize / 40).min(self.frames.len() / 6);
        let mut frames: Vec<f32> = self
            .frames
            .iter()
            .skip(from)
            .step_by(stride)
            .take((rate * 0.14) as usize)
            .map(|v| (f32::from(v[0]) + f32::from(v[1])) / 65536.)
            .collect();
        let low = (rate / 1200.).ceil() as usize;
        let high = ((rate / 30.) as usize).min(frames.len() / 3);
        if high <= low + 2 {
            return None;
        }
        // A DC offset otherwise dominates autocorrelation on quiet or clipped hits.
        let mean = frames.iter().sum::<f32>() / frames.len() as f32;
        for sample in &mut frames {
            *sample -= mean;
        }
        let scores: Vec<f32> = (low..=high)
            .map(|lag| {
                let (a, b, c) = frames[..frames.len() - lag]
                    .iter()
                    .zip(&frames[lag..])
                    .fold((0., 0., 0.), |(a, b, c), (&x, &y)| {
                        (a + x * y, b + x * x, c + y * y)
                    });
                if b * c > 0.0000001 {
                    a / (b * c).sqrt()
                } else {
                    0.
                }
            })
            .collect();
        let peak = scores.iter().copied().fold(0_f32, f32::max);
        if peak < 0.78 {
            return None;
        }
        let i = (1..scores.len() - 1).find(|&i| {
            scores[i] > peak * 0.90 && scores[i] >= scores[i - 1] && scores[i] > scores[i + 1]
        })?;
        let (a, b, c) = (scores[i - 1], scores[i], scores[i + 1]);
        let refinement = (0.5 * (a - c) / (a - 2. * b + c)).clamp(-0.5, 0.5);
        Some((rate / (low as f32 + i as f32 + refinement)).clamp(30., 1200.))
    }
    /// Overlap two unstretched grains while moving their anchors through the
    /// original sample at the requested clip speed. The source stays editable.
    pub fn warped_at(&self, seconds: f64, duration: f64) -> [f32; 2] {
        if !(0.0..duration).contains(&seconds) {
            return [0.; 2];
        }
        let ratio = f64::from(self.duration()) / duration;
        if (ratio - 1.).abs() < 0.001 {
            return self.at(seconds);
        }
        let hop = 0.024;
        let anchor = (seconds / hop).floor() * hop;
        let local = seconds - anchor;
        let first = self.at((anchor * ratio + local).max(0.));
        let second = self.at(((anchor - hop) * ratio + local + hop).max(0.));
        let blend = (local / hop) as f32;
        let weight = blend * blend * (3. - 2. * blend);
        std::array::from_fn(|ch| first[ch] * weight + second[ch] * (1. - weight))
    }

    pub fn comp(takes: &[(&Sample, bool, f64)], seconds_per_bar: f64) -> Self {
        let rate = 44100;
        let frames_per_bar = (seconds_per_bar * f64::from(rate)).round() as usize;
        let frames = takes
            .iter()
            .enumerate()
            .flat_map(|(bar, (sample, warp, length))| {
                (0..frames_per_bar).map(move |i| {
                    let t = bar as f64 * seconds_per_bar + i as f64 / f64::from(rate);
                    let frame = if *warp {
                        sample.warped_at(t, *length)
                    } else {
                        sample.at(t)
                    };
                    let fade = (i.min(frames_per_bar - 1 - i) as f32 / 132.).min(1.);
                    frame.map(|value| (value * 32767. * fade).round() as i16)
                })
            })
            .collect::<Vec<_>>();
        Self {
            name: "Comped take".into(),
            rate,
            frames: frames.into(),
        }
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }
    pub fn at(&self, seconds: f64) -> [f32; 2] {
        let position = seconds * f64::from(self.rate);
        let i = position as usize;
        let Some(&a) = self.frames.get(i) else {
            return [0.; 2];
        };
        let b = self.frames.get(i + 1).copied().unwrap_or([0; 2]);
        let frac = position.fract() as f32;
        std::array::from_fn(|c| (f32::from(a[c]) * (1. - frac) + f32::from(b[c]) * frac) / 32768.)
    }
    pub fn duration(&self) -> f32 {
        self.len() as f32 / self.rate as f32
    }
    pub fn encode(sample: Option<&Self>, out: &mut impl Write) -> io::Result<()> {
        let Some(sample) = sample else {
            return out.write_all(&0_u32.to_le_bytes());
        };
        out.write_all(&(sample.len() as u32).to_le_bytes())?;
        out.write_all(&sample.rate.to_le_bytes())?;
        out.write_all(&[sample.name.len() as u8])?;
        out.write_all(sample.name.as_bytes())?;
        for frame in sample.frames.iter() {
            for sample in frame {
                out.write_all(&sample.to_le_bytes())?;
            }
        }
        Ok(())
    }
    pub fn decode(input: &mut impl Read, budget: &mut usize) -> io::Result<Option<Self>> {
        let count = u32::from_le_bytes(read(input)?) as usize;
        if count == 0 {
            return Ok(None);
        }
        let rate = u32::from_le_bytes(read(input)?);
        if !(8000..=MAX_RATE).contains(&rate) || count > rate as usize * 16 || count > *budget {
            return Err(invalid());
        }
        *budget -= count;
        let [name_len] = read(input)?;
        let mut name = vec![0; name_len as usize];
        input.read_exact(&mut name)?;
        let name = String::from_utf8(name).map_err(|_| invalid())?;
        let mut frames = Vec::with_capacity(count);
        for _ in 0..count {
            let [a, b, c, d] = read(input)?;
            frames.push([i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d])]);
        }
        Ok(Some(Self {
            name: name.into(),
            rate,
            frames: frames.into(),
        }))
    }
}

pub fn read<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod edit_tests {
    use super::*;
    #[test]
    fn warp_and_comp_keep_source_frames_and_target_lengths() {
        let a = Sample::recorded(8000, vec![[12000; 2]; 16000]);
        let b = Sample::recorded(8000, vec![[-10000; 2]; 16000]);
        assert_eq!(a.warped_at(3., 3.), [0.; 2]);
        assert!(a.warped_at(2.8, 3.)[0] > 0.);
        let take = Sample::comp(&[(&a, false, 2.), (&b, true, 2.)], 1.);
        assert_eq!(take.len(), 88_200);
        assert!(take.at(0.5)[0] > 0. && take.at(1.5)[0] < 0.);
        assert_eq!(a.len(), 16_000);
    }

    #[test]
    fn stable_hit_pitch_and_fades() {
        let rate = 48_000;
        let frames = (0..rate / 4)
            .map(|i| {
                let value = (f32::sin(std::f32::consts::TAU * 110. * i as f32 / rate as f32)
                    * 12000.) as i16;
                [value; 2]
            })
            .collect();
        let sample = Sample::recorded(rate, frames);
        assert!((sample.pitch().unwrap() - 110.).abs() < 1.);
        let cut = sample.slice(0.05, 0.15, 0.01).unwrap();
        assert_eq!(cut.len(), 4800);
        assert_eq!(cut.frames[0], [0; 2]);
        assert_eq!(cut.frames[4799], [0; 2]);
        assert!(sample.slice(f32::NAN, 0.15, 0.01).is_none());
    }
}
