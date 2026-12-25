//! Turns layer orders into coordinates.
//!
//! Heights follow from the tallest node on each layer. For x, vertices become variables of one
//! `simplex::solve` problem: links want zero offset, neighbours keep their distance, and clusters
//! contribute a left and a right border.
use crate::{
    simplex::{Arc, HARD, solve},
    types::{ClusterIn, Input, Kind, Layers, Pt},
};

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
const NONE: u32 = u32::MAX;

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
    let mut y = Vec::with_capacity(n);
    for r in 0..n {
        y.push(if r == 0 {
            above[0]
        } else {
            let sep = input.ranksep * f64::from(layers.gaps.get(r - 1).map_or(1, |g| *g).max(1));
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

/// Centre of each vertex, and the left and right border of each cluster.
fn columns(input: &Input, layers: &Layers) -> (Vec<f64>, Vec<Span>) {
    // Merged bends and clusters rely on consistent orders; drop them if the order has none.
    let merge = std::env::var("NOMERGE").is_err();
    let problem = Problem::new(input, layers, merge, true)
        .or_else(|| Problem::new(input, layers, false, true))
        .or_else(|| Problem::new(input, layers, false, false))
        .expect("separation within layers has no cycles");
    eprintln!("vars {} arcs {}", problem.n, problem.arcs.len());
    let t = std::time::Instant::now();
    let guess = sweep(layers, &problem.rows);
    let mut start = vec![0; problem.n];
    for (&v, &x) in problem.var.iter().zip(&guess) {
        start[v as usize] = x;
    }
    eprintln!("sweep {:?}", t.elapsed());
    let x = solve(problem.n, &problem.arcs, Some(&start));
    let at = |v: usize| x[v] as f64;
    let first = problem.n - 2 * input.clusters.len();
    let borders = (first..problem.n).step_by(2).map(|b| (at(b), at(b + 1))).collect();
    let verts = problem.var.iter().map(|&v| at(v as usize)).collect();
    (verts, borders)
}

struct Problem {
    /// Variable of each vertex. Cluster borders follow, left and right in turn.
    var: Vec<u32>,
    n: usize,
    arcs: Vec<Arc>,
    /// Least distance of each vertex from the one before it in its row.
    rows: Vec<Vec<(u32, i64)>>,
}

impl Problem {
    /// `None` if the separations contradict each other.
    fn new(input: &Input, layers: &Layers, merge: bool, clusters: bool) -> Option<Problem> {
        let verts = &layers.verts;
        let mut pos = vec![0u32; verts.len()];
        for row in &layers.ranks {
            for (i, &v) in row.iter().enumerate() {
                pos[v as usize] = i as u32;
            }
        }
        let (mut var, blocks) = blocks(input, layers, &pos, merge);
        let n = blocks + 2 * input.clusters.len();
        let parent = |c: u32| input.clusters[c as usize].parent.map(|p| p as u32);
        let cluster = |v: u32| if clusters { verts[v as usize].cluster } else { None };
        let left = |c: u32| blocks as u32 + 2 * c;
        let right = |c: u32| left(c) + 1;
        let mut arcs: Vec<Arc> = Vec::with_capacity(verts.len() + layers.links.len());
        // Runs of bends stay neighbours for many layers: widen their last arc instead of adding.
        let mut last = vec![NONE; n];
        let mut apart = |arcs: &mut Vec<Arc>, u: u32, v: u32, len: f64| -> i64 {
            let len = len.ceil() as i64;
            match arcs.get_mut(last[u as usize] as usize) {
                Some(a) if a.v == v => a.len = a.len.max(len),
                _ => {
                    last[u as usize] = arcs.len() as u32;
                    arcs.push(Arc { u, v, len, over: 0, under: HARD });
                }
            }
            len
        };
        let mut rows = Vec::with_capacity(layers.ranks.len());
        let mut used = vec![false; input.clusters.len()];
        let mut row: Vec<Item> = Vec::new();
        for rank in &layers.ranks {
            row.clear();
            let mut gap = 0;
            let mut gaps = Vec::with_capacity(rank.len());
            for (i, &v) in rank.iter().enumerate() {
                let vert = &verts[v as usize];
                let home = cluster(v);
                if let Kind::Spine(c) = vert.kind {
                    // A spine only matters where its cluster has nothing else on the layer.
                    let beside =
                        |j: usize| rank.get(j).is_some_and(|&w| within(input, cluster(w), c));
                    if clusters && !beside(i.wrapping_sub(1)) && !beside(i + 1) {
                        let (l, r) = (left(c), right(c));
                        row.push(Item {
                            enter: l,
                            exit: r,
                            left: 0.0,
                            right: 0.0,
                            home: parent(c),
                            bend: false,
                            vert: 0,
                        });
                        used[c as usize] = true;
                    }
                    continue;
                }
                if let Some(c) = home {
                    used[c as usize] = true;
                }
                let x = var[v as usize];
                let bend = matches!(vert.kind, Kind::Bend(_));
                row.push(Item {
                    enter: x,
                    exit: x,
                    left: vert.left,
                    right: vert.right,
                    home,
                    bend,
                    vert: v,
                });
            }
            for i in 0..=row.len() {
                let mut a = i.checked_sub(1).map(|i| row[i]);
                let mut b = row.get(i).copied();
                // Climb out of clusters until both sides share one. Parents have lower numbers.
                loop {
                    let (ca, cb) = (a.and_then(|a| a.home), b.and_then(|b| b.home));
                    if ca == cb {
                        break;
                    }
                    let c = ca.max(cb).unwrap();
                    let pad = input.clusters[c as usize].pad;
                    let edge = Item {
                        enter: left(c),
                        exit: right(c),
                        left: 0.0,
                        right: 0.0,
                        home: parent(c),
                        bend: false,
                        vert: 0,
                    };
                    let side = if ca > cb { &mut a } else { &mut b };
                    let s = side.unwrap();
                    gap += if ca > cb {
                        apart(&mut arcs, s.exit, edge.exit, s.right + pad[2])
                    } else {
                        apart(&mut arcs, edge.enter, s.enter, s.left + pad[0])
                    };
                    *side = Some(edge);
                }
                if let (Some(a), Some(b)) = (a, b) {
                    let sep = if a.bend || b.bend { input.nodesep / 2.0 } else { input.nodesep };
                    gap += apart(&mut arcs, a.exit, b.enter, a.right + sep + b.left);
                }
                if let Some(b) = row.get(i).filter(|b| b.enter == b.exit) {
                    gaps.push((b.vert, gap));
                    gap = 0;
                }
            }
            rows.push(gaps);
        }
        for c in (0..used.len()).rev().filter(|_| clusters) {
            if used[c] {
                let c = c as u32;
                let ClusterIn { parent, pad, min_width } = input.clusters[c as usize];
                let len = min_width.max(pad[0] + pad[2]).ceil() as i64;
                arcs.push(Arc { u: left(c), v: right(c), len, over: CLUSTER_WEIGHT, under: HARD });
                if let Some(p) = parent {
                    used[p] = true;
                }
            }
        }
        for (e, path) in layers.paths.iter().enumerate() {
            let &[a, b] = &path[..] else { continue };
            if verts[a as usize].rank != verts[b as usize].rank {
                continue;
            }
            let (a, b) = if pos[a as usize] < pos[b as usize] { (a, b) } else { (b, a) };
            let edge = &input.edges[e];
            let near = verts[a as usize].right + verts[b as usize].left;
            let gap = edge.label.map_or(0.0, |l| l.0) + input.nodesep;
            let len = (near + gap).ceil() as i64;
            let under = if edge.label.is_some() { HARD } else { 0 };
            arcs.push(Arc {
                u: var[a as usize],
                v: var[b as usize],
                len,
                over: edge.weight,
                under,
            });
        }
        if !acyclic(n, &arcs) {
            return None;
        }
        for l in &layers.links {
            let (u, v) = (var[l.upper as usize], var[l.lower as usize]);
            if u != v && l.weight > 0 {
                let len = (l.du - l.dl).round() as i64;
                arcs.push(Arc { u, v, len, over: l.weight, under: l.weight });
            }
        }
        // Spines own no variable; give them a harmless one.
        for (v, x) in verts.iter().zip(&mut var) {
            if let Kind::Spine(c) = v.kind {
                *x = left(c);
            }
        }
        Some(Problem { var, n, arcs, rows })
    }
}

/// Something with a place in a row: a vertex, or a whole cluster seen from outside.
#[derive(Clone, Copy)]
struct Item {
    enter: u32,
    exit: u32,
    left: f64,
    right: f64,
    /// Cluster it sits in.
    home: Option<u32>,
    bend: bool,
    vert: u32,
}

fn within(input: &Input, mut c: Option<u32>, outer: u32) -> bool {
    while let Some(i) = c.filter(|&i| i > outer) {
        c = input.clusters[i as usize].parent.map(|p| p as u32);
    }
    c == Some(outer)
}

/// Gives every vertex a variable, one per straight run of bends. Returns the number used.
///
/// Runs that never cross each other or a cluster keep the left-to-right relation acyclic, so
/// between two layers the longest non-crossing set of bend links is merged.
fn blocks(input: &Input, layers: &Layers, pos: &[u32], merge: bool) -> (Vec<u32>, usize) {
    let verts = &layers.verts;
    let mut below = vec![NONE; verts.len()];
    let bend = |v: u32| !matches!(verts[v as usize].kind, Kind::Node(_));
    for l in layers.links.iter().filter(|_| merge) {
        if bend(l.upper) && bend(l.lower) {
            below[l.upper as usize] = l.lower;
        }
    }
    let mut var = vec![NONE; verts.len()];
    let mut n = 0u32;
    let mut here = extents(input, layers, 0);
    for (r, row) in layers.ranks.iter().enumerate() {
        for &v in row {
            if var[v as usize] == NONE && !matches!(verts[v as usize].kind, Kind::Spine(_)) {
                var[v as usize] = n;
                n += 1;
            }
        }
        let next = extents(input, layers, r + 1);
        let (walls, next_walls) = walls(&here, &next);
        let outside = |walls: &[u32], v: u32| walls.partition_point(|&w| w <= 2 * pos[v as usize]);
        let links = row
            .iter()
            .map(|&u| (u, below[u as usize]))
            .filter(|&(u, l)| l != NONE && outside(&walls, u) == outside(&next_walls, l));
        for (u, l) in increasing(links, pos) {
            var[l as usize] = var[u as usize];
        }
        here = next;
    }
    (var, n as usize)
}

/// Each cluster on layer `r` with its first and last position there, by cluster.
fn extents(input: &Input, layers: &Layers, r: usize) -> Vec<(u32, u32, u32)> {
    let mut out: Vec<(u32, u32, u32)> = Vec::new();
    if input.clusters.is_empty() {
        return out;
    }
    let mut last = None;
    for (i, &v) in layers.ranks.get(r).into_iter().flatten().enumerate() {
        let mut c = layers.verts[v as usize].cluster;
        // Close the clusters of the previous vertex, open those of this one.
        for mut c in [last, c].into_iter().filter(|_| c != last) {
            let at = if c == last { i - 1 } else { i } as u32;
            while let Some(k) = c {
                out.push((k, at, at));
                c = input.clusters[k as usize].parent.map(|p| p as u32);
            }
        }
        last = c.take();
    }
    while let Some(k) = last {
        let at = layers.ranks[r].len() as u32 - 1;
        out.push((k, at, at));
        last = input.clusters[k as usize].parent.map(|p| p as u32);
    }
    out.sort_unstable();
    out.dedup_by(|b, a| {
        a.2 = if a.0 == b.0 { b.2 } else { a.2 };
        a.0 == b.0
    });
    out
}

/// Borders of the clusters found on both layers, as sorted doubled positions on each.
fn walls(a: &[(u32, u32, u32)], b: &[(u32, u32, u32)]) -> (Vec<u32>, Vec<u32>) {
    let (mut wa, mut wb) = (Vec::new(), Vec::new());
    for x in a {
        if let Ok(i) = b.binary_search_by_key(&x.0, |y| y.0) {
            wa.extend([2 * x.1, 2 * x.2 + 1]);
            wb.extend([2 * b[i].1, 2 * b[i].2 + 1]);
        }
    }
    wa.sort_unstable();
    wb.sort_unstable();
    (wa, wb)
}

/// Longest subsequence of `links` whose lower ends run strictly left to right.
fn increasing(links: impl Iterator<Item = (u32, u32)>, pos: &[u32]) -> Vec<(u32, u32)> {
    let mut all: Vec<(u32, u32, usize)> = Vec::new();
    // `ends[k]`: link with the leftmost lower end that finishes a sequence of length k + 1.
    let mut ends: Vec<usize> = Vec::new();
    for (u, l) in links {
        let k = ends.partition_point(|&i| pos[all[i].1 as usize] < pos[l as usize]);
        let before = if k == 0 { usize::MAX } else { ends[k - 1] };
        if k == ends.len() {
            ends.push(all.len());
        } else {
            ends[k] = all.len();
        }
        all.push((u, l, before));
    }
    let mut out = Vec::with_capacity(ends.len());
    let mut i = ends.last().copied().unwrap_or(usize::MAX);
    while let Some(&(u, l, before)) = all.get(i) {
        out.push((u, l));
        i = before;
    }
    out
}

/// Whether the hard arcs form a DAG.
fn acyclic(n: usize, arcs: &[Arc]) -> bool {
    topological(n, arcs).len() == n
}

/// Variables ordered along the hard arcs. Those on or behind a cycle are left out.
fn topological(n: usize, arcs: &[Arc]) -> Vec<u32> {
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
    let mut next = vec![0u32; first[n + 1] as usize];
    for a in hard() {
        next[first[a.u as usize + 1] as usize] = a.v;
        first[a.u as usize + 1] += 1;
    }
    let mut out: Vec<u32> = (0..n as u32).filter(|&v| waiting[v as usize] == 0).collect();
    let mut i = 0;
    while let Some(&u) = out.get(i) {
        i += 1;
        for &v in &next[first[u as usize] as usize..first[u as usize + 1] as usize] {
            waiting[v as usize] -= 1;
            if waiting[v as usize] == 0 {
                out.push(v);
            }
        }
    }
    out
}

/// A good guess at x in linear time: each row in turn takes its best place given the row above
/// (then below), several times over.
fn sweep(layers: &Layers, rows: &[Vec<(u32, i64)>]) -> Vec<i64> {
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
    let mut heap = std::collections::BinaryHeap::new();
    let mut low = Vec::new();
    let last = rows.len().max(1) - 1;
    let rounds: usize = std::env::var("ROUNDS").map_or(8, |r| r.parse().unwrap());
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
    heap: &mut std::collections::BinaryHeap<(i64, i64)>,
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
            std::collections::binary_heap::PeekMut::pop(top);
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
