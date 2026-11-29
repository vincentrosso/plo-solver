//! Preflop order of every starting hand by all-in equity against a random hand.
//! The tables in `data/` are made by `plo rank` and compiled in.
use crate::cards::{all_hands, mask, Rng};
use crate::eval::BoardEval;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The same key for all hands that differ only by swapping suits.
pub fn canonical(h: &[u8]) -> u64 {
    // Each suit becomes a 13-bit set of ranks; sorting the four sets removes the suit names.
    let mut s = [0u64; 4];
    for &c in h {
        s[(c % 4) as usize] |= 1 << (c / 4);
    }
    s.sort_unstable();
    s[0] | s[1] << 13 | s[2] << 26 | s[3] << 39
}

/// (one hand, number of suit versions) per class, in key order.
pub fn classes(n: usize) -> Vec<(u64, Vec<u8>, u32)> {
    let mut m: HashMap<u64, (Vec<u8>, u32)> = HashMap::new();
    for h in all_hands(n, 0) {
        let k = canonical(&h);
        m.entry(k).or_insert((h, 0)).1 += 1;
    }
    let mut v: Vec<_> = m.into_iter().map(|(k, (h, c))| (k, h, c)).collect();
    v.sort();
    v
}

/// Percentile (0 = best, scaled to 65535) per class: the content of a data file.
pub fn generate(n: usize, boards: usize, seed: u64) -> Vec<u8> {
    let cls = classes(n);
    const OPP: usize = 4;
    let chunks = 64;
    let score = (0..chunks)
        .into_par_iter()
        .map(|ch| {
            let mut rng = Rng(seed.wrapping_mul(1_000_003).wrapping_add(ch as u64));
            let mut s = vec![(0u32, 0u32); cls.len()];
            for _ in 0..boards.div_ceil(chunks) {
                let mut used = 0;
                let board: Vec<u8> = (0..5).map(|_| rng.deal(&mut used)).collect();
                let ev = BoardEval::new(&board);
                // Opponent pool shared by all classes: less noise between neighbours.
                let pool: Vec<(u64, u32)> = (0..64)
                    .map(|_| {
                        let mut u = used;
                        let o: Vec<u8> = (0..n).map(|_| rng.deal(&mut u)).collect();
                        (mask(&o), ev.hand(&o))
                    })
                    .collect();
                for (i, (_, h, _)) in cls.iter().enumerate() {
                    if mask(h) & used != 0 {
                        continue;
                    }
                    let (m, v) = (mask(h), ev.hand(h));
                    for &(om, ov) in pool.iter().filter(|o| o.0 & m == 0).take(OPP) {
                        s[i].0 += 1 + (v > ov) as u32 - (v < ov) as u32;
                        s[i].1 += 2;
                        debug_assert!(om & m == 0);
                    }
                }
            }
            s
        })
        .reduce(
            || vec![(0, 0); cls.len()],
            |mut a, b| {
                a.iter_mut().zip(b).for_each(|(x, y)| {
                    x.0 += y.0;
                    x.1 += y.1;
                });
                a
            },
        );
    let eq = |i: usize| score[i].0 as f64 / score[i].1.max(1) as f64;
    let mut order: Vec<usize> = (0..cls.len()).collect();
    order.sort_by(|&a, &b| eq(b).total_cmp(&eq(a)));
    let total: u64 = cls.iter().map(|c| c.2 as u64).sum();
    let mut out = vec![0u8; cls.len() * 2];
    let mut seen = 0u64;
    for i in order {
        let p = ((seen as f64 / total as f64) * 65535.0) as u16;
        out[i * 2..i * 2 + 2].copy_from_slice(&p.to_le_bytes());
        seen += cls[i].2 as u64;
    }
    out
}

/// Share of hands ranked better than each class (0.0 = the best hand).
pub fn percentiles(n: usize) -> Result<&'static HashMap<u64, f32>, String> {
    static T: [OnceLock<HashMap<u64, f32>>; 2] = [OnceLock::new(), OnceLock::new()];
    let raw: &[u8] = match n {
        4 => include_bytes!("../data/rank4.bin"),
        5 => include_bytes!("../data/rank5.bin"),
        _ => return Err("only 4 and 5 card hands have a ranking".into()),
    };
    if raw.is_empty() {
        return Err(format!("no ranking built in: run `plo rank {n} data/rank{n}.bin` and rebuild"));
    }
    Ok(T[n - 4].get_or_init(|| {
        let cls = classes(n);
        assert_eq!(cls.len() * 2, raw.len(), "ranking file does not match the hand classes");
        cls.iter()
            .zip(raw.chunks(2))
            .map(|(c, b)| (c.0, u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0))
            .collect()
    }))
}
