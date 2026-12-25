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

/// Link to the parent, `NONE` at a root.
#[derive(Clone, Copy)]
struct Link {
    parent: u32,
    arc: u32,
    /// Room for more flow towards and from the parent.
    up: i64,
    down: i64,
}

#[derive(Clone, Copy)]
struct Node {
    x: i64,
    depth: u32,
}

struct Forest {
    arcs: Vec<Arc>,
    /// Out of date for arcs in a tree.
    flow: Vec<i64>,
    /// Arcs at each node: `touching[first[v]..first[v + 1]]`, ascending.
    first: Vec<u32>,
    touching: Vec<u32>,
    nodes: Vec<Node>,
    links: Vec<Link>,
    /// The child each node got last, maybe gone since.
    recent: Vec<u32>,
    /// Names the tree of each node.
    tree: Vec<u32>,
    /// Nodes in preorder: a subtree is a node and the deeper ones that follow it.
    order: Vec<u32>,
    /// Place of each node in `order`.
    at: Vec<u32>,
    /// The subtree that moved last.
    moved: Vec<u32>,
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
        min[root] = min[root].min(t.nodes[v].x);
    }
    let mut x = vec![0; n];
    for v in 0..n {
        x[names[v]] = t.nodes[v].x - min[find(&mut set, v)];
    }
    x
}

fn optimum(mut arcs: Vec<Arc>, x: Vec<i64>) -> Forest {
    // Halving stops at blocks of 16 nodes.
    let level = |a: &Arc| (32 - (a.u ^ a.v).leading_zeros()).max(4);
    // Blocks in post order: a block's arcs follow those of its halves.
    let block = |a: &Arc| ((a.u as u64 | ((1u64 << level(a)) - 1)), level(a));
    arcs.sort_by_key(block);
    // Beyond any sum of penalties, yet safe to add to.
    arcs.iter_mut().filter(|a| a.under >= HARD).for_each(|a| a.under = i64::MAX / 4);

    let n = x.len();
    let mut first = vec![0; n + 1];
    arcs.iter().flat_map(|a| [a.u, a.v]).for_each(|v| first[v as usize] += 1);
    let mut sum = 0;
    for f in &mut first {
        sum += *f;
        *f = sum;
    }
    let mut touching = vec![0; 2 * arcs.len()];
    for (i, a) in arcs.iter().enumerate().rev() {
        for v in [a.u as usize, a.v as usize] {
            first[v] -= 1;
            touching[first[v] as usize] = i as u32;
        }
    }
    let mut t = Forest {
        flow: vec![0; arcs.len()],
        arcs,
        first,
        touching,
        nodes: x.into_iter().map(|x| Node { x, depth: 0 }).collect(),
        at: (0..n as u32).collect(),
        links: vec![Link { parent: NONE, arc: NONE, up: 0, down: 0 }; n],
        recent: vec![0; n],
        tree: (0..n as u32).collect(),
        order: (0..n as u32).collect(),
        moved: Vec::new(),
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

impl Forest {
    fn slack(&self, i: usize) -> i64 {
        let a = &self.arcs[i];
        self.nodes[a.v as usize].x - self.nodes[a.u as usize].x - a.len
    }

    /// How far arc `i` is from where its flow wants it.
    fn error(&self, i: usize) -> i64 {
        let (s, a, f) = (self.slack(i), &self.arcs[i], self.flow[i]);
        (s * i64::from(f < a.over)).max(-s * i64::from(f > -a.under))
    }

    /// Pivots until all of `arcs[from..to]` agree with their slack.
    fn optimise(&mut self, from: usize, to: usize) {
        let block = (to - from).isqrt() / 4 + 10;
        let mut at = from;
        let mut clean = 0;
        self.moved.clear();
        while clean < to - from {
            let (mut worst, mut enter) = (0, 0);
            // One pivot often calls for the next close by.
            if self.moved.len() <= block {
                for &v in &self.moved {
                    let all = self.first[v as usize] as usize..self.first[v as usize + 1] as usize;
                    for &i in self.touching[all].iter().take_while(|&&i| (i as usize) < to) {
                        let error = self.error(i as usize);
                        if error > worst {
                            (worst, enter) = (error, i as usize);
                        }
                    }
                }
            }
            // Else take the worst arc of the next few that hold any.
            if worst == 0 {
                for _ in 0..block {
                    let error = self.error(at);
                    if error > worst {
                        (worst, enter) = (error, at);
                    }
                    at += 1;
                    if at == to {
                        at = from;
                    }
                }
                clean += block;
            }
            self.moved.clear();
            if worst > 0 {
                self.pivot(enter);
                clean = 0;
            }
        }
    }

    fn pivot(&mut self, enter: usize) {
        let a = self.arcs[enter];
        let slack = self.slack(enter);
        let f = self.flow[enter];
        let (tail, head, mut amount) =
            if slack > 0 { (a.u, a.v, a.over - f) } else { (a.v, a.u, f + a.under) };
        // Climb from both ends to where they meet. Of the arcs that block, the last one on the way
        // down to `tail` and up from `head` leaves: this keeps the forest strongly feasible.
        let mut leave = None;
        let (mut p, mut q) = (tail, head);
        if self.tree[tail as usize] != self.tree[head as usize] {
            // No flow can come from another tree. What hangs from the first full arc above
            // `tail`, or else all of its tree, changes over.
            amount = 0;
            while self.links[p as usize].parent != NONE && self.links[p as usize].down > 0 {
                p = self.links[p as usize].parent;
            }
            leave = Some((p, tail, head));
            q = p;
        }
        while p != q {
            if self.nodes[p as usize].depth >= self.nodes[q as usize].depth {
                let link = &self.links[p as usize];
                if link.down < amount {
                    amount = link.down;
                    leave = Some((p, tail, head));
                }
                p = link.parent;
            } else {
                let link = &self.links[q as usize];
                if link.up <= amount {
                    amount = link.up;
                    leave = Some((q, head, tail));
                }
                q = link.parent;
            }
        }
        if amount > 0 {
            self.flow[enter] += if slack > 0 { amount } else { -amount };
            for (from, amount) in [(tail, amount), (head, -amount)] {
                let mut v = from;
                while v != p {
                    let link = &mut self.links[v as usize];
                    link.up += amount;
                    link.down -= amount;
                    v = link.parent;
                }
            }
        }
        if let Some((cut, inner, outer)) = leave {
            self.hang(inner, outer, enter, cut, outer == p);
        }
    }

    /// Cuts the subtree of `cut`, and hangs it from `outer` by its node `inner` and arc `enter`.
    /// `within` says that `outer` is above `cut`.
    fn hang(&mut self, inner: u32, outer: u32, enter: usize, cut: u32, within: bool) {
        let (a, f, slack) = (&self.arcs[enter], self.flow[enter], self.slack(enter));
        let (mut up, mut down, mut shift) = (a.over - f, a.under + f, slack);
        if a.v == inner {
            (up, down, shift) = (down, up, -slack);
        }
        let mut link = Link { parent: outer, arc: enter as u32, up, down };
        let mut depth = self.nodes[outer as usize].depth;
        // Turn the path from `inner` to `cut` around. The preorder of the turned subtree is that
        // of `inner`, then of its old parent without `inner`, and so on.
        let mut v = inner;
        let mut from = self.at[inner as usize] as usize;
        let mut to = from;
        let mut above = loop {
            let old = std::mem::replace(&mut self.links[v as usize], link);
            let (at, level) = (self.at[v as usize] as usize, self.nodes[v as usize].depth);
            depth += 1;
            // Around what moved with the last node, up to where the subtree ends.
            let mut end = to.max(at + 1);
            while end < self.order.len() && self.nodes[self.order[end] as usize].depth > level {
                end += 1;
            }
            let done = self.moved.len();
            self.moved.extend_from_slice(&self.order[at..from]);
            self.moved.extend_from_slice(&self.order[to..end]);
            for &w in &self.moved[done..] {
                let node = &mut self.nodes[w as usize];
                node.x += shift;
                node.depth = node.depth + depth - level;
            }
            (from, to) = (at, end);
            if v == cut {
                if old.parent != NONE {
                    let b = &self.arcs[old.arc as usize];
                    self.flow[old.arc as usize] = b.over - if b.u == v { old.up } else { old.down };
                }
                break old.parent;
            }
            link = Link { parent: v, arc: old.arc, up: old.down, down: old.up };
            v = old.parent;
        };
        if self.tree[inner as usize] != self.tree[outer as usize] {
            for &v in &self.moved {
                self.tree[v as usize] = self.tree[outer as usize];
            }
        }
        // `order[from..to]` moves to the nearest place for a child of `outer`: next to the child
        // that held it, behind the subtree, or right behind `outer`.
        let mut home = self.at[outer as usize] as usize + 1;
        if within {
            home = from;
            while above != outer {
                home = self.at[above as usize] as usize;
                above = self.links[above as usize].parent;
            }
        } else if home <= from {
            let recent = self.recent[outer as usize];
            if recent != inner && self.links[recent as usize].parent == outer {
                home = self.at[recent as usize] as usize + 1;
            }
            let level = self.nodes[outer as usize].depth;
            let inside = |&&w: &&u32| self.nodes[w as usize].depth > level;
            home += self.order[home..from].iter().take_while(inside).count();
            self.recent[outer as usize] = inner;
        }
        let changed = if home <= from {
            self.order.copy_within(home..from, home + to - from);
            self.order[home..home + to - from].copy_from_slice(&self.moved);
            home..to
        } else {
            self.order.copy_within(to..home, from);
            self.order[home + from - to..home].copy_from_slice(&self.moved);
            from..home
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
        let Forest { mut flow, arcs, nodes, links, .. } =
            optimum(arcs.iter().filter(loops).copied().collect(), x);
        let x: Vec<i64> = nodes.iter().map(|node| node.x).collect();
        for (v, link) in links.iter().enumerate().filter(|(_, link)| link.parent != NONE) {
            let i = link.arc as usize;
            flow[i] = arcs[i].over - if arcs[i].u as usize == v { link.up } else { link.down };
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
