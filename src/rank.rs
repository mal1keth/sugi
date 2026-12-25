//! Assigns each node an integer rank.
//!
//! One `simplex::solve` problem: edges want to be short, and each cluster has a top and a bottom
//! variable around its members that want to be close.
use crate::simplex::{Arc, HARD, solve};
use crate::types::{Input, RankKind};

/// Pull between the top and bottom rank of a cluster, against edge weights.
const CLUSTER_WEIGHT: i64 = 8;

/// Rank of each node; the smallest is 0. Edges may point up (reversed cycles) or be flat.
pub fn assign(input: &Input) -> Vec<i64> {
    let n = input.nodes.len();
    let (var, arcs) = constraints(input);
    let count = n + 2 + 2 * input.clusters.len();
    let mut x = solve_by_level(count, &arcs);
    balance(&mut x, &var[..n], &arcs);
    (0..n).map(|v| x[var[v]]).collect()
}

fn find(set: &mut [usize], mut v: usize) -> usize {
    while set[v] != v {
        set[v] = set[set[v]];
        v = set[v];
    }
    v
}

/// The variable of each node, and all terms of the problem. Variables are the nodes (one speaks
/// for all that share a rank), the top and bottom rank, then a pair for each cluster.
fn constraints(input: &Input) -> (Vec<usize>, Vec<Arc>) {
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
    break_cycles(n + 2, &mut arcs);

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
    (var, arcs)
}

/// Arcs leaving each node.
fn leaving(n: usize, arcs: &[Arc]) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); n];
    for (i, a) in arcs.iter().enumerate() {
        out[a.u as usize].push(i as u32);
    }
    out
}

/// Turns around every arc that closes a cycle in a depth-first walk in input order.
fn break_cycles(n: usize, arcs: &mut [Arc]) {
    let out = leaving(n, arcs);
    let mut open = vec![false; n];
    let mut next = vec![0; n];
    let mut stack = Vec::new();
    for root in 0..n {
        if next[root] > 0 {
            continue;
        }
        stack.push(root);
        while let Some(&u) = stack.last() {
            open[u] = true;
            let Some(&i) = out[u].get(next[u]) else {
                open[u] = false;
                next[u] = usize::MAX;
                stack.pop();
                continue;
            };
            next[u] += 1;
            let a = &mut arcs[i as usize];
            let v = a.v as usize;
            if open[v] {
                (a.u, a.v) = (a.v, a.u);
            } else if next[v] == 0 {
                stack.push(v);
            }
        }
    }
}

/// Solves with variables numbered by longest path from a source, which also is a first guess.
fn solve_by_level(n: usize, arcs: &[Arc]) -> Vec<i64> {
    let out = leaving(n, arcs);
    let mut waiting = vec![0u32; n];
    arcs.iter().for_each(|a| waiting[a.v as usize] += 1);
    let mut order: Vec<usize> = (0..n).filter(|&v| waiting[v] == 0).collect();
    let mut level = vec![0; n];
    let mut at = 0;
    while at < order.len() {
        let u = order[at];
        at += 1;
        for &i in &out[u] {
            let a = &arcs[i as usize];
            let v = a.v as usize;
            level[v] = level[v].max(level[u] + a.len);
            waiting[v] -= 1;
            if waiting[v] == 0 {
                order.push(v);
            }
        }
    }
    order.sort_by_key(|&v| level[v]);
    let mut number = vec![0; n];
    order.iter().enumerate().for_each(|(i, &v)| number[v] = i as u32);
    let arcs: Vec<Arc> = arcs
        .iter()
        .map(|a| Arc { u: number[a.u as usize], v: number[a.v as usize], ..*a })
        .collect();
    let guess: Vec<i64> = order.iter().map(|&v| level[v]).collect();
    let x = solve(n, &arcs, Some(&guess));
    number.iter().map(|&i| x[i as usize]).collect()
}

/// Moves nodes that cost the same anywhere within some range to its least crowded rank.
fn balance(x: &mut [i64], var: &[usize], arcs: &[Arc]) {
    let mut crowd = vec![0; x.iter().max().map_or(0, |&m| m as usize + 1)];
    let mut size = vec![0; x.len()];
    for &v in var {
        crowd[x[v] as usize] += 1;
        size[v] += 1;
    }
    let mut touching = leaving(x.len(), arcs);
    arcs.iter().enumerate().for_each(|(i, a)| touching[a.v as usize].push(i as u32));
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
        // 3 hangs from the end of the chain; 4 stands alone.
        assert_eq!(assign(&graph(5, &[(0, 1, 1), (1, 2, 1), (3, 2, 1)])), [0, 1, 2, 1, 0]);
        let mut g = graph(3, &[(0, 1, 1), (1, 2, 1)]);
        g.edges[1].constraint = false;
        assert_eq!(assign(&g), [0, 1, 0]);
        assert_eq!(assign(&graph(0, &[])), []);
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
}
