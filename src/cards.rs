//! Cards are 0..52: `rank * 4 + suit`, rank 0 = deuce, 12 = ace.
pub const RANKS: &[u8; 13] = b"23456789TJQKA";
pub const SUITS: &[u8; 4] = b"cdhs";

pub fn rank_of(c: char) -> Option<u8> {
    RANKS.iter().position(|&r| r as char == c.to_ascii_uppercase()).map(|i| i as u8)
}

pub fn suit_of(c: char) -> Option<u8> {
    SUITS.iter().position(|&s| s as char == c).map(|i| i as u8)
}

pub fn parse_cards(s: &str) -> Result<Vec<u8>, String> {
    let ch: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    if ch.len() % 2 != 0 {
        return Err(format!("odd number of characters in cards '{s}'"));
    }
    let mut out = Vec::new();
    for p in ch.chunks(2) {
        let bad = || format!("bad card '{}{}' in '{s}'", p[0], p[1]);
        let c = rank_of(p[0]).ok_or_else(bad)? * 4 + suit_of(p[1]).ok_or_else(bad)?;
        if out.contains(&c) {
            return Err(format!("card '{}{}' repeated in '{s}'", p[0], p[1]));
        }
        out.push(c);
    }
    Ok(out)
}

pub fn show(cards: &[u8]) -> String {
    cards
        .iter()
        .flat_map(|&c| [RANKS[(c / 4) as usize] as char, SUITS[(c % 4) as usize] as char])
        .collect()
}

pub fn mask(cards: &[u8]) -> u64 {
    cards.iter().fold(0, |m, &c| m | 1u64 << c)
}

/// All `n`-card hands from the deck minus `dead`, cards descending.
pub fn all_hands(n: usize, dead: u64) -> Vec<Vec<u8>> {
    fn go(n: usize, below: u8, dead: u64, cur: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
        if cur.len() == n {
            out.push(cur.clone());
            return;
        }
        for c in (0..below).rev() {
            if dead >> c & 1 == 0 {
                cur.push(c);
                go(n, c, dead, cur, out);
                cur.pop();
            }
        }
    }
    let mut out = Vec::new();
    go(n, 52, dead, &mut Vec::new(), &mut out);
    out
}

/// Small deterministic generator (splitmix64), so every run is repeatable.
pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() as u128 * n as u128) >> 64) as usize
    }
    /// Uniform in (0, 1].
    pub fn unit(&mut self) -> f64 {
        ((self.next() >> 11) + 1) as f64 / (1u64 << 53) as f64
    }
    /// A random card not in `used`, which it is then added to.
    pub fn deal(&mut self, used: &mut u64) -> u8 {
        loop {
            let c = self.below(52) as u8;
            if *used >> c & 1 == 0 {
                *used |= 1u64 << c;
                return c;
            }
        }
    }
}
