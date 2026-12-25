//! Exact solver behind ranking and x placement.
//!
//! Primal-dual: `x` is always feasible, and every arc carries the flow its slack dictates
//! (`over` when stretched, `-under` when squeezed, anything between when tight). Nodes where flow
//! does not balance are the ones worth moving; shortest paths over residual arcs say how far.
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

/// Penalty on `x[v] - x[u]`: `over` per unit above `len`, `under` per unit below it.
#[derive(Clone, Copy, Debug)]
pub struct Arc {
    pub u: u32,
    pub v: u32,
    pub len: i64,
    pub over: i64,
    pub under: i64,
}

/// `under` value of a constraint that must hold. Hard arcs must be satisfiable together.
pub const HARD: i64 = 1 << 40;

/// Arc indices touching each node, as offsets into one array.
struct Adjacency {
    first: Vec<u32>,
    arcs: Vec<u32>,
}

impl Adjacency {
    fn new(n: usize, arcs: &[Arc]) -> Self {
        let mut first = vec![0; n + 1];
        for a in arcs {
            first[a.u as usize] += 1;
            first[a.v as usize] += 1;
        }
        let mut sum = 0;
        for f in &mut first {
            sum += *f;
            *f = sum;
        }
        let mut list = vec![0; sum as usize];
        for (i, a) in arcs.iter().enumerate() {
            for w in [a.u, a.v] {
                first[w as usize] -= 1;
                list[first[w as usize] as usize] = i as u32;
            }
        }
        Adjacency { first, arcs: list }
    }

    fn of(&self, v: usize) -> &[u32] {
        &self.arcs[self.first[v] as usize..self.first[v + 1] as usize]
    }
}

/// Integer `x` minimising the total penalty, each connected component shifted to start at 0.
/// `start` is an optional guess; it affects speed, never the optimum.
pub fn solve(n: usize, arcs: &[Arc], start: Option<&[i64]>) -> Vec<i64> {
    let adj = Adjacency::new(n, arcs);
    let mut x = start.map_or_else(|| vec![0; n], |s| s.to_vec());
    satisfy(arcs, &adj, &mut x);
    minimise(arcs, &adj, &mut x);
    normalise(arcs, &adj, &mut x);
    x
}

/// Pushes nodes up until every hard arc holds, visiting them in topological order.
fn satisfy(arcs: &[Arc], adj: &Adjacency, x: &mut [i64]) {
    let n = x.len();
    let hard = |i: u32| arcs[i as usize].under >= HARD && arcs[i as usize].u != arcs[i as usize].v;
    let mut waiting = vec![0u32; n];
    for a in arcs.iter().filter(|a| a.under >= HARD && a.u != a.v) {
        waiting[a.v as usize] += 1;
    }
    let mut queue: VecDeque<usize> = (0..n).filter(|&v| waiting[v] == 0).collect();
    let mut at = 0;
    while at < queue.len() {
        let u = queue[at];
        at += 1;
        for &i in adj.of(u).iter().filter(|&&i| hard(i) && arcs[i as usize].u as usize == u) {
            let v = arcs[i as usize].v as usize;
            waiting[v] -= 1;
            if waiting[v] == 0 {
                queue.push_back(v);
            }
        }
    }
    queue.extend((0..n).filter(|&v| waiting[v] > 0));
    let mut queued = vec![true; n];
    while let Some(u) = queue.pop_front() {
        queued[u] = false;
        for &i in adj.of(u).iter().filter(|&&i| hard(i)) {
            let a = arcs[i as usize];
            let v = a.v as usize;
            if a.u as usize == u && x[v] < x[u] + a.len {
                x[v] = x[u] + a.len;
                if !queued[v] {
                    queued[v] = true;
                    queue.push_back(v);
                }
            }
        }
    }
}

/// Moves `x` to an optimum and returns the flow that proves it.
fn minimise(arcs: &[Arc], adj: &Adjacency, x: &mut [i64]) -> Vec<i64> {
    let n = x.len();
    let mut excess = vec![0i64; n];
    let mut flow: Vec<i64> = arcs
        .iter()
        .map(|a| {
            let slack = x[a.v as usize] - x[a.u as usize] - a.len;
            let f = if slack > 0 { a.over } else { slack.signum() * a.under };
            excess[a.v as usize] += f;
            excess[a.u as usize] -= f;
            f
        })
        .collect();
    // Shortest path state; `via` is the arc a node was reached by.
    let mut dist = vec![i64::MAX; n];
    let mut via = vec![0u32; n];
    let mut heap = BinaryHeap::new();
    let mut seen: Vec<usize> = Vec::new();
    for source in 0..n {
        while excess[source] > 0 {
            dist[source] = 0;
            seen.push(source);
            heap.push(Reverse((0, source)));
            let mut found = None;
            while let Some(Reverse((d, u))) = heap.pop() {
                if d > dist[u] {
                    continue;
                }
                if excess[u] < 0 {
                    found = Some((d, u));
                    break;
                }
                for &i in adj.of(u) {
                    let (a, f) = (arcs[i as usize], flow[i as usize]);
                    let slack = x[a.v as usize] - x[a.u as usize] - a.len;
                    let (w, cost) = if a.u as usize == u {
                        if f == a.over {
                            continue;
                        }
                        (a.v as usize, -slack)
                    } else {
                        if f == -a.under {
                            continue;
                        }
                        (a.u as usize, slack)
                    };
                    if d + cost < dist[w] {
                        if dist[w] == i64::MAX {
                            seen.push(w);
                        }
                        dist[w] = d + cost;
                        via[w] = i;
                        heap.push(Reverse((d + cost, w)));
                    }
                }
            }
            heap.clear();
            let Some((total, target)) = found else { break };
            for w in seen.drain(..) {
                x[w] -= (total - dist[w]).max(0);
                dist[w] = i64::MAX;
            }
            // Walk back once for the bottleneck, once to push.
            let mut push = excess[source].min(-excess[target]);
            for apply in [false, true] {
                let mut w = target;
                while w != source {
                    let i = via[w] as usize;
                    let a = arcs[i];
                    if a.v as usize == w {
                        if apply {
                            flow[i] += push;
                        } else {
                            push = push.min(a.over - flow[i]);
                        }
                        w = a.u as usize;
                    } else {
                        if apply {
                            flow[i] -= push;
                        } else {
                            push = push.min(flow[i] + a.under);
                        }
                        w = a.v as usize;
                    }
                }
            }
            excess[source] -= push;
            excess[target] += push;
        }
    }
    flow
}

/// Shifts every connected component so that its smallest value is 0.
fn normalise(arcs: &[Arc], adj: &Adjacency, x: &mut [i64]) {
    let mut done = vec![false; x.len()];
    let mut part = Vec::new();
    for root in 0..x.len() {
        if done[root] {
            continue;
        }
        done[root] = true;
        part.push(root);
        let mut at = 0;
        while at < part.len() {
            for &i in adj.of(part[at]) {
                for w in [arcs[i as usize].u as usize, arcs[i as usize].v as usize] {
                    if !done[w] {
                        done[w] = true;
                        part.push(w);
                    }
                }
            }
            at += 1;
        }
        let min = part.iter().map(|&v| x[v]).min().unwrap_or(0);
        for v in part.drain(..) {
            x[v] -= min;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as usize % n
        }
    }

    fn cost(arcs: &[Arc], x: &[i64]) -> i64 {
        let penalty = |a: &Arc| {
            let slack = x[a.v as usize] - x[a.u as usize] - a.len;
            assert!(slack >= 0 || a.under < HARD, "broken hard arc {a:?}");
            if slack > 0 { slack * a.over } else { -slack * a.under }
        };
        arcs.iter().map(penalty).sum()
    }

    /// Solves and proves optimality: a balanced flow within bounds whose value equals the cost.
    fn check(n: usize, arcs: &[Arc], start: Option<&[i64]>) -> i64 {
        let adj = Adjacency::new(n, arcs);
        let mut x = start.map_or_else(|| vec![0; n], |s| s.to_vec());
        satisfy(arcs, &adj, &mut x);
        let flow = minimise(arcs, &adj, &mut x);
        let mut excess = vec![0; n];
        for (a, f) in arcs.iter().zip(&flow) {
            assert!(-a.under <= *f && *f <= a.over);
            excess[a.u as usize] -= f;
            excess[a.v as usize] += f;
        }
        assert!(excess.iter().all(|&e| e == 0));
        let c = cost(arcs, &x);
        assert_eq!(c, arcs.iter().zip(&flow).map(|(a, f)| -a.len * f).sum::<i64>());
        assert_eq!(c, cost(arcs, &solve(n, arcs, start)));
        c
    }

    fn arc(u: usize, v: usize, len: i64, over: i64, under: i64) -> Arc {
        Arc { u: u as u32, v: v as u32, len, over, under }
    }

    /// An x placement problem: random links between neighbouring ranks, each rank in median order.
    fn placement(ranks: usize, width: usize, seed: u64) -> (usize, Vec<Arc>) {
        let mut rng = Rng(seed);
        let n = ranks * width;
        let real: Vec<bool> = (0..n).map(|_| rng.below(8) == 0).collect();
        let half: Vec<i64> =
            real.iter().map(|&r| if r { 27 + rng.below(24) as i64 } else { 1 }).collect();
        // `pos[v]` is the slot of `v` on its rank, set from the parents' mean slot.
        let mut pos: Vec<usize> = (0..n).map(|v| v % width).collect();
        let mut arcs = Vec::new();
        for r in 0..ranks {
            let row = r * width..(r + 1) * width;
            if r > 0 {
                let mut key = vec![0.0; width];
                for v in row.clone() {
                    let up = row.start - width;
                    let links = if real[v] { 1 + rng.below(3) } else { 1 };
                    let first = if rng.below(10) == 0 { rng.below(width) } else { v % width };
                    for k in 0..links {
                        let u = up + if k == 0 { first } else { (first + rng.below(9)) % width };
                        let w = [8, 2, 1][real[u] as usize + real[v] as usize];
                        arcs.push(arc(u, v, 0, w, w));
                        key[v % width] += pos[u] as f64 / links as f64;
                    }
                }
                let mut order: Vec<usize> = (0..width).collect();
                order.sort_by(|&a, &b| key[a].total_cmp(&key[b]));
                order.iter().enumerate().for_each(|(i, &k)| pos[row.start + k] = i);
            }
            let mut line: Vec<usize> = row.collect();
            line.sort_by_key(|&v| pos[v]);
            for p in line.windows(2) {
                arcs.push(arc(p[0], p[1], half[p[0]] + half[p[1]] + 18, 0, HARD));
            }
        }
        (n, arcs)
    }

    #[test]
    fn matches_brute_force() {
        let mut rng = Rng(7);
        for _ in 0..300 {
            let n = 2 + rng.below(4);
            let mut arcs = Vec::new();
            for _ in 0..1 + rng.below(9) {
                let (u, v) = (rng.below(n), rng.below(n));
                let under = if u < v && rng.below(2) == 0 { HARD } else { rng.below(4) as i64 };
                arcs.push(arc(u, v, rng.below(4) as i64 - 1, rng.below(4) as i64, under));
            }
            // Some optimum has all values within the total arc length of each other.
            let span = 8i64;
            let mut best = i64::MAX;
            for code in 0..span.pow(n as u32) {
                let x: Vec<i64> = (0..n as u32).map(|i| code / span.pow(i) % span).collect();
                let ok = |a: &Arc| a.under < HARD || x[a.v as usize] - x[a.u as usize] >= a.len;
                if arcs.iter().all(ok) {
                    best = best.min(cost(&arcs, &x));
                }
            }
            let guess: Vec<i64> = (0..n).map(|_| rng.below(9) as i64).collect();
            assert_eq!(check(n, &arcs, None), check(n, &arcs, Some(&guess)));
            assert!(check(n, &arcs, None) <= best);
        }
    }

    #[test]
    fn placements_are_optimal() {
        for seed in 1..6 {
            let (n, arcs) = placement(12, 15, seed);
            check(n, &arcs, None);
        }
    }

    #[test]
    fn deep_and_disconnected() {
        let n = 50_000;
        let mut arcs: Vec<Arc> = (1..n - 1).rev().map(|v| arc(v - 1, v, 1, 1, HARD)).collect();
        arcs.push(arc(0, n - 2, 1, 3, HARD));
        let x = solve(n, &arcs, None);
        assert_eq!((x[0], x[n - 2], x[n - 1]), (0, n as i64 - 2, 0));
    }

    /// `cargo test --release bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench() {
        for (ranks, width) in [(20, 50), (40, 100), (100, 200)] {
            let (n, arcs) = placement(ranks, width, 1);
            let t = std::time::Instant::now();
            let c = cost(&arcs, &solve(n, &arcs, None));
            println!("{n} nodes {} arcs cost {c}: {:?}", arcs.len(), t.elapsed());
        }
    }
}
