//! Exact solver behind ranking and x placement: primal network simplex on the dual circulation.
//!
//! Every arc carries a flow in `-under..=over`; at the optimum a stretched arc is at `over`, a
//! squeezed one at `-under`, and only tight arcs lie between. A spanning tree of tight arcs
//! defines `x`. A pivot takes an arc whose slack disagrees with its flow, pushes flow around the
//! cycle it closes in the tree, and swaps it with an arc that blocks. At first every node is a
//! tree of its own. Every tree arc keeps room for flow towards the root ("strongly feasible"),
//! which rules out endless pivots that push nothing.
//!
//! A pivot costs time in proportion to the subtree it moves, so small problems are cheap per
//! pivot. Zero flow is feasible, so solved parts put side by side are a feasible start for the
//! whole: we solve blocks of consecutive nodes, then pairs of blocks, and so on. Callers should
//! number nodes so that arcs join nearby numbers (say, rank by rank).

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

const NONE: u32 = u32::MAX;

#[derive(Clone)]
struct Node {
    parent: u32,
    /// Arc to the parent.
    arc: u32,
    depth: u32,
    child: u32,
    next: u32,
    prev: u32,
}

struct Tree {
    arcs: Vec<Arc>,
    flow: Vec<i64>,
    nodes: Vec<Node>,
    x: Vec<i64>,
    path: Vec<(u32, u32)>,
    stack: Vec<u32>,
}

/// Integer `x` minimising the total penalty, each connected component shifted to start at 0.
/// `start` is an optional guess; it affects speed, never the optimum.
pub fn solve(n: usize, arcs: &[Arc], start: Option<&[i64]>) -> Vec<i64> {
    let mut x = optimum(n, arcs, start).x;
    // Connected components as disjoint sets.
    let mut set: Vec<usize> = (0..n).collect();
    fn find(set: &mut [usize], mut v: usize) -> usize {
        while set[v] != v {
            set[v] = set[set[v]];
            v = set[v];
        }
        v
    }
    for a in arcs {
        let (u, v) = (find(&mut set, a.u as usize), find(&mut set, a.v as usize));
        set[u.max(v)] = u.min(v);
    }
    let mut min = vec![i64::MAX; n];
    for v in 0..n {
        set[v] = find(&mut set, v);
        min[set[v]] = min[set[v]].min(x[v]);
    }
    for v in 0..n {
        x[v] -= min[set[v]];
    }
    x
}

fn optimum(n: usize, arcs: &[Arc], start: Option<&[i64]>) -> Tree {
    // Halving stops at blocks of 16 nodes.
    let level = |a: &Arc| (32 - (a.u ^ a.v).leading_zeros()).max(4);
    // Blocks in post order: a block's arcs follow those of its halves.
    let block = |a: &Arc| ((a.u as u64 | ((1u64 << level(a)) - 1)), level(a));
    let mut arcs: Vec<Arc> = arcs.iter().filter(|a| a.u != a.v).copied().collect();
    arcs.sort_by_key(block);
    // Beyond any sum of penalties, yet safe to add to.
    arcs.iter_mut().filter(|a| a.under >= HARD).for_each(|a| a.under = i64::MAX / 4);
    let mut t = Tree {
        flow: vec![0; arcs.len()],
        arcs,
        nodes: vec![
            Node { parent: NONE, arc: NONE, depth: 0, child: NONE, next: NONE, prev: NONE };
            n
        ],
        x: start.map_or_else(|| vec![0; n], |s| s.to_vec()),
        path: Vec::new(),
        stack: Vec::new(),
    };
    let mut from = 0;
    while from < t.arcs.len() {
        let (last, level) = block(&t.arcs[from]);
        let to = from + t.arcs[from..].partition_point(|a| block(a) == (last, level));
        let first = (last + 1 - (1 << level)) as u32;
        let start = t.arcs[..to].partition_point(|a| a.u.max(a.v) < first);
        t.optimise(start, to);
        from = to;
    }
    t
}

impl Tree {
    fn slack(&self, i: usize) -> i64 {
        let a = &self.arcs[i];
        self.x[a.v as usize] - self.x[a.u as usize] - a.len
    }

    /// Pivots until all of `arcs[from..to]` agree with their slack.
    fn optimise(&mut self, from: usize, to: usize) {
        let block = (to - from).isqrt() + 10;
        let mut at = from;
        let mut clean = 0;
        while clean < to - from {
            // The worst arc of the next few that hold any.
            let (mut worst, mut enter) = (0, 0);
            for _ in 0..block {
                let s = self.slack(at);
                let (a, f) = (&self.arcs[at], self.flow[at]);
                if s.abs() > worst && if s > 0 { f < a.over } else { f > -a.under } {
                    (worst, enter) = (s.abs(), at);
                }
                at += 1;
                if at == to {
                    at = from;
                }
            }
            if worst > 0 {
                self.pivot(enter);
                clean = 0;
            } else {
                clean += block;
            }
        }
    }

    /// Room on the tree arc above `v` for flow towards (`up`) or from the parent.
    fn room(&self, v: u32, up: bool) -> i64 {
        let i = self.nodes[v as usize].arc as usize;
        let a = &self.arcs[i];
        if (a.u == v) == up { a.over - self.flow[i] } else { self.flow[i] + a.under }
    }

    fn push(&mut self, v: u32, up: bool, amount: i64) -> u32 {
        let node = &self.nodes[v as usize];
        let i = node.arc as usize;
        self.flow[i] += if (self.arcs[i].u == v) == up { amount } else { -amount };
        node.parent
    }

    fn pivot(&mut self, enter: usize) {
        let a = self.arcs[enter];
        let forward = self.slack(enter) > 0;
        let f = self.flow[enter];
        let (tail, head, mut amount) =
            if forward { (a.u, a.v, a.over - f) } else { (a.v, a.u, f + a.under) };
        // Climb from both ends to where they meet. Of the arcs that block, the last one on the
        // way from there through `tail` and `head` leaves: this keeps the tree strongly feasible.
        let (mut p, mut q) = (tail, head);
        let mut leave = None;
        while p != q {
            if self.nodes[p as usize].depth + self.nodes[q as usize].depth == 0 {
                // Two trees: no flow can pass, so the tail's side changes over.
                if amount > 0 {
                    leave = Some((p, tail, head));
                    amount = 0;
                }
                break;
            }
            if self.nodes[p as usize].depth >= self.nodes[q as usize].depth {
                let room = self.room(p, false);
                if room < amount {
                    amount = room;
                    leave = Some((p, tail, head));
                }
                p = self.nodes[p as usize].parent;
            } else {
                let room = self.room(q, true);
                if room <= amount {
                    amount = room;
                    leave = Some((q, head, tail));
                }
                q = self.nodes[q as usize].parent;
            }
        }
        if amount > 0 {
            self.flow[enter] += if forward { amount } else { -amount };
            let (top, mut p, mut q) = (p, tail, head);
            while p != top {
                p = self.push(p, false, amount);
            }
            while q != top {
                q = self.push(q, true, amount);
            }
        }
        if let Some((cut, inner, outer)) = leave {
            self.hang(inner, outer, enter, cut);
        }
    }

    fn link(&mut self, v: u32, parent: u32, arc: u32) {
        let next = std::mem::replace(&mut self.nodes[parent as usize].child, v);
        if next != NONE {
            self.nodes[next as usize].prev = v;
        }
        let node = &mut self.nodes[v as usize];
        (node.parent, node.arc, node.next, node.prev) = (parent, arc, next, NONE);
    }

    /// Hangs the subtree of `cut` (or the whole tree) from `outer` by its node `inner`, moving it
    /// so that `arc` is tight.
    fn hang(&mut self, inner: u32, outer: u32, arc: usize, cut: u32) {
        let shift = if self.arcs[arc].v == inner { -self.slack(arc) } else { self.slack(arc) };
        self.path.clear();
        let mut v = inner;
        while v != NONE {
            let Node { parent, arc, next, prev, .. } = self.nodes[v as usize];
            self.path.push((v, arc));
            if parent != NONE {
                if prev == NONE {
                    self.nodes[parent as usize].child = next;
                } else {
                    self.nodes[prev as usize].next = next;
                }
                if next != NONE {
                    self.nodes[next as usize].prev = prev;
                }
            }
            if v == cut {
                break;
            }
            v = parent;
        }
        self.link(inner, outer, arc as u32);
        for k in 1..self.path.len() {
            self.link(self.path[k].0, self.path[k - 1].0, self.path[k - 1].1);
        }
        self.stack.push(inner);
        while let Some(v) = self.stack.pop() {
            self.x[v as usize] += shift;
            let depth = self.nodes[self.nodes[v as usize].parent as usize].depth + 1;
            let node = &mut self.nodes[v as usize];
            node.depth = depth;
            let mut child = node.child;
            while child != NONE {
                self.stack.push(child);
                child = self.nodes[child as usize].next;
            }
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
        let Tree { x, flow, arcs, .. } = optimum(n, arcs, start);
        let mut excess = vec![0; n];
        for (a, f) in arcs.iter().zip(&flow) {
            assert!(-a.under <= *f && *f <= a.over);
            excess[a.u as usize] -= f;
            excess[a.v as usize] += f;
        }
        assert!(excess.iter().all(|&e| e == 0));
        let c = cost(&arcs, &x);
        assert_eq!(c, arcs.iter().zip(&flow).map(|(a, f)| -a.len * f).sum::<i64>());
        assert_eq!(c, cost(&arcs, &solve(n, &arcs, start)));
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
