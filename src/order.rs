//! Orders each layer to reduce edge crossings.
//!
//! Every connected component is ordered on its own. A layer of a component is a tree of items:
//! vertices, and one group per cluster holding that cluster's items, so clusters are contiguous by
//! construction. Sweeps sort items by the mean position of their neighbours on the layer before.
use crate::types::{Input, Layers};
use std::{cmp::Reverse, collections::BinaryHeap, ops::Range};

const NONE: u32 = u32::MAX;

/// Edge crossings, counting every input edge once. Ports count: edges that leave one node in the
/// wrong order cross.
pub fn crossings(layers: &Layers) -> u64 {
    let g = Graph::new(layers);
    let mut x = vec![0; layers.verts.len()];
    layers.ranks.iter().for_each(|r| g.number(r, &mut x));
    let mut count = Counter::default();
    layers.ranks.iter().map(|r| count.below(&g, r, &x)).sum()
}

/// Permutes `layers.ranks`. Clusters stay contiguous, and sibling clusters keep one
/// left-to-right order on every rank they share.
pub fn order(input: &Input, layers: &mut Layers) {
    let g = Graph::new(layers);
    let mut s = State::new(input, layers);
    layers.ranks.iter_mut().for_each(Vec::clear);
    for c in 0..s.comps.len() {
        s.solve(&g, s.comps[c].clone());
        for row in s.comps[c].clone() {
            let row = &s.rows[row];
            layers.ranks[row.rank as usize].extend(&s.order[row.verts.clone()]);
        }
    }
}

#[derive(Clone, Copy)]
struct End {
    to: u32,
    /// Port of `to`, and of the vertex this list belongs to, numbered left to right.
    pin: u32,
    own: u32,
    count: u32,
}

/// Neighbours in flat arrays, by side.
struct Graph {
    start: [Vec<u32>; 2],
    ends: [Vec<End>; 2],
    /// Positions a vertex takes up: its largest number of distinct ports on a side.
    pins: Vec<u32>,
}

const UP: usize = 0;
const DOWN: usize = 1;

impl Graph {
    fn new(layers: &Layers) -> Graph {
        let n = layers.verts.len();
        let mut g = Graph {
            start: [vec![0; n + 1], vec![0; n + 1]],
            ends: [vec![], vec![]],
            pins: vec![1; n],
        };
        // Port numbers, first for lower ends then for upper ends.
        let mut pin = [vec![0; layers.links.len()], vec![0; layers.links.len()]];
        for side in [UP, DOWN] {
            let end = |l: u32| {
                let l = &layers.links[l as usize];
                if side == UP { (l.lower, l.dl) } else { (l.upper, l.du) }
            };
            let start = &mut g.start[side];
            for l in 0..layers.links.len() as u32 {
                start[end(l).0 as usize + 1] += 1;
            }
            for v in 0..n {
                start[v + 1] += start[v];
            }
            let mut fill = start.clone();
            let mut by_vertex = vec![0; layers.links.len()];
            for l in 0..layers.links.len() as u32 {
                let at = &mut fill[end(l).0 as usize];
                by_vertex[*at as usize] = l;
                *at += 1;
            }
            for v in 0..n {
                let links = &mut by_vertex[start[v] as usize..start[v + 1] as usize];
                links.sort_by(|&a, &b| end(a).1.total_cmp(&end(b).1));
                for i in 1..links.len() {
                    let step = u32::from(end(links[i - 1]).1 < end(links[i]).1);
                    pin[side][links[i] as usize] = pin[side][links[i - 1] as usize] + step;
                }
                if let Some(&l) = links.last() {
                    g.pins[v] = g.pins[v].max(pin[side][l as usize] + 1);
                }
            }
            g.ends[side] =
                by_vertex.iter().map(|&l| End { to: l, pin: 0, own: 0, count: 0 }).collect();
        }
        for side in [UP, DOWN] {
            for e in &mut g.ends[side] {
                let i = e.to as usize;
                let l = &layers.links[i];
                let to = if side == UP { l.upper } else { l.lower };
                *e = End { to, pin: pin[1 - side][i], own: pin[side][i], count: l.count };
            }
        }
        g
    }

    fn ends(&self, side: usize, v: u32) -> &[End] {
        let s = &self.start[side];
        &self.ends[side][s[v as usize] as usize..s[v as usize + 1] as usize]
    }

    /// Writes the positions of a layer's vertices.
    fn number(&self, verts: &[u32], x: &mut [u32]) {
        let mut at = 0;
        for &v in verts {
            x[v as usize] = at;
            at += self.pins[v as usize];
        }
    }
}

/// Counts crossings with a Fenwick tree (Barth, Mutzel & Jünger).
#[derive(Default)]
struct Counter {
    tree: Vec<u64>,
    ends: Vec<(u32, u32, u32)>,
}

impl Counter {
    /// Crossings between a layer and the one below it.
    fn below(&mut self, g: &Graph, verts: &[u32], x: &[u32]) -> u64 {
        self.ends.clear();
        let mut width = 0;
        for &v in verts {
            let first = self.ends.len();
            self.ends
                .extend(g.ends(DOWN, v).iter().map(|e| (e.own, x[e.to as usize] + e.pin, e.count)));
            self.ends[first..].sort_unstable();
            width = self.ends[first..].iter().fold(width, |w, e| w.max(e.1 as usize + 1));
        }
        self.tree.clear();
        self.tree.resize(width + 1, 0);
        let (mut total, mut crossings) = (0, 0);
        for &(_, at, count) in &self.ends {
            let mut left = 0;
            let mut i = at as usize + 1;
            while i > 0 {
                left += self.tree[i];
                i &= i - 1;
            }
            crossings += u64::from(count) * (total - left);
            total += u64::from(count);
            let mut i = at as usize + 1;
            while i <= width {
                self.tree[i] += u64::from(count);
                i += i.isolate_lowest_one();
            }
        }
        crossings
    }
}

/// One layer of one component.
struct Row {
    rank: u32,
    /// Range in `State::order`.
    verts: Range<usize>,
    /// Parents before children; the first is the root.
    groups: Range<usize>,
}

/// The part of a cluster on one layer, or a whole row.
struct Group {
    cluster: u32,
    kids: Range<usize>,
    /// Kids that should be left of other kids because of flat edges.
    before: Vec<(u32, u32)>,
    has_groups: bool,
}

struct State {
    /// Rows of each component, top to bottom.
    comps: Vec<Range<usize>>,
    rows: Vec<Row>,
    groups: Vec<Group>,
    /// Items: a vertex `v`, or group `i` as `n + i`.
    kids: Vec<u32>,
    /// Vertices of each row, left to right, and their positions.
    order: Vec<u32>,
    x: Vec<u32>,
    /// Sort key of each item; NaN to stay in place.
    key: Vec<f64>,
    clusters: Siblings,
}

/// Left-to-right order of the clusters inside each parent, rebuilt by every sweep: the first
/// shared layer decides. Linked lists with increasing labels.
#[derive(Default)]
struct Siblings {
    parent: Vec<u32>,
    /// Per cluster, then per list head: one for each parent and one for the root.
    next: Vec<u32>,
    label: Vec<f64>,
    sweep: Vec<u32>,
    now: u32,
}

impl Siblings {
    fn new(input: &Input) -> Siblings {
        let k = input.clusters.len();
        Siblings {
            parent: input
                .clusters
                .iter()
                .map(|c| c.parent.map_or(k as u32, |p| p as u32))
                .collect(),
            next: vec![NONE; 2 * k + 1],
            label: vec![0.0; 2 * k + 1],
            sweep: vec![0; 2 * k + 1],
            now: 0,
        }
    }

    fn placed(&self, c: u32) -> bool {
        self.sweep[c as usize] == self.now
    }

    /// Puts `c` right after its sibling `left`, or first.
    fn insert(&mut self, c: u32, left: Option<u32>) {
        let head = self.parent.len() as u32 + self.parent[c as usize];
        if !self.placed(head) {
            self.sweep[head as usize] = self.now;
            self.next[head as usize] = NONE;
        }
        let left = left.unwrap_or(head) as usize;
        let right = std::mem::replace(&mut self.next[left], c);
        self.next[c as usize] = right;
        self.sweep[c as usize] = self.now;
        let (lo, hi) =
            (self.label[left], if right == NONE { 1.0 } else { self.label[right as usize] });
        let mid = (lo + hi) / 2.0;
        self.label[c as usize] = mid;
        if mid <= lo || mid >= hi {
            let list = || {
                std::iter::successors(Some(head), |&c| {
                    Some(self.next[c as usize]).filter(|&c| c != NONE)
                })
            };
            let list: Vec<u32> = list().collect();
            for (i, &c) in list.iter().enumerate() {
                self.label[c as usize] = i as f64 / list.len() as f64;
            }
        }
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

impl State {
    fn new(input: &Input, layers: &Layers) -> State {
        let (n, k) = (layers.verts.len(), input.clusters.len());
        let verts = &layers.verts;

        // Components of vertices and clusters.
        let mut set: Vec<u32> = (0..(n + k) as u32).collect();
        fn find(set: &mut [u32], mut a: u32) -> u32 {
            while set[a as usize] != a {
                set[a as usize] = set[set[a as usize] as usize];
                a = set[a as usize];
            }
            a
        }
        let mut join = |a: u32, b: u32| {
            let (a, b) = (find(&mut set, a), find(&mut set, b));
            set[a.max(b) as usize] = a.min(b);
        };
        let flat =
            |p: &&Vec<u32>| p.len() == 2 && verts[p[0] as usize].rank == verts[p[1] as usize].rank;
        layers.links.iter().for_each(|l| join(l.upper, l.lower));
        layers.paths.iter().filter(flat).for_each(|p| join(p[0], p[1]));
        for (v, vert) in verts.iter().enumerate() {
            if let Some(c) = vert.cluster {
                join(v as u32, n as u32 + c);
            }
        }
        for (c, cluster) in input.clusters.iter().enumerate() {
            if let Some(p) = cluster.parent {
                join((n + c) as u32, (n + p) as u32);
            }
        }

        // Layers spanned by each component and cluster.
        let mut span = vec![(NONE, 0); n + k];
        let mut grow =
            |i: usize, (lo, hi): (u32, u32)| span[i] = (span[i].0.min(lo), span[i].1.max(hi));
        for (v, vert) in verts.iter().enumerate() {
            grow(find(&mut set, v as u32) as usize, (vert.rank, vert.rank));
        }
        let mut cluster_span = vec![(NONE, 0); k];
        let mut widen = |c: usize, (lo, hi): (u32, u32)| {
            let s: &mut (u32, u32) = &mut cluster_span[c];
            *s = (s.0.min(lo), s.1.max(hi));
            *s
        };
        for vert in verts {
            if let Some(c) = vert.cluster {
                widen(c as usize, (vert.rank, vert.rank));
            }
        }
        for c in (0..k).rev() {
            let own = widen(c, (NONE, 0));
            if let Some(p) = input.clusters[c].parent {
                widen(p, own);
            }
        }

        let mut s = State {
            comps: vec![],
            rows: vec![],
            groups: vec![],
            kids: vec![],
            order: vec![0; n],
            x: vec![0; n],
            key: vec![],
            clusters: Siblings::new(input),
        };
        // First row of each component, less its first rank.
        let mut base = vec![0; n];
        for v in 0..n {
            if set[v] == v as u32 {
                let (lo, hi) = span[v];
                base[v] = s.rows.len();
                s.comps.push(s.rows.len()..s.rows.len() + (hi - lo) as usize + 1);
                s.rows.extend((lo..=hi).map(|rank| Row { rank, verts: 0..0, groups: 0..0 }));
            }
        }
        let mut row_of = |i: usize, rank: u32| {
            let root = find(&mut set, i as u32) as usize;
            base[root] + (rank - span[root].0) as usize
        };

        // Groups by row, parents first; `at[c]` is the group of cluster `c` on its first layer.
        let mut groups: Vec<(usize, u32)> = (0..s.rows.len()).map(|r| (r, 0)).collect();
        for (c, &(lo, hi)) in cluster_span.iter().enumerate() {
            groups.extend((lo..=hi).map(|rank| (row_of(n + c, rank), c as u32 + 1)));
        }
        groups.sort_unstable();
        let mut place: Vec<Vec<u32>> = vec![vec![]; k];
        let mut parent = vec![NONE; n + groups.len()];
        for (i, &(row, c)) in groups.iter().enumerate() {
            let row = &mut s.rows[row];
            if c == 0 {
                row.groups = i..i;
            } else {
                let c = c as usize - 1;
                place[c].push(i as u32);
                parent[n + i] = match input.clusters[c].parent {
                    Some(p) => place[p][(row.rank - cluster_span[p].0) as usize],
                    None => row.groups.start as u32,
                };
            }
            row.groups.end = i + 1;
        }
        let mut sizes = vec![0; groups.len()];
        for (v, vert) in verts.iter().enumerate() {
            let row = &mut s.rows[row_of(v, vert.rank)];
            row.verts.end += 1;
            parent[v] = match vert.cluster {
                Some(c) => place[c as usize][(vert.rank - cluster_span[c as usize].0) as usize],
                None => row.groups.start as u32,
            };
        }
        for &p in parent.iter().filter(|&&p| p != NONE) {
            sizes[p as usize] += 1;
        }
        let mut at = 0;
        for row in &mut s.rows {
            row.verts = at..at + row.verts.end;
            at = row.verts.end;
        }
        let mut at = 0;
        for (&(_, c), size) in groups.iter().zip(sizes) {
            s.groups.push(Group {
                cluster: c.wrapping_sub(1),
                kids: at..at,
                before: vec![],
                has_groups: false,
            });
            at += size;
        }
        s.kids = vec![0; at];
        for (i, &p) in parent.iter().enumerate().filter(|(_, p)| **p != NONE) {
            let group = &mut s.groups[p as usize];
            s.kids[group.kids.end] = i as u32;
            group.kids.end += 1;
            group.has_groups |= i >= n;
        }
        let lift = |p: &Vec<u32>| {
            // Lift both ends until they share a group; parents have smaller numbers.
            let (mut a, mut b) = (p[0], p[1]);
            while parent[a as usize] != parent[b as usize] {
                let deeper = if parent[a as usize] > parent[b as usize] { &mut a } else { &mut b };
                *deeper = n as u32 + parent[*deeper as usize];
            }
            (a, b)
        };
        let mut flats: Vec<(u32, u32)> = layers.paths.iter().filter(flat).map(lift).collect();
        flats.sort_unstable();
        flats.dedup();
        drop_cycles(&mut flats, parent.len());
        for (a, b) in flats {
            s.groups[parent[a as usize] as usize].before.push((a, b));
        }
        s.key = vec![f64::NAN; n + s.groups.len()];
        s
    }

    /// Finds a good order for the rows of one component.
    fn solve(&mut self, g: &Graph, comp: Range<usize>) {
        self.visit(g, comp.clone());
        let kids = self.groups[self.rows[comp.start].groups.start].kids.start
            ..self.groups[self.rows[comp.end - 1].groups.end - 1].kids.end;
        let mut count = Counter::default();
        let mut best = (u64::MAX, vec![]);
        for sweep in 0..24 {
            let total = comp
                .clone()
                .map(|r| count.below(g, &self.order[self.rows[r].verts.clone()], &self.x))
                .sum();
            if total < best.0 {
                best = (total, self.kids[kids.clone()].to_vec());
            }
            if total == 0 {
                break;
            }
            self.clusters.now += 1;
            if sweep % 2 == 0 {
                comp.clone().for_each(|r| self.sort(g, r, UP));
            } else {
                comp.clone().rev().for_each(|r| self.sort(g, r, DOWN));
            }
        }
        self.kids[kids].copy_from_slice(&best.1);
        comp.for_each(|r| self.flatten(g, r));
    }

    /// First order: by depth-first search from the top.
    fn visit(&mut self, g: &Graph, comp: Range<usize>) {
        let n = self.x.len();
        let mut next = 0.0;
        let mut stack = vec![];
        for row in comp.clone() {
            for i in self.rows[row].groups.clone().flat_map(|g| self.groups[g].kids.clone()) {
                stack.push(self.kids[i]);
                while let Some(v) = stack.pop() {
                    if v as usize >= n || !self.key[v as usize].is_nan() {
                        continue;
                    }
                    self.key[v as usize] = next;
                    next += 1.0;
                    for side in [UP, DOWN] {
                        stack.extend(g.ends(side, v).iter().rev().map(|e| e.to));
                    }
                }
            }
        }
        self.clusters.now += 1;
        for row in comp {
            self.arrange(row);
            self.flatten(g, row);
        }
    }

    /// Sorts a row by the mean position of neighbours on one side.
    fn sort(&mut self, g: &Graph, row: usize, side: usize) {
        for &v in &self.order[self.rows[row].verts.clone()] {
            let (mut sum, mut count) = (0.0, 0.0);
            for e in g.ends(side, v) {
                let c = f64::from(e.count.max(1));
                sum += c * f64::from(self.x[e.to as usize] + e.pin);
                count += c;
            }
            self.key[v as usize] = sum / count;
        }
        self.arrange(row);
        self.flatten(g, row);
    }

    /// Sorts the items of a row by `key`, as far as clusters and flat edges allow.
    fn arrange(&mut self, row: usize) {
        let n = self.x.len();
        for g in self.rows[row].groups.clone().rev() {
            let group = &self.groups[g];
            let kids = &mut self.kids[group.kids.clone()];
            // Keyless items keep their places.
            let mut keyed: Vec<(f64, u32)> =
                kids.iter().map(|&i| (self.key[i as usize], i)).collect();
            keyed.retain(|k| !k.0.is_nan());
            self.key[n + g] = keyed.iter().map(|k| k.0).sum::<f64>() / keyed.len() as f64;
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut sorted = keyed.iter();
            for kid in kids.iter_mut().filter(|i| !self.key[**i as usize].is_nan()) {
                *kid = sorted.next().unwrap().1;
            }
        }
        for g in self.rows[row].groups.clone() {
            if self.groups[g].has_groups || !self.groups[g].before.is_empty() {
                self.constrain(g);
            }
        }
    }

    /// Moves items as little as possible to put flat edges left to right and clusters in the
    /// order of the layers before.
    fn constrain(&mut self, g: usize) {
        let n = self.x.len();
        let group = &self.groups[g];
        let kids = &mut self.kids[group.kids.clone()];
        for (i, &kid) in kids.iter().enumerate() {
            self.key[kid as usize] = i as f64;
        }
        let place = |i: u32, key: &[f64]| key[i as usize] as u32;
        let cluster = |i: u32| self.groups[i as usize - n].cluster;
        let mut fixed: Vec<u32> = kids
            .iter()
            .copied()
            .filter(|&i| i as usize >= n && self.clusters.placed(cluster(i)))
            .collect();
        fixed.sort_by(|&a, &b| {
            let label = |i| self.clusters.label[cluster(i) as usize];
            label(a).total_cmp(&label(b))
        });
        let mut before: Vec<(u32, u32)> = fixed.windows(2).map(|w| (w[0], w[1])).collect();
        let chain: Vec<u32> = fixed.iter().map(|&i| place(i, &self.key)).collect();
        before.extend(&group.before);
        for b in &mut before {
            *b = (place(b.0, &self.key), place(b.1, &self.key));
        }
        if before.iter().any(|b| b.0 > b.1) {
            before.sort_unstable();
            before.dedup();
            // A valid order of the constrained items, leftmost first. Where flat edges contradict the
            // clusters, the clusters win.
            let mut waits = vec![0u32; kids.len()];
            before.iter().for_each(|b| waits[b.1 as usize] += 1);
            let mut held: Vec<u32> = before.iter().flat_map(|b| [b.0, b.1]).collect();
            held.sort_unstable();
            held.dedup();
            let mut done = vec![false; kids.len()];
            let mut ready: BinaryHeap<Reverse<u32>> =
                held.iter().filter(|&&i| waits[i as usize] == 0).map(|&i| Reverse(i)).collect();
            let mut rest = chain.iter();
            // Pools of items sharing a place: sum of places, items.
            let mut pools: Vec<(f64, f64)> = vec![];
            let mut valid = vec![];
            while valid.len() < held.len() {
                let Reverse(i) = ready.pop().unwrap_or_else(|| Reverse(*rest.next().unwrap()));
                if std::mem::replace(&mut done[i as usize], true) {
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
            let mut valid = valid.into_iter();
            let mut placed: Vec<(f64, u32)> = vec![];
            for (sum, count) in pools {
                placed.extend(
                    valid.by_ref().take(count as usize).map(|i| (sum / count, kids[i as usize])),
                );
            }
            placed.extend((0..kids.len()).filter(|&i| !done[i]).map(|i| (i as f64, kids[i])));
            placed.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (kid, p) in kids.iter_mut().zip(placed) {
                *kid = p.1;
            }
        }
        let mut left = None;
        for &i in kids.iter().filter(|&&i| i as usize >= n) {
            let c = self.groups[i as usize - n].cluster;
            if !self.clusters.placed(c) {
                self.clusters.insert(c, left);
            }
            left = Some(c);
        }
    }

    /// Lists the vertices of a row from its item tree and numbers them.
    fn flatten(&mut self, g: &Graph, row: usize) {
        let n = self.x.len();
        let row = &self.rows[row];
        let mut at = row.verts.start;
        let mut stack = vec![self.groups[row.groups.start].kids.clone()];
        while let Some(top) = stack.last_mut() {
            let Some(i) = top.next() else {
                stack.pop();
                continue;
            };
            let item = self.kids[i];
            if (item as usize) < n {
                self.order[at] = item;
                at += 1;
            } else {
                stack.push(self.groups[item as usize - n].kids.clone());
            }
        }
        g.number(&self.order[row.verts.clone()], &mut self.x);
    }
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
        for seed in 0..3000 {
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
