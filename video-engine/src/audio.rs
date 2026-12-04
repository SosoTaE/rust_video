//! Procedural music: a tiny synth (oscillators, envelopes, one-pole filters, Karplus-Strong,
//! FM bells, noise drums) driven by 16-step patterns and a chord progression from the style.
//! Writes a 44.1 kHz stereo 16-bit WAV exactly as long as the video.

use crate::style::Music;
use anyhow::{Context, Result};
use std::f32::consts::{PI, TAU};
use std::path::Path;

pub const SR: u32 = 44100;

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

fn midi_hz(n: f32) -> f32 {
    440.0 * 2f32.powf((n - 69.0) / 12.0)
}

fn scale_intervals(name: &str) -> Vec<i32> {
    match name {
        "minor" => vec![0, 2, 3, 5, 7, 8, 10],
        "dorian" => vec![0, 2, 3, 5, 7, 9, 10],
        "mixolydian" => vec![0, 2, 4, 5, 7, 9, 10],
        "phrygian" => vec![0, 1, 3, 5, 7, 8, 10],
        "lydian" => vec![0, 2, 4, 6, 7, 9, 11],
        "pentatonic" => vec![0, 2, 4, 7, 9, 12, 14],
        _ => vec![0, 2, 4, 5, 7, 9, 11],
    }
}

/// MIDI note for a 1-based scale degree (may exceed 7 to go up octaves).
fn degree_note(root: i32, sc: &[i32], deg: i32) -> i32 {
    let d = deg - 1;
    let oct = d.div_euclid(7);
    root + sc[d.rem_euclid(7) as usize] + 12 * oct
}

struct Mix {
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Mix {
    fn add(&mut self, start: f32, samples: &[f32], gain: f32, pan: f32) {
        let s0 = (start * SR as f32).round() as isize;
        let gl = gain * (1.0 - pan).min(1.0);
        let gr = gain * (1.0 + pan).min(1.0);
        for (i, v) in samples.iter().enumerate() {
            let j = s0 + i as isize;
            if j < 0 || j as usize >= self.l.len() {
                continue;
            }
            self.l[j as usize] += v * gl;
            self.r[j as usize] += v * gr;
        }
    }
}

fn lp(buf: &mut [f32], fc: f32) {
    let a = 1.0 - (-TAU * fc / SR as f32).exp();
    let mut y = 0.0;
    for v in buf.iter_mut() {
        y += a * (*v - y);
        *v = y;
    }
}

fn kick(rng: &mut Rng) -> Vec<f32> {
    let n = (0.45 * SR as f32) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            let ph = TAU * (45.0 * t + 95.0 / 26.0 * (1.0 - (-26.0 * t).exp()));
            ph.sin() * (-t * 6.5).exp() + rng.next() * (-t * 350.0).exp() * 0.25
        })
        .collect()
}

fn snare(rng: &mut Rng) -> Vec<f32> {
    let n = (0.28 * SR as f32) as usize;
    let mut prev = 0.0;
    (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            let nz = rng.next();
            let hp = nz - prev;
            prev = nz;
            (TAU * 185.0 * t).sin() * (-t * 22.0).exp() * 0.45 + hp * (-t * 13.0).exp() * 0.55
        })
        .collect()
}

fn hat(rng: &mut Rng, open: bool) -> Vec<f32> {
    let len = if open { 0.3 } else { 0.06 };
    let dec = if open { 11.0 } else { 60.0 };
    let n = (len * SR as f32) as usize;
    let mut p1 = 0.0;
    let mut p2 = 0.0;
    (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            let nz = rng.next();
            let hp = nz - 2.0 * p1 + p2;
            p2 = p1;
            p1 = nz;
            hp * 0.5 * (-t * dec).exp()
        })
        .collect()
}

fn osc(wave: &str, ph: f32) -> f32 {
    let p = ph.fract();
    match wave {
        "saw" => 2.0 * p - 1.0,
        "square" => {
            if p < 0.5 {
                0.7
            } else {
                -0.7
            }
        }
        "triangle" => 4.0 * (p - 0.5).abs() - 1.0,
        _ => (TAU * p).sin(),
    }
}

fn adsr(t: f32, dur: f32, a: f32, d: f32, s: f32, r: f32) -> f32 {
    if t < a {
        t / a
    } else if t < a + d {
        1.0 - (1.0 - s) * (t - a) / d
    } else if t < dur {
        s
    } else {
        (s * (1.0 - (t - dur) / r)).max(0.0)
    }
}

fn wow_mul(t: f32, cents: f32) -> f32 {
    if cents == 0.0 {
        1.0
    } else {
        2f32.powf(cents * ((TAU * 0.55 * t).sin() + 0.3 * (TAU * 6.0 * t).sin()) / 1200.0)
    }
}

fn tone(wave: &str, f: f32, dur: f32, a: f32, d: f32, s: f32, r: f32, cutoff: f32, t0: f32, wow: f32) -> Vec<f32> {
    let n = ((dur + r) * SR as f32) as usize;
    let mut ph = 0.0f32;
    let mut v: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            ph += f * wow_mul(t0 + t, wow) / SR as f32;
            osc(wave, ph) * adsr(t, dur, a, d, s, r)
        })
        .collect();
    if cutoff > 0.0 {
        lp(&mut v, cutoff);
        lp(&mut v, cutoff * 1.5);
    }
    v
}

fn pluck(f: f32, dur: f32, rng: &mut Rng) -> Vec<f32> {
    let n = ((dur + 0.4) * SR as f32) as usize;
    let p = (SR as f32 / f).round().max(2.0) as usize;
    let mut line: Vec<f32> = (0..p).map(|_| rng.next()).collect();
    let mut out = Vec::with_capacity(n);
    let mut idx = 0;
    for i in 0..n {
        let a = line[idx];
        let b = line[(idx + 1) % p];
        let v = 0.497 * (a + b);
        line[idx] = v;
        idx = (idx + 1) % p;
        let t = i as f32 / SR as f32;
        let rel = if t > dur { (1.0 - (t - dur) / 0.4).max(0.0) } else { 1.0 };
        out.push(a * rel);
    }
    lp(&mut out, 4000.0);
    out
}

fn bell(f: f32, dur: f32) -> Vec<f32> {
    let n = ((dur + 1.2) * SR as f32) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            let m = (TAU * f * 3.5 * t).sin() * 2.2 * (-t * 5.0).exp();
            (TAU * f * t + m).sin() * (-t * 2.6).exp() * (t * 400.0).min(1.0)
        })
        .collect()
}

fn whoosh(rng: &mut Rng, len: f32) -> Vec<f32> {
    let n = (len * SR as f32) as usize;
    let mut y = 0.0;
    let mut y2 = 0.0;
    (0..n)
        .map(|i| {
            let p = i as f32 / n as f32;
            let fc = 300.0 + 5000.0 * (PI * p).sin().powi(2);
            let a = 1.0 - (-TAU * fc / SR as f32).exp();
            let x = rng.next();
            y += a * (x - y);
            y2 += a * (y - y2);
            (y - y2 * 0.6) * (PI * p).sin().powf(1.5)
        })
        .collect()
}

fn thump(rng: &mut Rng) -> Vec<f32> {
    let n = (0.35 * SR as f32) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / SR as f32;
            (TAU * (38.0 * t + 60.0 / 30.0 * (1.0 - (-30.0 * t).exp()))).sin() * (-t * 9.0).exp() + rng.next() * (-t * 120.0).exp() * 0.4
        })
        .collect()
}

fn riser(len: f32) -> Vec<f32> {
    let n = (len * SR as f32) as usize;
    let mut ph = 0.0;
    (0..n)
        .map(|i| {
            let p = i as f32 / n as f32;
            let f = 300.0 * 4f32.powf(p);
            ph += f / SR as f32;
            (TAU * ph).sin() * p * p * 0.5
        })
        .collect()
}

pub struct AudioParams<'a> {
    pub music: &'a Music,
    pub bpm: f32,
    pub seed: u64,
    pub duration: f32,
    pub volume: f32,
    pub sfx: bool,
    /// Scene start times (scene 0 excluded) where SFX may play.
    pub cuts: Vec<f32>,
}

pub fn render(p: &AudioParams, out: &Path) -> Result<()> {
    let m = p.music;
    let n = (p.duration * SR as f32).round() as usize;
    let mut mix = Mix { l: vec![0.0; n], r: vec![0.0; n] };
    let mut rng = Rng((p.seed as u32) | 1);
    let spb = 60.0 / p.bpm.max(30.0);
    let step = spb / 4.0;
    let bar = spb * 4.0;
    let sc = scale_intervals(&m.scale);
    let prog = if m.progressions.is_empty() { vec![1, 5, 6, 4] } else { m.progressions[(p.seed as usize) % m.progressions.len()].clone() };
    let steps = (p.duration / step).ceil() as usize + 1;
    let pat = |s: &str, i: usize| -> char { s.chars().nth(i % s.len().max(1)).unwrap_or('.') };
    let swing_t = |i: usize| -> f32 { i as f32 * step + if i % 2 == 1 { m.swing * step * 0.5 } else { 0.0 } };

    // Drums
    let k = kick(&mut rng);
    let s = snare(&mut rng);
    let hc = hat(&mut rng, false);
    let ho = hat(&mut rng, true);
    for i in 0..steps {
        let t = swing_t(i);
        if !m.kick.is_empty() {
            match pat(&m.kick, i) {
                'x' => mix.add(t, &k, 0.85, 0.0),
                'o' => mix.add(t, &k, 1.0, 0.0),
                _ => {}
            }
        }
        if !m.snare.is_empty() {
            match pat(&m.snare, i) {
                'x' => mix.add(t, &s, 0.42, 0.05),
                'o' => mix.add(t, &s, 0.55, 0.05),
                _ => {}
            }
        }
        if !m.hat.is_empty() {
            match pat(&m.hat, i) {
                'x' => mix.add(t, &hc, 0.22, 0.3),
                'o' => mix.add(t, &ho, 0.18, 0.3),
                _ => {}
            }
        }
    }
    // Harmony
    let bars = (p.duration / bar).ceil() as usize + 1;
    for b in 0..bars {
        let deg = prog[b % prog.len()];
        let t0 = b as f32 * bar;
        let chord: Vec<i32> = [deg, deg + 2, deg + 4].iter().map(|d| degree_note(m.root, &sc, *d)).collect();
        // Pad
        if m.pad != "none" && m.pad_level > 0.0 {
            for (ci, note) in chord.iter().enumerate() {
                let f = midi_hz(*note as f32);
                let (wave, cut) = match m.pad.as_str() {
                    "saw" => ("saw", m.pad_cutoff),
                    "organ" => ("sine", 0.0),
                    "choir" => ("triangle", m.pad_cutoff),
                    _ => ("sine", 0.0),
                };
                for (det, pan) in [(1.004f32, -0.6f32), (0.996, 0.6)] {
                    let mut v = tone(wave, f * det, bar, 0.35, 0.3, 0.8, 0.6, cut, t0, m.wow);
                    if m.pad == "organ" {
                        let v2 = tone("sine", f * 2.0 * det, bar, 0.2, 0.3, 0.6, 0.5, 0.0, t0, m.wow);
                        for (a, b2) in v.iter_mut().zip(v2.iter()) {
                            *a += 0.4 * b2;
                        }
                    }
                    mix.add(t0, &v, m.pad_level * 0.22 / (1.0 + ci as f32 * 0.15), pan);
                }
            }
        }
        // Bass
        if !m.bass_pattern.is_empty() && m.bass_wave != "none" {
            let bass_note = degree_note(m.root - 24, &sc, deg) as f32;
            let mut j = 0;
            while j < 16 {
                let c = pat(&m.bass_pattern, j);
                if c == 'x' || c == 'o' {
                    let mut len = 1;
                    while len < 4 && j + len < 16 && pat(&m.bass_pattern, j + len) == '.' {
                        len += 1;
                    }
                    let note = if c == 'o' { bass_note + 12.0 } else { bass_note };
                    let v = tone(&m.bass_wave, midi_hz(note), len as f32 * step * 0.9, 0.005, 0.12, 0.7, 0.05, m.bass_cutoff, t0, 0.0);
                    mix.add(t0 + swing_t(j), &v, 0.5, 0.0);
                    j += len;
                } else {
                    j += 1;
                }
            }
        }
        // Lead / arp
        if m.lead != "none" && m.lead_level > 0.0 {
            let mut ni = 0usize;
            for j in 0..16 {
                if pat(&m.lead_pattern, j) == '.' {
                    continue;
                }
                let tones: Vec<i32> = [deg, deg + 2, deg + 4, deg + 7].iter().map(|d| degree_note(m.root + 12 * (m.lead_octave - 4), &sc, *d)).collect();
                // Up-down arpeggio, varied by seed.
                let order = [0usize, 1, 2, 3, 2, 1];
                let idx = order[(ni + (p.seed as usize % 3)) % order.len()];
                ni += 1;
                let f = midi_hz(tones[idx] as f32) * wow_mul(t0 + j as f32 * step, m.wow);
                let len = step * 1.6;
                let v = match m.lead.as_str() {
                    "pluck" => pluck(f, len, &mut rng),
                    "bell" => bell(f, len),
                    "square" => tone("square", f, len * 0.6, 0.003, 0.08, 0.4, 0.05, 3500.0, t0, 0.0),
                    _ => tone("saw", f, len * 0.7, 0.003, 0.1, 0.35, 0.08, 2600.0, t0, 0.0),
                };
                let pan = if ni % 2 == 0 { -0.35 } else { 0.35 };
                mix.add(t0 + swing_t(j), &v, m.lead_level, pan);
            }
        }
    }
    // SFX on scene changes
    if p.sfx && m.sfx != "none" {
        for &c in &p.cuts {
            match m.sfx.as_str() {
                "thump" => {
                    let v = thump(&mut rng);
                    mix.add(c, &v, 0.6, 0.0);
                }
                "riser" => {
                    let v = riser(0.5);
                    mix.add(c - 0.5, &v, 0.25, 0.0);
                }
                _ => {
                    let v = whoosh(&mut rng, 0.5);
                    mix.add(c - 0.3, &v, 0.35, 0.0);
                }
            }
        }
    }
    // Tape hiss
    if m.hiss > 0.0 {
        let mut y = 0.0;
        for i in 0..n {
            y += 0.3 * (rng.next() - y);
            mix.l[i] += y * m.hiss;
            mix.r[i] += y * m.hiss * 0.9;
        }
    }
    if m.lowpass > 0.0 {
        lp(&mut mix.l, m.lowpass);
        lp(&mut mix.r, m.lowpass);
    }
    // Master: soft clip, normalise, fades.
    let gain = m.level * p.volume;
    let mut peak = 1e-6f32;
    for i in 0..n {
        mix.l[i] = (mix.l[i] * 1.1).tanh();
        mix.r[i] = (mix.r[i] * 1.1).tanh();
        peak = peak.max(mix.l[i].abs()).max(mix.r[i].abs());
    }
    let norm = 0.89 / peak * gain;
    let fade_in = (0.02 * SR as f32) as usize;
    let fade_out = ((1.2f32).min(p.duration * 0.2) * SR as f32) as usize;
    let spec = hound::WavSpec { channels: 2, sample_rate: SR, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut wr = hound::WavWriter::create(out, spec).with_context(|| format!("cannot write {}", out.display()))?;
    for i in 0..n {
        let mut g = norm;
        if i < fade_in {
            g *= i as f32 / fade_in as f32;
        }
        if i + fade_out > n {
            g *= (n - i) as f32 / fade_out as f32;
        }
        wr.write_sample((mix.l[i] * g * 32767.0).clamp(-32768.0, 32767.0) as i16)?;
        wr.write_sample((mix.r[i] * g * 32767.0).clamp(-32768.0, 32767.0) as i16)?;
    }
    wr.finalize()?;
    Ok(())
}
