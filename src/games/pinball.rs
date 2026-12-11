//! Pinball on the "Orbit Station" table. The table and its parts are
//! pictures (assets/pinball, cut from the artwork by tools/cut_pinball_art.py)
//! that are built into the program.
//!
//! The picture shows the table at a slant, narrower at the far end. The ball
//! moves on a flat table of 320 by 560 units; `to_image` puts a point of that
//! table on the picture. Rails, bumpers and the rest are written down where
//! they are on the picture and turned into table units when the game starts.
//!
//! Set SNAZZYSHELL_PINBALL_DEBUG to see what the ball bounces off.

use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::Instant;

use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, SelectObject,
    HBITMAP, HDC, SRCCOPY,
};

use super::sound::{Effect, Sound};
use super::{Align, Canvas, Game, Mouse, Rng, VK_F2, VK_LEFT, VK_RIGHT, VK_SPACE};
use crate::theme;

// --------------------------------------------------------------- pictures

#[repr(C)]
struct StartupInput {
    version: u32,
    callback: *const c_void,
    no_thread: i32,
    no_codecs: i32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: *mut c_void) -> i32;
    fn GdipCreateBitmapFromStream(stream: *mut c_void, bitmap: *mut *mut c_void) -> i32;
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetInterpolationMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipDrawImageRect(graphics: *mut c_void, image: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipTranslateWorldTransform(graphics: *mut c_void, dx: f32, dy: f32, order: i32) -> i32;
    fn GdipRotateWorldTransform(graphics: *mut c_void, degrees: f32, order: i32) -> i32;
    fn GdipCreateMatrix2(m11: f32, m12: f32, m21: f32, m22: f32, dx: f32, dy: f32, matrix: *mut *mut c_void) -> i32;
    fn GdipDeleteMatrix(matrix: *mut c_void) -> i32;
    fn GdipMultiplyWorldTransform(graphics: *mut c_void, matrix: *mut c_void, order: i32) -> i32;
    fn GdipScaleWorldTransform(graphics: *mut c_void, sx: f32, sy: f32, order: i32) -> i32;
    fn GdipResetWorldTransform(graphics: *mut c_void) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;
    fn GdipFillEllipse(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipFillRectangle(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;
    fn GdipDrawEllipse(graphics: *mut c_void, pen: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipDrawLine(graphics: *mut c_void, pen: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipSetPenLineCap197819(pen: *mut c_void, start: i32, end: i32, dash: i32) -> i32;
}

/// A smooth line with round ends.
unsafe fn stroke(g: *mut c_void, a: P, b: P, width: f32, color: u32) {
    let mut pen = null_mut();
    GdipCreatePen1(color, width, 2, &mut pen);
    GdipSetPenLineCap197819(pen, 2, 2, 2);
    GdipDrawLine(g, pen, a.0, a.1, b.0, b.1);
    GdipDeletePen(pen);
}

unsafe fn hoop(g: *mut c_void, x: f32, y: f32, rx: f32, ry: f32, width: f32, color: u32) {
    let mut pen = null_mut();
    GdipCreatePen1(color, width, 2, &mut pen);
    GdipDrawEllipse(g, pen, x - rx, y - ry, 2.0 * rx, 2.0 * ry);
    GdipDeletePen(pen);
}

/// A light with a soft glow around it.
unsafe fn light(g: *mut c_void, x: f32, y: f32, r: f32, color: (u32, u32, u32), solid: f32) {
    blob(g, x, y, r * 2.6, r * 2.6, tint(color, 0.22 * solid));
    blob(g, x, y, r, r, tint(color, solid));
    blob(g, x, y, r * 0.45, r * 0.45, tint(WHITE, 0.8 * solid));
}

/// A number from 0 to 1 that looks random but is the same for the same `n`.
fn flicker(n: u32) -> f32 {
    let mut v = n.wrapping_mul(0x9E37_79B1) ^ 0x85EB_CA6B;
    v ^= v >> 15;
    v = v.wrapping_mul(0x2C1B_3C6D);
    v ^= v >> 12;
    (v & 0xFFFF) as f32 / 65535.0
}

/// A colour that lets what is under it show through: 0 not at all, 255 fully solid.
fn tint(color: (u32, u32, u32), solid: f32) -> u32 {
    ((solid.clamp(0.0, 1.0) * 255.0) as u32) << 24 | color.0 << 16 | color.1 << 8 | color.2
}

unsafe fn blob(g: *mut c_void, x: f32, y: f32, rx: f32, ry: f32, color: u32) {
    let mut brush = null_mut();
    GdipCreateSolidFill(color, &mut brush);
    GdipFillEllipse(g, brush, x - rx, y - ry, 2.0 * rx, 2.0 * ry);
    GdipDeleteBrush(brush);
}

#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(data: *const u8, len: u32) -> *mut c_void;
}

const SMOOTH: i32 = 6;

/// A picture and its size in its own pixels.
struct Picture {
    image: *mut c_void,
    width: f32,
    height: f32,
}

unsafe fn picture(data: &'static [u8], width: i32, height: i32) -> Picture {
    let mut image = null_mut();
    let stream = SHCreateMemStream(data.as_ptr(), data.len() as u32);
    if !stream.is_null() {
        GdipCreateBitmapFromStream(stream, &mut image);
    }
    Picture { image, width: width as f32, height: height as f32 }
}

struct Art {
    table: Picture,
    bumper: Picture,
    bumper_small: Picture,
    hole: Picture,
    target: Picture,
    sling: Picture,
    flipper: Picture,
    ball: Picture,
    station: Picture,
    lamp_on: Picture,
    lamp_off: Picture,
}

unsafe fn load_art() -> Art {
    let input = StartupInput { version: 1, callback: null(), no_thread: 0, no_codecs: 0 };
    let mut token = 0usize;
    GdiplusStartup(&mut token, &input, null_mut());
    macro_rules! art {
        ($file:literal, $w:expr, $h:expr) => {
            picture(include_bytes!(concat!("../../assets/pinball/", $file)), $w, $h)
        };
    }
    Art {
        table: art!("table.jpg", 1578, 996),
        bumper: art!("bumper.png", 202, 222),
        bumper_small: art!("bumper_small.png", 155, 182),
        hole: art!("hole.png", 222, 187),
        target: art!("target.png", 87, 178),
        sling: art!("sling_left.png", 113, 200),
        flipper: art!("flipper.png", 203, 137),
        ball: art!("ball.png", 159, 158),
        station: art!("station.png", 453, 346),
        lamp_on: art!("lamp_on.png", 58, 55),
        lamp_off: art!("lamp_off.png", 59, 55),
    }
}

// On the flipper picture: the pivot, the angle it points at, and its length.
const FLIPPER_PIVOT: (f32, f32) = (40.0, 32.0);
const FLIPPER_ANGLE: f32 = 26.0;
const FLIPPER_REACH: f32 = 168.0;
// On the slingshot picture: its top corner and the height down to the lower one.
const SLING_TOP: (f32, f32) = (43.0, 12.0);
const SLING_HEIGHT: f32 = 173.0;

// ------------------------------------------------------------ the table

/// The picture is shown at this share of its size.
const SHOWN: f32 = 0.6;
const IMAGE: (i32, i32) = (1578, 996);

/// The table floor on the picture: top and bottom edge, and the left and
/// right ends of both.
const FLOOR_TOP: f32 = 20.0;
const FLOOR_BOTTOM: f32 = 962.0;
const FLOOR_FAR: (f32, f32) = (245.0, 765.0);
const FLOOR_NEAR: (f32, f32) = (80.0, 922.0);

const TABLE_W: f32 = 320.0;
const TABLE_H: f32 = 560.0;

const BALL: f32 = 6.5;
const GRAVITY: f32 = 800.0;
const TOP_SPEED: f32 = 1400.0;
const STEP: f32 = 1.0 / 480.0;
const BOUNCE: f32 = 0.45;
const BALLS: u32 = 3;
/// Seconds after a launch in which a lost ball is given back.
const SAVE_TIME: f32 = 8.0;
const EXTRA_BALL_AT: u32 = 20_000;
const TOP_MULTIPLIER: u32 = 5;

const VK_Z: u32 = 0x5A;
/// The key with / and ? on it.
const VK_SLASH: u32 = 0xBF;
const VK_ESCAPE: u32 = 0x1B;

const FLIPPER_LENGTH: f32 = 40.0;
/// Half the thickness of a flipper, for the ball; the gap between the two
/// flippers at rest must stay wider than the ball plus this on both sides.
const FLIPPER_HALF: f32 = 3.0;
/// The flipper picture is drawn this much thinner than it is.
const FLIPPER_SLIM: f32 = 0.9;
const FLIPPER_REST: f32 = 0.4;
const FLIPPER_UP: f32 = -0.45;
const FLIPPER_SPEED: f32 = 16.0;

type P = (f32, f32);

fn floor_row(y: f32) -> (f32, f32) {
    let t = (y - FLOOR_TOP) / (FLOOR_BOTTOM - FLOOR_TOP);
    (FLOOR_FAR.0 + (FLOOR_NEAR.0 - FLOOR_FAR.0) * t, FLOOR_FAR.1 + (FLOOR_NEAR.1 - FLOOR_FAR.1) * t)
}

/// A point on the picture as a point on the flat table.
fn to_table(p: P) -> P {
    let (left, right) = floor_row(p.1);
    ((p.0 - left) / (right - left) * TABLE_W, (p.1 - FLOOR_TOP) / (FLOOR_BOTTOM - FLOOR_TOP) * TABLE_H)
}

/// A point on the flat table as a point on the picture.
fn to_image(p: P) -> P {
    let y = FLOOR_TOP + p.1 / TABLE_H * (FLOOR_BOTTOM - FLOOR_TOP);
    let (left, right) = floor_row(y);
    (left + p.0 / TABLE_W * (right - left), y)
}

/// Picture pixels to one table unit, at a distance down the table.
fn zoom(table_y: f32) -> f32 {
    let (left, right) = floor_row(to_image((0.0, table_y)).1);
    (right - left) / TABLE_W
}

// Everything below is written as places on the picture.

/// The rail around the table, from the bottom left round to the launch lane.
const RAIL: [P; 21] = [
    (128.0, 965.0),
    (135.0, 885.0),
    (165.0, 630.0),
    (215.0, 590.0),
    (205.0, 560.0),
    (218.0, 440.0),
    (268.0, 385.0),
    (250.0, 345.0),
    (240.0, 235.0),
    (285.0, 140.0),
    (262.0, 100.0),
    (275.0, 62.0),
    (350.0, 52.0),
    (372.0, 82.0),
    (390.0, 75.0),
    (480.0, 60.0),
    (600.0, 68.0),
    (680.0, 105.0),
    (740.0, 180.0),
    (765.0, 260.0),
    (775.0, 340.0),
];

/// Single rails: the launch lane, what turns the ball out of it, the guides
/// to the flippers, and the posts between the lanes at the top.
const RAILS: [(P, P); 14] = [
    ((775.0, 340.0), (830.0, 398.0)),
    ((830.0, 398.0), (835.0, 442.0)),
    ((835.0, 442.0), (910.0, 890.0)),
    ((782.0, 442.0), (838.0, 888.0)),
    ((838.0, 888.0), (845.0, 965.0)),
    ((838.0, 890.0), (910.0, 890.0)),
    ((175.0, 965.0), (190.0, 838.0)),
    ((190.0, 838.0), (300.0, 910.0)),
    ((790.0, 965.0), (770.0, 852.0)),
    ((770.0, 852.0), (695.0, 908.0)),
    ((468.0, 95.0), (468.0, 150.0)),
    ((546.0, 95.0), (546.0, 150.0)),
    EXTRA_RAILS[0],
    EXTRA_RAILS[1],
];

/// Rails that are not on the picture and are drawn by the game: they carry
/// the ball from the painted guides to the flippers.
const EXTRA_RAILS: [(P, P); 2] = [((300.0, 910.0), (372.0, 926.0)), ((695.0, 908.0), (630.0, 926.0))];

/// How far down the picture the plunger takes the ball when pulled fully.
const PLUNGER_PULL: f32 = 30.0;

/// The kickback: a gate across the bottom of the lane between the right
/// slingshot and the launch lane. While it is armed it throws the ball back
/// up the table; after that the lane is open and the ball is lost there.
const KICKBACK: (P, P) = ((776.0, 866.0), (838.0, 880.0));

/// Closes the launch lane once the ball is on the table.
const GATE: (P, P) = ((782.0, 442.0), (775.0, 340.0));
const LANE_START: P = (873.0, 872.0);
const PIVOTS: [P; 2] = [(372.0, 928.0), (630.0, 928.0)];

/// Slingshots: top corner, lower inner corner, lower outer corner. The side
/// from the first to the second kicks.
const SLINGS: [[P; 3]; 2] = [
    [(232.0, 700.0), (271.0, 850.0), (202.0, 820.0)],
    [(748.0, 700.0), (709.0, 850.0), (778.0, 820.0)],
];

/// Bumpers: where they stand, radius in table units, kick, points.
/// By radius: over 15 a large dish, over 12 a small dish, over 6.5 one of
/// the rocks painted on the floor, and under that a beacon post.
const BUMPERS: [(P, f32, f32, u32); 8] = [
    ((430.0, 255.0), 17.0, 230.0, 100),
    ((585.0, 255.0), 17.0, 230.0, 100),
    ((507.0, 370.0), 14.0, 230.0, 150),
    ((340.0, 410.0), 13.0, 230.0, 150),
    ((680.0, 335.0), 13.0, 230.0, 150),
    ((295.0, 498.0), 7.0, 120.0, 25),
    ((662.0, 757.0), 9.0, 120.0, 25),
    ((330.0, 760.0), 5.0, 100.0, 10),
];

/// The probe that circles the station and knocks the ball away: how far
/// from the station it flies (on the picture), its size, kick and points.
const PROBE_ORBIT: (f32, f32) = (150.0, 96.0);
const PROBE: (f32, f32, u32) = (5.5, 170.0, 50);

/// The solar panels on the left: where each stands.
const TARGETS: [P; 3] = [(234.0, 450.0), (229.0, 497.0), (224.0, 545.0)];
const TARGET_HEIGHT: f32 = 16.0;

const LANES: [P; 3] = [(430.0, 122.0), (507.0, 114.0), (585.0, 122.0)];
const HOLE: P = (700.0, 545.0);
const STATION: P = (490.0, 650.0);

// The boxes of the panel beside the table.
const BOX_BALL: (i32, i32, i32, i32) = (1012, 442, 1083, 516);
const BOX_SCORE: (i32, i32, i32, i32) = (1097, 442, 1460, 516);
const BOX_MESSAGE: (i32, i32, i32, i32) = (1024, 537, 1460, 660);
const BOX_NOTES: (i32, i32, i32, i32) = (1024, 690, 1460, 912);
const PANEL_TEXT: u32 = theme::rgb(150, 220, 255);
const PANEL_DIM: u32 = theme::rgb(90, 130, 170);
const PANEL_WARM: u32 = theme::rgb(255, 170, 60);

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn dot(a: P, b: P) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

struct Flipper {
    pivot: P,
    /// 1 for the left flipper, -1 for the right one, which is its mirror.
    side: f32,
    angle: f32,
    /// Radians per second, while it moves.
    turning: f32,
    held: bool,
}

impl Flipper {
    fn tip(&self) -> P {
        (
            self.pivot.0 + self.side * self.angle.cos() * FLIPPER_LENGTH,
            self.pivot.1 + self.angle.sin() * FLIPPER_LENGTH,
        )
    }

    fn step(&mut self) {
        let target = if self.held { FLIPPER_UP } else { FLIPPER_REST };
        let change = (target - self.angle).clamp(-FLIPPER_SPEED * STEP, FLIPPER_SPEED * STEP);
        self.angle += change;
        self.turning = change / STEP;
    }
}

const WHITE: (u32, u32, u32) = (255, 255, 255);
const GOLD: (u32, u32, u32) = (255, 210, 80);
const ORANGE: (u32, u32, u32) = (255, 140, 40);
const CYAN: (u32, u32, u32) = (90, 230, 255);
const BLUE: (u32, u32, u32) = (120, 140, 255);

/// A spark: a dot that flies off and fades. Places are on the picture.
struct Spark {
    at: P,
    speed: P,
    life: f32,
    span: f32,
    size: f32,
    color: (u32, u32, u32),
    falls: bool,
    /// Drawn with a streak behind it, like a shooting star.
    tail: bool,
}

/// A ring that spreads over the floor from where something was hit.
struct Ring {
    at: P,
    reach: f32,
    life: f32,
    span: f32,
    color: (u32, u32, u32),
}

/// Points that float up from where they were won.
struct Popup {
    at: P,
    text: String,
    life: f32,
}

/// What stands on the table, to draw from the far end to the near one.
#[derive(Clone, Copy)]
enum Thing {
    Target(usize),
    Sling(usize),
    Bumper(usize),
    Ball,
}

/// The table in table units, worked out from the picture once.
struct Layout {
    walls: Vec<(P, P)>,
    gate: (P, P),
    slings: [[P; 3]; 2],
    bumpers: Vec<(P, f32, f32, u32)>,
    targets: Vec<(P, P)>,
    lanes: Vec<P>,
    hole: P,
    start: P,
    kickback: P,
}

fn layout() -> Layout {
    let mut walls: Vec<(P, P)> = RAIL.windows(2).map(|pair| (to_table(pair[0]), to_table(pair[1]))).collect();
    walls.extend(RAILS.iter().map(|&(a, b)| (to_table(a), to_table(b))));
    Layout {
        walls,
        gate: (to_table(GATE.0), to_table(GATE.1)),
        slings: SLINGS.map(|corners| corners.map(to_table)),
        bumpers: BUMPERS.iter().map(|&(at, radius, kick, points)| (to_table(at), radius, kick, points)).collect(),
        targets: TARGETS
            .iter()
            .map(|&at| {
                let (x, y) = to_table(at);
                ((x, y - TARGET_HEIGHT / 2.0), (x, y + TARGET_HEIGHT / 2.0))
            })
            .collect(),
        lanes: LANES.iter().map(|&at| to_table(at)).collect(),
        hole: to_table(HOLE),
        start: to_table(LANE_START),
        kickback: to_table(((KICKBACK.0 .0 + KICKBACK.1 .0) / 2.0, (KICKBACK.0 .1 + KICKBACK.1 .1) / 2.0 - 8.0)),
    }
}

pub struct Pinball {
    art: Art,
    layout: Layout,
    /// The table picture at the size of the window: (bitmap, width, height).
    backdrop: Option<(HBITMAP, i32, i32)>,
    debug: bool,
    ball: P,
    speed: P,
    flippers: [Flipper; 2],
    score: u32,
    high: u32,
    balls: u32,
    /// Which ball of the game is in play, counted from 1.
    turn: u32,
    multiplier: u32,
    extra_given: bool,
    /// True from the moment the ball has left the launch lane.
    on_table: bool,
    /// How far the plunger is pulled, 0 to 1, while Space is held.
    pull: Option<f32>,
    save: f32,
    /// Seconds each bumper and slingshot still lights up for.
    lit: [f32; 9],
    sling_lit: [f32; 2],
    lanes: [bool; 3],
    targets_down: [bool; 3],
    /// Seconds until the targets stand up again, once all are down.
    targets_reset: f32,
    /// Seconds the ball still sits in the hole, and then until it may fall in again.
    held_in_hole: f32,
    hole_rest: f32,
    message: &'static str,
    message_time: f32,
    sound: Sound,
    sound_on: bool,
    /// How loud the effects are, 0 to 10.
    sound_level: u32,
    music_on: bool,
    music_level: u32,
    /// Seconds until a knock on a rail may be heard again.
    knock_rest: f32,
    paused: bool,
    /// True while the kickback will still save a ball.
    kickback: bool,
    sparks: Vec<Spark>,
    rings: Vec<Ring>,
    /// Big words over the table, and the seconds they still show.
    banner: (String, f32),
    /// Seconds the bottom of the table still glows red after a lost ball.
    alarm: f32,
    /// Seconds the plunger spring still quivers for after a shot.
    spring: f32,
    /// Seconds until the next shooting star.
    comet_wait: f32,
    /// The rail as a path for the lights that run along it: each point with
    /// its distance from the start.
    rail: Vec<(P, f32)>,
    popups: Vec<Popup>,
    /// Where the ball was a moment ago, newest last, on the picture.
    trail: Vec<P>,
    /// Seconds the whole table still lights up for.
    flash: f32,
    clock: f32,
    /// Seconds since the game was opened; it runs on while the game is paused.
    awake: f32,
    last: Instant,
    rng: Rng,
}

fn saved_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("SnazzyShell").join("pinball.txt"))
}

/// What is kept between games: the best score, and for the effects and the
/// music whether they are on and how loud (0 to 10).
struct Saved {
    high: u32,
    sound: (bool, u32),
    music: (bool, u32),
}

fn load_saved() -> Saved {
    let mut saved = Saved { high: 0, sound: (true, 7), music: (true, 6) };
    let text = saved_file().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
    for (index, line) in text.lines().enumerate() {
        let mut words = line.split_whitespace();
        match (index, words.next()) {
            // The first line is the best score, as it always was.
            (0, Some(number)) => saved.high = number.parse().unwrap_or(0),
            (_, Some(name @ ("sound" | "music"))) => {
                let on = words.next() != Some("off");
                let level = words.next().and_then(|n| n.parse().ok()).unwrap_or(7).min(10);
                if name == "sound" {
                    saved.sound = (on, level);
                } else {
                    saved.music = (on, level);
                }
            }
            _ => {}
        }
    }
    saved
}

/// The controls in the panel for one kind of sound: its row (in the usual
/// units), and in it the on/off button, the quieter and louder buttons, and
/// where the bar of ten steps starts.
struct Controls {
    row: (i32, i32, i32, i32),
    toggle: (i32, i32, i32, i32),
    quieter: (i32, i32, i32, i32),
    louder: (i32, i32, i32, i32),
    bar: i32,
}

const NOTE_ROWS: i32 = 6;

fn shown(b: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let s = |v: i32| (v as f32 * SHOWN) as i32;
    (s(b.0), s(b.1), s(b.2), s(b.3))
}

fn note_row(row: i32) -> (i32, i32, i32, i32) {
    let b = shown(BOX_NOTES);
    let height = (b.3 - b.1) / NOTE_ROWS;
    (b.0, b.1 + row * height, b.2, b.1 + (row + 1) * height)
}

/// `which` is 0 for the effects and 1 for the music.
fn controls(which: i32) -> Controls {
    let row = note_row(3 + which);
    let (l, t, b) = (row.0, row.1 + 2, row.3 - 2);
    Controls {
        row,
        toggle: (l + 52, t, l + 90, b),
        quieter: (l + 98, t, l + 116, b),
        louder: (l + 224, t, l + 242, b),
        bar: l + 121,
    }
}

/// A letter of the arcade lettering: seven rows of five dots, top row first.
fn glyph(letter: char) -> [u8; 7] {
    match letter.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        _ => [0; 7],
    }
}

/// Words in chunky arcade lettering, centred on a point. Each dot is `dot`
/// units square; the rows run from `top` colour to `bottom`, over a shadow.
fn arcade(c: &Canvas, words: &str, centre: (i32, i32), dot: i32, top: (u32, u32, u32), bottom: (u32, u32, u32)) {
    let count = words.chars().count() as i32;
    let left = centre.0 - (count * 6 - 1) * dot / 2;
    let up = centre.1 - 7 * dot / 2;
    let shadow = (dot / 2).max(1);
    for pass in 0..2 {
        for (n, letter) in words.chars().enumerate() {
            let rows = glyph(letter);
            for (row, bits) in rows.iter().enumerate() {
                for column in 0..5 {
                    if bits & (0b10000 >> column) == 0 {
                        continue;
                    }
                    let x = left + (n as i32 * 6 + column) * dot;
                    let y = up + row as i32 * dot;
                    if pass == 0 {
                        c.fill(x - 1, y - 1, x + dot + shadow, y + dot + shadow, theme::rgb(30, 8, 50));
                    } else {
                        let mix = |a: u32, b: u32| (a * (6 - row as u32) + b * row as u32) / 6;
                        let color = theme::rgb(mix(top.0, bottom.0), mix(top.1, bottom.1), mix(top.2, bottom.2));
                        c.fill(x, y, x + dot, y + dot, color);
                    }
                }
            }
        }
    }
}

fn inside(x: i32, y: i32, b: (i32, i32, i32, i32)) -> bool {
    x >= b.0 && x < b.2 && y >= b.1 && y < b.3
}

impl Pinball {
    pub fn new() -> Self {
        let pivots = PIVOTS.map(to_table);
        let flipper = |pivot, side| Flipper { pivot, side, angle: FLIPPER_REST, turning: 0.0, held: false };
        let saved = load_saved();
        let high = saved.high;
        let mut game = Pinball {
            art: unsafe { load_art() },
            layout: layout(),
            backdrop: None,
            debug: std::env::var_os("SNAZZYSHELL_PINBALL_DEBUG").is_some(),
            ball: (0.0, 0.0),
            speed: (0.0, 0.0),
            flippers: [flipper(pivots[0], 1.0), flipper(pivots[1], -1.0)],
            score: 0,
            high,
            balls: BALLS,
            turn: 1,
            multiplier: 1,
            extra_given: false,
            on_table: false,
            pull: None,
            save: 0.0,
            lit: [0.0; 9],
            sling_lit: [0.0; 2],
            lanes: [false; 3],
            targets_down: [false; 3],
            targets_reset: 0.0,
            held_in_hole: 0.0,
            hole_rest: 0.0,
            message: "",
            message_time: 0.0,
            sound: Sound::start(),
            sound_on: saved.sound.0,
            sound_level: saved.sound.1,
            music_on: saved.music.0,
            music_level: saved.music.1,
            knock_rest: 0.0,
            paused: false,
            kickback: true,
            sparks: Vec::new(),
            rings: Vec::new(),
            banner: (String::new(), 0.0),
            alarm: 0.0,
            spring: 0.0,
            comet_wait: 2.0,
            rail: {
                let mut far = 0.0;
                let mut path = vec![(RAIL[1], 0.0)];
                for pair in RAIL[1..].windows(2) {
                    let step = sub(pair[1], pair[0]);
                    far += dot(step, step).sqrt();
                    path.push((pair[1], far));
                }
                path
            },
            popups: Vec::new(),
            trail: Vec::new(),
            flash: 0.0,
            clock: 0.0,
            awake: 0.0,
            last: Instant::now(),
            rng: Rng::new(),
        };
        game.tune();
        game.reset();
        game
    }

    /// Tell the sound thread how loud things are now.
    fn tune(&self) {
        let level = |on: bool, steps: u32| if on { steps as f32 / 10.0 } else { 0.0 };
        // While the game is paused the music plays on, but quietly.
        let hush = if self.paused { 0.35 } else { 1.0 };
        self.sound.levels(level(self.sound_on, self.sound_level), level(self.music_on, self.music_level) * hush);
    }

    /// Stop the game where it is, or carry on with it.
    fn pause(&mut self, on: bool) {
        if on == self.paused || (on && self.balls == 0) {
            return;
        }
        self.paused = on;
        self.flippers[0].held = false;
        self.flippers[1].held = false;
        self.pull = None;
        self.last = Instant::now();
        self.tune();
    }

    fn save(&self) {
        let Some(file) = saved_file() else { return };
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let word = |on: bool| if on { "on" } else { "off" };
        let text = format!(
            "{}\nsound {} {}\nmusic {} {}\n",
            self.high,
            word(self.sound_on),
            self.sound_level,
            word(self.music_on),
            self.music_level
        );
        let _ = std::fs::write(file, text);
    }

    /// A change to the sound from the menu or the panel. `which` is 0 for the
    /// effects and 1 for the music; `step` is -1, 0 (switch on or off) or 1.
    fn adjust(&mut self, which: i32, step: i32) {
        let (on, level) = if which == 0 {
            (&mut self.sound_on, &mut self.sound_level)
        } else {
            (&mut self.music_on, &mut self.music_level)
        };
        if step == 0 {
            *on = !*on;
        } else {
            *level = (*level as i32 + step).clamp(0, 10) as u32;
            *on = *level > 0;
        }
        self.tune();
        self.save();
        if which == 0 {
            self.play(Effect::Lane);
        }
    }

    fn play(&self, effect: Effect) {
        if self.sound_on {
            self.sound.play(effect);
        }
    }

    /// Sparks flying out from a place on the table.
    fn burst(&mut self, at: P, count: usize, speed: f32, colors: &[(u32, u32, u32)]) {
        let at = to_image(at);
        for n in 0..count {
            let angle = self.rng.unit() * std::f32::consts::TAU;
            let pace = speed * (0.4 + self.rng.unit() * 0.8);
            let span = 0.35 + self.rng.unit() * 0.4;
            self.sparks.push(Spark {
                at,
                speed: (angle.cos() * pace, angle.sin() * pace * 0.7 - speed * 0.3),
                life: span,
                span,
                size: 2.0 + self.rng.unit() * 3.0,
                color: colors[n % colors.len()],
                falls: true,
                tail: false,
            });
        }
    }

    /// Where the probe is now, on the picture.
    fn probe(&self) -> P {
        let angle = self.clock * 1.3;
        (STATION.0 + angle.cos() * PROBE_ORBIT.0, STATION.1 - 6.0 + angle.sin() * PROBE_ORBIT.1)
    }

    /// A ring spreading from a place on the table, `reach` picture pixels far.
    fn ring(&mut self, at: P, reach: f32, color: (u32, u32, u32)) {
        self.rings.push(Ring { at: to_image(at), reach, life: 0.45, span: 0.45, color });
    }

    fn shout(&mut self, words: &str) {
        self.banner = (words.to_owned(), 1.4);
    }

    /// The place on the rail a distance from its start, going round.
    fn on_rail(&self, far: f32) -> P {
        let total = self.rail.last().map_or(1.0, |last| last.1);
        let far = far.rem_euclid(total);
        for pair in self.rail.windows(2) {
            if far <= pair[1].1 {
                let share = (far - pair[0].1) / (pair[1].1 - pair[0].1).max(0.001);
                return (pair[0].0 .0 + (pair[1].0 .0 - pair[0].0 .0) * share, pair[0].0 .1 + (pair[1].0 .1 - pair[0].0 .1) * share);
            }
        }
        self.rail[0].0
    }

    /// Points won at a place on the table: counted, and shown floating up.
    fn win(&mut self, at: P, points: u32) {
        let text = format!("{}", points * self.multiplier);
        self.popups.push(Popup { at: to_image(at), text, life: 0.9 });
        self.add(points);
    }

    fn reset(&mut self) {
        self.pause(false);
        self.score = 0;
        self.balls = BALLS;
        self.turn = 1;
        self.extra_given = false;
        self.lanes = [false; 3];
        self.targets_down = [false; 3];
        self.message_time = 0.0;
        self.serve();
    }

    fn serve(&mut self) {
        self.ball = self.layout.start;
        self.speed = (0.0, 0.0);
        self.multiplier = 1;
        self.on_table = false;
        self.pull = None;
        self.save = 0.0;
        self.held_in_hole = 0.0;
        self.kickback = true;
        self.trail.clear();
    }

    fn say(&mut self, message: &'static str) {
        self.message = message;
        self.message_time = 2.5;
    }

    fn add(&mut self, points: u32) {
        self.score += points * self.multiplier;
        if self.score >= EXTRA_BALL_AT && !self.extra_given {
            self.extra_given = true;
            self.balls += 1;
            self.say("Extra ball!");
            self.shout("EXTRA BALL");
            self.play(Effect::Extra);
            self.flash = 0.25;
        }
    }

    /// True when the ball lies still at the bottom of the launch lane.
    fn waiting(&self) -> bool {
        !self.on_table && self.ball.1 > self.layout.start.1 - 20.0 && dot(self.speed, self.speed) < 40.0 * 40.0
    }

    /// Bounce the ball off a line of some thickness, which may itself move.
    /// Gives how hard the ball hit and the direction it was pushed in.
    fn bounce(&mut self, a: P, b: P, thickness: f32, bounce: f32, moving: Option<&dyn Fn(P) -> P>) -> Option<(f32, P)> {
        let along = sub(b, a);
        let t = (dot(sub(self.ball, a), along) / dot(along, along)).clamp(0.0, 1.0);
        let nearest = (a.0 + along.0 * t, a.1 + along.1 * t);
        let away = sub(self.ball, nearest);
        let distance = dot(away, away).sqrt();
        let reach = BALL + thickness;
        if distance >= reach || distance < 0.0001 {
            return None;
        }
        let normal = (away.0 / distance, away.1 / distance);
        self.ball = (nearest.0 + normal.0 * reach, nearest.1 + normal.1 * reach);
        let surface = moving.map_or((0.0, 0.0), |speed_at| speed_at(nearest));
        let mut relative = sub(self.speed, surface);
        let inward = dot(relative, normal);
        if inward < 0.0 {
            relative.0 -= (1.0 + bounce) * inward * normal.0;
            relative.1 -= (1.0 + bounce) * inward * normal.1;
        }
        self.speed = (relative.0 + surface.0, relative.1 + surface.1);
        Some(((-inward).max(0.0), normal))
    }

    fn lose_ball(&mut self) {
        if self.save > 0.0 {
            self.serve();
            self.say("Ball saved");
            self.shout("BALL SAVED");
            self.play(Effect::Saved);
            return;
        }
        self.balls -= 1;
        if self.balls > 0 {
            self.turn += 1;
            self.serve();
            self.play(Effect::Drain);
            self.alarm = 0.5;
            return;
        }
        self.play(Effect::GameOver);
        self.alarm = 0.8;
        if self.score > self.high {
            self.high = self.score;
            self.save();
        }
    }

    fn step(&mut self) {
        for flipper in &mut self.flippers {
            flipper.step();
        }
        self.save = (self.save - STEP).max(0.0);
        self.hole_rest = (self.hole_rest - STEP).max(0.0);
        if self.targets_reset > 0.0 {
            self.targets_reset -= STEP;
            if self.targets_reset <= 0.0 {
                self.targets_down = [false; 3];
            }
        }

        // In the hole the ball waits, then is thrown back at the bumpers.
        if self.held_in_hole > 0.0 {
            self.held_in_hole -= STEP;
            if self.held_in_hole <= 0.0 {
                self.speed = (-300.0 - self.rng.unit() * 80.0, -420.0);
                self.hole_rest = 0.6;
                self.play(Effect::Eject);
                self.burst(self.layout.hole, 14, 160.0, &[CYAN, WHITE]);
                self.ring(self.layout.hole, 80.0, CYAN);
            }
            return;
        }

        self.speed.1 += GRAVITY * STEP;
        let fast = dot(self.speed, self.speed).sqrt();
        if fast > TOP_SPEED {
            self.speed = (self.speed.0 * TOP_SPEED / fast, self.speed.1 * TOP_SPEED / fast);
        }
        self.ball.0 += self.speed.0 * STEP;
        self.ball.1 += self.speed.1 * STEP;

        let gate = self.layout.gate;
        if !self.on_table && self.ball.0 < gate.0 .0.min(gate.1 .0) - 3.0 * BALL {
            self.on_table = true;
            self.save = SAVE_TIME;
        }
        self.knock_rest = (self.knock_rest - STEP).max(0.0);
        for index in 0..self.layout.walls.len() {
            let (a, b) = self.layout.walls[index];
            if self.bounce(a, b, 1.5, BOUNCE, None).is_some_and(|(hit, _)| hit > 260.0) && self.knock_rest <= 0.0 {
                self.knock_rest = 0.08;
                self.play(Effect::Wall);
                self.burst(self.ball, 3, 70.0, &[WHITE]);
                self.ring(self.ball, 22.0, WHITE);
            }
        }
        if self.on_table {
            self.bounce(gate.0, gate.1, 1.5, BOUNCE, None);
        }
        for index in 0..2 {
            let [top, inner, outer] = self.layout.slings[index];
            self.bounce(inner, outer, 1.5, BOUNCE, None);
            self.bounce(outer, top, 1.5, BOUNCE, None);
            if let Some((hit, normal)) = self.bounce(top, inner, 1.5, BOUNCE, None) {
                if hit > 60.0 {
                    self.speed.0 += normal.0 * 280.0;
                    self.speed.1 += normal.1 * 280.0;
                    self.sling_lit[index] = 0.12;
                    self.add(10);
                    self.play(Effect::Sling);
                    self.burst(self.ball, 8, 150.0, &[BLUE, WHITE, CYAN]);
                    self.ring(self.ball, 48.0, BLUE);
                }
            }
        }
        for index in 0..self.layout.targets.len() {
            if self.targets_down[index] {
                continue;
            }
            let (a, b) = self.layout.targets[index];
            if self.bounce(a, b, 2.5, BOUNCE, None).is_some_and(|(hit, _)| hit > 0.0) {
                self.targets_down[index] = true;
                self.win(self.ball, 200);
                self.play(Effect::Target);
                self.burst(self.ball, 12, 150.0, &[BLUE, CYAN, WHITE]);
                self.ring(self.ball, 52.0, CYAN);
                if self.targets_down == [true; 3] {
                    self.multiplier = (self.multiplier + 1).min(TOP_MULTIPLIER);
                    self.targets_reset = 1.0;
                    self.say("Panels down: multiplier up!");
                    self.shout(&format!("x{}", self.multiplier));
                    for index in 0..3 {
                        let (a, _) = self.layout.targets[index];
                        self.ring(a, 70.0, BLUE);
                    }
                    self.play(Effect::Bonus);
                    self.flash = 0.2;
                }
            }
        }
        for index in 0..self.flippers.len() {
            let (pivot, tip) = (self.flippers[index].pivot, self.flippers[index].tip());
            let (side, turning) = (self.flippers[index].side, self.flippers[index].turning);
            let moving = move |point: P| {
                let r = sub(point, pivot);
                (-r.1 * turning * side, r.0 * turning * side)
            };
            if self.bounce(pivot, tip, FLIPPER_HALF, 0.3, Some(&moving)).is_some_and(|(hit, _)| hit > 220.0) {
                self.burst(self.ball, 5, 110.0, &[ORANGE, WHITE]);
                self.ring(self.ball, 30.0, ORANGE);
            }
        }
        let probe = to_table(self.probe());
        for index in 0..=self.layout.bumpers.len() {
            let (centre, radius, kick, points) = match self.layout.bumpers.get(index) {
                Some(&bumper) => bumper,
                None => (probe, PROBE.0, PROBE.1, PROBE.2),
            };
            let away = sub(self.ball, centre);
            let distance = dot(away, away).sqrt();
            let reach = BALL + radius;
            if distance >= reach || distance < 0.0001 {
                continue;
            }
            let normal = (away.0 / distance, away.1 / distance);
            self.ball = (centre.0 + normal.0 * reach, centre.1 + normal.1 * reach);
            let inward = dot(self.speed, normal);
            if inward < 0.0 {
                self.speed.0 -= 2.0 * inward * normal.0;
                self.speed.1 -= 2.0 * inward * normal.1;
                self.win(centre, points);
                self.lit[index] = 0.18;
                self.play(if radius > 15.0 { Effect::Bumper } else { Effect::BumperHigh });
                self.burst(centre, 12, 190.0, &[GOLD, ORANGE, WHITE]);
                self.ring(centre, 75.0, GOLD);
                self.ring(centre, 45.0, WHITE);
            }
            self.speed.0 += normal.0 * kick;
            self.speed.1 += normal.1 * kick;
        }

        // The lanes at the top: light all three for a prize.
        let over = |lane: &P| (self.ball.0 - lane.0).abs() < 14.0 && (self.ball.1 - lane.1).abs() < 14.0;
        if let Some(lane) = self.layout.lanes.iter().position(over) {
            if !self.lanes[lane] {
                self.lanes[lane] = true;
                self.win(self.layout.lanes[lane], 50);
                self.play(Effect::Lane);
                if self.lanes == [true; 3] {
                    self.lanes = [false; 3];
                    self.win(self.layout.lanes[1], 1000);
                    self.say("All lanes lit: 1000!");
                    self.shout("1000!");
                    self.kickback = true;
                    for lane in 0..3 {
                        self.ring(self.layout.lanes[lane], 90.0, GOLD);
                    }
                    self.play(Effect::Bonus);
                    self.flash = 0.25;
                    for lane in 0..3 {
                        self.burst(self.layout.lanes[lane], 14, 200.0, &[GOLD, ORANGE, WHITE]);
                    }
                }
            }
        }

        let to_gate = sub(self.ball, self.layout.kickback);
        if self.kickback && self.speed.1 > 0.0 && dot(to_gate, to_gate) < 13.0 * 13.0 {
            self.kickback = false;
            self.speed = (-40.0 - self.rng.unit() * 60.0, -950.0);
            self.play(Effect::Eject);
            self.shout("KICKBACK");
            self.burst(self.ball, 18, 200.0, &[BLUE, CYAN, WHITE]);
            self.ring(self.ball, 70.0, BLUE);
        }

        let to_hole = sub(self.ball, self.layout.hole);
        if self.hole_rest <= 0.0 && dot(to_hole, to_hole) < 9.0 * 9.0 && fast < 750.0 {
            self.ball = self.layout.hole;
            self.speed = (0.0, 0.0);
            self.held_in_hole = 1.0;
            self.win(self.layout.hole, 500);
            self.say("Docked: 500!");
            self.shout("DOCKED");
            self.ring(self.layout.hole, 100.0, CYAN);
            self.play(Effect::Hole);
            self.trail.clear();
        }

        if self.ball.1 > TABLE_H + 12.0 {
            self.lose_ball();
        }
    }

    /// Draw a picture `width` wide with the point `anchor` of it (in its own
    /// pixels) at `at`; both of those are places on the table picture.
    unsafe fn put(&self, g: *mut c_void, f: f32, picture: &Picture, anchor: (f32, f32), at: P, width: f32) {
        let scale = width / picture.width;
        let (x, y) = (at.0 - anchor.0 * scale, at.1 - anchor.1 * scale);
        GdipDrawImageRect(g, picture.image, x * f, y * f, picture.width * scale * f, picture.height * scale * f);
    }

    unsafe fn draw_table(&mut self, c: &Canvas) {
        let f = SHOWN * c.scale;
        let (width, height) = ((IMAGE.0 as f32 * f) as i32, (IMAGE.1 as f32 * f) as i32);

        // Scaling the big table picture is slow: do it once per window size.
        if self.backdrop.map(|(_, w, h)| (w, h)) != Some((width, height)) {
            if let Some((old, _, _)) = self.backdrop.take() {
                DeleteObject(old);
            }
            let bitmap = CreateCompatibleBitmap(c.hdc, width, height);
            let dc = CreateCompatibleDC(c.hdc);
            let old = SelectObject(dc, bitmap);
            let mut g = null_mut();
            GdipCreateFromHDC(dc, &mut g);
            GdipSetInterpolationMode(g, 7);
            GdipDrawImageRect(g, self.art.table.image, 0.0, 0.0, width as f32, height as f32);
            GdipDeleteGraphics(g);
            SelectObject(dc, old);
            DeleteDC(dc);
            self.backdrop = Some((bitmap, width, height));
        }
        if let Some((bitmap, _, _)) = self.backdrop {
            let dc = CreateCompatibleDC(c.hdc);
            let old = SelectObject(dc, bitmap);
            BitBlt(c.hdc, 0, 0, width, height, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old);
            DeleteDC(dc);
        }

        let mut g = null_mut();
        GdipCreateFromHDC(c.hdc, &mut g);
        GdipSetInterpolationMode(g, SMOOTH);
        GdipSetSmoothingMode(g, 4);
        for (a, b) in EXTRA_RAILS {
            let (a, b) = ((a.0 * f, a.1 * f), (b.0 * f, b.1 * f));
            stroke(g, a, b, 10.0 * f, tint((110, 0, 0), 1.0));
            stroke(g, a, b, 6.5 * f, tint((235, 30, 20), 1.0));
            stroke(g, (a.0, a.1 - 1.5 * f), (b.0, b.1 - 1.5 * f), 1.6 * f, tint((255, 170, 140), 0.9));
        }
        {
            // The kickback gate: shut and glowing while armed, swung open after.
            let (a, b) = KICKBACK;
            let at = |p: P| (p.0 * f, p.1 * f);
            if self.kickback {
                let beat = (self.clock * 5.0).sin() * 0.5 + 0.5;
                let middle = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                blob(g, middle.0 * f, middle.1 * f, 44.0 * f, 16.0 * f, tint((190, 110, 255), 0.25 + 0.25 * beat));
                stroke(g, at(a), at(b), 9.0 * f, tint((70, 20, 120), 1.0));
                stroke(g, at(a), at(b), 5.0 * f, tint((200, 130, 255), 1.0));
            } else {
                let open = (a.0 + 10.0, a.1 + 36.0);
                stroke(g, at(a), at(open), 5.0 * f, tint((70, 40, 100), 1.0));
            }
        }
        let art = &self.art;

        // Lights run along the rail all the time.
        let total = self.rail.last().map_or(1.0, |last| last.1);
        for n in 0..9 {
            let at = self.on_rail(self.clock * 170.0 + n as f32 * total / 9.0);
            light(g, at.0 * f, at.1 * f, 3.5 * f, if n % 3 == 0 { ORANGE } else { CYAN }, 0.9);
        }
        // Waiting for a launch: lights climb the lane to show the way.
        if !self.on_table && self.balls > 0 {
            let (from, to) = (LANE_START, RAILS[3].0);
            for n in 0..5 {
                let share = (self.clock * 0.9 + n as f32 / 5.0).fract();
                let at = (from.0 + (to.0 + 26.0 - from.0) * share, from.1 - 30.0 + (to.1 - from.1 + 30.0) * share);
                light(g, at.0 * f, at.1 * f, 4.0 * f, GOLD, 1.0 - share * 0.6);
            }
        }

        self.put(g, f, &art.station, (226.0, 175.0), STATION, 250.0);
        // The station's ring of lights turns, and its core beats.
        let beat = (self.clock * 3.0).sin() * 0.5 + 0.5;
        blob(g, STATION.0 * f, (STATION.1 - 22.0) * f, 46.0 * f, 30.0 * f, tint(ORANGE, 0.10 + 0.16 * beat));
        for n in 0..10 {
            let angle = self.clock * 0.9 + n as f32 * std::f32::consts::TAU / 10.0;
            let at = (STATION.0 + angle.cos() * 108.0, STATION.1 - 4.0 + angle.sin() * 70.0);
            light(g, at.0 * f, at.1 * f, 3.0 * f, if n % 2 == 0 { CYAN } else { ORANGE }, 0.85);
        }
        for (index, &at) in LANES.iter().enumerate() {
            // Waiting for a launch, the lamps run from left to right.
            let chase = !self.on_table && (self.clock * 5.0) as usize % 3 == index;
            let on = self.lanes[index] || chase || self.flash > 0.0;
            if on {
                blob(g, at.0 * f, at.1 * f, 24.0 * f, 18.0 * f, tint(GOLD, 0.3));
            }
            let lamp = if on { &art.lamp_on } else { &art.lamp_off };
            self.put(g, f, lamp, (29.0, 27.0), at, 26.0);
        }
        self.put(g, f, &art.hole, (111.0, 95.0), HOLE, 74.0);
        if self.held_in_hole > 0.0 {
            let beat = (self.clock * 14.0).sin() * 0.5 + 0.5;
            blob(g, HOLE.0 * f, HOLE.1 * f, 46.0 * f, 34.0 * f, tint(CYAN, 0.25 + 0.3 * beat));
        }
        // The probe on its way round the station, with a tail behind it.
        for n in (0..7).rev() {
            let angle = self.clock * 1.3 - n as f32 * 0.07;
            let at = (STATION.0 + angle.cos() * PROBE_ORBIT.0, STATION.1 - 6.0 + angle.sin() * PROBE_ORBIT.1);
            let r = PROBE.0 * zoom(to_table(at).1) * f;
            if n == 0 {
                let hit = self.lit[BUMPERS.len()] / 0.18;
                blob(g, (at.0 + 4.0) * f, (at.1 + 6.0) * f, r, r * 0.7, tint((0, 0, 0), 0.45));
                light(g, at.0 * f, at.1 * f, r * (1.0 + 0.5 * hit), (255, 90, 200), 1.0);
                hoop(g, at.0 * f, at.1 * f, r, r, 2.0 * f, tint(WHITE, 0.9));
            } else {
                blob(g, at.0 * f, at.1 * f, r * 0.7, r * 0.7, tint((255, 90, 200), 0.35 * (1.0 - n as f32 / 7.0)));
            }
        }

        // The rim of the hole glitters.
        for n in 0..6 {
            let angle = -self.clock * 2.2 + n as f32 * std::f32::consts::TAU / 6.0;
            let at = (HOLE.0 + angle.cos() * 33.0, HOLE.1 - 3.0 + angle.sin() * 23.0);
            light(g, at.0 * f, at.1 * f, 2.4 * f, CYAN, 0.6 + 0.4 * (self.clock * 6.0 + n as f32).sin().abs());
        }
        // Rings spreading over the floor from what was hit.
        for ring in &self.rings {
            let share = ring.life / ring.span;
            let reach = ring.reach * (1.0 - share).powf(0.6);
            hoop(g, ring.at.0 * f, ring.at.1 * f, reach * f, reach * 0.62 * f, (1.0 + 4.0 * share) * f, tint(ring.color, share));
        }
        // The plunger: a coil spring in the launch lane with a cap the ball
        // sits on. Pulling squeezes it; a shot lets it fly up and quiver.
        {
            let foot = to_image((self.layout.start.0, self.layout.start.1 + 44.0));
            let rest = to_image((self.layout.start.0, self.layout.start.1 + BALL + 1.0));
            let pulled = self.pull.unwrap_or(0.0) * PLUNGER_PULL;
            let quiver = (self.spring / 0.4) * (self.spring * 55.0).sin() * 16.0;
            let top = (rest.0, rest.1 + pulled - quiver);
            let wide = 11.0 * f;
            let coils = 6;
            // Seen from above the spring lies along the lane, so its turns
            // show as a zigzag: the far half of each turn dark, the near half bright.
            let side = (wide, 0.0);
            let along = |share: f32, edge: f32| {
                ((top.0 + (foot.0 - top.0) * share) * f + side.0 * edge, (top.1 + (foot.1 - top.1) * share) * f + side.1 * edge)
            };
            for n in 0..coils {
                let (from, mid, to) = (n as f32 / coils as f32, (n as f32 + 0.5) / coils as f32, (n as f32 + 1.0) / coils as f32);
                stroke(g, along(mid, 1.0), along(to, -1.0), 3.0 * f, tint((70, 72, 90), 1.0));
                stroke(g, along(from, -1.0), along(mid, 1.0), 4.6 * f, tint((40, 40, 50), 1.0));
                stroke(g, along(from, -1.0), along(mid, 1.0), 3.0 * f, tint((205, 210, 225), 1.0));
                let (a, b) = (along(from, -1.0), along(mid, 1.0));
                stroke(g, (a.0, a.1 - f), (b.0, b.1 - f), 1.0 * f, tint(WHITE, 0.8));
            }
            // The cap, glowing hotter the further it is pulled.
            let pull = self.pull.unwrap_or(0.0);
            blob(g, top.0 * f, (top.1 + 2.0) * f, wide * 1.25, wide * 0.6, tint((60, 20, 10), 1.0));
            blob(g, top.0 * f, top.1 * f, wide * 1.2, wide * 0.52, tint((230, 70, 40), 1.0));
            blob(g, top.0 * f, (top.1 - 1.5) * f, wide * 0.8, wide * 0.28, tint((255, 190, 120), 0.5 + 0.5 * pull));
            if pull > 0.0 {
                blob(g, top.0 * f, top.1 * f, wide * 2.2, wide * 1.2, tint(ORANGE, 0.35 * pull));
            }
        }

        // The shadow of the ball on the floor.
        if self.balls > 0 && self.held_in_hole <= 0.0 {
            let at = to_image(self.ball);
            let r = BALL * zoom(self.ball.1) * f;
            blob(g, (at.0 + 5.0) * f, (at.1 + 7.0) * f, r * 1.15, r * 0.8, tint((0, 0, 0), 0.45));
        }

        // A tail behind the ball, brighter the faster it goes.
        if self.balls > 0 && self.held_in_hole <= 0.0 {
            let fast = (dot(self.speed, self.speed).sqrt() / 900.0).min(1.0);
            let count = self.trail.len();
            for (n, &at) in self.trail.iter().enumerate() {
                let share = (n + 1) as f32 / (count + 1) as f32;
                let r = BALL * zoom(self.ball.1) * share * f;
                blob(g, at.0 * f, at.1 * f, r, r, tint(CYAN, 0.35 * share * fast));
            }
        }

        // Everything that stands on the table, far end first, so that the
        // ball goes behind what is nearer than it.
        let ball_at = {
            let mut at = to_image(self.ball);
            // The plunger pulls the waiting ball down a little.
            at.1 += self.pull.unwrap_or(0.0) * PLUNGER_PULL;
            at
        };
        let mut things: Vec<(f32, Thing)> = Vec::new();
        things.extend((0..TARGETS.len()).filter(|&i| !self.targets_down[i]).map(|i| (TARGETS[i].1, Thing::Target(i))));
        things.extend((0..SLINGS.len()).map(|i| (SLINGS[i][1].1, Thing::Sling(i))));
        things.extend((0..BUMPERS.len()).map(|i| (BUMPERS[i].0 .1, Thing::Bumper(i))));
        if self.balls > 0 {
            things.push((ball_at.1, Thing::Ball));
        }
        things.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, thing) in things {
            match thing {
                Thing::Target(index) => {
                    self.put(g, f, &art.target, (45.0, 165.0), TARGETS[index], 30.0);
                    // Now and then light glints off a panel.
                    let glint = (self.clock * 0.7 + index as f32 * 0.33).fract();
                    if glint < 0.12 {
                        let at = (TARGETS[index].0 + 2.0, TARGETS[index].1 - 50.0 + glint * 250.0);
                        light(g, at.0 * f, at.1 * f, 3.5 * f, WHITE, 0.9);
                    }
                }
                Thing::Sling(index) => {
                    let corners = SLINGS[index];
                    let scale = (corners[1].1 - corners[0].1) / SLING_HEIGHT;
                    let mirror = if index == 0 { 1.0 } else { -1.0 };
                    // A hit slingshot jumps a little towards the ball.
                    let jump = if self.sling_lit[index] > 0.0 { 4.0 * mirror } else { 0.0 };
                    GdipTranslateWorldTransform(g, (corners[0].0 + jump) * f, corners[0].1 * f, 0);
                    GdipScaleWorldTransform(g, scale * f * mirror, scale * f, 0);
                    GdipDrawImageRect(g, art.sling.image, -SLING_TOP.0, -SLING_TOP.1, art.sling.width, art.sling.height);
                    GdipResetWorldTransform(g);
                    // Lightning inside it flickers, and flares when it is hit.
                    let tick = (self.clock * 18.0) as u32 * 7 + index as u32 * 101;
                    let hit = self.sling_lit[index] > 0.0;
                    for n in 0..if hit { 6 } else { 2 } {
                        let (a, b) = (flicker(tick + n * 13), flicker(tick + n * 29 + 5));
                        let (a, b) = if a + b > 1.0 { (1.0 - a, 1.0 - b) } else { (a, b) };
                        let c3 = 1.0 - a - b;
                        let at = (
                            corners[0].0 * a + corners[1].0 * b + corners[2].0 * c3,
                            corners[0].1 * a + corners[1].1 * b + corners[2].1 * c3,
                        );
                        let size = if hit { 9.0 } else { 5.0 } * f;
                        blob(g, at.0 * f, at.1 * f, size * 2.0, size * 2.0, tint(BLUE, if hit { 0.5 } else { 0.22 }));
                        blob(g, at.0 * f, at.1 * f, size * 0.5, size * 0.5, tint(WHITE, if hit { 0.9 } else { 0.5 }));
                    }
                }
                Thing::Bumper(index) => {
                    let (mut at, radius, _, _) = BUMPERS[index];
                    if radius <= 12.0 {
                        let glow = self.lit[index] / 0.18;
                        let reach = radius * zoom(to_table(at).1);
                        if radius > 6.5 {
                            // A rock on the floor: it only lights up when hit.
                            if glow > 0.0 {
                                blob(g, at.0 * f, at.1 * f, reach * 1.8 * f, reach * 1.4 * f, tint(ORANGE, 0.55 * glow));
                            }
                        } else {
                            let beat = (self.clock * 4.0).sin() * 0.5 + 0.5;
                            blob(g, at.0 * f, (at.1 + 3.0) * f, reach * 1.2 * f, reach * 0.8 * f, tint((0, 0, 0), 0.5));
                            light(g, at.0 * f, at.1 * f, reach * (0.8 + 0.6 * glow) * f, CYAN, 0.7 + 0.3 * beat);
                            hoop(g, at.0 * f, at.1 * f, reach * f, reach * f, 2.0 * f, tint(WHITE, 0.8));
                        }
                        continue;
                    }
                    if self.lit[index] > 0.0 {
                        // A hit bumper shakes.
                        at.0 += (self.clock * 90.0).sin() * 2.5;
                    }
                    let (picture, anchor, base) = if radius > 15.0 {
                        (&art.bumper, (101.0, 172.0), 176.0)
                    } else {
                        (&art.bumper_small, (77.0, 140.0), 130.0)
                    };
                    // The base of the bumper is as wide as what the ball bounces off.
                    let reach = radius * zoom(to_table(at).1);
                    let mut width = 2.0 * reach * picture.width / base;
                    if self.lit[index] > 0.0 {
                        let glow = self.lit[index] / 0.18;
                        blob(g, at.0 * f, at.1 * f, reach * 2.4 * f, reach * 1.5 * f, tint(GOLD, 0.45 * glow));
                        width *= 1.1;
                    }
                    self.put(g, f, picture, anchor, at, width);
                    // The lamp at its foot breathes, and the one on its mast blinks.
                    let breath = (self.clock * 2.4 + index as f32 * 1.3).sin() * 0.5 + 0.5;
                    blob(g, at.0 * f, (at.1 + reach * 0.25) * f, reach * 0.9 * f, reach * 0.35 * f, tint(CYAN, 0.12 + 0.2 * breath));
                    if (self.clock * 0.9 + index as f32 * 0.37).fract() < 0.22 {
                        let mast = anchor.1 * 0.93 * width / picture.width;
                        light(g, at.0 * f, (at.1 - mast) * f, 3.0 * f, (255, 60, 60), 1.0);
                    }
                }
                Thing::Ball => {
                    let width = 2.0 * BALL * zoom(self.ball.1) * 1.2;
                    // A fast ball glows.
                    let fast = (dot(self.speed, self.speed).sqrt() / 1000.0).min(1.0);
                    if fast > 0.3 {
                        blob(g, ball_at.0 * f, ball_at.1 * f, width * 0.9 * f, width * 0.9 * f, tint(CYAN, 0.28 * fast));
                    }
                    self.put(g, f, &art.ball, (79.0, 79.0), ball_at, width);
                }
            }
        }
        for flipper in &self.flippers {
            // The flipper lies on the floor, so its picture is turned on the
            // table and then flattened the way the floor is. The sideways
            // slant of the floor is left out: it made the round end lean.
            let pivot = to_image(flipper.pivot);
            let across = sub(to_image((flipper.pivot.0 + 1.0, flipper.pivot.1)), pivot);
            let down = sub(to_image((flipper.pivot.0, flipper.pivot.1 + 1.0)), pivot);
            let along = sub(flipper.tip(), flipper.pivot);
            let angle = along.1.atan2(along.0).to_degrees();
            let scale = (FLIPPER_LENGTH + 2.0) / FLIPPER_REACH * f;
            let mut floor = null_mut();
            GdipCreateMatrix2(across.0, 0.0, 0.0, down.1, 0.0, 0.0, &mut floor);
            GdipTranslateWorldTransform(g, pivot.0 * f, pivot.1 * f, 0);
            GdipMultiplyWorldTransform(g, floor, 0);
            GdipDeleteMatrix(floor);
            if flipper.side > 0.0 {
                GdipRotateWorldTransform(g, angle - FLIPPER_ANGLE, 0);
                GdipScaleWorldTransform(g, scale, scale * FLIPPER_SLIM, 0);
            } else {
                GdipRotateWorldTransform(g, angle - (180.0 - FLIPPER_ANGLE), 0);
                GdipScaleWorldTransform(g, -scale, scale * FLIPPER_SLIM, 0);
            }
            GdipDrawImageRect(g, art.flipper.image, -FLIPPER_PIVOT.0, -FLIPPER_PIVOT.1, art.flipper.width, art.flipper.height);
            GdipResetWorldTransform(g);
        }
        for spark in &self.sparks {
            let share = spark.life / spark.span;
            let r = spark.size * (0.4 + 0.6 * share) * f;
            if spark.tail {
                for n in 1..10 {
                    let back = n as f32 * 0.012;
                    let at = (spark.at.0 - spark.speed.0 * back, spark.at.1 - spark.speed.1 * back);
                    let fade = share * (1.0 - n as f32 / 10.0);
                    blob(g, at.0 * f, at.1 * f, r * fade.max(0.2), r * fade.max(0.2), tint(spark.color, 0.5 * fade));
                }
            }
            blob(g, spark.at.0 * f, spark.at.1 * f, r * 2.2, r * 2.2, tint(spark.color, 0.25 * share));
            blob(g, spark.at.0 * f, spark.at.1 * f, r, r, tint(spark.color, share));
        }
        if self.flash > 0.0 {
            let mut brush = null_mut();
            GdipCreateSolidFill(tint(WHITE, self.flash.min(0.25) * 1.2), &mut brush);
            GdipFillRectangle(g, brush, 0.0, 0.0, 940.0 * f, IMAGE.1 as f32 * f);
            GdipDeleteBrush(brush);
        }
        if self.alarm > 0.0 {
            // A lost ball: the near end of the table glows red for a moment.
            let glow = self.alarm.min(0.5) * 2.0;
            blob(g, 500.0 * f, 990.0 * f, 460.0 * f, 150.0 * f, tint((255, 30, 20), 0.35 * glow));
            blob(g, 500.0 * f, 990.0 * f, 300.0 * f, 90.0 * f, tint((255, 90, 40), 0.35 * glow));
        }
        if self.paused {
            // Paused: the table goes dark, with a lit strip for the words.
            let mut brush = null_mut();
            GdipCreateSolidFill(tint((4, 6, 24), 0.68), &mut brush);
            GdipFillRectangle(g, brush, 0.0, 0.0, 950.0 * f, IMAGE.1 as f32 * f);
            GdipDeleteBrush(brush);
            GdipCreateSolidFill(tint((0, 0, 0), 0.75), &mut brush);
            GdipFillRectangle(g, brush, 0.0, 380.0 * f, 950.0 * f, 190.0 * f);
            GdipDeleteBrush(brush);
            GdipCreateSolidFill(tint(GOLD, 0.9), &mut brush);
            GdipFillRectangle(g, brush, 0.0, 380.0 * f, 950.0 * f, 4.0 * f);
            GdipFillRectangle(g, brush, 0.0, 566.0 * f, 950.0 * f, 4.0 * f);
            GdipDeleteBrush(brush);
        }
        GdipDeleteGraphics(g);

        if self.debug {
            let line = |a: P, b: P, color: u32| {
                let (a, b) = (to_image(a), to_image(b));
                c.line((a.0 * f) as i32, (a.1 * f) as i32, (b.0 * f) as i32, (b.1 * f) as i32, color, 1);
            };
            for &(a, b) in &self.layout.walls {
                line(a, b, theme::rgb(0, 255, 0));
            }
            line(self.layout.gate.0, self.layout.gate.1, theme::rgb(255, 255, 0));
            for [top, inner, outer] in self.layout.slings {
                line(top, inner, theme::rgb(255, 0, 255));
                line(inner, outer, theme::rgb(0, 255, 0));
                line(outer, top, theme::rgb(0, 255, 0));
            }
            for &(a, b) in &self.layout.targets {
                line(a, b, theme::rgb(255, 255, 0));
            }
            for flipper in &self.flippers {
                line(flipper.pivot, flipper.tip(), theme::rgb(255, 255, 255));
            }
            let circle = |centre: P, radius: f32, color: u32| {
                let at = to_image(centre);
                let (rx, ry) = (radius * zoom(centre.1) * f, radius * (FLOOR_BOTTOM - FLOOR_TOP) / TABLE_H * f);
                c.ellipse((at.0 * f) as i32, (at.1 * f) as i32, rx as i32, ry as i32, None, Some(color));
            };
            for &(centre, radius, _, _) in &self.layout.bumpers {
                circle(centre, radius, theme::rgb(0, 255, 255));
            }
            circle(self.layout.hole, 9.0, theme::rgb(255, 255, 0));
            for &lane in &self.layout.lanes {
                circle(lane, 14.0, theme::rgb(255, 128, 0));
            }
            circle(self.ball, BALL, theme::rgb(255, 0, 0));
        }
    }
}

impl Game for Pinball {
    fn title(&self) -> &'static str {
        "Orbit Station"
    }

    fn size(&self) -> (i32, i32) {
        ((IMAGE.0 as f32 * SHOWN) as i32, (IMAGE.1 as f32 * SHOWN) as i32)
    }

    fn menu(&self) -> Vec<(usize, &'static str)> {
        vec![(1, "&New game\tF2"), (4, "&Pause or resume\tEsc"), (0, ""), (2, "&Sound effects on/off"), (3, "&Music on/off")]
    }

    fn command(&mut self, id: usize) {
        match id {
            2 => self.adjust(0, 0),
            3 => self.adjust(1, 0),
            4 => self.pause(!self.paused),
            _ => self.reset(),
        }
    }

    fn interval(&self) -> u32 {
        16
    }

    fn margin(&self) -> u32 {
        theme::rgb(0, 0, 0)
    }

    fn key(&mut self, key: u32, down: bool) {
        if key == VK_ESCAPE {
            if down {
                self.pause(!self.paused);
            }
            return;
        }
        if self.paused && key != VK_F2 {
            return;
        }
        match key {
            VK_LEFT | VK_Z | VK_RIGHT | VK_SLASH => {
                let flipper = if matches!(key, VK_LEFT | VK_Z) { 0 } else { 1 };
                if down && !self.flippers[flipper].held && self.balls > 0 {
                    self.play(Effect::Flipper);
                }
                self.flippers[flipper].held = down;
            }
            // Hold Space to pull the plunger, let go to shoot.
            VK_SPACE if down => {
                if self.pull.is_none() && self.balls > 0 && self.waiting() {
                    self.pull = Some(0.0);
                }
            }
            VK_SPACE => {
                if let Some(pull) = self.pull.take() {
                    self.spring = 0.4;
                    if self.waiting() {
                        self.speed = (0.0, -(900.0 + 400.0 * pull + self.rng.unit() * 40.0));
                        self.play(Effect::Launch);
                        self.burst(self.ball, 16, 170.0, &[ORANGE, GOLD, WHITE]);
                        self.ring(self.ball, 40.0, ORANGE);
                    }
                }
            }
            VK_F2 if down => self.reset(),
            _ => {}
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.035);
        self.last = now;
        self.awake += dt;
        if self.paused {
            return;
        }
        self.clock += dt;
        self.flash = (self.flash - dt).max(0.0);
        for spark in &mut self.sparks {
            spark.at = (spark.at.0 + spark.speed.0 * dt, spark.at.1 + spark.speed.1 * dt);
            if spark.falls {
                spark.speed.1 += 420.0 * dt;
            }
            spark.life -= dt;
        }
        self.sparks.retain(|spark| spark.life > 0.0);
        for ring in &mut self.rings {
            ring.life -= dt;
        }
        self.rings.retain(|ring| ring.life > 0.0);
        self.banner.1 = (self.banner.1 - dt).max(0.0);
        self.alarm = (self.alarm - dt).max(0.0);
        self.spring = (self.spring - dt).max(0.0);

        // A shooting star crosses the floor every few seconds.
        self.comet_wait -= dt;
        if self.comet_wait <= 0.0 {
            self.comet_wait = 2.5 + self.rng.unit() * 4.0;
            let at = (420.0 + self.rng.unit() * 380.0, 60.0 + self.rng.unit() * 300.0);
            let color = [WHITE, CYAN, GOLD][self.rng.below(3)];
            self.sparks.push(Spark { at, speed: (-430.0, 250.0), life: 0.9, span: 0.9, size: 3.0, color, falls: false, tail: true });
        }
        let moving = dot(self.speed, self.speed).sqrt();
        if self.balls > 0 && !self.on_table && self.speed.1 < -100.0 {
            // Fire behind the ball on its way up the launch lane.
            self.burst(self.ball, 2, 70.0, &[ORANGE, GOLD]);
        } else if self.balls > 0 && self.on_table && moving > 850.0 {
            let at = to_image(self.ball);
            self.sparks.push(Spark { at, speed: (0.0, 0.0), life: 0.3, span: 0.3, size: 2.5, color: WHITE, falls: false, tail: false });
        }
        if self.held_in_hole > 0.0 {
            // Light is drawn into the hole while it holds the ball.
            let angle = self.rng.unit() * std::f32::consts::TAU;
            let from = (angle.cos() * 60.0, angle.sin() * 40.0);
            self.sparks.push(Spark {
                at: (HOLE.0 + from.0, HOLE.1 + from.1),
                speed: (-from.0 * 2.6, -from.1 * 2.6),
                life: 0.35,
                span: 0.35,
                size: 3.0,
                color: CYAN,
                falls: false,
                tail: false,
            });
        }
        if self.balls == 0 && self.rng.unit() < dt * 2.0 {
            // Game over: the station sends up fireworks until a new game.
            let at = to_table((STATION.0 + (self.rng.unit() - 0.5) * 300.0, STATION.1 - self.rng.unit() * 250.0));
            let colors = [[GOLD, ORANGE, WHITE], [CYAN, BLUE, WHITE]][self.rng.below(2)];
            self.burst(at, 18, 190.0, &colors);
            self.ring(at, 70.0, colors[0]);
        }
        for popup in &mut self.popups {
            popup.at.1 -= 45.0 * dt;
            popup.life -= dt;
        }
        self.popups.retain(|popup| popup.life > 0.0);
        // Now and then a star on the floor twinkles.
        if self.rng.unit() < dt * 9.0 {
            let at = to_image((20.0 + self.rng.unit() * 250.0, 30.0 + self.rng.unit() * 480.0));
            let color = [WHITE, CYAN, GOLD][self.rng.below(3)];
            self.sparks.push(Spark { at, speed: (0.0, 0.0), life: 0.45, span: 0.45, size: 3.0, color, falls: false, tail: false });
        }
        self.message_time = (self.message_time - dt).max(0.0);
        for lit in self.lit.iter_mut().chain(&mut self.sling_lit) {
            *lit = (*lit - dt).max(0.0);
        }
        if let Some(pull) = &mut self.pull {
            *pull = (*pull + dt).min(1.0);
        }
        if self.balls == 0 {
            return;
        }
        for _ in 0..(dt / STEP).ceil() as usize {
            self.step();
            if self.balls == 0 {
                break;
            }
        }
        if self.on_table && self.held_in_hole <= 0.0 {
            self.trail.push(to_image(self.ball));
            if self.trail.len() > 7 {
                self.trail.remove(0);
            }
        }
    }

    fn paint(&mut self, c: &Canvas) {
        // The pictures are drawn in screen pixels, the words in the usual units.
        unsafe {
            c.device_units(true);
            self.draw_table(c);
            c.device_units(false);
        }
        let split = |b: (i32, i32, i32, i32), rows: i32, row: i32| {
            let height = (b.3 - b.1) / rows;
            (b.0, b.1 + row * height, b.2, b.1 + (row + 1) * height)
        };
        const YELLOW: (u32, u32, u32) = (255, 245, 130);
        const AMBER: (u32, u32, u32) = (255, 140, 30);
        if !self.paused {
            for popup in &self.popups {
                let at = ((popup.at.0 * SHOWN) as i32, (popup.at.1 * SHOWN) as i32 - 10);
                let (top, bottom) = if popup.life > 0.3 { (YELLOW, AMBER) } else { (AMBER, (150, 70, 20)) };
                arcade(c, &popup.text, at, 2, top, bottom);
            }
        }
        // Big words over the table for the big moments.
        let middle = ((500.0 * SHOWN) as i32, (470.0 * SHOWN) as i32);
        if self.paused {
            // The pause sign: two bars, the word, and how to go on.
            let (x, y) = (middle.0, middle.1 - 12);
            c.fill(x - 150, y - 16, x - 139, y + 16, theme::rgb(255, 245, 130));
            c.fill(x - 131, y - 16, x - 120, y + 16, theme::rgb(255, 245, 130));
            arcade(c, "PAUSED", (x + 14, y), 6, YELLOW, AMBER);
            if (self.awake * 1.4).fract() < 0.6 {
                arcade(c, "PRESS ESC TO RESUME", (middle.0, middle.1 + 30), 2, (150, 240, 255), (60, 150, 255));
            }
        } else {
            let (words, left) = if self.banner.1 > 0.0 {
                (self.banner.0.as_str(), self.banner.1)
            } else if self.balls == 0 && (self.clock * 1.6).fract() < 0.65 {
                ("GAME OVER", 1.0)
            } else {
                ("", 0.0)
            };
            if !words.is_empty() {
                // They pop up large and settle, and dim before they go.
                let fit = if words.len() > 8 { 4 } else { 6 };
                let dot = fit + if left > 1.25 { 2 } else if left > 1.15 { 1 } else { 0 };
                let (top, bottom) = if left < 0.3 { (AMBER, (150, 70, 20)) } else { (YELLOW, AMBER) };
                arcade(c, words, middle, dot, top, bottom);
            }
        }
        let over = self.balls == 0;
        c.text(&self.turn.to_string(), shown(BOX_BALL), PANEL_TEXT, 26, true, Align::Center);
        c.text(&self.score.to_string(), shown(BOX_SCORE), PANEL_TEXT, 26, true, Align::Right);

        let message = shown(BOX_MESSAGE);
        let (first, second) = if self.message_time > 0.0 {
            (self.message, "")
        } else if over {
            ("Game over", "F2 starts a new game")
        } else if self.waiting() {
            ("Hold Space, let go", "to launch the ball")
        } else if self.save > 0.0 {
            ("Ball save is on", "")
        } else {
            ("", "")
        };
        c.text(first, split(message, 2, 0), PANEL_WARM, 17, true, Align::Left);
        c.text(second, split(message, 2, 1), PANEL_WARM, 17, true, Align::Left);

        let lines = [
            (0, format!("Best score   {}", self.high.max(self.score))),
            (1, format!("Balls left {}     Multiplier x{}", self.balls, self.multiplier)),
            (2, format!("Kickback   {}", if self.kickback { "ready" } else { "used" })),
        ];
        for (row, text) in lines {
            c.text(&text, note_row(row), PANEL_TEXT, 14, false, Align::Left);
        }
        c.text("Z and / flip.  Esc pause.  F2 new game.", note_row(5), PANEL_DIM, 13, false, Align::Left);

        // Sound and music: a button to switch each on or off, and its volume.
        let kinds = [("Sound", self.sound_on, self.sound_level), ("Music", self.music_on, self.music_level)];
        for (which, (name, on, level)) in kinds.into_iter().enumerate() {
            let k = controls(which as i32);
            c.text(name, k.row, PANEL_TEXT, 14, true, Align::Left);
            let button = |b: (i32, i32, i32, i32), label: &str, color: u32| {
                c.fill(b.0, b.1, b.2, b.3, theme::FACE);
                c.raised(b.0, b.1, b.2, b.3);
                c.text(label, b, color, 12, true, Align::Center);
            };
            let (label, color) = if on { ("ON", theme::rgb(0, 110, 0)) } else { ("OFF", theme::rgb(160, 0, 0)) };
            button(k.toggle, label, color);
            button(k.quieter, "\u{2212}", theme::TEXT);
            button(k.louder, "+", theme::TEXT);
            for step in 0..10 {
                let left = k.bar + step * 10;
                let filled = on && (step as u32) < level;
                let color = if filled { PANEL_WARM } else { theme::rgb(40, 50, 70) };
                c.fill(left, k.toggle.1 + 3, left + 8, k.toggle.3 - 3, color);
            }
        }
    }

    fn mouse(&mut self, event: Mouse, x: i32, y: i32) {
        if !matches!(event, Mouse::Down | Mouse::Double) {
            return;
        }
        for which in 0..2 {
            let k = controls(which);
            if inside(x, y, k.toggle) {
                self.adjust(which, 0);
            } else if inside(x, y, k.quieter) {
                self.adjust(which, -1);
            } else if inside(x, y, k.louder) {
                self.adjust(which, 1);
            }
        }
    }
}
