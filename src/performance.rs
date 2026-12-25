use crate::engine::{Clip, CLIP_STEPS, SCALE, STEPS};
use std::time::{Duration, Instant};

pub struct Take {
    pub scene: usize,
    pub track: usize,
    pub start: Instant,
    bpm: u16,
    key: u8,
    snap: bool,
    original: Clip,
    clip: Clip,
    held: [Option<(f64, u8)>; 128],
}

impl Take {
    pub fn new(
        scene: usize,
        track: usize,
        clip: Clip,
        bpm: u16,
        key: u8,
        snap: bool,
        now: Instant,
    ) -> Self {
        Self {
            scene,
            track,
            start: now + Duration::from_secs_f64(240. / f64::from(bpm)),
            bpm,
            key,
            snap,
            original: clip.clone(),
            clip,
            held: [None; 128],
        }
    }
    fn step_at(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.start).as_secs_f64() * f64::from(self.bpm) / 15.
    }
    pub fn complete(&self, now: Instant) -> bool {
        self.step_at(now) >= CLIP_STEPS as f64
    }
    pub fn update(&mut self, now: Instant, notes: &[u8; 128]) {
        if now < self.start {
            return;
        }
        let step = self.step_at(now);
        for (note, &vel) in notes.iter().enumerate() {
            if vel == 0 || step >= CLIP_STEPS as f64 {
                if let Some((at, velocity)) = self.held[note].take() {
                    self.write_note(note as u8, velocity, at, step);
                }
            } else if self.held[note].is_none() {
                self.held[note] = Some((step, vel));
            }
        }
    }
    fn write_note(&mut self, note: u8, velocity: u8, at: f64, until: f64) {
        let start = if self.snap { at.round() } else { at.floor() };
        let step = (start as usize).min(CLIP_STEPS - 1);
        let track_root = [0, 36, 48, 60][self.track] + self.key;
        let mut choices = [0, 1, 2, 3, 4, 5, 6, 7];
        choices.sort_by_key(|&lane| note.abs_diff(track_root + SCALE[lane]));
        let chosen = choices
            .into_iter()
            .find(|&lane| self.clip.pitch[step][lane] == note + 1)
            .or_else(|| {
                choices
                    .into_iter()
                    .find(|&lane| self.clip.steps[step] & (1 << lane) == 0)
            });
        let Some(lane) = chosen else {
            return;
        };
        self.clip.steps[step] |= 1 << lane;
        self.clip.pitch[step][lane] = note + 1;
        self.clip.velocity[step][lane] = velocity;
        self.clip.onset[step][lane] = if self.snap {
            0
        } else {
            ((at.fract() * 256.).floor()) as u8
        };
        self.clip.duration[step][lane] =
            ((until - at).round() as usize).clamp(1, CLIP_STEPS - step) as u8;
        let end = step + usize::from(self.clip.duration[step][lane]);
        self.clip.bars = self.clip.bars.max(end.div_ceil(STEPS) as u8);
    }
    pub fn matches_destination(&self, clip: &Clip) -> bool {
        &self.original == clip
    }

    pub fn finish(mut self, now: Instant) -> Clip {
        self.update(now, &[0; 128]);
        self.clip
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overdub_detects_destination_edits() {
        let mut clip = Clip::default();
        let take = Take::new(0, 2, clip.clone(), 120, 0, true, Instant::now());
        assert!(take.matches_destination(&clip));
        clip.steps[0] = 1;
        assert!(!take.matches_destination(&clip));
    }

    #[test]
    fn capture_keeps_velocity_chromatic_pitch_and_unsnapped_offset() {
        let now = Instant::now();
        let mut take = Take::new(0, 2, Clip::default(), 120, 0, false, now);
        let mut notes = [0; 128];
        notes[49] = 90;
        take.update(now, &notes);
        take.update(take.start + Duration::from_millis(160), &notes);
        let clip = take.finish(now + Duration::from_millis(2500));
        let lane = clip.pitch[1].iter().position(|&n| n == 50).unwrap();
        assert_eq!(clip.velocity[1][lane], 90);
        assert!(clip.onset[1][lane] > 0);
        assert_eq!(clip.duration[1][lane], 3);
    }
}
