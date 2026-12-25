//! Orders each layer to reduce edge crossings.
//!
//! Every connected component is ordered on its own. A layer of a component is a tree of items:
//! vertices, and one group per cluster holding that cluster's items, so clusters are contiguous by
//! construction.
//!
//! 1. A depth-first search lays out a spanning tree almost without crossings (`unfold`).
//! 2. Barycenter sweeps settle the big picture, first one-sided, then with neighbours above and
//!    below counting more and more evenly. The last part does far better than one-sided sweeps on
//!    dense graphs.
//! 3. Local search moves larger and larger pieces: vertices (`sift`), long edges as a whole
//!    (`reroute`), parts that hang by one vertex (`graft`), clusters and rows of flat edges.
use crate::types::{Input, Layers};
use std::{
    cmp::{Ordering, Reverse},
    collections::{BinaryHeap, HashMap},
    ops::Range,
};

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

/// Cost of an impossible place.
const FAR: i64 = 1 << 40;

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

/// The partners of `v` in a sorted list of pairs.
fn firsts(pairs: &[(u32, u32)], v: u32) -> impl Iterator<Item = u32> {
    pairs[pairs.partition_point(|p| p.0 < v)..].iter().take_while(move |p| p.0 == v).map(|p| p.1)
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

impl Row {
    /// Numbers the row's items from 0, vertices first. `n` is the number of all vertices.
    fn items(&self, n: usize) -> impl Fn(u32) -> usize + use<> {
        let (first, groups) = (self.verts.start, n + self.groups.start - self.verts.len());
        move |item| item as usize - if (item as usize) < n { first } else { groups }
    }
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
    /// Vertices inside with a key.
    mass: f64,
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
    /// Where each item wants to be, from 0 to 1; NaN to stay in place.
    key: Vec<f64>,
    /// Scratch: index of each item in its group.
    index: Vec<u32>,
    /// Sum of the keys inside each cluster and their number; `place` is the order that follows.
    want: Vec<(f64, f64)>,
    place: Vec<u32>,
    /// Clusters that `visit` has not reached.
    open: Vec<bool>,
    /// Flat edges in both directions, sorted.
    flats: Vec<(u32, u32)>,
    /// What it costs to draw a flat edge past an item: the edges it crosses, plus one. Empty
    /// without flat edges.
    over: Vec<i64>,
    /// First and last row of each cluster.
    rows_of: Vec<(u32, u32)>,
    /// Neighbours that `sift` has not taken into account yet.
    dirty: Vec<bool>,
    near: [Vec<(u32, i64)>; 2],
    /// Where the neighbours of an item are in `near`; see `Row::items`.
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

/// Cheapest way down a list of stops. `costs[i][k]` is what place `k` of stop `i` costs by itself,
/// `links[i]` is what may be crossed on the way to stop `i + 1`. Ties go to the places nearest to
/// `at`. Returns the cost and the places, if the cost is below `old`.
fn cheapest_path(
    mut costs: Vec<Vec<i64>>,
    links: &[Vec<(usize, usize, i64)>],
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
            let mut sum = 0;
            for (c, step) in cost.iter_mut().zip(steps) {
                sum += step;
                *c += sum;
            }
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
    const MATE: u32 = u32::MAX;
    let mut start = vec![0; tree.len() + 1];
    let has_parent = |b: &&Branch| b.from != u32::MAX;
    tree.iter().filter(has_parent).for_each(|b| start[b.from as usize + 1] += 1);
    accumulate(&mut start);
    // Children of each vertex as (how far it reaches back, index), sorted.
    let mut kids = vec![(0, 0); start[tree.len()] as usize];
    let mut span: Vec<(u32, u32)> = tree.iter().map(|b| (b.row, b.row)).collect();
    let mut fill = start.clone();
    for (i, b) in tree.iter().enumerate().rev().filter(|(_, b)| has_parent(b)) {
        let (from, (top, bottom)) = (b.from as usize, span[i]);
        span[from] = (span[from].0.min(top), span[from].1.max(bottom));
        let row = tree[from].row;
        let back = match b.row.cmp(&row) {
            Ordering::Less => (bottom + 1).saturating_sub(row),
            Ordering::Equal => MATE,
            Ordering::Greater => (row + 1).saturating_sub(top),
        };
        kids[fill[from] as usize] = (back, i as u32);
        fill[from] += 1;
    }
    start.windows(2).for_each(|w| kids[w[0] as usize..w[1] as usize].sort_unstable());
    let kids_of = |i: u32| {
        let mine = &kids[start[i as usize] as usize..start[i as usize + 1] as usize];
        mine.split_at(mine.partition_point(|k| k.0 < MATE))
    };
    let mut out = Vec::with_capacity(tree.len());
    // Vertex, whether to mirror it, whether its children are done.
    let (mut stack, mut list): (Vec<(u32, bool, bool)>, Vec<_>) = (vec![], vec![]);
    let mut mates = vec![];
    for root in (0..tree.len()).rev().filter(|&i| tree[i].from == u32::MAX) {
        stack.push((root as u32, false, false));
    }
    while let Some((i, mirror, done)) = stack.pop() {
        if done {
            out.push(tree[i as usize].v);
            continue;
        }
        mates.clear();
        mates.push(i);
        let mut k = 0;
        while k < mates.len() {
            mates.extend(kids_of(mates[k]).1.iter().map(|k| k.1));
            k += 1;
        }
        // Those that reach back furthest go to the two ends, on the left mirrored.
        let reach = |&i: &u32| kids_of(i).0.last().map_or(0, |k| k.0);
        mates.sort_by_key(reach);
        let last = mates.len() - 1;
        let mut left = None;
        if last > 0 && reach(&mates[last - 1]) > 0 {
            mates[..last].rotate_right(1);
            left = kids_of(mates[0]).0.last();
        } else if let [.., k, _] = kids_of(mates[last]).0 {
            left = Some(k).filter(|k| k.0 > 0 && last == 0);
        }
        list.clear();
        list.extend(left.map(|k| (k.1, !mirror, false)));
        list.extend(mates.iter().map(|&i| (i, false, true)));
        for &i in &mates {
            let rest = kids_of(i).0.iter().filter(|&k| Some(k) != left);
            list.extend(rest.map(|k| (k.1, mirror, false)));
        }
        if !mirror {
            list.reverse();
        }
        stack.extend(&list);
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
        let row_of: Vec<u32> = (0..n as u32)
            .map(|v| {
                let s = span[find(&mut set, v) as usize];
                s.2 + verts[v as usize].rank - s.0
            })
            .collect();
        let mut fill = vec![0; rows.len() + 1];
        row_of.iter().for_each(|&r| fill[r as usize + 1] += 1);
        accumulate(&mut fill);
        for (row, w) in rows.iter_mut().zip(fill.windows(2)) {
            row.verts = w[0] as usize..w[1] as usize;
        }
        let (mut id, mut old) = (vec![0; n], vec![0; n]);
        for (v, &row) in row_of.iter().enumerate() {
            id[v] = fill[row as usize];
            old[id[v] as usize] = v as u32;
            fill[row as usize] += 1;
        }
        let g = Graph::new(layers, &id);
        for row in &mut rows {
            row.slots = g.slot[row.verts.start] as usize..g.slot[row.verts.end] as usize;
            for side in [UP, DOWN] {
                let starts = &g.start[side];
                let ends = starts[row.slots.start] as usize..starts[row.slots.end] as usize;
                row.edges[side] = g.ends[side][ends].iter().map(|e| f64::from(e.count)).sum();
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
                for w in firsts(&near, v) {
                    if !std::mem::replace(&mut done[w as usize], true) {
                        rows[row_of[old[v as usize] as usize] as usize].follow.push((v, w));
                        stack.push(w);
                    }
                }
            }
        }

        // Groups by row, parents first: the root, then every cluster around a vertex.
        let mut groups: Vec<(u32, u32)> = (0..rows.len() as u32).map(|r| (r, 0)).collect();
        for &o in &old {
            let outer = std::iter::successors(verts[o as usize].cluster, |&c| parent_cluster(c));
            groups.extend(outer.map(|c| (row_of[o as usize], c + 1)));
        }
        groups.sort_unstable();
        groups.dedup();
        let mut roots = vec![0; rows.len()];
        groups.iter().enumerate().rev().for_each(|(i, g)| roots[g.0 as usize] = i as u32);
        let index = |row: u32, c: Option<u32>| match c {
            None => roots[row as usize],
            Some(c) => groups.binary_search(&(row, c + 1)).unwrap() as u32,
        };
        let mut parent: Vec<u32> =
            old.iter().map(|&o| index(row_of[o as usize], verts[o as usize].cluster)).collect();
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
                    mass: 0.0,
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
        let mut rows_of = vec![(u32::MAX, 0); k];
        for comp in &mut comps {
            for row in comp.rows.clone() {
                for group in &groups[rows[row].groups.clone()][1..] {
                    let span = &mut rows_of[group.cluster as usize];
                    if span.0 == u32::MAX {
                        span.0 = row as u32;
                        comp.clusters.push(group.cluster);
                    }
                    span.1 = row as u32;
                }
            }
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
        for (a, b) in flats {
            groups[parent[a as usize] as usize].before.push((a, b));
        }
        let mut over = vec![];
        if !near.is_empty() {
            let ups = |v: u32| g.ends(UP, v).iter().map(|e| i64::from(e.count)).sum::<i64>();
            over.extend((0..n as u32).map(|v| 1 + ups(v)));
            over.resize(parent.len(), 1);
            for i in (0..n).chain((n..parent.len()).rev()).filter(|&i| parent[i] != u32::MAX) {
                over[n + parent[i] as usize] += over[i] - 1;
            }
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
            span: vec![],
            parent,
            want: vec![(0.0, 0.0); k],
            place: vec![0; k],
            open: vec![false; k],
            near: [vec![], vec![]],
            flats: near,
            over,
            rows_of,
            work: 0,
        };
        (0..s.rows.len()).for_each(|r| s.flatten(r));
        (s, old)
    }

    /// Orders one component. From each start, sweeps that follow the row before settle the big
    /// picture, sweeps that follow both neighbours more and more evenly refine it, and sifting
    /// finishes it. The best result is then polished by moving larger and larger pieces.
    fn solve(&mut self, c: usize) {
        let verts = self.verts(c);
        let size = self.size(self.comps[c].rows.clone());
        // In steps, not seconds, so that results do not depend on the machine.
        let all = (self.g.owner.len() + 2 * self.g.ends[UP].len()) as u64;
        let budget = size * (40 + (60_000_000 / all.max(1)).min(1500));
        let limit = self.work + budget;
        let sweeps = (budget / (7 * size)).min(100) as usize;
        let explore = self.work + budget / 3;
        let first = sweeps.min(10);
        let mut best = (u64::MAX, vec![]);
        let huge = budget < 60 * size;
        let (mut pick, mut dull, mut curved) = (0, 0, huge);
        while best.0 > 0 && dull < 3 && self.work < explore {
            // Where the search starts can matter a lot, and shows early.
            let mut warm = (u64::MAX, vec![]);
            let race = if best.0 == u64::MAX && !huge { 3 } else { 1 };
            for _ in 0..race {
                self.visit(c, (verts.start + pick % verts.len()) as u32);
                pick = pick.wrapping_mul(0x9e37_79b9).wrapping_add(0x7f4a_7c15) >> 3;
                warm = warm.min(self.save(c));
                for i in 0..first {
                    if warm.0 == 0 {
                        break;
                    }
                    self.sweep(c, i % 2 == 0, 0.001);
                    // Counting takes longer than sweeping.
                    if budget > 500 * size || i + 2 >= first {
                        warm = warm.min(self.save(c));
                    }
                }
                if warm.0 == 0 {
                    break;
                }
            }
            // The two-sided sweeps can fold a graph that was nearly flat, so see what works.
            let mut here = (u64::MAX, vec![]);
            let ways = if best.0 == u64::MAX && !huge { vec![false, true] } else { vec![curved] };
            for two_sided in ways {
                self.restore(c, &warm.1);
                for i in (0..sweeps).filter(|_| two_sided && here.0 > 0) {
                    self.sweep(c, i % 2 == 0, (i as f64 + 0.5) / sweeps as f64);
                }
                self.wake(c);
                self.settle(c, limit);
                let settled = self.save(c);
                if settled.0 < here.0 {
                    curved = two_sided;
                    here = settled;
                }
            }
            dull = if here.0 >= best.0 - best.0 / 128 { dull + 1 } else { 0 };
            best = best.min(here);
        }
        self.restore(c, &best.1);

        let (mut total, mut chains, mut branches) = (best.0, vec![], vec![]);
        for round in 0.. {
            if total == 0 || self.work + 20 * size > limit {
                break;
            }
            let crossed = self.crossed(c);
            // First nearby, then further and further away.
            let reach = 16 << (2 * round.min(5));
            let mut gain = 0;
            if round == 0 {
                chains = self.chains(c);
            }
            for chain in chains
                .iter()
                .filter(|chain| chain.iter().any(|&v| crossed[v as usize - verts.start]))
            {
                if self.work < limit {
                    gain += self.reroute(chain, reach);
                }
            }
            gain += self.settle(c, limit);
            // Finding the branches takes a while.
            if gain <= total / 32 && self.work + 20 * size < limit {
                let crossed = self.crossed(c);
                if branches.is_empty() {
                    branches.extend(self.branches(c, false).into_iter().map(|b| (b, false)));
                    if !self.comps[c].clusters.is_empty() {
                        branches.extend(self.branches(c, true).into_iter().map(|b| (b, true)));
                    }
                }
                for ((root, branch), whole) in &branches {
                    let mut verts = branch.iter().map(|&v| v as usize - verts.start);
                    if self.work < limit && verts.any(|v| crossed[v]) {
                        gain += self.graft(*root, branch, *whole);
                    }
                }
                gain += self.swap_clusters(c, limit);
                gain += self.turn_flats(c, limit);
                gain += self.settle(c, limit);
            }
            total -= gain;
            if gain <= total / 128 {
                break;
            }
        }
    }

    fn verts(&self, c: usize) -> Range<usize> {
        let rows = &self.rows[self.comps[c].rows.clone()];
        rows[0].verts.start..rows[rows.len() - 1].verts.end
    }

    /// Slots and edge ends of some rows, the unit of `work`.
    fn size(&self, rows: Range<usize>) -> u64 {
        let size = |r: &Row| r.slots.len() as u64 + (r.edges[UP] + r.edges[DOWN]) as u64;
        self.rows[rows].iter().map(size).sum()
    }

    /// Which vertices of a component have an edge that crosses another.
    fn crossed(&mut self, c: usize) -> Vec<bool> {
        self.work += self.size(self.comps[c].rows.clone());
        let verts = self.verts(c);
        let mut out = vec![false; verts.len()];
        let mut ends = vec![];
        for row in &self.rows[self.comps[c].rows.clone()] {
            for side in [UP, DOWN] {
                ends.clear();
                for &s in &self.order[row.slots.clone()] {
                    let x = self.g.slot_ends(side, s).iter().map(|e| self.x[e.to as usize]);
                    let v = self.g.owner[s as usize] as usize - verts.start;
                    if let Some(first) = x.clone().min() {
                        ends.push((v, first, x.max().unwrap_or(first)));
                    }
                }
                // Something on the left ends further right, or the other way round.
                let mut far = 0;
                for &(v, first, last) in &ends {
                    out[v] |= far > first;
                    far = far.max(last);
                }
                let mut far = u32::MAX;
                for &(v, first, last) in ends.iter().rev() {
                    out[v] |= far < last;
                    far = far.min(first);
                }
            }
        }
        out
    }

    /// Makes `settle` look at all vertices that cross something.
    fn wake(&mut self, c: usize) {
        let first = self.verts(c).start as u32;
        for (v, crossed) in (first..).zip(self.crossed(c)) {
            if crossed || firsts(&self.flats, v).next().is_some() {
                mark(&mut self.dirty, &self.parent, self.n, v);
            }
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
    fn save(&mut self, c: usize) -> (u64, Vec<u32>) {
        self.work += 2 * self.size(self.comps[c].rows.clone());
        (self.total(c), self.kids[self.kids_of(c)].to_vec())
    }

    fn kids_of(&self, c: usize) -> Range<usize> {
        let rows = &self.rows[self.comps[c].rows.clone()];
        let (first, last) = (rows[0].groups.start, rows[rows.len() - 1].groups.end - 1);
        self.groups[first].kids.start..self.groups[last].kids.end
    }

    /// At most one edge on either side, and no flat ones.
    fn thin(&self, v: u32) -> bool {
        firsts(&self.flats, v).next().is_none()
            && [UP, DOWN].iter().all(|&side| self.g.ends(side, v).len() < 2)
    }

    /// Longest paths of thin vertices; mostly the bends of one edge.
    fn chains(&self, c: usize) -> Vec<Vec<u32>> {
        let next = |side: usize, v: u32| {
            let next = self.g.ends(side, v).first().map(|e| self.g.owner[e.to as usize]);
            next.filter(|&w| self.thin(w))
        };
        let rows = &self.rows[self.comps[c].rows.clone()];
        let verts = rows[0].verts.start as u32..rows[rows.len() - 1].verts.end as u32;
        let tops = verts.filter(|&v| self.thin(v) && next(UP, v).is_none());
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

        let (mut old, mut links) = (0, vec![]);
        for w in path.windows(2) {
            let crossable = self.crossable(&w[0], &w[1]);
            self.work += 8 * crossable.len() as u64 + 64;
            let (s, t) = (w[0].place(w[0].at), w[1].place(w[1].at));
            old += crossable.iter().filter(|l| (s >= l.0) != (t >= l.1)).map(|l| l.2).sum::<i64>();
            links.push(crossable);
        }
        let costs: Vec<Vec<i64>> = path.iter().map(|stop| self.forbid(stop)).collect();
        let at: Vec<usize> = path.iter().map(|stop| stop.place(stop.at)).collect();
        old += costs.iter().zip(&at).map(|(cost, &at)| cost[at]).sum::<i64>();
        let Some((new, to)) = cheapest_path(costs, &links, &at, old) else { return 0 };
        path.iter().zip(to).for_each(|(stop, to)| self.shift(stop, stop.lo + to as u32));
        (old - new) as u64
    }

    /// Parts of a component that hang from the rest by a single vertex, with that vertex; not
    /// those that `reroute` handles. By Tarjan's low points. If `whole`, clusters hold their
    /// members together, so the parts are made of vertices outside clusters and whole clusters.
    fn branches(&self, c: usize, whole: bool) -> Vec<(u32, Vec<u32>)> {
        let verts = self.verts(c);
        // Clusters are numbered after the vertices.
        let clusters = if whole { &self.comps[c].clusters[..] } else { &[] };
        let first = verts.end as u32;
        let node_of: HashMap<u32, u32> = clusters.iter().copied().zip(first..).collect();
        let mut near = vec![];
        for v in verts.start as u32..first {
            let ends = self.g.ends(UP, v).iter().chain(self.g.ends(DOWN, v));
            near.extend(ends.map(|e| (v, self.g.owner[e.to as usize])));
            near.extend(firsts(&self.flats, v).map(|w| (v, w)));
            for g in self.around(v) {
                let node = |g: u32| node_of.get(&self.groups[g as usize].cluster);
                near.extend(node(g).into_iter().flat_map(|&c| [(v, c), (c, v)]));
            }
        }
        near.sort_unstable();
        let nodes = verts.len() + clusters.len();
        let degree = |v: u32| self.g.ends(UP, v).len() + self.g.ends(DOWN, v).len();
        let start = verts.clone().max_by_key(|&v| (degree(v as u32), Reverse(v))).unwrap();
        // Visiting number, from 1, and the least number that the part below a vertex touches.
        let (mut num, mut low) = (vec![0; nodes], vec![0; nodes]);
        let mut visited = vec![start as u32];
        (num[start - verts.start], low[start - verts.start]) = (1, 1);
        let first_of = |v: u32| near.partition_point(|p| p.0 < v);
        let mut stack = vec![(start as u32, first_of(start as u32))];
        let (mut out, mut size) = (vec![], 0);
        while let Some((v, next)) = stack.last_mut() {
            let at = *v as usize - verts.start;
            if let Some(&(_, w)) = near.get(*next).filter(|p| p.0 == *v) {
                *next += 1;
                let to = w as usize - verts.start;
                if num[to] == 0 {
                    visited.push(w);
                    (num[to], low[to]) = (visited.len(), visited.len());
                    stack.push((w, first_of(w)));
                } else {
                    low[at] = low[at].min(num[to]);
                }
                continue;
            }
            stack.pop();
            let Some(&(up, _)) = stack.last() else { break };
            let to = up as usize - verts.start;
            if low[at] < num[to] {
                low[to] = low[to].min(low[at]);
                continue;
            }
            let part = &visited[num[at] - 1..];
            if up >= first || 2 * part.len() >= verts.len() || size > 50 * verts.len() {
                continue;
            }
            size += part.len();
            // Not the rest of a cluster around `up`.
            let node = |g: u32| node_of.get(&self.groups[g as usize].cluster);
            let mut around = self.around(up).filter_map(node);
            if whole && around.any(|c| part.contains(c)) || self.thin(up) {
                continue;
            }
            let mut part: Vec<u32> = part.iter().copied().filter(|&v| v < first).collect();
            if !part.iter().all(|&v| self.thin(v)) {
                part.sort_unstable();
                out.push((up, part));
            }
        }
        out
    }

    /// Moves a branch, as one block per row, to where it crosses least, as it is or mirrored.
    /// Returns the crossings saved.
    fn graft(&mut self, root: u32, branch: &[u32], whole: bool) -> u64 {
        let row_of = |v: u32| self.rows.partition_point(|r| r.verts.end <= v as usize);
        let rows = row_of(branch[0])..row_of(branch[branch.len() - 1]) + 1;
        let root_row = row_of(root);
        let mut inside =
            vec![false; self.rows[rows.end - 1].verts.end - self.rows[rows.start].verts.start];
        let base = self.rows[rows.start].verts.start;
        branch.iter().for_each(|&v| inside[v as usize - base] = true);
        let inside = |v: u32| inside.get((v as usize).wrapping_sub(base)).is_some_and(|&i| i);
        let holds = |s: &Search, item: u32| inside(s.g.owner[s.lead(item) as usize]);

        // Per row: the branch, its group, the places between other items.
        let first_slot = self.rows[rows.start].slots.start;
        let mut y = vec![0; self.rows[rows.end - 1].slots.end - first_slot];
        let (mut groups, mut costs, mut at, mut links) = (vec![], vec![], vec![], vec![]);
        let mut rest = branch;
        for row in rows.clone() {
            let r = &self.rows[row];
            let (block, others) =
                rest.split_at(rest.partition_point(|&v| (v as usize) < r.verts.end));
            rest = others;
            let g = if whole { r.groups.start } else { self.parent[block[0] as usize] as usize };
            let cluster = |&v: &u32| self.groups[self.parent[v as usize] as usize].cluster;
            if !whole && block.iter().any(|v| cluster(v) != cluster(&branch[0])) {
                return 0;
            }
            let (mut count, mut here) = (0, None);
            for &s in &self.order[r.slots.clone()] {
                if inside(self.g.owner[s as usize]) {
                    here.get_or_insert(count);
                } else {
                    y[s as usize - first_slot] = count;
                    count += 1;
                }
            }
            let here = here.unwrap_or(0);
            let mut cost = vec![FAR; count + 1];
            cost[here] = 0;
            for &k in self.kids[self.groups[g].kids.clone()].iter().filter(|&&k| !holds(self, k)) {
                let size = match (k as usize).checked_sub(self.n) {
                    None => self.g.slots(k).len(),
                    Some(g) => self.groups[g].size as usize,
                };
                let left = y[self.lead(k) as usize - first_slot];
                cost[left] = 0;
                cost[left + size] = 0;
            }

            // Links from the root to this row, against all others there.
            let side = if row > root_row { UP } else { DOWN };
            let ends = |v: u32, side: usize| self.g.ends(side, v).iter();
            let to_root = |v: &u32| ends(*v, side).filter(|e| self.g.owner[e.to as usize] == root);
            let held: i64 = block.iter().flat_map(to_root).map(|e| i64::from(e.count)).sum();
            let others = || {
                self.order[r.slots.clone()].iter().filter(|&&s| !inside(self.g.owner[s as usize]))
            };
            if held > 0 {
                let from = self.left(root);
                let mut steps = vec![0; count + 2];
                for &s in others() {
                    let right = y[s as usize - first_slot] + 1;
                    for e in self.g.slot_ends(side, s) {
                        let count = held * i64::from(e.count);
                        match self.x[e.to as usize].cmp(&from) {
                            Ordering::Less => {
                                steps[0] += count;
                                steps[right] -= count;
                            }
                            Ordering::Greater => steps[right] += count,
                            Ordering::Equal => {}
                        }
                    }
                }
                let mut sum = 0;
                for (c, step) in cost.iter_mut().zip(steps) {
                    sum += step;
                    *c += sum;
                }
            }
            if row > rows.start {
                let own = block
                    .iter()
                    .flat_map(|&v| ends(v, UP))
                    .filter(|e| inside(self.g.owner[e.to as usize]));
                let own: i64 = own.map(|e| i64::from(e.count)).sum();
                let mut crossable = vec![];
                for &s in others() {
                    for e in self
                        .g
                        .slot_ends(UP, s)
                        .iter()
                        .filter(|e| !inside(self.g.owner[e.to as usize]))
                    {
                        let from = y[e.to as usize - first_slot] + 1;
                        crossable.push((
                            from,
                            y[s as usize - first_slot] + 1,
                            own * i64::from(e.count),
                        ));
                    }
                }
                self.work += 8 * crossable.len() as u64;
                links.push(crossable);
            }
            groups.push(g);
            costs.push(cost);
            at.push(here);
        }
        let Some((_, to)) = cheapest_path(costs, &links, &at, i64::MAX) else { return 0 };
        if whole {
            // Clusters outside must stay on one side, in case the branch has clusters too.
            let mut left_of = HashMap::new();
            for (row, &to) in rows.clone().zip(&to) {
                for &k in &self.kids[self.groups[self.rows[row].groups.start].kids.clone()] {
                    if k as usize >= self.n && !holds(self, k) {
                        let left = y[self.lead(k) as usize - first_slot] < to;
                        let cluster = self.groups[k as usize - self.n].cluster;
                        if *left_of.entry(cluster).or_insert(left) != left {
                            return 0;
                        }
                    }
                }
            }
        }
        for mirror in [false, true] {
            let mut change = vec![];
            for (&g, &to) in groups.iter().zip(&to) {
                let kids = self.kids[self.groups[g].kids.clone()].iter().copied();
                let (mut block, others): (Vec<u32>, Vec<u32>) = kids.partition(|&k| holds(self, k));
                if mirror {
                    block.reverse();
                }
                for &k in block.iter().filter(|&&k| mirror && k as usize >= self.n) {
                    let mut inner = vec![k as usize - self.n];
                    while let Some(g) = inner.pop() {
                        let kids = self.kids[self.groups[g].kids.clone()].iter().rev();
                        inner
                            .extend(kids.clone().filter_map(|&k| (k as usize).checked_sub(self.n)));
                        change.push((g, kids.copied().collect()));
                    }
                }
                let split = others.partition_point(|&k| y[self.lead(k) as usize - first_slot] < to);
                change.push((g, [&others[..split], &block, &others[split..]].concat()));
            }
            let gain = self.attempt(rows.clone(), change);
            if gain > 0 {
                return gain;
            }
        }
        0
    }

    /// Gives groups in some rows new kids if that saves crossings, and returns how many.
    fn attempt(&mut self, rows: Range<usize>, mut change: Vec<(usize, Vec<u32>)>) -> u64 {
        let near = rows.start.saturating_sub(1)..rows.end;
        self.work += 4 * self.size(near.clone());
        let before = self.cost(near.clone());
        for keep in [true, false] {
            for (g, kids) in &mut change {
                self.kids[self.groups[*g].kids.clone()].swap_with_slice(kids);
            }
            rows.clone().for_each(|r| self.flatten(r));
            let gain = if keep { before.saturating_sub(self.cost(near.clone())) } else { 0 };
            if gain > 0 {
                for v in self.rows[rows.start].verts.start..self.rows[rows.end - 1].verts.end {
                    mark(&mut self.dirty, &self.parent, self.n, v as u32);
                }
                return gain;
            }
        }
        0
    }

    /// Reverses items that flat edges join, where that saves crossings. Returns how many.
    fn turn_flats(&mut self, c: usize, limit: u64) -> u64 {
        let mut saved = 0;
        for row in self.comps[c].rows.clone() {
            for g in self.rows[row].groups.clone() {
                let group = &self.groups[g];
                if group.before.is_empty() || group.has_groups {
                    // Clusters must agree with other rows.
                    continue;
                }
                let mut kids = self.kids[group.kids.clone()].to_vec();
                let at = |i: u32| kids.partition_point(|&k| self.left(k) < self.left(i)) as u32;
                let places = group.before.iter().map(|&(a, b)| (at(a), at(b)));
                let mut near: Vec<(u32, u32)> =
                    places.flat_map(|(a, b)| [(a, b), (b, a)]).collect();
                near.sort_unstable();
                let mut seen = vec![false; kids.len()];
                for &(start, _) in &near {
                    if self.work > limit || std::mem::replace(&mut seen[start as usize], true) {
                        continue;
                    }
                    let mut part = vec![start];
                    let mut i = 0;
                    while i < part.len() {
                        for w in firsts(&near, part[i]) {
                            if !std::mem::replace(&mut seen[w as usize], true) {
                                part.push(w);
                            }
                        }
                        i += 1;
                    }
                    part.sort_unstable();
                    let turn = |kids: &mut [u32]| {
                        for (&i, &j) in part.iter().zip(part.iter().rev()).take(part.len() / 2) {
                            kids.swap(i as usize, j as usize);
                        }
                    };
                    turn(&mut kids);
                    let gain = self.attempt(row..row + 1, vec![(g, kids.clone())]);
                    saved += gain;
                    if gain == 0 {
                        turn(&mut kids);
                    }
                }
            }
        }
        saved
    }

    /// Swaps sibling clusters that are next to each other on every row they share, where that
    /// saves crossings. Returns how many.
    fn swap_clusters(&mut self, c: usize, limit: u64) -> u64 {
        let groups = self.rows[self.comps[c].rows.start].groups.start
            ..self.rows[self.comps[c].rows.end - 1].groups.end;
        let mut pairs = vec![];
        for group in self.groups[groups].iter().filter(|g| g.has_groups) {
            let kids = self.kids[group.kids.clone()].iter();
            let clusters =
                kids.filter_map(|&k| Some(self.groups[(k as usize).checked_sub(self.n)?].cluster));
            let clusters: Vec<u32> = clusters.collect();
            pairs.extend(clusters.windows(2).map(|w| (w[0], w[1])));
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut saved = 0;
        for (a, b) in pairs {
            if self.work > limit {
                break;
            }
            let (of_a, of_b) = (self.rows_of[a as usize], self.rows_of[b as usize]);
            let rows = of_a.0.max(of_b.0) as usize..of_a.1.min(of_b.1) as usize + 1;
            // On each row, bring one to the other side of the other.
            for a_moves in [true, false] {
                let change: Option<Vec<_>> =
                    rows.clone().map(|row| self.swapped(row, a, b, a_moves)).collect();
                let gain = change.map_or(0, |change| self.attempt(rows.clone(), change));
                saved += gain;
                if gain > 0 {
                    break;
                }
            }
        }
        saved
    }

    /// The groups around a vertex from the inside out, without its row.
    fn around(&self, v: u32) -> impl Iterator<Item = u32> {
        let up = |&g: &u32| Some(self.parent[self.n + g as usize]);
        std::iter::successors(Some(self.parent[v as usize]), up)
            .take_while(|&g| self.parent[self.n + g as usize] != u32::MAX)
    }

    /// The group of a cluster on a row.
    fn group_of(&self, row: usize, cluster: u32) -> Option<usize> {
        // Sorted by cluster after the root.
        let first = self.rows[row].groups.start + 1;
        let groups = &self.groups[first..self.rows[row].groups.end];
        groups.binary_search_by_key(&cluster, |g| g.cluster).ok().map(|g| first + g)
    }

    /// The group around clusters `a` and `b` on a row, and its kids after a swap. None if `a` is
    /// not the last cluster before `b`.
    fn swapped(&self, row: usize, a: u32, b: u32, a_moves: bool) -> Option<(usize, Vec<u32>)> {
        let (a, b) = (self.n + self.group_of(row, a)?, self.n + self.group_of(row, b)?);
        let g = self.parent[a] as usize;
        let mut kids = self.kids[self.groups[g].kids.clone()].to_vec();
        let at = |i: usize| kids.iter().position(|&k| k as usize == i);
        let (from, to) = (at(a)?, at(b)?);
        if from > to || kids[from + 1..to].iter().any(|&k| k as usize >= self.n) {
            return None;
        }
        if a_moves {
            kids[from..=to].rotate_left(1);
        } else {
            kids[from..=to].rotate_right(1);
        }
        Some((g, kids))
    }

    /// Links that the chain may cross between two stops, as `(s, t, count)`: they are crossed by a
    /// chain from place `i` to place `j` if only one of `i >= s` and `j >= t` holds. By `t`, except
    /// for those that pass the lower window by.
    fn crossable(&self, a: &Stop, b: &Stop) -> Vec<(usize, usize, i64)> {
        let mut links = vec![];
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
        links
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

    /// What each place in a window costs by itself: a lot inside other vertices or outside the
    /// cluster, a little inside flat edges.
    fn forbid(&self, stop: &Stop) -> Vec<i64> {
        let row = &self.rows[stop.row];
        let v = self.g.owner[stop.slot as usize] as usize;
        let group = &self.groups[self.parent[v] as usize];
        let plain = row.groups.len() == 1 && row.slots.len() == row.verts.len();
        if stop.len == 1 || plain && group.before.is_empty() {
            return vec![0; stop.len];
        }
        let kids = &self.kids[group.kids.clone()];
        let mut cost = vec![FAR; stop.len + 1];
        let first = kids.partition_point(|&k| self.left(k) < stop.lo);
        let end = self.x[group.lead as usize] + group.size;
        let lefts = kids[first..].iter().map(|&k| self.left(k)).chain([end]);
        let inside = lefts.take_while(|&x| x <= stop.lo + stop.len as u32);
        inside.for_each(|x| cost[stop.place(x)] = 0);
        cost.truncate(stop.len);
        for &(a, b) in &group.before {
            let (a, b) = if self.left(a) < self.left(b) { (a, b) } else { (b, a) };
            let size = match (a as usize).checked_sub(self.n) {
                None => self.g.slots(a).len() as u32,
                Some(g) => self.groups[g].size,
            };
            let place = |x: u32| x - u32::from(x > stop.at);
            let (from, to) = (place(self.left(a) + size), place(self.left(b)));
            for k in from.max(stop.lo)..(to + 1).min(stop.lo + stop.len as u32) {
                cost[(k - stop.lo) as usize] += self.over[v];
            }
        }
        cost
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
        self.cost(self.comps[c].rows.clone())
    }

    /// Crossings below and along some rows. A flat edge crosses what goes up from the vertices
    /// it passes; one more for each of these keeps it short, and one for running right to left.
    fn cost(&self, rows: Range<usize>) -> u64 {
        let mut counter = Counter::default();
        let mut cost = 0;
        for row in &self.rows[rows] {
            cost += counter.below(&self.g, &self.order[row.slots.clone()], &self.x);
            for group in self.groups[row.groups.clone()].iter().filter(|g| !g.before.is_empty()) {
                let kids = &self.kids[group.kids.clone()];
                let mut over = vec![0; kids.len() + 1];
                kids.iter()
                    .enumerate()
                    .for_each(|(i, &k)| over[i + 1] = over[i] + self.over[k as usize]);
                for &(a, b) in &group.before {
                    let at = |i: u32| kids.partition_point(|&k| self.left(k) < self.left(i));
                    let (a, b) = (at(a), at(b));
                    cost += (over[a.max(b)] - over[a.min(b) + 1]) as u64 + u64::from(a > b);
                }
            }
        }
        cost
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
        self.forget(c);
        self.comps[c].clusters.iter().for_each(|&c| self.open[c as usize] = true);
        let tree = self.search_tree(c, start);
        let step = 1.0 / tree.len() as f64;
        for (i, v) in unfold(&tree).into_iter().enumerate() {
            self.key[v as usize] = i as f64 * step;
        }
        let rows = self.comps[c].rows.clone();
        if !self.comps[c].clusters.is_empty() {
            // Once just to learn where the clusters want to be.
            rows.clone().for_each(|r| self.sort(r));
            self.rank_clusters(c);
        }
        rows.for_each(|r| self.sort(r));
    }

    /// Vertices of a component in depth-first order.
    fn search_tree(&mut self, c: usize, start: u32) -> Vec<Branch> {
        let verts = self.verts(c);
        let mut row = self.comps[c].rows.start;
        let mut row_of = Vec::with_capacity(verts.len());
        for v in verts.clone() {
            row += usize::from(v >= self.rows[row].verts.end);
            row_of.push(row as u32);
        }
        let mut seen = vec![false; verts.len()];
        let mut tree: Vec<Branch> = Vec::with_capacity(verts.len());
        let mut stack = vec![];
        for root in std::iter::once(start).chain(verts.start as u32..verts.end as u32) {
            stack.push((root, u32::MAX));
            while let Some((v, from)) = stack.pop() {
                let at = v as usize - verts.start;
                if std::mem::replace(&mut seen[at], true) {
                    continue;
                }
                let me = tree.len() as u32;
                tree.push(Branch { v, from, row: row_of[at] });
                // First what hangs from `v`, then the rest of its clusters, from the inside out.
                let clusters = self.around(v).map(|g| self.groups[g as usize].cluster);
                let clusters: Vec<u32> = clusters.filter(|&c| self.open[c as usize]).collect();
                for &cluster in clusters.iter().rev() {
                    self.open[cluster as usize] = false;
                    let rows = self.rows_of[cluster as usize];
                    for row in rows.0..=rows.1 {
                        let Some(g) = self.group_of(row as usize, cluster) else { continue };
                        let kids = self.kids[self.groups[g].kids.clone()].iter();
                        stack.extend(kids.map(|&k| (self.g.owner[self.lead(k) as usize], me)));
                    }
                }
                stack.extend(firsts(&self.flats, v).map(|w| (w, me)));
                for side in [UP, DOWN] {
                    let ends = self.g.ends(side, v).iter().rev();
                    stack.extend(ends.map(|e| (self.g.owner[e.to as usize], me)));
                }
            }
        }
        tree
    }

    /// Sorts every row by the mean position of neighbours: those on the row before count fully,
    /// those on the row after by `ahead`.
    fn sweep(&mut self, c: usize, down: bool, ahead: f64) {
        let comp = self.comps[c].rows.clone();
        self.work += self.size(comp.clone());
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
                self.key[v as usize] = sum / weight;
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

    /// Gives groups the mean key of the vertices inside that have one.
    fn pool(&mut self, row: usize) {
        for g in self.rows[row].groups.clone().skip(1).rev() {
            let (mut sum, mut mass) = (0.0, 0.0);
            for &i in &self.kids[self.groups[g].kids.clone()] {
                let key = self.key[i as usize];
                if !key.is_nan() {
                    let m = (i as usize).checked_sub(self.n).map_or(1.0, |g| self.groups[g].mass);
                    sum += key * m;
                    mass += m;
                }
            }
            self.key[self.n + g] = sum / mass;
            self.groups[g].mass = mass;
            let want = &mut self.want[self.groups[g].cluster as usize];
            *want = (want.0 + sum, want.1 + mass);
        }
    }

    /// Orders sibling clusters by the mean key they had since the last call.
    fn rank_clusters(&mut self, c: usize) {
        let mean = |c: u32| self.want[c as usize].0 / self.want[c as usize].1;
        let (mut keyed, still): (Vec<u32>, Vec<u32>) =
            self.comps[c].clusters.iter().partition(|&&c| self.want[c as usize].1 > 0.0);
        keyed.sort_by(|&a, &b| mean(a).total_cmp(&mean(b)));
        keyed.extend(still);
        keyed.iter().enumerate().for_each(|(i, &c)| self.place[c as usize] = i as u32);
        self.comps[c].clusters = keyed;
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
            let keyed = |k: &u32| !self.key[*k as usize].is_nan();
            let pack = |(i, &k): (usize, &u32)| {
                ((self.key[k as usize] * u32::MAX as f64) as u64) << 32 | i as u64
            };
            sorted.extend(kids.iter().enumerate().filter(|k| keyed(k.1)).map(pack));
            // Mostly sorted already, which the stable sort takes advantage of.
            sorted.sort();
            old.clear();
            old.extend_from_slice(kids);
            let places = kids.iter_mut().filter(|k| keyed(k));
            places.zip(&sorted).for_each(|(k, &s)| *k = old[s as u32 as usize]);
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
        self.span.resize(self.span.len().max(verts.len() + groups.len()), [0..0, 0..0]);
        let item = self.rows[row].items(self.n);
        for &s in &self.order[self.rows[row].slots.clone()] {
            let v = self.g.owner[s as usize] as usize;
            for side in [UP, DOWN] {
                let near = &mut self.near[side];
                let span = &mut self.span[item(v as u32)][side];
                if s == self.g.slot[v] {
                    span.start = near.len() as u32;
                }
                let ends = self.g.slot_ends(side, s).iter();
                near.extend(ends.map(|e| (self.x[e.to as usize], i64::from(e.count))));
                span.end = near.len() as u32;
            }
        }
        self.work += (self.near[UP].len() + self.near[DOWN].len()) as u64;
        let start = self.rows[row].slots.start;
        for g in groups.clone().skip(1) {
            let slots = &self.order[self.groups[g].range(start, &self.x)];
            let owner = |s: u32| item(self.g.owner[s as usize]);
            let (first, last) = (owner(slots[0]), owner(slots[slots.len() - 1]));
            self.span[item((self.n + g) as u32)] =
                [UP, DOWN].map(|s| self.span[first][s].start..self.span[last][s].end);
        }
        let gain = groups.map(|g| self.sift_group(row, g, slack)).sum();
        if gain > 0 {
            self.flatten(row);
        }
        gain
    }

    fn sift_group(&mut self, row: usize, g: usize, slack: i64) -> u64 {
        let start = self.rows[row].slots.start;
        let local = self.rows[row].items(self.n);
        let group = &self.groups[g];
        let kids = &mut self.kids[group.kids.clone()];
        // Clusters keep their order.
        let stuck = |a: u32, b: u32| group.has_groups && a.min(b) as usize >= self.n;
        let mut flats: Vec<(u32, u32)> =
            group.before.iter().flat_map(|&(a, b)| [(a, b), (b, a)]).collect();
        flats.sort_unstable();
        if !flats.is_empty() {
            kids.iter().enumerate().for_each(|(i, &k)| self.index[k as usize] = i as u32);
        }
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
                let span = &self.span[local(item)][side];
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
                    let span = &self.span[local(other)][side];
                    let ends = self.near[side][span.start as usize..span.end as usize].iter();
                    work += span.len() as u64;
                    let steps = &steps[side];
                    ends.map(|e| e.1 * steps[steps.partition_point(|s| s.0 <= e.0) - 1].1)
                        .sum::<i64>()
                };
                side(UP) + side(DOWN)
            };
            degree += firsts(&flats, item).map(|_| 1).sum::<i64>();
            if degree == 0 {
                at += 1;
                continue;
            }
            // The same for flat edges, if `other` is at `i`.
            let pass_flat = |other: u32, i: usize| {
                let right = |k: u32| if self.index[k as usize] as usize > i { -1 } else { 1 };
                let mine = firsts(&flats, item).map(|k| {
                    if k != other {
                        right(k) * self.over[other as usize]
                    } else if group.before.binary_search(&(item, other)).is_ok() {
                        1
                    } else {
                        -1
                    }
                });
                let others = firsts(&flats, other).filter(|&k| k != item);
                mine.sum::<i64>() - others.map(|k| right(k) * self.over[item as usize]).sum::<i64>()
            };
            let (mut best, mut to) = (0, at);
            for right in [true, false] {
                let mut sum = 0;
                let mut i = at;
                while if right { i + 1 < kids.len() } else { i > 0 } {
                    i = if right { i + 1 } else { i - 1 };
                    if sum - best > slack * degree || stuck(item, kids[i]) {
                        break;
                    }
                    let change =
                        pass(kids[i]) + if flats.is_empty() { 0 } else { pass_flat(kids[i], i) };
                    sum += if right { change } else { -change };
                    if sum < best {
                        (best, to) = (sum, i);
                    }
                }
            }
            self.work += work;
            shift(kids, at, to);
            if !flats.is_empty() {
                let moved = kids.iter().enumerate().skip(at.min(to)).take(at.abs_diff(to) + 1);
                moved.for_each(|(i, &k)| self.index[k as usize] = i as u32);
            }
            at += usize::from(to <= at);
            if best < 0 {
                gain -= best;
                firsts(&flats, item).for_each(|k| self.dirty[k as usize] = true);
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
        types::{ClusterIn, EdgeIn, Port},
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

    fn ordered(nodes: usize, edges: &[(usize, usize)], rank: &[i64]) -> Layers {
        let edge = |&(tail, head)| EdgeIn {
            tail,
            head,
            weight: 1,
            minlen: 1,
            constraint: true,
            tail_port: Port::default(),
            head_port: Port::default(),
            label: None,
        };
        let input = Input {
            nodes: vec![(54.0, 36.0); nodes],
            cluster_of: vec![None; nodes],
            edges: edges.iter().map(edge).collect(),
            ..Default::default()
        };
        let mut l = layers::build(&input, rank);
        order(&input, &mut l);
        l
    }

    #[test]
    fn flat_edges() {
        // Left to right if nothing speaks against it.
        let l = ordered(5, &[(4, 3), (3, 2), (2, 1), (1, 0)], &[0; 5]);
        assert_eq!(l.ranks, [[4, 3, 2, 1, 0]]);
        // 0 and 1 point at 2, which goes between them rather than behind the edge into 1.
        let l = ordered(5, &[(3, 0), (4, 1), (0, 2), (1, 2)], &[1, 1, 1, 0, 0]);
        assert_eq!(l.ranks[1][1], 2);
    }

    #[test]
    fn trees_do_not_cross() {
        let mut seed = 7;
        let (mut edges, mut rank) = (vec![], vec![0; 300]);
        for head in 1..300 {
            let tail = random(&mut seed, head);
            rank[head] = rank[tail] + 1;
            edges.push((tail, head));
        }
        let l = ordered(300, &edges, &rank);
        assert_eq!(crossings(&l), 0);
    }
}
