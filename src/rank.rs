//! Assigns each node an integer rank.
//!
//! One `simplex::solve` problem: edges want to be short, and each cluster has a top and a bottom
//! variable around its members that want to be close.
use crate::simplex::{Arc, HARD, find, solve};
use crate::types::{Input, RankKind};
use std::collections::BTreeSet;

/// Pull between the top and bottom rank of a cluster, against edge weights.
const CLUSTER_WEIGHT: i64 = 8;

/// Rank of each node; the smallest is 0. Edges may point up (reversed cycles) or be flat.
pub fn assign(input: &Input) -> Vec<i64> {
    let n = input.nodes.len();
    let count = n + 2 + 2 * input.clusters.len();
    let (var, edges, arcs) = constraints(input);
    let turned = |place: &[usize]| {
        let mut arcs = arcs.clone();
        let mut any = false;
        for a in arcs[..edges].iter_mut().filter(|a| place[a.u as usize] > place[a.v as usize]) {
            (a.u, a.v) = (a.v, a.u);
            any = true;
        }
        let level = levels(count, &arcs);
        let length = |a: &Arc| a.over as i128 * (level[a.v as usize] - level[a.u as usize]) as i128;
        (arcs.iter().map(length).sum::<i128>(), any, arcs)
    };
    // Depth-first order keeps the first node of a cycle on top, as readers expect, but can stretch
    // a tangled graph to many times the height it needs.
    let place = depth_first(n + 2, &arcs[..edges]);
    let mut best = turned(&place);
    if best.1 {
        // Only edges on a cycle may turn: the component of a node comes before its greedy place.
        let part = components(&place, &arcs[..edges]);
        let place = greedy(n + 2, &arcs[..edges]);
        let place: Vec<_> = part.iter().zip(&place).map(|(c, p)| c * (n + 2) + p).collect();
        let other = turned(&place);
        if other.0 * 4 < best.0 * 3 {
            best = other;
        }
    }
    let arcs = nearby(count, &best.2);
    let mut x = solve(count, &arcs);
    balance(&mut x, &var[..n], &arcs);
    (0..n).map(|v| x[var[v]]).collect()
}

/// The variable of each node, the number of edges that count, and all terms of the problem, those
/// edges first. Variables are the nodes (one speaks for all that share a rank), the top and
/// bottom rank, then a pair for each cluster.
fn constraints(input: &Input) -> (Vec<usize>, usize, Vec<Arc>) {
    use RankKind::*;
    let n = input.nodes.len();
    let (top, bottom) = (n, n + 1);
    let mut set: Vec<usize> = (0..n + 2).collect();
    let has = |k: RankKind| input.rank_sets.iter().any(|s| s.0 == k && !s.1.is_empty());
    for (kinds, end) in
        [([Same, Same], None), ([Min, Source], Some(top)), ([Max, Sink], Some(bottom))]
    {
        for (_, nodes) in input.rank_sets.iter().filter(|s| kinds.contains(&s.0)) {
            let Some(to) = end.or(nodes.first().copied()) else { continue };
            for &v in nodes {
                let (a, b) = (find(&mut set, v), find(&mut set, to));
                // A node at both ends stays at the top.
                if end != Some(bottom) || a != find(&mut set, top) {
                    set[a] = b;
                }
            }
        }
    }
    let var: Vec<usize> = (0..n + 2).map(|v| find(&mut set, v)).collect();
    let (top, bottom) = (var[top], var[bottom]);

    // Real weights outrank the unit pulls below, which only settle what the edges leave open.
    let scale = 2 * (n + input.clusters.len()) as i64 + 2;
    let mut arcs = Vec::new();
    for e in input.edges.iter().filter(|e| e.constraint) {
        let (mut u, mut v) = (var[e.tail], var[e.head]);
        if v == top || u == bottom {
            (u, v) = (v, u);
        }
        if u != v {
            let over = e.weight.clamp(0, 1 << 20) * scale;
            arcs.push(Arc { u: u as u32, v: v as u32, len: e.minlen.max(0), over, under: HARD });
        }
    }
    let edges = arcs.len();

    let mut keep = |u: usize, v: usize, len: i64, over: i64| {
        arcs.push(Arc { u: u as u32, v: v as u32, len, over, under: HARD });
    };
    let (above, below) = (i64::from(has(Source)), i64::from(has(Sink)));
    let (high, low) = (has(Min) || has(Source), has(Max) || has(Sink));
    if high || low {
        for v in (0..n).filter(|&v| var[v] == v && v != top && v != bottom) {
            keep(top, v, above, 1);
            if low {
                keep(v, bottom, below, 0);
            }
        }
        keep(top, bottom, above.max(below), 1);
    }
    let border = |c: usize| (n + 2 + 2 * c, n + 3 + 2 * c);
    for (v, c) in input.cluster_of.iter().enumerate() {
        if let Some(c) = *c {
            keep(border(c).0, var[v], 0, 1);
            keep(var[v], border(c).1, 0, 0);
        }
    }
    for (c, cluster) in input.clusters.iter().enumerate() {
        keep(border(c).0, border(c).1, 0, CLUSTER_WEIGHT * scale);
        if let Some(p) = cluster.parent {
            keep(border(p).0, border(c).0, 0, 1);
            keep(border(c).1, border(p).1, 0, 0);
        }
    }
    (var, edges, arcs)
}

/// Arcs leaving each node.
fn leaving(n: usize, arcs: &[Arc]) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); n];
    for (i, a) in arcs.iter().enumerate() {
        out[a.u as usize].push(i as u32);
    }
    out
}

/// Arcs at each node.
fn touching(n: usize, arcs: &[Arc]) -> Vec<Vec<u32>> {
    let mut all = leaving(n, arcs);
    arcs.iter().enumerate().for_each(|(i, a)| all[a.v as usize].push(i as u32));
    all
}

/// Places in an order where only arcs that close a cycle in a depth-first walk lead back.
fn depth_first(n: usize, arcs: &[Arc]) -> Vec<usize> {
    let out = leaving(n, arcs);
    let mut next = vec![0; n];
    let mut place = vec![0; n];
    let mut last = n;
    let mut stack = Vec::new();
    for root in 0..n {
        if next[root] == 0 {
            stack.push(root);
        }
        while let Some(&u) = stack.last() {
            next[u] += 1;
            match out[u].get(next[u] - 1) {
                Some(&i) if next[arcs[i as usize].v as usize] == 0 => {
                    stack.push(arcs[i as usize].v as usize);
                }
                Some(_) => (),
                None => {
                    last -= 1;
                    place[u] = last;
                    stack.pop();
                }
            }
        }
    }
    place
}

/// Numbers the strongly connected component of each node so that arcs between components lead to
/// higher numbers (Kosaraju). `place` is the depth-first order.
fn components(place: &[usize], arcs: &[Arc]) -> Vec<usize> {
    let n = place.len();
    let back: Vec<Arc> = arcs.iter().map(|a| Arc { u: a.v, v: a.u, ..*a }).collect();
    let into = leaving(n, &back);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_unstable_by_key(|&v| place[v]);
    let mut part = vec![usize::MAX; n];
    let mut stack = Vec::new();
    for (number, &root) in order.iter().enumerate() {
        stack.push(root);
        while let Some(v) = stack.pop() {
            if part[v] == usize::MAX {
                part[v] = number;
                stack.extend(into[v].iter().map(|&i| back[i as usize].v as usize));
            }
        }
    }
    part
}

/// Places in an order with little weight leading back (Eades, Lin and Smyth): sources go first,
/// sinks last, and when neither is left, the node with the most weight out over weight in.
fn greedy(n: usize, arcs: &[Arc]) -> Vec<usize> {
    let touching = touching(n, arcs);
    // Weight in and out from nodes without a place.
    let mut sums = vec![(0, 0); n];
    for a in arcs {
        sums[a.v as usize].0 += a.over;
        sums[a.u as usize].1 += a.over;
    }
    let is_end = |s: (i64, i64)| s.0 == 0 || s.1 == 0;
    let mut ends: Vec<usize> = (0..n).rev().filter(|&v| is_end(sums[v])).collect();
    let mut rest: BTreeSet<_> = (0..n).map(|v| (sums[v].0 - sums[v].1, v)).collect();
    let mut place = vec![usize::MAX; n];
    let (mut first, mut last) = (0, n);
    while let Some(v) = ends.pop().or_else(|| rest.first().map(|r| r.1)) {
        if place[v] != usize::MAX {
            continue;
        }
        rest.remove(&(sums[v].0 - sums[v].1, v));
        if sums[v].1 == 0 {
            last -= 1;
            place[v] = last;
        } else {
            place[v] = first;
            first += 1;
        }
        for &i in &touching[v] {
            let a = &arcs[i as usize];
            let w = (a.u ^ a.v) as usize ^ v;
            if place[w] != usize::MAX {
                continue;
            }
            rest.remove(&(sums[w].0 - sums[w].1, w));
            if a.v as usize == w {
                sums[w].0 -= a.over;
            } else {
                sums[w].1 -= a.over;
            }
            rest.insert((sums[w].0 - sums[w].1, w));
            if is_end(sums[w]) {
                ends.push(w);
            }
        }
    }
    place
}

/// Longest path from a source to each variable.
fn levels(n: usize, arcs: &[Arc]) -> Vec<i64> {
    let out = leaving(n, arcs);
    let mut waiting = vec![0u32; n];
    arcs.iter().for_each(|a| waiting[a.v as usize] += 1);
    let mut ready: Vec<usize> = (0..n).filter(|&v| waiting[v] == 0).collect();
    let mut level = vec![0; n];
    while let Some(u) = ready.pop() {
        for &i in &out[u] {
            let a = &arcs[i as usize];
            let v = a.v as usize;
            level[v] = level[v].max(level[u] + a.len);
            waiting[v] -= 1;
            if waiting[v] == 0 {
                ready.push(v);
            }
        }
    }
    level
}

/// The arcs as a depth-first walk along them in either direction completes them, so that those
/// close in the graph are close in the list. `solve` is fastest on such lists.
fn nearby(n: usize, arcs: &[Arc]) -> Vec<Arc> {
    let touching = touching(n, arcs);
    let mut list = Vec::with_capacity(arcs.len());
    let mut seen = vec![false; n];
    let mut stack: Vec<usize> = (0..n).rev().collect();
    while let Some(u) = stack.pop() {
        if std::mem::replace(&mut seen[u], true) {
            continue;
        }
        for &i in &touching[u] {
            let a = arcs[i as usize];
            let w = (a.u ^ a.v) as usize ^ u;
            if seen[w] {
                list.push(a);
            } else {
                stack.push(w);
            }
        }
    }
    list
}

/// Moves nodes that cost the same anywhere within some range to its least crowded rank.
fn balance(x: &mut [i64], var: &[usize], arcs: &[Arc]) {
    let mut crowd = vec![0; x.iter().max().map_or(0, |&m| m as usize + 1)];
    let mut size = vec![0; x.len()];
    for &v in var {
        crowd[x[v] as usize] += 1;
        size[v] += 1;
    }
    let touching = touching(x.len(), arcs);
    for v in (0..var.len()).filter(|&v| size[v] > 0) {
        let (mut low, mut high, mut pull) = (i64::MIN, i64::MAX, 0);
        for &i in &touching[v] {
            let a = &arcs[i as usize];
            // Unit pulls do not count.
            let weight = if a.over > 1 { a.over } else { 0 };
            if a.v as usize == v {
                low = low.max(x[a.u as usize] + a.len);
                pull += weight;
            } else {
                high = high.min(x[a.v as usize] - a.len);
                pull -= weight;
            }
        }
        if pull != 0 || low == i64::MIN || high == i64::MAX {
            continue;
        }
        crowd[x[v] as usize] -= size[v];
        x[v] = (low..=high).min_by_key(|&r| (crowd[r as usize], (r - x[v]).abs())).unwrap_or(x[v]);
        crowd[x[v] as usize] += size[v];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ClusterIn, EdgeIn};

    fn graph(n: usize, edges: &[(usize, usize, i64)]) -> Input {
        let edge = |&(tail, head, weight): &(usize, usize, i64)| EdgeIn {
            tail,
            head,
            weight,
            minlen: 1,
            constraint: true,
            tail_port: Default::default(),
            head_port: Default::default(),
            label: None,
        };
        Input {
            nodes: vec![(1.0, 1.0); n],
            cluster_of: vec![None; n],
            edges: edges.iter().map(edge).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn chains_cycles_and_flat() {
        assert_eq!(assign(&graph(3, &[(0, 1, 1), (1, 2, 1), (2, 0, 1), (1, 1, 1)])), [0, 1, 2]);
        // Two nested cycles.
        let x = assign(&graph(4, &[(0, 1, 1), (1, 2, 1), (2, 3, 1), (3, 1, 1), (3, 0, 1)]));
        assert_eq!(x, [0, 1, 2, 3]);
        // 3 hangs from the end of the chain; 4 stands alone.
        assert_eq!(assign(&graph(5, &[(0, 1, 1), (1, 2, 1), (3, 2, 1)])), [0, 1, 2, 1, 0]);
        let mut g = graph(3, &[(0, 1, 1), (1, 2, 1)]);
        g.edges[1].constraint = false;
        assert_eq!(assign(&g), [0, 1, 0]);
        assert_eq!(assign(&graph(0, &[])), []);
    }

    #[test]
    fn only_edges_on_cycles_point_up() {
        let cycles = [(2, 5), (5, 2), (6, 7), (7, 6)];
        let rest = [(0, 1), (2, 3), (4, 5), (6, 0), (0, 4), (0, 2), (8, 3)];
        // In this order the greedy walk is chosen.
        let edges = [
            rest[0], rest[1], rest[2], rest[3], cycles[1], rest[4], cycles[2], cycles[0],
            cycles[3], rest[5], rest[6],
        ];
        let x = assign(&graph(9, &edges.map(|(u, v)| (u, v, 1))));
        assert!(rest.iter().all(|&(u, v)| x[u] < x[v]), "{x:?}");
    }

    #[test]
    fn rank_sets() {
        use RankKind::*;
        let edges = [(0, 1, 1), (1, 2, 1), (2, 3, 1), (4, 5, 1), (5, 0, 1)];
        let with = |sets: &[(RankKind, &[usize])]| {
            let mut g = graph(7, &edges);
            g.rank_sets = sets.iter().map(|s| (s.0, s.1.to_vec())).collect();
            assign(&g)
        };
        assert_eq!(with(&[(Same, &[0, 6])]), [2, 3, 4, 5, 0, 1, 2]);
        // Merging both ends of a path turns it into a cycle.
        assert_eq!(with(&[(Same, &[0, 2])]), [2, 3, 2, 3, 0, 1, 0]);
        assert_eq!(with(&[(Max, &[6])])[6], 5);
        assert_eq!(with(&[(Sink, &[6])])[6], 6);
        assert_eq!(with(&[(Min, &[2])])[2], 0);
        let x = with(&[(Source, &[6]), (Max, &[4])]);
        assert!(x[6] == 0 && x[..6].iter().all(|&r| r > 0 && r <= x[4]), "{x:?}");
        // A node asked to be at both ends.
        with(&[(Min, &[1]), (Same, &[1, 2]), (Sink, &[2, 3])]);
    }

    #[test]
    fn clusters_stay_compact() {
        // 4 could sit anywhere above 3 and would be next to it, but its cluster is at the top.
        let mut g = graph(6, &[(0, 1, 1), (1, 2, 1), (2, 3, 1), (4, 3, 1), (4, 5, 1)]);
        g.clusters = vec![ClusterIn { parent: None, pad: [0.0; 4], min_width: 0.0 }];
        g.cluster_of[0] = Some(0);
        g.cluster_of[4] = Some(0);
        assert_eq!(assign(&g), [0, 1, 2, 3, 0, 1]);
    }

    #[test]
    fn balance_spreads_nodes() {
        // 4 to 7 may each sit on rank 1, 2 or 3 between the ends of a chain.
        let mut edges = vec![(0, 1, 1), (1, 2, 1), (2, 3, 1), (3, 8, 1)];
        edges.extend((4..8).flat_map(|v| [(0, v, 1), (v, 8, 1)]));
        let x = assign(&graph(9, &edges));
        let mut crowd = [0; 5];
        x.iter().for_each(|&r| crowd[r as usize] += 1);
        assert_eq!((x[8], crowd.iter().max()), (4, Some(&3)));
    }

    #[test]
    fn random_graphs_keep_every_promise() {
        let mut state = 5u32;
        let mut below = |n: usize| {
            state = state.wrapping_mul(0x915f77f5).wrapping_add(0x3c6ef35f);
            (state >> 8) as usize % n
        };
        for round in 0..300 {
            let n = 2 + below(14);
            let edges: Vec<_> =
                (0..below(3 * n)).map(|_| (below(n), below(n), below(3) as i64)).collect();
            let mut g = graph(n, &edges);
            let pad = [0.0; 4];
            g.clusters = [None, Some(0), None]
                .map(|parent| ClusterIn { parent, pad, min_width: 0.0 })
                .to_vec();
            g.cluster_of = (0..n).map(|_| Some(below(4)).filter(|&c| c < 3)).collect();
            // Distinct nodes, so that no two demands clash.
            if round % 2 == 0 && n >= 6 {
                use RankKind::*;
                let top = if round % 4 == 0 { Source } else { Min };
                g.rank_sets = vec![(top, vec![0]), (Same, vec![1, 2, 3]), (Sink, vec![4, 5])];
            }
            let x = assign(&g);
            assert_eq!(x.iter().min(), Some(&0));
            for &(u, v, _) in &edges {
                let same = |s: &(RankKind, Vec<usize>)| s.1.contains(&u) && s.1.contains(&v);
                let flat = u == v || g.rank_sets.iter().any(same);
                assert_eq!(x[u] == x[v], flat, "{edges:?} {x:?}");
            }
            if !g.rank_sets.is_empty() {
                let strict = i64::from(round % 4 == 0);
                assert!(x[1] == x[2] && x[2] == x[3] && x[4] == x[5]);
                assert!((1..n).all(|v| x[0] + strict <= x[v]));
                assert!((0..n).all(|v| x[v] < x[4] || v == 4 || v == 5));
            }
        }
    }
}
