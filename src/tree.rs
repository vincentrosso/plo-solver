//! The betting tree under pot limit.
use crate::config::{Config, Sizes};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Fold,
    Check,
    Call(f32),
    /// Total put in on this street.
    Bet(f32),
    Raise(f32),
}

impl std::fmt::Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Action::Fold => write!(f, "fold"),
            Action::Check => write!(f, "check"),
            Action::Call(x) => write!(f, "call {x:.2}"),
            Action::Bet(x) => write!(f, "bet {x:.2}"),
            Action::Raise(x) => write!(f, "raise to {x:.2}"),
        }
    }
}

/// `put`: chips each player has added since the start of the solve.
pub enum Node {
    Fold { winner: usize, put: [f32; 2] },
    Showdown { put: [f32; 2], board: u64, table: usize },
    Chance { kids: Vec<(u8, Node)>, dealt: usize },
    Act(Box<Act>),
}

pub struct Act {
    pub player: usize,
    pub put: [f32; 2],
    pub actions: Vec<Action>,
    pub kids: Vec<Node>,
    pub regret: Vec<f32>,
    pub strat: Vec<f32>,
}

#[derive(Clone, Copy)]
struct St {
    board: u64,
    dealt: usize,
    put: [f32; 2],
    start: f32,
    raises: usize,
    last: f32,
    to_act: usize,
    checked: bool,
}

pub struct Build<'a> {
    cfg: &'a Config,
    /// Floats stored per (OOP, IP) hand: the sum of action counts.
    pub cells: [usize; 2],
    pub too_big: bool,
    pub limit: f64,
    pub hands: [usize; 2],
    pub nodes: usize,
}

impl<'a> Build<'a> {
    pub fn new(cfg: &'a Config, hands: [usize; 2]) -> Self {
        Build { cfg, cells: [0; 2], too_big: false, limit: cfg.max_memory_gb * 1e9, hands, nodes: 0 }
    }

    /// Bytes for regrets and strategies.
    pub fn bytes(&self) -> f64 {
        (0..2).map(|p| self.cells[p] as f64 * self.hands[p] as f64 * 8.0).sum()
    }

    pub fn root(&mut self, board: u64) -> Node {
        let dealt = board.count_ones() as usize;
        let s = St { board, dealt, put: [0.0; 2], start: 0.0, raises: 0, last: 0.0, to_act: 0, checked: false };
        if self.cfg.stack <= 0.0 { self.next_street(s) } else { self.act(s) }
    }

    fn sizes(&self, dealt: usize) -> &'a Sizes {
        match dealt {
            3 => &self.cfg.flop,
            4 => &self.cfg.turn,
            _ => &self.cfg.river,
        }
    }

    fn next_street(&mut self, s: St) -> Node {
        if s.dealt == 5 {
            return Node::Showdown { put: s.put, board: s.board, table: 0 };
        }
        let allin = s.put[0] >= self.cfg.stack - 1e-4;
        let mut kids = Vec::new();
        for c in 0..52u8 {
            if s.board >> c & 1 == 1 || self.too_big {
                continue;
            }
            let n = St {
                board: s.board | 1u64 << c, dealt: s.dealt + 1, start: s.put[0],
                raises: 0, last: 0.0, to_act: 0, checked: false, ..s
            };
            kids.push((c, if allin { self.next_street(n) } else { self.act(n) }));
        }
        Node::Chance { kids, dealt: s.dealt }
    }

    fn act(&mut self, s: St) -> Node {
        let (me, op) = (s.to_act, 1 - s.to_act);
        let stack = self.cfg.stack;
        let to_call = s.put[op] - s.put[me];
        let pot = self.cfg.pot + s.put[0] + s.put[1];
        let mut actions = Vec::new();
        let mut kids = Vec::new();

        if to_call > 0.0 {
            actions.push(Action::Fold);
            kids.push(Node::Fold { winner: op, put: s.put });
            actions.push(Action::Call(to_call));
            kids.push(self.next_street(St { put: [s.put[op]; 2], ..s }));
        } else {
            actions.push(Action::Check);
            kids.push(if s.checked {
                self.next_street(s)
            } else {
                self.act(St { to_act: op, checked: true, ..s })
            });
        }

        // Pot limit: at most call, then raise by the pot that makes.
        let after_call = pot + to_call;
        let cap = (s.put[op] + after_call).min(stack);
        if s.raises < self.cfg.max_raises && s.put[op] < stack - 1e-4 {
            let sz = self.sizes(s.dealt);
            let list = if to_call > 0.0 { &sz.raise } else { &sz.bet };
            let mut totals: Vec<f32> = list
                .iter()
                .map(|pct| {
                    let by = (after_call * pct / 100.0).max(s.last);
                    let mut t = (s.put[op] + by).min(cap);
                    if cap >= stack - 1e-4 && stack - t <= self.cfg.allin_threshold * stack {
                        t = stack;
                    }
                    t
                })
                .collect();
            totals.sort_by(f32::total_cmp);
            totals.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
            for t in totals {
                let mut put = s.put;
                put[me] = t;
                let street = t - s.start;
                actions.push(if to_call > 0.0 { Action::Raise(street) } else { Action::Bet(street) });
                kids.push(self.act(St { put, raises: s.raises + 1, last: t - s.put[op], to_act: op, ..s }));
            }
        }
        self.nodes += 1;
        self.cells[me] += actions.len();
        if self.bytes() > self.limit {
            self.too_big = true;
        }
        Node::Act(Box::new(Act { player: me, put: s.put, actions, kids, regret: vec![], strat: vec![] }))
    }
}
