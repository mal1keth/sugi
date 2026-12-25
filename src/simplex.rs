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
//! whole: we solve blocks of consecutive nodes, then pairs of blocks, and so on. Nodes count in
//! the order the arcs first mention them, so callers should list arcs that are close in the graph
//! close together (say, rank by rank).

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

#[derive(Clone, Copy)]
struct Node {
    parent: u32,
    /// Arc to the parent, and the room it has for more flow towards and from the parent.
    arc: u32,
    up: i64,
    down: i64,
    /// Nodes in the subtree.
    size: u32,
}

struct Tree {
    arcs: Vec<Arc>,
    /// Out of date for arcs in the tree.
    flow: Vec<i64>,
    nodes: Vec<Node>,
    x: Vec<i64>,
    /// Nodes in preorder, so that a subtree is a slice, and where each node is in it.
    order: Vec<u32>,
    at: Vec<u32>,
    spare: Vec<u32>,
}

/// Integer `x` minimising the total penalty, each connected component shifted to start at 0.
/// `start` is an optional guess; it affects speed, never the optimum.
pub fn solve(n: usize, arcs: &[Arc], start: Option<&[i64]>) -> Vec<i64> {
    let mut number = vec![NONE; n];
    let mut names = Vec::with_capacity(n);
    for v in arcs.iter().flat_map(|a| [a.u, a.v]).chain(0..n as u32) {
        if number[v as usize] == NONE {
            number[v as usize] = names.len() as u32;
            names.push(v as usize);
        }
    }
    let renumber = |a: &Arc| Arc { u: number[a.u as usize], v: number[a.v as usize], ..*a };
    let arcs = arcs.iter().filter(|a| a.u != a.v).map(renumber).collect();
    let t = optimum(arcs, names.iter().map(|&v| start.map_or(0, |s| s[v])).collect());

    // Connected components as disjoint sets.
    let mut set: Vec<usize> = (0..n).collect();
    fn find(set: &mut [usize], mut v: usize) -> usize {
        while set[v] != v {
            set[v] = set[set[v]];
            v = set[v];
        }
        v
    }
    for a in &t.arcs {
        let (u, v) = (find(&mut set, a.u as usize), find(&mut set, a.v as usize));
        set[u.max(v)] = u.min(v);
    }
    let mut min = vec![i64::MAX; n];
    for v in 0..n {
        let root = find(&mut set, v);
        min[root] = min[root].min(t.x[v]);
    }
    let mut x = vec![0; n];
    for v in 0..n {
        x[names[v]] = t.x[v] - min[find(&mut set, v)];
    }
    x
}

fn optimum(mut arcs: Vec<Arc>, x: Vec<i64>) -> Tree {
    // Halving stops at blocks of 16 nodes.
    let level = |a: &Arc| (32 - (a.u ^ a.v).leading_zeros()).max(4);
    // Blocks in post order: a block's arcs follow those of its halves.
    let block = |a: &Arc| ((a.u as u64 | ((1u64 << level(a)) - 1)), level(a));
    arcs.sort_by_key(block);
    // Beyond any sum of penalties, yet safe to add to.
    arcs.iter_mut().filter(|a| a.under >= HARD).for_each(|a| a.under = i64::MAX / 4);
    let n = x.len() as u32;
    let mut t = Tree {
        flow: vec![0; arcs.len()],
        arcs,
        nodes: vec![Node { parent: NONE, arc: NONE, up: 0, down: 0, size: 1 }; x.len()],
        x,
        order: (0..n).collect(),
        at: (0..n).collect(),
        spare: Vec::new(),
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
        let block = (to - from).isqrt() / 4 + 10;
        let mut at = from;
        let mut clean = 0;
        while clean < to - from {
            // The worst arc of the next few that hold any.
            let (mut worst, mut enter) = (0, 0);
            for _ in 0..block {
                let (s, a, f) = (self.slack(at), &self.arcs[at], self.flow[at]);
                let gain = (s * i64::from(f < a.over)).max(-s * i64::from(f > -a.under));
                if gain > worst {
                    (worst, enter) = (gain, at);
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

    fn pivot(&mut self, enter: usize) {
        let a = self.arcs[enter];
        let slack = self.slack(enter);
        let f = self.flow[enter];
        let (tail, head, mut amount) =
            if slack > 0 { (a.u, a.v, a.over - f) } else { (a.v, a.u, f + a.under) };
        // Climb from `tail` to the first node above `head`, then up to it from `head`. Of the arcs
        // that block, the last one on the way down to `tail` and up from `head` leaves: this keeps
        // the tree strongly feasible.
        let mut leave = None;
        let mut top = tail;
        while top != NONE {
            let node = &self.nodes[top as usize];
            if self.at[head as usize].wrapping_sub(self.at[top as usize]) < node.size {
                break;
            }
            // No flow can come from another tree.
            let room = if node.parent == NONE { 0 } else { node.down };
            if room < amount {
                amount = room;
                leave = Some((top, tail, head));
            }
            top = node.parent;
        }
        let mut v = head;
        while v != top && top != NONE {
            let node = &self.nodes[v as usize];
            if node.up <= amount {
                amount = node.up;
                leave = Some((v, head, tail));
            }
            v = node.parent;
        }
        if amount > 0 {
            self.flow[enter] += if slack > 0 { amount } else { -amount };
            for (from, sign) in [(tail, amount), (head, -amount)] {
                let mut v = from;
                while v != top {
                    let node = &mut self.nodes[v as usize];
                    node.up += sign;
                    node.down -= sign;
                    v = node.parent;
                }
            }
        }
        if let Some((cut, inner, outer)) = leave {
            let old = self.nodes[cut as usize];
            if old.parent != NONE {
                let b = &self.arcs[old.arc as usize];
                self.flow[old.arc as usize] = b.over - if b.u == cut { old.up } else { old.down };
            }
            self.hang(inner, outer, enter, cut, if inner == a.v { -slack } else { slack });
            for (from, by) in [(old.parent, old.size.wrapping_neg()), (outer, old.size)] {
                let mut v = from;
                while v != top {
                    let node = &mut self.nodes[v as usize];
                    node.size = node.size.wrapping_add(by);
                    v = node.parent;
                }
            }
        }
    }

    /// Cuts the subtree of `cut`, and hangs it from `outer` by its node `inner` and arc `enter`.
    fn hang(&mut self, inner: u32, outer: u32, enter: usize, cut: u32, shift: i64) {
        let size = self.nodes[cut as usize].size;
        let from = self.at[cut as usize];
        let (a, f) = (&self.arcs[enter], self.flow[enter]);
        let (mut up, mut down) = (a.over - f, a.under + f);
        if a.v == inner {
            (up, down) = (down, up);
        }
        let mut new = Node { parent: outer, arc: enter as u32, up, down, size };
        // Turn the path from `inner` to `cut` around. The preorder of the turned subtree is that
        // of `inner`, then of its old parent without `inner`, and so on.
        self.spare.clear();
        let mut v = inner;
        let (mut lo, mut hi) = (self.at[inner as usize], self.at[inner as usize]);
        loop {
            let old = std::mem::replace(&mut self.nodes[v as usize], new);
            let at = self.at[v as usize];
            self.spare.extend_from_slice(&self.order[at as usize..lo as usize]);
            self.spare.extend_from_slice(&self.order[hi as usize..(at + old.size) as usize]);
            if v == cut {
                break;
            }
            (lo, hi) = (at, at + old.size);
            new =
                Node { parent: v, arc: old.arc, up: old.down, down: old.up, size: size - old.size };
            v = old.parent;
        }
        for &v in &self.spare {
            self.x[v as usize] += shift;
        }
        // Move the slice next to `outer` or to the end of its subtree, whichever is nearer.
        let first = self.at[outer as usize] as usize + 1;
        let last = first - 1 + self.nodes[outer as usize].size as usize;
        let (from, len) = (from as usize, size as usize);
        let way = |to: usize| if to <= from { from - to } else { to - from - len };
        let to = if way(first) <= way(last) { first } else { last };
        let changed = if to <= from {
            self.order.copy_within(to..from, to + len);
            self.order[to..to + len].copy_from_slice(&self.spare);
            to..from + len
        } else {
            self.order.copy_within(from + len..to, from);
            self.order[to - len..to].copy_from_slice(&self.spare);
            from..to
        };
        for i in changed {
            self.at[self.order[i] as usize] = i as u32;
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
        let x = start.map_or_else(|| vec![0; n], |s| s.to_vec());
        let loops = |a: &&Arc| a.u != a.v;
        let Tree { x, mut flow, arcs, nodes, .. } =
            optimum(arcs.iter().filter(loops).copied().collect(), x);
        for (v, node) in nodes.iter().enumerate().filter(|(_, node)| node.parent != NONE) {
            let i = node.arc as usize;
            flow[i] = arcs[i].over - if arcs[i].u as usize == v { node.up } else { node.down };
        }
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
