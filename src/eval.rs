//! Hand strength. Omaha: exactly two cards from the hand and three from the board.

/// Strength of five cards; a bigger number is better, equal numbers tie.
pub fn eval5(c: [u8; 5]) -> u32 {
    let mut count = [0u8; 13];
    let mut bits = 0u32;
    for x in c {
        count[(x / 4) as usize] += 1;
        bits |= 1 << (x / 4);
    }
    let flush = c.iter().all(|x| x % 4 == c[0] % 4);
    let straight = if bits.count_ones() == 5 {
        let hi = 31 - bits.leading_zeros();
        if bits == 0b1_0000_0000_1111 {
            Some(3)
        } else if hi >= 4 && bits >> (hi - 4) == 0b11111 {
            Some(hi)
        } else {
            None
        }
    } else {
        None
    };
    if let Some(h) = straight {
        return (if flush { 8 } else { 4 }) << 20 | h;
    }
    // Kicker order: by how many of the rank, then by rank.
    let mut key = 0u32;
    let mut shape = [0u8; 5];
    let mut n = 0;
    for want in (1..=4).rev() {
        for r in (0..13).rev() {
            if count[r] == want {
                for _ in 0..want {
                    key = key << 4 | r as u32;
                }
                shape[n] = want;
                n += 1;
            }
        }
    }
    let cat = match (shape[0], shape[1]) {
        (4, _) => 7,
        (3, 2) => 6,
        _ if flush => 5,
        (3, _) => 3,
        (2, 2) => 2,
        (2, _) => 1,
        _ => 0,
    };
    cat << 20 | key
}

pub const CATEGORIES: [&str; 9] = [
    "high card", "pair", "two pair", "trips", "straight", "flush", "full house", "quads", "straight flush",
];

/// Best strength for every two hole cards on one five-card board.
pub struct BoardEval {
    pair: Vec<u32>,
}

impl BoardEval {
    pub fn new(board: &[u8]) -> Self {
        assert_eq!(board.len(), 5);
        let mut pair = vec![0; 52 * 52];
        for a in 1..52u8 {
            for b in 0..a {
                if board.contains(&a) || board.contains(&b) {
                    continue;
                }
                let mut best = 0;
                for i in 0..5 {
                    for j in i + 1..5 {
                        for k in j + 1..5 {
                            best = best.max(eval5([a, b, board[i], board[j], board[k]]));
                        }
                    }
                }
                pair[a as usize * 52 + b as usize] = best;
                pair[b as usize * 52 + a as usize] = best;
            }
        }
        BoardEval { pair }
    }

    pub fn hand(&self, h: &[u8]) -> u32 {
        let mut best = 0;
        for i in 1..h.len() {
            for j in 0..i {
                best = best.max(self.pair[h[i] as usize * 52 + h[j] as usize]);
            }
        }
        best
    }
}
