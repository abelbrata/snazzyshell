//! Sound for the games: effects and a loop of music, all made here from
//! simple waves when a game starts. Nothing is loaded from a file.
//!
//! A thread of its own mixes what is playing and hands it to Windows a
//! fraction of a second at a time, so a sound starts almost at once.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::mpsc::{channel, Sender, TryRecvError};
use std::time::Duration;

const RATE: f32 = 22_050.0;
/// Samples handed to Windows at a time, and how many such blocks wait there.
const BLOCK: usize = 512;
const BLOCKS: usize = 3;
const MOST_VOICES: usize = 12;

#[repr(C, packed)]
struct WaveFormat {
    format: u16,
    channels: u16,
    rate: u32,
    bytes_per_second: u32,
    block_align: u16,
    bits: u16,
    extra: u16,
}

#[repr(C)]
struct WaveHeader {
    data: *mut u8,
    length: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut WaveHeader,
    reserved: usize,
}

const HEADER_DONE: u32 = 1;

#[link(name = "winmm")]
extern "system" {
    fn waveOutOpen(out: *mut *mut c_void, device: u32, format: *const WaveFormat, callback: usize, instance: usize, flags: u32) -> u32;
    fn waveOutPrepareHeader(out: *mut c_void, header: *mut WaveHeader, size: u32) -> u32;
    fn waveOutUnprepareHeader(out: *mut c_void, header: *mut WaveHeader, size: u32) -> u32;
    fn waveOutWrite(out: *mut c_void, header: *mut WaveHeader, size: u32) -> u32;
    fn waveOutReset(out: *mut c_void) -> u32;
    fn waveOutClose(out: *mut c_void) -> u32;
}

/// The effects, in the order they are made in `effects`.
#[derive(Clone, Copy)]
pub enum Effect {
    Bumper,
    BumperHigh,
    Sling,
    Target,
    Lane,
    Bonus,
    Hole,
    Eject,
    Launch,
    Flipper,
    Drain,
    Saved,
    GameOver,
    Extra,
    Wall,
}

enum Order {
    Play(usize),
    /// How loud the effects and the music are, each from 0 to 1.
    Levels(f32, f32),
}

pub struct Sound {
    orders: Sender<Order>,
}

impl Sound {
    pub fn start() -> Sound {
        let (orders, inbox) = channel();
        std::thread::spawn(move || unsafe { run(inbox) });
        Sound { orders }
    }

    pub fn play(&self, effect: Effect) {
        let _ = self.orders.send(Order::Play(effect as usize));
    }

    /// Set how loud the effects and the music are, each from 0 (off) to 1.
    pub fn levels(&self, effects: f32, music: f32) {
        let _ = self.orders.send(Order::Levels(effects, music));
    }
}

// ---------------------------------------------------------------- making

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Square,
    Triangle,
    Noise,
}

/// Add one note to `out`: it starts at `at` seconds, lasts `length`, and
/// slides from `from` to `to` hertz. `fade` is how fast it dies away.
#[allow(clippy::too_many_arguments)]
fn note(out: &mut Vec<f32>, at: f32, length: f32, from: f32, to: f32, wave: Wave, level: f32, fade: f32) {
    let first = (at * RATE) as usize;
    let count = (length * RATE) as usize;
    if out.len() < first + count {
        out.resize(first + count, 0.0);
    }
    let mut phase = 0.0f32;
    let mut seed = 0x2545_F491u32.wrapping_add(first as u32);
    for i in 0..count {
        let t = i as f32 / count as f32;
        let hertz = from * (to / from).powf(t);
        phase = (phase + hertz / RATE).fract();
        let value = match wave {
            Wave::Sine => (phase * std::f32::consts::TAU).sin(),
            Wave::Square => {
                if phase < 0.5 {
                    0.7
                } else {
                    -0.7
                }
            }
            Wave::Triangle => 4.0 * (phase - 0.5).abs() - 1.0,
            Wave::Noise => {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
            }
        };
        // A quick start and end keep the note from clicking.
        let seconds = i as f32 / RATE;
        let edge = (seconds / 0.003).min(1.0) * (((count - i) as f32 / RATE) / 0.006).min(1.0);
        out[first + i] += value * level * edge * (-fade * t).exp();
    }
}

fn pitch(key: i32) -> f32 {
    440.0 * 2f32.powf((key - 69) as f32 / 12.0)
}

fn effects() -> Vec<Vec<f32>> {
    use Wave::*;
    let make = |notes: &[(f32, f32, f32, f32, Wave, f32, f32)]| {
        let mut out = Vec::new();
        for &(at, length, from, to, wave, level, fade) in notes {
            note(&mut out, at, length, from, to, wave, level, fade);
        }
        out
    };
    vec![
        // Bumper, and the smaller bumper a little higher.
        make(&[(0.0, 0.14, 900.0, 420.0, Square, 0.45, 4.0), (0.0, 0.05, 2000.0, 800.0, Noise, 0.25, 5.0)]),
        make(&[(0.0, 0.14, 1250.0, 620.0, Square, 0.45, 4.0), (0.0, 0.05, 2000.0, 800.0, Noise, 0.25, 5.0)]),
        // Slingshot.
        make(&[(0.0, 0.07, 400.0, 180.0, Triangle, 0.6, 3.0), (0.0, 0.05, 900.0, 900.0, Noise, 0.35, 6.0)]),
        // A panel going down.
        make(&[(0.0, 0.22, 1320.0, 1320.0, Sine, 0.5, 5.0), (0.0, 0.16, 1980.0, 1980.0, Sine, 0.25, 6.0)]),
        // A lane lamp.
        make(&[(0.0, 0.08, 988.0, 988.0, Sine, 0.45, 2.0), (0.07, 0.14, 1319.0, 1319.0, Sine, 0.45, 4.0)]),
        // A prize: all lanes, or the multiplier.
        make(&[
            (0.00, 0.09, 523.0, 523.0, Square, 0.4, 2.0),
            (0.08, 0.09, 659.0, 659.0, Square, 0.4, 2.0),
            (0.16, 0.09, 784.0, 784.0, Square, 0.4, 2.0),
            (0.24, 0.30, 1047.0, 1047.0, Square, 0.45, 3.0),
            (0.24, 0.30, 1568.0, 1568.0, Sine, 0.25, 3.0),
        ]),
        // Into the hole, and out of it again.
        make(&[(0.0, 0.5, 240.0, 720.0, Sine, 0.45, 0.5), (0.0, 0.5, 243.0, 735.0, Triangle, 0.3, 0.5)]),
        make(&[(0.0, 0.22, 260.0, 1200.0, Square, 0.4, 2.0), (0.0, 0.12, 600.0, 600.0, Noise, 0.3, 4.0)]),
        // Launch.
        make(&[(0.0, 0.4, 140.0, 880.0, Triangle, 0.5, 1.5), (0.0, 0.4, 500.0, 500.0, Noise, 0.3, 3.0)]),
        // Flipper.
        make(&[(0.0, 0.05, 170.0, 80.0, Triangle, 0.7, 2.0), (0.0, 0.02, 800.0, 800.0, Noise, 0.2, 3.0)]),
        // The ball is lost.
        make(&[(0.0, 0.8, 520.0, 70.0, Triangle, 0.55, 1.2), (0.0, 0.8, 530.0, 72.0, Square, 0.15, 1.2)]),
        // The ball is given back.
        make(&[(0.0, 0.1, 660.0, 660.0, Sine, 0.45, 2.0), (0.1, 0.2, 990.0, 990.0, Sine, 0.45, 3.0)]),
        // Game over.
        make(&[
            (0.0, 0.2, 523.0, 523.0, Square, 0.4, 2.0),
            (0.2, 0.2, 440.0, 440.0, Square, 0.4, 2.0),
            (0.4, 0.2, 349.0, 349.0, Square, 0.4, 2.0),
            (0.6, 0.6, 262.0, 247.0, Square, 0.45, 2.5),
        ]),
        // An extra ball.
        make(&[
            (0.00, 0.08, 784.0, 784.0, Square, 0.4, 1.5),
            (0.08, 0.08, 988.0, 988.0, Square, 0.4, 1.5),
            (0.16, 0.08, 1175.0, 1175.0, Square, 0.4, 1.5),
            (0.24, 0.08, 1568.0, 1568.0, Square, 0.4, 1.5),
            (0.32, 0.35, 2093.0, 2093.0, Sine, 0.45, 3.0),
        ]),
        // A hard knock on a rail.
        make(&[(0.0, 0.03, 300.0, 200.0, Triangle, 0.3, 3.0), (0.0, 0.02, 700.0, 700.0, Noise, 0.12, 4.0)]),
    ]
}

/// The music: eight bars that run round, with a bass, broken chords, a tune
/// on top and a little rhythm.
fn music() -> Vec<f32> {
    use Wave::*;
    let step = 60.0 / 112.0 / 4.0;
    // Per bar: the bass note and the three notes of the chord.
    const BARS: [(i32, [i32; 3]); 8] = [
        (45, [57, 60, 64]),
        (41, [53, 57, 60]),
        (48, [52, 55, 60]),
        (43, [55, 59, 62]),
        (45, [57, 60, 64]),
        (41, [53, 57, 60]),
        (43, [55, 59, 62]),
        (40, [56, 59, 64]),
    ];
    // The tune, as (step it starts on, note, steps it lasts).
    const TUNE: [(usize, i32, usize); 24] = [
        (0, 69, 6),
        (6, 72, 2),
        (8, 76, 8),
        (16, 69, 4),
        (20, 72, 4),
        (24, 77, 8),
        (32, 76, 6),
        (38, 74, 2),
        (40, 72, 8),
        (48, 71, 4),
        (52, 74, 4),
        (56, 79, 8),
        (64, 81, 4),
        (68, 79, 4),
        (72, 76, 8),
        (80, 77, 4),
        (84, 76, 4),
        (88, 72, 8),
        (96, 74, 4),
        (100, 79, 4),
        (104, 83, 8),
        (112, 80, 6),
        (118, 76, 2),
        (120, 71, 8),
    ];
    let length = (step * 128.0 * RATE) as usize;
    let mut out = Vec::new();
    for (bar, (bass, chord)) in BARS.iter().enumerate() {
        for beat in 0..16 {
            let at = (bar * 16 + beat) as f32 * step;
            let up = if beat >= 8 { 12 } else { 0 };
            let key = chord[[0, 1, 2, 1][beat % 4]] + up;
            note(&mut out, at, step * 0.9, pitch(key), pitch(key), Square, 0.10, 4.0);
            if [0, 3, 6, 8, 11, 14].contains(&beat) {
                note(&mut out, at, step * 1.6, pitch(*bass), pitch(*bass), Triangle, 0.42, 1.5);
            }
            if beat % 8 == 0 {
                note(&mut out, at, 0.12, 130.0, 45.0, Sine, 0.6, 3.0);
            }
            if beat % 4 == 2 {
                note(&mut out, at, 0.03, 6000.0, 6000.0, Noise, 0.09, 3.0);
            }
        }
    }
    for (start, key, steps) in TUNE {
        let (at, long) = (start as f32 * step, steps as f32 * step);
        note(&mut out, at, long, pitch(key), pitch(key), Sine, 0.2, 1.6);
        note(&mut out, at, long, pitch(key) * 2.0, pitch(key) * 2.0, Triangle, 0.05, 2.5);
    }
    // What rings on past the end belongs at the start of the next round.
    let tail = out.split_off(length.min(out.len()));
    for (i, value) in tail.into_iter().enumerate() {
        out[i % length] += value;
    }
    out
}

// --------------------------------------------------------------- playing

unsafe fn run(inbox: std::sync::mpsc::Receiver<Order>) {
    let bank = effects();
    let tune = music();
    let format = WaveFormat {
        format: 1,
        channels: 1,
        rate: RATE as u32,
        bytes_per_second: RATE as u32 * 2,
        block_align: 2,
        bits: 16,
        extra: 0,
    };
    let mut out = null_mut();
    if waveOutOpen(&mut out, u32::MAX, &format, 0, 0, 0) != 0 {
        // No sound device: take the orders and do nothing with them.
        while inbox.recv().is_ok() {}
        return;
    }
    let mut blocks = vec![[0i16; BLOCK]; BLOCKS];
    let mut headers: Vec<WaveHeader> = (0..BLOCKS).map(|_| zeroed()).collect();
    let mut queued = [false; BLOCKS];
    let header_size = size_of::<WaveHeader>() as u32;

    // What is sounding: (which effect, how far it is).
    let mut voices: Vec<(usize, usize)> = Vec::new();
    let (mut effects_level, mut music_level) = (0.0f32, 0.0f32);
    let mut music_at = 0usize;
    'playing: loop {
        loop {
            match inbox.try_recv() {
                Ok(Order::Play(effect)) if effect < bank.len() => {
                    if voices.len() >= MOST_VOICES {
                        voices.remove(0);
                    }
                    voices.push((effect, 0));
                }
                Ok(Order::Play(_)) => {}
                Ok(Order::Levels(effects, music)) => {
                    // Music that was off starts again from its beginning.
                    if music_level <= 0.0 && music > 0.0 {
                        music_at = 0;
                    }
                    (effects_level, music_level) = (effects.clamp(0.0, 1.0), music.clamp(0.0, 1.0));
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'playing,
            }
        }
        for index in 0..BLOCKS {
            if queued[index] {
                if headers[index].flags & HEADER_DONE == 0 {
                    continue;
                }
                waveOutUnprepareHeader(out, &mut headers[index], header_size);
            }
            for sample in blocks[index].iter_mut() {
                let mut sum = 0.0;
                for (effect, at) in &mut voices {
                    if let Some(value) = bank[*effect].get(*at) {
                        sum += value * 0.85 * effects_level;
                    }
                    *at += 1;
                }
                if music_level > 0.0 && !tune.is_empty() {
                    sum += tune[music_at] * 0.32 * music_level;
                    music_at = (music_at + 1) % tune.len();
                }
                // Loud moments are rounded off instead of cut off.
                *sample = (sum.tanh() * 30_000.0) as i16;
            }
            voices.retain(|(effect, at)| *at < bank[*effect].len());
            headers[index] = zeroed();
            headers[index].data = blocks[index].as_mut_ptr() as *mut u8;
            headers[index].length = (BLOCK * 2) as u32;
            waveOutPrepareHeader(out, &mut headers[index], header_size);
            waveOutWrite(out, &mut headers[index], header_size);
            queued[index] = true;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    waveOutReset(out);
    for (index, header) in headers.iter_mut().enumerate() {
        if queued[index] {
            waveOutUnprepareHeader(out, header, header_size);
        }
    }
    waveOutClose(out);
}
