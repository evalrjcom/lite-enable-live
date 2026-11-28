use crate::{
    audio::Monitor,
    engine::{
        self, Clip, Playback, Project, BANKS, CLIP_BARS, CLIP_STEPS, DRUMS, EMPTY, MAX_BARS, NOTES,
        SCENES, STEPS, TRACKS,
    },
    samples::{Sample, SAMPLE_BUDGET},
};
use fltk::{
    app, dialog, draw,
    enums::{Align, Color, Event, Font, Key},
    frame::Frame,
    menu::MenuItem,
    prelude::*,
};
use std::{
    cell::RefCell,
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

struct Ui {
    playback: Playback,
    instrument_menus: [MenuItem; 4],
    track: usize,
    scene: usize,
    status: String,
    audio_status: String,
    clipboard: Option<Clip>,
    clip_page: usize,
    timeline_page: usize,
    note: Option<(usize, usize)>,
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
        if self.undo.len() == 64 {
            self.undo.remove(0);
        }
        self.undo.push(self.playback.song.clone());
    }
    fn undo(&mut self) {
        if let Some(song) = self.undo.pop() {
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
            ..Playback::new(song)
        };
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
            for bar in 0..count {
                song.order[bar] = self.monitor.jam_bar(bar);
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
        if self.jam.is_some() {
            self.stop();
            return;
        }
        self.playback.playing = !self.playback.playing || self.playback.arrangement != arrangement;
        self.playback.arrangement = arrangement;
    }
    fn launch(&mut self, scene: usize, track: Option<usize>) {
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
        if self.jam.is_some() || (action >= 3 && self.export.is_some()) {
            return;
        }
        let (mode, filter, title, extension) = match action {
            1 => (
                dialog::NativeFileChooserType::BrowseFile,
                "Project files\t*.{lite-enable-live,looplight}",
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
            1 => match Project::load(&path) {
                Ok(song) => {
                    self.replace(song);
                    self.status = format!("Opened {name}");
                }
                Err(e) => self.status = format!("Open failed: {e}"),
            },
            2 => {
                self.status = match self.playback.song.save(&path) {
                    Ok(()) => format!("Saved {name}"),
                    Err(e) => format!("Save failed: {e}"),
                }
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
    fn import(&mut self, path: &Path, target: ImportTarget) {
        match Sample::load(path) {
            Ok(sample) => {
                let song = &self.playback.song;
                let old = match target {
                    ImportTarget::Clip(scene, track) => &song.clips[scene][track].audio,
                    ImportTarget::Drum(pad) => &song.drum_samples[pad],
                };
                if song.sample_count() - old.as_ref().map_or(0, Sample::len) + sample.len()
                    > SAMPLE_BUDGET
                {
                    self.status = "Project sample memory limit reached".into();
                    return;
                }
                self.checkpoint();
                self.status = format!("Loaded {}", sample.name);
                match target {
                    ImportTarget::Clip(scene, track) => {
                        let bars =
                            (sample.duration() * self.playback.song.bpm as f32 / 240.).ceil() as u8;
                        let clip = &mut self.playback.song.clips[scene][track];
                        clip.bars = bars.clamp(1, CLIP_BARS as u8);
                        if bars > CLIP_BARS as u8 {
                            self.status = format!(
                                "Loaded {} · playback uses the first four bars at this tempo",
                                sample.name
                            );
                        }
                        clip.audio = Some(sample);
                        self.track = track;
                        self.scene = scene;
                        self.clip_page = 0;
                        self.note = None;
                    }
                    ImportTarget::Drum(pad) => self.playback.song.drum_samples[pad] = Some(sample),
                }
                self.publish();
            }
            Err(e) => self.status = format!("WAV import failed: {e}"),
        }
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
    fn edit_note(&mut self, step: usize, lane: usize, select_only: bool) {
        let clip = &self.playback.song.clips[self.scene][self.track];
        if clip.audio.is_some() {
            return;
        }
        let present = clip.steps[step] & (1 << lane) != 0;
        if select_only {
            self.note = present.then_some((step, lane));
            return;
        }
        if !present && self.track != 0 {
            if let Some(start) = (0..step)
                .rev()
                .find(|&start| clip.steps[start] & (1 << lane) != 0)
            {
                if start + usize::from(clip.duration[start][lane]) > step {
                    self.note = Some((start, lane));
                    return;
                }
            }
        }
        self.checkpoint();
        let clip = &mut self.playback.song.clips[self.scene][self.track];
        clip.steps[step] ^= 1 << lane;
        clip.duration[step][lane] = if present { 0 } else { 2 };
        clip.velocity[step][lane] = if present { 0 } else { 100 };
        self.note = (!present).then_some((step, lane));
    }
    fn note_control(&mut self, duration: bool, x: i32) {
        let Some((step, lane)) = self.note else {
            return;
        };
        self.checkpoint();
        let clip = &mut self.playback.song.clips[self.scene][self.track];
        if duration {
            let remaining = (clip.bars as usize * STEPS).saturating_sub(step).max(1);
            clip.duration[step][lane] = (1 + (x - 880) as usize * (remaining - 1) / 151) as u8;
        } else {
            clip.velocity[step][lane] = (1 + (x - 880) * 126 / 151) as u8;
        }
    }
    fn click(&mut self, x: i32, y: i32, right: bool) {
        if (24..56).contains(&y) {
            match x {
                204..=277 => self.toggle_play(false),
                282..=345 => self.stop(),
                490..=652 => self.record_jam(),
                357..=382 | 456..=481 if self.jam.is_none() => {
                    self.checkpoint();
                    let delta = if x < 400 { -1 } else { 1 };
                    self.playback.song.bpm =
                        (self.playback.song.bpm as i32 + delta).clamp(40, 240) as u16;
                }
                664..=729 if self.jam.is_none() => {
                    if dialog::choice2_default("Start a blank project?", "Cancel", "New", "")
                        == Some(1)
                    {
                        self.replace(Project::blank());
                        self.status = "Blank project · select a clip and add steps".into();
                    }
                }
                734..=799 => self.file(1),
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
        } else if (400..560).contains(&y) && (144..848).contains(&x) {
            let step = self.clip_page * STEPS + ((x - 144) / 44) as usize;
            let lane = self.lane(((y - 400) / 20) as usize);
            self.edit_note(step, lane, right);
        } else if self.track == 0
            && self.playback.song.clips[self.scene][0].audio.is_none()
            && (28..140).contains(&x)
            && (400..560).contains(&y)
        {
            let pad = ((y - 400) / 20) as usize;
            if right {
                self.checkpoint();
                self.playback.song.drum_samples[pad] = None;
                self.status = format!("{} reset to the built-in kit", DRUMS[pad]);
            } else {
                self.choose_wav(ImportTarget::Drum(pad));
            }
        } else if (880..1032).contains(&x) && (385..563).contains(&y) {
            match y {
                406..=434 => {
                    let bank = BANKS[self.track];
                    let current = self.playback.song.preset[self.track] as usize;
                    let choice = if right {
                        Some((current + bank.len() - 1) % bank.len())
                    } else {
                        let x = app::event_x_root() - x + 880;
                        let y = app::event_y_root() - y + 435;
                        self.instrument_menus[self.track]
                            .popup(x, y)
                            .and_then(|item| item.label())
                            .and_then(|label| bank.iter().position(|&name| name == label))
                    };
                    if let Some(selected) = choice.filter(|&selected| selected != current) {
                        self.checkpoint();
                        self.playback.song.preset[self.track] = selected as u8;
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
        } else if (356..387).contains(&y) {
            match x {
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
                            self.clip_page
                                .min(song.clips[self.scene][track].bars as usize - 1),
                        )
                    });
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
                self.checkpoint();
                let value = &mut self.playback.song.order[bar][track];
                if right {
                    *value = EMPTY;
                } else {
                    let clip = &self.playback.song.clips[self.scene][track];
                    let phase = self.clip_page.min(clip.bars as usize - 1);
                    *value = engine::placement(self.scene, phase);
                }
            }
        }
        self.publish();
    }
    fn paint(&self) {
        let song = &self.playback.song;
        let position = self.playhead;
        let running = self.playback.playing;
        rect(0, 0, 1060, 795, BG);
        text("lite-enable-live", 28, 15, 158, 46, 22, INK, true, Align::Left);
        button(
            if running && !self.playback.arrangement {
                "Stop"
            } else {
                "Play clips"
            },
            204,
            24,
            74,
            32,
            MINT,
            BG,
        );
        button("Stop", 282, 24, 64, 32, TILE, INK);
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

        text("Clip launcher", 28, 72, 230, 32, 22, INK, true, Align::Left);
        text(
            "Click to edit  ·  Right-click to launch next bar  ·  Drop WAV on a clip",
            280,
            76,
            750,
            24,
            13,
            DIM,
            false,
            Align::Right,
        );
        text("SCENES", 28, 119, 120, 27, 12, DIM, true, Align::Left);
        for (track, name) in TRACKS.iter().enumerate() {
            let x = 176 + track as i32 * 216;
            rect(x, 119, 4, 25, ACCENTS[track]);
            text(name, x + 12, 117, 185, 29, 16, INK, true, Align::Left);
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
        let clip = &song.clips[self.scene][self.track];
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
                        } else {
                            notes[lane].to_owned()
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
                    let duration = if self.track == 0 {
                        1
                    } else {
                        usize::from(clip.duration[step][lane]).max(1)
                    };
                    let next = (step + 1..(step + duration).min(CLIP_STEPS))
                        .find(|&i| clip.steps[i] & (1 << lane) != 0)
                        .unwrap_or(step + duration);
                    let start = step.max(first);
                    let end = next.min(first + STEPS);
                    if end <= start {
                        continue;
                    }
                    let x = 144 + (start - first) as i32 * 44;
                    let y = 400 + self.lane(lane) as i32 * 20;
                    let selected = self.note == Some((step, lane));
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
                        (end - start) as i32 * 44 - 2,
                        h,
                        if selected { INK } else { accent },
                    );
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
        if let Some((step, lane)) = self.note {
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
                let remaining = (clip.bars as usize * STEPS - step).max(1);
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
                    "Right-click to select a note"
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
                    "Stop"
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
            text(name, 39, y, 92, 21, 13, INK, true, Align::Left);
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
                let label = if phase == 0 {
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
fn rect(x: i32, y: i32, w: i32, h: i32, color: u32) {
    draw::set_draw_color(Color::from_hex(color));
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
fn button(label: &str, x: i32, y: i32, w: i32, h: i32, fill: u32, color: u32) {
    rect(x, y, w, h, fill);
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
        instrument_menus: BANKS.map(MenuItem::new),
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
        drop_point: None,
        jam: None,
        audio_ready: audio_status == "Audio ready",
        clipboard: None,
        undo: Vec::new(),
        export: None,
        status: "Demo loaded · press Space to play".into(),
    }));
    let view = state.clone();
    frame.draw(move |_| {
        if let Ok(state) = view.try_borrow() {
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
            state.click(
                app::event_x(),
                app::event_y(),
                app::event_mouse_button() == app::MouseButton::Right,
            );
            widget.redraw();
            true
        }
        Event::DndEnter | Event::DndDrag => true,
        Event::DndRelease => {
            if let Ok(mut state) = input.try_borrow_mut() {
                state.drop_point = Some((app::event_x(), app::event_y()));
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
        Event::Focus | Event::Unfocus => true,
        Event::KeyDown => {
            let Ok(mut state) = input.try_borrow_mut() else {
                return false;
            };
            let key = app::event_key();
            match key {
                Key::Escape => state.stop(),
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
    app::add_timeout3(0.04, move |handle| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if state.pending {
                state.publish();
            }
            let position = state.monitor.step.load(Ordering::Relaxed);
            let mut redraw =
                state.playhead != position || state.monitor.failed.load(Ordering::Relaxed);
            state.playhead = position;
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
                        state.status = result
                            .map_or_else(|e| format!("Export failed: {e}"), |message| message);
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
