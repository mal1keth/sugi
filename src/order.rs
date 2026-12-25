//! Orders each layer to reduce edge crossings.
//!
//! Every connected component is ordered on its own. A layer of a component is a tree of items:
//! vertices, and one group per cluster holding that cluster's items, so clusters are contiguous by
//! construction.
//!
//! 1. A depth-first search lays out a spanning tree almost without crossings (`unfold`).
//! 2. Barycenter sweeps settle the big picture, first one-sided, then with neighbours above and
//!    below counting more and more evenly, which does far better on dense graphs.
//! 3. Local search moves single items (`sift`), then long edges and hanging parts as a whole
//!    (`relocate`), to where they cross least.
use crate::types::{Input, Layers, Link};
use std::{
    cmp::{Ordering, Reverse},
    collections::HashSet,
    mem::replace,
    ops::Range,
};

const NONE: u32 = u32::MAX;
/// Cost of an impossible place.
const FAR: i64 = 1 << 40;
/// Cost of each item that a flat edge passes; running right to left costs 1.
const PASS: i64 = 2;
const UP: usize = 0;
const DOWN: usize = 1;

/// Edge crossings, counting every input edge once. Ports count: edges that leave one node in the
/// wrong order cross.
pub fn crossings(layers: &Layers) -> u64 {
    let g = Graph::new(layers, &(0..layers.verts.len() as u32).collect::<Vec<_>>());
    let mut x = vec![0; layers.verts.len()];
    layers.ranks.iter().for_each(|r| number(r, &mut x));
    layers.ranks.iter().map(|r| g.crossings_below(r, &x)).sum()
}

/// Permutes `layers.ranks`. Clusters stay contiguous, and sibling clusters keep one
/// left-to-right order on every rank they share.
pub fn order(input: &Input, layers: &mut Layers) {
    let (mut s, old) = Search::new(input, layers);
    (0..s.comps.len()).for_each(|c| s.solve(c));
    layers.ranks.iter_mut().for_each(Vec::clear);
    for row in &s.rows {
        let verts = s.order[row.verts.clone()].iter().map(|&v| old[v as usize]);
        layers.ranks[row.rank as usize].extend(verts);
    }
}

/// One end of a link, seen from the other. Ports are numbered left to right on each side of a
/// vertex, up to 255.
struct End {
    to: u32,
    port: u32,
    own_port: u32,
    count: u32,
}

/// Neighbours in flat arrays, by side and own port.
struct Graph {
    start: [Vec<u32>; 2],
    ends: [Vec<End>; 2],
}

impl Graph {
    /// `id[v]` is the number `layers.verts[v]` goes by here.
    fn new(layers: &Layers, id: &[u32]) -> Graph {
        let links = &layers.links;
        let at = |side: usize, l: &Link| match side {
            UP => (id[l.lower as usize], l.dl),
            _ => (id[l.upper as usize], l.du),
        };
        let mut port = [vec![0; links.len()], vec![0; links.len()]];
        let sorted = [UP, DOWN].map(|side| {
            let keys: Vec<u32> = links.iter().map(|l| at(side, l).0).collect();
            let (start, mut items) = group_by(id.len(), &keys);
            for w in start.windows(2) {
                let mine = &mut items[w[0] as usize..w[1] as usize];
                let x = |l: u32| at(side, &links[l as usize]).1;
                mine.sort_by(|&a, &b| x(a).total_cmp(&x(b)));
                for w in mine.windows(2) {
                    let next = port[side][w[0] as usize] + u32::from(x(w[0]) < x(w[1]));
                    port[side][w[1] as usize] = next.min(255);
                }
            }
            (start, items)
        });
        let ends = [UP, DOWN].map(|side| {
            let end = |&l: &u32| {
                let link = &links[l as usize];
                let (port, own_port) = (port[1 - side][l as usize], port[side][l as usize]);
                End { to: at(1 - side, link).0, port, own_port, count: link.count }
            };
            sorted[side].1.iter().map(end).collect()
        });
        Graph { start: sorted.map(|s| s.0), ends }
    }

    fn ends(&self, side: usize, v: u32) -> &[End] {
        let start = &self.start[side][v as usize..];
        &self.ends[side][start[0] as usize..start[1] as usize]
    }

    fn near(&self, v: u32) -> impl DoubleEndedIterator<Item = u32> + Clone {
        self.ends(UP, v).iter().chain(self.ends(DOWN, v)).map(|e| e.to)
    }

    /// Crossings between a layer and the one below: inversions, counted by merge sort.
    fn crossings_below(&self, verts: &[u32], x: &[u32]) -> u64 {
        let mut ends = vec![];
        for &v in verts {
            let first = ends.len();
            let mine = self.ends(DOWN, v).iter();
            ends.extend(mine.map(|e| (e.own_port, x[e.to as usize] + e.port, u64::from(e.count))));
            ends[first..].sort_unstable();
        }
        if ends.is_sorted_by_key(|e| e.1) {
            return 0;
        }
        let (mut out, mut total, mut width) = (ends.clone(), 0, 1);
        while width < ends.len() {
            for (from, to) in ends.chunks(2 * width).zip(out.chunks_mut(2 * width)) {
                let (l, r) = from.split_at(width.min(from.len()));
                if r.is_empty() || l[width - 1].1 <= r[0].1 {
                    to.clone_from_slice(from);
                    continue;
                }
                let mut left: u64 = l.iter().map(|e| e.2).sum();
                let (mut i, mut j) = (0, 0);
                for to in to {
                    if j == r.len() || i < l.len() && l[i].1 <= r[j].1 {
                        left -= l[i].2;
                        *to = l[i];
                        i += 1;
                    } else {
                        total += left * r[j].2;
                        *to = r[j];
                        j += 1;
                    }
                }
            }
            std::mem::swap(&mut ends, &mut out);
            width *= 2;
        }
        total
    }
}

/// Indices of `keys` by key, which must be below `n`, and where each key starts.
fn group_by(n: usize, keys: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let mut start = vec![0; n + 2];
    keys.iter().for_each(|&k| start[k as usize + 2] += 1);
    (0..=n).for_each(|k| start[k + 1] += start[k]);
    let mut items = vec![0; keys.len()];
    for (i, &k) in keys.iter().enumerate() {
        items[start[k as usize + 1] as usize] = i as u32;
        start[k as usize + 1] += 1;
    }
    start.pop();
    (start, items)
}

/// Positions of a layer's vertices, in steps of 256 to leave room for ports.
fn number(verts: &[u32], x: &mut [u32]) {
    verts.iter().enumerate().for_each(|(i, &v)| x[v as usize] = (i as u32) << 8);
}

/// The partners of `v` in a sorted list of pairs.
fn firsts(pairs: &[(u32, u32)], v: u32) -> impl Iterator<Item = u32> + Clone {
    pairs[pairs.partition_point(|p| p.0 < v)..].iter().take_while(move |p| p.0 == v).map(|p| p.1)
}

fn find(set: &mut [u32], mut a: u32) -> u32 {
    while set[a as usize] != a {
        set[a as usize] = set[set[a as usize] as usize];
        a = set[a as usize];
    }
    a
}

/// A position and a number of edges.
type Step = (u32, i64);

/// A connected component.
struct Comp {
    /// Top to bottom.
    rows: Range<usize>,
    clusters: Vec<u32>,
    /// Vertices and edge ends, the unit of `work`.
    size: u64,
}

/// One layer of one component.
struct Row {
    rank: u32,
    /// The vertices, and their range in `Search::order`.
    verts: Range<usize>,
    /// Parents before children; the first is the root.
    groups: Range<usize>,
    /// Edges to the row above and below.
    edges: [f64; 2],
}

/// The part of a cluster on one layer, or a whole row.
struct Group {
    cluster: u32,
    kids: Range<usize>,
    has_flats: bool,
    /// Leftmost vertex inside, and the number of vertices.
    lead: u32,
    size: u32,
}

/// State of the search. Vertices are numbered row by row; item `i` is vertex `i`, or group `i - n`.
struct Search {
    g: Graph,
    n: usize,
    comps: Vec<Comp>,
    rows: Vec<Row>,
    groups: Vec<Group>,
    groups_of: Vec<Vec<u32>>,
    /// Enclosing group of each item.
    parent: Vec<u32>,
    kids: Vec<u32>,
    /// Vertices of each row, left to right, and the position of each.
    order: Vec<u32>,
    x: Vec<u32>,
    /// Where each item wants to be, from 0 to 1; NaN to stay in place.
    key: Vec<f64>,
    /// Sum and number of the keys inside each cluster; `place` is the order that follows.
    want: Vec<(f64, f64)>,
    place: Vec<u32>,
    /// Flat edges between items of one group as `(tail, head)` and `(head, tail)`, sorted.
    flats: [Vec<(u32, u32)>; 2],
    /// Items that `sift` has to look at.
    dirty: Vec<bool>,
    /// Scratch: index of each item in its group.
    index: Vec<u32>,
    work: u64,
}

impl Search {
    /// Also returns the vertex in `layers` that each vertex here stands for.
    fn new(input: &Input, layers: &Layers) -> (Search, Vec<u32>) {
        let verts = &layers.verts;
        let (n, k) = (verts.len(), input.clusters.len());
        let outer = |c: u32| input.clusters[c as usize].parent.map(|p| p as u32);

        // Components of vertices and clusters.
        let mut set: Vec<u32> = (0..(n + k) as u32).collect();
        let mut join = |a: u32, b: u32| {
            let (a, b) = (find(&mut set, a), find(&mut set, b));
            set[a.max(b) as usize] = a.min(b);
        };
        let flat =
            |p: &&Vec<u32>| p.len() == 2 && verts[p[0] as usize].rank == verts[p[1] as usize].rank;
        layers.links.iter().for_each(|l| join(l.upper, l.lower));
        layers.paths.iter().filter(flat).for_each(|p| join(p[0], p[1]));
        for (v, c) in verts.iter().enumerate().filter_map(|(v, vert)| Some((v, vert.cluster?))) {
            join(v as u32, n as u32 + c);
        }
        for (c, p) in (0..k as u32).filter_map(|c| Some((c, outer(c)?))) {
            join(n as u32 + c, n as u32 + p);
        }

        // Rows: layers of a component. Vertices are numbered by row.
        let mut span = vec![(NONE, 0); n];
        for (v, vert) in verts.iter().enumerate() {
            let s = &mut span[find(&mut set, v as u32) as usize];
            *s = (s.0.min(vert.rank), s.1.max(vert.rank));
        }
        let (mut comps, mut rows, mut base) = (vec![], vec![], vec![0; n]);
        for v in (0..n).filter(|&v| span[v].0 != NONE) {
            base[v] = rows.len() as u32;
            let row = |rank| Row { rank, verts: 0..0, groups: 0..0, edges: [0.0; 2] };
            rows.extend((span[v].0..=span[v].1).map(row));
            comps.push(Comp { rows: base[v] as usize..rows.len(), clusters: vec![], size: 0 });
        }
        let row_of = |v: usize| {
            let root = find(&mut set, v as u32) as usize;
            base[root] + verts[v].rank - span[root].0
        };
        let (starts, old) = group_by(rows.len(), &(0..n).map(row_of).collect::<Vec<_>>());
        let mut id = vec![0; n];
        old.iter().enumerate().for_each(|(i, &v)| id[v as usize] = i as u32);
        let g = Graph::new(layers, &id);
        let mut groups = vec![];
        for (r, row) in rows.iter_mut().enumerate() {
            row.verts = starts[r] as usize..starts[r + 1] as usize;
            row.edges = [UP, DOWN].map(|side| {
                let ends = row.verts.clone().flat_map(|v| g.ends(side, v as u32));
                ends.map(|e| f64::from(e.count)).sum()
            });
            // The root, then every cluster around a vertex.
            groups.push((r, 0));
            for v in row.verts.clone() {
                let around = std::iter::successors(verts[old[v] as usize].cluster, |&c| outer(c));
                groups.extend(around.map(|c| (r, c + 1)));
            }
        }
        groups.sort_unstable();
        groups.dedup();
        let index = |row: usize, c: Option<u32>| {
            groups.binary_search(&(row, c.map_or(0, |c| c + 1))).unwrap() as u32
        };
        let mut parent = Vec::with_capacity(n + groups.len());
        for (r, row) in rows.iter().enumerate() {
            parent.extend(row.verts.clone().map(|v| index(r, verts[old[v] as usize].cluster)));
        }
        // Roots go under one more group that does not exist.
        let top = groups.len() as u32;
        parent
            .extend(groups.iter().map(|&(r, c)| if c == 0 { top } else { index(r, outer(c - 1)) }));
        let (starts, kids) = group_by(groups.len() + 1, &parent);
        let mut groups_of = vec![vec![]; k];
        let mut groups: Vec<Group> = (groups.iter().enumerate())
            .map(|(i, &(r, c))| {
                let cluster = c.wrapping_sub(1);
                rows[r].groups = if c == 0 { i..i + 1 } else { rows[r].groups.start..i + 1 };
                if c > 0 {
                    groups_of[cluster as usize].push(i as u32);
                    let comp = comps.partition_point(|comp| comp.rows.end <= r);
                    if groups_of[cluster as usize].len() == 1 {
                        comps[comp].clusters.push(cluster);
                    }
                }
                let kids = starts[i] as usize..starts[i + 1] as usize;
                Group { cluster, kids, has_flats: false, lead: 0, size: 0 }
            })
            .collect();
        let mut flats = vec![];
        for p in layers.paths.iter().filter(flat) {
            // Lift both ends until they share a group; parents have smaller numbers.
            let (mut a, mut b) = (id[p[0] as usize], id[p[1] as usize]);
            while parent[a as usize] != parent[b as usize] {
                let deeper = if parent[a as usize] > parent[b as usize] { &mut a } else { &mut b };
                *deeper = n as u32 + parent[*deeper as usize];
            }
            groups[parent[a as usize] as usize].has_flats = true;
            flats.push((a, b));
        }
        flats.sort_unstable();
        flats.dedup();
        let both = flats.clone();
        flats.retain(|&(a, b)| a < b || both.binary_search(&(b, a)).is_err());
        let mut back: Vec<(u32, u32)> = flats.iter().map(|&(a, b)| (b, a)).collect();
        back.sort_unstable();
        let mut s = Search {
            g,
            n,
            comps,
            rows,
            groups,
            groups_of,
            kids,
            order: vec![0; n],
            x: vec![0; n],
            key: vec![0.0; parent.len()],
            index: vec![0; parent.len()],
            dirty: vec![false; parent.len()],
            parent,
            want: vec![(0.0, 1.0); k],
            place: vec![0; k],
            flats: [flats, back],
            work: 0,
        };
        (0..s.rows.len()).for_each(|r| s.flatten(r));
        for c in 0..s.comps.len() {
            let ends = s.verts(c).map(|v| s.g.near(v as u32).count());
            s.comps[c].size = (s.verts(c).len() + ends.sum::<usize>()) as u64;
        }
        (s, old)
    }

    /// Orders one component: takes the best of a few starts, sees whether two-sided sweeps improve
    /// on it, as they do unless the graph is nearly planar, and polishes the result.
    fn solve(&mut self, c: usize) {
        let (verts, size) = (self.verts(c), self.comps[c].size);
        // In steps, not seconds, so that results do not depend on the machine.
        let all = (self.n + 2 * self.g.ends[UP].len()) as u64;
        let budget = size * (40 + (60_000_000 / all).min(1500));
        let (explore, limit) = (self.work + budget / 4, self.work + budget);
        let sweeps = (budget / (7 * size)).min(100) as usize;
        let mut best = (u64::MAX, vec![]);
        for start in 0..12u64 {
            if start > 0 && (budget < 60 * size || start > 2 && self.work > explore) {
                break;
            }
            // In 64 bits, or 32-bit targets would draw something else.
            let skip = start * 0x9e37_79b9 % verts.len() as u64;
            self.visit(c, verts.start as u32 + skip as u32);
            let mut here = self.save(c);
            for i in 0..sweeps.min(10) {
                if here.0 == 0 {
                    return self.restore(c, &here.1);
                }
                self.sweep(c, i % 2 == 0, 0.001);
                here = here.min(self.save(c));
            }
            self.restore(c, &here.1);
            self.settle(c, limit);
            best = best.min(self.save(c));
        }
        self.restore(c, &best.1);
        for i in 0..sweeps {
            self.sweep(c, i % 2 == 0, (i as f64 + 0.5) / sweeps as f64);
        }
        self.settle(c, limit);
        best = best.min(self.save(c));
        self.restore(c, &best.1);

        // Then larger and larger pieces, until that gains little.
        let (mut total, mut chains, mut branches) = (best.0, vec![], vec![]);
        for round in 0.. {
            if total == 0 || self.work + 20 * size > limit {
                break;
            }
            if round == 0 {
                chains = self.chains(verts.clone());
            }
            // First nearby, then further and further away.
            let mut gain = self.relocate_all(c, &chains, Some(16 << (2 * round.min(5))), limit);
            gain += self.settle(c, limit);
            if gain <= total / 32 {
                if branches.is_empty() {
                    branches = self.branches(verts.clone());
                }
                gain += self.relocate_all(c, &branches, None, limit);
                gain += self.settle(c, limit);
            }
            total -= gain;
            if gain <= total / 128 {
                break;
            }
        }
    }

    /// Sifts until nothing moves. Returns the crossings saved.
    fn settle(&mut self, c: usize, limit: u64) -> u64 {
        let mut saved = 0;
        loop {
            let gain: u64 = self.comps[c].rows.clone().map(|r| self.sift(r)).sum();
            saved += gain;
            if gain == 0 || self.work > limit {
                return saved;
            }
        }
    }

    fn verts(&self, c: usize) -> Range<usize> {
        let rows = &self.rows[self.comps[c].rows.clone()];
        rows[0].verts.start..rows[rows.len() - 1].verts.end
    }

    /// Range of some rows in `kids`.
    fn kids(&self, rows: Range<usize>) -> Range<usize> {
        let rows = &self.rows[rows];
        let (first, last) = (rows[0].groups.start, rows[rows.len() - 1].groups.end - 1);
        self.groups[first].kids.start..self.groups[last].kids.end
    }

    /// Crossings below some rows, and what their flat edges cost.
    fn cost(&self, rows: Range<usize>) -> u64 {
        let mut cost = 0;
        for row in &self.rows[rows] {
            cost += self.g.crossings_below(&self.order[row.verts.clone()], &self.x);
            for group in self.groups[row.groups.clone()].iter().filter(|g| g.has_flats) {
                let kids = &self.kids[group.kids.clone()];
                for (i, &a) in kids.iter().enumerate() {
                    for b in firsts(&self.flats[0], a) {
                        let j = kids.partition_point(|&k| self.at(k) < self.at(b));
                        cost += PASS as u64 * (i.abs_diff(j) as u64 - 1) + u64::from(j < i);
                    }
                }
            }
        }
        cost
    }

    /// The cost of a component, and what it takes to restore this order.
    fn save(&mut self, c: usize) -> (u64, Vec<u32>) {
        self.work += 2 * self.comps[c].size;
        let rows = self.comps[c].rows.clone();
        (self.cost(rows.clone()), self.kids[self.kids(rows)].to_vec())
    }

    fn restore(&mut self, c: usize, saved: &[u32]) {
        let kids = self.kids(self.comps[c].rows.clone());
        self.kids[kids].copy_from_slice(saved);
        self.comps[c].rows.clone().for_each(|r| self.flatten(r));
        // Only what crosses something can get better.
        for (v, crossed) in self.verts(c).zip(self.crossed(c)) {
            if crossed || self.flats.iter().any(|f| firsts(f, v as u32).next().is_some()) {
                self.mark(v as u32);
            }
        }
    }

    /// Which vertices of a component have an edge that crosses another.
    fn crossed(&self, c: usize) -> Vec<bool> {
        let start = self.verts(c).start;
        let mut out = vec![false; self.verts(c).len()];
        for row in &self.rows[self.comps[c].rows.clone()] {
            for side in [UP, DOWN] {
                let ends = self.order[row.verts.clone()].iter().filter_map(|&v| {
                    let x = self.g.ends(side, v).iter().map(|e| self.x[e.to as usize] + e.port);
                    Some((v as usize - start, x.clone().min()?, x.max()?))
                });
                let ends: Vec<_> = ends.collect();
                // Something on the left ends further right, or the other way round.
                let (mut left, mut right) = (0, NONE);
                for &(v, first, last) in &ends {
                    out[v] |= left > first;
                    left = left.max(last);
                }
                for &(v, first, last) in ends.iter().rev() {
                    out[v] |= right < last;
                    right = right.min(first);
                }
            }
        }
        out
    }

    /// Makes `sift` look at a vertex and the groups around it.
    fn mark(&mut self, v: u32) {
        let mut item = v as usize;
        while !replace(&mut self.dirty[item], true) && self.parent[item] < self.groups.len() as u32
        {
            item = self.n + self.parent[item] as usize;
        }
    }

    /// First vertex of an item, and how many it has.
    fn span(&self, item: u32) -> (u32, u32) {
        match (item as usize).checked_sub(self.n) {
            None => (item, 1),
            Some(g) => (self.groups[g].lead, self.groups[g].size),
        }
    }

    /// Position of an item in its row.
    fn at(&self, item: u32) -> u32 {
        self.x[self.span(item).0 as usize] >> 8
    }

    /// The vertices of an item in a row.
    fn inside<'a>(&'a self, row: usize, item: &'a u32) -> &'a [u32] {
        if (*item as usize) < self.n {
            return std::slice::from_ref(item);
        }
        let first = self.rows[row].verts.start + self.at(*item) as usize;
        &self.order[first..first + self.span(*item).1 as usize]
    }

    /// First order: by depth-first search from `start`.
    fn visit(&mut self, c: usize, start: u32) {
        let order = unfold(&self.search_tree(c, start));
        for (i, &v) in order.iter().enumerate() {
            self.key[v as usize] = i as f64 / order.len() as f64;
        }
        // Twice with clusters, first to learn where they want to be.
        for _ in 0..if self.comps[c].clusters.is_empty() { 1 } else { 2 } {
            self.rank_clusters(c);
            self.comps[c].rows.clone().for_each(|r| self.sort(r));
        }
    }

    /// Vertices of a component in depth-first order.
    fn search_tree(&self, c: usize, start: u32) -> Vec<Branch> {
        let rows = &self.rows[self.comps[c].rows.clone()];
        let verts = self.verts(c).start as u32..self.verts(c).end as u32;
        let row_of =
            rows.iter().enumerate().flat_map(|(i, r)| r.verts.clone().map(move |_| i as u32));
        let row_of: Vec<u32> = row_of.collect();
        let mut seen = vec![false; verts.len()];
        let mut reached = HashSet::new();
        let mut tree = Vec::with_capacity(verts.len());
        let mut stack = vec![];
        for root in std::iter::once(start).chain(verts.clone()) {
            stack.push((root, NONE));
            while let Some((v, from)) = stack.pop() {
                let at = (v - verts.start) as usize;
                if replace(&mut seen[at], true) {
                    continue;
                }
                let me = tree.len() as u32;
                tree.push(Branch { v, from, row: row_of[at] });
                // First what hangs from `v`, then the rest of its clusters, from the inside out.
                let mut around = vec![];
                let mut g = self.parent[v as usize] as usize;
                while (self.parent[self.n + g] as usize) < self.groups.len() {
                    if reached.insert(self.groups[g].cluster) {
                        around.push(self.groups[g].cluster);
                    }
                    g = self.parent[self.n + g] as usize;
                }
                for &g in around.iter().rev().flat_map(|&c| &self.groups_of[c as usize]) {
                    let kids = self.kids[self.groups[g as usize].kids.clone()].iter();
                    stack.extend(kids.map(|&k| (self.span(k).0, me)));
                }
                let flats =
                    self.flats.iter().flat_map(|f| firsts(f, v)).filter(|&w| (w as usize) < self.n);
                stack.extend(flats.chain(self.g.near(v).rev()).map(|w| (w, me)));
            }
        }
        tree
    }

    /// Sorts every row by the mean position of neighbours: those on the row before count fully,
    /// those on the row after by `ahead`.
    fn sweep(&mut self, c: usize, down: bool, ahead: f64) {
        let rows = self.comps[c].rows.clone();
        self.work += self.comps[c].size;
        self.rank_clusters(c);
        for i in rows.clone() {
            let row = if down { i } else { rows.end - 1 - (i - rows.start) };
            let r = &self.rows[row];
            // A step across a busy gap crosses more edges; the square works best in tests.
            let near = [UP, DOWN].map(|side| {
                let other = self.rows.get(if side == UP { row.wrapping_sub(1) } else { row + 1 });
                let pull = (r.edges[side] + 0.01).powi(2);
                let trust = if (side == UP) == down { 1.0 } else { ahead };
                (pull * trust, other.map_or(1.0, |r| 1.0 / 256.0 / r.verts.len() as f64))
            });
            for v in r.verts.clone() {
                let (mut sum, mut weight) = (0.0, 0.0);
                for (side, (pull, scale)) in near.iter().enumerate() {
                    for e in self.g.ends(side, v as u32) {
                        // Edgeless links hold clusters together.
                        let w = pull * f64::from(e.count.max(1));
                        sum += w * scale * f64::from(self.x[e.to as usize] + 128);
                        weight += w;
                    }
                }
                self.key[v] = sum / weight;
            }
            self.sort(row);
        }
    }

    /// Orders sibling clusters by the mean key they had since the last call.
    fn rank_clusters(&mut self, c: usize) {
        let mean = |c: u32| self.want[c as usize].0 / self.want[c as usize].1;
        self.comps[c].clusters.sort_by(|&a, &b| mean(a).total_cmp(&mean(b)));
        for (i, &c) in self.comps[c].clusters.iter().enumerate() {
            self.place[c as usize] = i as u32;
            // Barely remembered, for clusters that get no keys.
            let want = &mut self.want[c as usize];
            *want = (want.0 / want.1 * 1e-9, 1e-9);
        }
    }

    /// Orders a row by the keys of its vertices, as far as clusters and flat edges allow.
    fn sort(&mut self, row: usize) {
        let groups = self.rows[row].groups.clone();
        let clustered = groups.len() > 1;
        for g in groups.clone().skip(1) {
            let item = (self.n + g) as u32;
            let keys = self.inside(row, &item).iter().map(|&v| self.key[v as usize]);
            let (sum, count) =
                keys.filter(|k| !k.is_nan()).fold((0.0, 0.0), |s, k| (s.0 + k, s.1 + 1.0));
            self.key[item as usize] = sum / count;
            let want = &mut self.want[self.groups[g].cluster as usize];
            *want = (want.0 + sum, want.1 + count);
        }
        for g in groups {
            let group = &self.groups[g];
            let kids = &mut self.kids[group.kids.clone()];
            // Items without a key keep their places.
            let keyed = |k: &u32| !self.key[*k as usize].is_nan();
            let pack = |&k: &u32| ((self.key[k as usize] * 4e9) as u32, k);
            let mut sorted: Vec<_> = kids.iter().filter(|k| keyed(k)).map(pack).collect();
            sorted.sort_by_key(|s| s.0);
            kids.iter_mut().filter(|k| keyed(k)).zip(sorted).for_each(|(k, s)| *k = s.1);
            if group.has_flats {
                // Everything after the tails of its flat edges, unless they form a cycle.
                kids.iter().enumerate().for_each(|(i, &k)| self.index[k as usize] = i as u32);
                let (mut seen, mut out) = (vec![false; kids.len()], vec![]);
                let mut stack: Vec<(u32, bool)> = kids.iter().rev().map(|&k| (k, false)).collect();
                while let Some((k, done)) = stack.pop() {
                    if done {
                        out.push(k);
                    } else if !replace(&mut seen[self.index[k as usize] as usize], true) {
                        stack.push((k, true));
                        stack.extend(firsts(&self.flats[1], k).map(|k| (k, false)));
                    }
                }
                kids.copy_from_slice(&out);
            }
            if clustered {
                let is_cluster = |k: &u32| *k as usize >= self.n;
                let mut sorted: Vec<u32> = kids.iter().copied().filter(is_cluster).collect();
                sorted.sort_by_key(|&k| {
                    self.place[self.groups[k as usize - self.n].cluster as usize]
                });
                kids.iter_mut().filter(|k| is_cluster(k)).zip(sorted).for_each(|(k, s)| *k = s);
            }
        }
        self.flatten(row);
    }

    /// Lists the vertices of a row from its item tree and numbers them.
    fn flatten(&mut self, row: usize) {
        let row = &self.rows[row];
        if row.groups.len() == 1 {
            let root = &mut self.groups[row.groups.start];
            (root.lead, root.size) = (self.kids[root.kids.start], root.kids.len() as u32);
            self.order[row.verts.clone()].copy_from_slice(&self.kids[root.kids.clone()]);
            return number(&self.order[row.verts.clone()], &mut self.x);
        }
        let mut at = row.verts.start;
        let mut stack = vec![(row.groups.start, at, self.groups[row.groups.start].kids.clone())];
        while let Some((g, start, rest)) = stack.last_mut() {
            let Some(i) = rest.next() else {
                let group = &mut self.groups[*g];
                (group.lead, group.size) = (self.order[*start], (at - *start) as u32);
                stack.pop();
                continue;
            };
            match (self.kids[i] as usize).checked_sub(self.n) {
                Some(g) => stack.push((g, at, self.groups[g].kids.clone())),
                None => {
                    self.order[at] = self.kids[i];
                    at += 1;
                }
            }
        }
        number(&self.order[row.verts.clone()], &mut self.x);
    }

    /// Moves each item of a row that asks for it to where it crosses least, looking no further
    /// once 4 times its edges worse than the best. Returns the crossings saved.
    fn sift(&mut self, row: usize) -> u64 {
        let (mut gain, mut ends, mut steps) = (0, vec![], [vec![], vec![]]);
        for g in self.rows[row].groups.clone() {
            let (range, has_flats) = (self.groups[g].kids.clone(), self.groups[g].has_flats);
            if !self.kids[range.clone()].iter().any(|&k| self.dirty[k as usize]) {
                continue;
            }
            let mut kids = self.kids[range.clone()].to_vec();
            kids.iter().enumerate().for_each(|(i, &k)| self.index[k as usize] = i as u32);
            let mut at = 0;
            while at < kids.len() {
                let item = kids[at];
                if !replace(&mut self.dirty[item as usize], false) {
                    at += 1;
                    continue;
                }
                for (side, steps) in steps.iter_mut().enumerate() {
                    self.steps(self.inside(row, &item), side, &mut ends, steps);
                }
                let flats = self.flats.iter().map(|f| firsts(f, item).count()).sum::<usize>();
                let degree = flats as i64 - steps[UP][0].1 - steps[DOWN][0].1;
                // What it costs when `item` goes from left of its neighbour at `i` to its right.
                let mut work = 0;
                let mut pass = |i: usize| {
                    let mut sum = 0;
                    for &v in self.inside(row, &kids[i]) {
                        for (side, steps) in steps.iter().enumerate() {
                            for e in self.g.ends(side, v) {
                                let x = self.x[e.to as usize] + e.port;
                                let step = steps[steps.partition_point(|s| s.0 <= x) - 1].1;
                                sum += i64::from(e.count) * step;
                                work += 1;
                            }
                        }
                    }
                    if has_flats {
                        let right =
                            |k: u32| if self.index[k as usize] as usize > i { -PASS } else { PASS };
                        for (flats, turned) in self.flats.iter().zip([1, -1]) {
                            let mine = firsts(flats, item);
                            sum += mine
                                .map(|k| if k == kids[i] { turned } else { right(k) })
                                .sum::<i64>();
                            let others = firsts(flats, kids[i]).filter(|&k| k != item);
                            sum -= others.map(right).sum::<i64>();
                        }
                    }
                    sum
                };
                let (mut best, mut to) = (0, at);
                for right in [true, false] {
                    let (mut sum, mut i) = (0, at);
                    while degree > 0 && if right { i + 1 < kids.len() } else { i > 0 } {
                        i = if right { i + 1 } else { i - 1 };
                        // Clusters keep their order.
                        if sum - best > 4 * degree || item.min(kids[i]) as usize >= self.n {
                            break;
                        }
                        sum += if right { pass(i) } else { -pass(i) };
                        if sum < best {
                            (best, to) = (sum, i);
                        }
                    }
                }
                self.work += work;
                let (first, last) = (at.min(to), at.max(to));
                if to > at {
                    kids[first..=last].rotate_left(1);
                } else {
                    kids[first..=last].rotate_right(1);
                    at += 1;
                }
                if best < 0 {
                    gain -= best;
                    (first..=last).for_each(|i| self.index[kids[i] as usize] = i as u32);
                    let near = self.inside(row, &item).iter().flat_map(|&v| self.g.near(v));
                    near.collect::<Vec<_>>().into_iter().for_each(|w| self.mark(w));
                    for k in self.flats.iter().flat_map(|f| firsts(f, item)).collect::<Vec<_>>() {
                        self.dirty[k as usize] = true;
                    }
                }
            }
            self.kids[range].copy_from_slice(&kids);
        }
        if gain > 0 {
            self.flatten(row);
        }
        gain as u64
    }

    /// By position, as steps: edges from `verts` that end further left than there, less those
    /// that end further right.
    fn steps(&self, verts: &[u32], side: usize, ends: &mut Vec<Step>, steps: &mut Vec<Step>) {
        ends.clear();
        for e in verts.iter().flat_map(|&v| self.g.ends(side, v)) {
            ends.push((self.x[e.to as usize] + e.port, i64::from(e.count)));
        }
        ends.sort_unstable();
        let mut balance = -ends.iter().map(|e| e.1).sum::<i64>();
        steps.clear();
        steps.push((0, balance));
        for same in ends.chunk_by(|a, b| a.0 == b.0) {
            let count: i64 = same.iter().map(|e| e.1).sum();
            steps.push((same[0].0, balance + count));
            balance += 2 * count;
            steps.push((same[0].0 + 1, balance));
        }
    }

    /// At most one edge on either side, and no flat ones.
    fn thin(&self, v: u32) -> bool {
        let flat = self.flats.iter().any(|f| firsts(f, v).next().is_some());
        !flat && [UP, DOWN].iter().all(|&side| self.g.ends(side, v).len() < 2)
    }

    /// Longest paths of thin vertices; mostly the bends of one edge.
    fn chains(&self, verts: Range<usize>) -> Vec<Vec<u32>> {
        let next = |side: usize, v: u32| {
            self.g.ends(side, v).first().map(|e| e.to).filter(|&w| self.thin(w))
        };
        let tops = (verts.start as u32..verts.end as u32)
            .filter(|&v| self.thin(v) && next(UP, v).is_none());
        tops.map(|v| std::iter::successors(Some(v), |&v| next(DOWN, v)).collect()).collect()
    }

    /// Parts of a component that hang from the rest by a single vertex; not chains. By Tarjan's
    /// low points.
    fn branches(&self, verts: Range<usize>) -> Vec<Vec<u32>> {
        let start =
            verts.clone().max_by_key(|&v| (self.g.near(v as u32).count(), Reverse(v))).unwrap();
        // Visiting number, from 1, and the least number that the part below a vertex touches.
        let (mut num, mut low) = (vec![0; verts.len()], vec![0; verts.len()]);
        (num[start - verts.start], low[start - verts.start]) = (1, 1);
        let mut visited = vec![start as u32];
        let mut stack = vec![(start as u32, 0)];
        let (mut out, mut size) = (vec![], 0);
        while let Some((v, next)) = stack.last_mut() {
            let at = *v as usize - verts.start;
            if let Some(w) = self.g.near(*v).nth(*next) {
                *next += 1;
                let to = w as usize - verts.start;
                if num[to] == 0 {
                    visited.push(w);
                    (num[to], low[to]) = (visited.len(), visited.len());
                    stack.push((w, 0));
                } else {
                    low[at] = low[at].min(num[to]);
                }
                continue;
            }
            stack.pop();
            let Some(&(up, _)) = stack.last() else { break };
            let to = up as usize - verts.start;
            let part = &visited[num[at] - 1..];
            if low[at] < num[to] {
                low[to] = low[to].min(low[at]);
            } else if 2 * part.len() < verts.len() && size < 50 * verts.len() && !self.thin(up) {
                size += part.len();
                if !part.iter().all(|&v| self.thin(v)) {
                    out.push(part.to_vec());
                    out.last_mut().unwrap().sort_unstable();
                }
            }
        }
        out
    }

    /// Relocates all pieces that cross something. Returns the crossings saved.
    fn relocate_all(
        &mut self,
        c: usize,
        pieces: &[Vec<u32>],
        reach: Option<u32>,
        limit: u64,
    ) -> u64 {
        let (start, crossed) = (self.verts(c).start, self.crossed(c));
        let mut gain = 0;
        for piece in pieces {
            if self.work < limit && piece.iter().any(|&v| crossed[v as usize - start]) {
                gain += self.relocate(piece, reach);
            }
        }
        gain
    }

    /// Moves a piece, as one block per row, to where it crosses least, by dynamic programming over
    /// its rows. `reach` limits how far a chain goes from where it is; without it, the piece is a
    /// branch, which may have to be pulled together first. Returns the crossings saved.
    fn relocate(&mut self, piece: &[u32], reach: Option<u32>) -> u64 {
        let row_of = |v: u32| self.rows.partition_point(|r| r.verts.end <= v as usize);
        let rows = row_of(piece[0])..row_of(piece[piece.len() - 1]) + 1;
        let cluster = |v: u32| self.groups[self.parent[v as usize] as usize].cluster;
        if piece.iter().any(|&v| cluster(v) != cluster(piece[0])) {
            return 0;
        }
        let mut rest = piece;
        let blocks: Vec<&[u32]> = self.rows[rows.clone()]
            .iter()
            .map(|r| {
                let (block, others) =
                    rest.split_at(rest.partition_point(|&v| (v as usize) < r.verts.end));
                rest = others;
                block
            })
            .collect();
        let near = rows.start.saturating_sub(1)..rows.end;
        let range = self.kids(rows.clone());
        let mut kids = if reach.is_none() { self.kids[range.clone()].to_vec() } else { vec![] };
        let mut path: Vec<Stop> = vec![];
        for (row, block) in rows.clone().zip(&blocks) {
            let at = block.iter().map(|&v| self.at(v)).min().unwrap();
            if reach.is_none() {
                self.put(row, block, at);
            }
            let (width, reach) = (block.len() as u32, reach.unwrap_or(1 << 24));
            let (lo, hi) = (
                at.saturating_sub(reach),
                (at + reach).min(self.rows[row].verts.len() as u32 - width),
            );
            path.push(Stop { row, at, width, lo, len: (hi - lo) as usize + 1 });
        }

        let (mut costs, mut links) = (vec![], vec![]);
        for (i, (stop, block)) in path.iter().zip(&blocks).enumerate() {
            let mut cost = self.forbid(stop, block);
            for (side, next) in [(UP, i.checked_sub(1)), (DOWN, Some(i + 1))] {
                let next = next.and_then(|i| path.get(i));
                // Ends of links that leave the piece, and the number of those that do not.
                let (mut fixed, mut own) = (vec![], 0);
                for e in block.iter().flat_map(|&v| self.g.ends(side, v)) {
                    if next.is_some_and(|n| n.has(self.x[e.to as usize])) {
                        own += i64::from(e.count);
                    } else {
                        fixed.push((self.x[e.to as usize] + e.port, i64::from(e.count)));
                    }
                }
                fixed.sort_unstable();
                for same in fixed.chunk_by(|a, b| a.0 == b.0) {
                    let count: i64 = same.iter().map(|f| f.1).sum();
                    let mut steps = vec![0; stop.len + 1];
                    for (place, v) in self.others(stop) {
                        for e in self.g.ends(side, v) {
                            let (x, count) =
                                (self.x[e.to as usize] + e.port, count * i64::from(e.count));
                            steps[0] += if x < same[0].0 { count } else { 0 };
                            steps[place + 1] += count * i64::from(x.cmp(&same[0].0) as i8);
                        }
                    }
                    self.work += stop.len as u64;
                    add_steps(&mut cost, &steps);
                }
                if let Some(above) = next.filter(|_| side == UP) {
                    let crossable = self.crossable(above, stop, own);
                    self.work += 8 * crossable.len() as u64 + 200;
                    links.push(crossable);
                }
            }
            costs.push(cost);
        }

        let at: Vec<usize> = path.iter().map(|s| (s.at - s.lo) as usize).collect();
        let mut old: i64 = costs.iter().zip(&at).map(|(cost, &at)| cost[at]).sum();
        for (links, at) in links.iter().zip(at.windows(2)) {
            let crossed = links.iter().filter(|l| (at[0] >= l.0) != (at[1] >= l.1));
            old += crossed.map(|l| l.2).sum::<i64>();
        }
        let mut gain = 0;
        if let Some((new, to)) = cheapest_path(costs, &links, &at, old) {
            gain = (old - new) as u64;
            for ((stop, block), (to, at)) in path.iter().zip(&blocks).zip(to.into_iter().zip(at)) {
                if to != at {
                    self.put(stop.row, block, stop.lo + to as u32);
                }
            }
        }
        if reach.is_none() {
            // The estimate left out crossings inside the piece.
            if self.kids[range.clone()] == kids[..] {
                return 0;
            }
            let work: usize = self.rows[near.clone()].iter().map(|r| r.verts.len()).sum();
            self.work += 16 * work as u64;
            let after = self.cost(near.clone());
            self.kids[range.clone()].swap_with_slice(&mut kids);
            rows.clone().for_each(|r| self.flatten(r));
            gain = self.cost(near).saturating_sub(after);
            if gain > 0 {
                self.kids[range].copy_from_slice(&kids);
                rows.for_each(|r| self.flatten(r));
            }
        }
        if gain > 0 {
            let around: Vec<u32> = piece.iter().flat_map(|&v| self.g.near(v)).collect();
            piece.iter().copied().chain(around).for_each(|v| self.mark(v));
        }
        gain
    }

    /// Moves vertices of one group next to each other, with `left` others of the row before them.
    fn put(&mut self, row: usize, block: &[u32], left: u32) {
        let g = self.parent[block[0] as usize] as usize;
        let range = self.groups[g].kids.clone();
        let mut at = self.x[self.groups[g].lead as usize] >> 8;
        let (block, others): (Vec<u32>, Vec<u32>) =
            self.kids[range.clone()].iter().partition(|k| block.binary_search(k).is_ok());
        let split = others.iter().position(|&k| {
            at += self.span(k).1;
            at > left
        });
        let (first, last) = others.split_at(split.unwrap_or(others.len()));
        self.kids[range].copy_from_slice(&[first, &block, last].concat());
        self.flatten(row);
    }

    /// Links that the `own` edges of a piece between two stops may cross. By `t`, except for those
    /// that pass the lower window by.
    fn crossable(&self, a: &Stop, b: &Stop, own: i64) -> Vec<Crossable> {
        let mut links = vec![];
        for (t, v) in self.others(b) {
            for e in self.g.ends(UP, v).iter().filter(|e| !a.has(self.x[e.to as usize])) {
                links.push((a.after(self.x[e.to as usize]), t + 1, own * i64::from(e.count)));
            }
        }
        for (s, v) in self.others(a) {
            for e in self.g.ends(DOWN, v).iter().filter(|e| !b.has(self.x[e.to as usize])) {
                let t = b.after(self.x[e.to as usize]);
                if t == 0 || t == b.len {
                    links.push((s + 1, t, own * i64::from(e.count)));
                }
            }
        }
        links
    }

    /// The other vertices inside a window, each with the place on its left.
    fn others(&self, s: &Stop) -> impl Iterator<Item = (usize, u32)> {
        let first = self.rows[s.row].verts.start + s.lo as usize;
        let (from, to) = ((s.at - s.lo) as usize, (s.at + s.width - s.lo) as usize);
        let window = &self.order[first..first + s.len - 1 + s.width as usize];
        window[..from].iter().chain(&window[to..]).copied().enumerate()
    }

    /// What each place in a window costs by itself: a lot outside the cluster or inside others, a
    /// little inside flat edges.
    fn forbid(&self, stop: &Stop, block: &[u32]) -> Vec<i64> {
        let group = &self.groups[self.parent[block[0] as usize] as usize];
        if self.rows[stop.row].groups.len() == 1 && !group.has_flats {
            return vec![0; stop.len];
        }
        let mut cost = vec![FAR; stop.len];
        cost[(stop.at - stop.lo) as usize] = 0;
        let kids = self.kids[group.kids.clone()].iter().filter(|k| !block.contains(k));
        for &k in kids.clone() {
            // The places on both sides.
            let left = self.at(k) - if self.at(k) > stop.at { stop.width } else { 0 };
            for place in [left, left + self.span(k).1] {
                if let Some(c) = place.checked_sub(stop.lo).and_then(|p| cost.get_mut(p as usize)) {
                    *c = 0;
                }
            }
        }
        for (&a, b) in kids.flat_map(|a| firsts(&self.flats[0], *a).map(move |b| (a, b))) {
            if !block.contains(&b) {
                let (a, b) = if self.at(a) < self.at(b) { (a, b) } else { (b, a) };
                let from = stop.after((self.at(a) + self.span(a).1 - 1) << 8);
                let to = stop.after(self.at(b) << 8);
                cost[from.min(to)..to].iter_mut().for_each(|c| *c += PASS * block.len() as i64);
            }
        }
        cost
    }
}

/// A link as `(s, t, count)`: going from place `i` to place `j` crosses `count` edges if only one of
/// `i >= s` and `j >= t` holds.
type Crossable = (usize, usize, i64);

/// One row of a piece that moves, and the window of places it may move to: place `i` has `lo + i`
/// other vertices of the row to its left.
struct Stop {
    row: usize,
    at: u32,
    width: u32,
    lo: u32,
    len: usize,
}

impl Stop {
    /// Whether the piece is at position `x`.
    fn has(&self, x: u32) -> bool {
        (self.at..self.at + self.width).contains(&(x >> 8))
    }

    /// The first place right of another vertex, `len` if beyond the window.
    fn after(&self, x: u32) -> usize {
        let x = (x >> 8) + 1;
        let left = if x > self.at { x - self.width } else { x };
        (left.max(self.lo) - self.lo).min(self.len as u32) as usize
    }
}

/// Adds the running sum of `steps`.
fn add_steps(cost: &mut [i64], steps: &[i64]) {
    let mut sum = 0;
    for (c, step) in cost.iter_mut().zip(steps) {
        sum += step;
        *c += sum;
    }
}

/// Fewest crossings to reach each of `len` places from the row above, whose places cost `above`.
fn cheapest(above: &[i64], links: &[Crossable], len: usize) -> Vec<i64> {
    // A tree over the steps between neighbouring costs: sum, and least sum of a prefix.
    let size = above.len().next_power_of_two();
    let mut tree = vec![(0, 0); 2 * size];
    tree[size].0 = above[0];
    above.windows(2).enumerate().for_each(|(i, w)| tree[size + i + 1].0 = w[1] - w[0]);
    for &(s, t, count) in links {
        tree[size].0 += if t == 0 { count } else { 0 };
        if s < above.len() {
            tree[size + s].0 += if t == 0 { -count } else { count };
        }
    }
    tree[size..].iter_mut().for_each(|t| t.1 = t.0);
    let join = |tree: &[(i64, i64)], i: usize| {
        let (a, b) = (tree[2 * i], tree[2 * i + 1]);
        (a.0 + b.0, a.1.min(a.0 + b.1))
    };
    (1..size).rev().for_each(|i| tree[i] = join(&tree, i));
    let mut links = links.iter().peekable();
    let mut offset = 0;
    let mut out = Vec::with_capacity(len);
    for place in 0..len {
        // Links whose lower end is now on the left.
        while let Some(&(s, _, count)) = links.next_if(|l| place > 0 && l.1 == place) {
            offset += count;
            if s < above.len() {
                let mut i = size + s;
                tree[i].0 -= 2 * count;
                tree[i].1 = tree[i].0;
                while i > 1 {
                    i /= 2;
                    tree[i] = join(&tree, i);
                }
            }
        }
        out.push(offset + tree[1].1);
    }
    out
}

/// Cheapest way down a list of stops. `costs[i][k]` is what place `k` of stop `i` costs by itself,
/// `links[i]` is what may be crossed on the way to stop `i + 1`. Ties go to the places nearest to
/// `at`. Returns the cost and the places, if the cost is below `old`.
fn cheapest_path(
    mut costs: Vec<Vec<i64>>,
    links: &[Vec<Crossable>],
    at: &[usize],
    old: i64,
) -> Option<(i64, Vec<usize>)> {
    for i in 1..costs.len() {
        let above = cheapest(&costs[i - 1], &links[i - 1], costs[i].len());
        costs[i].iter_mut().zip(above).for_each(|(c, a)| *c += a);
    }
    let best = *costs[costs.len() - 1].iter().min()?;
    if best >= old {
        return None;
    }
    let mut to = vec![0; costs.len()];
    for (i, mut cost) in costs.into_iter().enumerate().rev() {
        if let Some(links) = links.get(i) {
            let mut steps = vec![0; cost.len() + 1];
            for &(s, t, count) in links {
                let sign = if to[i + 1] >= t { -1 } else { 1 };
                steps[0] += if sign < 0 { count } else { 0 };
                steps[s] += sign * count;
            }
            add_steps(&mut cost, &steps);
        }
        to[i] = (0..cost.len()).min_by_key(|&k| (cost[k], k.abs_diff(at[i])))?;
    }
    Some((best, to))
}

/// A vertex in a search tree.
struct Branch {
    v: u32,
    /// Index of the parent.
    from: u32,
    row: u32,
}

/// Lists a search tree from left to right so that few of its edges cross. A child that reaches
/// back past its parent's row has to go to one end, or it would cut off children further out.
/// Children on the row of their parent, from clusters and flat edges, stay next to it.
fn unfold(tree: &[Branch]) -> Vec<u32> {
    // How far each vertex reaches back; the first and last row of what hangs from it.
    let mut back = vec![0; tree.len()];
    let mut span: Vec<(u32, u32)> = tree.iter().map(|b| (b.row, b.row)).collect();
    for (i, b) in tree.iter().enumerate().rev().filter(|(_, b)| b.from != NONE) {
        let (from, (top, bottom)) = (b.from as usize, span[i]);
        span[from] = (span[from].0.min(top), span[from].1.max(bottom));
        let row = tree[from].row;
        back[i] = match b.row.cmp(&row) {
            Ordering::Less => (bottom + 1).saturating_sub(row),
            Ordering::Equal => NONE,
            Ordering::Greater => (row + 1).saturating_sub(top),
        };
    }
    let parents: Vec<u32> = tree.iter().map(|b| b.from.min(tree.len() as u32)).collect();
    let (start, mut kids) = group_by(tree.len() + 1, &parents);
    let range = |i: usize| start[i] as usize..start[i + 1] as usize;
    (0..tree.len()).for_each(|i| kids[range(i)].sort_by_key(|&k| back[k as usize]));
    let kids_of = |i: u32| {
        let mine = &kids[range(i as usize)];
        mine.split_at(mine.partition_point(|&k| back[k as usize] < NONE))
    };
    let mut out = Vec::with_capacity(tree.len());
    // Vertex, whether to mirror it, whether its children are done.
    let mut stack: Vec<_> =
        kids[range(tree.len())].iter().rev().map(|&i| (i, false, false)).collect();
    while let Some((i, mirror, done)) = stack.pop() {
        if done {
            out.push(tree[i as usize].v);
            continue;
        }
        let mut mates = vec![i];
        let mut k = 0;
        while k < mates.len() {
            mates.extend(kids_of(mates[k]).1);
            k += 1;
        }
        // Those that reach back furthest go to the two ends, on the left mirrored.
        let reach = |&i: &u32| kids_of(i).0.last().map_or(0, |&k| back[k as usize]);
        mates.sort_by_key(reach);
        let last = mates.len() - 1;
        let mut left = None;
        if last > 0 && reach(&mates[last - 1]) > 0 {
            mates[..last].rotate_right(1);
            left = kids_of(mates[0]).0.last();
        } else if let ([.., k, _], 0) = (kids_of(mates[last]).0, last) {
            left = Some(k).filter(|&&k| back[k as usize] > 0);
        }
        let first = stack.len();
        stack.extend(left.map(|&k| (k, !mirror, false)));
        stack.extend(mates.iter().map(|&i| (i, false, true)));
        let rest = mates.iter().flat_map(|&i| kids_of(i).0).filter(|&k| Some(k) != left);
        stack.extend(rest.map(|&k| (k, mirror, false)));
        if !mirror {
            stack[first..].reverse();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        layers,
        types::{ClusterIn, EdgeIn, Port},
    };

    fn random(seed: &mut u64, below: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as usize % below
    }

    fn edge(tail: usize, head: usize) -> EdgeIn {
        let (tail_port, head_port) = (Port::default(), Port::default());
        EdgeIn {
            tail,
            head,
            weight: 1,
            minlen: 1,
            constraint: true,
            tail_port,
            head_port,
            label: None,
        }
    }

    fn ordered(edges: &[(usize, usize)], rank: &[i64]) -> Layers {
        let nodes = vec![(54.0, 36.0); rank.len()];
        let edges = edges.iter().map(|e| edge(e.0, e.1)).collect();
        let input =
            Input { cluster_of: vec![None; rank.len()], nodes, edges, ..Default::default() };
        let mut l = layers::build(&input, rank);
        order(&input, &mut l);
        l
    }

    /// Random nested clusters, flat edges, labels, loops, ports, and ranks with holes.
    fn sample(seed: u64) -> (Input, Vec<i64>) {
        let mut s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let r = &mut s;
        let (n, k, labels) = (2 + random(r, 25), random(r, 7), random(r, 3) == 0);
        let parent = |r: &mut u64, c| (c > 0 && random(r, 2) == 0).then(|| random(r, c));
        let cluster = |c| ClusterIn { parent: parent(r, c), pad: [8.0; 4], min_width: 0.0 };
        let clusters = (0..k).map(cluster).collect();
        let mut edges = vec![];
        for _ in 0..random(r, 40) {
            let mut e = edge(random(r, n), random(r, n));
            e.tail_port.at.0 = random(r, 3) as f64 * 6.0;
            e.head_port.at.0 = random(r, 3) as f64 * 6.0;
            e.label = (labels && random(r, 4) == 0).then_some((30.0, 10.0));
            edges.push(e);
        }
        let rank = (0..n).map(|_| random(r, 6) as i64 * 3).collect();
        let cluster_of =
            (0..n).map(|_| (k > 0 && random(r, 3) > 0).then(|| random(r, k))).collect();
        (
            Input {
                nodes: vec![(54.0, 36.0); n],
                cluster_of,
                edges,
                clusters,
                ..Default::default()
            },
            rank,
        )
    }

    /// Every pair of links, by definition.
    fn slow_crossings(l: &Layers) -> u64 {
        let mut at = vec![0; l.verts.len()];
        l.ranks.iter().for_each(|r| r.iter().enumerate().for_each(|(i, &v)| at[v as usize] = i));
        let mut total = 0;
        for a in &l.links {
            for b in &l.links {
                let upper = |l: &Link| (at[l.upper as usize], l.du);
                let lower = |l: &Link| (at[l.lower as usize], l.dl);
                let same = l.verts[a.upper as usize].rank == l.verts[b.upper as usize].rank;
                if same && upper(a) < upper(b) && lower(a) > lower(b) {
                    total += u64::from(a.count) * u64::from(b.count);
                }
            }
        }
        total
    }

    /// Clusters are contiguous, and siblings in the same order everywhere.
    fn check_clusters(input: &Input, l: &Layers, seed: u64) {
        let k = input.clusters.len();
        let inside = |v: u32, c: usize| {
            let up = |&c: &usize| input.clusters[c].parent;
            std::iter::successors(l.verts[v as usize].cluster.map(|c| c as usize), up)
                .any(|a| a == c)
        };
        let mut left_of = vec![vec![false; k]; k];
        for verts in &l.ranks {
            let first = |c: usize| {
                let mut at = (0..verts.len()).filter(|&i| inside(verts[i], c));
                let first = at.next()?;
                assert!(
                    at.enumerate().all(|(i, x)| x == first + i + 1),
                    "cluster {c}, seed {seed}"
                );
                Some(first)
            };
            let first: Vec<_> = (0..k).map(first).collect();
            for (a, b) in (0..k * k).map(|i| (i / k, i % k)) {
                let siblings = input.clusters[a].parent == input.clusters[b].parent;
                if siblings && first[a].is_some() && first[a] < first[b] {
                    assert!(!left_of[b][a], "clusters {a} and {b}, seed {seed}");
                    left_of[a][b] = true;
                }
            }
        }
    }

    #[test]
    fn random_graphs() {
        for seed in 0..500 {
            let (input, rank) = sample(seed);
            let mut l = layers::build(&input, &rank);
            let old = l.ranks.clone();
            order(&input, &mut l);
            assert_eq!(crossings(&l), slow_crossings(&l), "seed {seed}");
            check_clusters(&input, &l, seed);
            l.ranks.iter_mut().for_each(|r| r.sort_unstable());
            assert_eq!(l.ranks, old);
        }
    }

    #[test]
    fn moves_save_what_they_claim() {
        for seed in 0..500 {
            let (input, rank) = sample(seed);
            let (mut s, _) = Search::new(&input, &layers::build(&input, &rank));
            for c in 0..s.comps.len() {
                s.visit(c, s.verts(c).start as u32);
                s.dirty.fill(true);
                let (rows, verts) = (s.comps[c].rows.clone(), s.verts(c));
                let mut total = s.cost(rows.clone());
                for reach in [Some(2), Some(50), None] {
                    let chains = reach.is_some();
                    let pieces =
                        if chains { s.chains(verts.clone()) } else { s.branches(verts.clone()) };
                    for piece in pieces {
                        total -= s.relocate(&piece, reach);
                        assert_eq!(total, s.cost(rows.clone()), "relocate {reach:?}, seed {seed}");
                    }
                    for row in rows.clone() {
                        total -= s.sift(row);
                        assert_eq!(total, s.cost(rows.clone()), "sift, seed {seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn flat_edges() {
        // Left to right if nothing speaks against it.
        let l = ordered(&[(4, 3), (3, 2), (2, 1), (1, 0)], &[0; 5]);
        assert_eq!(l.ranks, [[4, 3, 2, 1, 0]]);
        // 0 and 1 point at 2, which goes between them rather than behind the edge into 1.
        let l = ordered(&[(3, 0), (4, 1), (0, 2), (1, 2)], &[1, 1, 1, 0, 0]);
        assert_eq!(l.ranks[1][1], 2);
    }

    #[test]
    fn trees_do_not_cross() {
        let (mut seed, mut edges, mut rank) = (7, vec![], vec![0; 300]);
        for head in 1..300 {
            edges.push((random(&mut seed, head), head));
            rank[head] = rank[edges[head - 1].0] + 1;
        }
        assert_eq!(crossings(&ordered(&edges, &rank)), 0);
    }
}
