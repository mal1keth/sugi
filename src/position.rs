//! Turns layer orders into coordinates.
//!
//! Heights follow from the tallest node on each layer. For x, vertices become variables of one
//! `simplex::solve` problem: links want zero offset, neighbours keep their distance, and clusters
//! contribute a left and a right border.
use crate::{
    layers::halved,
    route::fan,
    simplex::{Arc, HARD, solve},
    types::{Input, Kind, Layers, Pt},
};
use std::collections::{BinaryHeap, binary_heap::PeekMut};

pub struct Coords {
    /// Centre of each layer vertex.
    pub verts: Vec<Pt>,
    pub clusters: Vec<(Pt, Pt)>,
    pub size: Pt,
    /// Top and bottom of the nodes on each layer.
    pub bands: Vec<(f64, f64)>,
    pub parents: Vec<Option<u32>>,
}

/// Pull between the borders of a cluster, against link weights.
const CLUSTER_WEIGHT: i64 = 128;
/// Least vertical room between layers and between cluster boxes.
const MIN_GAP: f64 = 8.0;

pub fn place(input: &Input, layers: &Layers) -> Coords {
    let (y, bands, cluster_y) = heights(input, layers);
    let (x, cluster_x) = columns(input, layers);
    let mut left = 0f64;
    let mut right = 0f64;
    let mut bottom = bands.last().map_or(0.0, |b| b.1);
    let outer = |v: usize| (x[v] - layers.verts[v].left, x[v] + layers.verts[v].right);
    let ends = layers.ranks.iter().filter_map(|r| Some((*r.first()?, *r.last()?)));
    for (l, r) in ends.map(|(a, b)| (outer(a as usize).0, outer(b as usize).1)) {
        left = left.min(l);
        right = right.max(r);
    }
    for (x, y) in cluster_x.iter().zip(&cluster_y) {
        left = left.min(x.0);
        right = right.max(x.1);
        bottom = bottom.max(y.1);
    }
    let verts = layers.verts.iter().zip(&x).map(|(v, x)| (x - left, y[v.rank as usize])).collect();
    let clusters = cluster_x.iter().zip(&cluster_y);
    let clusters = clusters.map(|(x, y)| ((x.0 - left, y.0), (x.1 - left, y.1))).collect();
    Coords {
        verts,
        clusters,
        size: (right - left, bottom),
        bands,
        parents: input.clusters.iter().map(|c| c.parent.map(|p| p as u32)).collect(),
    }
}

type Span = (f64, f64);

/// Centre line and node band of each layer, and the top and bottom of each cluster.
fn heights(input: &Input, layers: &Layers) -> (Vec<f64>, Vec<Span>, Vec<Span>) {
    let n = layers.ranks.len();
    let mut half = vec![0f64; n];
    // First and last layer of each cluster, and the extent beyond those layers' centre lines.
    let mut span = vec![(u32::MAX, 0u32); input.clusters.len()];
    let mut reach = vec![(0f64, 0f64); input.clusters.len()];
    let tall = |k: Kind| match k {
        Kind::Node(i) => input.nodes[i as usize].1 / 2.0,
        Kind::Label(e) => input.edges[e as usize].label.map_or(0.0, |l| l.1 / 2.0),
        _ => 0.0,
    };
    for v in &layers.verts {
        half[v.rank as usize] = half[v.rank as usize].max(tall(v.kind));
        if let Some(c) = v.cluster {
            let s = &mut span[c as usize];
            *s = (s.0.min(v.rank), s.1.max(v.rank));
        }
    }
    let parent = |c: usize| input.clusters[c].parent;
    for c in (0..span.len()).rev() {
        if let Some(p) = parent(c) {
            span[p] = (span[p].0.min(span[c].0), span[p].1.max(span[c].1));
        }
    }
    for v in &layers.verts {
        if let Some(c) = v.cluster.map(|c| c as usize) {
            if v.rank == span[c].0 {
                reach[c].0 = reach[c].0.max(tall(v.kind));
            }
            if v.rank == span[c].1 {
                reach[c].1 = reach[c].1.max(tall(v.kind));
            }
        }
    }
    let mut above = half.clone();
    let mut below = half.clone();
    for c in (0..span.len()).rev() {
        if span[c].0 == u32::MAX {
            continue;
        }
        let [_, top, _, bottom] = input.clusters[c].pad;
        reach[c].0 += top;
        reach[c].1 += bottom;
        let (first, last) = (span[c].0 as usize, span[c].1 as usize);
        above[first] = above[first].max(reach[c].0);
        below[last] = below[last].max(reach[c].1);
        if let Some(p) = parent(c) {
            if span[p].0 == span[c].0 {
                reach[p].0 = reach[p].0.max(reach[c].0);
            }
            if span[p].1 == span[c].1 {
                reach[p].1 = reach[p].1.max(reach[c].1);
            }
        }
    }
    let ranksep = if halved(input) { input.ranksep / 2.0 } else { input.ranksep };
    let mut y = Vec::with_capacity(n);
    for r in 0..n {
        y.push(if r == 0 {
            above[0]
        } else {
            let sep = ranksep * f64::from(layers.gaps.get(r - 1).map_or(1, |g| *g).max(1));
            let nodes = half[r - 1] + sep.max(MIN_GAP) + half[r];
            y[r - 1] + nodes.max(below[r - 1] + MIN_GAP + above[r])
        });
    }
    let bands = y.iter().zip(&half).map(|(y, h)| (y - h, y + h)).collect();
    let boxes = span.iter().zip(&reach).map(|(s, r)| match s.0 {
        u32::MAX => (0.0, 0.0),
        _ => (y[s.0 as usize] - r.0, y[s.1 as usize] + r.1),
    });
    let boxes = boxes.collect();
    (y, bands, boxes)
}

/// Sweeps over all rows for a first guess.
const ROUNDS: usize = 16;
/// Largest problem that is solved exactly.
const LIMIT: usize = 100_000;
/// Beyond any drawing.
const FAR: i64 = 1 << 40;

/// Centre of each vertex, and the left and right border of each cluster.
///
/// Variables are numbered row by row, left to right, so that terms join nearby numbers; then come
/// each cluster's left and right border.
fn columns(input: &Input, layers: &Layers) -> (Vec<f64>, Vec<Span>) {
    let verts = layers.verts.len();
    let mut var = vec![0u32; verts];
    let mut first = vec![0];
    for row in &layers.ranks {
        for (i, &v) in (first[first.len() - 1]..).zip(row) {
            var[v as usize] = i as u32;
        }
        first.push(first[first.len() - 1] + row.len());
    }
    let n = verts + 2 * input.clusters.len();
    // Borders rely on consistent cluster orders; do without if the order has none.
    let (arcs, base, order) = [true, false]
        .into_iter()
        .find_map(|clusters| {
            let (arcs, base) = constraints(input, layers, &var, clusters);
            Order::new(n, &arcs).map(|order| (arcs, base, order))
        })
        .expect("rows alone have no cycles");
    let mut sweeper = Sweeper::new(n, &arcs, first, base);
    let mut x = vec![0; n];
    sweeper.guess(&mut x[..verts]);
    order.repair(&mut x, verts);
    sweeper.fit(&mut x, false);
    if n <= LIMIT {
        exact(&arcs, &mut x);
    } else if n > verts {
        sweeper.relax(&mut x);
    }
    sweeper.balance(&mut x);
    let borders = x[verts..].as_chunks().0.iter().map(|&[l, r]| (l as f64, r as f64)).collect();
    (var.iter().map(|&v| x[v as usize] as f64).collect(), borders)
}

/// Moves `x` to an optimum. Vertices without links cannot change it, but long rows of them slow
/// the solver down: the arcs before and after are joined, and they are put back afterwards.
fn exact(arcs: &[Arc], x: &mut [i64]) {
    let free = |a: &Arc| a.over == 0 && a.under >= HARD;
    // The nearest linked variable on the left and the distance from it, if there is one.
    let mut from = vec![None; x.len()];
    for a in arcs.iter().filter(|a| !free(a)) {
        from[a.u as usize] = Some((a.u, 0));
        from[a.v as usize] = Some((a.v, 0));
    }
    let linked: Vec<bool> = from.iter().map(Option::is_some).collect();
    let mut kept = Vec::with_capacity(arcs.len());
    for a in arcs {
        let left = from[a.u as usize].map(|(u, len)| (u, len + a.len));
        if !linked[a.v as usize] {
            from[a.v as usize] = left;
        } else if let Some((u, len)) = left {
            kept.push(Arc { u, len, ..*a });
        }
    }
    let best = solve(x.len(), &kept, Some(x));
    for v in (0..x.len()).filter(|&v| linked[v]) {
        x[v] = best[v];
    }
    for a in arcs.iter().filter(|a| !linked[a.v as usize] && from[a.v as usize].is_some()) {
        x[a.v as usize] = x[a.u as usize] + a.len;
    }
    for a in arcs.iter().rev().filter(|a| from[a.u as usize].is_none()) {
        x[a.u as usize] = x[a.v as usize] - a.len;
    }
}

/// All terms of the x problem, hard ones first, and the least distance of each vertex from the
/// start of its row.
fn constraints(
    input: &Input,
    layers: &Layers,
    var: &[u32],
    clusters: bool,
) -> (Vec<Arc>, Vec<i64>) {
    let verts = &layers.verts;
    let left = |c: u32| verts.len() as u32 + 2 * c;
    let right = |c: u32| left(c) + 1;
    // Parallel edges are drawn side by side.
    let mut spread = vec![0.0; verts.len()];
    for l in layers.links.iter().filter(|l| l.count > 1) {
        let extra = fan(input, l.count as usize) * f64::from(l.count - 1) / 2.0;
        for v in [l.upper, l.lower] {
            if matches!(verts[v as usize].kind, Kind::Bend(_)) {
                spread[v as usize] = extra;
            }
        }
    }
    let mut arcs = Vec::with_capacity(verts.len() + layers.links.len());
    let mut apart = |u: u32, v: u32, len: f64| {
        let len = len.ceil() as i64;
        arcs.push(Arc { u, v, len, over: 0, under: HARD });
        len
    };
    let mut least = Vec::with_capacity(verts.len());
    let mut seen = vec![false; input.clusters.len()];
    for rank in &layers.ranks {
        let mut base = 0;
        // Variable, extent to the right and cluster of what stands left of the gap.
        let mut a: Option<(u32, f64, Option<u32>)> = None;
        let mut slim = true;
        for i in 0..=rank.len() {
            let next = rank.get(i).map(|&v| v as usize);
            let mut b = next.map(|v| {
                let home = verts[v].cluster.filter(|_| clusters);
                (var[v], verts[v].left + spread[v], home)
            });
            // Climb out of clusters until both sides share one. Parents have lower numbers.
            loop {
                let (ca, cb) = (a.and_then(|a| a.2), b.and_then(|b| b.2));
                let Some(c) = ca.max(cb).filter(|_| ca != cb) else { break };
                let cluster = &input.clusters[c as usize];
                let home = cluster.parent.map(|p| p as u32);
                seen[c as usize] = true;
                match (&mut a, &mut b) {
                    (Some(a), _) if ca > cb => {
                        base += apart(a.0, right(c), a.1 + cluster.pad[2]);
                        *a = (right(c), 0.0, home);
                    }
                    (_, Some(b)) => {
                        base += apart(left(c), b.0, b.1 + cluster.pad[0]);
                        *b = (left(c), 0.0, home);
                    }
                    _ => break,
                }
            }
            let node = next.is_some_and(|v| matches!(verts[v].kind, Kind::Node(_)));
            if let (Some(a), Some(b)) = (a, b) {
                let sep = if slim || !node { input.nodesep / 2.0 } else { input.nodesep };
                base += apart(a.0, b.0, a.1 + sep + b.1);
            }
            if let Some(v) = next {
                least.push(base);
                a = Some((
                    var[v],
                    verts[v].right + spread[v],
                    verts[v].cluster.filter(|_| clusters),
                ));
            }
            slim = !node;
        }
    }
    for (c, cluster) in input.clusters.iter().enumerate().filter(|c| seen[c.0]) {
        let len = cluster.min_width.max(cluster.pad[0] + cluster.pad[2]).ceil() as i64;
        let (u, v) = (left(c as u32), right(c as u32));
        arcs.push(Arc { u, v, len, over: CLUSTER_WEIGHT, under: HARD });
    }
    let mut pull = |u: u32, v: u32, len: f64, over: i64, under: i64| {
        arcs.push(Arc { u, v, len: len.round() as i64, over, under });
    };
    for (edge, path) in input.edges.iter().zip(&layers.paths) {
        if let &[a, b] = &path[..]
            && verts[a as usize].rank == verts[b as usize].rank
        {
            let (a, b) = if var[a as usize] < var[b as usize] { (a, b) } else { (b, a) };
            let len = verts[a as usize].right + input.nodesep + verts[b as usize].left;
            pull(var[a as usize], var[b as usize], len, edge.weight.max(0), 0);
        }
    }
    for l in layers.links.iter().filter(|l| l.weight > 0) {
        let (u, v) = (var[l.upper as usize], var[l.lower as usize]);
        pull(u, v, l.du - l.dl, l.weight, l.weight);
    }
    (arcs, least)
}

/// The hard arcs as a graph, with its variables in topological order.
struct Order {
    order: Vec<u32>,
    first: Vec<u32>,
    next: Vec<(u32, i64)>,
}

impl Order {
    /// `None` if the arcs form a cycle.
    fn new(n: usize, arcs: &[Arc]) -> Option<Order> {
        let mut first = vec![0u32; n + 2];
        let mut waiting = vec![0u32; n];
        let hard = || arcs.iter().filter(|a| a.under >= HARD);
        for a in hard() {
            first[a.u as usize + 2] += 1;
            waiting[a.v as usize] += 1;
        }
        for i in 2..n + 2 {
            first[i] += first[i - 1];
        }
        let mut next = vec![(0, 0); first[n + 1] as usize];
        for a in hard() {
            let at = &mut first[a.u as usize + 1];
            next[*at as usize] = (a.v, a.len);
            *at += 1;
        }
        let order = (0..n as u32).filter(|&v| waiting[v as usize] == 0).collect();
        let mut dag = Order { order, first, next };
        let mut i = 0;
        while let Some(&u) = dag.order.get(i) {
            i += 1;
            for k in dag.range(u) {
                let v = dag.next[k].0;
                waiting[v as usize] -= 1;
                if waiting[v as usize] == 0 {
                    dag.order.push(v);
                }
            }
        }
        (i == n).then_some(dag)
    }

    fn range(&self, u: u32) -> std::ops::Range<usize> {
        self.first[u as usize] as usize..self.first[u as usize + 1] as usize
    }

    /// Moves variables apart until every arc holds: halfway between pushing to the right only and
    /// to the left only. Forgets the places of borders (all from `borders` on).
    fn repair(&self, x: &mut [i64], borders: usize) {
        let (mut left, mut right) = (x.to_vec(), x.to_vec());
        left[borders..].fill(FAR);
        right[borders..].fill(-FAR);
        for &u in &self.order {
            for &(v, len) in &self.next[self.range(u)] {
                right[v as usize] = right[v as usize].max(right[u as usize] + len);
            }
        }
        for &u in self.order.iter().rev() {
            for &(v, len) in &self.next[self.range(u)] {
                left[u as usize] = left[u as usize].min(left[v as usize] - len);
            }
        }
        for ((x, l), r) in x.iter_mut().zip(left).zip(right) {
            *x = (l + r).div_euclid(2);
        }
    }
}

/// Moves whole rows to their best place given the others.
struct Sweeper {
    /// First variable of each row, then the end of the last.
    first: Vec<usize>,
    /// Least distance of each variable from the start of its row.
    base: Vec<i64>,
    /// Terms tying each variable to the rows above, below, and to its own row; and all those
    /// with a border.
    up: Ends,
    down: Ends,
    level: Ends,
    heap: BinaryHeap<(i64, i64)>,
    /// Places found by `settle`.
    out: Vec<i64>,
}

impl Sweeper {
    fn new(n: usize, arcs: &[Arc], first: Vec<usize>, base: Vec<i64>) -> Self {
        let mut row = vec![-1; n];
        for (r, w) in (0..).zip(first.windows(2)) {
            row[w[0]..w[1]].fill(r);
        }
        let side = |want: fn(i32, i32) -> bool| {
            let row = |v: u32| row[v as usize];
            // Distances within a row are in `base`.
            let within = |a: &Arc| row(a.u) == row(a.v) && row(a.u) >= 0;
            let terms = arcs.iter().filter(|a| !within(a) || a.under < HARD);
            let terms = terms.flat_map(|a| {
                let behind = Term { to: a.u, off: a.len, over: a.over, under: a.under };
                let ahead = Term { to: a.v, off: -a.len, over: a.under, under: a.over };
                [(a.v, behind), (a.u, ahead)]
            });
            Ends::new(n, terms.filter(move |(v, t)| want(row(*v), row(t.to))))
        };
        Sweeper {
            up: side(|v, to| to >= 0 && to < v),
            down: side(|v, to| v >= 0 && to > v),
            level: side(|v, to| v < 0 || to < 0 || to == v),
            first,
            base,
            heap: BinaryHeap::new(),
            out: Vec::new(),
        }
    }

    /// A good first guess: each row follows the one above, then the one below, several times
    /// over, minding the other side more and more. Ignores borders.
    fn guess(&mut self, x: &mut [i64]) {
        x.copy_from_slice(&self.base);
        let rows = self.first.len() - 1;
        let mut best = (i64::MAX, Vec::new());
        for round in 0..ROUNDS {
            for r in 0..rows {
                if round % 2 == 0 {
                    self.shift(r, [ROUNDS, round, 0, 0], x);
                } else {
                    self.shift(rows - 1 - r, [round, ROUNDS, 0, 0], x);
                }
            }
            let cost = (0..x.len()).map(|v| cost(self.up.of(v), x[v], x)).sum();
            if cost < best.0 {
                best = (cost, x.to_vec());
            }
        }
        x.copy_from_slice(&best.1);
    }

    /// Improves a layout with clusters, giving their borders some slack between sweeps. Vertices
    /// that gain nothing stay.
    fn relax(&mut self, x: &mut [i64]) {
        let rows = self.first.len() - 1;
        for _ in 0..ROUNDS / 2 {
            self.fit(x, true);
            for r in (0..rows).chain((0..rows).rev()) {
                self.shift(r, [8, 8, 8, 1], x);
            }
        }
        self.fit(x, false);
    }

    /// Moves row `r` to a best place.
    fn shift(&mut self, r: usize, scale: [usize; 4], x: &mut [i64]) {
        self.settle(r, scale, 1, x);
        x[self.first[r]..self.first[r + 1]].copy_from_slice(&self.out);
    }

    /// Centres vertices that can move at no cost, and saves what single rows still can.
    fn balance(&mut self, x: &mut [i64]) {
        let rows = self.first.len() - 1;
        for r in (0..rows).chain((0..rows).rev()) {
            // Halfway between the leftmost and the rightmost optimum is one, too.
            self.settle(r, [1, 1, 1, 0], 1, x);
            let left = std::mem::take(&mut self.out);
            self.settle(r, [1, 1, 1, 0], -1, x);
            for (right, left) in self.out.iter_mut().zip(left) {
                *right = (left + *right).div_euclid(2);
            }
            // Terms within the row can still make this worse.
            let row = self.first[r]..self.first[r + 1];
            let total = |x: &[i64]| -> i64 {
                let one =
                    |v: usize| [&self.up, &self.down, &self.level].map(|s| cost(s.of(v), x[v], x));
                row.clone().flat_map(one).fold(0, i64::saturating_add)
            };
            let before = total(x);
            x[row.clone()].swap_with_slice(&mut self.out);
            if total(x) > before {
                x[row].swap_with_slice(&mut self.out);
            }
        }
    }

    /// Fits cluster borders around their content, or `loose`ly halfway to what is outside.
    fn fit(&self, x: &mut [i64], loose: bool) {
        for b in (self.base.len()..x.len()).rev() {
            let (mut low, mut high) = (-FAR, FAR);
            for t in self.level.of(b) {
                let to = x[t.to as usize] + t.off;
                if t.under >= HARD {
                    low = low.max(to);
                }
                if t.over >= HARD {
                    high = high.min(to);
                }
            }
            x[b] = match (b - self.base.len()) % 2 {
                // Clusters without content have no terms.
                _ if loose || high - low == 2 * FAR => (low + high) / 2,
                0 => high,
                _ => low,
            };
        }
    }

    /// Finds the best places for row `r` given all other variables, keeping order and distances.
    /// `scale` weighs terms up, down and level, and staying put. Of equal optima takes the
    /// leftmost, or the rightmost if `s` is -1.
    ///
    /// Isotonic L1 regression, walking the row along `s`: `heap` holds the breakpoints left of
    /// the optimum of the least cost so far as a function of the last place.
    fn settle(&mut self, r: usize, scale: [usize; 4], s: i64, x: &[i64]) {
        let row = self.first[r]..self.first[r + 1];
        let sides = [(&self.up, scale[0]), (&self.down, scale[1]), (&self.level, scale[2])];
        self.heap.clear();
        self.out.clear();
        let nth = |i: usize| if s > 0 { row.start + i } else { row.end - 1 - i };
        for v in (0..row.len()).map(nth) {
            let mut pull = scale[3] as i64;
            if pull > 0 {
                self.heap.push((s * (x[v] - self.base[v]), 2 * pull));
            }
            for (side, scale) in sides.iter().filter(|s| s.1 > 0) {
                for t in side.of(v) {
                    let place = s * (x[t.to as usize] + t.off - self.base[v]);
                    self.heap.push((place, (t.over + t.under) * *scale as i64));
                    pull += if s > 0 { t.over } else { t.under } * *scale as i64;
                }
            }
            while pull > 0 {
                let Some(mut top) = self.heap.peek_mut() else { break };
                if top.1 > pull {
                    top.1 -= pull;
                    break;
                }
                pull -= top.1;
                PeekMut::pop(top);
            }
            self.out.push(self.heap.peek().map_or(i64::MIN, |t| t.0));
        }
        let mut at = i64::MAX;
        for (i, to) in self.out.iter_mut().enumerate().rev() {
            let v = nth(i);
            // Nothing holds the first few: they stay next to the one that follows.
            at = if *to > i64::MIN { at.min(*to) } else { at };
            *to = if at < i64::MAX { s * at + self.base[v] } else { x[v] };
        }
        if s < 0 {
            self.out.reverse();
        }
    }
}

/// Penalty of a variable on its distance from another: wants to be at `x[to] + off`.
#[derive(Clone, Copy, Default)]
struct Term {
    to: u32,
    off: i64,
    over: i64,
    under: i64,
}

fn cost(terms: &[Term], at: i64, x: &[i64]) -> i64 {
    let one = |t: &Term| match at - x[t.to as usize] - t.off {
        d if d > 0 => d.saturating_mul(t.over),
        d => (-d).saturating_mul(t.under),
    };
    terms.iter().map(one).fold(0, i64::saturating_add)
}

/// The terms of each variable, as offsets into one array.
struct Ends {
    first: Vec<u32>,
    list: Vec<Term>,
}

impl Ends {
    fn new(n: usize, terms: impl Iterator<Item = (u32, Term)> + Clone) -> Self {
        let mut first = vec![0u32; n + 2];
        for (v, _) in terms.clone() {
            first[v as usize + 2] += 1;
        }
        for i in 2..n + 2 {
            first[i] += first[i - 1];
        }
        let mut list = vec![Term::default(); first[n + 1] as usize];
        for (v, t) in terms {
            let at = &mut first[v as usize + 1];
            list[*at as usize] = t;
            *at += 1;
        }
        Ends { first, list }
    }

    fn of(&self, v: usize) -> &[Term] {
        &self.list[self.first[v] as usize..self.first[v + 1] as usize]
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{
        layers::build,
        order::order,
        types::{ClusterIn, EdgeIn, Port},
    };

    /// A random graph with clusters, labels, ports, flat edges, loops and parallel edges, laid out.
    pub fn random(seed: u64) -> (Input, Layers, Coords) {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 20) as usize % n
        };
        let n = 2 + below(40);
        let clusters = below(4);
        let port = |below: &mut dyn FnMut(usize) -> usize| match below(12) {
            0 => Port { at: (0.0, 5.0), side: Some((0.0, 1.0)) },
            1 => Port { at: (0.0, -5.0), side: Some((0.0, -1.0)) },
            2 => Port { at: (5.0, 0.0), side: Some((1.0, 0.0)) },
            3 => Port { at: (-5.0, 0.0), side: Some((-1.0, 0.0)) },
            _ => Port::default(),
        };
        let edges = (0..below(3 * n)).map(|_| EdgeIn {
            tail: below(n),
            head: below(n),
            weight: 1,
            minlen: 1,
            constraint: true,
            tail_port: port(&mut below),
            head_port: port(&mut below),
            label: (below(6) == 0).then_some((30.0, 12.0)),
        });
        let edges = edges.collect();
        let input = Input {
            nodes: (0..n).map(|_| (10.0 + below(80) as f64, 10.0 + below(60) as f64)).collect(),
            cluster_of: (0..n).map(|_| below(clusters + 1).checked_sub(1)).collect(),
            edges,
            clusters: (0..clusters)
                .map(|c| ClusterIn {
                    parent: (c == 2).then_some(0),
                    pad: [8.0, 20.0, 8.0, 8.0],
                    min_width: 40.0,
                })
                .collect(),
            nodesep: 18.0,
            ranksep: 36.0,
            ..Default::default()
        };
        let ranks = 1 + below(8);
        let rank: Vec<i64> = (0..n).map(|_| below(ranks) as i64).collect();
        let low = rank.iter().min().copied().unwrap();
        let mut layers = build(&input, &rank.iter().map(|r| r - low).collect::<Vec<_>>());
        order(&input, &mut layers);
        let at = place(&input, &layers);
        (input, layers, at)
    }

    #[test]
    fn rows_keep_apart_and_clusters_hold_their_own() {
        for seed in 1..300 {
            let (input, layers, at) = random(seed);
            for row in &layers.ranks {
                for (&a, &b) in row.iter().zip(&row[1..]) {
                    let (u, v) = (&layers.verts[a as usize], &layers.verts[b as usize]);
                    let (x, y) = (at.verts[a as usize].0, at.verts[b as usize].0);
                    assert!(x + u.right + input.nodesep / 2.0 <= y - v.left, "seed {seed}");
                }
            }
            for (c, &((x0, y0), (x1, y1))) in at.clusters.iter().enumerate() {
                for (v, &(x, y)) in layers.verts.iter().zip(&at.verts) {
                    let mut home = v.cluster;
                    while home.is_some_and(|h| h > c as u32) {
                        home = at.parents[home.unwrap() as usize];
                    }
                    if home == Some(c as u32) {
                        assert!(x0 <= x - v.left && x + v.right <= x1, "seed {seed}");
                        assert!(y0 < y && y < y1, "seed {seed}");
                    } else if y0 < y && y < y1 {
                        assert!(x + v.right <= x0 || x1 <= x - v.left, "seed {seed}");
                    }
                }
            }
            assert!(at.size.0.is_finite() && at.size.1.is_finite());
        }
    }
}
