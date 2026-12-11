//! Klondike, the patience game: build four piles from ace to king, one per
//! suit. On the table, cards go down by one and alternate red and black.

use super::{Align, Canvas, Game, Mouse, Rng, VK_F2};
use crate::theme;

const CARD_W: i32 = 64;
const CARD_H: i32 = 88;
const GAP: i32 = 12;
const TOP: i32 = 12;
const TABLE_TOP: i32 = TOP + CARD_H + 16;
/// How much of a card shows under the next one: face down, face up.
const STEP_DOWN: i32 = 5;
const STEP_UP: i32 = 18;

const STOCK: usize = 0;
const WASTE: usize = 1;
const FOUNDATIONS: std::ops::Range<usize> = 2..6;
const TABLE: std::ops::Range<usize> = 6..13;

const FELT: u32 = theme::rgb(0, 112, 60);
const FELT_DARK: u32 = theme::rgb(0, 84, 44);
const RED: u32 = theme::rgb(208, 0, 0);
const SUITS: [&str; 4] = ["\u{2660}", "\u{2665}", "\u{2663}", "\u{2666}"];
const RANKS: [&str; 13] = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K"];

#[derive(Clone, Copy)]
struct Card {
    /// 1 (ace) to 13 (king).
    rank: u8,
    /// Spades, hearts, clubs, diamonds: odd ones are red.
    suit: u8,
    up: bool,
}

impl Card {
    fn red(&self) -> bool {
        self.suit % 2 == 1
    }
}

/// Cards being carried by the mouse.
struct Carry {
    from: usize,
    cards: Vec<Card>,
    /// Where on the first card it was taken hold of.
    grip: (i32, i32),
    at: (i32, i32),
}

pub struct Klondike {
    piles: Vec<Vec<Card>>,
    carry: Option<Carry>,
    rng: Rng,
}

/// How wide the table is drawn now; a wide window spreads the columns out.
static WIDE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The space between two columns, and between the table's edge and a column.
fn gap() -> i32 {
    let wide = WIDE.load(std::sync::atomic::Ordering::Relaxed);
    ((wide - 7 * CARD_W) / 8).max(GAP)
}

fn column_left(column: usize) -> i32 {
    gap() + column as i32 * (CARD_W + gap())
}

fn inside(x: i32, y: i32, left: i32, top: i32) -> bool {
    x >= left && x < left + CARD_W && y >= top && y < top + CARD_H
}

impl Klondike {
    pub fn new() -> Self {
        let mut game = Klondike { piles: Vec::new(), carry: None, rng: Rng::new() };
        game.deal();
        game
    }

    fn deal(&mut self) {
        let mut deck: Vec<Card> =
            (0..52).map(|n| Card { rank: n % 13 + 1, suit: n / 13, up: false }).collect();
        for last in (1..deck.len()).rev() {
            deck.swap(last, self.rng.below(last + 1));
        }
        self.piles = vec![Vec::new(); 13];
        for (column, pile) in TABLE.enumerate() {
            for _ in 0..=column {
                self.piles[pile].extend(deck.pop());
            }
            if let Some(top) = self.piles[pile].last_mut() {
                top.up = true;
            }
        }
        self.piles[STOCK] = deck;
        self.carry = None;
    }

    /// Top-left corner of a card in a pile.
    fn place(&self, pile: usize, index: usize) -> (i32, i32) {
        match pile {
            STOCK => (column_left(0), TOP),
            WASTE => (column_left(1), TOP),
            p if FOUNDATIONS.contains(&p) => (column_left(p + 1), TOP),
            p => {
                let above = &self.piles[p][..index.min(self.piles[p].len())];
                let down: i32 = above.iter().map(|card| if card.up { STEP_UP } else { STEP_DOWN }).sum();
                (column_left(p - TABLE.start), TABLE_TOP + down)
            }
        }
    }

    fn fits(&self, card: &Card, count: usize, pile: usize) -> bool {
        let top = self.piles[pile].last();
        if FOUNDATIONS.contains(&pile) {
            count == 1
                && match top {
                    None => card.rank == 1,
                    Some(top) => top.suit == card.suit && top.rank + 1 == card.rank,
                }
        } else if TABLE.contains(&pile) {
            match top {
                None => card.rank == 13,
                Some(top) => top.up && top.red() != card.red() && top.rank == card.rank + 1,
            }
        } else {
            false
        }
    }

    fn turn_top(&mut self, pile: usize) {
        if TABLE.contains(&pile) {
            if let Some(top) = self.piles[pile].last_mut() {
                top.up = true;
            }
        }
    }

    fn won(&self) -> bool {
        let mut homes = FOUNDATIONS;
        homes.all(|pile| self.piles[pile].len() == 13)
    }

    fn press(&mut self, x: i32, y: i32) {
        let (left, top) = self.place(STOCK, 0);
        if inside(x, y, left, top) {
            // Turn a card over, or start the stock again when it has run out.
            match self.piles[STOCK].pop() {
                Some(card) => self.piles[WASTE].push(Card { up: true, ..card }),
                None => {
                    let waste = std::mem::take(&mut self.piles[WASTE]);
                    self.piles[STOCK] = waste.into_iter().rev().map(|card| Card { up: false, ..card }).collect();
                }
            }
            return;
        }
        for pile in 1..self.piles.len() {
            for index in (0..self.piles[pile].len()).rev() {
                let (left, top) = self.place(pile, index);
                if !inside(x, y, left, top) {
                    continue;
                }
                // Only the top card of the upper piles, and face-up cards
                // with all that lies on them from the table.
                let top_card = index + 1 == self.piles[pile].len();
                if self.piles[pile][index].up && (top_card || TABLE.contains(&pile)) {
                    let cards = self.piles[pile].split_off(index);
                    self.carry = Some(Carry { from: pile, cards, grip: (x - left, y - top), at: (x, y) });
                }
                return;
            }
        }
    }

    fn release(&mut self) {
        let Some(carry) = self.carry.take() else { return };
        let centre = (carry.at.0 - carry.grip.0 + CARD_W / 2, carry.at.1 - carry.grip.1 + CARD_H / 2);
        let target = (FOUNDATIONS.start..TABLE.end).find(|&pile| {
            let (left, top) = self.place(pile, self.piles[pile].len().saturating_sub(1));
            let near_column = (centre.0 - (left + CARD_W / 2)).abs() <= (CARD_W + gap()) / 2;
            let near_row = if TABLE.contains(&pile) {
                centre.1 >= TABLE_TOP - CARD_H / 2
            } else {
                (centre.1 - (top + CARD_H / 2)).abs() <= CARD_H / 2 + GAP
            };
            pile != carry.from && near_column && near_row && self.fits(&carry.cards[0], carry.cards.len(), pile)
        });
        match target {
            Some(pile) => {
                self.piles[pile].extend(carry.cards);
                self.turn_top(carry.from);
            }
            None => self.piles[carry.from].extend(carry.cards),
        }
    }

    /// Send the top card under the pointer to its pile, if it fits there.
    fn send_home(&mut self, x: i32, y: i32) {
        let from = std::iter::once(WASTE).chain(TABLE).find(|&pile| {
            let count = self.piles[pile].len();
            count > 0 && {
                let (left, top) = self.place(pile, count - 1);
                inside(x, y, left, top)
            }
        });
        let Some(from) = from else { return };
        let card = *self.piles[from].last().expect("checked above");
        let mut homes = FOUNDATIONS;
        if let Some(home) = homes.find(|&pile| card.up && self.fits(&card, 1, pile)) {
            self.piles[from].pop();
            self.piles[home].push(card);
            self.turn_top(from);
        }
    }

    fn draw_card(&self, c: &Canvas, card: &Card, left: i32, top: i32) {
        let (right, bottom) = (left + CARD_W, top + CARD_H);
        c.round_rect(left, top, right, bottom, 8, Some(theme::HIGHLIGHT), Some(theme::DARK));
        if !card.up {
            c.round_rect(left + 4, top + 4, right - 4, bottom - 4, 4, Some(theme::SELECTION), None);
            c.logo(left + CARD_W / 2 - 12, top + CARD_H / 2 - 12, 24);
            return;
        }
        let color = if card.red() { RED } else { theme::DARK };
        let (rank, suit) = (RANKS[card.rank as usize - 1], SUITS[card.suit as usize]);
        c.text(rank, (left + 4, top + 2, left + 24, top + 18), color, 15, true, Align::Left);
        c.text(suit, (left + 20, top + 2, left + 36, top + 18), color, 15, false, Align::Left);
        c.text(suit, (left, top + 22, right, bottom - 4), color, 40, false, Align::Center);
    }
}

impl Game for Klondike {
    fn title(&self) -> &'static str {
        "Klondike"
    }

    fn size(&self) -> (i32, i32) {
        (GAP + 7 * (CARD_W + GAP), 452)
    }

    fn menu(&self) -> Vec<(usize, &'static str)> {
        vec![(1, "&Deal\tF2")]
    }

    fn command(&mut self, _id: usize) {
        self.deal();
    }

    fn margin(&self) -> u32 {
        FELT
    }

    fn spread(&mut self, shape: f32) -> (i32, i32) {
        let (width, height) = self.size();
        let wide = ((height as f32 * shape) as i32).max(width);
        let wide = if wide - width < 3 { width } else { wide };
        WIDE.store(wide, std::sync::atomic::Ordering::Relaxed);
        (wide, height)
    }

    fn interval(&self) -> u32 {
        1000
    }

    fn key(&mut self, key: u32, down: bool) {
        if key == VK_F2 && down {
            self.deal();
        }
    }

    fn mouse(&mut self, event: Mouse, x: i32, y: i32) {
        match event {
            Mouse::Down => self.press(x, y),
            Mouse::Move => {
                if let Some(carry) = &mut self.carry {
                    carry.at = (x, y);
                }
            }
            Mouse::Up => self.release(),
            Mouse::Double => self.send_home(x, y),
            Mouse::RightDown => {}
        }
    }

    fn paint(&mut self, c: &Canvas) {
        let (_, height) = self.size();
        let width = WIDE.load(std::sync::atomic::Ordering::Relaxed).max(self.size().0);
        c.fill(0, 0, width, height, FELT);
        for pile in 0..self.piles.len() {
            let (left, top) = self.place(pile, 0);
            let cards = &self.piles[pile];
            if cards.is_empty() {
                c.round_rect(left, top, left + CARD_W, top + CARD_H, 8, Some(FELT_DARK), None);
                if pile == STOCK {
                    c.ellipse(left + CARD_W / 2, top + CARD_H / 2, 16, 16, None, Some(FELT));
                } else if FOUNDATIONS.contains(&pile) {
                    c.text("A", (left, top, left + CARD_W, top + CARD_H), FELT, 28, true, Align::Center);
                }
            } else if TABLE.contains(&pile) {
                for (index, card) in cards.iter().enumerate() {
                    let (left, top) = self.place(pile, index);
                    self.draw_card(c, card, left, top);
                }
            } else {
                self.draw_card(c, &cards[cards.len() - 1], left, top);
            }
        }
        if let Some(carry) = &self.carry {
            for (index, card) in carry.cards.iter().enumerate() {
                let left = carry.at.0 - carry.grip.0;
                let top = carry.at.1 - carry.grip.1 + index as i32 * STEP_UP;
                self.draw_card(c, card, left, top);
            }
        }
        if self.won() {
            let (l, t, r, b) = (width / 2 - 130, height / 2 - 10, width / 2 + 130, height / 2 + 50);
            c.fill(l, t, r, b, theme::FACE);
            c.raised(l, t, r, b);
            c.text("You won! Press F2 to deal again.", (l, t, r, b), theme::TEXT, 14, true, Align::Center);
        }
    }
}
