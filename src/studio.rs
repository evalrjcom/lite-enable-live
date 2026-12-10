use crate::engine::{Clip, MAX_BARS, STEPS};
use crate::samples;
use std::io::{self, Read, Write};

pub const NOTES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
pub const WHITE_KEYS: &[u8] = b"qwertyuiop[]\\asdfghjkl;'zxcvbnm,./";
pub const BLACK_NOTES: [u8; 9] = [1, 3, 6, 8, 10, 13, 15, 18, 20];
pub const WHITE_NOTES: [u8; 7] = [0, 2, 4, 5, 7, 9, 11];
pub const PROGRESSIONS: [(&str, [usize; 4]); 5] = [
    ("i - VI - III - VII", [0, 5, 2, 6]),
    ("i - iv - VI - VII", [0, 3, 5, 6]),
    ("i - VII - VI - v", [0, 6, 5, 4]),
    ("i - III - iv - VI", [0, 2, 3, 5]),
    ("i - iv - v - i", [0, 3, 4, 0]),
];

pub fn key_note(key: u8) -> Option<u8> {
    if let Some(index) = WHITE_KEYS
        .iter()
        .position(|&k| k == key.to_ascii_lowercase())
    {
        return Some((index / 7 * 12) as u8 + WHITE_NOTES[index % 7]);
    }
    if (b'1'..=b'9').contains(&key) {
        return Some(BLACK_NOTES[(key - b'1') as usize]);
    }
    None
}

pub fn chord(mask: u64, base: u8) -> Option<String> {
    chord_notes(u128::from(mask), base)
}

pub fn chord_notes(mask: u128, base: u8) -> Option<String> {
    if mask == 0 {
        return None;
    }
    let bass = ((u32::from(base) + mask.trailing_zeros()) % 12) as u8;
    let mut pitches = 0_u16;
    for note in 0..128 {
        if mask & (1 << note) != 0 {
            pitches |= 1 << ((base as usize + note) % 12);
        }
    }
    let shapes: &[(&str, &[u8])] = &[
        ("maj9", &[0, 2, 4, 7, 11]),
        ("9", &[0, 2, 4, 7, 10]),
        ("m9", &[0, 2, 3, 7, 10]),
        ("6/9", &[0, 2, 4, 7, 9]),
        ("add9", &[0, 2, 4, 7]),
        ("m(add9)", &[0, 2, 3, 7]),
        ("6", &[0, 4, 7, 9]),
        ("m6", &[0, 3, 7, 9]),
        ("7sus4", &[0, 5, 7, 10]),
        ("maj7", &[0, 4, 7, 11]),
        ("7", &[0, 4, 7, 10]),
        ("m7", &[0, 3, 7, 10]),
        ("m7b5", &[0, 3, 6, 10]),
        ("dim7", &[0, 3, 6, 9]),
        ("m(maj7)", &[0, 3, 7, 11]),
        ("", &[0, 4, 7]),
        ("m", &[0, 3, 7]),
        ("dim", &[0, 3, 6]),
        ("aug", &[0, 4, 8]),
        ("sus2", &[0, 2, 7]),
        ("sus4", &[0, 5, 7]),
        ("5", &[0, 7]),
    ];
    for i in 0..12 {
        let root = (bass + i) % 12;
        for &(name, tones) in shapes {
            let bits = tones
                .iter()
                .fold(0, |bits, &tone| bits | (1 << ((root + tone) % 12)));
            if bits == pitches {
                let label = format!("{}{name}", NOTES[root as usize]);
                return Some(if root == bass {
                    label
                } else {
                    format!("{label}/{}", NOTES[bass as usize])
                });
            }
        }
    }
    None
}

pub fn note_labels(mask: u128, base: u8) -> String {
    (0..128)
        .filter(|&note| mask & (1 << note) != 0)
        .map(|note| {
            let midi = usize::from(base) + note;
            format!("{}{}", NOTES[midi % 12], midi as i32 / 12 - 1)
        })
        .collect::<Vec<_>>()
        .join("  ·  ")
}

pub fn progression(index: usize) -> Clip {
    let mut clip = Clip {
        bars: 4,
        ..Clip::default()
    };
    for (bar, root) in PROGRESSIONS[index].1.into_iter().enumerate() {
        let step = bar * STEPS;
        for note in [root, (root + 2) % 7, (root + 4) % 7] {
            clip.steps[step] |= 1 << note;
            clip.velocity[step][note] = 90;
            clip.duration[step][note] = 15;
        }
    }
    clip
}

#[derive(Clone, Debug, PartialEq)]
pub struct Studio {
    pub key: u8,
    pub drum_target: [u8; 8],
    pub drum_source: [u8; 8],
    pub drum_hz: [u16; 8],
    pub pan: [u8; 4],
    pub route: [u8; 4],
    pub send: [u8; 4],
    pub return_level: u8,
    pub subgroup: u8,
    pub master: u8,
    pub automation: [[u8; 13]; MAX_BARS],
    pub offset: [[u8; 4]; MAX_BARS],
    pub length: [[u8; 4]; MAX_BARS],
}

impl Default for Studio {
    fn default() -> Self {
        Self {
            key: 0,
            drum_target: [255; 8],
            drum_source: [255; 8],
            drum_hz: [0; 8],
            pan: [50, 50, 38, 64],
            route: [0; 4],
            send: [0; 4],
            return_level: 60,
            subgroup: 100,
            master: 100,
            automation: [[255; 13]; MAX_BARS],
            offset: [[0; 4]; MAX_BARS],
            length: [[STEPS as u8; 4]; MAX_BARS],
        }
    }
}

impl Studio {
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&[self.key, self.subgroup, self.master])?;
        out.write_all(&self.drum_target)?;
        out.write_all(&self.drum_source)?;
        for hz in self.drum_hz {
            out.write_all(&hz.to_le_bytes())?;
        }
        out.write_all(&self.pan)?;
        out.write_all(&self.route)?;
        out.write_all(&self.send)?;
        out.write_all(&[self.return_level])?;
        for bar in 0..MAX_BARS {
            out.write_all(&self.automation[bar])?;
            out.write_all(&self.offset[bar])?;
            out.write_all(&self.length[bar])?;
        }
        Ok(())
    }
    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let [key, subgroup, master] = samples::read(input)?;
        let mut studio = Self {
            key,
            subgroup,
            master,
            drum_target: samples::read(input)?,
            drum_source: samples::read(input)?,
            drum_hz: {
                let mut hz = [0; 8];
                for value in &mut hz {
                    *value = u16::from_le_bytes(samples::read(input)?);
                }
                hz
            },
            pan: samples::read(input)?,
            route: samples::read(input)?,
            send: samples::read(input)?,
            return_level: samples::read::<1>(input)?[0],
            ..Self::default()
        };
        for bar in 0..MAX_BARS {
            studio.automation[bar] = samples::read(input)?;
            studio.offset[bar] = samples::read(input)?;
            studio.length[bar] = samples::read(input)?;
        }
        if key > 11
            || subgroup > 100
            || master > 100
            || studio
                .drum_hz
                .iter()
                .any(|&hz| hz != 0 && !(300..=12000).contains(&hz))
            || studio.pan.iter().any(|&v| v > 100)
            || studio.route.iter().any(|&v| v > 1)
            || studio.send.iter().any(|&v| v > 100)
            || studio.return_level > 100
            || studio.drum_target.iter().any(|&v| v > 6 && v != 255)
            || studio.drum_source.iter().any(|&v| v > 11 && v != 255)
            || studio
                .automation
                .iter()
                .flatten()
                .any(|&v| v > 100 && v != 255)
            // The editor only allows lengths from one step through one bar.
            || studio.length.iter().flatten().any(|&v| !(1..=STEPS as u8).contains(&v))
            || studio.offset.iter().flatten().any(|&v| v as usize >= STEPS)
        {
            return Err(samples::invalid());
        }
        Ok(studio)
    }

    pub fn gain(
        &self,
        bar: usize,
        fraction: f32,
        channel: usize,
        fallback: u8,
        bars: usize,
    ) -> f32 {
        let before = (0..=bar)
            .rev()
            .find(|&b| self.automation[b][channel] != 255);
        let after = (bar + 1..bars).find(|&b| self.automation[b][channel] != 255);
        let Some(before) = before else {
            return fallback as f32 / 100.;
        };
        let from = self.automation[before][channel] as f32;
        if let Some(after) = after {
            let t = ((bar - before) as f32 + fraction) / (after - before) as f32;
            return (from + (self.automation[after][channel] as f32 - from) * t) / 100.;
        }
        from / 100.
    }
}

pub fn drum_speed(source: f32, key: u8, degree: u8) -> f32 {
    if degree > 6 {
        return 1.;
    }
    let pitch = 69. + 12. * (source / 440.).log2();
    let target = f32::from((key + [0, 2, 3, 5, 7, 8, 10][degree as usize]) % 12);
    let nearest = target + 12. * ((pitch - target) / 12.).round();
    2_f32.powf((nearest - pitch) / 12.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chord_and_keyboard() {
        assert_eq!(key_note(b'q'), Some(0));
        assert!(key_note(b'/').unwrap() > 36);
        assert_eq!(key_note(b'9'), Some(20));
        assert_eq!(chord(1 | 1 << 4 | 1 << 7, 48).as_deref(), Some("C"));
        assert_eq!(chord(1 | 1 << 3 | 1 << 8, 52).as_deref(), Some("C/E"));
        assert_eq!(
            chord(1 | 1 << 4 | 1 << 7 | 1 << 14, 48).as_deref(),
            Some("Cadd9")
        );
        assert_eq!(
            chord(1 | 1 << 4 | 1 << 7 | 1 << 10 | 1 << 14, 48).as_deref(),
            Some("C9")
        );
        assert_eq!(note_labels(1 | 1 << 1 | 1 << 12, 48), "C3  ·  C#3  ·  C4");
    }
    #[test]
    fn tuning_and_format() {
        assert!((drum_speed(440., 0, 0) * 440. - 523.251).abs() < 0.01);
        let mut v = Studio::default();
        v.automation[1][0] = 75;
        v.automation[3][0] = 25;
        assert_eq!(v.gain(2, 0., 0, 100, MAX_BARS), 0.5);
        assert_eq!(v.gain(2, 0., 0, 100, 3), 0.75);
        let mut encoded = Vec::new();
        v.write(&mut encoded).unwrap();
        assert_eq!(Studio::read(&mut encoded.as_slice()).unwrap(), v);
        v.length[0][0] = 0;
        encoded.clear();
        v.write(&mut encoded).unwrap();
        assert!(Studio::read(&mut encoded.as_slice()).is_err());
    }
}
