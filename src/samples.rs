use std::{
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

const MAX_RATE: u32 = 192_000;
const MAX_FRAMES: usize = MAX_RATE as usize * 16;
pub const SAMPLE_BUDGET: usize = 8_000_000;

#[derive(Clone)]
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
