//! Range text, e.g. `AA, KQJT:ds, As*s@0.5, 20%, !AAA`. See the README.
use crate::cards::{all_hands, mask, rank_of, show, suit_of, Rng};
use crate::rank;

#[derive(Clone, Debug)]
pub struct Combo {
    pub cards: Vec<u8>,
    pub mask: u64,
    pub weight: f32,
}

enum Shape {
    Any,
    Ds,
    Ss,
    Rainbow,
}

enum Kind {
    Cards(Vec<(Option<u8>, Option<u8>)>, Shape),
    Percent(f32, f32),
}

struct Term {
    exclude: bool,
    weight: f32,
    kind: Kind,
}

fn parse_term(t: &str, n: usize) -> Result<Term, String> {
    let err = |why: &str| format!("range term '{t}': {why}");
    let exclude = t.starts_with('!');
    let body = t.trim_start_matches('!');
    let (body, weight) = match body.split_once('@') {
        Some((b, w)) => (b, w.parse::<f32>().map_err(|_| err("bad weight"))?),
        None => (body, 1.0),
    };
    if !(0.0..=1.0).contains(&weight) {
        return Err(err("weight must be 0 to 1"));
    }
    if body.eq_ignore_ascii_case("random") {
        return Ok(Term { exclude, weight, kind: Kind::Percent(0.0, 1.0) });
    }
    if body.ends_with('%') {
        let num = |s: &str| {
            s.trim_end_matches('%').parse::<f32>().map(|x| x / 100.0).map_err(|_| err("bad percentage"))
        };
        let (lo, hi) = match body.split_once('-') {
            Some((a, b)) => (num(a)?, num(b)?),
            None => (0.0, num(body)?),
        };
        if !(0.0 <= lo && lo < hi && hi <= 1.0) {
            return Err(err("percentages must rise and stay within 0 to 100"));
        }
        return Ok(Term { exclude, weight, kind: Kind::Percent(lo, hi) });
    }
    let (body, shape) = match body.split_once(':') {
        Some((b, "ds")) => (b, Shape::Ds),
        Some((b, "ss")) => (b, Shape::Ss),
        Some((b, "r")) => (b, Shape::Rainbow),
        Some(_) => return Err(err("shape must be :ds, :ss or :r")),
        None => (body, Shape::Any),
    };
    let mut toks = Vec::new();
    let mut it = body.chars().peekable();
    while let Some(c) = it.next() {
        let r = if c == '*' { None } else { Some(rank_of(c).ok_or_else(|| err("unknown rank"))?) };
        let s = it.peek().and_then(|&c| suit_of(c));
        if s.is_some() {
            it.next();
        }
        toks.push((r, s));
    }
    if toks.is_empty() || toks.len() > n {
        return Err(err(&format!("needs 1 to {n} cards")));
    }
    Ok(Term { exclude, weight, kind: Kind::Cards(toks, shape) })
}

fn assign(toks: &[(Option<u8>, Option<u8>)], h: &[u8], used: u32) -> bool {
    let Some(((r, s), rest)) = toks.split_first() else { return true };
    (0..h.len()).any(|i| {
        used >> i & 1 == 0
            && r.is_none_or(|r| r == h[i] / 4)
            && s.is_none_or(|s| s == h[i] % 4)
            && assign(rest, h, used | 1 << i)
    })
}

fn matches(k: &Kind, h: &[u8], pct: f32) -> bool {
    match k {
        Kind::Percent(lo, hi) => *hi >= 1.0 && *lo == 0.0 || (*lo <= pct && pct < *hi),
        Kind::Cards(toks, shape) => {
            let mut c = [0; 4];
            h.iter().for_each(|x| c[(x % 4) as usize] += 1);
            let suited = c.iter().filter(|&&x| x >= 2).count();
            (match shape {
                Shape::Any => true,
                Shape::Ds => suited == 2,
                Shape::Ss => suited == 1,
                Shape::Rainbow => suited == 0,
            }) && assign(toks, h, 0)
        }
    }
}

/// Expand range text to hands. The first matching term sets the weight; any matching `!` term removes the hand.
pub fn parse(text: &str, n: usize, dead: u64) -> Result<Vec<Combo>, String> {
    let terms: Vec<Term> = text
        .split(',')
        .map(|t| t.chars().filter(|c| !c.is_whitespace()).collect::<String>())
        .filter(|t| !t.is_empty())
        .map(|t| parse_term(&t, n))
        .collect::<Result<_, _>>()?;
    let needs_rank = terms.iter().any(|t| matches!(t.kind, Kind::Percent(lo, hi) if lo > 0.0 || hi < 1.0));
    let table = if needs_rank { Some(rank::percentiles(n)?) } else { None };
    let mut out = Vec::new();
    for h in all_hands(n, dead) {
        let pct = table.map_or(0.0, |t| t[&rank::canonical(&h)]);
        if terms.iter().any(|t| t.exclude && matches(&t.kind, &h, pct)) {
            continue;
        }
        if let Some(t) = terms.iter().find(|t| !t.exclude && matches(&t.kind, &h, pct)) {
            if t.weight > 0.0 {
                out.push(Combo { mask: mask(&h), cards: h, weight: t.weight });
            }
        }
    }
    if out.is_empty() {
        return Err(format!("range '{text}' has no possible hand on this board"));
    }
    Ok(out)
}

/// Keep at most `max` hands, drawn in proportion to weight, each then counting equally.
pub fn sample(mut r: Vec<Combo>, max: usize, seed: u64) -> Vec<Combo> {
    if max == 0 || r.len() <= max {
        return r;
    }
    let mut rng = Rng(seed);
    let total: f64 = r.iter().map(|c| c.weight as f64).sum();
    // Systematic sampling over a shuffled list; repeated hits add weight.
    for i in (1..r.len()).rev() {
        r.swap(i, rng.below(i + 1));
    }
    let step = total / max as f64;
    let mut next = rng.unit() * step;
    let mut acc = 0.0;
    let mut out = Vec::new();
    for mut c in r {
        acc += c.weight as f64;
        let mut hits = 0;
        while next <= acc {
            hits += 1;
            next += step;
        }
        if hits > 0 {
            c.weight = hits as f32;
            out.push(c);
        }
    }
    out
}

impl std::fmt::Display for Combo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&show(&self.cards))
    }
}
