#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod audio;
mod engine;
mod instruments;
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
    let mut win = Window::new(0, 0, 1060, 795, "lite-enable-live").center_screen();
    let frame = Frame::new(0, 0, 1060, 795, None);
    win.end();
    win.size_range(1060, 795, 1060, 795);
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
