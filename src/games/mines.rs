//! Mines: clear the field without stepping on a mine. A number tells how
//! many of the eight cells around it hold one.

use std::time::Instant;

use super::{Align, Canvas, Game, Mouse, Rng, VK_F2};
use crate::theme;

const CELL: i32 = 18;
const MARGIN: i32 = 10;
const HEADER: i32 = 36;
const FIELD_TOP: i32 = MARGIN + HEADER + 8;
const BUTTON: i32 = 26;

const NEW: usize = 1;
const BEGINNER: usize = 2;
const INTERMEDIATE: usize = 3;
const EXPERT: usize = 4;

const NUMBER_COLORS: [u32; 8] = [
    theme::rgb(0, 0, 255),
    theme::rgb(0, 128, 0),
    theme::rgb(255, 0, 0),
    theme::rgb(0, 0, 128),
    theme::rgb(128, 0, 0),
    theme::rgb(0, 128, 128),
    theme::rgb(0, 0, 0),
    theme::rgb(128, 128, 128),
];

#[derive(Clone, Copy, Default)]
struct Cell {
    mine: bool,
    open: bool,
    flag: bool,
    near: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    Playing,
    Won,
    Lost,
}

pub struct Mines {
    columns: i32,
    rows: i32,
    mines: i32,
    cells: Vec<Cell>,
    state: State,
    started: Instant,
    seconds: u64,
    /// The mine that was stepped on.
    blast: Option<usize>,
    rng: Rng,
}

impl Mines {
    pub fn new() -> Self {
        let mut game = Mines {
            columns: 9,
            rows: 9,
            mines: 10,
            cells: Vec::new(),
            state: State::Ready,
            started: Instant::now(),
            seconds: 0,
            blast: None,
            rng: Rng::new(),
        };
        game.reset();
        game
    }

    fn reset(&mut self) {
        self.cells = vec![Cell::default(); (self.columns * self.rows) as usize];
        self.state = State::Ready;
        self.seconds = 0;
        self.blast = None;
    }

    fn neighbours(&self, index: usize) -> Vec<usize> {
        let (x, y) = (index as i32 % self.columns, index as i32 / self.columns);
        let mut found = Vec::with_capacity(8);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (nx, ny) = (x + dx, y + dy);
                if (dx, dy) != (0, 0) && nx >= 0 && ny >= 0 && nx < self.columns && ny < self.rows {
                    found.push((ny * self.columns + nx) as usize);
                }
            }
        }
        found
    }

    /// Lay the mines once the first cell is chosen, so that it is never one.
    fn lay(&mut self, first: usize) {
        let mut safe = self.neighbours(first);
        safe.push(first);
        let mut left = self.mines;
        while left > 0 {
            let at = self.rng.below(self.cells.len());
            if !self.cells[at].mine && !safe.contains(&at) {
                self.cells[at].mine = true;
                left -= 1;
            }
        }
        for index in 0..self.cells.len() {
            self.cells[index].near = self.neighbours(index).iter().filter(|&&n| self.cells[n].mine).count() as u8;
        }
    }

    fn open(&mut self, index: usize) {
        let mut todo = vec![index];
        while let Some(at) = todo.pop() {
            let cell = self.cells[at];
            if cell.open || cell.flag {
                continue;
            }
            self.cells[at].open = true;
            if cell.mine {
                self.state = State::Lost;
                self.blast = Some(at);
                return;
            }
            if cell.near == 0 {
                todo.extend(self.neighbours(at));
            }
        }
    }

    fn click(&mut self, index: usize) {
        if self.state == State::Ready {
            self.lay(index);
            self.state = State::Playing;
            self.started = Instant::now();
        }
        if self.state != State::Playing {
            return;
        }
        let cell = self.cells[index];
        if cell.open && cell.near > 0 {
            // A number whose mines are all flagged opens the rest around it.
            let around = self.neighbours(index);
            if around.iter().filter(|&&n| self.cells[n].flag).count() == cell.near as usize {
                for n in around {
                    if self.state == State::Playing {
                        self.open(n);
                    }
                }
            }
        } else {
            self.open(index);
        }
        let closed = self.cells.iter().filter(|c| !c.open).count() as i32;
        if self.state == State::Playing && closed == self.mines {
            self.state = State::Won;
            for cell in &mut self.cells {
                cell.flag = cell.mine;
            }
        }
    }

    fn cell_at(&self, x: i32, y: i32) -> Option<usize> {
        let (cx, cy) = ((x - MARGIN).div_euclid(CELL), (y - FIELD_TOP).div_euclid(CELL));
        (cx >= 0 && cy >= 0 && cx < self.columns && cy < self.rows).then_some((cy * self.columns + cx) as usize)
    }

    fn button(&self) -> (i32, i32) {
        ((self.size().0 - BUTTON) / 2, MARGIN + (HEADER - BUTTON) / 2)
    }
}

impl Game for Mines {
    fn title(&self) -> &'static str {
        "Mines"
    }

    fn size(&self) -> (i32, i32) {
        (self.columns * CELL + 2 * MARGIN, FIELD_TOP + self.rows * CELL + MARGIN)
    }

    fn menu(&self) -> Vec<(usize, &'static str)> {
        vec![
            (NEW, "&New\tF2"),
            (0, ""),
            (BEGINNER, "&Beginner"),
            (INTERMEDIATE, "&Intermediate"),
            (EXPERT, "&Expert"),
        ]
    }

    fn command(&mut self, id: usize) {
        let field = match id {
            BEGINNER => Some((9, 9, 10)),
            INTERMEDIATE => Some((16, 16, 40)),
            EXPERT => Some((30, 16, 99)),
            _ => None,
        };
        if let Some((columns, rows, mines)) = field {
            (self.columns, self.rows, self.mines) = (columns, rows, mines);
        }
        self.reset();
    }

    fn interval(&self) -> u32 {
        250
    }

    fn tick(&mut self) {
        if self.state == State::Playing {
            self.seconds = self.started.elapsed().as_secs().min(999);
        }
    }

    fn key(&mut self, key: u32, down: bool) {
        if key == VK_F2 && down {
            self.reset();
        }
    }

    fn mouse(&mut self, event: Mouse, x: i32, y: i32) {
        match event {
            Mouse::Down | Mouse::Double => {
                let (left, top) = self.button();
                if x >= left && x < left + BUTTON && y >= top && y < top + BUTTON {
                    self.reset();
                } else if let Some(index) = self.cell_at(x, y) {
                    self.click(index);
                }
            }
            Mouse::RightDown => {
                if let (Some(index), State::Ready | State::Playing) = (self.cell_at(x, y), self.state) {
                    if !self.cells[index].open {
                        self.cells[index].flag = !self.cells[index].flag;
                    }
                }
            }
            _ => {}
        }
    }

    fn paint(&mut self, c: &Canvas) {
        let (width, height) = self.size();
        c.fill(0, 0, width, height, theme::FACE);
        c.raised(0, 0, width, height);

        // The header: mines left, a button for a new game, seconds played.
        c.sunken(MARGIN - 2, MARGIN - 2, width - MARGIN + 2, MARGIN + HEADER + 2);
        let flags = self.cells.iter().filter(|cell| cell.flag).count() as i32;
        let counter = |left: i32, value: i64| {
            let (top, bottom) = (MARGIN + 5, MARGIN + HEADER - 5);
            c.fill(left, top, left + 44, bottom, theme::DARK);
            c.text(&format!("{value:03}"), (left, top, left + 42, bottom), theme::rgb(255, 0, 0), 22, true, Align::Right);
        };
        counter(MARGIN + 5, (self.mines - flags).max(-99) as i64);
        counter(width - MARGIN - 49, self.seconds as i64);
        let (left, top) = self.button();
        c.raised(left, top, left + BUTTON, top + BUTTON);
        match self.state {
            State::Won => c.text("\u{2714}", (left, top, left + BUTTON, top + BUTTON), theme::rgb(0, 128, 0), 16, true, Align::Center),
            State::Lost => c.text("\u{2716}", (left, top, left + BUTTON, top + BUTTON), theme::rgb(192, 0, 0), 16, true, Align::Center),
            _ => c.logo(left + 5, top + 5, 16),
        }

        // The field.
        let field_right = MARGIN + self.columns * CELL;
        let field_bottom = FIELD_TOP + self.rows * CELL;
        c.sunken(MARGIN - 2, FIELD_TOP - 2, field_right + 2, field_bottom + 2);
        let over = matches!(self.state, State::Won | State::Lost);
        for (index, cell) in self.cells.iter().enumerate() {
            let l = MARGIN + (index as i32 % self.columns) * CELL;
            let t = FIELD_TOP + (index as i32 / self.columns) * CELL;
            let (r, b) = (l + CELL, t + CELL);
            let shown_mine = cell.mine && self.state == State::Lost && !cell.flag;
            if cell.open || shown_mine {
                if self.blast == Some(index) {
                    c.fill(l, t, r, b, theme::rgb(255, 0, 0));
                }
                c.fill(l, t, r, t + 1, theme::SHADOW);
                c.fill(l, t, l + 1, b, theme::SHADOW);
                if cell.mine {
                    let (cx, cy) = (l + CELL / 2, t + CELL / 2);
                    c.line(cx - 6, cy, cx + 6, cy, theme::DARK, 1);
                    c.line(cx, cy - 6, cx, cy + 6, theme::DARK, 1);
                    c.ellipse(cx, cy, 4, 4, Some(theme::DARK), Some(theme::DARK));
                    c.fill(cx - 2, cy - 2, cx, cy, theme::HIGHLIGHT);
                } else if cell.near > 0 {
                    let color = NUMBER_COLORS[cell.near as usize - 1];
                    c.text(&cell.near.to_string(), (l + 1, t + 1, r, b), color, 15, true, Align::Center);
                }
                continue;
            }
            c.raised(l, t, r, b);
            if cell.flag {
                c.line(l + 9, t + 4, l + 9, t + 13, theme::DARK, 1);
                c.fill(l + 5, t + 13, l + 13, t + 14, theme::DARK);
                c.polygon(&[(l + 9, t + 3), (l + 9, t + 9), (l + 4, t + 6)], Some(theme::rgb(255, 0, 0)), None);
                if over && !cell.mine {
                    // A flag on a cell that had no mine.
                    c.line(l + 3, t + 3, r - 3, b - 3, theme::DARK, 2);
                    c.line(r - 4, t + 3, l + 2, b - 3, theme::DARK, 2);
                }
            }
        }
    }
}
