use crate::cards::parse_cards;
use serde::Deserialize;

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Hole cards per player: 4 or 5.
    #[serde(default = "d_cards")]
    pub cards: usize,
    /// Three, four or five cards: solve from the flop, turn or river.
    pub board: String,
    pub pot: f32,
    /// Chips behind for each player.
    pub stack: f32,
    pub oop: String,
    pub ip: String,
    #[serde(default)]
    pub flop: Sizes,
    #[serde(default)]
    pub turn: Sizes,
    #[serde(default)]
    pub river: Sizes,
    /// Most bets plus raises on one street.
    #[serde(default = "d_raises")]
    pub max_raises: usize,
    /// A bet that leaves less than this share of the stack behind becomes all-in, if pot limit allows it.
    #[serde(default = "d_allin")]
    pub allin_threshold: f32,
    /// Share of the pot, e.g. 0.05.
    #[serde(default)]
    pub rake: f32,
    /// Most rake taken; 0 = no cap.
    #[serde(default)]
    pub rake_cap: f32,
    /// Keep at most this many hands per range; 0 = all of them (exact).
    #[serde(default)]
    pub max_hands: usize,
    #[serde(default)]
    pub seed: u64,
    #[serde(default = "d_iters")]
    pub iterations: usize,
    /// Stop when exploitability is at or below this percent of the pot.
    #[serde(default = "d_target")]
    pub target: f32,
    /// Refuse to start above this.
    #[serde(default = "d_mem")]
    pub max_memory_gb: f64,
}

fn d_cards() -> usize { 4 }
fn d_raises() -> usize { 3 }
fn d_allin() -> f32 { 0.1 }
fn d_iters() -> usize { 500 }
fn d_target() -> f32 { 0.5 }
fn d_mem() -> f64 { 6.0 }

/// Sizes in percent of the pot; pot limit caps them at 100.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields, default)]
pub struct Sizes {
    pub bet: Vec<f32>,
    pub raise: Vec<f32>,
}

impl Default for Sizes {
    fn default() -> Self {
        Sizes { bet: vec![100.0], raise: vec![100.0] }
    }
}

impl Config {
    pub fn board_cards(&self) -> Result<Vec<u8>, String> {
        parse_cards(&self.board)
    }

    pub fn check(&self) -> Result<(), String> {
        let b = self.board_cards()?;
        if !(4..=5).contains(&self.cards) {
            return Err("cards must be 4 or 5".into());
        }
        if !(3..=5).contains(&b.len()) {
            return Err("board must be 3, 4 or 5 cards".into());
        }
        // Written so that NaN fails too.
        let finite_pos = |x: f32| x.is_finite() && x > 0.0;
        if !finite_pos(self.pot) || !(self.stack.is_finite() && self.stack >= 0.0) {
            return Err("pot must be above 0 and stack at least 0".into());
        }
        if !(0.0..1.0).contains(&self.rake) || !(self.rake_cap >= 0.0) {
            return Err("rake must be 0 to 1 and rake_cap at least 0".into());
        }
        if !(0.0..1.0).contains(&self.allin_threshold) {
            return Err("allin_threshold must be 0 to 1".into());
        }
        if self.iterations == 0 {
            return Err("iterations must be at least 1".into());
        }
        for s in [&self.flop, &self.turn, &self.river] {
            if s.bet.iter().chain(&s.raise).any(|&x| !(x > 0.0 && x <= 100.0)) {
                return Err("sizes are percent of the pot, above 0 and at most 100 (pot limit)".into());
            }
        }
        Ok(())
    }
}
