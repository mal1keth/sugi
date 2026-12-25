//! Splits long edges into links between neighbouring layers. Only ranks that hold a node or a
//! label become layers, so empty ranks cost nothing.
use crate::types::{EdgeIn, Input, Kind, Layers, Link, Port, Vertex};

/// Half the width of a bend, on top of `nodesep`.
const BEND: f64 = 2.0;
/// Pull on cluster spines.
const SPINE: i64 = 8;

/// Whether ranks are split in two to make room for edge labels.
pub fn halved(input: &Input) -> bool {
    input.edges.iter().any(|e| e.label.is_some() && e.tail != e.head)
}

/// An edge walked top to bottom.
struct Down<'a> {
    ends: (u32, u32),
    ports: (&'a Port, &'a Port),
}

fn down<'a>(e: &'a EdgeIn, rank: &[i64]) -> Down<'a> {
    let (t, h) = (e.tail as u32, e.head as u32);
    if rank[e.tail] <= rank[e.head] {
        Down { ends: (t, h), ports: (&e.tail_port, &e.head_port) }
    } else {
        Down { ends: (h, t), ports: (&e.head_port, &e.tail_port) }
    }
}

/// Vertices `0..input.nodes.len()` are the nodes, in order.
pub fn build(input: &Input, rank: &[i64]) -> Layers {
    let scale = if halved(input) { 2 } else { 1 };
    // Midway between the ends, or just above a flat edge.
    let label_rank =
        |e: &EdgeIn| rank[e.tail] + rank[e.head] - i64::from(rank[e.tail] == rank[e.head]);
    let labelled = |e: &EdgeIn| e.label.is_some() && e.tail != e.head;

    let mut used: Vec<i64> = rank.iter().map(|r| r * scale).collect();
    used.extend(input.edges.iter().filter(|e| labelled(e)).map(label_rank));
    used.sort_unstable();
    used.dedup();
    let layer = |r: i64| used.partition_point(|&u| u < r) as u32;

    let mut out = Layers {
        gaps: used.windows(2).map(|w| (w[1] - w[0]) as u32).collect(),
        paths: vec![vec![]; input.edges.len()],
        ..Default::default()
    };
    for (n, &(w, _)) in input.nodes.iter().enumerate() {
        out.verts.push(Vertex {
            kind: Kind::Node(n as u32),
            rank: layer(rank[n] * scale),
            left: w / 2.0,
            right: w / 2.0,
            cluster: input.cluster_of.get(n).copied().flatten().map(|c| c as u32),
        });
    }

    let mut depth = vec![0u32; input.clusters.len()];
    for (c, cluster) in input.clusters.iter().enumerate() {
        depth[c] = cluster.parent.map_or(0, |p| depth[p] + 1);
    }
    let common = |a: Option<u32>, b: Option<u32>| {
        let (mut a, mut b) = (a?, b?);
        while a != b {
            let deeper = if depth[a as usize] >= depth[b as usize] { &mut a } else { &mut b };
            *deeper = input.clusters[*deeper as usize].parent? as u32;
        }
        Some(a)
    };

    // Parallel edges end up next to each other, so they can share a path.
    let key = |i: u32| {
        let Down { ends, ports: (a, b) } = down(&input.edges[i as usize], rank);
        (ends, [a.at.0, a.at.1, b.at.0, b.at.1].map(f64::to_bits))
    };
    let mut edges: Vec<u32> = (0..input.edges.len() as u32).collect();
    edges.sort_by_cached_key(|&i| key(i));

    let mut last: Option<(u32, usize)> = None;
    for &i in &edges {
        let e = &input.edges[i as usize];
        let Down { ends: (a, b), ports } = down(e, rank);
        let (from, to) = (out.verts[a as usize].rank, out.verts[b as usize].rank);
        if a == b {
            out.verts[a as usize].right += input.nodesep + e.label.map_or(0.0, |l| l.0);
            out.paths[i as usize] = vec![a];
            continue;
        }
        let cluster = common(out.verts[a as usize].cluster, out.verts[b as usize].cluster);
        if from == to {
            out.paths[i as usize] = vec![a, b];
            if let Some((w, _)) = e.label {
                let v = out.verts.len() as u32;
                let kind = Kind::Label(i);
                let rank = layer(label_rank(e));
                out.verts.push(Vertex { kind, rank, left: w / 2.0, right: w / 2.0, cluster });
                for lower in [a, b] {
                    out.links.push(Link {
                        upper: v,
                        lower,
                        weight: e.weight,
                        count: 1,
                        du: 0.0,
                        dl: 0.0,
                    });
                }
            }
            continue;
        }
        if let Some((j, first)) = last
            && !labelled(e)
            && key(i) == key(j)
        {
            for l in &mut out.links[first..] {
                l.weight += e.weight * pull(l, input.nodes.len());
                l.count += 1;
            }
            out.paths[i as usize] = out.paths[j as usize].clone();
            continue;
        }
        let label = if labelled(e) { layer(label_rank(e)) } else { u32::MAX };
        let first = out.links.len();
        let mut path = Vec::with_capacity((to - from) as usize + 1);
        path.push(a);
        for r in from + 1..to {
            path.push(out.verts.len() as u32);
            let (kind, right) = match e.label {
                Some((w, _)) if r == label => (Kind::Label(i), BEND + w),
                _ => (Kind::Bend(i), BEND),
            };
            out.verts.push(Vertex { kind, rank: r, left: BEND, right, cluster });
        }
        path.push(b);
        for (k, w) in path.windows(2).enumerate() {
            let mut link =
                Link { upper: w[0], lower: w[1], weight: e.weight, count: 1, du: 0.0, dl: 0.0 };
            link.weight *= pull(&link, input.nodes.len());
            if k == 0 {
                link.du = ports.0.at.0;
            }
            if k + 2 == path.len() {
                link.dl = ports.1.at.0;
            }
            out.links.push(link);
        }
        out.paths[i as usize] = path;
        last = (!labelled(e)).then_some((i, first));
    }

    add_spines(input, &mut out);
    out.ranks = vec![vec![]; used.len()];
    for (v, vert) in out.verts.iter().enumerate() {
        out.ranks[vert.rank as usize].push(v as u32);
    }
    out
}

/// Long edges should be straight in the middle: 1, 2 or 8 for zero, one or two bends.
fn pull(l: &Link, nodes: usize) -> i64 {
    match (l.upper as usize >= nodes, l.lower as usize >= nodes) {
        (false, false) => 1,
        (true, true) => 8,
        _ => 2,
    }
}

/// Gives every cluster a vertex on each layer between its first and last.
fn add_spines(input: &Input, out: &mut Layers) {
    // Layer intervals each cluster already covers: its own vertices, then its children in full.
    let mut covered: Vec<Vec<(u32, u32)>> = vec![vec![]; input.clusters.len()];
    for v in &out.verts {
        if let Some(c) = v.cluster {
            covered[c as usize].push((v.rank, v.rank));
        }
    }
    for c in (0..input.clusters.len()).rev() {
        let mut spans = std::mem::take(&mut covered[c]);
        spans.sort_unstable();
        let Some(&(first, _)) = spans.first() else { continue };
        let mut next = first;
        for (lo, hi) in spans {
            for rank in next..lo {
                let v = out.verts.len() as u32;
                if rank > next {
                    out.links.push(Link {
                        upper: v - 1,
                        lower: v,
                        weight: SPINE,
                        count: 0,
                        du: 0.0,
                        dl: 0.0,
                    });
                }
                let (kind, cluster) = (Kind::Spine(c as u32), Some(c as u32));
                out.verts.push(Vertex { kind, rank, left: BEND, right: BEND, cluster });
            }
            next = next.max(hi + 1);
        }
        if let Some(p) = input.clusters[c].parent {
            covered[p].push((first, next - 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ClusterIn;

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

    fn graph(nodes: usize, edges: Vec<EdgeIn>) -> Input {
        Input {
            nodes: vec![(54.0, 36.0); nodes],
            cluster_of: vec![None; nodes],
            edges,
            nodesep: 18.0,
            ..Default::default()
        }
    }

    #[test]
    fn empty_ranks_vanish_and_parallel_edges_share() {
        // 0 -> 1 -> 2 far apart, and three edges 0 - 2, one of them upwards.
        let g = graph(3, vec![edge(0, 1), edge(1, 2), edge(0, 2), edge(2, 0), edge(0, 2)]);
        let l = build(&g, &[0, 50_000, 100_000]);
        assert_eq!(l.gaps, [50_000, 50_000]);
        assert_eq!(l.verts.len(), 4);
        assert_eq!(l.paths, [vec![0, 1], vec![1, 2], vec![0, 3, 2], vec![0, 3, 2], vec![0, 3, 2]]);
        let long = l.links.iter().find(|l| l.lower == 3).unwrap();
        assert_eq!((long.weight, long.count), (6, 3));
    }

    #[test]
    fn labels_get_their_own_layer() {
        let mut g = graph(3, vec![edge(0, 1), edge(0, 2), edge(0, 0)]);
        for e in &mut g.edges {
            e.label = Some((40.0, 10.0));
        }
        // 0 -> 2 is flat, so its label goes above layer 0.
        let l = build(&g, &[0, 1, 0]);
        assert_eq!(l.gaps, [1, 1, 1]);
        assert_eq!(l.paths, [vec![0, 3, 1], vec![0, 2], vec![0]]);
        assert_eq!((l.verts[3].kind, l.verts[3].rank), (Kind::Label(0), 2));
        assert_eq!((l.verts[4].kind, l.verts[4].rank), (Kind::Label(1), 0));
        assert_eq!(l.verts[0].right, 27.0 + 18.0 + 40.0);
    }

    #[test]
    fn clusters_have_no_holes() {
        let mut g = graph(4, vec![edge(1, 2), edge(2, 3)]);
        g.cluster_of = vec![Some(1), None, None, Some(1)];
        g.clusters = [None, Some(0)]
            .map(|parent| ClusterIn { parent, pad: [8.0; 4], min_width: 0.0 })
            .to_vec();
        let l = build(&g, &[0, 1, 2, 3]);
        let spines: Vec<_> = l.verts[4..].iter().map(|v| (v.kind, v.rank)).collect();
        assert_eq!(spines, [(Kind::Spine(1), 1), (Kind::Spine(1), 2)]);
        assert_eq!((l.links.last().unwrap().upper, l.links.last().unwrap().lower), (4, 5));
    }
}
