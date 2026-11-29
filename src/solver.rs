//! Discounted CFR over whole ranges, with exact card removal.
//!
//! The weight of opponent hands that share no card with mine is, by inclusion-exclusion, the sum
//! over every subset S of my cards of (-1)^|S| * weight(opponent hands containing S). Walking the
//! hands from weakest to strongest keeps those sums for "opponent hands I beat", so a showdown
//! costs about 16 (PLO4) or 32 (PLO5) steps per hand instead of one step per pair of hands.
use crate::cards::{mask, show};
use crate::config::Config;
use crate::eval::BoardEval;
use crate::range::{self, Combo};
use crate::tree::{Act, Build, Node};
use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Train(usize),
    /// Both players follow the average strategy.
    Average,
    /// The hero plays a best response to the average strategy.
    Best,
}

/// Hands of one player sorted by strength on one board: (strength, hand number).
type Order = Vec<(u32, u32)>;

pub struct Game {
    pub cfg: Config,
    pub hands: [Vec<Combo>; 2],
    weights: [Vec<f32>; 2],
    /// Per player, per hand: ids of the subsets that also occur in the other range.
    subs: [Vec<u32>; 2],
    start: [Vec<usize>; 2],
    /// (-1)^|S| by subset id.
    sign: Vec<f64>,
    tables: Vec<[Order; 2]>,
}

pub struct Solver {
    pub game: Game,
    pub root: Node,
    pub nodes: usize,
    pub bytes: f64,
    pub iteration: usize,
    /// True when either range was cut down by max_hands.
    pub sampled: bool,
    /// Total weight of compatible hand pairs.
    norm: f64,
}

pub struct Gap {
    pub ev: [f64; 2],
    /// Average gain per player from a perfect counter-strategy, in chips.
    pub exploitability: f64,
}

fn subsets(cards: &[u8]) -> impl Iterator<Item = u64> + '_ {
    (1u32..1 << cards.len()).map(move |b| {
        cards.iter().enumerate().filter(|(i, _)| b >> i & 1 == 1).fold(0u64, |m, (_, &c)| m | 1u64 << c)
    })
}

impl Game {
    fn new(cfg: Config, hands: [Vec<Combo>; 2]) -> Game {
        let mut ids: HashMap<u64, u32> = HashMap::new();
        for c in &hands[0] {
            for s in subsets(&c.cards) {
                ids.insert(s, u32::MAX);
            }
        }
        let mut sign = Vec::new();
        for c in &hands[1] {
            for s in subsets(&c.cards) {
                if let Some(id) = ids.get_mut(&s) {
                    if *id == u32::MAX {
                        *id = sign.len() as u32;
                        sign.push(if s.count_ones() % 2 == 1 { -1.0 } else { 1.0 });
                    }
                }
            }
        }
        let index = |h: &[Combo]| {
            let (mut v, mut st) = (Vec::new(), vec![0]);
            for c in h {
                v.extend(subsets(&c.cards).filter_map(|s| ids.get(&s).copied().filter(|&i| i != u32::MAX)));
                st.push(v.len());
            }
            (v, st)
        };
        let (s0, p0) = index(&hands[0]);
        let (s1, p1) = index(&hands[1]);
        let weights = [0, 1].map(|p: usize| hands[p].iter().map(|c| c.weight).collect::<Vec<f32>>());
        Game { cfg, hands, weights, subs: [s0, s1], start: [p0, p1], sign, tables: vec![] }
    }

    fn ids(&self, p: usize, h: usize) -> &[u32] {
        &self.subs[p][self.start[p][h]..self.start[p][h + 1]]
    }

    fn add(&self, p: usize, h: usize, w: f32, sum: &mut [f64], total: &mut f64) {
        if w != 0.0 {
            *total += w as f64;
            for &i in self.ids(p, h) {
                sum[i as usize] += self.sign[i as usize] * w as f64;
            }
        }
    }

    fn read(&self, p: usize, h: usize, sum: &[f64], total: f64) -> f64 {
        self.ids(p, h).iter().fold(total, |t, &i| t + sum[i as usize])
    }

    /// For every hero hand: weight of opponent hands that share no card with it.
    fn compatible(&self, hero: usize, opp: &[f32]) -> Vec<f64> {
        let mut sum = vec![0.0; self.sign.len()];
        let mut total = 0.0;
        for (h, &w) in opp.iter().enumerate() {
            self.add(1 - hero, h, w, &mut sum, &mut total);
        }
        (0..self.hands[hero].len()).map(|h| self.read(hero, h, &sum, total)).collect()
    }

    fn after_rake(&self, put: [f32; 2]) -> f64 {
        // An uncalled bet goes back unraked.
        let called = put[0].min(put[1]) as f64;
        let pot = self.cfg.pot as f64 + 2.0 * called;
        let mut rake = pot * self.cfg.rake as f64;
        if self.cfg.rake_cap > 0.0 {
            rake = rake.min(self.cfg.rake_cap as f64);
        }
        self.cfg.pot as f64 + put[0] as f64 + put[1] as f64 - rake
    }

    fn showdown(&self, hero: usize, put: [f32; 2], table: usize, opp: &[f32]) -> Vec<f32> {
        let pot = self.after_rake(put);
        let mine = put[hero] as f64;
        let (win, tie, lose) = (pot - mine, pot / 2.0 - mine, -mine);
        let t = &self.tables[table];
        let (ho, oo) = (&t[hero], &t[1 - hero]);
        let mut sum = vec![0.0; self.sign.len()];
        let mut total = 0.0;
        let mut beat = vec![0.0f64; ho.len()];
        let mut upto = vec![0.0f64; ho.len()];
        let (mut j, mut i) = (0, 0);
        while i < ho.len() {
            let v = ho[i].0;
            let mut end = i;
            while end < ho.len() && ho[end].0 == v {
                end += 1;
            }
            while j < oo.len() && oo[j].0 < v {
                let h = oo[j].1 as usize;
                self.add(1 - hero, h, opp[h], &mut sum, &mut total);
                j += 1;
            }
            for k in i..end {
                beat[k] = self.read(hero, ho[k].1 as usize, &sum, total);
            }
            while j < oo.len() && oo[j].0 == v {
                let h = oo[j].1 as usize;
                self.add(1 - hero, h, opp[h], &mut sum, &mut total);
                j += 1;
            }
            for k in i..end {
                upto[k] = self.read(hero, ho[k].1 as usize, &sum, total);
            }
            i = end;
        }
        for &(_, h) in &oo[j..] {
            self.add(1 - hero, h as usize, opp[h as usize], &mut sum, &mut total);
        }
        let mut out = vec![0.0; self.hands[hero].len()];
        for (k, &(_, h)) in ho.iter().enumerate() {
            let all = self.read(hero, h as usize, &sum, total);
            out[h as usize] = (win * beat[k] + tie * (upto[k] - beat[k]) + lose * (all - upto[k])) as f32;
        }
        out
    }

    /// Value of every hero hand at `node`, weighted by the opponent's reach.
    fn walk(&self, node: &mut Node, hero: usize, mine: &[f32], opp: &[f32], mode: Mode) -> Vec<f32> {
        match node {
            Node::Fold { winner, put } => {
                let v = if *winner == hero { self.after_rake(*put) - put[hero] as f64 } else { -(put[hero] as f64) };
                self.compatible(hero, opp).into_iter().map(|c| (c * v) as f32).collect()
            }
            Node::Showdown { put, table, .. } => self.showdown(hero, *put, *table, opp),
            Node::Chance { kids, dealt } => {
                let p = 1.0 / (52 - *dealt - 2 * self.cfg.cards) as f32;
                let n = self.hands[hero].len();
                kids.par_iter_mut()
                    .map(|(c, kid)| {
                        let cut = |r: &[f32], pl: usize| -> Vec<f32> {
                            r.iter().zip(&self.hands[pl]).map(|(&w, h)| if h.mask >> *c & 1 == 1 { 0.0 } else { w }).collect()
                        };
                        let mut v = self.walk(kid, hero, &cut(mine, hero), &cut(opp, 1 - hero), mode);
                        for (x, h) in v.iter_mut().zip(&self.hands[hero]) {
                            *x = if h.mask >> *c & 1 == 1 { 0.0 } else { *x * p };
                        }
                        v
                    })
                    .reduce(|| vec![0.0; n], add)
            }
            Node::Act(a) => {
                let (na, nh) = (a.actions.len(), self.hands[a.player].len());
                let sig = if let Mode::Train(_) = mode { normalize(&a.regret, na, nh) } else { normalize(&a.strat, na, nh) };
                let acting = a.player == hero;
                let vals: Vec<Vec<f32>> = a
                    .kids
                    .par_iter_mut()
                    .enumerate()
                    .map(|(k, kid)| {
                        let r: Vec<f32> =
                            if acting { mine } else { opp }.iter().zip(&sig[k * nh..]).map(|(x, s)| x * s).collect();
                        if acting {
                            self.walk(kid, hero, &r, opp, mode)
                        } else {
                            self.walk(kid, hero, mine, &r, mode)
                        }
                    })
                    .collect();
                if !acting {
                    return vals.into_iter().reduce(add).unwrap();
                }
                if mode == Mode::Best {
                    let mut it = vals.into_iter();
                    let mut best = it.next().unwrap();
                    for v in it {
                        best.iter_mut().zip(v).for_each(|(b, x)| *b = b.max(x));
                    }
                    return best;
                }
                let mut ev = vec![0.0f32; nh];
                for k in 0..na {
                    for h in 0..nh {
                        ev[h] += sig[k * nh + h] * vals[k][h];
                    }
                }
                if let Mode::Train(t) = mode {
                    let (t, ta) = (t as f32, (t as f32).powf(1.5));
                    let (pos, neg, avg) = (ta / (ta + 1.0), 0.5, (t / (t + 1.0)).powi(2));
                    for k in 0..na {
                        for h in 0..nh {
                            let i = k * nh + h;
                            let r = a.regret[i] + vals[k][h] - ev[h];
                            a.regret[i] = r * if r > 0.0 { pos } else { neg };
                            a.strat[i] = (a.strat[i] + sig[i] * mine[h]) * avg;
                        }
                    }
                }
                ev
            }
        }
    }
}

fn add(mut a: Vec<f32>, b: Vec<f32>) -> Vec<f32> {
    a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
    a
}

/// Positive parts scaled to sum to 1 per hand; uniform where there are none.
fn normalize(v: &[f32], na: usize, nh: usize) -> Vec<f32> {
    let mut s = vec![0.0f32; nh];
    for k in 0..na {
        for h in 0..nh {
            s[h] += v[k * nh + h].max(0.0);
        }
    }
    let mut out = vec![1.0 / na as f32; na * nh];
    for k in 0..na {
        for h in 0..nh {
            if s[h] > 1e-30 {
                out[k * nh + h] = v[k * nh + h].max(0.0) / s[h];
            }
        }
    }
    out
}

fn dot(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(&x, &y)| x as f64 * y as f64).sum()
}

impl Solver {
    pub fn new(cfg: Config) -> Result<Solver, String> {
        cfg.check()?;
        let board = mask(&cfg.board_cards()?);
        let sampled = std::cell::Cell::new(false);
        // Different seeds, so that two equal ranges do not get the same sample.
        let get = |text: &str, seed: u64| -> Result<Vec<Combo>, String> {
            let full = range::parse(text, cfg.cards, board)?;
            sampled.set(sampled.get() || cfg.max_hands > 0 && full.len() > cfg.max_hands);
            Ok(range::sample(full, cfg.max_hands, seed))
        };
        let hands = [get(&cfg.oop, cfg.seed.wrapping_mul(2))?, get(&cfg.ip, cfg.seed.wrapping_mul(2).wrapping_add(1))?];
        let mut b = Build::new(&cfg, [hands[0].len(), hands[1].len()]);
        let mut root = b.root(board);
        if b.too_big {
            return Err(format!(
                "needs more than {} GB with {} and {} hands; set max_hands, use fewer sizes, or raise max_memory_gb",
                cfg.max_memory_gb, hands[0].len(), hands[1].len()
            ));
        }
        let (nodes, bytes) = (b.nodes, b.bytes());
        let mut boards: HashMap<u64, usize> = HashMap::new();
        index_boards(&mut root, &mut boards);
        let order_bytes = boards.len() as f64 * 8.0 * (hands[0].len() + hands[1].len()) as f64;
        if bytes + order_bytes > cfg.max_memory_gb * 1e9 {
            return Err(format!(
                "needs about {:.1} GB; set max_hands, use fewer sizes, or raise max_memory_gb",
                (bytes + order_bytes) / 1e9
            ));
        }
        let mut game = Game::new(cfg, hands);
        let mut list: Vec<(usize, u64)> = boards.into_iter().map(|(m, i)| (i, m)).collect();
        list.sort_unstable();
        game.tables = list
            .into_par_iter()
            .map(|(_, m)| {
                let b: Vec<u8> = (0..52).filter(|&c| m >> c & 1 == 1).collect();
                let ev = BoardEval::new(&b);
                [0, 1].map(|p: usize| {
                    let mut v: Order = (game.hands[p].iter().enumerate())
                        .filter(|(_, h)| h.mask & m == 0)
                        .map(|(i, h)| (ev.hand(&h.cards), i as u32))
                        .collect();
                    v.sort_unstable();
                    v
                })
            })
            .collect();
        let comp = game.compatible(0, &game.weights[1]);
        let norm: f64 = game.weights[0].iter().zip(&comp).map(|(&w, c)| w as f64 * c).sum();
        if norm < 1e-6 {
            return Err("every pair of hands from the two ranges shares a card".into());
        }
        allocate(&mut root, [game.hands[0].len(), game.hands[1].len()]);
        Ok(Solver { game, root, nodes, bytes: bytes + order_bytes, iteration: 0, sampled: sampled.get(), norm })
    }

    pub fn step(&mut self) {
        self.iteration += 1;
        for p in 0..2 {
            let g = &self.game;
            g.walk(&mut self.root, p, &g.weights[p], &g.weights[1 - p], Mode::Train(self.iteration));
        }
    }

    fn value(&mut self, p: usize, mode: Mode) -> Vec<f32> {
        let g = &self.game;
        g.walk(&mut self.root, p, &g.weights[p], &g.weights[1 - p], mode)
    }

    pub fn gap(&mut self) -> Gap {
        let mut ev = [0.0; 2];
        let mut gain = 0.0;
        for p in 0..2 {
            let a = self.value(p, Mode::Average);
            let b = self.value(p, Mode::Best);
            ev[p] = dot(&self.game.weights[p], &a) / self.norm;
            gain += dot(&self.game.weights[p], &b) / self.norm - ev[p];
        }
        Gap { ev, exploitability: gain / 2.0 }
    }

    /// Run until the target or the iteration limit; `report(iteration, gap)` at each check.
    pub fn run(&mut self, every: usize, mut report: impl FnMut(usize, &Gap)) -> Gap {
        loop {
            self.step();
            let done = self.iteration >= self.game.cfg.iterations;
            if done || self.iteration % every.max(1) == 0 {
                let g = self.gap();
                report(self.iteration, &g);
                if done || g.exploitability <= (self.game.cfg.target * self.game.cfg.pot / 100.0) as f64 {
                    return g;
                }
            }
        }
    }

    /// Strategies for the first street, and the value of every hand at the root.
    pub fn export(&mut self) -> Value {
        let g = self.gap();
        let mut hand_ev = Vec::new();
        for p in 0..2 {
            let v = self.value(p, Mode::Average);
            let c = self.game.compatible(p, &self.game.weights[1 - p]);
            let m: serde_json::Map<String, Value> = (self.game.hands[p].iter().enumerate())
                .filter(|(i, _)| c[*i] > 1e-6)
                .map(|(i, h)| (show(&h.cards), json!(round(v[i] as f64 / c[i]))))
                .collect();
            hand_ev.push(m);
        }
        let mut nodes = Vec::new();
        if let Node::Act(a) = &self.root {
            self.export_node(a, "", &self.game.weights[0], &self.game.weights[1], &mut nodes);
        }
        let cfg = &self.game.cfg;
        json!({
            "format": "plo-solver/1", "cards": cfg.cards, "board": cfg.board, "pot": cfg.pot, "stack": cfg.stack,
            "sampled": self.sampled,
            "hands": [self.game.hands[0].len(), self.game.hands[1].len()],
            "iterations": self.iteration,
            "exploitability_pct_pot": round(g.exploitability / cfg.pot as f64 * 100.0),
            "ev": {"oop": round(g.ev[0]), "ip": round(g.ev[1])},
            "hand_ev": {"oop": hand_ev[0], "ip": hand_ev[1]},
            "nodes": nodes,
        })
    }

    fn export_node(&self, a: &Act, path: &str, r0: &[f32], r1: &[f32], out: &mut Vec<Value>) {
        let g = &self.game;
        let (na, nh) = (a.actions.len(), g.hands[a.player].len());
        let sig = normalize(&a.strat, na, nh);
        let (mine, opp) = if a.player == 0 { (r0, r1) } else { (r1, r0) };
        let comp = g.compatible(a.player, opp);
        let w: Vec<f64> = mine.iter().zip(&comp).map(|(&m, &c)| m as f64 * c).collect();
        let tot: f64 = w.iter().sum();
        let freq: Vec<f64> = (0..na)
            .map(|k| if tot > 0.0 { (0..nh).map(|h| w[h] * sig[k * nh + h] as f64).sum::<f64>() / tot } else { 0.0 })
            .collect();
        let names: Vec<String> = a.actions.iter().map(|x| x.to_string()).collect();
        let top = mine.iter().cloned().fold(0.0, f32::max) * 1e-3;
        let hands: serde_json::Map<String, Value> = (0..nh)
            .filter(|&h| mine[h] > top)
            .map(|h| (show(&g.hands[a.player][h].cards), json!((0..na).map(|k| round(sig[k * nh + h] as f64)).collect::<Vec<_>>())))
            .collect();
        out.push(json!({
            "path": path, "player": (if a.player == 0 { "oop" } else { "ip" }),
            "pot": g.cfg.pot + a.put[0] + a.put[1],
            "reach": round(tot / self.norm),
            "actions": names, "frequency": freq.into_iter().map(round).collect::<Vec<_>>(), "strategy": hands,
        }));
        for (k, kid) in a.kids.iter().enumerate() {
            if let Node::Act(n) = kid {
                let next: Vec<f32> = mine.iter().zip(&sig[k * nh..]).map(|(x, s)| x * s).collect();
                let p = if path.is_empty() { names[k].clone() } else { format!("{path} / {}", names[k]) };
                if a.player == 0 {
                    self.export_node(n, &p, &next, r1, out)
                } else {
                    self.export_node(n, &p, r0, &next, out)
                }
            }
        }
    }
}

fn round(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

fn index_boards(n: &mut Node, m: &mut HashMap<u64, usize>) {
    match n {
        Node::Showdown { board, table, .. } => {
            let k = m.len();
            *table = *m.entry(*board).or_insert(k);
        }
        Node::Chance { kids, .. } => kids.iter_mut().for_each(|k| index_boards(&mut k.1, m)),
        Node::Act(a) => a.kids.iter_mut().for_each(|k| index_boards(k, m)),
        Node::Fold { .. } => {}
    }
}

fn allocate(n: &mut Node, hands: [usize; 2]) {
    match n {
        Node::Chance { kids, .. } => kids.iter_mut().for_each(|k| allocate(&mut k.1, hands)),
        Node::Act(a) => {
            let len = a.actions.len() * hands[a.player];
            a.regret = vec![0.0; len];
            a.strat = vec![0.0; len];
            a.kids.iter_mut().for_each(|k| allocate(k, hands));
        }
        _ => {}
    }
}
