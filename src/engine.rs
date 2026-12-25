use crate::instruments::{instruments, DrumVoice, Instruments, Synth};
use crate::samples::{self, Sample};
use crate::studio::{self, Studio};
use std::{
    array,
    io::{self, Read, Write},
    path::Path,
};

pub const CLIP_BARS: usize = 4;
pub const CLIP_STEPS: usize = STEPS * CLIP_BARS;
pub const EMPTY: u8 = 255;
pub type ArrangementBar = [u8; 4];

pub fn placement(scene: usize, phase: usize) -> u8 {
    (scene * CLIP_BARS + phase) as u8
}
pub fn source(value: u8) -> (usize, usize) {
    (value as usize / CLIP_BARS, value as usize % CLIP_BARS)
}

#[derive(Clone, PartialEq)]
pub struct Clip {
    pub steps: [u8; CLIP_STEPS],
    pub velocity: [[u8; 8]; CLIP_STEPS],
    pub duration: [[u8; 8]; CLIP_STEPS],
    pub bars: u8,
    pub warp: bool,
    pub pitch: [[u8; 8]; CLIP_STEPS],
    pub onset: [[u8; 8]; CLIP_STEPS],
    pub audio: Option<Sample>,
}

impl Default for Clip {
    fn default() -> Self {
        Self {
            steps: [0; CLIP_STEPS],
            velocity: [[0; 8]; CLIP_STEPS],
            duration: [[0; 8]; CLIP_STEPS],
            bars: 1,
            warp: false,
            pitch: [[0; 8]; CLIP_STEPS],
            onset: [[0; 8]; CLIP_STEPS],
            audio: None,
        }
    }
}

impl Clip {
    /// End of the visible gate, bounded by the next attack and clip length.
    pub fn note_end(&self, step: usize, lane: usize) -> usize {
        let end = (step + usize::from(self.duration[step][lane]).max(1))
            .min(usize::from(self.bars) * STEPS);
        (step + 1..end)
            .find(|&next| self.steps[next] & (1 << lane) != 0)
            .unwrap_or(end)
    }

    pub fn remove_note(&mut self, step: usize, lane: usize) {
        self.steps[step] &= !(1 << lane);
        self.velocity[step][lane] = 0;
        self.duration[step][lane] = 0;
        self.pitch[step][lane] = 0;
        self.onset[step][lane] = 0;
    }

    /// Move one attack without overwriting another, preserving its expressive data.
    pub fn move_note(&mut self, from: (usize, usize), to: (usize, usize)) -> bool {
        let (step, lane) = from;
        let (target, new_lane) = to;
        let limit = usize::from(self.bars) * STEPS;
        if self.audio.is_some()
            || step >= limit
            || target >= limit
            || lane >= 8
            || new_lane >= 8
            || from == to
            || self.steps[step] & (1 << lane) == 0
            || self.steps[target] & (1 << new_lane) != 0
        {
            return false;
        }
        let velocity = self.velocity[step][lane];
        let duration = self.duration[step][lane].min((limit - target) as u8);
        let onset = self.onset[step][lane];
        // Explicit MIDI pitches move by the same interval as the scale lanes.
        let pitch = self.pitch[step][lane];
        let pitch = if pitch == 0 {
            0
        } else {
            let shifted = i16::from(pitch) + i16::from(SCALE[new_lane]) - i16::from(SCALE[lane]);
            if !(1..=128).contains(&shifted) {
                return false;
            }
            shifted as u8
        };
        self.remove_note(step, lane);
        self.steps[target] |= 1 << new_lane;
        self.velocity[target][new_lane] = velocity;
        self.duration[target][new_lane] = duration;
        self.pitch[target][new_lane] = pitch;
        self.onset[target][new_lane] = onset;
        true
    }

    pub fn resize_note(&mut self, step: usize, lane: usize, length: usize) -> bool {
        let limit = usize::from(self.bars) * STEPS;
        if self.audio.is_some() || step >= limit || lane >= 8 || self.steps[step] & (1 << lane) == 0
        {
            return false;
        }
        let next = (step + 1..limit)
            .find(|&next| self.steps[next] & (1 << lane) != 0)
            .unwrap_or(limit);
        let length = length.clamp(1, next - step) as u8;
        if self.duration[step][lane] == length {
            return false;
        }
        self.duration[step][lane] = length;
        true
    }
}

pub const TRACKS: [&str; 4] = ["Drums", "Bass", "Chords", "Lead"];
pub const BANKS: [&[&str]; 4] = [
    &[
        "Analog Kit",
        "Dust Kit",
        "Club Kit",
        "Breaks Kit",
        "606 Circuit",
        "707 Digital",
        "808 Sub",
        "909 Hybrid",
        "Studio Acoustic",
        "Industrial Room",
    ],
    &[
        "Round Sub",
        "Pulse Bass",
        "Rubber Bass",
        "Wide Bass",
        "Deep Stack",
        "Finger Bass",
        "Acid Bass",
        "Reese Bass",
    ],
    &[
        "Soft Keys",
        "Glass Pad",
        "Warm Organ",
        "Silk Strings",
        "Tine Piano",
        "Analog Brass",
        "Air Choir",
        "Mallet Keys",
    ],
    &[
        "Bright Pluck",
        "Hollow Lead",
        "Bell",
        "Prism Lead",
        "Reed Lead",
        "Stereo Saw",
        "String Pluck",
        "Breath Lead",
    ],
];
pub const DRUMS: [&str; 8] = [
    "Kick",
    "Snare",
    "Closed hat",
    "Open hat",
    "Clap",
    "Low tom",
    "High tom",
    "Rim",
];
pub const SCALE: [u8; 8] = [0, 2, 3, 5, 7, 8, 10, 12];
pub const NOTES: [&str; 8] = ["C", "D", "Eb", "F", "G", "Ab", "Bb", "C+"];
pub const SCENES: usize = 4;
pub const STEPS: usize = 16;
pub const MAX_BARS: usize = 32;

#[derive(Clone)]
pub struct Project {
    pub bpm: u16,
    pub studio: Studio,
    pub clips: [[Clip; 4]; SCENES],
    pub drum_samples: [Option<Sample>; 8],
    pub preset: [u8; 4],
    pub volume: [u8; 4],
    pub mute: [bool; 4],
    pub order: [ArrangementBar; MAX_BARS],
    pub bars: usize,
    pub follow: [bool; SCENES],
}
impl Project {
    pub fn blank() -> Self {
        Self {
            bpm: 116,
            studio: Studio::default(),
            clips: array::from_fn(|_| array::from_fn(|_| Clip::default())),
            drum_samples: array::from_fn(|_| None),
            preset: [0; 4],
            volume: [80, 68, 55, 60],
            mute: [false; 4],
            order: [[EMPTY; 4]; MAX_BARS],
            bars: 1,
            follow: [false; SCENES],
        }
    }
    pub fn demo() -> Self {
        let mut song = Self::blank();
        song.bars = 8;
        for (bar, scene) in [0, 0, 1, 1, 2, 2, 1, 3].into_iter().enumerate() {
            song.order[bar] = [placement(scene, 0); 4];
        }
        for scene in 0..SCENES {
            let [drums, bass, chords, lead] = &mut song.clips[scene];
            let root = [0, 3, 5, 0][scene];
            for step in [0, 8] {
                drums.steps[step] |= 1;
            }
            if scene != 3 {
                for step in [4, 12] {
                    drums.steps[step] |= 2;
                }
                for step in (0..16).step_by(2) {
                    drums.steps[step] |= 4;
                }
            }
            if scene == 2 {
                for step in [6, 10, 14] {
                    drums.steps[step] |= 8;
                }
            }
            for step in [0, 3, 6, 8, 11, 14] {
                bass.steps[step] = 1 << root;
            }
            let chord = (1 << root) | (1 << ((root + 2) % 7)) | (1 << ((root + 4) % 7));
            for step in [0, 4, 8, 12] {
                chords.steps[step] = chord;
            }
            if scene == 1 || scene == 2 {
                for (step, note) in [(2, 4), (5, 2), (7, 6), (10, 7), (13, 4), (15, 1)] {
                    lead.steps[step] = 1 << note;
                }
            }
        }
        let lead = &mut song.clips[2][3];
        lead.bars = 2;
        lead.duration[2][4] = 3;
        lead.velocity[2][4] = 110;
        for (step, note, length, velocity) in [(16, 5, 5, 100), (23, 4, 2, 79), (27, 2, 4, 90)] {
            lead.steps[step] = 1 << note;
            lead.duration[step][note] = length;
            lead.velocity[step][note] = velocity;
        }
        song.order[5][3] = placement(2, 1);
        song.order[7][1] = EMPTY;
        song
    }
    pub fn clip_bars(&self, scene: usize, track: usize) -> usize {
        let clip = &self.clips[scene][track];
        if self.follow[scene] && (track == 1 || track == 3) && clip.audio.is_none() {
            usize::from(self.clips[scene][2].bars)
        } else {
            usize::from(clip.bars)
        }
    }

    pub fn sample_count(&self) -> usize {
        self.drum_samples
            .iter()
            .chain(self.clips.iter().flatten().map(|clip| &clip.audio))
            .flatten()
            .map(Sample::len)
            .sum()
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_then_replace(path, |file| {
            let mut out = io::BufWriter::new(file);
            self.write_project(&mut out)?;
            out.flush()
        })
    }

    fn write_project(&self, mut out: impl Write) -> io::Result<()> {
        out.write_all(b"LITEENABL2")?;
        out.write_all(&self.bpm.to_le_bytes())?;
        out.write_all(&self.preset)?;
        out.write_all(&self.volume)?;
        out.write_all(&self.mute.map(u8::from))?;
        out.write_all(&[self.bars as u8])?;
        for bar in &self.order[..self.bars] {
            out.write_all(bar)?;
        }
        for clip in self.clips.iter().flatten() {
            out.write_all(&[clip.bars])?;
            out.write_all(&clip.steps)?;
            for lane in clip.velocity.iter().chain(&clip.duration) {
                out.write_all(lane)?;
            }
            Sample::encode(clip.audio.as_ref(), &mut out)?;
            out.write_all(&[u8::from(clip.warp)])?;
            for lane in clip.pitch.iter().chain(&clip.onset) {
                out.write_all(lane)?;
            }
        }
        for drum in &self.drum_samples {
            Sample::encode(drum.as_ref(), &mut out)?;
        }
        self.studio.write(&mut out)?;
        out.write_all(&self.follow.map(u8::from))
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut input = io::BufReader::new(std::fs::File::open(path)?);
        let version = samples::read::<10>(&mut input)?;
        let mut song = Self::blank();
        song.bpm = u16::from_le_bytes(samples::read(&mut input)?);
        song.preset = samples::read(&mut input)?;
        song.volume = samples::read(&mut input)?;
        let mute: [u8; 4] = samples::read(&mut input)?;
        if !(40..=240).contains(&song.bpm)
            || song
                .preset
                .iter()
                .zip(BANKS)
                .any(|(&v, bank)| usize::from(v) >= bank.len())
            || song.volume.iter().any(|&v| v > 100)
            || mute.iter().any(|&v| v > 1)
        {
            return Err(samples::invalid());
        }
        song.mute = mute.map(|v| v == 1);
        match &version {
            b"LOOPLIGHT1" => {
                for clip in song.clips.iter_mut().flatten() {
                    clip.steps[..STEPS].copy_from_slice(&samples::read::<STEPS>(&mut input)?);
                }
                let mut order = Vec::new();
                input.take((MAX_BARS + 1) as u64).read_to_end(&mut order)?;
                if order.is_empty()
                    || order.len() > MAX_BARS
                    || order.iter().any(|&v| v as usize >= SCENES)
                {
                    return Err(samples::invalid());
                }
                song.bars = order.len();
                for (i, scene) in order.into_iter().enumerate() {
                    song.order[i] = [placement(scene as usize, 0); 4];
                }
            }
            b"LOOPLIGHT2" | b"LITEENABLE" | b"LITEENABL2" => {
                let [bars] = samples::read(&mut input)?;
                song.bars = bars as usize;
                if !(1..=MAX_BARS).contains(&song.bars) {
                    return Err(samples::invalid());
                }
                for bar in &mut song.order[..song.bars] {
                    *bar = samples::read(&mut input)?;
                    if bar
                        .iter()
                        .any(|&v| v != EMPTY && v as usize >= SCENES * CLIP_BARS)
                    {
                        return Err(samples::invalid());
                    }
                }
                let mut budget = samples::SAMPLE_BUDGET;
                for clip in song.clips.iter_mut().flatten() {
                    [clip.bars] = samples::read(&mut input)?;
                    if !(1..=CLIP_BARS as u8).contains(&clip.bars) {
                        return Err(samples::invalid());
                    }
                    clip.steps = samples::read(&mut input)?;
                    for lane in &mut clip.velocity {
                        *lane = samples::read(&mut input)?;
                        if lane.iter().any(|&v| v > 127) {
                            return Err(samples::invalid());
                        }
                    }
                    for lane in &mut clip.duration {
                        *lane = samples::read(&mut input)?;
                        if lane.iter().any(|&v| v as usize > CLIP_STEPS) {
                            return Err(samples::invalid());
                        }
                    }
                    clip.audio = Sample::decode(&mut input, &mut budget)?;
                    if &version == b"LITEENABL2" {
                        let [warp] = samples::read(&mut input)?;
                        if warp > 1 {
                            return Err(samples::invalid());
                        }
                        clip.warp = warp == 1;
                        for lane in &mut clip.pitch {
                            *lane = samples::read(&mut input)?;
                            if lane.iter().any(|&note| note > 128) {
                                return Err(samples::invalid());
                            }
                        }
                        for lane in &mut clip.onset {
                            *lane = samples::read(&mut input)?;
                        }
                    }
                }
                for drum in &mut song.drum_samples {
                    *drum = Sample::decode(&mut input, &mut budget)?;
                }
                if &version != b"LOOPLIGHT2" {
                    song.studio = Studio::read(&mut input)?;
                }
                if &version == b"LITEENABL2" {
                    let flags = samples::read::<SCENES>(&mut input)?;
                    if flags.iter().any(|&v| v > 1) {
                        return Err(samples::invalid());
                    }
                    song.follow = flags.map(|v| v != 0);
                }
                if input.read(&mut [0])? != 0 {
                    return Err(samples::invalid());
                }
            }
            _ => return Err(samples::invalid()),
        }
        Ok(song)
    }
}

#[derive(Clone)]
pub struct Playback {
    pub song: Project,
    pub scene: [usize; 4],
    pub launch: [u64; 4],
    pub playing: bool,
    pub arrangement: bool,
    pub restart: u64,
    pub recording: bool,
    pub keys: u64,
    pub midi_notes: [u8; 128],
    pub midi_generation: u64,
    pub wheel_revision: u64,
    pub count_in: Option<(std::time::Instant, u16)>,
    pub pitch_bend: i16,
    pub modulation: u8,
    pub key_base: u8,
    pub key_track: usize,
    pub key_preset: Option<u8>,
    pub solo: u8,
}
impl Playback {
    pub fn held_notes(&self) -> u128 {
        let hardware = self
            .midi_notes
            .iter()
            .enumerate()
            .fold(0, |mask, (note, &vel)| {
                if vel == 0 {
                    mask
                } else {
                    mask | 1_u128 << note
                }
            });
        hardware | (u128::from(self.keys) << self.key_base)
    }

    pub fn new(song: Project) -> Self {
        Self {
            song,
            scene: [0; 4],
            launch: [0; 4],
            recording: false,
            keys: 0,
            midi_notes: [0; 128],
            midi_generation: 0,
            wheel_revision: 0,
            count_in: None,
            pitch_bend: 0,
            modulation: 0,
            key_base: 48,
            key_track: 2,
            key_preset: None,
            solo: 0,
            playing: false,
            arrangement: false,
            restart: 0,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    midi: u8,
    age: f32,
    length: f32,
    gate: f32,
    synth: Synth,
    drum: DrumVoice,
    last: [f32; 2],
    tail: [f32; 2],
    preset: u8,
    gain: f32,
    speed: f32,
}
pub struct Engine {
    current: Playback,
    active: ArrangementBar,
    launch: [u64; 4],
    drum_strikes: [usize; 8],
    pub recorded_bar: Option<ArrangementBar>,
    audio_position: [f64; 4],
    pub clip_steps: [usize; 4],
    voices: [[Voice; 8]; 4],
    rate: f32,
    next_step: f64,
    step: usize,
    bar: usize,
    bank: &'static Instruments,
    master_gain: f32,
    recovery: f32,
    declick: f32,
    last_tracks: [[f32; 2]; 4],
    track_tails: [[f32; 2]; 4],
    pub position: usize,
    keyboard: [Voice; 128],
    keyboard_mask: u128,
    automation: [f32; 13],
    smoothed_automation: [f32; 13],
    smooth_controls: bool,
    control_alpha: f32,
    pub meters: [[f32; 2]; 6],
    echo: Vec<[[f32; 2]; 4]>,
    echo_position: usize,
}
impl Engine {
    pub fn new(rate: u32) -> Self {
        Self {
            current: Playback::new(Project::blank()),
            active: [EMPTY; 4],
            launch: [0; 4],
            recorded_bar: None,
            drum_strikes: [0; 8],
            audio_position: [0.; 4],
            clip_steps: [0; 4],
            voices: [[Voice::default(); 8]; 4],
            rate: rate as f32,
            next_step: 0.,
            step: 0,
            bar: 0,
            bank: instruments(),
            master_gain: 0.86,
            recovery: 1. - (-1. / (0.085 * rate as f32)).exp(),
            declick: (-1. / (0.0015 * rate as f32)).exp(),
            last_tracks: [[0.; 2]; 4],
            track_tails: [[0.; 2]; 4],
            position: 0,
            keyboard: [Voice::default(); 128],
            keyboard_mask: 0,
            automation: [1.; 13],
            smoothed_automation: [1.; 13],
            smooth_controls: false,
            control_alpha: 1. - (-1. / (0.008 * rate as f32)).exp(),
            meters: [[0.; 2]; 6],
            echo: vec![[[0.; 2]; 4]; (rate as usize * 3 / 10).max(1)],
            echo_position: 0,
        }
    }
    pub fn update(&mut self, state: Playback) {
        if state.restart != self.current.restart
            || state.playing != self.current.playing
            || state.arrangement != self.current.arrangement
        {
            self.voices = [[Voice::default(); 8]; 4];
            self.drum_strikes = [0; 8];
            self.next_step = 0.;
            self.smooth_controls = false;
            self.master_gain = 0.86;
            self.echo.fill([[0.; 2]; 4]);
            self.echo_position = 0;
            self.last_tracks = [[0.; 2]; 4];
            self.track_tails = [[0.; 2]; 4];
            self.step = 0;
            self.bar = 0;
            self.position = 0;
            self.active = [EMPTY; 4];
            self.clip_steps = [0; 4];
        }
        let track = state.key_track.max(1);
        let patch = state.key_preset.unwrap_or(state.song.preset[track]);
        let old_track = self.current.key_track.max(1);
        let old_patch = self
            .current
            .key_preset
            .unwrap_or(self.current.song.preset[old_track]);
        let previous = if patch == old_patch && self.current.key_track == state.key_track {
            self.keyboard_mask
        } else {
            0
        };
        let held_notes = state.held_notes();
        let pitch = 2_f32.powf(f32::from(state.pitch_bend.clamp(-8192, 8191)) / (8192. * 6.));
        let modulation = f32::from(state.modulation.min(127)) / 127.;
        for (note, voice) in self.keyboard.iter_mut().enumerate() {
            let held = held_notes & (1 << note) != 0;
            let was_held = previous & (1 << note) != 0;
            if held && !was_held {
                let hz = 440. * 2_f32.powf((note as f32 - 69.) / 12.);
                let velocity = f32::from(if state.midi_notes[note] != 0 {
                    state.midi_notes[note]
                } else {
                    108
                }) / 127.;
                *voice = Voice {
                    gain: velocity,
                    synth: Synth::new(track, patch, hz, self.rate, 60., velocity),
                    preset: patch,
                    gate: f32::INFINITY,
                    length: f32::INFINITY,
                    ..Voice::default()
                };
            } else if state.key_track != self.current.key_track && !held {
                *voice = Voice::default();
            } else if !held && voice.gate.is_infinite() {
                voice.gate = voice.age;
                voice.length =
                    voice.age + Synth::release(self.current.key_track.max(1), voice.preset);
            }
            if voice.age < voice.length {
                voice.synth.set_expression(pitch, modulation);
            }
        }
        self.keyboard_mask = held_notes;
        self.current = state;
        let pos = self.position.min(self.current.song.bars * STEPS - 1);
        self.set_mix_targets(pos / STEPS, (pos % STEPS) as f32 / STEPS as f32);
    }
    pub fn apply_midi(&mut self, keys: &mut crate::midi::Keys, event: crate::midi::Event) {
        let mut state = self.current.clone();
        keys.apply(
            event,
            &mut state.midi_notes,
            &mut state.pitch_bend,
            &mut state.modulation,
        );
        // A repeated note-on is a new attack even if the controller omitted note-off.
        if let crate::midi::Event::Note(_, note, velocity) = event {
            if velocity != 0 {
                self.keyboard_mask &= !(1_u128 << note);
            }
        }
        self.update(state);
    }

    pub fn merge_midi_state(&self, update: &mut Playback) {
        if update.midi_generation == self.current.midi_generation {
            update.midi_notes = self.current.midi_notes;
            if update.wheel_revision == self.current.wheel_revision {
                update.pitch_bend = self.current.pitch_bend;
                update.modulation = self.current.modulation;
            }
        } else {
            update.midi_notes = [0; 128];
        }
    }

    pub fn scene_mask(&self) -> usize {
        self.active
            .iter()
            .enumerate()
            .map(|(track, &value)| {
                let scene = if value == EMPTY { 4 } else { source(value).0 };
                scene << (track * 3)
            })
            .sum()
    }
    fn set_mix_targets(&mut self, bar: usize, fraction: f32) {
        let song = &self.current.song;
        self.automation = array::from_fn(|channel| {
            let initial = match channel {
                0..=3 => song.volume[channel],
                4 => song.studio.master,
                5..=8 => song.studio.pan[channel - 5],
                _ => song.studio.send[channel - 9],
            };
            if self.current.arrangement && self.current.playing {
                song.studio.gain(bar, fraction, channel, initial, song.bars)
            } else {
                f32::from(initial) / 100.
            }
        });
        if !self.smooth_controls {
            self.smoothed_automation = self.automation;
            self.smooth_controls = true;
        }
    }

    fn trigger_step(&mut self) {
        let song = &self.current.song;
        let step_seconds = 15. / f64::from(song.bpm);
        if self.step == 0 {
            let previous = self.active;
            if self.current.arrangement {
                self.active = song.order[self.bar % song.bars];
            } else {
                for (track, active) in self.active.iter_mut().enumerate() {
                    let scene = self.current.scene[track];
                    let bars = song.clip_bars(scene, track);
                    let phase = if *active == EMPTY
                        || source(*active).0 != scene
                        || self.launch[track] != self.current.launch[track]
                    {
                        0
                    } else {
                        (source(*active).1 + 1) % bars
                    };
                    *active = placement(scene, phase);
                }
                self.launch = self.current.launch;
                if self.current.recording {
                    self.recorded_bar = Some(self.active);
                }
            }
            for (track, &value) in self.active.iter().enumerate() {
                self.audio_position[track] = if value == EMPTY {
                    0.
                } else {
                    source(value).1 as f64 * step_seconds * STEPS as f64
                };
                let continues_clip = value != EMPTY
                    && previous[track] != EMPTY
                    && source(previous[track]).0 == source(value).0
                    && source(previous[track]).1 + 1 == source(value).1;
                if !continues_clip {
                    self.voices[track] = [Voice::default(); 8];
                    self.track_tails[track] = self.last_tracks[track];
                }
            }
        }
        self.position = self.bar % song.bars * STEPS + self.step;
        let bar = self.bar % song.bars;
        let fraction = self.step as f32 / STEPS as f32;
        self.set_mix_targets(bar, fraction);
        let song = &self.current.song;
        let beat = 60. / song.bpm as f32;
        for (track, voices) in self.voices.iter_mut().enumerate() {
            let value = self.active[track];
            if value == EMPTY {
                continue;
            }
            let (scene, phase) = source(value);
            let clip = &song.clips[scene][track];
            if phase >= song.clip_bars(scene, track) || clip.audio.is_some() {
                continue;
            }
            let offset = if self.current.arrangement {
                song.studio.offset[bar][track] as usize
            } else {
                0
            };
            let Some(local) = self.step.checked_sub(offset) else {
                continue;
            };
            if self.current.arrangement && local >= song.studio.length[bar][track] as usize {
                continue;
            }
            let step = phase * STEPS + local;
            self.clip_steps[track] = step;
            let follow = song.follow[scene] && (track == 1 || track == 3);
            let generated = if follow {
                crate::studio::follow_note(&song.clips[scene][2], step, track, song.studio.key)
            } else {
                None
            };
            let mask = if follow {
                u8::from(generated.is_some())
            } else {
                clip.steps[step]
            };
            if track == 0 && mask & 12 == 4 {
                let open_hat = &mut voices[3];
                open_hat.tail = open_hat.last;
                open_hat.last = [0.; 2];
                open_hat.length = 0.;
            }
            for (lane, voice) in voices.iter_mut().enumerate() {
                if mask & (1 << lane) == 0 {
                    continue;
                }
                let midi = if let Some(note) = generated {
                    note
                } else if track == 0 {
                    0
                } else {
                    clip.pitch[step][lane]
                        .checked_sub(1)
                        .unwrap_or([0, 36, 48, 60][track] + SCALE[lane] + song.studio.key)
                };
                let duration = if follow {
                    if track == 1 {
                        3
                    } else {
                        1
                    }
                } else {
                    clip.duration[step][lane]
                };
                let velocity = if follow {
                    if track == 1 {
                        83
                    } else {
                        67
                    }
                } else {
                    clip.velocity[step][lane]
                };
                let preset = song.preset[track];
                let gain = if velocity == 0 {
                    1.
                } else {
                    velocity as f32 / 100.
                };
                let gate = if duration == 0 {
                    beat * [0., 0.46, 1.1, 0.52][track]
                } else {
                    duration as f32 * step_seconds as f32
                };
                let hz = 440. * 2_f32.powf((midi as f32 - 69.) / 12.);
                let mut drum = DrumVoice::default();
                let length = if track != 0 {
                    gate + Synth::release(track, preset)
                } else if let Some(sample) = &song.drum_samples[lane] {
                    sample.duration()
                } else {
                    drum = DrumVoice::new(preset, lane, self.drum_strikes[lane], gain, self.bank);
                    self.drum_strikes[lane] = self.drum_strikes[lane].wrapping_add(1);
                    drum.duration
                };
                let speed = if track == 0 {
                    let source = song.studio.drum_source[lane];
                    let imported = song.drum_samples[lane].is_some();
                    let detected = f32::from(song.studio.drum_hz[lane]) / 10.;
                    let model = crate::instruments::drum_fundamental(preset, lane);
                    let anchor = if imported && detected > 0. {
                        detected
                    } else {
                        model
                    };
                    let base = if source < 12 {
                        let anchor_midi = (69. + 12. * (anchor / 440.).log2()).round();
                        let nearest = f32::from(source)
                            + 12. * ((anchor_midi - f32::from(source)) / 12.).round();
                        440. * 2_f32.powf((nearest - 69.) / 12.)
                    } else {
                        anchor
                    };
                    if imported && detected == 0. && source == 255 {
                        1.
                    } else {
                        studio::drum_speed(base, song.studio.key, song.studio.drum_target[lane])
                    }
                } else {
                    1.
                };
                *voice = Voice {
                    age: if follow {
                        0.
                    } else {
                        -f32::from(clip.onset[step][lane]) / 256. * step_seconds as f32
                    },
                    midi,
                    speed,
                    preset,
                    gain,
                    gate,
                    length,
                    drum,
                    tail: voice.last,
                    synth: if track == 0 {
                        Synth::default()
                    } else {
                        Synth::new(track, preset, hz, self.rate, gate, gain)
                    },
                    ..Voice::default()
                };
            }
        }
        self.step += 1;
        if self.step == STEPS {
            self.step = 0;
            self.bar = (self.bar + 1) % song.bars;
        }
        self.next_step += f64::from(self.rate) * step_seconds;
    }
    /// Held pitches from the Chords track, excluding release tails and inactive cells.
    /// Bit zero represents MIDI C3 so project-key changes do not rename ringing voices.
    pub fn held_chord(&self) -> u128 {
        let track = 2;
        let song = &self.current.song;
        let value = self.active[track];
        if !self.current.playing
            || value == EMPTY
            || song.mute[track]
            || self.current.solo != 0 && self.current.solo & (1 << track) == 0
        {
            return 0;
        }
        let (scene, phase) = source(value);
        let clip = &song.clips[scene][track];
        if clip.audio.is_some() || phase >= usize::from(clip.bars) {
            return 0;
        }
        if self.current.arrangement {
            let bar = self.position / STEPS;
            let local = self.position % STEPS;
            let offset = usize::from(song.studio.offset[bar][track]);
            if local < offset || local >= offset + usize::from(song.studio.length[bar][track]) {
                return 0;
            }
        }
        self.voices[track]
            .iter()
            .filter(|v| v.age >= 0. && v.age < v.gate)
            .fold(0, |mask, voice| mask | 1_u128 << voice.midi)
    }

    pub fn frame(&mut self) -> [f32; 2] {
        self.mix_frame().1
    }
    fn mix_frame(&mut self) -> ([[f32; 2]; 4], [f32; 2]) {
        if self.current.playing {
            if self.next_step <= 0. {
                self.trigger_step();
            }
            self.next_step -= 1.;
        }
        for (current, target) in self.smoothed_automation.iter_mut().zip(self.automation) {
            *current += (target - *current) * self.control_alpha;
        }
        let mut tracks = [[0.; 2]; 4];
        let song = &self.current.song;
        for (track, voices) in self.voices.iter_mut().enumerate() {
            tracks[track] = self.track_tails[track];
            self.track_tails[track] = decay_tail(self.track_tails[track], self.declick);
            self.last_tracks[track] = [0.; 2];
            if !self.current.playing || self.active[track] == EMPTY {
                tracks[track] = [0.; 2];
                continue;
            }
            let (scene, phase) = source(self.active[track]);
            let clip = &song.clips[scene][track];
            if phase >= song.clip_bars(scene, track) {
                tracks[track] = [0.; 2];
                continue;
            }
            let bar = self.position / STEPS;
            let offset = song.studio.offset[bar][track] as usize;
            let local = self.position % STEPS;
            let delayed = self.current.arrangement
                && (local < offset || local >= offset + song.studio.length[bar][track] as usize);
            let signal = if delayed {
                [0.; 2]
            } else if let Some(sample) = &clip.audio {
                let output = if clip.warp {
                    sample.warped_at(
                        self.audio_position[track],
                        f64::from(clip.bars) * 240. / f64::from(song.bpm),
                    )
                } else {
                    sample.at(self.audio_position[track])
                };
                self.audio_position[track] += 1. / f64::from(self.rate);
                output
            } else {
                let mut stereo = [0.; 2];
                for (lane, voice) in voices.iter_mut().enumerate() {
                    let hit = if voice.age < 0. {
                        voice.age += 1. / self.rate;
                        [0.; 2]
                    } else if voice.age < voice.length {
                        let result = match (track, &song.drum_samples[lane]) {
                            (0, Some(sample)) => sample
                                .at(f64::from(voice.age))
                                .map(|sample| sample * voice.gain),
                            (0, None) => {
                                let quiet = (voice.gain / 0.25).min(1.);
                                voice
                                    .drum
                                    .frame(self.bank, voice.preset, lane, voice.age)
                                    .map(|sample| sample * quiet)
                            }
                            _ => voice
                                .synth
                                .frame(self.bank, track, voice.preset, voice.age, voice.gate)
                                .map(|sample| sample * voice.gain),
                        };
                        voice.age += voice.speed / self.rate;
                        result
                    } else {
                        [0.; 2]
                    };
                    voice.last = array::from_fn(|ch| hit[ch] + voice.tail[ch]);
                    voice.tail = decay_tail(voice.tail, self.declick);
                    for (ch, sample) in stereo.iter_mut().enumerate() {
                        *sample += voice.last[ch];
                    }
                }
                stereo
            };
            // Muting is a mixer operation: keep sample cursors and envelopes on the transport timeline.
            if song.mute[track] || self.current.solo != 0 && self.current.solo & (1 << track) == 0 {
                tracks[track] = [0.; 2];
                continue;
            }
            let gain = self.smoothed_automation[track]
                * if song.studio.route[track] != 0 {
                    song.studio.subgroup as f32 / 100.
                } else {
                    1.
                };
            let pan = self.smoothed_automation[track + 5] * 2. - 1.;
            let current = [signal[0] * gain * (1. - pan), signal[1] * gain * (1. + pan)];
            for ch in 0..2 {
                tracks[track][ch] += current[ch];
            }
            self.last_tracks[track] = tracks[track];
        }
        let key_track = self.current.key_track.max(1);
        let keyboard_audible = !song.mute[key_track]
            && (self.current.solo == 0 || self.current.solo & (1 << key_track) != 0);
        let (level, pan) = (
            self.smoothed_automation[key_track],
            self.smoothed_automation[key_track + 5],
        );
        let group = if song.studio.route[key_track] == 0 {
            1.
        } else {
            f32::from(song.studio.subgroup) / 100.
        };
        let gains = [(1. - pan) * 2., pan * 2.].map(|side| side * level * group * 0.58);
        for voice in &mut self.keyboard {
            if voice.age >= voice.length {
                continue;
            }
            let frame =
                voice
                    .synth
                    .frame(self.bank, key_track, voice.preset, voice.age, voice.gate);
            voice.age += 1. / self.rate;
            // Keep held age finite and precise so even very long notes can release.
            if voice.gate.is_infinite() {
                voice.age = voice.age.min(30.);
            }
            if keyboard_audible {
                for ch in 0..2 {
                    tracks[key_track][ch] += frame[ch] * voice.gain * gains[ch];
                }
            }
        }
        // Group meter shows the dry subgroup output before master gain and echo.
        let group_meter: [f32; 2] = array::from_fn(|ch| {
            tracks
                .iter()
                .enumerate()
                .filter(|(track, _)| song.studio.route[*track] != 0)
                .map(|(_, stereo)| stereo[ch])
                .sum()
        });
        // Separate delay histories keep exported stems aligned and summable.
        for (channel, track) in tracks.iter_mut().enumerate() {
            let delayed = &mut self.echo[self.echo_position][channel];
            if song.mute[channel]
                || self.current.solo != 0 && self.current.solo & (1 << channel) == 0
            {
                *delayed = [0.; 2];
                continue;
            }
            let send = self.smoothed_automation[channel + 9];
            let returned = song.studio.return_level as f32 * 0.01;
            for ch in 0..2 {
                let dry = track[ch];
                track[ch] += delayed[ch] * returned;
                delayed[ch] = dry * send + delayed[ch] * 0.27;
            }
        }
        self.echo_position = (self.echo_position + 1) % self.echo.len();
        let master = self.smoothed_automation[4];
        if master != 1. {
            for stereo in &mut tracks {
                *stereo = stereo.map(|x| x * master);
            }
        }
        let raw: [f32; 2] = array::from_fn(|c| tracks.iter().map(|stereo| stereo[c]).sum());
        // Shared peak control preserves stereo balance and keeps the stems summable.
        let peak = tracks
            .iter()
            .flatten()
            .chain(raw.iter())
            .fold(0_f32, |p, s| p.max(s.abs()));
        let target = (0.94 / peak.max(0.001)).min(0.86);
        self.master_gain = target.min(self.master_gain + (0.86 - self.master_gain) * self.recovery);
        for stereo in &mut tracks {
            *stereo = stereo.map(|sample| sample * self.master_gain);
        }
        let mix = raw.map(|sample| sample * self.master_gain);
        self.meters = [tracks[0], tracks[1], tracks[2], tracks[3], mix, group_meter];
        (tracks, mix)
    }
}
fn decay_tail(tail: [f32; 2], coefficient: f32) -> [f32; 2] {
    tail.map(|sample| {
        if sample.abs() > 0.00001 {
            sample * coefficient
        } else {
            0.
        }
    })
}
const WAV_SPEC: hound::WavSpec = hound::WavSpec {
    channels: 2,
    sample_rate: 44_100,
    bits_per_sample: 16,
    sample_format: hound::SampleFormat::Int,
};

fn render(
    song: Project,
    mut write: impl FnMut([[f32; 2]; 4], [f32; 2], f32) -> Result<(), hound::Error>,
) -> Result<(), hound::Error> {
    let rate = WAV_SPEC.sample_rate;
    let frames = (f64::from(rate) * 240. * song.bars as f64 / f64::from(song.bpm)).ceil() as usize;
    let mut engine = Engine::new(rate);
    engine.update(Playback {
        playing: true,
        arrangement: true,
        ..Playback::new(song)
    });
    for i in 0..frames {
        let (tracks, mix) = engine.mix_frame();
        write(tracks, mix, ((frames - i) as f32 / 220.).min(1.))?;
    }
    Ok(())
}

fn write_then_replace<E: From<io::Error>>(
    path: &Path,
    write: impl FnOnce(&std::fs::File) -> Result<(), E>,
) -> Result<(), E> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_SAVE: AtomicU64 = AtomicU64::new(0);
    path.file_name().ok_or_else(samples::invalid)?;
    let (staged, file) = loop {
        let name = format!(
            ".lite-enable-live-{}-{}.tmp",
            std::process::id(),
            NEXT_SAVE.fetch_add(1, Ordering::Relaxed)
        );
        let staged = path.with_file_name(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
        {
            Ok(file) => break (staged, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };
    // Stage and sync a complete file before touching the destination. Close it before
    // renaming so the same order works on Windows as well as Unix.
    let result = write(&file).and_then(|()| file.sync_all().map_err(E::from));
    drop(file);
    let result = result.and_then(|()| std::fs::rename(&staged, path).map_err(E::from));
    if result.is_err() {
        let _ = std::fs::remove_file(staged);
    }
    result
}

pub fn export(song: Project, path: &Path) -> Result<(), hound::Error> {
    write_then_replace(path, |file| {
        let mut wav = hound::WavWriter::new(io::BufWriter::new(file), WAV_SPEC)?;
        render(song, |_, mix, fade| {
            for sample in mix {
                wav.write_sample((sample * fade * 32767.).round() as i16)?;
            }
            Ok(())
        })?;
        wav.finalize()
    })
}

pub fn export_stems(song: &Project, folder: &Path) -> Result<(), hound::Error> {
    // A new folder avoids replacing earlier exports or mixing stems from different renders.
    std::fs::create_dir(folder)?;
    let result = (|| {
        let mut writers = Vec::new();
        for (track, name) in TRACKS.iter().enumerate() {
            writers.push(hound::WavWriter::create(
                folder.join(format!("{:02}-{name}.wav", track + 1)),
                WAV_SPEC,
            )?);
        }
        render(song.clone(), |tracks, _, fade| {
            for (writer, stem) in writers.iter_mut().zip(tracks) {
                for sample in stem {
                    writer.write_sample((sample * fade * 32767.).round() as i16)?;
                }
            }
            Ok(())
        })?;
        for writer in writers {
            writer.finalize()?;
        }
        Ok(())
    })();
    if result.is_err() {
        for (i, name) in TRACKS.iter().enumerate() {
            let _ = std::fs::remove_file(folder.join(format!("{:02}-{name}.wav", i + 1)));
        }
        let _ = std::fs::remove_dir(folder);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "lite-enable-live-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn piano_roll_move_retains_expression_and_refuses_collisions() {
        let mut clip = Clip::default();
        clip.steps[3] = 1;
        clip.velocity[3][0] = 91;
        clip.duration[3][0] = 5;
        clip.onset[3][0] = 39;
        clip.pitch[3][0] = 61;
        assert!(clip.move_note((3, 0), (14, 2)));
        assert_eq!(clip.steps[3], 0);
        assert_eq!(clip.pitch[3][0], 0);
        assert_eq!(clip.velocity[14][2], 91);
        assert_eq!(clip.duration[14][2], 2);
        assert_eq!(clip.onset[14][2], 39);
        assert_eq!(clip.pitch[14][2], 64);
        clip.steps[12] = 1 << 2;
        assert!(!clip.move_note((14, 2), (12, 2)));
        assert_eq!(clip.steps[14], 1 << 2);
        assert!(!clip.move_note((14, 2), (16, 2)));
    }

    #[test]
    fn piano_roll_resize_stops_at_next_attack_or_clip_end() {
        let mut clip = Clip::default();
        clip.steps[3] = 2;
        clip.steps[7] = 2;
        assert!(clip.resize_note(3, 1, 20));
        assert_eq!(clip.note_end(3, 1), 7);
        assert_eq!(clip.duration[3][1], 4);
        assert!(clip.resize_note(7, 1, 64));
        assert_eq!(clip.duration[7][1], 9);
        assert!(clip.resize_note(3, 1, 0));
        assert_eq!(clip.duration[3][1], 1);
        assert!(!clip.resize_note(4, 1, 2));
    }

    #[test]
    fn journal_captures_quantized_independent_launches_and_clip_phases() {
        let mut song = Project::demo();
        song.bpm = 120;
        song.clips[0][0].bars = 2;
        song.clips[0][1].bars = 3;
        let mut state = Playback {
            playing: true,
            recording: true,
            ..Playback::new(song)
        };
        let mut engine = Engine::new(8000);
        engine.update(state.clone());
        engine.frame();
        assert_eq!(engine.recorded_bar.take(), Some([0, 0, 0, 0]));
        state.scene[2] = 2;
        state.launch[2] += 1;
        engine.update(state.clone());
        for _ in 1..16_000 {
            engine.frame();
        }
        assert_eq!(engine.recorded_bar, None);
        engine.frame();
        let captured = engine.recorded_bar.take().unwrap();
        assert_eq!(captured, [1, 1, placement(2, 0), 0]);
        state.launch[0] += 1;
        engine.update(state.clone());
        for _ in 16_001..=32_000 {
            engine.frame();
        }
        assert_eq!(engine.recorded_bar.take(), Some([0, 2, placement(2, 0), 0]));
        state.song.bars = 2;
        state.song.order[1] = captured;
        state.arrangement = true;
        state.recording = false;
        engine.update(state);
        for _ in 0..=16_000 {
            engine.frame();
        }
        assert_eq!(engine.active, captured);
        assert_eq!(engine.clip_steps[0], STEPS);
    }

    #[test]
    fn legacy_project_migrates_and_new_project_embeds_samples() {
        let temp = Temp::new();
        let project = temp.0.join("take.lite-enable-live");
        let audio = temp.0.join("kick.wav");
        let mut old = b"LOOPLIGHT1".to_vec();
        old.extend(120_u16.to_le_bytes());
        old.extend([0, 1, 2, 0, 100, 80, 70, 60, 0, 0, 0, 1]);
        let mut old_notes = [0; 256];
        old_notes[16] = 1;
        old.extend(old_notes);
        old.extend([0, 3]);
        fs::write(&project, old).unwrap();
        let mut song = Project::load(&project).unwrap();
        assert_eq!(song.order[1], [placement(3, 0); 4]);
        assert_eq!(song.clips[0][1].steps[0], 1);
        assert!(song.mute[3]);
        assert_eq!(song.preset, [0, 1, 2, 0]);
        song.preset = [9, 7, 6, 5];
        let mut writer = hound::WavWriter::create(&audio, WAV_SPEC).unwrap();
        for _ in 0..50 {
            writer.write_sample(20_000_i16).unwrap();
            writer.write_sample(-20_000_i16).unwrap();
        }
        writer.finalize().unwrap();
        let sample = Sample::load(&audio).unwrap();
        song.clips[0][1].bars = 3;
        song.clips[0][1].steps[32] = 1;
        song.clips[0][1].velocity[32][0] = 43;
        song.clips[0][1].duration[32][0] = 6;
        song.clips[0][2].audio = Some(sample.clone());
        song.order[1] = [placement(0, 0), placement(0, 2), EMPTY, EMPTY];
        song.drum_samples[0] = Some(sample);
        song.save(&project).unwrap();
        fs::remove_file(audio).unwrap();
        let restored = Project::load(&project).unwrap();
        assert_eq!(restored.preset, [9, 7, 6, 5]);
        assert_eq!(restored.sample_count(), 100);
        assert_eq!(restored.clips[0][1].bars, 3);
        assert_eq!(restored.clips[0][1].velocity[32][0], 43);
        assert_eq!(restored.clips[0][1].duration[32][0], 6);
        assert_eq!(restored.order, song.order);
        let mut sample_song = restored.clone();
        sample_song.order[0] = [EMPTY, EMPTY, placement(0, 0), EMPTY];
        let mut engine = Engine::new(44_100);
        engine.update(Playback {
            playing: true,
            arrangement: true,
            ..Playback::new(sample_song)
        });
        let audio = engine.frame();
        assert!(audio[0] > 0. && audio[1] < 0.);
        let mut drum_song = restored;
        drum_song.order[0] = [placement(0, 0), EMPTY, EMPTY, EMPTY];
        drum_song.clips[0][0].steps[0] = 1;
        engine.update(Playback {
            playing: true,
            arrangement: true,
            restart: 1,
            ..Playback::new(drum_song)
        });
        let hit = engine.frame();
        assert!(hit[0] > 0. && hit[1] < 0.);
        let mut bytes = fs::read(&project).unwrap();
        bytes.push(1);
        fs::write(&project, bytes).unwrap();
        assert!(Project::load(&project).is_err());
    }

    #[test]
    fn performance_projects_keep_clip_edits_and_follow_settings() {
        let temp = Temp::new();
        let path = temp.0.join("performance.lite-enable-live");
        let mut song = Project::blank();
        song.follow[3] = true;
        song.clips[1][2].warp = true;
        song.clips[2][1].onset[2][1] = 174;
        song.clips[2][1].pitch[2][1] = 68;
        song.save(&path).unwrap();
        let read = Project::load(&path).unwrap();
        assert!(read.follow[3] && read.clips[1][2].warp);
        assert_eq!(read.clips[2][1].onset[2][1], 174);
        assert_eq!(read.clips[2][1].pitch[2][1], 68);
    }

    #[test]
    fn timed_input_retriggers_and_releases_a_voice() {
        let mut engine = Engine::new(8000);
        let mut keys = crate::midi::Keys::default();
        engine.apply_midi(&mut keys, crate::midi::Event::Note(0, 48, 100));
        for _ in 0..20 {
            engine.frame();
        }
        assert!(engine.keyboard[48].age > 0.);
        engine.apply_midi(&mut keys, crate::midi::Event::Note(0, 48, 76));
        assert_eq!(engine.keyboard[48].age, 0.);
        engine.frame();
        engine.apply_midi(&mut keys, crate::midi::Event::Note(0, 48, 0));
        assert!(engine.keyboard[48].gate.is_finite());
    }

    #[test]
    fn mute_advances_the_audio_cursor() {
        let mut song = Project::blank();
        song.clips[0][0].audio = Some(Sample::recorded(8000, vec![[1000; 2]; 8000]));
        let mut playback = Playback::new(song);
        playback.playing = true;
        playback.song.mute[0] = true;
        let mut engine = Engine::new(8000);
        engine.update(playback.clone());
        for _ in 0..512 {
            assert_eq!(engine.frame(), [0.; 2]);
        }
        assert!((engine.audio_position[0] - 512. / 8000.).abs() < 1e-10);
        playback.song.mute[0] = false;
        engine.update(playback);
        assert!(engine.frame()[0] > 0.);
    }

    #[test]
    fn save_replaces_valid_project_and_cleans_failed_install() {
        let temp = Temp::new();
        let path = temp.0.join("song.lite-enable-live");
        let mut song = Project::blank();
        song.save(&path).unwrap();
        song.bpm = 130;
        song.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap().bpm, 130);
        let result = write_then_replace(&path, |mut file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("simulated write failure"))
        });
        assert!(result.is_err());
        assert_eq!(Project::load(&path).unwrap().bpm, 130);
        let directory = temp.0.join("existing-directory");
        fs::create_dir(&directory).unwrap();
        assert!(song.save(&directory).is_err());
        assert!(directory.is_dir());
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 2);
    }

    #[test]
    fn midi_uses_absolute_pitch_and_expressive_velocity() {
        let mut playback = Playback::new(Project::blank());
        playback.midi_notes[36] = 64;
        playback.keys = 1;
        assert_eq!(playback.held_notes(), 1_u128 << 36 | 1_u128 << 48);
        let mut plain = Engine::new(8000);
        let mut expressive = Engine::new(8000);
        plain.update(playback.clone());
        expressive.update(playback.clone());
        assert_eq!(plain.keyboard[36].gain, 64. / 127.);
        for _ in 0..256 {
            assert_eq!(plain.frame(), expressive.frame());
        }
        playback.pitch_bend = 8191;
        playback.modulation = 127;
        expressive.update(playback.clone());
        assert!((0..256).any(|_| plain.frame() != expressive.frame()));
        playback.key_base = 60;
        playback.keys = 0;
        expressive.update(playback);
        assert_eq!(expressive.keyboard_mask, 1_u128 << 36);
        assert!(expressive.keyboard[36].gate.is_infinite());
    }

    #[test]
    fn keyboard_override_revoices_held_notes_without_editing_track_preset() {
        let mut state = Playback::new(Project::blank());
        let mut engine = Engine::new(8000);
        state.keys = 1;
        engine.update(state.clone());
        assert_eq!(engine.keyboard[48].preset, 0);
        state.key_preset = Some(3);
        engine.update(state.clone());
        assert_eq!(engine.keyboard[48].preset, 3);
        assert_eq!(engine.current.song.preset[2], 0);
        for _ in 0..400 {
            engine.frame();
        }
        state.keys = 0;
        engine.update(state);
        assert!(engine.keyboard[48].length < 1.);
    }

    #[test]
    fn chord_readout_uses_held_voices_and_follows_track_controls() {
        let mut song = Project::blank();
        song.bpm = 120;
        song.studio.key = 2;
        let clip = &mut song.clips[0][2];
        clip.steps[0] = 0b10101;
        for lane in [0, 2, 4] {
            clip.duration[0][lane] = 1;
        }
        let mut playback = Playback {
            playing: true,
            ..Playback::new(song)
        };
        let mut engine = Engine::new(8000);
        engine.update(playback.clone());
        engine.frame();
        assert_eq!(
            studio::chord_notes(engine.held_chord(), 0).as_deref(),
            Some("Dm")
        );
        playback.solo = 1;
        engine.update(playback.clone());
        assert_eq!(engine.held_chord(), 0);
        playback.solo = 4;
        engine.update(playback.clone());
        assert_eq!(
            studio::chord_notes(engine.held_chord(), 0).as_deref(),
            Some("Dm")
        );
        for _ in 0..1010 {
            engine.frame();
        }
        assert_eq!(engine.held_chord(), 0);
        playback.playing = false;
        engine.update(playback);
        assert_eq!(engine.held_chord(), 0);
    }

    #[test]
    fn arrangement_respects_offset_length_and_subgroup() {
        let mut song = Project::blank();
        song.bpm = 120;
        song.order[0] = [placement(0, 0), EMPTY, EMPTY, EMPTY];
        song.clips[0][0].audio = Some(Sample::recorded(8000, vec![[12000; 2]; 8000]));
        song.studio.offset[0][0] = 2;
        song.studio.length[0][0] = 2;
        song.studio.route[0] = 1;
        song.studio.subgroup = 50;
        let mut engine = Engine::new(8000);
        engine.update(Playback {
            playing: true,
            arrangement: true,
            ..Playback::new(song)
        });
        for _ in 0..2000 {
            assert_eq!(engine.frame(), [0.; 2]);
        }
        for _ in 2000..4000 {
            assert!((engine.frame()[0] - 0.126).abs() < 0.01);
            assert!(engine.meters[5][0] > 0.);
        }
        assert_eq!(engine.frame(), [0.; 2]);
    }

    #[test]
    fn rendered_stems_sum_to_mix_with_pcm_rounding() {
        let temp = Temp::new();
        let mut song = Project::demo();
        song.bars = 1;
        song.order[0] = [placement(2, 0); 4];
        song.bpm = 240;
        let mix = temp.0.join("mix.wav");
        let folder = temp.0.join("stems");
        export(song.clone(), &mix).unwrap();
        export_stems(&song, &folder).unwrap();
        assert!(export_stems(&song, &folder).is_err());
        let read = |path| {
            hound::WavReader::open(path)
                .unwrap()
                .into_samples::<i16>()
                .map(|s| i32::from(s.unwrap()))
                .collect::<Vec<_>>()
        };
        let mix = read(mix);
        let stems = TRACKS
            .iter()
            .enumerate()
            .map(|(i, name)| read(folder.join(format!("{:02}-{name}.wav", i + 1))))
            .collect::<Vec<_>>();
        assert!(stems
            .iter()
            .all(|s| s.len() == mix.len() && s.iter().any(|&sample| sample != 0)));
        assert!(mix
            .iter()
            .enumerate()
            .all(|(i, &sample)| (sample - stems.iter().map(|s| s[i]).sum::<i32>()).abs() <= 2));
    }
}
