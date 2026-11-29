# plo-solver

An open-source heads-up **postflop solver for pot-limit Omaha**, PLO4 and PLO5, in Rust. MIT license.

It computes near-equilibrium strategies with discounted CFR over whole ranges. There is no card bucketing: each
hand has its own strategy, and card removal is exact. Every run reports its exploitability, measured with a full
best response.

It is a study tool for working on spots away from the table.

## Use

```
cargo build --release
target/release/plo solve examples/river.json -o river.out.json
target/release/plo equity 4 AsAhKsKh "10%"
target/release/plo range 4 "30%, !AAA" Ks8h7d
target/release/plo eval AsKsQc2h JsTs9s3d2d
```

A spot (`examples/`):

| field | meaning | default |
|---|---|---|
| `cards` | 4 or 5 hole cards | 4 |
| `board` | 3, 4 or 5 cards, e.g. `Ks8h7d` | |
| `pot`, `stack` | chips in the middle; chips behind for each player | |
| `oop`, `ip` | ranges (below); `oop` acts first | |
| `flop`, `turn`, `river` | `{"bet": [50, 100], "raise": [100]}`, percent of the pot, at most 100 | 100 / 100 |
| `max_raises` | most bets plus raises on a street | 3 |
| `allin_threshold` | a bet leaving at most this share of the stack becomes all-in if legal | 0.1 |
| `rake`, `rake_cap` | e.g. `0.05`, `3` (0 = no cap) | 0 |
| `max_hands` | most hands kept per range; 0 = all | 0 |
| `seed` | which hands `max_hands` keeps | 0 |
| `iterations`, `target` | stop at the limit, or at this exploitability (% of pot) | 500, 0.5 |
| `max_memory_gb` | refuse to start above this | 6 |

Ranges are comma-separated. The first term that matches a hand sets its weight.

| term | meaning |
|---|---|
| `AA`, `KQJT`, `A*` | hands containing these ranks; the rest is free |
| `AsKsQd`, `As*s` | with suits; `*s` is any spade |
| `:ds` `:ss` `:r` | exactly two suits paired, exactly one, none |
| `20%`, `10%-30%` | by preflop all-in equity against a random hand |
| `random` | every hand |
| `@0.5` | weight |
| `!AAA` | remove |

The result file holds the strategies on the first street and each hand's value at the root.

## How good are the answers

Tested on every push: five-card hand counts against the known totals, pot-limit sizes, the textbook polarized
river, and all-in values against brute-force counting of every pair of hands and runout (river, turn and flop, both
games).

Timed on a free 4-core GitHub runner, from `examples/`:

| spot | hands per player | to target | time | memory |
|---|---|---|---|---|
| PLO4 river, top 30%, two bet sizes | 57,884, **exact** | 0.3% of pot | 5 s | 0.4 GB |
| PLO4 turn | 3,000, sampled | 0.5% | 6 s | 0.05 GB |
| PLO4 flop | 500, sampled | 1% | 53 s | 0.5 GB |
| PLO5 river | 20,000, sampled | 0.5% | 1.4 s | 0.15 GB |

**Sampling is the main error.** With `max_hands`, the solver plays a smaller game, and the exploitability it prints is
for that smaller game, not the real one. The river example, with three seeds:

| hands | OOP value (exact: 47.1) | OOP first check (exact: 75.3%) |
|---|---|---|
| 500 | 46.8, 48.3, 42.6 | 78%, 81%, 88% |
| 3,000 | 46.9, 47.7, 47.8 | 77%, 75%, 76% |

So run several seeds and trust only what they agree on. Flop solves at 500 hands are rough; use more hands if you
have the memory.

## Limits

- Two players, equal stacks, after the flop. No preflop and no multiway.
- No suit isomorphism, so flop solves are bigger than they need to be.
- The percent ranges rank by raw equity, which is not the same as how well a hand plays.
- 32-bit storage, no compression.

## How it works

A showdown needs, for each hand, the weight of opponent hands it beats that share no card with it. By
inclusion-exclusion that is a sum over the subsets of the hand's cards. Walking hands from weakest to strongest with
running subset sums costs about 16 steps per hand in PLO4 and 32 in PLO5, instead of one per pair of hands. See
`src/solver.rs`.

`data/rank*.bin` are made by `plo rank` (the `rank` workflow).
