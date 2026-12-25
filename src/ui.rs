use crate::midi;
use crate::performance::Take;
use crate::{audio::Capture, studio};
use crate::{
    audio::Monitor,
    engine::{
        self, Clip, Playback, Project, BANKS, CLIP_BARS, DRUMS, EMPTY, MAX_BARS, NOTES, SCENES,
        STEPS, TRACKS,
    },
    samples::{Sample, SAMPLE_BUDGET},
};
use fltk::{
    app, dialog, draw,
    enums::{Align, Color, Event, Font, Key},
    frame::Frame,
    prelude::*,
};
use std::time::Instant;
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::Ordering,
        mpsc::{self, SyncSender},
        Arc,
    },
};

const BG: u32 = 0x10151d;
const PANEL: u32 = 0x191f2a;
const TILE: u32 = 0x232d3a;
const INK: u32 = 0xeff4fb;
const DIM: u32 = 0xa8b8ca;
const MINT: u32 = 0x7be7c3;
const ACCENTS: [u32; 4] = [0xffa984, 0x7be7c3, 0xb6adff, 0x81c5ff];
const NAMES: [&str; SCENES] = ["Intro", "Groove", "Lift", "Outro"];

const KEY_INSTRUMENT: (i32, i32) = (153, 112);
const KEY_PRESET: (i32, i32) = (275, 154);
const VIEW_TABS: [(&str, i32, i32, usize); 4] = [
    ("Session", 28, 125, 0),
    ("Mixer", 157, 109, 1),
    ("Keyboard", 270, 118, 2),
    ("Drum tuning", 392, 125, 3),
];
const KEY_MENU_ROW: i32 = 22;

#[derive(Clone, Copy)]
enum KeyboardChoice {
    Instrument,
    Preset,
}

impl KeyboardChoice {
    fn column(self) -> (i32, i32) {
        match self {
            Self::Instrument => KEY_INSTRUMENT,
            Self::Preset => KEY_PRESET,
        }
    }
    fn names(self, track: usize) -> &'static [&'static str] {
        match self {
            Self::Instrument => &TRACKS[1..],
            Self::Preset => BANKS[track],
        }
    }
}

struct RollDrag {
    source: (usize, usize),
    anchor: (i32, i32),
    resize: bool,
    revision: u64,
    preview: Option<(Clip, (usize, usize))>,
}

#[derive(Clone, Copy)]
enum MixerControl {
    Fader,
    Level,
    Pan,
    Send,
    Return,
}

struct MixerDrag {
    channel: usize,
    control: MixerControl,
    changed: bool,
}

const ROLL_X: i32 = 144;
const ROLL_Y: i32 = 400;
const STEP_WIDTH: i32 = 44;
const LANE_HEIGHT: i32 = 20;
const FADER_TOP: i32 = 198;
const FADER_BOTTOM: i32 = 315;

fn fader_value(y: i32) -> u8 {
    ((FADER_BOTTOM - y.clamp(FADER_TOP, FADER_BOTTOM)) * 100 / (FADER_BOTTOM - FADER_TOP)) as u8
}

struct Ui {
    playback: Playback,
    view: usize,
    keyboard_docked: bool,
    keyboard_menu: Option<(KeyboardChoice, usize)>,
    typing: u64,
    mouse_note: Option<u8>,
    keyboard_drag: bool,
    wheel_drag: Option<bool>,
    midi_input: Option<midi::Input>,
    capture: Option<(Capture, usize, usize, Clip)>,
    tuning_pad: usize,
    automation_channel: usize,
    arrangement_copy: Option<(u8, u8, u8)>,
    preset_menu: Option<usize>,
    live_chord: u128,
    midi_take: Option<Take>,
    midi_snap: bool,
    work: Option<mpsc::Receiver<Result<FileResult, String>>>,
    project_revision: u64,
    work_revision: u64,
    track: usize,
    scene: usize,
    status: String,
    audio_status: String,
    clipboard: Option<Clip>,
    clip_page: usize,
    timeline_page: usize,
    note: Option<(usize, usize)>,
    roll_drag: Option<RollDrag>,
    mixer_drag: Option<MixerDrag>,
    drop_point: Option<(i32, i32)>,
    jam: Option<u64>,
    audio_ready: bool,
    clip_steps: usize,
    undo: Vec<Project>,
    tx: SyncSender<Playback>,
    pending: bool,
    monitor: Arc<Monitor>,
    export: Option<mpsc::Receiver<Result<String, String>>>,
    playhead: usize,
    active_scenes: usize,
}

impl Ui {
    fn publish(&mut self) {
        self.pending = matches!(
            self.tx.try_send(self.playback.clone()),
            Err(mpsc::TrySendError::Full(_))
        );
    }
    fn checkpoint(&mut self) {
        self.project_revision = self.project_revision.wrapping_add(1);
        if self.undo.len() == 64 {
            self.undo.remove(0);
        }
        self.undo.push(self.playback.song.clone());
    }
    fn undo(&mut self) {
        self.roll_drag = None;
        self.mixer_drag = None;
        if let Some(song) = self.undo.pop() {
            self.project_revision = self.project_revision.wrapping_add(1);
            self.playback.song = song;
            self.note = None;
            self.clip_page = 0;
            self.status = "Edit undone".into();
        }
    }
    fn replace(&mut self, song: Project) {
        self.checkpoint();
        self.playback = Playback {
            restart: self.playback.restart.wrapping_add(1),
            midi_notes: self.playback.midi_notes,
            midi_generation: self.playback.midi_generation,
            wheel_revision: self.playback.wheel_revision,
            pitch_bend: self.playback.pitch_bend,
            modulation: self.playback.modulation,
            ..Playback::new(song)
        };
        // Project replacement clears local input and edit buffers but keeps the attached MIDI input.
        self.typing = 0;
        self.mouse_note = None;
        self.keyboard_drag = false;
        self.wheel_drag = None;
        self.roll_drag = None;
        self.mixer_drag = None;
        self.clipboard = None;
        self.arrangement_copy = None;
        self.track = 0;
        self.scene = 0;
        self.clip_page = 0;
        self.timeline_page = 0;
        self.note = None;
    }
    fn stop(&mut self) {
        self.playback.playing = false;
        self.playback.recording = false;
    }
    fn record_jam(&mut self) {
        if self.jam.is_some() {
            self.stop();
            return;
        }
        if !self.audio_ready || self.monitor.failed.load(Ordering::Relaxed) {
            self.status = "Record Jam requires a working audio output".into();
            return;
        }
        self.playback.restart = self.playback.restart.wrapping_add(1).max(1);
        self.playback.arrangement = false;
        self.playback.playing = true;
        self.playback.recording = true;
        self.monitor.jam_count.store(0, Ordering::Release);
        if self.tx.try_send(self.playback.clone()).is_err() {
            self.stop();
            self.status = "Audio is busy · press Record Jam again".into();
            return;
        }
        self.jam = Some(self.playback.restart);
        self.status = "Recording · launch clips or scenes, then press Stop".into();
    }
    fn finish_jam(&mut self) -> bool {
        let Some(id) = self.jam else {
            return false;
        };
        let failed = self.monitor.failed.load(Ordering::Relaxed);
        if !failed && self.monitor.jam_finished.load(Ordering::Acquire) != id {
            return false;
        }
        self.jam = None;
        self.stop();
        let count = self.monitor.jam_count.load(Ordering::Acquire);
        if count != 0 {
            self.checkpoint();
            let song = &mut self.playback.song;
            song.bars = count;
            song.studio.offset = [[0; 4]; MAX_BARS];
            song.studio.length = [[STEPS as u8; 4]; MAX_BARS];
            for (bar, item) in song.order.iter_mut().take(count).enumerate() {
                *item = self.monitor.jam_bar(bar);
            }
            self.timeline_page = 0;
            self.status = format!("Captured {count} bar(s) · Play song to hear the take · Undo restores the previous arrangement");
        } else {
            self.status = "No bars recorded".into();
        }
        self.publish();
        true
    }
    fn toggle_play(&mut self, arrangement: bool) {
        if !self.audio_ready || self.monitor.failed.load(Ordering::Relaxed) {
            self.status = "Audio output unavailable · WAV export remains available".into();
            return;
        }
        if self.jam.is_some() {
            self.stop();
            return;
        }
        self.playback.playing = !self.playback.playing || self.playback.arrangement != arrangement;
        self.playback.arrangement = arrangement;
    }
    fn launch(&mut self, scene: usize, track: Option<usize>) {
        if !self.audio_ready || self.monitor.failed.load(Ordering::Relaxed) {
            self.scene = scene;
            if let Some(track) = track {
                self.track = track;
            }
            self.clip_page = 0;
            self.note = None;
            self.status = "Audio output unavailable · WAV export remains available".into();
            return;
        }
        if self.jam.is_some() && !self.playback.recording {
            return;
        }
        self.scene = scene;
        self.clip_page = 0;
        self.note = None;
        self.playback.arrangement = false;
        self.playback.playing = true;
        if let Some(track) = track {
            self.track = track;
            self.playback.scene[track] = scene;
            self.playback.launch[track] = self.playback.launch[track].wrapping_add(1);
        } else {
            self.playback.scene = [scene; 4];
            self.playback.launch = self.playback.launch.map(|id| id.wrapping_add(1));
        }
        self.status = format!("{} · launches on the next bar", NAMES[scene]);
    }
    fn file(&mut self, action: usize) {
        if self.jam.is_some()
            || self.midi_take.is_some()
            || self.work.is_some()
            || (action >= 3 && self.export.is_some())
        {
            return;
        }
        let (mode, filter, title, extension) = match action {
            1 => (
                dialog::NativeFileChooserType::BrowseFile,
                "*.{lite-enable-live,looplight}",
                "Open project",
                "lite-enable-live",
            ),
            2 => (
                dialog::NativeFileChooserType::BrowseSaveFile,
                "*.lite-enable-live",
                "Save project",
                "lite-enable-live",
            ),
            4 => (
                dialog::NativeFileChooserType::BrowseDir,
                "",
                "Choose a destination for a new stems folder",
                "",
            ),
            _ => (
                dialog::NativeFileChooserType::BrowseSaveFile,
                "*.wav",
                "Export arrangement",
                "wav",
            ),
        };
        let mut picker = dialog::NativeFileChooser::new(mode);
        picker.set_title(title);
        if !filter.is_empty() {
            picker.set_filter(filter);
        }
        match picker.try_show() {
            Ok(dialog::FileDialogAction::Success) => {}
            Ok(dialog::FileDialogAction::Cancelled) => return,
            Err(error) => {
                self.status = format!("File chooser: {error}");
                return;
            }
        }
        let mut path = picker.filename();
        if path.as_os_str().is_empty() {
            return;
        }
        if (2..=3).contains(&action) && path.extension().is_none() {
            path.set_extension(extension);
        }
        if (2..=3).contains(&action)
            && path.exists()
            && dialog::choice2_default("Replace the existing file?", "Cancel", "Replace", "")
                != Some(1)
        {
            return;
        }
        let name = filename(&path);
        match action {
            1 => self.start_file_work("Opening project…", move || {
                let song = Project::load(&path).map_err(|e| format!("Open failed: {e}"))?;
                Ok(FileResult::Opened(Box::new(song), name))
            }),
            2 => {
                let song = self.playback.song.clone();
                self.start_file_work("Saving project…", move || {
                    song.save(&path).map_err(|e| format!("Save failed: {e}"))?;
                    Ok(FileResult::Message(format!("Saved {name}")))
                });
            }
            _ => {
                let (tx, rx) = mpsc::channel();
                let song = self.playback.song.clone();
                std::thread::spawn(move || {
                    let result = if action == 4 {
                        export_stems_to(&path, song)
                    } else {
                        engine::export(song, &path)
                            .map(|_| format!("Exported {}", filename(&path)))
                            .map_err(|e| e.to_string())
                    };
                    let _ = tx.send(result);
                });
                self.export = Some(rx);
                self.status = format!("Rendering {name}…");
            }
        }
    }
    fn lane(&self, row: usize) -> usize {
        if self.track == 0 {
            row
        } else {
            7 - row
        }
    }
    fn start_file_work(
        &mut self,
        status: &str,
        job: impl FnOnce() -> Result<FileResult, String> + Send + 'static,
    ) {
        if self.work.is_some() {
            self.status = "Another file operation is in progress".into();
            return;
        }
        let (send, recv) = mpsc::channel();
        self.work_revision = self.project_revision;
        self.work = Some(recv);
        self.status = status.into();
        std::thread::spawn(move || {
            let _ = send.send(job());
        });
    }

    fn import(&mut self, path: &Path, target: ImportTarget) {
        let path = path.to_owned();
        self.start_file_work("Reading WAV…", move || {
            let sample = Sample::load(&path).map_err(|e| format!("WAV import failed: {e}"))?;
            let hz = if matches!(target, ImportTarget::Drum(_)) {
                sample.pitch().map_or(0, |hz| (hz * 10.).round() as u16)
            } else {
                0
            };
            Ok(FileResult::Imported(sample, target, hz))
        });
    }

    fn finish_file_work(&mut self) -> bool {
        let Some(work) = &self.work else {
            return false;
        };
        let result = match work.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("File worker ended unexpectedly".into()),
        };
        self.work = None;
        // An open or import started before an edit must never overwrite that edit.
        let changed = self.work_revision != self.project_revision;
        let recording = self.jam.is_some() || self.capture.is_some() || self.midi_take.is_some();
        match &result {
            Ok(FileResult::Opened(..)) if changed || recording => {
                self.status = "Open skipped because the session changed · try again".into();
                return true;
            }
            Ok(FileResult::Imported(..)) if changed => {
                self.status = "Import skipped because the project changed · try again".into();
                return true;
            }
            _ => {}
        }
        match result {
            Ok(FileResult::Opened(song, name)) => {
                self.replace(*song);
                self.status = format!("Opened {name}");
            }
            Ok(FileResult::Message(message)) | Err(message) => self.status = message,
            Ok(FileResult::Imported(sample, ImportTarget::Clip(scene, track), _)) => {
                let name = sample.name.clone();
                if self.place_take(sample, scene, track) {
                    self.status = format!("Loaded {name}");
                }
            }
            Ok(FileResult::Imported(sample, ImportTarget::Drum(pad), hz)) => {
                let song = &self.playback.song;
                let old = song.drum_samples[pad].as_ref().map_or(0, Sample::len);
                if song.sample_count() - old + sample.len() > SAMPLE_BUDGET {
                    self.status = "Project sample memory limit reached".into();
                } else {
                    self.checkpoint();
                    self.status = format!("Loaded {}", sample.name);
                    self.playback.song.studio.drum_hz[pad] = hz;
                    self.playback.song.studio.drum_source[pad] = 255;
                    self.playback.song.drum_samples[pad] = Some(sample);
                }
            }
        }
        self.publish();
        true
    }

    fn comp_audio(&mut self) {
        if self.work.is_some() || self.midi_take.is_some() {
            return;
        }
        if !self
            .playback
            .song
            .clips
            .iter()
            .enumerate()
            .any(|(i, clips)| i != self.scene && clips[self.track].audio.is_some())
        {
            return;
        }
        let Some(value)=dialog::input_default("Enter up to four scene numbers, one source take per bar (1–4). The result goes in the selected scene.","1 2") else {return;};
        let scenes = value
            .split_whitespace()
            .map(str::parse::<usize>)
            .collect::<Result<Vec<_>, _>>();
        let Ok(scenes) = scenes else {
            self.status = "Enter scene numbers from 1 to 4".into();
            return;
        };
        if scenes.is_empty()
            || scenes.len() > 4
            || scenes
                .iter()
                .any(|&scene| !(1..=SCENES).contains(&scene) || scene - 1 == self.scene)
        {
            self.status = "Choose one to four source bars from other scenes".into();
            return;
        }
        let song = &self.playback.song;
        let scene = self.scene;
        let track = self.track;
        let length = 240. / f64::from(song.bpm);
        if length * scenes.len() as f64 > 16. {
            self.status = "Comp exceeds the 16-second audio limit".into();
            return;
        }
        let mut sources = Vec::new();
        for (index, slot) in scenes.into_iter().enumerate() {
            let clip = &song.clips[slot - 1][track];
            let Some(sample) = clip.audio.clone() else {
                self.status = format!("Scene {slot} has no audio on this track");
                return;
            };
            let target = length * f64::from(clip.bars);
            if index as f64 * length
                >= if clip.warp {
                    target
                } else {
                    f64::from(sample.duration()).min(target)
                }
            {
                self.status = format!("Scene {slot} is too short for bar {}", index + 1);
                return;
            }
            sources.push((sample, clip.warp, target));
        }
        let destination = &song.clips[scene][track];
        // A comp can target an occupied slot, so confirm replacement before rendering.
        if (destination.audio.is_some() || destination.steps.iter().any(|&step| step != 0))
            && dialog::choice2_default(
                "Replace the selected clip with the compiled take?",
                "Cancel",
                "Replace",
                "",
            ) != Some(1)
        {
            return;
        }
        self.start_file_work("Comping audio…", move || {
            let takes = sources
                .iter()
                .map(|(sample, warp, target)| (sample, *warp, *target))
                .collect::<Vec<_>>();
            Ok(FileResult::Imported(
                Sample::comp(&takes, length),
                ImportTarget::Clip(scene, track),
                0,
            ))
        });
    }

    fn record_midi(&mut self) {
        if let Some(take) = self.midi_take.take() {
            let now = Instant::now();
            self.playback.count_in = None;
            if now < take.start {
                self.status = "MIDI count-in cancelled".into();
                self.publish();
                return;
            }
            let (scene, track) = (take.scene, take.track);
            let unchanged = take.matches_destination(&self.playback.song.clips[scene][track]);
            let clip = take.finish(now);
            // Preserve both the edited destination and the finished take on a conflict.
            if !unchanged {
                self.clipboard = Some(clip);
                self.status = "MIDI destination changed · take copied, use Paste in Session".into();
                self.publish();
                return;
            }
            self.checkpoint();
            self.playback.song.clips[scene][track] = clip;
            if (self.scene, self.track) == (scene, track) {
                self.note = None;
                self.clip_page = 0;
            }
            self.status = "MIDI take added to scene".into();
            self.publish();
            return;
        }
        if !self.audio_ready
            || self.monitor.failed.load(Ordering::Relaxed)
            || self.work.is_some()
            || self.capture.is_some()
        {
            self.status = "MIDI capture needs an idle project and audio output".into();
            return;
        }
        let track = self.playback.key_track;
        let song = &self.playback.song;
        let clip = song.clips[self.scene][track].clone();
        if clip.audio.is_some() {
            self.status = "Choose a note clip for MIDI capture".into();
            return;
        }
        let now = Instant::now();
        let take = Take::new(
            self.scene,
            track,
            clip,
            song.bpm,
            song.studio.key,
            self.midi_snap,
            now,
        );
        self.playback.count_in = Some((now, song.bpm));
        self.midi_take = Some(take);
        self.status = "One-bar count-in · recording up to four bars".into();
        self.publish();
    }

    fn observe_midi_take(&mut self) {
        if let Some(take) = &mut self.midi_take {
            let mut notes = self.playback.midi_notes;
            let on_screen = u128::from(self.playback.keys) << self.playback.key_base;
            for (note, velocity) in notes.iter_mut().enumerate() {
                if on_screen & (1_u128 << note) != 0 {
                    *velocity = (*velocity).max(108);
                }
            }
            take.update(Instant::now(), &notes);
        }
    }
    fn record_input(&mut self) {
        if let Some((capture, scene, track, original)) = self.capture.take() {
            let interrupted = capture.interrupted();
            match capture.finish() {
                Ok(sample) => {
                    if original != self.playback.song.clips[scene][track] {
                        self.copy_audio_take(sample);
                        self.status =
                            "Audio destination changed · take copied, use Paste in Session".into();
                    } else if self.place_take(sample.clone(), scene, track) {
                        if interrupted {
                            self.status = "Input disconnected · partial audio take saved".into();
                        }
                    } else {
                        self.copy_audio_take(sample);
                        self.status =
                            "Sample memory limit · take copied, free space and Paste".into();
                    }
                }
                Err(error) => self.status = format!("Recording failed: {error}"),
            }
            return;
        }
        if self.work.is_some() || self.midi_take.is_some() {
            self.status = "Finish the file operation or MIDI take first".into();
            return;
        }
        let original = self.playback.song.clips[self.scene][self.track].clone();
        if (original.audio.is_some() || original.steps.iter().any(|&step| step != 0))
            && dialog::choice2_default(
                "Replace the selected audio clip after recording?",
                "Cancel",
                "Record",
                "",
            ) != Some(1)
        {
            return;
        }
        match Capture::start() {
            Ok(capture) => {
                self.capture = Some((capture, self.scene, self.track, original));
                self.status =
                    "Recording from the system default input · click Stop take to keep it".into();
            }
            Err(e) => self.status = format!("Input unavailable: {e}"),
        }
    }
    fn copy_audio_take(&mut self, sample: Sample) {
        let bars = (sample.duration() * self.playback.song.bpm as f32 / 240.).ceil() as u8;
        self.clipboard = Some(Clip {
            bars: bars.clamp(1, CLIP_BARS as u8),
            audio: Some(sample),
            ..Clip::default()
        });
    }
    fn place_take(&mut self, sample: Sample, scene: usize, track: usize) -> bool {
        let song = &mut self.playback.song;
        let old = song.clips[scene][track]
            .audio
            .as_ref()
            .map_or(0, Sample::len);
        if song.sample_count() - old + sample.len() > SAMPLE_BUDGET {
            self.status = "Project sample memory limit reached".into();
            return false;
        }
        self.checkpoint();
        let song = &mut self.playback.song;
        let bars = (sample.duration() * song.bpm as f32 / 240.).ceil() as u8;
        let clip = &mut song.clips[scene][track];
        clip.bars = bars.clamp(1, CLIP_BARS as u8);
        clip.audio = Some(sample);
        clip.warp = false;
        self.scene = scene;
        self.track = track;
        self.clip_page = 0;
        self.note = None;
        self.status = if bars > CLIP_BARS as u8 {
            "Take saved · clip plays the first four bars".into()
        } else {
            "Audio clip saved · Undo restores the previous take".into()
        };
        self.publish();
        true
    }
    fn edit_audio(&mut self, split: bool) {
        let Some(sample) = self.playback.song.clips[self.scene][self.track]
            .audio
            .clone()
        else {
            self.status = "Select an audio clip first".into();
            return;
        };
        let duration = sample.duration();
        let instruction = if split {
            "Split time in seconds. The second half goes to the next empty scene on this track."
        } else {
            "Enter start, end and fade length in seconds, separated by spaces."
        };
        let initial = if split {
            format!("{:.3}", duration * 0.5)
        } else {
            format!("0 {duration:.5} 0.01")
        };
        let Some(input) = dialog::input_default(instruction, &initial) else {
            return;
        };
        let parsed = input
            .split_whitespace()
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>();
        match (split, parsed.as_deref()) {
            (true, Ok(&[point])) => {
                let Some(scene) = (1..SCENES)
                    .map(|offset| (self.scene + offset) % SCENES)
                    .find(|&scene| {
                        let clip = &self.playback.song.clips[scene][self.track];
                        clip.audio.is_none() && clip.steps.iter().all(|&step| step == 0)
                    })
                else {
                    self.status = "Split requires an empty scene on this track".into();
                    return;
                };
                let (Some(a), Some(b)) = (
                    sample.slice(0., point, 0.003),
                    sample.slice(point, duration, 0.003),
                ) else {
                    self.status = "Split position must be inside the clip".into();
                    return;
                };
                self.checkpoint();
                let song = &mut self.playback.song;
                for (slot, audio) in [(self.scene, a), (scene, b)] {
                    let clip = &mut song.clips[slot][self.track];
                    clip.bars = ((audio.duration() * song.bpm as f32 / 240.).ceil() as u8)
                        .clamp(1, CLIP_BARS as u8);
                    clip.audio = Some(audio);
                    clip.warp = false;
                }
                self.status = format!("Split audio · second half in {}", NAMES[scene]);
                self.clip_page = 0;
            }
            (false, Ok(&[start, end, fade])) if end <= duration + 0.001 => {
                if let Some(edited) = sample.slice(start, end, fade) {
                    self.place_take(edited, self.scene, self.track);
                } else {
                    self.status = "Invalid trim or fade".into();
                }
            }
            _ => self.status = "Enter valid times in seconds".into(),
        }
    }
    fn sync_keys(&mut self) {
        self.playback.keys = self.typing | self.mouse_note.map_or(0, |n| 1_u64 << n);
        self.observe_midi_take();
        self.publish();
    }
    fn keyboard_enabled(&self) -> bool {
        self.view == 2 || self.keyboard_docked
    }
    fn canvas_height(&self) -> i32 {
        if self.keyboard_docked && self.view != 2 {
            981
        } else {
            795
        }
    }
    fn keyboard_top(&self) -> i32 {
        if self.view == 2 {
            136
        } else {
            805
        }
    }
    fn keyboard_bounds(&self) -> (i32, i32, i32) {
        if self.view == 2 {
            (255, 273, 169)
        } else {
            (847, 122, 72)
        }
    }
    fn keyboard_point(&self, x: i32, y: i32) -> Option<u8> {
        if !self.keyboard_enabled() {
            return None;
        }
        let (top, height, black) = self.keyboard_bounds();
        if !(28..1014).contains(&x) || !(top..top + height).contains(&y) {
            return None;
        }
        let px = x - 28;
        if y < top + black {
            let division = ((px + 14) / 29) as usize;
            if division > 0
                && division < studio::WHITE_KEYS.len()
                && (px - division as i32 * 29).abs() < 9
            {
                let left = division - 1;
                let note = studio::WHITE_NOTES[left % 7];
                if [0, 2, 5, 7, 9].contains(&note) {
                    return Some((left / 7 * 12) as u8 + note + 1);
                }
            }
        }
        let white = (px / 29) as usize;
        Some((white / 7 * 12) as u8 + studio::WHITE_NOTES[white % 7])
    }
    fn studio_click(&mut self, x: i32, y: i32, right: bool) {
        if self.view == 2 {
            if (537..572).contains(&y) {
                if (28..180).contains(&x) {
                    self.record_midi();
                    return;
                }
                if (190..348).contains(&x) {
                    self.midi_snap ^= true;
                    return;
                }
                if (358..522).contains(&x) {
                    self.checkpoint();
                    self.playback.song.follow[self.scene] ^= true;
                    self.publish();
                    return;
                }
            }
            if (630..669).contains(&y) && (28..1038).contains(&x) && (x - 28) % 202 < 194 {
                let index = ((x - 28) / 202) as usize;
                let clip = &self.playback.song.clips[self.scene][2];
                if (clip.audio.is_some() || clip.steps.iter().any(|&v| v != 0))
                    && dialog::choice2_default(
                        "Replace the chord clip in the selected scene?",
                        "Cancel",
                        "Replace",
                        "",
                    ) != Some(1)
                {
                    return;
                }
                self.checkpoint();
                self.playback.song.clips[self.scene][2] = studio::progression(index);
                self.track = 2;
                self.clip_page = 0;
                self.note = None;
                self.status = format!(
                    "Inserted {} in {} minor",
                    studio::PROGRESSIONS[index].0,
                    studio::NOTES[self.playback.song.studio.key as usize]
                );
            }
        } else if self.view == 3 {
            if (135..172).contains(&y) && (28..218).contains(&x) {
                self.checkpoint();
                let key = &mut self.playback.song.studio.key;
                *key = (*key + if right { 11 } else { 1 }) % 12;
            }
            if (245..283).contains(&y) && (28..1020).contains(&x) {
                self.tuning_pad = ((x - 28) / 124) as usize;
            }
            let pad = self.tuning_pad;
            if (335..380).contains(&y) && (28..478).contains(&x) {
                self.checkpoint();
                let setting = &mut self.playback.song.studio.drum_target[pad];
                let value = if *setting == 255 { 0 } else { *setting + 1 };
                let next = (value + if right { 7 } else { 1 }) % 8;
                *setting = if next == 0 { 255 } else { next - 1 };
            }
            if (395..440).contains(&y) && (28..478).contains(&x) {
                self.checkpoint();
                let setting = &mut self.playback.song.studio.drum_source[pad];
                let value = if *setting == 255 { 0 } else { *setting + 1 };
                let next = (value + if right { 12 } else { 1 }) % 13;
                *setting = if next == 0 { 255 } else { next - 1 };
            }
        } else if self.view == 1 && (28..1024).contains(&x) {
            let channel = ((x - 28) / 166) as usize;
            if (650..736).contains(&y) && (132..132 + 16 * 55).contains(&x) {
                let bar = self.timeline_page * 16 + ((x - 132) / 55) as usize;
                if bar < self.playback.song.bars {
                    self.checkpoint();
                    self.playback.song.studio.automation[bar][self.automation_channel] = if right {
                        255
                    } else {
                        ((735 - y) * 100 / 85) as u8
                    };
                }
                self.publish();
                return;
            }
            if !right {
                if let Some((channel, control)) = Self::mixer_control_at(x, y) {
                    self.mixer_drag = Some(MixerDrag {
                        channel,
                        control,
                        changed: false,
                    });
                    self.move_mixer_control(x, y);
                    return;
                }
            }
            if (597..630).contains(&y) {
                if channel < 5 {
                    self.automation_channel = if channel == 4 || !right {
                        channel
                    } else {
                        match self.automation_channel {
                            i if i == channel + 5 => channel + 9,
                            i if i == channel + 9 => channel,
                            _ => channel + 5,
                        }
                    };
                } else {
                    self.timeline_page ^= 1;
                }
            } else if (510..546).contains(&y) && channel < 4 {
                if (x - 28) % 166 >= 80 {
                    self.playback.solo ^= 1 << channel;
                } else {
                    self.checkpoint();
                    self.playback.song.mute[channel] ^= true;
                }
            } else if (444..478).contains(&y) && channel < 4 {
                self.checkpoint();
                self.playback.song.studio.route[channel] ^= 1;
            }
        }
        self.publish();
    }
    fn choose_wav(&mut self, target: ImportTarget) {
        let mut picker = dialog::NativeFileChooser::new(dialog::NativeFileChooserType::BrowseFile);
        picker.set_filter("*.wav");
        match picker.try_show() {
            Ok(dialog::FileDialogAction::Success) => self.import(&picker.filename(), target),
            Ok(dialog::FileDialogAction::Cancelled) => {}
            Err(e) => self.status = format!("File chooser: {e}"),
        }
    }
    fn drop_wav(&mut self, x: i32, y: i32, text: &str) {
        // Other views reuse these coordinates for unrelated controls.
        if self.view != 0 || self.capture.is_some() || self.midi_take.is_some() {
            self.status = "Use Session to import WAVs after finishing the take".into();
            return;
        }
        let target = if (176..1032).contains(&x) && (156..332).contains(&y) && (x - 176) % 216 < 208
        {
            ImportTarget::Clip(((y - 156) / 44) as usize, ((x - 176) / 216) as usize)
        } else if self.track == 0
            && self.playback.song.clips[self.scene][0].audio.is_none()
            && (28..140).contains(&x)
            && (400..560).contains(&y)
        {
            ImportTarget::Drum(((y - 400) / 20) as usize)
        } else {
            self.status = "Drop a WAV onto a launcher clip or a drum pad label".into();
            return;
        };
        if let Some(path) = dropped_path(text) {
            self.import(&path, target);
        } else {
            self.status = "Drop one local WAV file at a time".into();
        }
    }
    fn edit_note(&mut self, x: i32, y: i32, right: bool) {
        let clip = &self.playback.song.clips[self.scene][self.track];
        if clip.audio.is_some() {
            return;
        }
        let step = self.clip_page * STEPS + ((x - ROLL_X) / STEP_WIDTH) as usize;
        let lane = self.lane(((y - ROLL_Y) / LANE_HEIGHT) as usize);
        if step >= usize::from(clip.bars) * STEPS {
            return;
        }
        // Hit test sustained notes as well as their attack cells.
        let hit = if self.track == 0 {
            (clip.steps[step] & (1 << lane) != 0).then_some(step)
        } else {
            (0..=step).rev().find(|&start| {
                clip.steps[start] & (1 << lane) != 0 && clip.note_end(start, lane) > step
            })
        };
        if let Some(start) = hit {
            if self.track == 0 && right {
                self.note = Some((start, lane));
            } else if right || self.track == 0 {
                self.checkpoint();
                self.playback.song.clips[self.scene][self.track].remove_note(start, lane);
                self.note = None;
            } else {
                let end = clip.note_end(start, lane);
                let page_end = (self.clip_page + 1) * STEPS;
                let edge = ROLL_X + (end as i32 - (self.clip_page * STEPS) as i32) * STEP_WIDTH;
                self.note = Some((start, lane));
                self.roll_drag = Some(RollDrag {
                    source: (start, lane),
                    anchor: (x, y),
                    resize: end <= page_end && x >= edge - 9,
                    revision: self.project_revision,
                    preview: None,
                });
            }
            return;
        }
        if right {
            self.note = None;
            return;
        }
        self.checkpoint();
        let clip = &mut self.playback.song.clips[self.scene][self.track];
        clip.steps[step] |= 1 << lane;
        clip.pitch[step][lane] = 0;
        clip.onset[step][lane] = 0;
        clip.duration[step][lane] = if self.track == 0 {
            1
        } else {
            (usize::from(clip.bars) * STEPS - step).min(2) as u8
        };
        clip.velocity[step][lane] = 100;
        self.note = Some((step, lane));
    }

    fn preview_roll_drag(&mut self, x: i32, y: i32) {
        let Some(drag) = &mut self.roll_drag else {
            return;
        };
        drag.preview = None;
        if self.project_revision != drag.revision {
            return;
        }
        let mut clip = self.playback.song.clips[self.scene][self.track].clone();
        let (step, lane) = drag.source;
        let dx = (f64::from(x - drag.anchor.0) / f64::from(STEP_WIDTH)).round() as i32;
        let dy = (f64::from(y - drag.anchor.1) / f64::from(LANE_HEIGHT)).round() as i32;
        let target = if drag.resize {
            let length = (clip.note_end(step, lane) as i32 - step as i32 + dx).max(1);
            if dx == 0 || !clip.resize_note(step, lane, length as usize) {
                return;
            }
            (step, lane)
        } else {
            let target = (
                (step as i32 + dx).clamp(0, i32::from(clip.bars) * STEPS as i32 - 1) as usize,
                (lane as i32 - dy).clamp(0, 7) as usize,
            );
            if !clip.move_note((step, lane), target) {
                return;
            }
            target
        };
        drag.preview = Some((clip, target));
    }

    fn finish_roll_drag(&mut self) {
        let Some(drag) = self.roll_drag.take() else {
            return;
        };
        if drag.revision == self.project_revision {
            if let Some((clip, target)) = drag.preview {
                // Commit one undo operation for the entire gesture.
                self.checkpoint();
                self.playback.song.clips[self.scene][self.track] = clip;
                self.note = Some(target);
                self.clip_page = target.0 / STEPS;
                self.publish();
            }
        }
    }

    fn delete_selected_note(&mut self) {
        let Some((step, lane)) = self.note.take() else {
            return;
        };
        let clip = &self.playback.song.clips[self.scene][self.track];
        if clip.audio.is_none() && clip.steps[step] & (1 << lane) != 0 {
            self.checkpoint();
            self.playback.song.clips[self.scene][self.track].remove_note(step, lane);
        }
    }

    fn move_mixer_control(&mut self, x: i32, y: i32) {
        let Some(drag) = &self.mixer_drag else {
            return;
        };
        let channel = drag.channel;
        let control = drag.control;
        let value = if matches!(control, MixerControl::Fader) {
            fader_value(y)
        } else {
            let local = x - (28 + channel as i32 * 166);
            ((local.clamp(10, 146) - 10) * 100 / 136) as u8
        };
        let song = &self.playback.song;
        let old = match control {
            MixerControl::Fader | MixerControl::Level => match channel {
                0..=3 => song.volume[channel],
                4 => song.studio.master,
                _ => song.studio.subgroup,
            },
            MixerControl::Pan => song.studio.pan[channel],
            MixerControl::Send => song.studio.send[channel],
            MixerControl::Return => song.studio.return_level,
        };
        if value == old {
            return;
        }
        if !drag.changed {
            self.checkpoint();
            if let Some(drag) = &mut self.mixer_drag {
                drag.changed = true;
            }
        }
        let song = &mut self.playback.song;
        match control {
            MixerControl::Fader | MixerControl::Level => match channel {
                0..=3 => song.volume[channel] = value,
                4 => song.studio.master = value,
                _ => song.studio.subgroup = value,
            },
            MixerControl::Pan => song.studio.pan[channel] = value,
            MixerControl::Send => song.studio.send[channel] = value,
            MixerControl::Return => song.studio.return_level = value,
        }
        self.publish();
    }

    fn mixer_control_at(x: i32, y: i32) -> Option<(usize, MixerControl)> {
        if !(28..1024).contains(&x) {
            return None;
        }
        let channel = ((x - 28) / 166) as usize;
        let local = (x - 28) % 166;
        if !(10..146).contains(&local) {
            return None;
        }
        let control = match y {
            191..=322 if local >= 100 => MixerControl::Fader,
            342..=377 => MixerControl::Level,
            397..=433 if channel < 4 => MixerControl::Pan,
            444..=477 if channel == 5 => MixerControl::Return,
            482..=502 if channel < 4 => MixerControl::Send,
            _ => return None,
        };
        Some((channel, control))
    }

    fn note_control(&mut self, duration: bool, x: i32) {
        let Some((step, lane)) = self.note else {
            return;
        };
        let mut clip = self.playback.song.clips[self.scene][self.track].clone();
        if clip.audio.is_some()
            || step >= usize::from(clip.bars) * STEPS
            || clip.steps[step] & (1 << lane) == 0
        {
            self.note = None;
            return;
        }
        if duration {
            let remaining = (clip.bars as usize * STEPS).saturating_sub(step).max(1);
            if !clip.resize_note(step, lane, 1 + (x - 880) as usize * (remaining - 1) / 151) {
                return;
            }
        } else {
            clip.velocity[step][lane] = (1 + (x - 880) * 126 / 151) as u8;
        }
        self.checkpoint();
        self.playback.song.clips[self.scene][self.track] = clip;
    }
    fn set_preset(&mut self, preset: usize) {
        if usize::from(self.playback.song.preset[self.track]) != preset {
            self.checkpoint();
            self.playback.song.preset[self.track] = preset as u8;
            self.publish();
        }
    }

    fn toggle_track_mix(&mut self, track: usize, solo: bool) {
        if solo {
            self.playback.solo ^= 1 << track;
        } else {
            self.checkpoint();
            self.playback.song.mute[track] ^= true;
        }
        self.publish();
    }

    fn paint_track_mix(&self, track: usize, x: i32, y: i32, h: i32) {
        for (i, (label, on)) in [
            ("M", self.playback.song.mute[track]),
            ("S", self.playback.solo & (1 << track) != 0),
        ]
        .into_iter()
        .enumerate()
        {
            let fill = if on {
                if i == 0 {
                    0xe98475
                } else {
                    0xf5c164
                }
            } else {
                TILE
            };
            button(
                label,
                x + i as i32 * 24,
                y,
                21,
                h,
                fill,
                if on { BG } else { DIM },
            );
        }
    }

    fn launcher_chord(&self) -> Option<String> {
        if self.playback.playing {
            return studio::chord_notes(self.live_chord, 0);
        }
        let clip = &self.playback.song.clips[self.scene][2];
        if clip.audio.is_some() {
            return None;
        }
        let at = |step: usize| {
            let root = 48 + self.playback.song.studio.key;
            let mask = engine::SCALE
                .iter()
                .enumerate()
                .filter(|(lane, _)| clip.steps[step] & (1 << lane) != 0)
                .fold(0_u128, |mask, (lane, &degree)| {
                    let note = clip.pitch[step][lane]
                        .checked_sub(1)
                        .unwrap_or(root + degree);
                    mask | 1_u128 << note
                });
            studio::chord_notes(mask, 0)
        };
        if self.track == 2 {
            if let Some((step, _)) = self.note {
                return at(step);
            }
        }
        let start = if self.track == 2 {
            self.clip_page * STEPS
        } else {
            0
        };
        let end = (start + STEPS).min(usize::from(clip.bars) * STEPS);
        (start..end).find_map(at)
    }

    fn select_keyboard_choice(&mut self, choice: KeyboardChoice, row: usize) {
        match choice {
            KeyboardChoice::Instrument if self.playback.key_track != row + 1 => {
                self.playback.key_track = row + 1;
                self.playback.key_preset = None;
            }
            KeyboardChoice::Instrument => {}
            KeyboardChoice::Preset => self.playback.key_preset = Some(row as u8),
        }
        self.keyboard_menu = None;
        self.publish();
    }

    fn shift_octave(&mut self, up: bool) {
        self.playback.key_base = if up {
            (self.playback.key_base + 12).min(60)
        } else {
            self.playback.key_base.saturating_sub(12).max(24)
        };
        self.publish();
    }

    fn choose_midi_input(&mut self) {
        let (input, ports) = match midi::Input::ports() {
            Ok(ports) => ports,
            Err(error) => {
                self.status = format!("MIDI unavailable: {error}");
                return;
            }
        };
        if ports.is_empty() && self.midi_input.is_none() {
            self.status = "No MIDI input found. Connect a controller and click MIDI again.".into();
            return;
        }
        let mut prompt = String::from("Choose a MIDI input by number (0 disconnects)");
        for (i, (_, name)) in ports.iter().enumerate() {
            prompt.push_str(&format!("\n{}  {name}", i + 1));
        }
        let Some(value) = dialog::input_default(&prompt, if ports.is_empty() { "0" } else { "1" })
        else {
            return;
        };
        match value.trim().parse::<usize>() {
            Ok(0) => {
                self.midi_input = None;
                self.status = "MIDI disconnected".into();
            }
            Ok(n) if n <= ports.len() => match midi::Input::connect(
                input,
                &ports[n - 1].0,
                self.playback.midi_generation.wrapping_add(1),
                self.monitor.midi_tx.clone(),
            ) {
                Ok(connection) => {
                    self.midi_input = Some(connection);
                    self.status = format!("MIDI input · {}", ports[n - 1].1);
                }
                Err(error) => {
                    self.status = format!("MIDI connection failed: {error}");
                    return;
                }
            },
            _ => {
                self.status = "Choose a listed MIDI input number".into();
                return;
            }
        }
        self.playback.midi_generation = self.playback.midi_generation.wrapping_add(1);
        self.playback.midi_notes = [0; 128];
        self.playback.pitch_bend = 0;
        self.playback.modulation = 0;
        self.publish();
    }

    fn move_wheel(&mut self, pitch: bool, x: i32) {
        self.playback.wheel_revision = self.playback.wheel_revision.wrapping_add(1);
        if pitch {
            self.playback.pitch_bend = ((x - 667) * 205).clamp(-8192, 8191) as i16;
        } else {
            self.playback.modulation = ((x - 730) * 127 / 78).clamp(0, 127) as u8;
        }
        self.publish();
    }

    fn keyboard_click(&mut self, x: i32, y: i32, right: bool) -> bool {
        let top = self.keyboard_top();
        if let Some((choice, _)) = self.keyboard_menu.take() {
            let (left, width) = choice.column();
            let count = choice.names(self.playback.key_track).len() as i32;
            let menu_y = self.keyboard_menu_top(count);
            if !right
                && (left..left + width).contains(&x)
                && (menu_y..menu_y + count * KEY_MENU_ROW).contains(&y)
            {
                self.select_keyboard_choice(choice, ((y - menu_y) / KEY_MENU_ROW) as usize);
            }
            return true;
        }
        if !self.keyboard_enabled() {
            return false;
        }
        if (top - 1..top + 34).contains(&y) {
            if right {
                return false;
            }
            let track = self.playback.key_track;
            let (inst, inst_width) = KEY_INSTRUMENT;
            let (preset, preset_width) = KEY_PRESET;
            match x {
                28..=61 => self.shift_octave(false),
                105..=138 => self.shift_octave(true),
                x if (inst..inst + inst_width).contains(&x) => {
                    self.keyboard_menu = Some((KeyboardChoice::Instrument, track - 1));
                }
                x if (preset..preset + preset_width).contains(&x) => {
                    self.keyboard_menu = Some((KeyboardChoice::Preset, self.keyboard_preset()));
                }
                623..=711 | 725..=813 => {
                    let pitch = x < 715;
                    self.wheel_drag = Some(pitch);
                    self.move_wheel(pitch, x);
                }
                824..=886 => self.choose_midi_input(),
                895..=1017 => {
                    let expanded = self.view == 2;
                    self.keyboard_docked = expanded;
                    self.view = 0;
                    if !expanded {
                        self.typing = 0;
                        self.mouse_note = None;
                        self.keyboard_drag = false;
                        self.sync_keys();
                    }
                }
                _ => return false,
            }
            return true;
        }
        if let Some(note) = self.keyboard_point(x, y) {
            if !right {
                self.keyboard_drag = true;
                self.mouse_note = Some(note);
                self.sync_keys();
            }
            return true;
        }
        false
    }

    fn keyboard_preset(&self) -> usize {
        usize::from(
            self.playback
                .key_preset
                .unwrap_or(self.playback.song.preset[self.playback.key_track]),
        )
    }

    fn keyboard_menu_top(&self, count: i32) -> i32 {
        let top = self.keyboard_top();
        if self.view == 2 {
            top + 36
        } else {
            top - count * KEY_MENU_ROW - 4
        }
    }

    fn click(&mut self, x: i32, y: i32, right: bool) {
        if self.preset_menu.take().is_some() {
            if !right && (880..1032).contains(&x) && y >= 436 {
                let row = ((y - 436) / 22) as usize;
                if row < BANKS[self.track].len() {
                    self.set_preset(row);
                }
            }
            return;
        }
        if self.keyboard_click(x, y, right) {
            return;
        }
        if self.view == 0 && (117..146).contains(&y) && (176..1032).contains(&x) {
            let column = ((x - 176) / 216) as usize;
            let within = (x - 176) % 216;
            if (147..168).contains(&within) || (171..192).contains(&within) {
                self.toggle_track_mix(column, within >= 171);
                return;
            }
        }
        if self.view == 0
            && (649..745).contains(&y)
            && ((92..113).contains(&x) || (116..137).contains(&x))
        {
            self.toggle_track_mix(((y - 649) / 24) as usize, x >= 116);
            return;
        }
        if !right && (66..97).contains(&y) {
            // The same tab geometry drives painting and mouse hit testing.
            if let Some((_, _, _, view)) = VIEW_TABS
                .into_iter()
                .find(|&(_, left, width, _)| (left..left + width).contains(&x))
            {
                self.view = view;
                if !self.keyboard_enabled() {
                    self.typing = 0;
                    self.mouse_note = None;
                    self.keyboard_drag = false;
                    self.sync_keys();
                }
                return;
            }
            if (873..1036).contains(&x) {
                self.record_input();
                return;
            }
        }
        if self.view != 0 && y >= 99 {
            self.studio_click(x, y, right);
            return;
        }
        if (24..56).contains(&y) {
            match x {
                204..=345 => {
                    if self.playback.playing {
                        self.stop();
                    } else {
                        self.toggle_play(false);
                    }
                }
                490..=652 => self.record_jam(),
                357..=382 | 456..=481 if self.jam.is_none() => {
                    self.checkpoint();
                    let delta = if x < 400 { -1 } else { 1 };
                    self.playback.song.bpm =
                        (self.playback.song.bpm as i32 + delta).clamp(40, 240) as u16;
                }
                664..=729
                    if self.jam.is_none()
                        && self.capture.is_none()
                        && self.work.is_none()
                        && self.midi_take.is_none() =>
                {
                    if dialog::choice2_default("Start a blank project?", "Cancel", "New", "")
                        == Some(1)
                    {
                        self.replace(Project::blank());
                        self.status = "Blank project · select a clip and add steps".into();
                    }
                }
                734..=799 if self.capture.is_none() => self.file(1),
                804..=869 => self.file(2),
                874..=953 => self.file(3),
                958..=1035 => self.file(4),
                _ => {}
            }
        } else if (156..332).contains(&y) {
            let scene = ((y - 156) / 44) as usize;
            if (28..157).contains(&x) {
                self.launch(scene, None);
            }
            if (176..1032).contains(&x) && (x - 176) % 216 < 208 {
                let track = ((x - 176) / 216) as usize;
                if right {
                    self.launch(scene, Some(track));
                } else {
                    self.scene = scene;
                    self.track = track;
                    self.clip_page = 0;
                    self.note = None;
                }
            }
        } else if self.playback.song.clips[self.scene][self.track]
            .audio
            .is_none()
            && (400..560).contains(&y)
            && (144..848).contains(&x)
        {
            self.edit_note(x, y, right);
        } else if self.track == 0
            && self.playback.song.clips[self.scene][0].audio.is_none()
            && (28..140).contains(&x)
            && (400..560).contains(&y)
        {
            let pad = ((y - 400) / 20) as usize;
            if right {
                self.checkpoint();
                self.playback.song.drum_samples[pad] = None;
                self.playback.song.studio.drum_hz[pad] = 0;
                self.playback.song.studio.drum_source[pad] = 255;
                self.status = format!("{} reset to the built-in kit", DRUMS[pad]);
            } else {
                self.choose_wav(ImportTarget::Drum(pad));
            }
        } else if (880..1032).contains(&x) && (385..563).contains(&y) {
            match y {
                406..=434 => {
                    let current = usize::from(self.playback.song.preset[self.track]);
                    if right {
                        let count = BANKS[self.track].len();
                        self.set_preset((current + count - 1) % count);
                    } else {
                        self.preset_menu = Some(current);
                    }
                }
                448..=465 => {
                    self.checkpoint();
                    self.playback.song.volume[self.track] = ((x - 880) * 100 / 151) as u8;
                }
                469..=491 => {
                    self.checkpoint();
                    self.playback.song.mute[self.track] ^= true;
                }
                498..=523 => self.note_control(false, x),
                528..=554 if self.track != 0 => self.note_control(true, x),
                _ => {}
            }
        } else if self.playback.song.clips[self.scene][self.track]
            .audio
            .is_some()
            && (518..552).contains(&y)
            && (28..518).contains(&x)
        {
            match x {
                28..=137 => self.edit_audio(false),
                142..=259 => self.edit_audio(true),
                265..=385 => {
                    self.checkpoint();
                    self.playback.song.clips[self.scene][self.track].warp ^= true;
                }

                _ => {}
            }
        } else if (356..387).contains(&y) {
            match x {
                866..=1031 => self.comp_audio(),
                306..=378 => self.choose_wav(ImportTarget::Clip(self.scene, self.track)),
                386..=447 => {
                    self.checkpoint();
                    let clip = &mut self.playback.song.clips[self.scene][self.track];
                    clip.bars = if right {
                        (clip.bars + 2) % CLIP_BARS as u8 + 1
                    } else {
                        clip.bars % CLIP_BARS as u8 + 1
                    };
                    self.clip_page = self.clip_page.min(clip.bars as usize - 1);
                    self.note = None;
                }
                454..=560 => {
                    let bars = self.playback.song.clips[self.scene][self.track].bars as usize;
                    self.clip_page = (self.clip_page + if right { bars - 1 } else { 1 }) % bars;
                    self.note = None;
                }
                592..=657 => self.launch(self.scene, Some(self.track)),
                662..=719 => {
                    self.clipboard = Some(self.playback.song.clips[self.scene][self.track].clone());
                    self.status = "Clip copied".into();
                }
                724..=781 => {
                    if let Some(clip) = self.clipboard.clone() {
                        self.checkpoint();
                        let old = &self.playback.song.clips[self.scene][self.track];
                        if self.playback.song.sample_count()
                            - old.audio.as_ref().map_or(0, Sample::len)
                            + clip.audio.as_ref().map_or(0, Sample::len)
                            <= SAMPLE_BUDGET
                        {
                            self.playback.song.clips[self.scene][self.track] = clip;
                            self.clip_page = 0;
                            self.note = None;
                        } else {
                            self.status = "Project sample memory limit reached".into();
                        }
                    }
                }
                786..=847 => {
                    self.checkpoint();
                    let clip = &mut self.playback.song.clips[self.scene][self.track];
                    if clip.audio.is_some() {
                        clip.audio = None;
                    } else {
                        *clip = Clip::default();
                    }
                    self.clip_page = 0;
                    self.note = None;
                }
                _ => {}
            }
        } else if (586..618).contains(&y) {
            match x {
                450..=543 => self.timeline_page ^= 1,
                551..=638 if self.playback.song.bars < MAX_BARS => {
                    self.checkpoint();
                    let song = &mut self.playback.song;
                    song.order[song.bars] = std::array::from_fn(|track| {
                        engine::placement(
                            self.scene,
                            self.clip_page.min(song.clip_bars(self.scene, track) - 1),
                        )
                    });
                    song.studio.offset[song.bars] = [0; 4];
                    song.studio.length[song.bars] = [STEPS as u8; 4];
                    song.studio.automation[song.bars] = [255; 13];
                    self.timeline_page = song.bars / 16;
                    song.bars += 1;
                }
                644..=730 if self.playback.song.bars > 1 => {
                    self.checkpoint();
                    self.playback.song.bars -= 1;
                    self.timeline_page = self.timeline_page.min((self.playback.song.bars - 1) / 16);
                }
                736..=849 => self.toggle_play(true),
                856..=1031 => self.undo(),
                _ => {}
            }
        } else if (144..1040).contains(&x) && (649..745).contains(&y) {
            let track = ((y - 649) / 24) as usize;
            let bar = self.timeline_page * 16 + ((x - 144) / 56) as usize;
            if bar < self.playback.song.bars {
                let modified = app::is_event_ctrl() || app::is_event_command();
                let shifted = app::is_event_shift();
                if modified && !shifted {
                    let song = &self.playback.song;
                    self.arrangement_copy = Some((
                        song.order[bar][track],
                        song.studio.offset[bar][track],
                        song.studio.length[bar][track],
                    ));
                } else {
                    self.checkpoint();
                    let song = &mut self.playback.song;
                    if modified {
                        if let Some((clip, offset, length)) = self.arrangement_copy {
                            song.order[bar][track] = clip;
                            song.studio.offset[bar][track] = offset;
                            song.studio.length[bar][track] = length;
                        }
                    } else if app::is_event_alt() && song.order[bar][track] != EMPTY {
                        song.studio.length[bar][track] = if right {
                            STEPS as u8
                        } else {
                            (((x - 144) % 56) * STEPS as i32 / 56 + 1) as u8
                        };
                    } else if shifted && song.order[bar][track] != EMPTY {
                        let step = &mut song.studio.offset[bar][track];
                        *step = (*step + if right { 15 } else { 1 }) % 16;
                    } else {
                        let phase = self.clip_page.min(song.clip_bars(self.scene, track) - 1);
                        song.order[bar][track] = if right {
                            EMPTY
                        } else {
                            engine::placement(self.scene, phase)
                        };
                        song.studio.offset[bar][track] = 0;
                        song.studio.length[bar][track] = STEPS as u8;
                    }
                }
            }
        }
        self.publish();
    }
    fn paint_keyboard(&self) {
        let top = self.keyboard_top();
        let (y, height, black_height) = self.keyboard_bounds();
        let held = self.playback.held_notes();
        let base = self.playback.key_base;
        let track = self.playback.key_track;
        let quiet = 0x202936;
        rounded(27, top - 1, 112, 34, 6, quiet);
        text(
            "↓ −",
            28,
            top,
            34,
            32,
            14,
            if base > 24 { INK } else { DIM },
            true,
            Align::Center,
        );
        text(
            "↑ +",
            105,
            top,
            34,
            32,
            14,
            if base < 60 { INK } else { DIM },
            true,
            Align::Center,
        );
        rect(62, top + 6, 1, 20, 0x354052);
        rect(103, top + 6, 1, 20, 0x354052);
        text(
            &format!("C{}", base / 12 - 1),
            63,
            top,
            40,
            32,
            13,
            MINT,
            true,
            Align::Center,
        );
        for (choice, caption, value) in [
            (KeyboardChoice::Instrument, "Instrument", TRACKS[track]),
            (
                KeyboardChoice::Preset,
                "Preset",
                BANKS[track][self.keyboard_preset()],
            ),
        ] {
            let (left, width) = choice.column();
            rounded(left, top - 1, width, 34, 6, quiet);
            text(
                caption,
                left + 9,
                top,
                width - 30,
                13,
                10,
                DIM,
                false,
                Align::Left,
            );
            text(
                value,
                left + 9,
                top + 12,
                width - 30,
                20,
                13,
                INK,
                true,
                Align::Left,
            );
            text(
                "▾",
                left + width - 21,
                top,
                15,
                32,
                13,
                DIM,
                false,
                Align::Center,
            );
        }
        let detected = studio::chord_notes(held, 0);
        let chord = match &detected {
            Some(name) => name.as_str(),
            None if held.count_ones() > 1 => "Unrecognized",
            None => "—",
        };
        rounded(447, top - 1, 166, 34, 6, 0x142a2b);
        text("Chord", 457, top, 48, 32, 11, DIM, false, Align::Left);
        text(
            chord,
            505,
            top,
            99,
            32,
            15,
            if detected.is_some() { MINT } else { DIM },
            true,
            Align::Center,
        );
        for (x, label, position, value) in [
            (
                623,
                "Pitch",
                (f32::from(self.playback.pitch_bend) + 8192.) / 16384.,
                format!("{:+.1}", f32::from(self.playback.pitch_bend) / 4096.),
            ),
            (
                725,
                "Mod",
                f32::from(self.playback.modulation) / 127.,
                format!("{}%", u16::from(self.playback.modulation) * 100 / 127),
            ),
        ] {
            rounded(x, top - 1, 88, 34, 6, quiet);
            text(label, x + 6, top + 1, 37, 14, 11, DIM, false, Align::Left);
            text(&value, x + 38, top + 1, 44, 14, 11, INK, true, Align::Right);
            rect(x + 6, top + 23, 76, 2, 0x415060);
            rect(
                x + 5 + (position * 74.).round() as i32,
                top + 19,
                5,
                10,
                MINT,
            );
        }
        button(
            "MIDI",
            824,
            top - 1,
            62,
            34,
            quiet,
            if self.midi_input.is_some() { MINT } else { INK },
        );
        text(
            if self.view == 2 {
                "Dock keyboard"
            } else {
                "Hide dock"
            },
            895,
            top,
            122,
            32,
            13,
            INK,
            true,
            Align::Right,
        );
        if self.view == 2 {
            let notes = studio::note_labels(held, 0);
            text(
                if notes.is_empty() {
                    "Play with your mouse or typing keys"
                } else {
                    &notes
                },
                28,
                193,
                990,
                35,
                14,
                DIM,
                false,
                Align::Left,
            );
        }
        rounded(24, y - 4, 992, height + 8, 5, 0x0b1018);
        for (i, &key) in studio::WHITE_KEYS.iter().enumerate() {
            let note = (i / 7 * 12) as u8 + studio::WHITE_NOTES[i % 7];
            let x = 28 + i as i32 * 29;
            rect(
                x,
                y,
                27,
                height,
                if (held >> (base + note)) & 1 != 0 {
                    MINT
                } else {
                    0xe2e7ea
                },
            );
            rect(
                x + 1,
                y + height - 4,
                25,
                3,
                if (held >> (base + note)) & 1 != 0 {
                    0x4f9e89
                } else {
                    0xa3aebb
                },
            );
            if i % 7 == 0 {
                let octave = (base + note) / 12 - 1;
                text(
                    &format!("C{octave}"),
                    x,
                    y + height - 40,
                    27,
                    18,
                    12,
                    0x26584b,
                    true,
                    Align::Center,
                );
            }
            text(
                &(key as char).to_string(),
                x,
                y + height - 21,
                27,
                18,
                12,
                BG,
                true,
                Align::Center,
            );
        }
        for i in 0..studio::WHITE_KEYS.len() - 1 {
            let degree = studio::WHITE_NOTES[i % 7];
            if ![0, 2, 5, 7, 9].contains(&degree) {
                continue;
            }
            let note = (i / 7 * 12) as u8 + degree + 1;
            let x = 48 + i as i32 * 29;
            rect(
                x,
                y,
                18,
                black_height,
                if (held >> (base + note)) & 1 != 0 {
                    0x308363
                } else {
                    BG
                },
            );
            rect(
                x + 2,
                y + 2,
                14,
                2,
                if (held >> (base + note)) & 1 != 0 {
                    MINT
                } else {
                    0x384352
                },
            );
            if let Some(index) = studio::BLACK_NOTES.iter().position(|&n| n == note) {
                text(
                    &(index + 1).to_string(),
                    x,
                    y + black_height - 23,
                    18,
                    20,
                    11,
                    INK,
                    true,
                    Align::Center,
                );
            }
        }
    }

    fn paint_keyboard_menu(&self) {
        let Some((choice, highlight)) = self.keyboard_menu else {
            return;
        };
        let track = self.playback.key_track;
        let names = choice.names(track);
        let (left, width) = choice.column();
        let top = self.keyboard_menu_top(names.len() as i32);
        rounded(
            left - 2,
            top - 2,
            width + 4,
            names.len() as i32 * KEY_MENU_ROW + 4,
            5,
            BG,
        );
        let selection = match choice {
            KeyboardChoice::Instrument => track - 1,
            KeyboardChoice::Preset => self.keyboard_preset(),
        };
        for (row, label) in names.iter().enumerate() {
            let y = top + row as i32 * KEY_MENU_ROW;
            rect(
                left,
                y,
                width,
                KEY_MENU_ROW,
                if row == highlight { 0x354d53 } else { PANEL },
            );
            text(
                label,
                left + 9,
                y,
                width - 18,
                KEY_MENU_ROW,
                13,
                if row == selection { MINT } else { INK },
                row == selection,
                Align::Left,
            );
        }
    }

    fn paint_studio(&self) {
        let song = &self.playback.song;
        if self.view == 1 {
            text(
                "Studio console",
                28,
                102,
                490,
                38,
                24,
                INK,
                true,
                Align::Left,
            );
            for (channel, name) in ["Drums", "Bass", "Chords", "Lead", "Master", "Group"]
                .iter()
                .enumerate()
            {
                let x = 28 + channel as i32 * 166;
                rect(x, 151, 154, 405, PANEL);
                let color = if channel < 4 { ACCENTS[channel] } else { MINT };
                text(name, x + 10, 156, 134, 32, 16, color, true, Align::Center);
                {
                    for side in 0..2 {
                        let peak = f32::from_bits(
                            self.monitor.peak[channel][side].load(Ordering::Relaxed),
                        );
                        let rms =
                            f32::from_bits(self.monitor.rms[channel][side].load(Ordering::Relaxed));
                        let scale =
                            |n: f32| ((20. * n.max(0.0001).log10() + 60.) / 60.).clamp(0., 1.);
                        for segment in 0..20 {
                            let active = scale(peak) * 20. > segment as f32;
                            let fill = if !active {
                                TILE
                            } else if segment > 17 {
                                0xee6e62
                            } else if segment > 14 {
                                0xf5c164
                            } else {
                                MINT
                            };
                            rect(x + 19 + side as i32 * 20, 312 - segment * 6, 19, 4, fill);
                        }
                        rect(
                            x + 19 + side as i32 * 20,
                            316 - (scale(rms) * 120.) as i32,
                            19,
                            2,
                            INK,
                        );
                    }
                    for (mark, level) in [("0", 0), ("-20", 20), ("-40", 40), ("-60", 60)] {
                        let y = 198 + level * 2;
                        text(mark, x + 62, y - 7, 30, 14, 9, DIM, false, Align::Left);
                    }
                    text(
                        if channel == 5 {
                            "GROUP · dB"
                        } else {
                            "L / R · dB"
                        },
                        x + 10,
                        318,
                        90,
                        20,
                        10,
                        DIM,
                        false,
                        Align::Left,
                    );
                }
                let value = match channel {
                    0..=3 => song.volume[channel],
                    4 => song.studio.master,
                    _ => song.studio.subgroup,
                };
                // Fader and horizontal level control map to the same stored gain.
                rect(x + 119, FADER_TOP, 4, FADER_BOTTOM - FADER_TOP, 0x10151d);
                for tick in 0..=4 {
                    rect(
                        x + 110,
                        FADER_TOP + (FADER_BOTTOM - FADER_TOP) * tick / 4,
                        4,
                        1,
                        DIM,
                    );
                }
                let fader_y = FADER_BOTTOM - i32::from(value) * (FADER_BOTTOM - FADER_TOP) / 100;
                rounded(x + 103, fader_y - 7, 36, 14, 3, color);
                rect(x + 107, fader_y, 28, 1, BG);
                button(
                    &format!("Level   {value}%"),
                    x + 10,
                    342,
                    136,
                    36,
                    TILE,
                    INK,
                );
                rect(x + 11, 374, i32::from(value) * 134 / 100, 3, color);
                if channel == 5 {
                    button(
                        &format!("Echo return {}", song.studio.return_level),
                        x + 10,
                        444,
                        136,
                        34,
                        TILE,
                        INK,
                    );
                }
                if channel < 4 {
                    let pan = i32::from(song.studio.pan[channel]) - 50;
                    button(&format!("Pan   {pan:+}"), x + 10, 397, 136, 37, TILE, INK);
                    button(
                        if song.studio.route[channel] == 0 {
                            "To Master"
                        } else {
                            "To Group"
                        },
                        x + 10,
                        444,
                        136,
                        34,
                        TILE,
                        INK,
                    );
                    button(
                        &format!("Echo send {}", song.studio.send[channel]),
                        x + 10,
                        482,
                        136,
                        21,
                        TILE,
                        INK,
                    );
                    button(
                        "M",
                        x + 10,
                        510,
                        62,
                        36,
                        if song.mute[channel] { 0xe98475 } else { TILE },
                        INK,
                    );
                    button(
                        "S",
                        x + 80,
                        510,
                        66,
                        36,
                        if self.playback.solo & (1 << channel) != 0 {
                            0x997443
                        } else {
                            TILE
                        },
                        INK,
                    );
                }
            }
            text(
                match self.automation_channel {5..=8=>"Pan automation · click a bar to set a point · right-click a tab to cycle lanes",
                    9..=12=>"Send automation · click a bar to set a point · right-click a tab to cycle lanes",
                    _=>"Level automation · click a bar to set a point · right-click a tab to cycle lanes"},
                28,
                563,
                990,
                26,
                14,
                INK,
                true,
                Align::Left,
            );
            for (index, name) in ["Drums", "Bass", "Chords", "Lead", "Master", "Other bars"]
                .iter()
                .enumerate()
            {
                button(
                    name,
                    28 + index as i32 * 166,
                    597,
                    154,
                    33,
                    if self.automation_channel == index
                        || (index < 4 && [index + 5, index + 9].contains(&self.automation_channel))
                    {
                        0x354d53
                    } else {
                        TILE
                    },
                    INK,
                );
            }
            for column in 0..16 {
                let bar = self.timeline_page * 16 + column;
                let x = 132 + column as i32 * 55;
                if bar >= song.bars {
                    continue;
                }
                rect(x, 650, 53, 86, TILE);
                let value = song.studio.automation[bar][self.automation_channel];
                if value != 255 {
                    rect(x + 4, 735 - i32::from(value) * 85 / 100, 45, 3, MINT);
                }
                text(
                    &(bar + 1).to_string(),
                    x,
                    736,
                    53,
                    17,
                    10,
                    DIM,
                    false,
                    Align::Center,
                );
            }
        } else if self.view == 2 {
            text(
                "Virtual keyboard",
                28,
                103,
                350,
                29,
                23,
                INK,
                true,
                Align::Left,
            );
            self.paint_keyboard();
            button(
                if self.midi_take.is_some() {
                    "Finish MIDI take"
                } else {
                    "Record MIDI"
                },
                28,
                537,
                152,
                35,
                MINT,
                BG,
            );
            button(
                if self.midi_snap {
                    "Quantize · On"
                } else {
                    "Quantize · Off"
                },
                190,
                537,
                158,
                35,
                TILE,
                INK,
            );
            button(
                if song.follow[self.scene] {
                    "Chord follow · On"
                } else {
                    "Chord follow · Off"
                },
                358,
                537,
                164,
                35,
                TILE,
                INK,
            );
            text(
                &format!(
                    "Progressions · {} minor · {}",
                    studio::NOTES[song.studio.key as usize],
                    NAMES[self.scene]
                ),
                28,
                580,
                990,
                36,
                18,
                INK,
                true,
                Align::Left,
            );
            for (i, (name, _)) in studio::PROGRESSIONS.iter().enumerate() {
                button(name, 28 + i as i32 * 202, 630, 194, 39, TILE, INK);
            }
        } else {
            text("Drum tuning", 28, 102, 720, 32, 23, INK, true, Align::Left);
            button(
                &format!(
                    "Project key   {} minor",
                    studio::NOTES[song.studio.key as usize]
                ),
                28,
                135,
                190,
                37,
                TILE,
                INK,
            );
            for (i, pad) in DRUMS.iter().enumerate() {
                button(
                    pad,
                    28 + i as i32 * 124,
                    245,
                    116,
                    38,
                    if i == self.tuning_pad { MINT } else { TILE },
                    if i == self.tuning_pad { BG } else { INK },
                );
            }
            let target = song.studio.drum_target[self.tuning_pad];
            let source = song.studio.drum_source[self.tuning_pad];
            let degree = ["1 · Root", "2", "3", "4", "5", "6", "7"];
            button(
                &format!(
                    "Target degree   {}",
                    degree.get(target as usize).unwrap_or(&"Bypass")
                ),
                28,
                335,
                450,
                45,
                TILE,
                INK,
            );
            let inferred = song.studio.drum_hz[self.tuning_pad];
            let source_label = if source < 12 {
                studio::NOTES[source as usize].to_owned()
            } else if inferred > 0 {
                format!("Detected {:.1} Hz", f32::from(inferred) / 10.)
            } else if song.drum_samples[self.tuning_pad].is_some() {
                "No stable pitch detected".into()
            } else {
                "Built-in tuning".into()
            };
            button(
                &format!("Source note   {source_label}"),
                28,
                395,
                450,
                45,
                TILE,
                INK,
            );
            text(
                "Click to advance · Right-click to step back · Set a source note if pitch detection is uncertain",
                28,
                455,
                990,
                45,
                14,
                DIM,
                false,
                Align::Left,
            );
        }
        self.paint_status();
    }
    fn paint(&self) {
        self.paint_main();
        if self.keyboard_docked && self.view != 2 {
            rect(0, 795, 1060, 186, PANEL);
            self.paint_keyboard();
        }
        self.paint_keyboard_menu();
    }

    fn paint_main(&self) {
        let song = &self.playback.song;
        let position = self.playhead;
        let running = self.playback.playing;
        rect(0, 0, 1060, 795, BG);
        text(
            "lite-enable-live",
            28,
            15,
            174,
            46,
            22,
            INK,
            true,
            Align::Left,
        );
        button(
            if running { "Stop" } else { "Play clips" },
            204,
            24,
            141,
            32,
            MINT,
            BG,
        );
        button("-", 357, 24, 26, 32, TILE, INK);
        button(&format!("{} BPM", song.bpm), 385, 24, 69, 32, PANEL, INK);
        button("+", 456, 24, 26, 32, TILE, INK);
        button(
            if self.playback.recording {
                "■  Finish jam"
            } else {
                "●  Record Jam"
            },
            490,
            24,
            163,
            32,
            if self.playback.recording {
                0xffa984
            } else {
                TILE
            },
            if self.playback.recording { BG } else { INK },
        );
        for (label, x, w) in [
            ("New", 664, 66),
            ("Open", 734, 66),
            ("Save", 804, 66),
            ("Mix WAV", 874, 80),
            ("Stems", 958, 78),
        ] {
            button(label, x, 24, w, 32, TILE, INK);
        }

        rect(0, 62, 1060, 39, PANEL);
        for (label, x, w, tab) in VIEW_TABS {
            let selected = self.view == tab;
            button(label, x, 66, w, 31, TILE, if selected { MINT } else { INK });
            if selected {
                rect(x + 8, 94, w - 16, 2, MINT);
            }
        }
        let recording = self.capture.is_some();
        button(
            if recording {
                "■  Stop take"
            } else {
                "●  Record audio"
            },
            873,
            66,
            163,
            31,
            if recording { 0xffa984 } else { TILE },
            if recording { BG } else { INK },
        );
        if self.view != 0 {
            self.paint_studio();
            return;
        }
        let chord = self.launcher_chord().unwrap_or("—".into());
        let source = if running {
            "Playing chord"
        } else {
            "Clip chord"
        };
        text(
            &format!("{source}  {chord}"),
            537,
            66,
            320,
            31,
            15,
            MINT,
            true,
            Align::Left,
        );
        text("SCENES", 28, 119, 120, 27, 12, DIM, true, Align::Left);
        for (track, name) in TRACKS.iter().enumerate() {
            let x = 176 + track as i32 * 216;
            rect(x, 119, 4, 25, ACCENTS[track]);
            text(name, x + 12, 117, 120, 29, 16, INK, true, Align::Left);
            self.paint_track_mix(track, x + 147, 119, 24);
        }
        for (scene, name) in NAMES.iter().enumerate() {
            let y = 156 + scene as i32 * 44;
            button(&format!("▶  {name}"), 28, y, 128, 38, TILE, INK);
            for (track, accent) in ACCENTS.iter().copied().enumerate() {
                let x = 176 + track as i32 * 216;
                let selected = self.track == track && self.scene == scene;
                let active = (self.active_scenes >> (track * 3)) & 7;
                let queued =
                    self.playback.scene[track] == scene && running && !self.playback.arrangement;
                rect(
                    x,
                    y,
                    208,
                    38,
                    if selected {
                        accent
                    } else {
                        if queued {
                            0x2d3e4b
                        } else {
                            PANEL
                        }
                    },
                );
                if running && !self.playback.arrangement && active == scene {
                    rect(x, y, 4, 38, if selected { BG } else { accent });
                }
                let clip = &song.clips[scene][track];
                text(
                    if clip.audio.is_some() {
                        "Audio WAV"
                    } else if clip.steps[..clip.bars as usize * STEPS]
                        .iter()
                        .all(|&n| n == 0)
                    {
                        "Empty clip"
                    } else {
                        name
                    },
                    x + 12,
                    y,
                    83,
                    38,
                    13,
                    if selected { BG } else { INK },
                    selected,
                    Align::Left,
                );
                for (step, &notes) in clip.steps[..STEPS].iter().enumerate() {
                    let h = (notes.count_ones() as i32 * 4).max(2);
                    rect(
                        x + 99 + step as i32 * 6,
                        y + 25 - h,
                        4,
                        h,
                        if selected {
                            if notes == 0 {
                                0x65757b
                            } else {
                                BG
                            }
                        } else if notes == 0 {
                            0x364254
                        } else {
                            accent
                        },
                    );
                }
            }
        }
        let accent = ACCENTS[self.track];
        let (clip, selected_note) = self
            .roll_drag
            .as_ref()
            .filter(|drag| drag.revision == self.project_revision)
            .and_then(|drag| drag.preview.as_ref())
            .map_or(
                (&song.clips[self.scene][self.track], self.note),
                |(clip, target)| (clip, Some(*target)),
            );
        let notes = if self.track == 0 { DRUMS } else { NOTES };
        for (label, x, w) in [
            ("Load WAV".to_owned(), 306, 73),
            (
                format!("{} bar{}", clip.bars, if clip.bars == 1 { "" } else { "s" }),
                386,
                62,
            ),
            (
                format!("Edit {}/{}  ›", self.clip_page + 1, clip.bars),
                454,
                107,
            ),
        ] {
            button(&label, x, 356, w, 31, TILE, INK);
        }
        text(
            &format!("{} / {}", NAMES[self.scene], TRACKS[self.track]),
            28,
            350,
            273,
            38,
            21,
            INK,
            true,
            Align::Left,
        );
        for (label, x, w) in [
            ("Launch", 592, 66),
            ("Copy", 662, 58),
            ("Paste", 724, 58),
            ("Clear", 786, 62),
        ] {
            button(label, x, 356, w, 31, TILE, INK);
        }
        if song
            .clips
            .iter()
            .enumerate()
            .any(|(i, clips)| i != self.scene && clips[self.track].audio.is_some())
        {
            button("Comp takes", 866, 356, 166, 31, TILE, INK);
        }
        if let Some(sample) = &clip.audio {
            rect(28, 400, 820, 160, PANEL);
            text(
                &sample.name,
                48,
                420,
                774,
                40,
                24,
                accent,
                true,
                Align::Left,
            );
            text(
                &format!(
                    "Audio clip · {:.2}s · drop another WAV to replace",
                    sample.duration()
                ),
                48,
                463,
                774,
                40,
                14,
                DIM,
                false,
                Align::Left,
            );
        } else {
            let first = self.clip_page * STEPS;
            let scene = if self.playback.arrangement {
                let value = song.order[(position / STEPS).min(song.bars - 1)][self.track];
                if value == EMPTY {
                    SCENES
                } else {
                    engine::source(value).0
                }
            } else {
                (self.active_scenes >> (self.track * 3)) & 7
            };
            for column in 0..STEPS {
                let step = first + column;
                let x = 144 + column as i32 * 44;
                let current = running
                    && self.scene == scene
                    && step == (self.clip_steps >> (self.track * 6)) & 63;
                text(
                    &(step + 1).to_string(),
                    x,
                    383,
                    43,
                    16,
                    11,
                    if current { accent } else { DIM },
                    false,
                    Align::Center,
                );
                for (row, _) in notes.iter().enumerate() {
                    let lane = self.lane(row);
                    let y = 400 + row as i32 * 20;
                    if column == 0 {
                        let custom = self.track == 0 && song.drum_samples[lane].is_some();
                        let label = if custom {
                            format!("{}  •", notes[lane])
                        } else if self.track == 0 {
                            notes[lane].to_owned()
                        } else {
                            studio::NOTES[((song.studio.key + [0, 2, 3, 5, 7, 8, 10, 12][lane])
                                % 12) as usize]
                                .to_owned()
                        };
                        text(
                            &label,
                            30,
                            y,
                            103,
                            19,
                            12,
                            if custom { accent } else { DIM },
                            false,
                            Align::Left,
                        );
                    }
                    rect(
                        x,
                        y,
                        42,
                        18,
                        if current {
                            0x36485a
                        } else if column / 4 % 2 == 0 {
                            TILE
                        } else {
                            PANEL
                        },
                    );
                }
            }
            for step in 0..first + STEPS {
                for lane in 0..8 {
                    if clip.steps[step] & (1 << lane) == 0 {
                        continue;
                    }
                    let next = if self.track == 0 {
                        step + 1
                    } else {
                        clip.note_end(step, lane)
                    };
                    let start = step.max(first);
                    let end = next.min(first + STEPS);
                    if end <= start {
                        continue;
                    }
                    let offset = if start == step {
                        i32::from(clip.onset[step][lane]) * 44 / 256
                    } else {
                        0
                    };
                    let x = 144 + (start - first) as i32 * 44 + offset;
                    let y = 400 + self.lane(lane) as i32 * 20;
                    let selected = selected_note == Some((step, lane));
                    let velocity =
                        clip.velocity[step][lane].max(if clip.velocity[step][lane] == 0 {
                            100
                        } else {
                            0
                        });
                    let h = 7 + i32::from(velocity) * 10 / 127;
                    rect(
                        x,
                        y + 18 - h,
                        ((end - start) as i32 * 44 - 2 - offset).max(1),
                        h,
                        if selected { INK } else { accent },
                    );
                    if self.track != 0 && end == next {
                        let edge = 144 + (end - first) as i32 * 44 - 6;
                        rect(
                            edge,
                            y + 18 - h,
                            4,
                            h,
                            if selected { ACCENTS[self.track] } else { BG },
                        );
                    }
                    if start == step {
                        if let Some(note) = clip.pitch[step][lane].checked_sub(1) {
                            let width = ((end - start) as i32 * 44 - offset).clamp(1, 35);
                            text(
                                &studio::note_labels(1_u128 << note, 0),
                                x,
                                y,
                                width,
                                18,
                                10,
                                BG,
                                true,
                                Align::Left,
                            );
                        }
                    }
                }
            }
        }
        rect(864, 382, 172, 178, PANEL);
        text(
            if self.track == 0 {
                "DRUM KIT"
            } else {
                "SYNTH PRESET"
            },
            880,
            385,
            152,
            21,
            12,
            DIM,
            true,
            Align::Left,
        );
        button(
            &format!(
                "{}   ▾",
                BANKS[self.track][song.preset[self.track] as usize]
            ),
            880,
            406,
            152,
            29,
            TILE,
            INK,
        );
        let volume = song.volume[self.track];
        text(
            &format!("Volume  {volume}%"),
            880,
            434,
            152,
            15,
            12,
            DIM,
            true,
            Align::Left,
        );
        rect(880, 451, 152, 12, TILE);
        rect(880, 451, 152 * i32::from(volume) / 100, 12, accent);
        button(
            if song.mute[self.track] {
                "Unmute track"
            } else {
                "Mute track"
            },
            880,
            469,
            152,
            23,
            TILE,
            INK,
        );
        if let Some((step, lane)) = selected_note {
            let velocity = clip.velocity[step][lane];
            let velocity = if velocity == 0 { 100 } else { velocity };
            let duration = clip.duration[step][lane];
            button(
                &format!("Velocity  {velocity}"),
                880,
                498,
                152,
                25,
                TILE,
                INK,
            );
            rect(880, 520, i32::from(velocity) * 152 / 127, 3, accent);
            if self.track != 0 {
                let value = if duration == 0 {
                    "Preset".into()
                } else {
                    format!("{duration} steps")
                };
                button(&format!("Length  {value}"), 880, 528, 152, 27, TILE, INK);
                let remaining = (clip.bars as usize * STEPS).saturating_sub(step).max(1);
                rect(
                    880,
                    552,
                    i32::from(duration).min(remaining as i32) * 152 / remaining as i32,
                    3,
                    accent,
                );
            }
        } else {
            text(
                if self.track == 0 {
                    "Drop WAV on a pad label"
                } else {
                    "Drag note or edge · Right-click deletes"
                },
                880,
                503,
                152,
                40,
                11,
                DIM,
                false,
                Align::Left,
            );
        }

        text("Arrangement", 28, 580, 174, 40, 22, INK, true, Align::Left);
        text(
            "Click to place · Right-click to clear",
            206,
            585,
            235,
            32,
            13,
            DIM,
            false,
            Align::Left,
        );
        button(
            if self.timeline_page == 0 {
                "Bars 1–16 ›"
            } else {
                "‹ Bars 17–32"
            },
            450,
            586,
            94,
            32,
            TILE,
            INK,
        );
        for (label, x, w) in [
            ("+ Add bar", 551, 87),
            ("− Last bar", 644, 87),
            (
                if running && self.playback.arrangement {
                    "Playing song"
                } else {
                    "Play song"
                },
                736,
                114,
            ),
            ("Undo edit", 856, 176),
        ] {
            button(
                label,
                x,
                586,
                w,
                32,
                if x == 736 { MINT } else { TILE },
                if x == 736 { BG } else { INK },
            );
        }
        for (track, name) in TRACKS.iter().enumerate() {
            let y = 649 + track as i32 * 24;
            rect(28, y, 4, 21, ACCENTS[track]);
            text(name, 39, y, 51, 21, 13, INK, true, Align::Left);
            self.paint_track_mix(track, 92, y, 21);
        }
        for col in 0..16 {
            let bar = self.timeline_page * 16 + col;
            let x = 144 + col as i32 * 56;
            let current = running && self.playback.arrangement && position / STEPS == bar;
            text(
                &(bar + 1).to_string(),
                x,
                625,
                54,
                23,
                11,
                if current { MINT } else { DIM },
                current,
                Align::Center,
            );
            for (track, accent) in ACCENTS.iter().copied().enumerate() {
                let y = 649 + track as i32 * 24;
                if bar >= song.bars {
                    rect(x, y, 54, 21, PANEL);
                    continue;
                }
                let value = song.order[bar][track];
                if value == EMPTY {
                    rect(x, y, 54, 21, TILE);
                    continue;
                }
                let (scene, phase) = engine::source(value);
                let offset = song.studio.offset[bar][track];
                let length = song.studio.length[bar][track];
                let label = if offset != 0 {
                    format!("+{offset} st")
                } else if length < STEPS as u8 {
                    format!("{length} st")
                } else if phase == 0 {
                    NAMES[scene].to_owned()
                } else {
                    format!("{}·{}", NAMES[scene], phase + 1)
                };
                button(
                    &label,
                    x,
                    y,
                    54,
                    21,
                    if current { accent } else { TILE },
                    if current { BG } else { accent },
                );
            }
        }
        if song.clips[self.scene][self.track].audio.is_some() {
            button("Trim / fade", 28, 518, 110, 34, TILE, INK);
            button("Split", 142, 518, 118, 34, TILE, INK);
            let warp = song.clips[self.scene][self.track].warp;
            button(
                if warp { "Warp on" } else { "Warp off" },
                265,
                518,
                121,
                34,
                if warp { MINT } else { TILE },
                if warp { BG } else { INK },
            );
        }
        if let Some(highlight) = self.preset_menu {
            let bank = BANKS[self.track];
            rect(878, 434, 156, bank.len() as i32 * 22 + 4, BG);
            for (row, label) in bank.iter().enumerate() {
                let y = 436 + row as i32 * 22;
                rect(
                    880,
                    y,
                    152,
                    22,
                    if row == highlight { 0x354d53 } else { PANEL },
                );
                let active = row == usize::from(song.preset[self.track]);
                text(
                    label,
                    889,
                    y,
                    133,
                    22,
                    13,
                    if active { MINT } else { INK },
                    active,
                    Align::Left,
                );
            }
        }
        self.paint_status();
    }

    fn paint_status(&self) {
        rect(0, 755, 1060, 40, PANEL);
        let status = if self.monitor.failed.load(Ordering::Relaxed) {
            "Audio output stopped · reopen the app to reconnect"
        } else {
            &self.audio_status
        };
        text(&self.status, 28, 755, 664, 40, 13, INK, false, Align::Left);
        text(status, 695, 755, 337, 40, 12, DIM, false, Align::Right);
    }
}
enum FileResult {
    Opened(Box<Project>, String),
    Message(String),
    Imported(Sample, ImportTarget, u16),
}

#[derive(Clone, Copy)]
enum ImportTarget {
    Clip(usize, usize),
    Drum(usize),
}

fn dropped_path(text: &str) -> Option<PathBuf> {
    let mut lines = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let line = lines.next()?;
    if lines.next().is_some() {
        return None;
    }
    let path = if let Some(uri) = line.strip_prefix("file://") {
        let uri = if uri.starts_with('/') {
            uri
        } else {
            uri.strip_prefix("localhost")
                .filter(|p| p.starts_with('/'))?
        };
        let mut bytes = Vec::new();
        let mut raw = uri.bytes();
        while let Some(byte) = raw.next() {
            if byte == b'%' {
                let hi = char::from(raw.next()?).to_digit(16)?;
                let lo = char::from(raw.next()?).to_digit(16)?;
                bytes.push((hi * 16 + lo) as u8);
            } else {
                bytes.push(byte);
            }
        }
        let decoded = String::from_utf8(bytes).ok()?;
        #[cfg(windows)]
        let decoded = if decoded.as_bytes().get(2) == Some(&b':') {
            decoded[1..].to_owned()
        } else {
            decoded
        };
        PathBuf::from(decoded)
    } else if line.contains("://") {
        return None;
    } else {
        PathBuf::from(line)
    };
    if !path.is_absolute()
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    {
        return None;
    }
    Some(path)
}

fn export_stems_to(parent: &Path, song: Project) -> Result<String, String> {
    for number in 1..=1_000 {
        let name = if number == 1 {
            "lite-enable-live Stems".to_owned()
        } else {
            format!("lite-enable-live Stems {number}")
        };
        let path = parent.join(&name);
        match engine::export_stems(&song, &path) {
            Ok(()) => return Ok(format!("Exported four stems to {name}")),
            Err(hound::Error::IoError(error))
                if error.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                continue
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("Could not choose a new stems folder".into())
}

fn filename(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
#[derive(Clone, Copy)]
struct Canvas {
    x: i32,
    y: i32,
    sx: f64,
    sy: f64,
}
impl Canvas {
    fn new(widget: &Frame, height: i32) -> Self {
        Self::fit(widget.x(), widget.y(), widget.w(), widget.h(), height)
    }
    fn fit(x: i32, y: i32, width: i32, height: i32, content_height: i32) -> Self {
        // Keep the controls and piano keys proportionate on widescreen and portrait displays.
        let scale = (f64::from(width.max(1)) / 1060.)
            .min(f64::from(height.max(1)) / f64::from(content_height));
        Self {
            x: x + ((f64::from(width) - 1060. * scale) / 2.).round() as i32,
            y: y + ((f64::from(height) - f64::from(content_height) * scale) / 2.).round() as i32,
            sx: scale,
            sy: scale,
        }
    }
    fn point(self, x: i32, y: i32) -> (i32, i32) {
        (
            (f64::from(x - self.x) / self.sx).floor() as i32,
            (f64::from(y - self.y) / self.sy).floor() as i32,
        )
    }
    fn bounds(self, x: i32, y: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
        let left = (f64::from(x) * self.sx).round() as i32;
        let top = (f64::from(y) * self.sy).round() as i32;
        let right = (f64::from(x + w) * self.sx).round() as i32;
        let bottom = (f64::from(y + h) * self.sy).round() as i32;
        (left + self.x, top + self.y, right - left, bottom - top)
    }
}
thread_local! {
    static CANVAS:Cell<Canvas>=const {Cell::new(Canvas{x:0,y:0,sx:1.,sy:1.})};
}

fn rect(x: i32, y: i32, w: i32, h: i32, color: u32) {
    draw::set_draw_color(Color::from_hex(color));
    let (x, y, w, h) = CANVAS.get().bounds(x, y, w, h);
    draw::draw_rectf(x, y, w, h);
}
#[allow(clippy::too_many_arguments)]
fn text(
    label: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    size: i32,
    color: u32,
    bold: bool,
    align: Align,
) {
    let canvas = CANVAS.get();
    let (x, y, w, h) = canvas.bounds(x, y, w, h);
    let size = (f64::from(size) * canvas.sx.min(canvas.sy)).round().max(1.) as i32;
    draw::set_font(
        if bold {
            Font::HelveticaBold
        } else {
            Font::Helvetica
        },
        size,
    );
    draw::set_draw_color(Color::from_hex(color));
    draw::draw_text2(label, x, y, w, h, align | Align::Inside | Align::Clip);
}
// Small stepped corners stay legible even when the canvas is scaled down.
fn rounded(x: i32, y: i32, w: i32, h: i32, r: i32, color: u32) {
    let radius = r.min(w / 2).min(h / 2);
    rect(x, y + radius, w, h - 2 * radius, color);
    for dy in 0..radius {
        let d = f64::from(radius - dy) - 0.5;
        let inset =
            (f64::from(radius) - (f64::from(radius * radius) - d * d).sqrt()).round() as i32;
        rect(x + inset, y + dy, w - 2 * inset, 1, color);
        rect(x + inset, y + h - 1 - dy, w - 2 * inset, 1, color);
    }
}
fn button(label: &str, x: i32, y: i32, w: i32, h: i32, fill: u32, color: u32) {
    rounded(x, y, w, h, 4, fill);
    text(label, x, y, w, h, 13, color, true, Align::Center);
}

pub fn attach(
    mut frame: Frame,
    playback: Playback,
    tx: SyncSender<Playback>,
    monitor: Arc<Monitor>,
    audio_status: String,
) {
    let state = Rc::new(RefCell::new(Ui {
        playback,
        view: 0,
        keyboard_docked: false,
        keyboard_menu: None,
        typing: 0,
        mouse_note: None,
        keyboard_drag: false,
        wheel_drag: None,
        midi_input: None,
        capture: None,
        tuning_pad: 0,
        automation_channel: 0,
        arrangement_copy: None,
        preset_menu: None,
        live_chord: 0,
        midi_take: None,
        midi_snap: true,
        work: None,
        project_revision: 0,
        work_revision: 0,
        tx,
        monitor,
        audio_status: audio_status.clone(),
        pending: false,
        track: 0,
        scene: 0,
        playhead: 0,
        active_scenes: usize::MAX,
        clip_steps: 0,
        clip_page: 0,
        timeline_page: 0,
        note: None,
        roll_drag: None,
        mixer_drag: None,
        drop_point: None,
        jam: None,
        audio_ready: audio_status == "Audio ready",
        clipboard: None,
        undo: Vec::new(),
        export: None,
        status: "Demo loaded · press Space to play".into(),
    }));
    let view = state.clone();
    frame.draw(move |widget| {
        if let Ok(state) = view.try_borrow() {
            draw::set_draw_color(Color::from_hex(BG));
            draw::draw_rectf(widget.x(), widget.y(), widget.w(), widget.h());
            CANVAS.set(Canvas::new(widget, state.canvas_height()));
            state.paint();
        }
    });
    let input = state.clone();
    frame.handle(move |widget, event| match event {
        Event::Push => {
            let _ = widget.take_focus();
            let Ok(mut state) = input.try_borrow_mut() else {
                return false;
            };
            let (x, y) =
                Canvas::new(widget, state.canvas_height()).point(app::event_x(), app::event_y());
            if (0..1060).contains(&x) && (0..state.canvas_height()).contains(&y) {
                state.click(x, y, app::event_mouse_button() == app::MouseButton::Right);
            }
            widget.redraw();
            true
        }
        Event::DndEnter | Event::DndDrag => true,
        Event::DndRelease => {
            if let Ok(mut state) = input.try_borrow_mut() {
                state.drop_point = Some(
                    Canvas::new(widget, state.canvas_height())
                        .point(app::event_x(), app::event_y()),
                );
            }
            true
        }
        Event::Paste => {
            let Ok(mut state) = input.try_borrow_mut() else {
                return false;
            };
            let Some((x, y)) = state.drop_point.take() else {
                return false;
            };
            state.drop_wav(x, y, &app::event_text());
            widget.redraw();
            true
        }
        Event::DndLeave => {
            if let Ok(mut state) = input.try_borrow_mut() {
                state.drop_point = None;
            }
            true
        }
        Event::Released | Event::Drag => {
            let Ok(mut state) = input.try_borrow_mut() else {
                return false;
            };
            let (x, y) =
                Canvas::new(widget, state.canvas_height()).point(app::event_x(), app::event_y());
            if state.roll_drag.is_some() {
                state.preview_roll_drag(x, y);
                if event == Event::Released {
                    state.finish_roll_drag();
                }
                widget.redraw();
                return true;
            }
            if state.mixer_drag.is_some() {
                state.move_mixer_control(x, y);
                if event == Event::Released {
                    state.mixer_drag = None;
                }
                widget.redraw();
                return true;
            }
            if let Some(pitch) = state.wheel_drag {
                if event == Event::Released {
                    state.wheel_drag = None;
                    if pitch {
                        state.playback.pitch_bend = 0;
                        state.playback.wheel_revision =
                            state.playback.wheel_revision.wrapping_add(1);
                        state.publish();
                    }
                } else {
                    let (x, _) = Canvas::new(widget, state.canvas_height())
                        .point(app::event_x(), app::event_y());
                    state.move_wheel(pitch, x);
                }
                widget.redraw();
                return true;
            }
            if !state.keyboard_enabled() || !state.keyboard_drag {
                return false;
            }
            state.mouse_note = if event == Event::Released {
                state.keyboard_drag = false;
                None
            } else {
                {
                    let (x, y) = Canvas::new(widget, state.canvas_height())
                        .point(app::event_x(), app::event_y());
                    state.keyboard_point(x, y)
                }
            };
            state.sync_keys();
            widget.redraw();
            true
        }
        Event::Focus => true,
        Event::Unfocus => {
            if let Ok(mut state) = input.try_borrow_mut() {
                state.preset_menu = None;
                state.keyboard_menu = None;
                state.roll_drag = None;
                state.mixer_drag = None;
                if state.wheel_drag.take() == Some(true) {
                    state.playback.pitch_bend = 0;
                    state.playback.wheel_revision = state.playback.wheel_revision.wrapping_add(1);
                }
                widget.redraw();
                state.typing = 0;
                state.mouse_note = None;
                state.keyboard_drag = false;
                state.sync_keys();
            }
            true
        }
        Event::KeyUp => {
            let Ok(mut state) = input.try_borrow_mut() else {
                return false;
            };
            if !state.keyboard_enabled() {
                return false;
            }
            let key = app::event_key().bits();
            let Some(note) = u8::try_from(key).ok().and_then(studio::key_note) else {
                return false;
            };
            state.typing &= !(1 << note);
            state.sync_keys();
            widget.redraw();
            true
        }

        Event::KeyDown => {
            let Ok(mut state) = input.try_borrow_mut() else {
                return false;
            };
            let key = app::event_key();
            if let Some((choice, row)) = state.keyboard_menu {
                let count = choice.names(state.playback.key_track).len();
                match key {
                    Key::Escape => state.keyboard_menu = None,
                    Key::Down => state.keyboard_menu = Some((choice, (row + 1) % count)),
                    Key::Up => state.keyboard_menu = Some((choice, (row + count - 1) % count)),
                    Key::Enter => state.select_keyboard_choice(choice, row),
                    _ => return false,
                }
                widget.redraw();
                return true;
            }
            if let Some(row) = state.preset_menu {
                let count = BANKS[state.track].len();
                match key {
                    Key::Escape => state.preset_menu = None,
                    Key::Down => state.preset_menu = Some((row + 1) % count),
                    Key::Up => state.preset_menu = Some((row + count - 1) % count),
                    Key::Enter => {
                        state.preset_menu = None;
                        state.set_preset(row);
                    }
                    _ => return false,
                }
                widget.redraw();
                return true;
            }
            if state.keyboard_enabled() && !app::is_event_ctrl() && !app::is_event_command() {
                if key == Key::Up || key == Key::Down {
                    state.shift_octave(key == Key::Up);
                    widget.redraw();
                    return true;
                }
                if let Some(note) = u8::try_from(key.bits()).ok().and_then(studio::key_note) {
                    state.typing |= 1 << note;
                    state.sync_keys();
                    widget.redraw();
                    return true;
                }
            }
            match key {
                Key::Escape if state.roll_drag.is_some() => state.roll_drag = None,
                Key::Escape => state.stop(),
                Key::Delete if state.view == 0 => state.delete_selected_note(),
                k if k == Key::from_char(' ') => {
                    let arrangement = state.playback.arrangement;
                    state.toggle_play(arrangement);
                }
                k if k == Key::from_char('z')
                    && (app::is_event_ctrl() || app::is_event_command()) =>
                {
                    state.undo()
                }
                _ => return false,
            }
            state.publish();
            widget.redraw();
            true
        }
        _ => false,
    });
    let _ = frame.take_focus();
    let midi_state = state.clone();
    let mut midi_frame = frame.clone();
    app::add_timeout3(0.008, move |handle| {
        if let Ok(mut ui) = midi_state.try_borrow_mut() {
            let Ui {
                midi_input,
                playback,
                midi_take,
                ..
            } = &mut *ui;
            if let Some(input) = midi_input {
                let on_screen = u128::from(playback.keys) << playback.key_base;
                match input.read(
                    &mut playback.midi_notes,
                    &mut playback.pitch_bend,
                    &mut playback.modulation,
                    |at, notes| {
                        if let Some(take) = midi_take {
                            let mut notes = *notes;
                            for (note, vel) in notes.iter_mut().enumerate() {
                                if on_screen & (1_u128 << note) != 0 {
                                    *vel = (*vel).max(108);
                                }
                            }
                            take.update(at, &notes);
                        }
                    },
                ) {
                    Ok(true) => {
                        if ui.keyboard_enabled() {
                            midi_frame.redraw();
                        }
                    }
                    Ok(false) => {}
                    Err(error) => {
                        // Release all hardware notes after losing the input stream.
                        ui.midi_input = None;
                        ui.playback.midi_generation = ui.playback.midi_generation.wrapping_add(1);
                        ui.playback.midi_notes = [0; 128];
                        ui.playback.pitch_bend = 0;
                        ui.playback.modulation = 0;
                        ui.status = error.into();
                        ui.publish();
                        midi_frame.redraw();
                    }
                }
            }
        }
        app::repeat_timeout3(0.008, handle);
    });
    app::add_timeout3(0.04, move |handle| {
        if let Ok(mut state) = state.try_borrow_mut() {
            let limit = state
                .capture
                .as_ref()
                .is_some_and(|(capture, _, _, _)| capture.complete());
            if limit {
                state.record_input();
            }
            if state.pending {
                state.publish();
            }
            let finished = state.finish_file_work();
            state.observe_midi_take();
            if state
                .midi_take
                .as_ref()
                .is_some_and(|take| take.complete(Instant::now()))
            {
                state.record_midi();
            }
            let output_failed = state.monitor.failed.load(Ordering::Relaxed) && state.audio_ready;
            if output_failed {
                state.audio_ready = false;
                state.stop();
                if state.midi_take.is_some() {
                    state.record_midi();
                }
                state.publish();
            }
            let position = state.monitor.step.load(Ordering::Relaxed);
            let mut redraw = finished
                || state.midi_take.is_some()
                || state.view == 1
                || limit
                || state.playhead != position
                || output_failed;
            state.playhead = position;
            let chord = u128::from(state.monitor.chord[0].load(Ordering::Relaxed))
                | (u128::from(state.monitor.chord[1].load(Ordering::Relaxed)) << 64);
            redraw |= chord != state.live_chord;
            state.live_chord = chord;
            let steps = state.monitor.clip_steps.load(Ordering::Relaxed);
            redraw |= state.clip_steps != steps;
            state.clip_steps = steps;
            redraw |= state.finish_jam();
            let scenes = state.monitor.scenes.load(Ordering::Relaxed);
            redraw |= scenes != state.active_scenes;
            state.active_scenes = scenes;
            if let Some(rx) = &state.export {
                match rx.try_recv() {
                    Ok(result) => {
                        state.status = result.unwrap_or_else(|e| format!("Export failed: {e}"));
                        state.export = None;
                        redraw = true;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        state.status = "Export worker stopped".into();
                        state.export = None;
                        redraw = true;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
            if redraw {
                frame.redraw();
            }
        }
        app::repeat_timeout3(0.04, handle);
    });
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn drop_parses_local_wav_paths_only() {
        assert_eq!(
            dropped_path("file:///tmp/big%20kick.WAV\r\n"),
            Some(PathBuf::from("/tmp/big kick.WAV"))
        );
        assert_eq!(
            dropped_path("/tmp/snare.wav"),
            Some(PathBuf::from("/tmp/snare.wav"))
        );
        assert!(dropped_path("file://example.com/tmp/k.wav").is_none());
        assert!(dropped_path("file:///tmp/a%2.wav").is_none());
        assert!(dropped_path("file:///tmp/b.wav\nfile:///tmp/c.wav").is_none());
    }
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    #[test]
    fn fitted_canvas_uses_same_scale_for_drawing_and_input() {
        let wide = Canvas::fit(0, 0, 1920, 795, 795);
        assert_eq!(wide.bounds(0, 0, 1060, 795), (430, 0, 1060, 795));
        assert_eq!(wide.point(574, 400), (144, 400));
        let docked = Canvas::fit(0, 0, 1060, 981, 981);
        assert_eq!(docked.point(144, 847), (144, 847));
        let small = Canvas::fit(0, 0, 530, 400, 795);
        assert_eq!(small.point(small.x + 72, small.y + 200), (144, 400));
    }

    #[test]
    fn faders_clamp_and_controls_do_not_cross_channels() {
        assert_eq!(fader_value(0), 100);
        assert_eq!(fader_value(900), 0);
        assert!(matches!(
            Ui::mixer_control_at(28 + 119, 250),
            Some((0, MixerControl::Fader))
        ));
        assert!(matches!(
            Ui::mixer_control_at(28 + 5 * 166 + 20, 460),
            Some((5, MixerControl::Return))
        ));
        assert!(Ui::mixer_control_at(28 + 4 * 166 + 20, 460).is_none());
        assert!(Ui::mixer_control_at(28 + 155, 350).is_none());
    }
}
