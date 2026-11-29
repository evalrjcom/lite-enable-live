# lite-enable-live 0.5

A Rust and FLTK music workstation with clip launching, an arrangement, layered drum kits and synths, and WAV mix and stem export.

## Build and run

Install Rust, a C++ toolchain, and CMake 3.28 or newer. On Debian or Ubuntu:

```sh
sudo apt install build-essential cmake pkg-config libasound2-dev libx11-dev libxext-dev libxft-dev libxinerama-dev libxcursor-dev libxfixes-dev libxrender-dev libxrandr-dev libfontconfig1-dev
cargo build --release --locked
cargo run --release --locked
```

Windows source builds require Rust MSVC and Visual Studio C++ Build Tools. The resulting executable is named `lite-enable-live`. Run `cargo test --locked` to exercise the engine and project format.

## Workflow

- **Clips and arrangement.** Click a scene to launch it, or right-click a clip to launch it individually. The launcher names the notes held by the Chords track during playback and previews the selected scene’s chord while stopped. Mute and Solo are beside each track in the launcher and arrangement. Click the preset button to open its in-window menu, then click a choice or use the arrow keys and Enter. **Record Jam** captures these launches onto the timeline. The arrangement holds up to 32 bars across four tracks. Click a cell to place the chosen scene and clip page. Shift-click nudges a cell later by a sixteenth note, and Shift-right-click nudges it earlier. Alt-click within a cell sets its length in sixteenth notes. Alt-right-click restores full length. Timing offsets crop at the cell boundary. Ctrl-click copies a cell and Ctrl-Shift-click pastes it. Right-click clears a cell.
- **Audio takes.** Select a scene and track, then click **Record audio** to capture the default input for up to 16 seconds. Click **Stop take** to put the audio in that slot. **Trim / fade** uses start, end and fade times in seconds. **Split** places the second half in an empty scene on the same track. Takes and WAV imports are embedded in the project. The recorder captures an independent clip, with no timeline punch-in or input pass-through.
- **Studio console.** Open **Mixer** for track level, pan, mute and solo, stereo peak LEDs, and slower RMS-based VU markers. Route each track directly to Master or through Group, and feed the stereo echo return with per-track sends. Click a lane tab to edit level automation and right-click a track tab to cycle through level, pan and send. Click within a bar to add a point, and right-click within a bar to clear it. Points interpolate during arrangement playback.
- **Drum tuning.** Open **Drum tuning**, choose a project root, then select a pad and assign a natural-minor degree or bypass. Built-in sounds use the kit’s tuning. Imported drum WAVs are analyzed for stable pitch on import, and a manual source-note override is available. Tuning changes the playback speed of that pad, so it also changes the duration.
- **Keyboard and chords.** Open **Keyboard** to play with the mouse or with the QWERTY, home, and bottom rows from **Q through /** for white keys. **1–9** play the first nine black keys. Pick a synth track, select a keyboard-only preset, or shift octave. Each C key shows its octave. Choose **Dock keyboard** to play from the bottom of the launcher or mixer, and **Hide dock** to collapse it. The keyboard lists the held notes and identifies triads, sixths, sevenths, ninths, added ninths, suspended chords and inversions. Progression buttons fill the selected scene’s Chords clip in the project’s natural-minor key.

### MIDI performance

Open **Keyboard**, click **MIDI**, and choose the input port by number.
Use **0** to disconnect. Hardware notes use their incoming pitch and
velocity, even with the keyboard view closed. The dock and full keyboard
show the chord formed by held hardware and computer keys.

The hardware pitch wheel bends up to two semitones in either direction.
The modulation wheel (CC1) adds vibrato and brightness. The on-screen
**Pitch** and **Mod** controls work by click and drag. Pitch returns to
center when released and Mod stays where you leave it.

## Projects and export

Older Looplight projects are accepted. New projects use the `.lite-enable-live` extension. **Mix WAV** exports a stereo mix, and **Stems** exports four aligned stereo WAVs. The console’s solo switches are live audition controls. Project mute, levels, routing, echo and automation are used for rendering.

```sh
lite-enable-live --render-demo demo.wav
lite-enable-live --render song.lite-enable-live mix.wav
lite-enable-live --stems song.lite-enable-live new-stems-directory
```

The source repository contains the application and third-party notices. The instrument bank is generated at startup from the source.
