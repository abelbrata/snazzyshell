//! Snow Dash: ski downhill ahead of an avalanche. Turning and falling cost
//! speed, and the avalanche does not slow down.

use std::time::Instant;

use super::{Align, Canvas, Game, Rng, VK_F2, VK_LEFT, VK_RIGHT};
use crate::theme;

const WIDTH: i32 = 420;
const SLOPE: i32 = 400;
const PANEL: i32 = 26;
/// Where on the screen the skier stays.
const SKIER: (i32, i32) = (WIDTH / 2, 150);
const ROW: f32 = 34.0;
const FALL_TIME: f32 = 0.9;

const SNOW: u32 = theme::rgb(250, 252, 255);
const PINE: u32 = theme::rgb(22, 110, 60);
const PINE_DARK: u32 = theme::rgb(12, 70, 40);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Tree,
    Rock,
    /// Two poles to ski between, for points.
    Gate,
    /// A streak in the snow; only there to show the speed.
    Streak,
}

struct Thing {
    kind: Kind,
    x: f32,
    y: f32,
    passed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    Skiing,
    Buried,
}

pub struct SnowDash {
    state: State,
    x: f32,
    /// Distance down the slope, 10 units to the metre.
    y: f32,
    left: bool,
    right: bool,
    /// Seconds still to lie in the snow after a fall.
    fallen: f32,
    /// How far behind the avalanche is.
    lead: f32,
    gates: u32,
    things: Vec<Thing>,
    next_row: f32,
    last: Instant,
    clock: f32,
    rng: Rng,
}

impl SnowDash {
    pub fn new() -> Self {
        let mut game = SnowDash {
            state: State::Ready,
            x: 0.0,
            y: 0.0,
            left: false,
            right: false,
            fallen: 0.0,
            lead: 0.0,
            gates: 0,
            things: Vec::new(),
            next_row: 0.0,
            last: Instant::now(),
            clock: 0.0,
            rng: Rng::new(),
        };
        game.reset();
        game
    }

    fn reset(&mut self) {
        self.state = State::Ready;
        (self.x, self.y) = (0.0, 0.0);
        self.fallen = 0.0;
        self.lead = 300.0;
        self.gates = 0;
        self.things.clear();
        self.next_row = 220.0;
        self.grow();
    }

    /// Add what lies further down the slope, a row at a time.
    fn grow(&mut self) {
        while self.next_row < self.y + SLOPE as f32 + 100.0 {
            let busy = 4 + ((self.y / 800.0) as usize).min(5);
            for _ in 0..self.rng.below(busy + 1) {
                let kind = match self.rng.below(100) {
                    0..=44 => Kind::Tree,
                    45..=58 => Kind::Rock,
                    59..=66 => Kind::Gate,
                    _ => Kind::Streak,
                };
                let x = self.x + (self.rng.unit() - 0.5) * 900.0;
                let y = self.next_row + self.rng.unit() * ROW;
                self.things.push(Thing { kind, x, y, passed: false });
            }
            self.next_row += ROW;
        }
        let behind = self.y - SKIER.1 as f32 - 60.0;
        self.things.retain(|thing| thing.y > behind);
    }

    fn advance(&mut self, dt: f32) {
        // The avalanche is a little slower than a skier going straight down,
        // and faster than one who turns.
        let straight = (150.0 + self.y / 40.0).min(420.0);
        let avalanche = (135.0 + self.y / 44.0).min(400.0);
        let mut down = 0.0;
        if self.fallen > 0.0 {
            self.fallen -= dt;
        } else {
            let turn = self.right as i32 - self.left as i32;
            down = if turn == 0 { straight } else { straight * 0.72 };
            self.x += turn as f32 * straight * 0.75 * dt;
            self.y += down * dt;
        }
        self.lead = (self.lead + (down - avalanche) * dt).min(400.0);
        if self.lead <= 0.0 {
            self.state = State::Buried;
            return;
        }
        for thing in &mut self.things {
            let (dx, dy) = (thing.x - self.x, thing.y - self.y);
            match thing.kind {
                Kind::Tree | Kind::Rock if !thing.passed && dx.abs() < 11.0 && dy.abs() < 7.0 => {
                    thing.passed = true;
                    self.fallen = FALL_TIME;
                }
                Kind::Gate if !thing.passed && dy < 0.0 => {
                    thing.passed = true;
                    if dx.abs() < 30.0 {
                        self.gates += 1;
                    }
                }
                _ => {}
            }
        }
        self.grow();
    }

    fn draw_thing(&self, c: &Canvas, thing: &Thing) {
        let x = SKIER.0 + (thing.x - self.x) as i32;
        let y = SKIER.1 + (thing.y - self.y) as i32;
        match thing.kind {
            Kind::Tree => {
                c.fill(x - 2, y - 4, x + 3, y + 5, theme::rgb(110, 72, 36));
                for (top, half) in [(y - 34, 8), (y - 26, 12), (y - 17, 16)] {
                    c.polygon(&[(x, top), (x + half, top + 16), (x - half, top + 16)], Some(PINE), Some(PINE_DARK));
                }
            }
            Kind::Rock => {
                c.ellipse(x, y - 2, 13, 8, Some(theme::rgb(150, 154, 162)), Some(theme::rgb(84, 88, 96)));
                c.ellipse(x - 4, y - 5, 4, 2, Some(theme::rgb(196, 200, 206)), None);
            }
            Kind::Gate => {
                let done = thing.passed && (thing.x - self.x).abs() < 30.0;
                for (pole, color) in [(x - 30, theme::rgb(220, 40, 40)), (x + 30, theme::rgb(40, 80, 220))] {
                    c.line(pole, y - 20, pole, y, theme::DARK, 1);
                    let color = if done { theme::rgb(40, 170, 60) } else { color };
                    c.polygon(&[(pole, y - 20), (pole + 10, y - 16), (pole, y - 12)], Some(color), None);
                }
            }
            Kind::Streak => c.line(x - 8, y, x + 8, y, theme::rgb(214, 226, 240), 1),
        }
    }

    fn draw_skier(&self, c: &Canvas) {
        let (x, y) = SKIER;
        let jacket = theme::rgb(0, 150, 170);
        if self.fallen > 0.0 {
            // Flat in the snow, skis crossed.
            c.line(x - 14, y - 6, x + 12, y + 4, theme::DARK, 2);
            c.line(x - 12, y + 5, x + 14, y - 5, theme::DARK, 2);
            c.ellipse(x, y, 8, 4, Some(jacket), Some(theme::DARK));
            c.ellipse(x + 10, y - 2, 3, 3, Some(theme::rgb(240, 200, 160)), Some(theme::DARK));
            return;
        }
        let lean = if self.state == State::Skiing { (self.right as i32 - self.left as i32) * 6 } else { 0 };
        c.line(x - 4 - lean, y - 10, x - 4 + lean, y + 10, theme::DARK, 2);
        c.line(x + 4 - lean, y - 10, x + 4 + lean, y + 10, theme::DARK, 2);
        c.polygon(&[(x - 5, y - 14), (x + 5, y - 14), (x + 6, y), (x - 6, y)], Some(jacket), Some(theme::DARK));
        c.ellipse(x, y - 18, 4, 4, Some(theme::rgb(240, 200, 160)), Some(theme::DARK));
        c.fill(x - 4, y - 23, x + 5, y - 19, theme::rgb(250, 170, 0));
        c.line(x - 6, y - 10, x - 11 - lean / 2, y + 2, theme::SHADOW, 1);
        c.line(x + 6, y - 10, x + 11 - lean / 2, y + 2, theme::SHADOW, 1);
    }

    fn draw_avalanche(&self, c: &Canvas) {
        let front = SKIER.1 - self.lead as i32;
        if front < -30 {
            return;
        }
        c.fill(0, 0, WIDTH, front.max(0), theme::rgb(226, 232, 242));
        let mut x = -10;
        let mut n = 0.0f32;
        while x < WIDTH + 20 {
            let bob = ((self.clock * 5.0 + n * 1.7).sin() * 5.0) as i32;
            c.ellipse(x, front + bob, 22, 16, Some(theme::HIGHLIGHT), Some(theme::rgb(170, 182, 200)));
            x += 30;
            n += 1.0;
        }
    }
}

impl Game for SnowDash {
    fn title(&self) -> &'static str {
        "Snow Dash"
    }

    fn size(&self) -> (i32, i32) {
        (WIDTH, SLOPE + PANEL)
    }

    fn menu(&self) -> Vec<(usize, &'static str)> {
        vec![(1, "&New run\tF2")]
    }

    fn command(&mut self, _id: usize) {
        self.reset();
    }

    fn interval(&self) -> u32 {
        16
    }

    fn key(&mut self, key: u32, down: bool) {
        match key {
            VK_LEFT => self.left = down,
            VK_RIGHT => self.right = down,
            VK_F2 if down => self.reset(),
            _ => {}
        }
        if down && self.state == State::Ready && matches!(key, VK_LEFT | VK_RIGHT | super::VK_SPACE) {
            self.state = State::Skiing;
            self.last = Instant::now();
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        self.clock += dt;
        if self.state == State::Skiing {
            self.advance(dt);
        }
    }

    fn paint(&mut self, c: &Canvas) {
        c.fill(0, 0, WIDTH, SLOPE, SNOW);
        // What is further up the slope is drawn first.
        let mut order: Vec<&Thing> = self.things.iter().collect();
        order.sort_by(|a, b| a.y.total_cmp(&b.y));
        let (behind, ahead): (Vec<&Thing>, Vec<&Thing>) = order.into_iter().partition(|thing| thing.y <= self.y);
        for thing in behind {
            self.draw_thing(c, thing);
        }
        self.draw_skier(c);
        for thing in ahead {
            self.draw_thing(c, thing);
        }
        self.draw_avalanche(c);

        let message = match self.state {
            State::Ready => Some("Left and right arrows steer. Press one to start."),
            State::Buried => Some("Buried by the avalanche! Press F2 for a new run."),
            State::Skiing => None,
        };
        if let Some(message) = message {
            let (l, t, r, b) = (40, SLOPE / 2 + 30, WIDTH - 40, SLOPE / 2 + 74);
            c.fill(l, t, r, b, theme::FACE);
            c.raised(l, t, r, b);
            c.text(message, (l, t, r, b), theme::TEXT, 13, true, Align::Center);
        }

        c.fill(0, SLOPE, WIDTH, SLOPE + PANEL, theme::FACE);
        c.raised(0, SLOPE, WIDTH, SLOPE + PANEL);
        let row = (10, SLOPE, WIDTH - 10, SLOPE + PANEL);
        c.text(&format!("Distance: {} m", (self.y / 10.0) as i32), row, theme::TEXT, 13, false, Align::Left);
        c.text(&format!("Gates: {}", self.gates), row, theme::TEXT, 13, false, Align::Center);
        let lead = (self.lead.max(0.0) / 10.0) as i32;
        let color = if lead < 10 { theme::rgb(192, 0, 0) } else { theme::TEXT };
        c.text(&format!("Avalanche: {lead} m behind"), row, color, 13, lead < 10, Align::Right);
    }
}
