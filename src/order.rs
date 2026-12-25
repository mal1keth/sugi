//! Orders each layer to reduce edge crossings.
//!
//! Every connected component is ordered on its own. A layer of a component is a tree of items:
//! vertices, and one group per cluster holding that cluster's items, so clusters are contiguous by
//! construction. Sweeps sort items by the mean position of their neighbours above and below, which
//! settles the big picture; sifting then moves single items to their best place.
use crate::types::{Input, Layers};
use std::{cmp::Reverse, collections::BinaryHeap, ops::Range};

/// Edge crossings, counting every input edge once. Ports count: edges that leave one node in the
/// wrong order cross.
pub fn crossings(layers: &Layers) -> u64 {
    let ids: Vec<u32> = (0..layers.verts.len() as u32).collect();
    let g = Graph::new(layers, &ids);
    let mut x = vec![0; g.owner.len()];
    let slots = |r: &Vec<u32>| r.iter().flat_map(|&v| g.slots(v)).map(|s| s as u32).collect();
    let rows: Vec<Vec<u32>> = layers.ranks.iter().map(slots).collect();
    rows.iter().for_each(|r| number(r, &mut x));
    let mut counter = Counter::default();
    rows.iter().map(|r| counter.below(&g, r, &x)).sum()
}

/// Permutes `layers.ranks`. Clusters stay contiguous, and sibling clusters keep one
/// left-to-right order on every rank they share.
pub fn order(input: &Input, layers: &mut Layers) {
    let (mut s, old) = Search::new(input, layers);
    (0..s.comps.len()).for_each(|c| s.solve(c));
    layers.ranks = s.ranks(&old, layers.ranks.len());
}

const UP: usize = 0;
const DOWN: usize = 1;

#[derive(Clone, Copy, Default)]
struct End {
    /// Slot of the neighbour.
    to: u32,
    count: u32,
}

/// Neighbours in flat arrays, by side. Vertices have one slot per port, numbered left to right on
/// each side; without ports, slots are vertices.
struct Graph {
    /// First slot of each vertex, and vertex of each slot.
    slot: Vec<u32>,
    owner: Vec<u32>,
    /// First end of each slot.
    start: [Vec<u32>; 2],
    ends: [Vec<End>; 2],
}

impl Graph {
    /// `id[v]` is the number `layers.verts[v]` goes by here.
    fn new(layers: &Layers, id: &[u32]) -> Graph {
        let links = &layers.links;
        // Links by lower end, then by upper end, ports left to right.
        let end = |side: usize, l: u32| {
            let l = &links[l as usize];
            if side == UP { (id[l.lower as usize], l.dl) } else { (id[l.upper as usize], l.du) }
        };
        let mut slot = vec![1; id.len() + 1];
        let mut port = [vec![0; links.len()], vec![0; links.len()]];
        let sorted = [UP, DOWN].map(|side| {
            let mut start = vec![0; id.len() + 1];
            (0..links.len()).for_each(|l| start[end(side, l as u32).0 as usize + 1] += 1);
            accumulate(&mut start);
            let mut fill = start.clone();
            let mut sorted = vec![0; links.len()];
            for l in 0..links.len() as u32 {
                let at = &mut fill[end(side, l).0 as usize];
                sorted[*at as usize] = l;
                *at += 1;
            }
            for v in 0..id.len() {
                let mine = &mut sorted[start[v] as usize..start[v + 1] as usize];
                if mine.iter().any(|&l| end(side, l).1 != 0.0) {
                    mine.sort_by(|&a, &b| end(side, a).1.total_cmp(&end(side, b).1));
                    for w in 1..mine.len() {
                        let (a, b) = (mine[w - 1], mine[w]);
                        let step = u32::from(end(side, a).1 < end(side, b).1);
                        port[side][b as usize] = port[side][a as usize] + step;
                    }
                    slot[v + 1] = slot[v + 1].max(port[side][mine[mine.len() - 1] as usize] + 1);
                }
            }
            sorted
        });
        slot[0] = 0;
        accumulate(&mut slot);
        let slots = *slot.last().unwrap() as usize;
        let slot_of = |side: usize, l: u32| slot[end(side, l).0 as usize] + port[side][l as usize];
        let mut start = [vec![0; slots + 1], vec![0; slots + 1]];
        let ends = [UP, DOWN].map(|side| {
            let to = |&l: &u32| {
                start[side][slot_of(side, l) as usize + 1] += 1;
                End { to: slot_of(1 - side, l), count: links[l as usize].count }
            };
            sorted[side].iter().map(to).collect()
        });
        start.iter_mut().for_each(|s| accumulate(s));
        let mut owner = vec![0; slots];
        (0..id.len()).for_each(|v| owner[slot[v] as usize..slot[v + 1] as usize].fill(v as u32));
        Graph { slot, owner, start, ends }
    }

    fn slots(&self, v: u32) -> Range<usize> {
        self.slot[v as usize] as usize..self.slot[v as usize + 1] as usize
    }

    fn slot_ends(&self, side: usize, slot: u32) -> &[End] {
        let start = &self.start[side][slot as usize..];
        &self.ends[side][start[0] as usize..start[1] as usize]
    }

    fn ends(&self, side: usize, v: u32) -> &[End] {
        let slots = self.slots(v);
        &self.ends[side]
            [self.start[side][slots.start] as usize..self.start[side][slots.end] as usize]
    }
}

/// Moves one element.
fn shift(list: &mut [u32], from: usize, to: usize) {
    if from < to {
        list[from..=to].rotate_left(1);
    } else {
        list[to..=from].rotate_right(1);
    }
}

fn number(slots: &[u32], x: &mut [u32]) {
    slots.iter().enumerate().for_each(|(i, &s)| x[s as usize] = i as u32);
}

fn accumulate(counts: &mut [u32]) {
    let mut sum = 0;
    for c in counts {
        sum += *c;
        *c = sum;
    }
}

/// Counts crossings with a Fenwick tree (after Barth, Mutzel & Jünger).
#[derive(Default)]
struct Counter {
    tree: Vec<u64>,
    ends: Vec<(u32, u32)>,
}

impl Counter {
    /// Crossings between a layer and the one below it.
    fn below(&mut self, g: &Graph, slots: &[u32], x: &[u32]) -> u64 {
        self.ends.clear();
        let mut width = 0;
        for &slot in slots {
            let first = self.ends.len();
            self.ends
                .extend(g.slot_ends(DOWN, slot).iter().map(|e| (x[e.to as usize] + 1, e.count)));
            self.ends[first..].sort_unstable();
            width = width.max(self.ends.last().map_or(0, |e| e.0 as usize));
        }
        self.tree.clear();
        self.tree.resize(width + 1, 0);
        let (mut total, mut crossings) = (0, 0);
        for &(at, count) in &self.ends {
            let count = u64::from(count);
            let mut left = 0;
            let mut i = at as usize;
            while i > 0 {
                left += self.tree[i];
                i &= i - 1;
            }
            crossings += count * (total - left);
            total += count;
            let mut i = at as usize;
            while i <= width {
                self.tree[i] += count;
                i += i.isolate_lowest_one();
            }
        }
        crossings
    }
}

/// A connected component.
struct Comp {
    /// Top to bottom.
    rows: Range<usize>,
    clusters: Vec<u32>,
}

/// One layer of one component.
struct Row {
    rank: u32,
    verts: Range<usize>,
    /// Their slots, and the range these have in `Search::order`.
    slots: Range<usize>,
    /// Parents before children; the first is the root.
    groups: Range<usize>,
    /// Edges to the row above and below.
    edges: [f64; 2],
    /// `(a, b)`: `b` has flat edges only, and goes where `a` goes.
    follow: Vec<(u32, u32)>,
}

/// The part of a cluster on one layer, or a whole row.
struct Group {
    cluster: u32,
    kids: Range<usize>,
    /// Leftmost slot inside, and the number of slots.
    lead: u32,
    size: u32,
    /// Kids that should be left of other kids because of flat edges.
    before: Vec<(u32, u32)>,
    has_groups: bool,
}

/// State of the search. Vertices are numbered row by row; item `i` is vertex `i`, or group
/// `i - n`.
struct Search {
    g: Graph,
    n: usize,
    comps: Vec<Comp>,
    rows: Vec<Row>,
    groups: Vec<Group>,
    /// Enclosing group of each item.
    parent: Vec<u32>,
    kids: Vec<u32>,
    /// Slots of each row, left to right, and the position of each slot.
    order: Vec<u32>,
    x: Vec<u32>,
    /// Where each item wants to be, from 0 to 1.
    key: Vec<f64>,
    /// Scratch: index of each item in its group.
    index: Vec<u32>,
    /// Sum of the keys inside each cluster and their number; `place` is the order that follows.
    want: Vec<(f64, f64)>,
    place: Vec<u32>,
    /// Vertices with at most one edge on either side that no flat edge holds.
    thin: Vec<bool>,
    /// Neighbours that `sift` has not taken into account yet.
    dirty: Vec<bool>,
    near: [Vec<(u32, i64)>; 2],
    span: Vec<[Range<u32>; 2]>,
    work: u64,
}

impl Group {
    /// Where its slots are in `Search::order`, if its row starts at `start`.
    fn range(&self, start: usize, x: &[u32]) -> Range<usize> {
        let first = start + x[self.lead as usize] as usize;
        first..first + self.size as usize
    }
}

/// A vertex on a chain, and the window of places it may move to: place `i` has `lo + i` other
/// slots of its row to its left.
struct Stop {
    row: usize,
    slot: u32,
    /// Edges to the stop above.
    count: i64,
    at: u32,
    lo: u32,
    len: usize,
}

impl Stop {
    /// The place left of position `x`, or the nearest: `len` if beyond the last.
    fn place(&self, x: u32) -> usize {
        ((x - u32::from(x > self.at)).max(self.lo) - self.lo).min(self.len as u32) as usize
    }
}

/// Fewest crossings to reach each of `len` places from the row above, whose places cost `above`.
fn cheapest(above: &[i64], links: &[(usize, usize, i64)], len: usize) -> Vec<i64> {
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

/// Marks a vertex and the groups around it.
fn mark(dirty: &mut [bool], parent: &[u32], n: usize, v: u32) {
    let mut item = v as usize;
    while !std::mem::replace(&mut dirty[item], true) && parent[item] != u32::MAX {
        item = n + parent[item] as usize;
    }
}

fn find(set: &mut [u32], mut a: u32) -> u32 {
    while set[a as usize] != a {
        set[a as usize] = set[set[a as usize] as usize];
        a = set[a as usize];
    }
    a
}

impl Search {
    /// Also returns the vertex in `layers` that each vertex here stands for.
    fn new(input: &Input, layers: &Layers) -> (Search, Vec<u32>) {
        let verts = &layers.verts;
        let (n, k) = (verts.len(), input.clusters.len());
        let parent_cluster = |c: u32| input.clusters[c as usize].parent.map(|p| p as u32);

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
        let clusters = (0..n as u32).filter_map(|v| Some((v, verts[v as usize].cluster?)));
        clusters.for_each(|(v, c)| join(v, n as u32 + c));
        let nested = (0..k as u32).filter_map(|c| Some((c, parent_cluster(c)?)));
        nested.for_each(|(c, p)| join(n as u32 + c, n as u32 + p));

        // Rows: layers of a component, then vertices by row.
        let mut span = vec![(u32::MAX, 0, 0); n];
        for v in 0..n as u32 {
            let s = &mut span[find(&mut set, v) as usize];
            *s = (s.0.min(verts[v as usize].rank), s.1.max(verts[v as usize].rank), 0);
        }
        let (mut comps, mut rows) = (vec![], vec![]);
        for s in span.iter_mut().filter(|s| s.0 != u32::MAX) {
            s.2 = rows.len() as u32;
            rows.extend((s.0..=s.1).map(|rank| Row {
                rank,
                verts: 0..0,
                slots: 0..0,
                groups: 0..0,
                edges: [0.0; 2],
                follow: vec![],
            }));
            comps.push(Comp { rows: s.2 as usize..rows.len(), clusters: vec![] });
        }
        let old_row: Vec<u32> = (0..n as u32)
            .map(|v| {
                let s = span[find(&mut set, v) as usize];
                s.2 + verts[v as usize].rank - s.0
            })
            .collect();
        let mut old: Vec<u32> = (0..n as u32).collect();
        old.sort_by_key(|&v| old_row[v as usize]);
        let mut id = vec![0; n];
        old.iter().enumerate().for_each(|(i, &v)| id[v as usize] = i as u32);
        let g = Graph::new(layers, &id);
        for (v, &o) in old.iter().enumerate() {
            let row = &mut rows[old_row[o as usize] as usize];
            if row.verts.is_empty() {
                row.verts = v..v;
            }
            row.verts.end = v + 1;
            row.slots = g.slot[row.verts.start] as usize..g.slot[v + 1] as usize;
            for side in [UP, DOWN] {
                row.edges[side] +=
                    g.ends(side, v as u32).iter().map(|e| f64::from(e.count)).sum::<f64>();
            }
        }

        // Walk flat edges from vertices that have other edges to those that do not.
        let flats =
            || layers.paths.iter().filter(flat).map(|p| (id[p[0] as usize], id[p[1] as usize]));
        let mut near: Vec<(u32, u32)> = flats().flat_map(|(a, b)| [(a, b), (b, a)]).collect();
        near.sort_unstable();
        let mut done: Vec<bool> =
            (0..n as u32).map(|v| g.ends(UP, v).len() + g.ends(DOWN, v).len() > 0).collect();
        let (held, free): (Vec<u32>, Vec<u32>) =
            near.iter().map(|p| p.0).partition(|&v| done[v as usize]);
        for root in held.into_iter().chain(free) {
            let mut stack = vec![root];
            done[root as usize] = true;
            while let Some(v) = stack.pop() {
                let first = near.partition_point(|p| p.0 < v);
                for &(_, w) in near[first..].iter().take_while(|p| p.0 == v) {
                    if !std::mem::replace(&mut done[w as usize], true) {
                        rows[old_row[old[v as usize] as usize] as usize].follow.push((v, w));
                        stack.push(w);
                    }
                }
            }
        }

        // Groups by row, parents first: the root, then every cluster around a vertex.
        let mut groups: Vec<(u32, u32)> = (0..rows.len() as u32).map(|r| (r, 0)).collect();
        for &o in &old {
            let outer = std::iter::successors(verts[o as usize].cluster, |&c| parent_cluster(c));
            groups.extend(outer.map(|c| (old_row[o as usize], c + 1)));
        }
        groups.sort_unstable();
        groups.dedup();
        let index = |row: u32, c: Option<u32>| {
            groups.binary_search(&(row, c.map_or(0, |c| c + 1))).unwrap() as u32
        };
        let mut parent: Vec<u32> =
            old.iter().map(|&o| index(old_row[o as usize], verts[o as usize].cluster)).collect();
        for &(r, c) in &groups {
            parent.push(if c == 0 { u32::MAX } else { index(r, parent_cluster(c - 1)) });
        }
        let mut sizes = vec![0; groups.len()];
        parent.iter().filter(|&&p| p != u32::MAX).for_each(|&p| sizes[p as usize] += 1);
        let mut at = 0;
        let mut groups: Vec<Group> = groups
            .iter()
            .zip(sizes)
            .enumerate()
            .map(|(i, (&(r, c), size))| {
                let row = &mut rows[r as usize];
                row.groups = if c == 0 { i..i + 1 } else { row.groups.start..i + 1 };
                at += size;
                let kids = at - size..at - size;
                Group {
                    cluster: c.wrapping_sub(1),
                    kids,
                    lead: 0,
                    size: 0,
                    before: vec![],
                    has_groups: false,
                }
            })
            .collect();
        let mut kids = vec![0; at];
        for (i, &p) in parent.iter().enumerate().filter(|(_, p)| **p != u32::MAX) {
            let group = &mut groups[p as usize];
            kids[group.kids.end] = i as u32;
            group.kids.end += 1;
            group.has_groups |= i >= n;
        }
        let mut seen = vec![false; k];
        for comp in &mut comps {
            let groups =
                &groups[rows[comp.rows.start].groups.start..rows[comp.rows.end - 1].groups.end];
            let clusters = groups.iter().map(|g| g.cluster).filter(|&c| c != u32::MAX);
            comp.clusters
                .extend(clusters.filter(|&c| !std::mem::replace(&mut seen[c as usize], true)));
        }

        let lift = |(mut a, mut b): (u32, u32)| {
            // Lift both ends until they share a group; parents have smaller numbers.
            while parent[a as usize] != parent[b as usize] {
                let deeper = if parent[a as usize] > parent[b as usize] { &mut a } else { &mut b };
                *deeper = n as u32 + parent[*deeper as usize];
            }
            (a, b)
        };
        let mut flats: Vec<(u32, u32)> = flats().map(lift).collect();
        flats.sort_unstable();
        flats.dedup();
        drop_cycles(&mut flats, parent.len());
        let mut thin: Vec<bool> =
            (0..n as u32).map(|v| [UP, DOWN].iter().all(|&s| g.ends(s, v).len() < 2)).collect();
        for (a, b) in flats {
            groups[parent[a as usize] as usize].before.push((a, b));
            [a, b].iter().filter(|&&i| (i as usize) < n).for_each(|&v| thin[v as usize] = false);
        }
        let mut s = Search {
            x: vec![0; g.owner.len()],
            order: vec![0; g.owner.len()],
            g,
            n,
            comps,
            rows,
            groups,
            kids,
            key: vec![0.0; parent.len()],
            index: vec![0; parent.len()],
            dirty: vec![false; parent.len()],
            span: vec![[0..0, 0..0]; parent.len()],
            parent,
            want: vec![(0.0, 0.0); k],
            place: vec![0; k],
            near: [vec![], vec![]],
            thin,
            work: 0,
        };
        (0..s.rows.len()).for_each(|r| s.flatten(r));
        (s, old)
    }

    /// Orders one component. From each start, sweeps that follow the row before settle the big
    /// picture, sweeps that follow both neighbours more and more evenly refine it, sifting and
    /// rerouting polish it. The best result stays.
    fn solve(&mut self, c: usize) {
        let rows = &self.rows[self.comps[c].rows.clone()];
        let (first, last) = (&rows[0], &rows[rows.len() - 1]);
        let verts = first.verts.start..last.verts.end;
        let ends: f64 = rows.iter().map(|r| r.edges[UP] + r.edges[DOWN]).sum();
        let size = verts.len() as u64 + ends as u64;
        // In steps, not seconds, so that results do not depend on the machine.
        let all = (self.g.owner.len() + 2 * self.g.ends[UP].len()) as u64;
        let budget = size * (40 + (30_000_000 / all.max(1)).min(5000));
        let limit = self.work + budget;
        let ramp = (budget / (4 * size)).min(200) as usize;
        let mut chains = vec![];
        let mut best = (u64::MAX, vec![]);
        let mut pick = 0;
        for _ in 0..12 {
            self.visit(c, (verts.start + pick % verts.len()) as u32);
            pick = pick.wrapping_mul(0x9e37_79b9).wrapping_add(0x7f4a_7c15) >> 3;
            let mut here = self.save(c);
            for i in 0..10 {
                if here.0 > 0 {
                    self.sweep(c, i % 2 == 0, 0.0);
                    here = here.min(self.save(c));
                }
            }
            self.restore(c, &here.1);
            if here.0 > 0 {
                (0..ramp).for_each(|i| self.sweep(c, i % 2 == 0, (i as f64 + 0.5) / ramp as f64));
                if self.total(c) > here.0 {
                    self.restore(c, &here.1);
                }
            }
            self.work += (ramp as u64 + 20) * size;
            self.wake(c);
            self.settle(c, limit);
            let mut total = self.total(c);
            while total > 0 && total < best.0.saturating_add(best.0 / 32) && self.work < limit {
                if chains.is_empty() {
                    chains = self.chains(c);
                }
                let mut gain = 0;
                for chain in &chains {
                    if self.work < limit {
                        gain += self.reroute(chain, 32);
                    }
                }
                gain += self.settle(c, limit);
                total -= gain;
                if gain <= total / 256 {
                    break;
                }
            }
            best = best.min(self.save(c));
            if total == 0 || self.work > limit {
                break;
            }
        }
        self.restore(c, &best.1);
    }

    /// Makes `settle` look at everything.
    fn wake(&mut self, c: usize) {
        for row in &self.rows[self.comps[c].rows.clone()] {
            self.dirty[row.verts.clone()].fill(true);
            self.dirty[self.n + row.groups.start..self.n + row.groups.end].fill(true);
        }
    }

    /// Sifts until nothing moves. Returns the crossings saved.
    fn settle(&mut self, c: usize, limit: u64) -> u64 {
        let rows = self.comps[c].rows.clone();
        let mut saved = 0;
        for i in 0.. {
            let order =
                rows.clone().map(|r| if i % 2 == 0 { r } else { rows.end - 1 - (r - rows.start) });
            let gain: u64 = order.map(|r| self.sift(r, 8)).sum();
            saved += gain;
            if gain == 0 || self.work > limit {
                break;
            }
        }
        saved
    }

    /// Crossings, and what it takes to restore this order.
    fn save(&self, c: usize) -> (u64, Vec<u32>) {
        (self.total(c), self.kids[self.kids_of(c)].to_vec())
    }

    fn kids_of(&self, c: usize) -> Range<usize> {
        let rows = &self.rows[self.comps[c].rows.clone()];
        let (first, last) = (rows[0].groups.start, rows[rows.len() - 1].groups.end - 1);
        self.groups[first].kids.start..self.groups[last].kids.end
    }

    /// Longest paths of thin vertices; mostly the bends of one edge.
    fn chains(&self, c: usize) -> Vec<Vec<u32>> {
        let next = |side: usize, v: u32| {
            let next = self.g.ends(side, v).first().map(|e| self.g.owner[e.to as usize]);
            next.filter(|&w| self.thin[w as usize])
        };
        let rows = &self.rows[self.comps[c].rows.clone()];
        let verts = rows[0].verts.start as u32..rows[rows.len() - 1].verts.end as u32;
        let tops = verts.filter(|&v| self.thin[v as usize] && next(UP, v).is_none());
        tops.map(|v| std::iter::successors(Some(v), |&v| next(DOWN, v)).collect()).collect()
    }

    /// Moves a whole chain to where it crosses least, up to `reach` places from where it is, by
    /// dynamic programming over its rows. Returns the crossings saved.
    fn reroute(&mut self, chain: &[u32], reach: u32) -> u64 {
        // The chain and the slots it hangs from.
        let end = |side: usize, v: u32| self.g.ends(side, v).first().copied();
        let top = end(UP, chain[0]).map(|e| (e.to, 0, 0));
        let bottom = end(DOWN, chain[chain.len() - 1]).map(|e| (e.to, 0, e.count));
        let own = |&v: &u32| (self.g.slot[v as usize], reach, end(UP, v).map_or(0, |e| e.count));
        let first = self.rows.partition_point(|r| r.verts.end <= chain[0] as usize)
            - usize::from(top.is_some());
        let path: Vec<Stop> = (top.into_iter().chain(chain.iter().map(own)).chain(bottom))
            .zip(first..)
            .map(|((slot, reach, count), row)| {
                let at = self.x[slot as usize];
                let lo = at.saturating_sub(reach);
                let hi = (at + reach).min(self.rows[row].slots.len() as u32 - 1);
                Stop { row, slot, count: i64::from(count), at, lo, len: (hi - lo) as usize + 1 }
            })
            .collect();

        // Fewest crossings above each place in the window of each stop.
        let mut costs: Vec<Vec<i64>> = vec![vec![0; path[0].len]];
        self.forbid(&path[0], &mut costs[0]);
        let mut old = 0;
        let mut links = vec![];
        for w in path.windows(2) {
            self.crossable(&w[0], &w[1], &mut links);
            self.work += 8 * links.len() as u64;
            let (s, t) = (w[0].place(w[0].at), w[1].place(w[1].at));
            old += links.iter().filter(|l| (s >= l.0) != (t >= l.1)).map(|l| l.2).sum::<i64>();
            let mut cost = cheapest(&costs[costs.len() - 1], &links, w[1].len);
            self.forbid(&w[1], &mut cost);
            costs.push(cost);
        }
        let best = *costs[costs.len() - 1].iter().min().unwrap();
        if best >= old {
            return 0;
        }

        // Walk back up, then move.
        let mut to = vec![0; path.len()];
        for i in (0..path.len()).rev() {
            let cost = &mut costs[i];
            if let Some(below) = path.get(i + 1) {
                self.crossable(&path[i], below, &mut links);
                let mut steps = vec![0; cost.len() + 1];
                for &(s, t, count) in &links {
                    let sign = if to[i + 1] >= t { -1 } else { 1 };
                    steps[0] += if sign < 0 { count } else { 0 };
                    steps[s] += sign * count;
                }
                let mut sum = 0;
                for (c, step) in cost.iter_mut().zip(steps) {
                    sum += step;
                    *c += sum;
                }
            }
            let at = path[i].place(path[i].at);
            to[i] = (0..cost.len()).min_by_key(|&k| (cost[k], k.abs_diff(at))).unwrap();
        }
        for (stop, to) in path.iter().zip(to) {
            self.shift(stop, stop.lo + to as u32);
        }
        (old - best) as u64
    }

    /// Links that the chain may cross between two stops, as `(s, t, count)`: they are crossed by a
    /// chain from place `i` to place `j` if only one of `i >= s` and `j >= t` holds. By `t`, except
    /// for those that pass the lower window by.
    fn crossable(&self, a: &Stop, b: &Stop, links: &mut Vec<(usize, usize, i64)>) {
        links.clear();
        for (t, slot) in self.others(b) {
            for e in self.g.slot_ends(UP, slot).iter().filter(|e| e.to != a.slot) {
                links.push((
                    a.place(self.x[e.to as usize] + 1),
                    t + 1,
                    b.count * i64::from(e.count),
                ));
            }
        }
        for (s, slot) in self.others(a) {
            for e in self.g.slot_ends(DOWN, slot).iter().filter(|e| e.to != b.slot) {
                let t = b.place(self.x[e.to as usize] + 1);
                if t == 0 || t == b.len {
                    links.push((s + 1, t, b.count * i64::from(e.count)));
                }
            }
        }
    }

    /// The slots inside a window, without the stop's own.
    fn others(&self, s: &Stop) -> impl Iterator<Item = (usize, u32)> {
        let (first, own) = (self.rows[s.row].slots.start + s.lo as usize, (s.at - s.lo) as usize);
        let slots = &self.order[first..first + s.len];
        slots
            .iter()
            .enumerate()
            .filter(move |s| s.0 != own)
            .map(move |(i, &s)| (i - usize::from(i > own), s))
    }

    /// Position of the first slot of an item.
    fn left(&self, item: u32) -> u32 {
        self.x[self.lead(item) as usize]
    }

    fn lead(&self, item: u32) -> u32 {
        match (item as usize).checked_sub(self.n) {
            None => self.g.slot[item as usize],
            Some(g) => self.groups[g].lead,
        }
    }

    /// Rules out places inside other vertices or outside the cluster.
    fn forbid(&self, stop: &Stop, cost: &mut [i64]) {
        let row = &self.rows[stop.row];
        if stop.len == 1 || row.groups.len() == 1 && row.slots.len() == row.verts.len() {
            return;
        }
        let group = &self.groups[self.parent[self.g.owner[stop.slot as usize] as usize] as usize];
        let kids = &self.kids[group.kids.clone()];
        let mut free = vec![false; stop.len + 1];
        let first = kids.partition_point(|&k| self.left(k) < stop.lo);
        let end = self.x[group.lead as usize] + group.size;
        let lefts = kids[first..].iter().map(|&k| self.left(k)).chain([end]);
        lefts
            .take_while(|&x| x <= stop.lo + stop.len as u32)
            .for_each(|x| free[stop.place(x)] = true);
        cost.iter_mut().zip(free).filter(|(_, f)| !f).for_each(|(c, _)| *c += 1 << 40);
    }

    /// Moves a chain vertex to a new place.
    fn shift(&mut self, stop: &Stop, to: u32) {
        let v = self.g.owner[stop.slot as usize];
        mark(&mut self.dirty, &self.parent, self.n, v);
        if to == stop.at {
            return;
        }
        let mut group = self.parent[v as usize] as usize;
        let kids = self.groups[group].kids.clone();
        let place = |x: u32| self.kids[kids.clone()].partition_point(|&k| self.left(k) < x);
        let kid = (place(stop.at), if to > stop.at { place(to + 1) - 1 } else { place(to) });
        shift(&mut self.kids[kids], kid.0, kid.1);
        let first = self.rows[stop.row].slots.start;
        let (from, to) = (stop.at as usize, to as usize);
        shift(&mut self.order[first..], from, to);
        for x in from.min(to)..=from.max(to) {
            self.x[self.order[first + x] as usize] = x as u32;
        }
        while group != u32::MAX as usize {
            self.groups[group].lead = self.lead(self.kids[self.groups[group].kids.start]);
            group = self.parent[self.n + group] as usize;
        }
    }

    /// Vertices of each layer, components side by side. `old` has their numbers in `Layers`.
    fn ranks(&self, old: &[u32], layers: usize) -> Vec<Vec<u32>> {
        let mut ranks = vec![vec![]; layers];
        for row in &self.rows {
            let owners = self.order[row.slots.clone()].iter().map(|&s| self.g.owner[s as usize]);
            let mut verts: Vec<u32> = owners.map(|v| old[v as usize]).collect();
            verts.dedup();
            ranks[row.rank as usize].append(&mut verts);
        }
        ranks
    }

    fn total(&self, c: usize) -> u64 {
        let mut counter = Counter::default();
        let rows = self.rows[self.comps[c].rows.clone()].iter();
        rows.map(|r| counter.below(&self.g, &self.order[r.slots.clone()], &self.x)).sum()
    }

    fn restore(&mut self, c: usize, saved: &[u32]) {
        let comp = self.comps[c].rows.clone();
        let kids = self.kids_of(c);
        self.kids[kids].copy_from_slice(saved);
        self.forget(c);
        for row in comp {
            self.flatten(row);
            for v in self.rows[row].verts.clone() {
                self.key[v] =
                    f64::from(self.x[self.g.slot[v] as usize]) / self.rows[row].slots.len() as f64;
            }
            self.pool(row);
        }
    }

    /// First order: by depth-first search from `start`.
    fn visit(&mut self, c: usize, start: u32) {
        let comp = self.comps[c].rows.clone();
        let verts = self.rows[comp.start].verts.start..self.rows[comp.end - 1].verts.end;
        self.key[verts.clone()].fill(-1.0);
        self.forget(c);
        let step = 1.0 / verts.len() as f64;
        let mut next = 0.0;
        let mut stack = vec![];
        for root in std::iter::once(start).chain(verts.start as u32..verts.end as u32) {
            stack.push(root);
            while let Some(v) = stack.pop() {
                if self.key[v as usize] >= 0.0 {
                    continue;
                }
                self.key[v as usize] = next;
                next += step;
                for side in [UP, DOWN] {
                    stack.extend(
                        self.g.ends(side, v).iter().rev().map(|e| self.g.owner[e.to as usize]),
                    );
                }
            }
        }
        if !self.comps[c].clusters.is_empty() {
            // Once just to learn where the clusters want to be.
            comp.clone().for_each(|r| self.sort(r));
            self.rank_clusters(c);
        }
        comp.for_each(|r| self.sort(r));
    }

    /// Sorts every row by the mean position of neighbours: those on the row before count fully,
    /// those on the row after by `ahead`.
    fn sweep(&mut self, c: usize, down: bool, ahead: f64) {
        let comp = self.comps[c].rows.clone();
        self.rank_clusters(c);
        for i in comp.clone() {
            let row = if down { i } else { comp.end - 1 - (i - comp.start) };
            let r = &self.rows[row];
            let near = |side: usize| {
                let other = if side == UP { row.wrapping_sub(1) } else { row + 1 };
                let trust = if (side == UP) == down { 1.0 } else { ahead };
                // A step across a busy gap crosses more edges; the square works best in tests.
                let pull = trust * (r.edges[side] + 0.01).powi(2);
                (self.rows.get(other).map_or(1.0, |r| 1.0 / r.slots.len() as f64), pull)
            };
            let near = [near(UP), near(DOWN)];
            for v in r.verts.start as u32..r.verts.end as u32 {
                let (mut sum, mut weight) = (0.0, 0.0);
                for side in [UP, DOWN] {
                    let (mut s, mut w) = (0.0, 0.0);
                    for e in self.g.ends(side, v) {
                        // Edgeless links hold clusters together.
                        let c = f64::from(e.count.max(1));
                        s += c * (f64::from(self.x[e.to as usize]) + 0.5);
                        w += c;
                    }
                    sum += near[side].1 * near[side].0 * s;
                    weight += near[side].1 * w;
                }
                self.key[v as usize] = if weight > 0.0 {
                    sum / weight
                } else {
                    (f64::from(self.x[self.g.slots(v).start]) + 0.5) / r.slots.len() as f64
                };
            }
            self.sort(row);
        }
    }

    /// Orders a row by the keys of its vertices.
    fn sort(&mut self, row: usize) {
        self.rows[row]
            .follow
            .iter()
            .for_each(|&(a, b)| self.key[b as usize] = self.key[a as usize]);
        self.pool(row);
        self.arrange(row);
        self.flatten(row);
    }

    /// Gives groups the mean key of their vertices.
    fn pool(&mut self, row: usize) {
        for g in self.rows[row].groups.clone().skip(1).rev() {
            let group = &self.groups[g];
            let size = |i: u32| {
                if (i as usize) < self.n {
                    1.0
                } else {
                    f64::from(self.groups[i as usize - self.n].size)
                }
            };
            let sum: f64 =
                self.kids[group.kids.clone()].iter().map(|&i| self.key[i as usize] * size(i)).sum();
            let size = f64::from(group.size);
            self.key[self.n + g] = sum / size;
            let want = &mut self.want[group.cluster as usize];
            *want = (want.0 + sum, want.1 + size);
        }
    }

    /// Orders sibling clusters by the mean key they had since the last call.
    fn rank_clusters(&mut self, c: usize) {
        let mean = |c: u32| self.want[c as usize].0 / self.want[c as usize].1;
        self.comps[c].clusters.sort_by(|&a, &b| mean(a).total_cmp(&mean(b)));
        let sorted = self.comps[c].clusters.iter().enumerate();
        sorted.for_each(|(i, &c)| self.place[c as usize] = i as u32);
        self.forget(c);
    }

    fn forget(&mut self, c: usize) {
        self.comps[c].clusters.iter().for_each(|&c| self.want[c as usize] = (0.0, 0.0));
    }

    /// Sorts the items of a row by `key`, as far as clusters and flat edges allow.
    fn arrange(&mut self, row: usize) {
        let (mut sorted, mut old): (Vec<u64>, Vec<u32>) = (vec![], vec![]);
        for g in self.rows[row].groups.clone() {
            let group = &self.groups[g];
            let kids = &mut self.kids[group.kids.clone()];
            sorted.clear();
            sorted.extend(
                kids.iter().enumerate().map(|(i, &k)| {
                    ((self.key[k as usize] * u32::MAX as f64) as u64) << 32 | i as u64
                }),
            );
            sorted.sort_unstable();
            old.clear();
            old.extend_from_slice(kids);
            kids.iter_mut().zip(&sorted).for_each(|(k, &s)| *k = old[s as u32 as usize]);
            if group.has_groups || !group.before.is_empty() {
                self.constrain(g);
            }
        }
    }

    /// Moves items as little as possible to put flat edges left to right and clusters in order.
    fn constrain(&mut self, g: usize) {
        let group = &self.groups[g];
        let kids = &mut self.kids[group.kids.clone()];
        kids.iter().enumerate().for_each(|(i, &kid)| self.index[kid as usize] = i as u32);
        let at = |i: u32| self.index[i as usize];
        let mut chain: Vec<u32> = kids.iter().copied().filter(|&i| i as usize >= self.n).collect();
        chain.sort_by_key(|&i| self.place[self.groups[i as usize - self.n].cluster as usize]);
        let mut before: Vec<(u32, u32)> = chain.windows(2).map(|w| (at(w[0]), at(w[1]))).collect();
        before.extend(group.before.iter().map(|b| (at(b.0), at(b.1))));
        if before.iter().all(|b| b.0 < b.1) {
            return;
        }
        before.sort_unstable();
        before.dedup();
        // A valid order of the constrained items, leftmost first. Where flat edges contradict the
        // clusters, the clusters win.
        let mut waits = vec![0u32; kids.len()];
        let mut held = vec![false; kids.len()];
        for b in &before {
            waits[b.1 as usize] += 1;
            held[b.0 as usize] = true;
            held[b.1 as usize] = true;
        }
        let first = (0..kids.len() as u32).filter(|&i| held[i as usize] && waits[i as usize] == 0);
        let mut ready: BinaryHeap<Reverse<u32>> = first.map(Reverse).collect();
        let mut chain = chain.iter().map(|&i| at(i));
        // Neighbours in that order that are the wrong way round share their mean place.
        let mut pools: Vec<(f64, f64)> = vec![];
        let mut valid = vec![];
        while let Some(i) = ready.pop().map(|i| i.0).or_else(|| chain.next()) {
            if !std::mem::replace(&mut held[i as usize], false) {
                continue;
            }
            valid.push(i);
            let mut pool = (f64::from(i), 1.0);
            while let Some(&(sum, count)) = pools.last()
                && sum / count >= pool.0 / pool.1
            {
                pool = (pool.0 + sum, pool.1 + count);
                pools.pop();
            }
            pools.push(pool);
            let first = before.partition_point(|b| b.0 < i);
            for b in before[first..].iter().take_while(|b| b.0 == i) {
                waits[b.1 as usize] -= 1;
                if waits[b.1 as usize] == 0 {
                    ready.push(Reverse(b.1));
                }
            }
        }
        let mut place: Vec<f64> = (0..kids.len()).map(|i| i as f64).collect();
        let pooled =
            pools.iter().flat_map(|&(sum, count)| std::iter::repeat_n(sum / count, count as usize));
        valid.iter().zip(pooled).for_each(|(&i, p)| place[i as usize] = p);
        // Constrained items first, so that equal places keep the valid order.
        let mut in_valid = vec![false; kids.len()];
        valid.iter().for_each(|&i| in_valid[i as usize] = true);
        valid.extend((0..kids.len() as u32).filter(|&i| !in_valid[i as usize]));
        valid.sort_by(|&a, &b| place[a as usize].total_cmp(&place[b as usize]));
        let old = kids.to_vec();
        kids.iter_mut().zip(valid).for_each(|(k, i)| *k = old[i as usize]);
    }

    /// Lists the vertices of a row from its item tree and numbers them.
    fn flatten(&mut self, row: usize) {
        let row = &self.rows[row];
        if row.groups.len() == 1
            && row.slots.len() == row.verts.len()
            && self.n == self.g.owner.len()
        {
            let kids = &self.kids[self.groups[row.groups.start].kids.clone()];
            self.order[row.slots.clone()].copy_from_slice(kids);
            let root = &mut self.groups[row.groups.start];
            (root.lead, root.size) = (kids[0], kids.len() as u32);
            return number(kids, &mut self.x);
        }
        let mut at = row.slots.start;
        let mut stack = vec![(row.groups.start, at, self.groups[row.groups.start].kids.clone())];
        while let Some((g, start, rest)) = stack.last_mut() {
            let Some(i) = rest.next() else {
                let group = &mut self.groups[*g];
                (group.lead, group.size) = (self.order[*start], (at - *start) as u32);
                stack.pop();
                continue;
            };
            let item = self.kids[i];
            if let Some(g) = (item as usize).checked_sub(self.n) {
                stack.push((g, at, self.groups[g].kids.clone()));
            } else {
                for s in self.g.slots(item) {
                    self.order[at] = s as u32;
                    at += 1;
                }
            }
        }
        number(&self.order[row.slots.clone()], &mut self.x);
    }

    /// Moves each item of a row to where it crosses least, looking no further once `slack` times
    /// its edges worse than the best. Returns the crossings saved.
    fn sift(&mut self, row: usize, slack: i64) -> u64 {
        let (verts, groups) = (self.rows[row].verts.clone(), self.rows[row].groups.clone());
        if !verts.clone().any(|v| self.dirty[v]) {
            return 0;
        }
        // Neighbour positions of every item in one array per side, left to right.
        self.near.iter_mut().for_each(Vec::clear);
        for &s in &self.order[self.rows[row].slots.clone()] {
            let v = self.g.owner[s as usize] as usize;
            for side in [UP, DOWN] {
                let near = &mut self.near[side];
                if s == self.g.slot[v] {
                    self.span[v][side].start = near.len() as u32;
                }
                let ends = self.g.slot_ends(side, s).iter();
                near.extend(ends.map(|e| (self.x[e.to as usize], i64::from(e.count))));
                self.span[v][side].end = near.len() as u32;
            }
        }
        self.work += (self.near[UP].len() + self.near[DOWN].len()) as u64;
        let start = self.rows[row].slots.start;
        for g in groups.clone().skip(1) {
            let slots = &self.order[self.groups[g].range(start, &self.x)];
            let owner = |s: u32| self.g.owner[s as usize] as usize;
            let (first, last) = (owner(slots[0]), owner(slots[slots.len() - 1]));
            self.span[self.n + g] =
                [UP, DOWN].map(|s| self.span[first][s].start..self.span[last][s].end);
        }
        let gain = groups.map(|g| self.sift_group(start, g, slack)).sum();
        if gain > 0 {
            self.flatten(row);
        }
        gain
    }

    fn sift_group(&mut self, start: usize, g: usize, slack: i64) -> u64 {
        let group = &self.groups[g];
        let kids = &mut self.kids[group.kids.clone()];
        let tied = group.has_groups || !group.before.is_empty();
        // Whether `a` may not swap with `b`.
        let stuck = |a: u32, b: u32| {
            tied && (a.min(b) as usize >= self.n
                || group.before.binary_search(&(a, b)).is_ok()
                || group.before.binary_search(&(b, a)).is_ok())
        };
        let mut steps = [vec![], vec![]];
        let mut mine: Vec<(u32, i64)> = vec![];
        let mut gain = 0;
        let mut at = 0;
        while at < kids.len() {
            let item = kids[at];
            if !std::mem::replace(&mut self.dirty[item as usize], false) {
                at += 1;
                continue;
            }
            // Per side, as steps by position: edges of `item` that end further left than there,
            // less those further right.
            let mut degree = 0;
            for (side, steps) in steps.iter_mut().enumerate() {
                let span = &self.span[item as usize][side];
                mine.clear();
                mine.extend_from_slice(&self.near[side][span.start as usize..span.end as usize]);
                mine.sort_unstable();
                mine.dedup_by(|b, a| {
                    a.1 += if a.0 == b.0 { b.1 } else { 0 };
                    a.0 == b.0
                });
                let total: i64 = mine.iter().map(|m| m.1).sum();
                degree += total;
                let mut balance = -total;
                steps.clear();
                steps.push((0, balance));
                for &(x, count) in &mine {
                    steps.push((x, balance + count));
                    balance += 2 * count;
                    steps.push((x + 1, balance));
                }
            }
            // Crossings added when `item` goes from left of `other` to its right.
            let mut work = 0;
            let mut pass = |other: u32| {
                let mut side = |side: usize| {
                    let span = &self.span[other as usize][side];
                    let ends = self.near[side][span.start as usize..span.end as usize].iter();
                    work += span.len() as u64;
                    let steps = &steps[side];
                    ends.map(|e| e.1 * steps[steps.partition_point(|s| s.0 <= e.0) - 1].1)
                        .sum::<i64>()
                };
                side(UP) + side(DOWN)
            };
            if degree == 0 {
                at += 1;
                continue;
            }
            let (mut best, mut to) = (0, at);
            for right in [true, false] {
                let mut sum = 0;
                let mut i = at;
                while if right { i + 1 < kids.len() } else { i > 0 } {
                    i = if right { i + 1 } else { i - 1 };
                    if sum - best > slack * degree || stuck(item, kids[i]) {
                        break;
                    }
                    sum += if right { pass(kids[i]) } else { -pass(kids[i]) };
                    if sum < best {
                        (best, to) = (sum, i);
                    }
                }
            }
            self.work += work;
            shift(kids, at, to);
            at += usize::from(to <= at);
            if best < 0 {
                gain -= best;
                // Everything inside moved, so its neighbours look again, with the groups around.
                let slots = match (item as usize).checked_sub(self.n) {
                    None => self.g.slots(item),
                    Some(g) => self.groups[g].range(start, &self.x),
                };
                for s in slots {
                    let s = if (item as usize) < self.n { s as u32 } else { self.order[s] };
                    for e in self.g.slot_ends(UP, s).iter().chain(self.g.slot_ends(DOWN, s)) {
                        mark(&mut self.dirty, &self.parent, self.n, self.g.owner[e.to as usize]);
                    }
                }
            }
        }
        gain as u64
    }
}

/// Removes the back edges of a depth-first search from a sorted edge list.
fn drop_cycles(edges: &mut Vec<(u32, u32)>, n: usize) {
    let mut finish = vec![0; n];
    let mut seen = vec![false; n];
    let mut stack = vec![];
    let mut time = 0;
    for i in 0..edges.len() {
        if !std::mem::replace(&mut seen[edges[i].0 as usize], true) {
            stack.push((edges[i].0, i));
        }
        while let Some((v, next)) = stack.pop() {
            if let Some(&(_, to)) = edges.get(next).filter(|e| e.0 == v) {
                stack.push((v, next + 1));
                if !std::mem::replace(&mut seen[to as usize], true) {
                    stack.push((to, edges.partition_point(|e| e.0 < to)));
                }
            } else {
                time += 1;
                finish[v as usize] = time;
            }
        }
    }
    edges.retain(|&(a, b)| finish[a as usize] > finish[b as usize]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        layers,
        types::{ClusterIn, EdgeIn, Kind, Port},
    };

    fn random(seed: &mut u64, below: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as usize % below
    }

    /// Random nested clusters, flat edges, labels, loops, ports, and ranks with holes.
    fn sample(seed: u64) -> (Input, Vec<i64>) {
        let mut s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let r = &mut s;
        let n = 2 + random(r, 25);
        let k = random(r, 7);
        let clusters: Vec<ClusterIn> = (0..k)
            .map(|c| ClusterIn {
                parent: (c > 0 && random(r, 2) == 0).then(|| random(r, c)),
                pad: [8.0; 4],
                min_width: 0.0,
            })
            .collect();
        let labels = random(r, 3) == 0;
        let port = |r: &mut u64| Port { at: (random(r, 3) as f64 * 6.0 - 6.0, 0.0), side: None };
        let edges = (0..random(r, 40))
            .map(|_| EdgeIn {
                tail: random(r, n),
                head: random(r, n),
                weight: random(r, 3) as i64,
                minlen: 1,
                constraint: true,
                tail_port: port(r),
                head_port: port(r),
                label: (labels && random(r, 4) == 0).then_some((30.0, 10.0)),
            })
            .collect();
        let rank = (0..n).map(|_| random(r, 6) as i64 * 3).collect();
        let cluster_of =
            (0..n).map(|_| (k > 0 && random(r, 3) > 0).then(|| random(r, k))).collect();
        let nodes = vec![(54.0, 36.0); n];
        (
            Input {
                nodes,
                cluster_of,
                edges,
                clusters,
                nodesep: 18.0,
                ranksep: 36.0,
                ..Default::default()
            },
            rank,
        )
    }

    /// Every pair of links, by definition.
    fn slow_crossings(l: &Layers) -> u64 {
        let mut at = vec![0; l.verts.len()];
        l.ranks.iter().for_each(|r| r.iter().enumerate().for_each(|(i, &v)| at[v as usize] = i));
        let ends = |i: usize| {
            (
                (at[l.links[i].upper as usize], l.links[i].du),
                (at[l.links[i].lower as usize], l.links[i].dl),
            )
        };
        let mut total = 0;
        for a in 0..l.links.len() {
            for b in 0..l.links.len() {
                let same = l.verts[l.links[a].upper as usize].rank
                    == l.verts[l.links[b].upper as usize].rank;
                if same && ends(a).0 < ends(b).0 && ends(a).1 > ends(b).1 {
                    total += u64::from(l.links[a].count) * u64::from(l.links[b].count);
                }
            }
        }
        total
    }

    #[test]
    fn random_graphs() {
        for seed in 0..400 {
            let (input, rank) = sample(seed);
            let mut l = layers::build(&input, &rank);
            let before = l.ranks.clone();
            order(&input, &mut l);
            assert_eq!(crossings(&l), slow_crossings(&l), "seed {seed}");
            for (r, old) in l.ranks.iter().zip(before) {
                let mut r = r.clone();
                r.sort_unstable();
                assert_eq!(r, old);
            }
            check_clusters(&input, &l, seed);
        }
    }

    fn check_clusters(input: &Input, l: &Layers, seed: u64) {
        let k = input.clusters.len();
        let inside = |v: u32, c: usize| {
            let up = |&c: &usize| input.clusters[c].parent;
            std::iter::successors(l.verts[v as usize].cluster.map(|c| c as usize), up)
                .any(|a| a == c)
        };
        let mut left_of = vec![vec![false; k]; k];
        for (r, verts) in l.ranks.iter().enumerate() {
            let mut spans = vec![None; k];
            for (c, span) in spans.iter_mut().enumerate() {
                let at: Vec<usize> = (0..verts.len()).filter(|&i| inside(verts[i], c)).collect();
                if let (Some(a), Some(b)) = (at.first(), at.last()) {
                    assert_eq!(b - a + 1, at.len(), "cluster {c} split on layer {r}, seed {seed}");
                    *span = Some(*a);
                }
            }
            for a in 0..k {
                for b in 0..k {
                    let siblings = input.clusters[a].parent == input.clusters[b].parent;
                    if siblings && spans[a].is_some() && spans[b].is_some() && spans[a] < spans[b] {
                        assert!(!left_of[b][a], "clusters {a} and {b} swap, seed {seed}");
                        left_of[a][b] = true;
                    }
                }
            }
        }
    }

    #[test]
    fn moves_save_what_they_claim() {
        for seed in 0..400 {
            let (input, rank) = sample(seed);
            let mut l = layers::build(&input, &rank);
            let (mut s, old) = Search::new(&input, &l);
            for c in 0..s.comps.len() {
                let rows = s.comps[c].rows.clone();
                s.visit(c, s.rows[rows.start].verts.start as u32);
                s.dirty.fill(true);
                let mut total = s.total(c);
                for reach in [2, 50] {
                    for chain in s.chains(c) {
                        total -= s.reroute(&chain, reach);
                        assert_eq!(total, s.total(c), "reroute, seed {seed}");
                    }
                    for row in rows.clone() {
                        total -= s.sift(row, 16);
                        assert_eq!(total, s.total(c), "sift, seed {seed}");
                    }
                }
            }
            l.ranks = s.ranks(&old, l.ranks.len());
            check_clusters(&input, &l, seed);
        }
    }

    #[test]
    fn flat_edges_run_left_to_right() {
        let edge = |tail, head| EdgeIn {
            tail,
            head,
            weight: 1,
            minlen: 1,
            constraint: true,
            tail_port: Port::default(),
            head_port: Port::default(),
            label: None,
        };
        // The links alone would order 5..10 the other way round.
        let mut edges: Vec<EdgeIn> = (0..5).map(|i| edge(i, 9 - i)).collect();
        edges.extend((0..4).flat_map(|i| [edge(i, i + 1), edge(i + 5, i + 6)]));
        let input = Input {
            nodes: vec![(54.0, 36.0); 10],
            cluster_of: vec![None; 10],
            edges,
            ..Default::default()
        };
        let mut l = layers::build(&input, &[0, 0, 0, 0, 0, 1, 1, 1, 1, 1]);
        order(&input, &mut l);
        assert_eq!(l.ranks, [[0, 1, 2, 3, 4], [5, 6, 7, 8, 9]]);
        assert!(l.verts.iter().all(|v| matches!(v.kind, Kind::Node(_))));
    }

    #[test]
    fn trees_do_not_cross() {
        let mut seed = 7;
        let mut input = Input {
            nodes: vec![(54.0, 36.0); 300],
            cluster_of: vec![None; 300],
            ..Default::default()
        };
        let mut rank = vec![0; 300];
        for head in 1..300 {
            let tail = random(&mut seed, head);
            rank[head] = rank[tail] + 1;
            let (tail_port, head_port) = (Port::default(), Port::default());
            input.edges.push(EdgeIn {
                tail,
                head,
                weight: 1,
                minlen: 1,
                constraint: true,
                tail_port,
                head_port,
                label: None,
            });
        }
        let mut l = layers::build(&input, &rank);
        order(&input, &mut l);
        assert_eq!(crossings(&l), 0);
    }
}
