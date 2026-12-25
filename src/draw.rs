//! What the output formats share: numbers, and edges clipped to nodes and given arrowheads.
use crate::{
    parse::{Attrs, K},
    scene::{Scene, port},
    shape::{Arrow, Mark, clip},
    types::{Layout, Pt},
};

pub struct Drawn {
    /// Cubic Bezier control points, without the arrowheads.
    pub points: Vec<Pt>,
    pub marks: Vec<Mark>,
    /// For the tail and the head: the very end, and a point back along the edge.
    pub ends: ((Pt, Pt), (Pt, Pt)),
}

/// `None` if the edge has no curve.
pub fn edge(s: &Scene, l: &Layout, i: usize, a: &Attrs) -> Option<Drawn> {
    let mut points = l.edges[i].clone();
    if points.len() < 4 || points.len() % 3 != 1 {
        return None;
    }
    let ends = [
        (s.g.edges[i].tail, K::tailport, K::tailclip, K::ltail, K::arrowtail),
        (s.g.edges[i].head, K::headport, K::headclip, K::lhead, K::arrowhead),
    ];
    let dir = a.get(K::dir).unwrap_or(if s.g.directed { "forward" } else { "none" });
    let mut marks = vec![];
    let mut tips = [(points[0], points[1]); 2];
    // Both ends are clipped to their nodes before either gives room to an arrow.
    for (side, &(n, port_key, clip_key, cluster_key, _)) in ends.iter().enumerate() {
        let node = &s.nodes[n as usize];
        let at = l.nodes[n as usize];
        let (port, cell) = port(node, a.get(port_key), s.dir);
        if a.flag(clip_key, true) && port.side.is_none() {
            clip(&mut points, side == 0, |p| {
                let (x, y) = (p.0 - at.0, p.1 - at.1);
                match cell {
                    Some(r) => x > r[0] && x < r[2] && y > r[1] && y < r[3],
                    None => node.shape.contains(node.size, (x, y)),
                }
            });
        }
        if let Some(&c) = a.get(cluster_key).and_then(|name| s.cluster_names.get(name)) {
            let (p, q) = l.clusters[c];
            clip(&mut points, side == 0, |(x, y)| x > p.0 && x < q.0 && y > p.1 && y < q.1);
        }
    }
    for (side, &(.., arrow_key)) in ends.iter().enumerate() {
        let end = |points: &[Pt]| match side {
            0 => (points[0], points[1]),
            _ => (points[points.len() - 1], points[points.len() - 2]),
        };
        let (tip, mut back) = end(&points);
        let arrow = match (dir, side) {
            ("both", _) | ("back", 0) | ("forward", 1) => {
                Arrow::new(a.get(arrow_key).unwrap_or("normal"))
            }
            _ => Arrow::new("none"),
        };
        let scale = a.num(K::arrowsize).unwrap_or(1.0).clamp(0.0, 1e3);
        let len = arrow.length() * scale;
        if len > 0.0 {
            clip(&mut points, side == 0, |p| (p.0 - tip.0).hypot(p.1 - tip.1) < len);
            if end(&points).0 != tip {
                back = end(&points).0;
            }
            marks.extend(arrow.marks(tip, back, scale));
        }
        tips[side] = (tip, back);
    }
    Some(Drawn { points, marks, ends: (tips[0], tips[1]) })
}

/// Appends `x` with at most `places` (1 to 9) decimals. By hand, as `write!` would take most of the time.
pub fn number(out: &mut String, x: f64, places: i32) {
    let n = (x * 10f64.powi(places)).round() as i64;
    let mut a = n.unsigned_abs();
    let mut digits = [b'0'; 32];
    let mut at = digits.len();
    let mut done = 0;
    while done <= places || a > 0 {
        if done == places {
            at -= 1;
            digits[at] = b'.';
        }
        at -= 1;
        digits[at] = b'0' + (a % 10) as u8;
        a /= 10;
        done += 1;
    }
    if n < 0 {
        out.push('-');
    }
    let text = std::str::from_utf8(&digits[at..]).unwrap_or("0");
    out.push_str(text.trim_end_matches('0').trim_end_matches('.'));
}
