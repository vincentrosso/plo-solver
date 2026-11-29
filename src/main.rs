use plo_solver::cards::{mask, parse_cards, Rng};
use plo_solver::config::Config;
use plo_solver::eval::{BoardEval, CATEGORIES};
use plo_solver::{range, rank, solver::Solver};
use std::time::Instant;

const HELP: &str = "plo: heads-up postflop solver for pot-limit Omaha

  plo solve <spot.json> [-o result.json]     solve a spot
  plo equity <4|5> <range> <range> [board]   all-in equity, by simulation
  plo eval <hand> <board>                    best Omaha hand on a full board
  plo range <4|5> <range> [board]            count the hands in a range
  plo rank <4|5> <file> [boards]             rebuild a preflop ranking table";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let r = match a.as_slice() {
        ["solve", f] => solve(f, None),
        ["solve", f, "-o", o] => solve(f, Some(o)),
        ["equity", n, x, y] => equity(n, x, y, ""),
        ["equity", n, x, y, b] => equity(n, x, y, b),
        ["eval", h, b] => eval(h, b),
        ["range", n, t] => count(n, t, ""),
        ["range", n, t, b] => count(n, t, b),
        ["rank", n, f] => make_rank(n, f, "6400"),
        ["rank", n, f, b] => make_rank(n, f, b),
        ["help"] | ["-h"] | ["--help"] => {
            println!("{HELP}");
            Ok(())
        }
        _ => Err(HELP.to_string()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn size(n: &str) -> Result<usize, String> {
    match n {
        "4" => Ok(4),
        "5" => Ok(5),
        _ => Err("number of hole cards must be 4 or 5".into()),
    }
}

fn solve(file: &str, out: Option<&str>) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let cfg: Config = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    let t = Instant::now();
    let mut s = Solver::new(cfg)?;
    let pot = s.game.cfg.pot as f64;
    println!(
        "hands {} / {}{}   decision points {}   memory {:.2} GB",
        s.game.hands[0].len(), s.game.hands[1].len(),
        if s.sampled { " (sampled)" } else { " (exact)" }, s.nodes, s.bytes / 1e9
    );
    s.run(10, |i, g| {
        println!(
            "[{:>7.1}s] iteration {i:>5}   exploitability {:.3}% of pot   EV {:.3} / {:.3}",
            t.elapsed().as_secs_f64(), g.exploitability / pot * 100.0, g.ev[0], g.ev[1]
        )
    });
    let v = s.export();
    for n in v["nodes"].as_array().unwrap() {
        if n["reach"].as_f64().unwrap_or(0.0) < 0.001 {
            continue;
        }
        let path = n["path"].as_str().unwrap();
        println!("\n{} to act{}", n["player"].as_str().unwrap().to_uppercase(), if path.is_empty() { String::new() } else { format!(" after {path}") });
        for (act, f) in n["actions"].as_array().unwrap().iter().zip(n["frequency"].as_array().unwrap()) {
            println!("  {:<18} {:>5.1}%", act.as_str().unwrap(), f.as_f64().unwrap() * 100.0);
        }
    }
    if let Some(o) = out {
        std::fs::write(o, serde_json::to_string(&v).unwrap()).map_err(|e| format!("{o}: {e}"))?;
        println!("\nwrote {o}");
    }
    Ok(())
}

fn equity(n: &str, x: &str, y: &str, board: &str) -> Result<(), String> {
    let n = size(n)?;
    let b = parse_cards(board)?;
    if b.len() > 5 {
        return Err("board has more than five cards".into());
    }
    let dead = mask(&b);
    let (rx, ry) = (range::parse(x, n, dead)?, range::parse(y, n, dead)?);
    // Running totals, so that drawing a hand follows the weights.
    let cum = |r: &[range::Combo]| -> Vec<f64> {
        r.iter().scan(0.0, |t, c| { *t += c.weight as f64; Some(*t) }).collect()
    };
    let (cx, cy) = (cum(&rx), cum(&ry));
    let draw = |c: &[f64], rng: &mut Rng| {
        let t = rng.unit() * c[c.len() - 1];
        c.partition_point(|&v| v < t).min(c.len() - 1)
    };
    let mut rng = Rng(1);
    let (mut won, mut trials, mut tries) = (0.0, 0u64, 0u64);
    while trials < 100_000 && tries < 20_000_000 {
        tries += 1;
        let (h, o) = (&rx[draw(&cx, &mut rng)], &ry[draw(&cy, &mut rng)]);
        if h.mask & o.mask != 0 {
            continue;
        }
        let mut used = dead | h.mask | o.mask;
        let mut full = b.clone();
        while full.len() < 5 {
            full.push(rng.deal(&mut used));
        }
        let (vh, vo) = (one(&h.cards, &full), one(&o.cards, &full));
        won += if vh > vo { 1.0 } else if vh == vo { 0.5 } else { 0.0 };
        trials += 1;
    }
    if trials == 0 {
        return Err("no pair of hands without a shared card was found".into());
    }
    let p = won / trials as f64;
    println!("{:.2}% / {:.2}%   (simulated, {trials} deals, +/- {:.2})", p * 100.0, (1.0 - p) * 100.0, 196.0 * (p * (1.0 - p) / trials as f64).sqrt());
    Ok(())
}

/// One hand on one board, without building the whole board table.
fn one(h: &[u8], b: &[u8]) -> u32 {
    let mut best = 0;
    for i in 1..h.len() {
        for j in 0..i {
            for x in 2..5 {
                for y in 1..x {
                    for z in 0..y {
                        best = best.max(plo_solver::eval::eval5([h[i], h[j], b[x], b[y], b[z]]));
                    }
                }
            }
        }
    }
    best
}

fn eval(h: &str, b: &str) -> Result<(), String> {
    let (h, b) = (parse_cards(h)?, parse_cards(b)?);
    if !(4..=5).contains(&h.len()) || b.len() != 5 || mask(&h) & mask(&b) != 0 {
        return Err("needs a 4 or 5 card hand and a five-card board with no shared card".into());
    }
    let v = BoardEval::new(&b).hand(&h);
    println!("{}", CATEGORIES[(v >> 20) as usize]);
    Ok(())
}

fn count(n: &str, t: &str, b: &str) -> Result<(), String> {
    let r = range::parse(t, size(n)?, mask(&parse_cards(b)?))?;
    println!("{} hands, total weight {:.1}", r.len(), r.iter().map(|c| c.weight as f64).sum::<f64>());
    Ok(())
}

fn make_rank(n: &str, f: &str, boards: &str) -> Result<(), String> {
    let d = rank::generate(size(n)?, boards.parse().map_err(|_| "bad number of boards")?, 1);
    std::fs::write(f, &d).map_err(|e| format!("{f}: {e}"))?;
    println!("wrote {f}: {} classes", d.len() / 2);
    Ok(())
}
