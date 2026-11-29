use plo_solver::cards::*;
use plo_solver::config::Config;
use plo_solver::eval::*;
use plo_solver::range;
use plo_solver::solver::Solver;
use plo_solver::tree::{Action, Node};

fn cfg(v: serde_json::Value) -> Config {
    serde_json::from_value(v).unwrap()
}

#[test]
fn five_card_counts_match_the_known_totals() {
    let mut n = [0usize; 9];
    for h in all_hands(5, 0) {
        n[(eval5([h[0], h[1], h[2], h[3], h[4]]) >> 20) as usize] += 1;
    }
    assert_eq!(n, [1302540, 1098240, 123552, 54912, 10200, 5108, 3744, 624, 40]);
}

fn cat(h: &str, b: &str) -> &'static str {
    CATEGORIES[(BoardEval::new(&parse_cards(b).unwrap()).hand(&parse_cards(h).unwrap()) >> 20) as usize]
}

#[test]
fn omaha_uses_exactly_two_hole_cards() {
    assert_eq!(cat("AsKdQc2h", "JsTs9s8s2d"), "straight"); // one spade is not a flush
    assert_eq!(cat("AsKsQc2h", "JsTs9s3d2d"), "flush");
    assert_eq!(cat("AsAhAdAc", "KsQd7c5h2s"), "pair"); // four aces in hand count as two
    assert_eq!(cat("AsKdQc7h", "2s2h2d2c9s"), "trips"); // only three from the board
    assert_eq!(cat("As2dKcKh", "3s4h5d9cJs"), "straight"); // wheel
}

#[test]
fn ranges() {
    let n = |t: &str| range::parse(t, 4, 0).unwrap().len();
    assert_eq!(n("random"), 270725);
    assert_eq!(n("AA"), 6 * 1128 + 4 * 48 + 1);
    assert_eq!(n("AAKK"), 36);
    assert_eq!(n("AAKK:ds"), 6);
    assert_eq!(n("AsKsQdJd"), 1);
    assert_eq!(n("AA, !AAA"), 6 * 1128);
    assert_eq!(n("random, !A"), 194580);
    assert_eq!(range::parse("AAKK@0.25, AA", 4, 0).unwrap().iter().filter(|c| c.weight == 0.25).count(), 36);
    assert!(range::parse("AAX", 4, 0).is_err());
    assert!(range::parse("AAKKQ", 4, 0).is_err());
}

#[test]
fn percent_ranges_have_the_right_size_and_order() {
    for (p, want) in [("10%", 0.10), ("50%", 0.50), ("20%-30%", 0.10)] {
        let got = range::parse(p, 4, 0).unwrap().len() as f64 / 270725.0;
        assert!((got - want).abs() < 0.003, "{p}: {got}");
    }
    let top: Vec<String> = range::parse("5%", 4, 0).unwrap().iter().map(|c| c.to_string()).collect();
    assert!(top.contains(&"AsAhKsKh".to_string()));
    assert!(!top.contains(&"7s2h2d2c".to_string()));
}

/// Pot limit: opening bet at most the pot, pot raise = call + pot after the call.
#[test]
fn pot_limit_sizes() {
    let s = Solver::new(cfg(serde_json::json!({
        "board": "2s3h7dTcJs", "pot": 10, "stack": 1000, "oop": "AAKK", "ip": "QQ98"
    }))).unwrap();
    let Node::Act(a) = &s.root else { panic!() };
    assert_eq!(a.actions, vec![Action::Check, Action::Bet(10.0)]);
    let Node::Act(b) = &a.kids[1] else { panic!() };
    assert_eq!(b.actions, vec![Action::Fold, Action::Call(10.0), Action::Raise(40.0)]);
    let Node::Act(c) = &b.kids[2] else { panic!() };
    assert_eq!(c.actions, vec![Action::Fold, Action::Call(30.0), Action::Raise(130.0)]);
}

/// Textbook river: the bettor has nuts or air, the caller only bluff-catchers. With a pot bet the
/// bettor bluffs one hand for every two value hands, the caller calls half, and the bettor wins
/// 1.5 x the share of value hands (equal nuts and air: 0.75 of the pot).
#[test]
fn polar_river_has_the_known_solution() {
    let mut s = Solver::new(cfg(serde_json::json!({
        "board": "Ks8h8d3c2s", "pot": 100, "stack": 100,
        "oop": "KhKd7h6d, QhJd7h6d", "ip": "AcAh5h5c",
        "river": {"bet": [100], "raise": [100]}, "iterations": 4000, "target": 0.01
    }))).unwrap();
    let g = s.run(50, |_, _| {});
    assert!(g.exploitability < 0.05, "{}", g.exploitability);
    assert!((g.ev[0] - 75.0).abs() < 0.3, "{:?}", g.ev);
    assert!((g.ev[0] + g.ev[1] - 100.0).abs() < 1e-2);
    let v = s.export();
    let root = &v["nodes"][0];
    let st = |h: &str| root["strategy"][h][1].as_f64().unwrap();
    assert!(st("KhKd7h6d") > 0.97, "value bets");
    assert!((st("QhJd7h6d") - 0.5).abs() < 0.03, "bluffs half: {}", st("QhJd7h6d"));
    let call = v["nodes"].as_array().unwrap().iter().find(|n| n["path"] == "bet 100.00").unwrap();
    assert!((call["frequency"][1].as_f64().unwrap() - 0.5).abs() < 0.03);
}

/// With no money behind, EV is pure equity: compare the solver (inclusion-exclusion, chance cards)
/// with counting every pair of hands and every runout one by one.
fn brute_matches(cards: usize, board: &str, a: &str, b: &str, max: usize) {
    let s0 = serde_json::json!({
        "cards": cards, "board": board, "pot": 1, "stack": 0, "oop": a, "ip": b, "max_hands": max, "iterations": 1
    });
    let mut s = Solver::new(cfg(s0)).unwrap();
    let bd = parse_cards(board).unwrap();
    let dead = mask(&bd);
    let runs: Vec<Vec<u8>> = if bd.len() == 5 { vec![vec![]] } else { all_hands(5 - bd.len(), dead) };
    let (mut num, mut den) = (0.0f64, 0.0f64);
    for r in &runs {
        let full: Vec<u8> = bd.iter().chain(r).copied().collect();
        let (ev, m) = (BoardEval::new(&full), mask(&full));
        for x in s.game.hands[0].iter().filter(|x| x.mask & m == 0) {
            let vx = ev.hand(&x.cards);
            for y in s.game.hands[1].iter().filter(|y| y.mask & (m | x.mask) == 0) {
                let vy = ev.hand(&y.cards);
                let w = x.weight as f64 * y.weight as f64;
                num += w * if vx > vy { 1.0 } else if vx == vy { 0.5 } else { 0.0 };
                den += w;
            }
        }
    }
    let g = s.gap();
    assert!((g.ev[0] - num / den).abs() < 1e-4, "{board}: solver {} brute {}", g.ev[0], num / den);
    assert!((g.ev[0] + g.ev[1] - 1.0).abs() < 1e-4);
}

#[test]
fn equity_matches_brute_force() {
    brute_matches(4, "Ks8h7d3c2s", "random", "random", 700);
    brute_matches(4, "Ks8h7d3c2s", "AA, 654", "AA, K8, 654@0.5", 900);
    brute_matches(4, "Ks8h7d3c", "AA", "KK, 654", 250);
    brute_matches(4, "Ks8h7d", "AA", "KK, 654", 40);
    brute_matches(5, "Ks8h7d3c2s", "AA", "AK, 654", 500);
    brute_matches(5, "Ks8h7d3c", "AA", "AK, 654", 120);
}

/// Every subset sum cancels when the two ranges hold the same hand.
#[test]
fn identical_hands_block_each_other() {
    let r = Solver::new(cfg(serde_json::json!({
        "board": "Ks8h7d3c2s", "pot": 1, "stack": 1, "oop": "AsAhQdJd", "ip": "AsAhQdJd"
    })));
    assert!(r.is_err());
}

#[test]
fn turn_and_flop_converge() {
    for (cards, board, hands, iters, limit) in
        [(4, "Ks8h7d3c", 300, 200, 1.0), (4, "Ks8h7d", 60, 150, 2.0), (5, "Ks8h7d3c2s", 1500, 300, 0.5)]
    {
        let mut s = Solver::new(cfg(serde_json::json!({
            "cards": cards, "board": board, "pot": 10, "stack": 30, "oop": "random", "ip": "random",
            "max_hands": hands, "iterations": iters, "target": limit, "max_raises": 2
        }))).unwrap();
        let first = { s.step(); s.gap().exploitability };
        let g = s.run(25, |_, _| {});
        assert!(g.exploitability >= -1e-3, "best response cannot lose: {}", g.exploitability);
        assert!(g.exploitability * 10.0 <= limit, "{board}: {}% of pot", g.exploitability * 10.0);
        assert!(g.exploitability < first);
        assert!((g.ev[0] + g.ev[1] - 10.0).abs() < 1e-2, "{:?}", g.ev);
    }
}

#[test]
fn rake_is_taken_and_capped() {
    for (rake, cap, want) in [(0.05, 0.0, 95.0), (0.05, 2.0, 98.0)] {
        let mut s = Solver::new(cfg(serde_json::json!({
            "board": "Ks8h7d3c2s", "pot": 100, "stack": 0, "oop": "AA", "ip": "QQ",
            "max_hands": 200, "rake": rake, "rake_cap": cap
        }))).unwrap();
        let g = s.gap();
        assert!((g.ev[0] + g.ev[1] - want).abs() < 0.01, "{:?}", g.ev);
    }
}

#[test]
fn bad_input_is_refused() {
    let base = serde_json::json!({"board": "Ks8h7d3c2s", "pot": 10, "stack": 10, "oop": "AA", "ip": "KK"});
    for (k, v) in [
        ("board", serde_json::json!("Ks8h")), ("board", serde_json::json!("KsKs7d")), ("pot", serde_json::json!(0)),
        ("cards", serde_json::json!(6)), ("river", serde_json::json!({"bet": [150]})), ("max_memory_gb", serde_json::json!(0.000001)),
    ] {
        let mut c = base.clone();
        c[k] = v;
        assert!(Solver::new(cfg(c)).is_err(), "{k}");
    }
}
