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

/// Largest problem that is solved exactly.
const EXACT: usize = 4_000;

/// Centre of each vertex, and the left and right border of each cluster.
fn columns(input: &Input, layers: &Layers) -> (Vec<f64>, Vec<Span>) {
    let verts = layers.verts.len();
    let n = verts + 2 * input.clusters.len();
    // Borders rely on consistent cluster orders; do without if the order has none.
    let (arcs, rows, order) = [true, false]
        .into_iter()
        .find_map(|clusters| {
            let (arcs, rows) = constraints(input, layers, clusters);
            Order::new(n, &arcs).map(|order| (arcs, rows, order))
        })
        .expect("rows alone have no cycles");
    let mut x = sweep(layers, &rows);
    x.resize(n, i64::MIN);
    order.repair(&mut x, verts);
    if n <= EXACT {
        x = solve(n, &arcs, Some(&x));
    }
    let at = |v: usize| x[v] as f64;
    let borders = (verts..n).step_by(2).map(|b| (at(b), at(b + 1))).collect();
    ((0..verts).map(at).collect(), borders)
}

/// Vertices of a row, each with its least distance from the one before.
type Row = Vec<(u32, i64)>;

/// All terms of the x problem, hard ones first, and the rows they came from.
fn constraints(input: &Input, layers: &Layers, clusters: bool) -> (Vec<Arc>, Vec<Row>) {
    let verts = &layers.verts;
    // Variables: every vertex, then every cluster's left and right border.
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
    let mut rows = Vec::with_capacity(layers.ranks.len());
    let mut pos = vec![0; verts.len()];
    let mut seen = vec![false; input.clusters.len()];
    for rank in &layers.ranks {
        let mut row: Row = Vec::with_capacity(rank.len());
        // Variable, extent to the right and cluster of what stands left of the gap.
        let mut a: Option<(u32, f64, Option<u32>)> = None;
        let mut slim = true;
        for i in 0..=rank.len() {
            let next = rank.get(i).map(|&v| v as usize);
            let mut b = next.map(|v| {
                let home = verts[v].cluster.filter(|_| clusters);
                (v as u32, verts[v].left + spread[v], home)
            });
            let mut gap = 0;
            // Climb out of clusters until both sides share one. Parents have lower numbers.
            loop {
                let (ca, cb) = (a.and_then(|a| a.2), b.and_then(|b| b.2));
                let Some(c) = ca.max(cb).filter(|_| ca != cb) else { break };
                let cluster = &input.clusters[c as usize];
                let home = cluster.parent.map(|p| p as u32);
                seen[c as usize] = true;
                match (&mut a, &mut b) {
                    (Some(a), _) if ca > cb => {
                        gap += apart(a.0, right(c), a.1 + cluster.pad[2]);
                        *a = (right(c), 0.0, home);
                    }
                    (_, Some(b)) => {
                        gap += apart(left(c), b.0, b.1 + cluster.pad[0]);
                        *b = (left(c), 0.0, home);
                    }
                    _ => break,
                }
            }
            let node = next.is_some_and(|v| matches!(verts[v].kind, Kind::Node(_)));
            if let (Some(a), Some(b)) = (a, b) {
                let sep = if slim || !node { input.nodesep / 2.0 } else { input.nodesep };
                gap += apart(a.0, b.0, a.1 + sep + b.1);
            }
            if let Some(v) = next {
                row.push((v as u32, gap));
                pos[v] = i;
                a = Some((
                    v as u32,
                    verts[v].right + spread[v],
                    verts[v].cluster.filter(|_| clusters),
                ));
            }
            slim = !node;
        }
        rows.push(row);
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
            let (a, b) = if pos[a as usize] < pos[b as usize] { (a, b) } else { (b, a) };
            let len = verts[a as usize].right + input.nodesep + verts[b as usize].left;
            pull(a, b, len, edge.weight.max(0), 0);
        }
    }
    for l in layers.links.iter().filter(|l| l.weight > 0) {
        pull(l.upper, l.lower, l.du - l.dl, l.weight, l.weight);
    }
    (arcs, rows)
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

    /// Pushes variables right until every arc holds. Borders (from `borders` on) start at
    /// `i64::MIN` and end up tight around their content.
    fn repair(&self, x: &mut [i64], borders: usize) {
        for &u in &self.order {
            for &(v, len) in &self.next[self.range(u)] {
                x[v as usize] = x[v as usize].max(x[u as usize].saturating_add(len));
            }
        }
        for &u in self.order.iter().rev().filter(|&&u| u as usize >= borders) {
            let limit = self.next[self.range(u)].iter().map(|&(v, len)| x[v as usize] - len);
            if (u as usize - borders).is_multiple_of(2) {
                x[u as usize] = limit.min().unwrap_or(0);
            }
        }
        x.iter_mut().filter(|x| **x == i64::MIN).for_each(|x| *x = 0);
    }
}

/// A good guess at x in linear time: each row in turn takes its best place given the row above
/// (then below), several times over.
fn sweep(layers: &Layers, rows: &[Row]) -> Vec<i64> {
    let n = layers.verts.len();
    let mut x = vec![0i64; n];
    for row in rows {
        let mut at = 0;
        for &(v, gap) in row {
            at += gap;
            x[v as usize] = at;
        }
    }
    let up = Ends::new(n, layers.links.iter().map(|l| (l.lower, l.upper, l.weight, l.du - l.dl)));
    let down = Ends::new(n, layers.links.iter().map(|l| (l.upper, l.lower, l.weight, l.dl - l.du)));
    let mut best = (i64::MAX, Vec::new());
    let mut heap = BinaryHeap::new();
    let mut low = Vec::new();
    let last = rows.len().max(1) - 1;
    let rounds: usize = std::env::var("ROUNDS").map_or(16, |r| r.parse().unwrap());
    for round in 0..rounds {
        for i in 0..rows.len() {
            let (r, near, far) =
                if round % 2 == 0 { (i, &up, &down) } else { (last - i, &down, &up) };
            settle(
                &rows[r],
                [(near, rounds as i64), (far, round as i64)],
                &mut x,
                &mut heap,
                &mut low,
            );
        }
        let cost = (0..n).flat_map(|v| up.of(v as u32).iter().map(move |t| (v, t)));
        let cost = cost.map(|(v, t)| t.1 * (x[v] - x[t.0 as usize] - t.2).abs()).sum();
        if std::env::var("V").is_ok() {
            eprintln!("round {round} {cost}");
        }
        if cost < best.0 {
            best = (cost, x.clone());
        }
    }
    best.1
}

/// Neighbours of each vertex on one side: vertex, weight, wanted offset from it.
struct Ends {
    first: Vec<u32>,
    list: Vec<(u32, i64, i64)>,
}

impl Ends {
    fn new(n: usize, links: impl Iterator<Item = (u32, u32, i64, f64)> + Clone) -> Self {
        let mut first = vec![0u32; n + 2];
        for l in links.clone() {
            first[l.0 as usize + 2] += 1;
        }
        for i in 2..n + 2 {
            first[i] += first[i - 1];
        }
        let mut list = vec![(0, 0, 0); first[n + 1] as usize];
        for (v, u, w, d) in links {
            let at = &mut first[v as usize + 1];
            list[*at as usize] = (u, w, d.round() as i64);
            *at += 1;
        }
        Ends { first, list }
    }

    fn of(&self, v: u32) -> &[(u32, i64, i64)] {
        &self.list[self.first[v as usize] as usize..self.first[v as usize + 1] as usize]
    }
}

/// Moves one row to the places that minimise its links to `near`, keeping order and gaps.
///
/// Isotonic L1 regression: `heap` holds the breakpoints left of the optimum of the best total cost
/// of the row so far as a function of its last position.
fn settle(
    row: &[(u32, i64)],
    sides: [(&Ends, i64); 2],
    x: &mut [i64],
    heap: &mut BinaryHeap<(i64, i64)>,
    low: &mut Vec<i64>,
) {
    heap.clear();
    low.clear();
    let mut shift = 0;
    for &(v, gap) in row {
        shift += gap;
        let mut pull = 0;
        for (side, scale) in sides {
            for &(u, w, d) in side.of(v) {
                heap.push((x[u as usize] + d - shift, 2 * w * scale));
                pull += w * scale;
            }
        }
        while pull > 0 {
            let mut top = heap.peek_mut().unwrap();
            if top.1 > pull {
                top.1 -= pull;
                break;
            }
            pull -= top.1;
            PeekMut::pop(top);
        }
        low.push(heap.peek().map_or(i64::MIN, |t| t.0));
    }
    if heap.is_empty() {
        return;
    }
    let mut at = i64::MAX;
    for (&(v, gap), &l) in row.iter().zip(&*low).rev() {
        if l > i64::MIN {
            at = at.min(l);
        }
        x[v as usize] = at + shift;
        shift -= gap;
    }
}
