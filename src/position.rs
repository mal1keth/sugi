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
use std::collections::BinaryHeap;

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

/// Most work to solve a problem in full: its size times the root of the average row length, about
/// a microsecond each. Beyond it rows are swept into place, and the result is improved slice by
/// slice: first with what is straight joined together, then without.
const LIMIT: f64 = 600_000.0;
/// Blocks per slice in the two steps.
const SLICES: [usize; 2] = [50_000, 8_000];
/// Beyond this even slices take too long.
const HUGE: usize = 250_000;

pub fn place(input: &Input, layers: &Layers) -> Coords {
    place_with(LIMIT, SLICES, input, layers)
}

fn place_with(limit: f64, slices: [usize; 2], input: &Input, layers: &Layers) -> Coords {
    let (y, bands, cluster_y) = heights(input, layers);
    let (x, cluster_x) = columns(limit, slices, input, layers);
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

/// Sweeps over all rows.
const ROUNDS: i64 = 16;
/// Beyond any drawing.
const FAR: i64 = 1 << 40;

/// Centre of each vertex, and the left and right border of each cluster.
///
/// Variables are numbered row by row, left to right, so that terms join nearby numbers; then come
/// each cluster's left and right border.
fn columns(
    limit: f64,
    slices: [usize; 2],
    input: &Input,
    layers: &Layers,
) -> (Vec<f64>, Vec<Span>) {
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
    let (mut arcs, mut base) = constraints(input, layers, &var, true);
    let mut order = None;
    if n > verts {
        // Borders rely on consistent cluster orders; do without if the order has none.
        order = Order::new(n, &arcs);
        if order.is_none() {
            (arcs, base) = constraints(input, layers, &var, false);
        }
    }
    let mut sweeper = Sweeper::new(n, &arcs, first);
    let mut x = vec![0; n];
    let block = leaves(&arcs, &base, &sweeper.terms);
    // Trees are easy to solve if numbered along their branches, and hard to get right by sweeps.
    let forest = input.edges.len() * 10 <= input.nodes.len() * 11;
    let work = n as f64 * (n as f64 / layers.ranks.len().max(1) as f64).sqrt();
    if work <= limit {
        improve(&arcs, &block, &base, None, n, &mut x);
    } else if forest && n <= HUGE {
        improve(&arcs, &block, &base, Some(&walk(n, &sweeper.terms)), n, &mut x);
    } else {
        sweeper.guess(&mut x[..verts]);
        if let Some(order) = order {
            order.repair(&mut x, verts);
            sweeper.relax(&mut x);
        }
        if n <= HUGE {
            let joined = join_straight(&x[..verts], &sweeper.terms, &block);
            let leaders = |b: &Block| (0..).zip(b).filter(|&(v, b)| v == b.0).count();
            if leaders(&joined) * 3 <= leaders(&block) * 2 {
                improve(&arcs, &joined, &base, None, slices[0], &mut x);
            }
            improve(&arcs, &block, &base, None, slices[1], &mut x);
        }
    }
    sweeper.balance(&mut x);
    x.iter_mut().zip(&base).for_each(|(x, base)| *x += base);
    let borders = x[verts..].as_chunks().0.iter().map(|&[l, r]| (l as f64, r as f64)).collect();
    (var.iter().map(|&v| x[v as usize] as f64).collect(), borders)
}

/// The variable each variable moves with (perhaps itself), and its distance from that.
type Block = Vec<(u32, i64)>;

/// Joins leaves of one parent that stand side by side: closing gaps between them never costs.
fn leaves(arcs: &[Arc], base: &[i64], terms: &Terms) -> Block {
    let mut block: Block = (0..base.len() as u32).map(|v| (v, 0)).collect();
    for (a, u, v) in arcs.iter().map(|a| (a, a.u as usize, a.v as usize)) {
        if let ([s], [t]) = (terms.all(u), terms.all(v))
            && a.under >= HARD
            && s.to == t.to
            && s.off + base[u] == t.off + base[v]
        {
            block[v] = block[u];
        }
    }
    block
}

/// Joins vertices along links that are straight in `x`. At most one vertex below lines up with
/// each, and most line up with something, so this halves a problem or better. The optimum is lost
/// but nothing gets worse than `x`.
fn join_straight(x: &[i64], terms: &Terms, block: &Block) -> Block {
    let mut joined = block.clone();
    for v in 0..x.len() {
        let straight = |t: &&Term| x[v] == x[t.to as usize] + t.off;
        let link = terms.of(v, UP).iter().filter(straight).max_by_key(|t| t.over);
        if let Some(t) = link.filter(|_| block[v].0 as usize == v) {
            let (to, d) = joined[t.to as usize];
            joined[v] = (to, d + t.off);
        }
    }
    for (v, &(leader, d)) in (0..).zip(block).filter(|&(v, b)| v != b.0) {
        let (to, e) = joined[leader as usize];
        joined[v as usize] = (to, d + e);
    }
    joined
}

/// Numbers variables along links, branch by branch.
fn walk(n: usize, terms: &Terms) -> Vec<u32> {
    let mut number = vec![u32::MAX; n];
    let mut count = 0;
    let mut stack = Vec::new();
    for root in 0..n {
        stack.push(root as u32);
        while let Some(v) = stack.pop().map(|v| v as usize) {
            if number[v] == u32::MAX {
                number[v] = count;
                count += 1;
                let next = terms.of(v, DOWN).iter().rev().chain(terms.of(v, UP));
                stack.extend(next.map(|t| t.to).filter(|&w| number[w as usize] == u32::MAX));
            }
        }
    }
    number
}

/// Moves blocks to an optimum if there are at most `size`. Otherwise cuts the drawing into
/// vertical slices of that many, each half over the next, and moves the blocks of one slice at a
/// time, which still never makes things worse.
///
/// Vertices without links cannot change the optimum, but long rows of them slow the solver down:
/// the arcs before and after are joined, and they are put back afterwards.
/// The solver likes arcs that are close in the graph to be listed close together: row by row, or
/// by `number` if given.
fn improve(
    arcs: &[Arc],
    block: &Block,
    base: &[i64],
    number: Option<&[u32]>,
    size: usize,
    x: &mut [i64],
) {
    // The nearest linked variable on the left and the distance from it, if there is one.
    let mut from = vec![None; x.len()];
    for a in arcs.iter().filter(|a| a.over > 0 || a.under < HARD) {
        for v in [block[a.u as usize].0, block[a.v as usize].0] {
            from[v as usize] = Some((v, 0));
        }
    }
    let linked: Vec<bool> = from.iter().map(Option::is_some).collect();
    let mut kept: Vec<Arc> = Vec::with_capacity(arcs.len());
    let mut last = vec![usize::MAX; x.len()];
    for a in arcs {
        let ((u, du), (v, dv)) = (block[a.u as usize], block[a.v as usize]);
        let left = from[u as usize].map(|(w, len)| (w, len + a.len + du - dv));
        if !linked[v as usize] {
            from[v as usize] = left;
        } else if let Some((u, len)) = left.filter(|_| u != v) {
            if a.over == 0 && a.under >= HARD {
                // Blocks stay neighbours for many rows.
                match kept.get_mut(last[u as usize]) {
                    Some(k) if k.v == v => {
                        k.len = k.len.max(len);
                        continue;
                    }
                    _ => last[u as usize] = kept.len(),
                }
            }
            kept.push(Arc { u, v, len, ..*a });
        }
    }
    if let Some(number) = number {
        kept.sort_by_key(|a| number[a.u as usize].min(number[a.v as usize]));
    }
    let mut moving: Vec<u32> = (0..x.len() as u32).filter(|&v| linked[v as usize]).collect();
    solve_slices(&kept, &mut moving, base, size, x);
    for (v, &(to, d)) in block.iter().enumerate().filter(|(_, b)| linked[b.0 as usize]) {
        x[v] = x[to as usize] + d;
    }
    let free = |v: u32| block[v as usize].0 == v && !linked[v as usize];
    for a in arcs.iter().filter(|a| free(a.v) && from[a.v as usize].is_some()) {
        x[a.v as usize] = x[a.u as usize] + a.len;
    }
    for a in arcs.iter().rev().filter(|a| free(a.u) && from[a.u as usize].is_none()) {
        x[a.u as usize] = x[a.v as usize] - a.len;
    }
}

fn solve_slices(arcs: &[Arc], moving: &mut [u32], base: &[i64], size: usize, x: &mut [i64]) {
    // Slice `s` holds the halves `s` and `s + 1`.
    let mut half = moving.len().max(1);
    if half > size {
        moving.sort_unstable_by_key(|&v| (x[v as usize] + base[v as usize], v));
        half = size / 2;
    }
    let slices = moving.len().div_ceil(half).max(2) - 1;
    let mut part = vec![0usize; x.len()];
    for (i, &v) in moving.iter().enumerate() {
        part[v as usize] = i / half;
    }
    // Arcs by slice; an arc can matter to four.
    let slices_of = |a: &Arc| {
        let (s, t) = (part[a.u as usize], part[a.v as usize]);
        let (s, t) = (s.min(t), s.max(t));
        let near = [s.wrapping_sub(1), s, if t > s + 1 { t - 1 } else { slices }];
        near.into_iter().chain([if t > s { t } else { slices }]).filter(move |&s| s < slices)
    };
    let mut first = vec![0u32; slices + 2];
    arcs.iter().flat_map(slices_of).for_each(|s| first[s + 2] += 1);
    for s in 2..slices + 2 {
        first[s] += first[s - 1];
    }
    let mut list = vec![0u32; first[slices + 1] as usize];
    for (i, a) in arcs.iter().enumerate() {
        for s in slices_of(a) {
            list[first[s + 1] as usize] = i as u32;
            first[s + 1] += 1;
        }
    }
    let mut id = vec![0u32; x.len()];
    let mut local = Vec::new();
    for s in 0..slices {
        let inside = &moving[s * half..moving.len().min((s + 2) * half)];
        for (&v, i) in inside.iter().zip(1..) {
            id[v as usize] = i;
        }
        // Everything outside is variable 0, at place 0.
        local.clear();
        local.extend(list[first[s] as usize..first[s + 1] as usize].iter().map(|&i| {
            let a = arcs[i as usize];
            let (u, v) = (id[a.u as usize], id[a.v as usize]);
            let fixed = |i: u32, v: u32| if i == 0 { x[v as usize] } else { 0 };
            Arc { u, v, len: a.len + fixed(u, a.u) - fixed(v, a.v), ..a }
        }));
        let best = solve(inside.len() + 1, &local);
        for &v in inside {
            x[v as usize] = best[id[v as usize] as usize] - best[0];
            id[v as usize] = 0;
        }
    }
}

/// All terms of the x problem, hard ones first, and the least place of each variable in its row.
/// The terms are about places relative to that, so all a row has to do is to stay in order.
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
    least.resize(verts.len() + 2 * input.clusters.len(), 0);
    for a in &mut arcs {
        a.len += least[a.u as usize] - least[a.v as usize];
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
    terms: Terms,
    heap: Breaks,
    /// Places found by `settle`.
    out: Vec<i64>,
}

impl Sweeper {
    fn new(n: usize, arcs: &[Arc], first: Vec<usize>) -> Self {
        let mut row = vec![-1; n];
        for (r, w) in (0..).zip(first.windows(2)) {
            row[w[0]..w[1]].fill(r);
        }
        Sweeper { terms: Terms::new(&row, arcs), first, heap: Breaks::default(), out: vec![] }
    }

    /// A good first guess: each row follows the one above, then the one below, several times
    /// over, minding the other side more and more. Ignores borders.
    fn guess(&mut self, x: &mut [i64]) {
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
            let cost = (0..x.len()).map(|v| cost(self.terms.of(v, UP), x[v], x)).sum();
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
        self.fit(x, false);
        for _ in 0..ROUNDS / 2 {
            self.fit(x, true);
            for r in (0..rows).chain((0..rows).rev()) {
                self.shift(r, [8, 8, 8, 1], x);
            }
        }
        self.fit(x, false);
    }

    /// Moves row `r` to a best place.
    fn shift(&mut self, r: usize, scale: [i64; 4], x: &mut [i64]) {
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
                let one = |v: usize| cost(self.terms.all(v), x[v], x);
                row.clone().map(one).fold(0, i64::saturating_add)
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
        let verts = self.first[self.first.len() - 1];
        for b in (verts..x.len()).rev() {
            let (mut low, mut high) = (-FAR, FAR);
            for t in self.terms.all(b) {
                let to = x[t.to as usize] + t.off;
                if t.under >= HARD {
                    low = low.max(to);
                }
                if t.over >= HARD {
                    high = high.min(to);
                }
            }
            x[b] = match (b - verts) % 2 {
                // Clusters without content have no terms.
                _ if loose || high - low == 2 * FAR => (low + high) / 2,
                0 => high,
                _ => low,
            };
        }
    }

    /// Finds the best places for row `r` given all other variables, keeping its order.
    /// `scale` weighs terms up, down and level, and staying put. Of equal optima takes the
    /// leftmost, or the rightmost if `s` is -1.
    ///
    /// Isotonic L1 regression, walking the row along `s`: `heap` holds the breakpoints left of
    /// the optimum of the least cost so far as a function of the last place.
    fn settle(&mut self, r: usize, scale: [i64; 4], s: i64, x: &[i64]) {
        let row = self.first[r]..self.first[r + 1];
        self.heap.clear();
        self.out.clear();
        for i in 0..row.len() {
            let v = if s > 0 { row.start + i } else { row.end - 1 - i };
            let mut pull = scale[3];
            if pull > 0 {
                self.heap.push(s * x[v], 2 * pull);
            }
            for (side, scale) in [UP, DOWN, LEVEL].into_iter().zip(scale).filter(|s| s.1 > 0) {
                for t in self.terms.of(v, side) {
                    let place = s * (x[t.to as usize] + t.off);
                    self.heap.push(place, (t.over + t.under) * scale);
                    pull += if s > 0 { t.over } else { t.under } * scale;
                }
            }
            self.out.push(self.heap.cut(pull));
        }
        // Nothing holds the first few: they stay next to the one that follows.
        let mut at = i64::MAX;
        for to in self.out.iter_mut().rev() {
            at = if *to > i64::MIN { at.min(*to) } else { at };
            *to = s * at;
        }
        if at == i64::MAX {
            self.out.copy_from_slice(&x[row]);
        } else if s < 0 {
            self.out.reverse();
        }
    }
}

/// Breakpoints of a convex function, largest first out. Most arrive in order and go on a stack.
#[derive(Default)]
struct Breaks {
    sorted: Vec<(i64, i64)>,
    rest: BinaryHeap<(i64, i64)>,
}

impl Breaks {
    fn clear(&mut self) {
        self.sorted.clear();
        self.rest.clear();
    }

    fn push(&mut self, place: i64, weight: i64) {
        match self.sorted.last_mut() {
            Some(top) if place == top.0 => top.1 += weight,
            Some(top) if place < top.0 => self.rest.push((place, weight)),
            _ => self.sorted.push((place, weight)),
        }
    }

    /// Removes `weight` from the largest breakpoints and returns the largest left.
    fn cut(&mut self, mut weight: i64) -> i64 {
        loop {
            let stack = self.sorted.last().map_or(i64::MIN, |t| t.0);
            let top = self.rest.peek().map_or(stack, |t| t.0.max(stack));
            if weight == 0 || top == i64::MIN {
                return top;
            }
            let from = if stack == top { self.sorted.pop() } else { self.rest.pop() };
            let left = from.map_or(0, |t| t.1) - weight;
            if left > 0 {
                self.push(top, left);
            }
            weight = (-left).max(0);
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

const UP: usize = 0;
const DOWN: usize = 1;
const LEVEL: usize = 2;

/// Terms of each variable: to the row above, the row below, and then its own row or a border.
struct Terms {
    /// Three slots per variable.
    first: Vec<u32>,
    list: Vec<Term>,
}

impl Terms {
    /// `row` is -1 for borders.
    fn new(row: &[i32], arcs: &[Arc]) -> Self {
        let slot = |v: u32, to: u32| {
            let (r, t) = (row[v as usize], row[to as usize]);
            let side = if r < 0 || t < 0 || r == t { LEVEL } else { usize::from(t > r) };
            3 * v as usize + side
        };
        // Rows are kept in order anyway.
        let within = |a: &Arc| row[a.u as usize] == row[a.v as usize] && row[a.u as usize] >= 0;
        let arcs = || arcs.iter().filter(|a| a.under < HARD || !within(a));
        let mut first = vec![0u32; 3 * row.len() + 2];
        for a in arcs() {
            first[slot(a.u, a.v) + 2] += 1;
            first[slot(a.v, a.u) + 2] += 1;
        }
        for i in 2..first.len() {
            first[i] += first[i - 1];
        }
        let mut list = vec![Term::default(); first[first.len() - 1] as usize];
        let mut add = |slot: usize, term: Term| {
            list[first[slot + 1] as usize] = term;
            first[slot + 1] += 1;
        };
        for a in arcs() {
            add(slot(a.v, a.u), Term { to: a.u, off: a.len, over: a.over, under: a.under });
            add(slot(a.u, a.v), Term { to: a.v, off: -a.len, over: a.under, under: a.over });
        }
        Terms { first, list }
    }

    fn of(&self, v: usize, side: usize) -> &[Term] {
        &self.list[self.first[3 * v + side] as usize..self.first[3 * v + side + 1] as usize]
    }

    fn all(&self, v: usize) -> &[Term] {
        &self.list[self.first[3 * v] as usize..self.first[3 * v + 3] as usize]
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
    /// Every third the way large graphs are.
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
            round: (0..n).map(|_| below(2) == 0).collect(),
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
        let at = match seed % 3 {
            0 => place_with(0.0, [30, 10], &input, &layers),
            _ => place(&input, &layers),
        };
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
