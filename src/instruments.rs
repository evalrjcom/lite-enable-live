use std::{array, f32::consts::TAU, sync::OnceLock};

pub const PATCH_COUNT: usize = 8;
pub const KIT_COUNT: usize = 10;
const STRIKES: usize = 2;
const TABLE_LEN: usize = 1024;
const HARMONICS: [usize; 7] = [96, 48, 24, 12, 6, 3, 1];
const DRUM_RATE: f32 = 48_000.;
const VELOCITIES: [f32; 5] = [0.25, 0.48, 0.72, 0.97, 1.27];

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Saw,
    Pulse,
    Triangle,
}

pub struct Patch {
    wave: Wave,
    layer: Wave,
    ratio: f32,
    layer_gain: f32,
    cents: f32,
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
    low: f32,
    high: f32,
    width: f32,
    gain: f32,
}

fn patch(track: usize, index: u8) -> &'static Patch {
    &PATCHES[track - 1][index as usize]
}

use Wave::{Pulse, Saw, Sine, Triangle};
#[rustfmt::skip]
const PATCHES: [[Patch; PATCH_COUNT]; 3] = [
    [
        Patch { wave: Sine, layer: Triangle, ratio: 2., layer_gain: 0.28, cents: 0., attack: 0.004, decay: 0.27, sustain: 0.81, release: 0.065, low: 430., high: 1900., width: 0., gain: 0.38 },
        Patch { wave: Pulse, layer: Sine, ratio: 1., layer_gain: 0.40, cents: 0., attack: 0.006, decay: 0.12, sustain: 0.65, release: 0.055, low: 420., high: 2700., width: 0.02, gain: 0.31 },
        Patch { wave: Saw, layer: Triangle, ratio: 1., layer_gain: 0.45, cents: 2., attack: 0.005, decay: 0.10, sustain: 0.58, release: 0.075, low: 265., high: 3400., width: 0.065, gain: 0.35 },
        Patch { wave: Pulse, layer: Sine, ratio: 2., layer_gain: 0.29, cents: 4., attack: 0.009, decay: 0.18, sustain: 0.73, release: 0.09, low: 700., high: 4200., width: 0.17, gain: 0.32 },
        Patch { wave: Sine, layer: Saw, ratio: 2., layer_gain: 0.32, cents: 1.2, attack: 0.003, decay: 0.095, sustain: 0.79, release: 0.12, low: 410., high: 1850., width: 0.04, gain: 0.40 },
        Patch { wave: Triangle, layer: Sine, ratio: 2.003, layer_gain: 0.30, cents: 1., attack: 0.004, decay: 0.12, sustain: 0.49, release: 0.095, low: 760., high: 3800., width: 0.10, gain: 0.33 },
        Patch { wave: Saw, layer: Pulse, ratio: 1.995, layer_gain: 0.38, cents: 3.5, attack: 0.003, decay: 0.26, sustain: 0.28, release: 0.08, low: 235., high: 5300., width: 0.19, gain: 0.32 },
        Patch { wave: Saw, layer: Triangle, ratio: 0.5, layer_gain: 0.43, cents: 6., attack: 0.018, decay: 0.32, sustain: 0.81, release: 0.22, low: 780., high: 3800., width: 0.44, gain: 0.30 },
    ],
    [
        Patch { wave: Triangle, layer: Sine, ratio: 3., layer_gain: 0.20, cents: 3., attack: 0.008, decay: 0.16, sustain: 0.48, release: 0.15, low: 990., high: 5200., width: 0.22, gain: 0.16 },
        Patch { wave: Saw, layer: Sine, ratio: 2.01, layer_gain: 0.23, cents: 9., attack: 0.16, decay: 0.53, sustain: 0.85, release: 0.42, low: 1450., high: 3600., width: 0.8, gain: 0.13 },
        Patch { wave: Sine, layer: Triangle, ratio: 2., layer_gain: 0.47, cents: 0.7, attack: 0.014, decay: 0.24, sustain: 0.94, release: 0.13, low: 2200., high: 6300., width: 0.22, gain: 0.14 },
        Patch { wave: Saw, layer: Saw, ratio: 1., layer_gain: 0.48, cents: 13., attack: 0.070, decay: 0.42, sustain: 0.81, release: 0.33, low: 820., high: 3900., width: 0.84, gain: 0.14 },
        Patch { wave: Triangle, layer: Sine, ratio: 2.001, layer_gain: 0.42, cents: 1.4, attack: 0.003, decay: 0.46, sustain: 0.36, release: 0.28, low: 1250., high: 7000., width: 0.26, gain: 0.15 },
        Patch { wave: Saw, layer: Pulse, ratio: 2., layer_gain: 0.23, cents: 4., attack: 0.043, decay: 0.30, sustain: 0.76, release: 0.21, low: 1080., high: 5300., width: 0.54, gain: 0.17 },
        Patch { wave: Triangle, layer: Sine, ratio: 2.01, layer_gain: 0.37, cents: 7., attack: 0.13, decay: 0.56, sustain: 0.88, release: 0.40, low: 1850., high: 4600., width: 0.72, gain: 0.14 },
        Patch { wave: Sine, layer: Sine, ratio: 3.93, layer_gain: 0.44, cents: 2., attack: 0.003, decay: 0.32, sustain: 0.19, release: 0.32, low: 1650., high: 8900., width: 0.33, gain: 0.17 },
    ],
    [
        Patch { wave: Saw, layer: Triangle, ratio: 2., layer_gain: 0.33, cents: 5., attack: 0.004, decay: 0.12, sustain: 0.22, release: 0.13, low: 890., high: 7000., width: 0.37, gain: 0.25 },
        Patch { wave: Pulse, layer: Triangle, ratio: 1., layer_gain: 0.22, cents: 6., attack: 0.014, decay: 0.23, sustain: 0.74, release: 0.13, low: 1520., high: 6500., width: 0.30, gain: 0.22 },
        Patch { wave: Sine, layer: Sine, ratio: 2.73, layer_gain: 0.57, cents: 1., attack: 0.003, decay: 0.19, sustain: 0.37, release: 0.30, low: 2100., high: 9500., width: 0.42, gain: 0.24 },
        Patch { wave: Saw, layer: Pulse, ratio: 1.5, layer_gain: 0.32, cents: 8., attack: 0.017, decay: 0.28, sustain: 0.79, release: 0.16, low: 1850., high: 7600., width: 0.5, gain: 0.20 },
        Patch { wave: Triangle, layer: Sine, ratio: 2., layer_gain: 0.18, cents: 2., attack: 0.026, decay: 0.18, sustain: 0.83, release: 0.095, low: 1400., high: 5100., width: 0.20, gain: 0.28 },
        Patch { wave: Saw, layer: Pulse, ratio: 1., layer_gain: 0.21, cents: 11., attack: 0.014, decay: 0.21, sustain: 0.77, release: 0.135, low: 1600., high: 6600., width: 0.82, gain: 0.21 },
        Patch { wave: Triangle, layer: Sine, ratio: 2.008, layer_gain: 0.33, cents: 2., attack: 0.004, decay: 0.11, sustain: 0.31, release: 0.13, low: 930., high: 8300., width: 0.35, gain: 0.21 },
        Patch { wave: Pulse, layer: Triangle, ratio: 2., layer_gain: 0.24, cents: 5., attack: 0.033, decay: 0.25, sustain: 0.69, release: 0.19, low: 980., high: 5700., width: 0.38, gain: 0.23 },
    ],
];

type Tables = [[[f32; TABLE_LEN]; HARMONICS.len()]; 4];
type DrumHit = Box<[[i16; 2]]>;
type DrumBank = [[[[DrumHit; VELOCITIES.len()]; STRIKES]; 8]; KIT_COUNT];

pub struct Instruments {
    tables: Tables,
    drums: DrumBank,
}

pub fn instruments() -> &'static Instruments {
    static BANK: OnceLock<Instruments> = OnceLock::new();
    // Prime the shared instrument bank while constructing the engine, outside the callback.
    BANK.get_or_init(|| Instruments {
        tables: array::from_fn(|wave| {
            array::from_fn(|band| {
                array::from_fn(|sample| {
                    let phase = sample as f32 / TABLE_LEN as f32 * TAU;
                    (1..=HARMONICS[band])
                        .map(|n| {
                            let nf = n as f32;
                            let weight = match wave {
                                0 => {
                                    if n == 1 {
                                        1.
                                    } else {
                                        0.
                                    }
                                }
                                1 => 0.60 / nf,
                                2 => {
                                    if n % 2 != 0 {
                                        0.86 / nf
                                    } else {
                                        0.
                                    }
                                }
                                _ => {
                                    if n % 2 == 0 {
                                        0.
                                    } else if n % 4 == 1 {
                                        0.81 / (nf * nf)
                                    } else {
                                        -0.81 / (nf * nf)
                                    }
                                }
                            };
                            weight * (phase * nf).sin()
                        })
                        .sum()
                })
            })
        }),
        drums: array::from_fn(|kit| {
            array::from_fn(|pad| {
                array::from_fn(|strike| {
                    array::from_fn(|layer| drum_one_shot(kit, pad, layer, strike))
                })
            })
        }),
    })
}

fn wavetable_band(increment: f32) -> usize {
    HARMONICS
        .iter()
        .position(|&n| n as f32 * increment <= 0.46)
        .unwrap_or(HARMONICS.len() - 1)
}
fn filter_coefficient(hz: f32, rate: f32) -> f32 {
    1. - (-TAU * hz.min(rate * 0.43) / rate).exp()
}
fn low_pass(state: &mut f32, input: f32, coefficient: f32) -> f32 {
    *state += coefficient * (input - *state);
    *state
}

#[derive(Clone, Copy, Default)]
pub struct Synth {
    phase: [f32; 5],
    motion: f32,
    motion_step: f32,
    breath: f32,
    rng: u32,
    increment: [f32; 5],
    pitch_delta: f32,
    target_pitch: f32,
    target_modulation: f32,
    expression_alpha: f32,
    modulation: f32,
    bands: [usize; 5],
    low: f32,
    high: f32,
    filter: [[f32; 2]; 2],
    attack: f32,
}

impl Synth {
    pub fn new(track: usize, index: u8, hz: f32, rate: f32, gate: f32, velocity: f32) -> Self {
        let p = patch(track, index);
        let up = 2_f32.powf(p.cents / 1200.);
        let color = &LAYERS[track - 1][index as usize];
        let increment = [
            hz / (up * rate),
            hz * up / rate,
            (hz * p.ratio / rate).min(0.44),
            (hz * color.ratio / rate).min(0.44),
            hz * 0.5 / rate,
        ];
        let motion_step = TAU * color.motion_hz / rate;
        Self {
            phase: [0., if p.width > 0.1 { 0.17 } else { 0. }, 0., 0.07, 0.],
            motion_step,
            rng: hz.to_bits() ^ 0xa49a_f3d5,
            increment,
            expression_alpha: 1. - (-1. / (0.006 * rate)).exp(),
            bands: increment.map(|step| wavetable_band(step * 1.007)),
            low: filter_coefficient(p.low, rate),
            high: filter_coefficient(p.low + (p.high - p.low) * velocity.clamp(0.2, 1.), rate),
            attack: p.attack.min(gate * 0.56),
            ..Self::default()
        }
    }
    pub fn release(track: usize, index: u8) -> f32 {
        patch(track, index).release
    }

    pub fn set_expression(&mut self, pitch: f32, modulation: f32) {
        if self.target_pitch != pitch - 1. || self.target_modulation != modulation {
            self.target_pitch = pitch - 1.;
            self.target_modulation = modulation;
            self.bands = self
                .increment
                .map(|step| wavetable_band((step * pitch * 1.03).min(0.46)));
        }
    }

    pub fn frame(
        &mut self,
        bank: &Instruments,
        track: usize,
        index: u8,
        t: f32,
        gate: f32,
    ) -> [f32; 2] {
        self.pitch_delta += (self.target_pitch - self.pitch_delta) * self.expression_alpha;
        self.modulation += (self.target_modulation - self.modulation) * self.expression_alpha;
        let p = patch(track, index);
        let contour = |time: f32| {
            if time < self.attack {
                let x = time / self.attack;
                x * x * (3. - 2. * x)
            } else {
                let x = (1. - (time - self.attack) / p.decay).max(0.);
                p.sustain + (1. - p.sustain) * x * x
            }
        };
        let env = if t <= gate {
            contour(t)
        } else {
            let x = (1. - (t - gate) / p.release).max(0.);
            contour(gate) * x * x
        };
        let read = |voice: usize, wave: Wave| {
            let i = self.phase[voice] * TABLE_LEN as f32;
            let sample = i as usize & (TABLE_LEN - 1);
            let table = &bank.tables[wave as usize][self.bands[voice]];
            let a = table[sample];
            a + (table[(sample + 1) & (TABLE_LEN - 1)] - a) * i.fract()
        };
        let a = read(0, p.wave);
        let b = read(1, p.wave);
        let color = (1. - t / (p.decay * 1.5)).max(0.);
        let layer = read(2, p.layer) * p.layer_gain * (0.35 + 0.65 * color);
        let texture = &LAYERS[track - 1][index as usize];
        let life = self.motion.sin();
        self.motion = (self.motion + self.motion_step) % TAU;
        let transient = next_noise(&mut self.rng);
        self.breath += 0.12 * (transient - self.breath);
        let character = read(3, texture.wave) * texture.gain * (0.40 + color * 0.60);
        let air = (transient - self.breath) * texture.air * color * color;
        let root = read(4, Sine) * texture.sub;
        let mid = (a + b) * 0.5 + layer + character + root + air;
        let side = ((a - b) * (0.42 + life * 0.06) + character * 0.12) * p.width;
        let brightness =
            (color * color * 0.91 + 0.045 * (1. + life) + self.modulation * 0.35).min(1.);
        let cutoff = self.low + (self.high - self.low) * brightness;
        let vibrato = 1.
            + self.pitch_delta
            + life * (texture.vibrato * (t * 4.).min(1.) + self.modulation * 0.009);
        for (phase, step) in self.phase.iter_mut().zip(self.increment) {
            *phase = (*phase + (step * vibrato).min(0.46)).fract();
        }
        array::from_fn(|ch| {
            let stereo = mid + if ch == 0 { side } else { -side };
            let first = low_pass(&mut self.filter[ch][0], stereo, cutoff);
            low_pass(&mut self.filter[ch][1], first, cutoff) * env * p.gain
        })
    }
}

// A separately tuned character layer and a centered sub, with patch-specific motion and transients.
struct Texture {
    wave: Wave,
    ratio: f32,
    gain: f32,
    sub: f32,
    air: f32,
    motion_hz: f32,
    vibrato: f32,
}
impl Texture {
    const fn new(
        wave: Wave,
        ratio: f32,
        gain: f32,
        sub: f32,
        air: f32,
        motion_hz: f32,
        vibrato: f32,
    ) -> Self {
        Self {
            wave,
            ratio,
            gain,
            sub,
            air,
            motion_hz,
            vibrato,
        }
    }
}
#[rustfmt::skip]
const LAYERS: [[Texture; PATCH_COUNT]; 3] = [
    [
        Texture::new(Sine, 3., 0.040, 0., 0.006, 2., 0.),
        Texture::new(Triangle, 2., 0.10, 0.04, 0.013, 2.3, 0.0003),
        Texture::new(Pulse, 3., 0.12, 0.07, 0.016, 3.2, 0.0004),
        Texture::new(Saw, 1.003, 0.13, 0.07, 0.011, 2.8, 0.0008),
        Texture::new(Sine, 1.5, 0.11, 0.03, 0.012, 3.4, 0.0002),
        Texture::new(Sine, 4.02, 0.24, 0.07, 0.039, 4.8, 0.0003),
        Texture::new(Pulse, 3., 0.31, 0.11, 0.037, 5.3, 0.0008),
        Texture::new(Saw, 1.005, 0.32, 0.08, 0.023, 2.7, 0.0014),
    ],
    [
        Texture::new(Sine, 4.02, 0.17, 0., 0.036, 2.9, 0.0003),
        Texture::new(Triangle, 1.503, 0.16, 0.03, 0.013, 3.5, 0.0018),
        Texture::new(Sine, 3., 0.25, 0., 0.008, 5.9, 0.0008),
        Texture::new(Triangle, 1.997, 0.22, 0.025, 0.040, 4.8, 0.0022),
        Texture::new(Sine, 4.055, 0.34, 0., 0.079, 3.7, 0.0005),
        Texture::new(Saw, 1.004, 0.25, 0.045, 0.029, 4.8, 0.0018),
        Texture::new(Sine, 1.503, 0.34, 0., 0.051, 3.3, 0.0030),
        Texture::new(Sine, 5.418, 0.32, 0., 0.034, 5., 0.0002),
    ],
    [
        Texture::new(Sine, 3.004, 0.18, 0., 0.046, 4., 0.0011),
        Texture::new(Triangle, 2.01, 0.16, 0., 0.021, 5.4, 0.0021),
        Texture::new(Sine, 4.82, 0.34, 0., 0.020, 3.3, 0.0005),
        Texture::new(Sine, 2.004, 0.20, 0.047, 0.032, 5.6, 0.0022),
        Texture::new(Sine, 3., 0.35, 0., 0.23, 5.3, 0.0035),
        Texture::new(Saw, 0.998, 0.27, 0.075, 0.031, 5.4, 0.0026),
        Texture::new(Sine, 5.73, 0.31, 0., 0.065, 4.2, 0.0007),
        Texture::new(Triangle, 2.997, 0.28, 0.035, 0.076, 4.9, 0.0030),
    ],
];

fn next_noise(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    (*seed as i32) as f32 / i32::MAX as f32
}

#[derive(Clone, Copy, Default)]
pub struct DrumVoice {
    pub duration: f32,
    strike: usize,
    lower: usize,
    blend: f32,
}

impl DrumVoice {
    pub fn new(kit: u8, pad: usize, hit: usize, velocity: f32, bank: &Instruments) -> Self {
        let strike = hit % STRIKES;
        let lower = VELOCITIES
            .iter()
            .rposition(|&v| v <= velocity)
            .unwrap_or(0)
            .min(VELOCITIES.len() - 2);
        let blend = ((velocity - VELOCITIES[lower]) / (VELOCITIES[lower + 1] - VELOCITIES[lower]))
            .clamp(0., 1.);
        let duration = bank.drums[kit as usize][pad][strike][0].len() as f32 / DRUM_RATE;
        Self {
            duration,
            strike,
            lower,
            blend,
        }
    }

    pub fn frame(&self, bank: &Instruments, kit: u8, pad: usize, elapsed: f32) -> [f32; 2] {
        let layers = &bank.drums[kit as usize][pad][self.strike];
        let pos = elapsed * DRUM_RATE;
        let lo = pos as usize;
        let frac = pos.fract();
        let sample = |layer: usize, ch| {
            let a = f32::from(layers[layer].get(lo).copied().unwrap_or_default()[ch]);
            let b = f32::from(layers[layer].get(lo + 1).copied().unwrap_or_default()[ch]);
            a + (b - a) * frac
        };
        array::from_fn(|ch| {
            (sample(self.lower, ch) * (1. - self.blend) + sample(self.lower + 1, ch) * self.blend)
                / 32768.
        })
    }
}

#[derive(Clone, Copy)]
struct Kit {
    kick: f32,
    decay: [f32; 8],
    tone: f32,
    grit: f32,
    width: f32,
    model: Model,
}

// Character values tune separate physical components, not just overall pitch and decay.
#[derive(Clone, Copy, Default)]
enum Model {
    #[default]
    Analog,
    Circuit,
    Digital,
    Sub,
    Hybrid,
    Acoustic,
    Industrial,
}

#[rustfmt::skip]
const KITS: [Kit; KIT_COUNT] = [
    Kit::new(51., [0.105, 0.064, 0.023, 0.106, 0.067, 0.115, 0.095, 0.042], 1., 0.90, 0.38, Model::Analog),
    Kit::new(62., [0.063, 0.072, 0.028, 0.087, 0.060, 0.093, 0.082, 0.052], 0.83, 0.65, 0.58, Model::Analog),
    Kit::new(49., [0.122, 0.054, 0.018, 0.135, 0.086, 0.096, 0.076, 0.037], 1.17, 1.12, 0.72, Model::Analog),
    Kit::new(57., [0.082, 0.092, 0.040, 0.159, 0.115, 0.134, 0.113, 0.064], 1.08, 0.84, 0.92, Model::Analog),
    Kit::new(66., [0.061, 0.045, 0.021, 0.128, 0.041, 0.095, 0.062, 0.027], 0.91, 1.18, 0.49, Model::Circuit),
    Kit::new(63., [0.066, 0.084, 0.032, 0.127, 0.096, 0.111, 0.102, 0.041], 1.10, 0.83, 0.55, Model::Digital),
    Kit::new(48., [0.234, 0.076, 0.018, 0.172, 0.082, 0.154, 0.124, 0.027], 0.98, 1.02, 0.39, Model::Sub),
    Kit::new(55., [0.101, 0.064, 0.030, 0.151, 0.077, 0.118, 0.104, 0.038], 1.07, 1.08, 0.64, Model::Hybrid),
    Kit::new(56., [0.086, 0.112, 0.044, 0.198, 0.109, 0.151, 0.127, 0.066], 0.98, 0.93, 0.87, Model::Acoustic),
    Kit::new(49., [0.120, 0.135, 0.055, 0.233, 0.133, 0.166, 0.148, 0.086], 1.13, 1.15, 0.77, Model::Industrial),
];

impl Kit {
    const fn new(
        kick: f32,
        decay: [f32; 8],
        tone: f32,
        grit: f32,
        width: f32,
        model: Model,
    ) -> Self {
        Self {
            kick,
            decay,
            tone,
            grit,
            width,
            model,
        }
    }
}

pub fn drum_fundamental(kit: u8, pad: usize) -> f32 {
    let kit = KITS[kit as usize];
    [kit.kick, 176., 2941., 2941., 497., 96., 147., 582.][pad] * kit.tone
}

fn drum_one_shot(kit: usize, pad: usize, layer: usize, strike: usize) -> DrumHit {
    let kit_number = kit;
    let kit = KITS[kit];
    let strength = VELOCITIES[layer];
    let decay = kit.decay[pad];
    let length = ((decay * 5.75 + 0.035) * DRUM_RATE) as usize;
    let variation = if strike == 0 { 0.993 } else { 1.008 };
    let mut room = [[0_f32; 2]; 1536];
    let mut held = [0_f32; 2];
    let mut phase = [0.; 4];
    let mut filters = [[0.; 2]; 2];
    let mut seed = 1_277_249_u32
        ^ ((kit_number * 8 + pad + 1) as u32 * 71_387)
        ^ (strike as u32 * 0x61e4_d35a);
    let mut note: [f32; 4] = match pad {
        0 => [kit.kick, kit.kick * 1.94, kit.kick * 2.88, 243.],
        1 => [176., 323., 504., 704.],
        2 | 3 => [2941., 4317., 5641., 7429.],
        4 => [497., 731., 1193., 2813.],
        5 => [96., 148., 214., 331.],
        6 => [147., 222., 345., 552.],
        _ => [582., 941., 1589., 2213.],
    };
    let mut modal: [f32; 4] = match pad {
        0 => [0.84, 0.10, 0.035, 0.],
        1 => [0.20, 0.10, 0.06, 0.028],
        2 | 3 => [0.027, 0.035, 0.025, 0.018],
        4 => [0.017, 0.032, 0.019, 0.007],
        5 | 6 => [0.59, 0.14, 0.07, 0.035],
        _ => [0.20, 0.19, 0.12, 0.065],
    };
    let (pitch_drop, snap, room_gain, saturation) = match kit.model {
        Model::Analog => (1.2, 1.0, 0.0, 0.33),
        Model::Circuit => (0.62, 0.90, 0.0, 0.29),
        Model::Digital => (0.28, 1.29, 0.08, 0.49),
        Model::Sub => (0.80, 0.82, 0.0, 0.29),
        Model::Hybrid => (2.25, 1.40, 0.025, 0.48),
        Model::Acoustic => (0.45, 1.28, 0.37, 0.17),
        Model::Industrial => (1.65, 1.53, 0.29, 0.87),
    };
    match (kit.model, pad) {
        (Model::Circuit, 2 | 3) => {
            note = [3179., 4357., 5153., 6503.];
            modal = [0.12, 0.11, 0.10, 0.08];
        }
        (Model::Sub, 0) => modal = [1.0, 0.025, 0.015, 0.],
        (Model::Sub, 1) => {
            note = [179., 331., 505., 707.];
            modal = [0.30, 0.15, 0.030, 0.010];
        }
        (Model::Hybrid, 0) => modal = [0.88, 0.16, 0.060, 0.020],
        (Model::Hybrid, 2 | 3) => modal = [0.011, 0.029, 0.005, 0.051],
        (Model::Acoustic, 0 | 1 | 5 | 6) => {
            note[1] = note[0] * 1.596;
            note[2] = note[0] * 2.136;
            note[3] = note[0] * 2.654;
            modal[1] *= 1.45;
            modal[2] *= 2.;
        }
        (Model::Industrial, 2 | 3 | 7) => {
            note = [971., 2287., 3821., 6637.];
            modal = [0.25, 0.19, 0.15, 0.09];
        }
        _ => {}
    }
    let noise_gain = [0.18, 0.54, 0.42, 0.36, 0.58, 0.13, 0.15, 0.30][pad] * snap;
    let low = filter_coefficient(
        [550., 780., 4300., 3600., 950., 510., 720., 1650.][pad],
        DRUM_RATE,
    );
    let high = filter_coefficient(
        [6100., 8100., 13800., 12800., 8700., 4900., 5700., 10800.][pad]
            * (0.60 + 0.35 * strength)
            * kit.grit,
        DRUM_RATE,
    );
    let mode_decay: [f32; 4] =
        array::from_fn(|mode| (-(1. + mode as f32 * 0.30) / (DRUM_RATE * decay)).exp());
    let mut mode_envelope = modal;
    let mut pitch = if pad == 0 {
        pitch_drop + strength * 0.65
    } else if pad == 5 || pad == 6 {
        0.20
    } else {
        0.
    };
    let pitch_decay = (-(if pad == 0 { 66. } else { 42. }) / DRUM_RATE).exp();
    let mut stick_env = if pad == 4 { 0. } else { noise_gain * 0.55 };
    let stick_decay = (-330. / DRUM_RATE).exp();
    let digital = matches!(kit.model, Model::Digital);
    (0..length)
        .map(|i| {
            let t = i as f32 / DRUM_RATE;
            let sweep = 1. + pitch;
            pitch *= pitch_decay;
            let mut body = 0.;
            for mode in 0..4 {
                phase[mode] = (phase[mode]
                    + TAU * note[mode] * sweep * kit.tone * variation / DRUM_RATE)
                    % TAU;
                body += phase[mode].sin() * mode_envelope[mode];
                mode_envelope[mode] *= mode_decay[mode];
            }
            let noise_env = if pad == 4 {
                [0., 0.011, 0.024]
                    .into_iter()
                    .map(|at| {
                        if t >= at {
                            ((t - at) * 1900.).min(1.) * (-(t - at) / (decay * 0.60)).exp()
                        } else {
                            0.
                        }
                    })
                    .sum::<f32>()
                    * 0.57
            } else {
                (-t / (decay * if pad == 0 { 0.09 } else { 0.75 })).exp()
            };
            let mut noise = [0.; 2];
            for ch in 0..2 {
                let white = next_noise(&mut seed);
                let top = low_pass(&mut filters[ch][0], white, high);
                noise[ch] = top - low_pass(&mut filters[ch][1], top, low);
            }
            let stereo = (noise[0] - noise[1]) * kit.width * 0.5;
            let center = (noise[0] + noise[1]) * 0.5;
            let attack = (t * if pad == 0 { 3100. } else { 2900. }).min(1.);
            let end = ((length - i - 1) as f32 / 320.).min(1.);
            let direct: [f32; 2] = array::from_fn(|ch| {
                let burst = (center + if ch == 0 { stereo } else { -stereo })
                    * noise_gain
                    * noise_env
                    * (0.40 + 0.56 * strength);
                (body + burst + noise[ch] * stick_env) * attack * strength * 0.82
            });
            stick_env *= stick_decay;
            let reflections: [f32; 2] = array::from_fn(|ch| {
                let delay = [529, 713][ch];
                let early = room[(i + room.len() - delay) % room.len()][ch];
                let late = room[(i + room.len() - [1201, 1439][ch]) % room.len()][1 - ch];
                room_gain * (0.61 * early + 0.39 * late)
            });
            room[i % room.len()] = array::from_fn(|ch| direct[ch] + reflections[ch] * 0.42);
            if digital && i % 2 == 0 {
                held = direct.map(|sample| (sample * 2048.).round() / 2048.);
            }
            array::from_fn(|ch| {
                let x = (if digital { held[ch] } else { direct[ch] }) + reflections[ch];
                let driven = x / (1. + saturation * x.abs());
                let excess = (driven.abs() - 0.88).max(0.);
                let peak = driven.abs().min(0.88) + 0.11 * excess / (0.11 + excess);
                (peak.copysign(driven) * end * 32767.).round() as i16
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_kit_pads_have_clean_endpoints_and_velocity_dynamics() {
        let bank = instruments();
        for (kit, pads) in bank.drums.iter().enumerate() {
            for (pad, layers) in pads.iter().enumerate() {
                for layers_by_velocity in layers {
                    let mut previous = 0.;
                    for frames in layers_by_velocity {
                        assert_eq!(frames[0], [0; 2]);
                        assert_eq!(frames[frames.len() - 1], [0; 2]);
                        assert!(frames
                            .iter()
                            .flatten()
                            .all(|&s| s != i16::MIN && s != i16::MAX));
                        let dc = frames.iter().map(|frame| f64::from(frame[0])).sum::<f64>()
                            / frames.len() as f64;
                        assert!(dc.abs() < 350., "kit {kit}, pad {pad}, DC {dc}");
                        let energy = frames
                            .iter()
                            .flatten()
                            .map(|&s| f64::from(s).powi(2))
                            .sum::<f64>();
                        assert!(energy > previous * 1.15 && energy > 100.);
                        previous = energy;
                    }
                }
                assert_ne!(
                    layers[0][2], layers[1][2],
                    "kit {kit}, pad {pad} repeats the same strike"
                );
            }
        }
    }

    #[test]
    fn patches_generate_bounded_notes_and_release_at_multiple_rates() {
        let bank = instruments();
        let gate = 0.24;
        for rate in [8000., 44100., 48000., 96000.] {
            for track in 1..=3 {
                for index in 0..PATCH_COUNT as u8 {
                    let mut voice = Synth::new(track, index, 523.25, rate, gate, 1.0);
                    assert!(voice
                        .increment
                        .iter()
                        .zip(voice.bands)
                        .all(|(&step, band)| { step * HARMONICS[band] as f32 <= 0.46 }));
                    assert_eq!(voice.frame(bank, track, index, 0., gate), [0.; 2]);
                    let end = gate + Synth::release(track, index);
                    let mut peak = 0_f32;
                    for i in 1..(end * rate) as usize {
                        let frame = voice.frame(bank, track, index, i as f32 / rate, gate);
                        assert!(frame.iter().all(|sample| sample.is_finite()));
                        peak = peak.max(frame[0].abs()).max(frame[1].abs());
                    }
                    assert!(
                        (0.02..0.80).contains(&peak),
                        "track {track}, patch {index}, peak {peak}"
                    );
                    assert_eq!(voice.frame(bank, track, index, end + 0.01, gate), [0.; 2]);
                }
            }
        }
    }
}
