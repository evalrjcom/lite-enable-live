#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod audio;
mod engine;
mod instruments;
mod midi;
mod performance;
mod samples;
mod studio;
mod ui;

use engine::{Playback, Project};
use fltk::{app, frame::Frame, prelude::*, window::Window};
use std::{
    path::Path,
    sync::{mpsc, Arc},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag, path] if flag == "--render-demo" => {
            engine::export(Project::demo(), Path::new(path))?;
            return Ok(());
        }
        [flag, project, path] if flag == "--render" => {
            engine::export(Project::load(Path::new(project))?, Path::new(path))?;
            return Ok(());
        }
        [flag, project, folder] if flag == "--stems" => {
            engine::export_stems(&Project::load(Path::new(project))?, Path::new(folder))?;
            return Ok(());
        }
        [] => {}
        _ => return Err(
            "Usage: lite-enable-live [--render-demo OUTPUT.wav | --render PROJECT.lite-enable-live OUTPUT.wav | --stems PROJECT.lite-enable-live NEW_FOLDER]"
                .into(),
        ),
    }
    let app = app::App::default();
    let (tx, rx) = mpsc::sync_channel(8);
    let monitor = Arc::new(audio::Monitor::default());
    let stream = audio::start(rx, monitor.clone());
    let status = match &stream {
        Ok(_) => "Audio ready".to_string(),
        Err(error) => {
            eprintln!("Audio unavailable: {error}");
            "Audio unavailable · WAV export is available".to_string()
        }
    };
    let (mx, my) = app::get_mouse();
    let screen = app::screen_num(mx, my);
    let (sx, sy, sw, sh) = app::screen_work_area(screen);
    let scale = (f64::from(sw.saturating_sub(32)) / 1060.)
        .min(f64::from(sh.saturating_sub(72)) / 795.)
        .clamp(0.25, 1.);
    let w = (1060. * scale).round() as i32;
    let h = (795. * scale).round() as i32;
    let mut win = Window::new(
        sx + (sw - w) / 2,
        sy + (sh - h) / 2,
        w,
        h,
        "lite-enable-live",
    );
    let frame = Frame::new(0, 0, w, h, None);
    win.end();
    win.resizable(&frame);
    win.size_range(w.min(640), h.min(480), 0, 0);
    ui::attach(
        frame.clone(),
        Playback::new(Project::demo()),
        tx,
        monitor,
        status,
    );
    win.show();
    app::set_focus(&frame);
    app.run()?;
    drop(stream);
    Ok(())
}
