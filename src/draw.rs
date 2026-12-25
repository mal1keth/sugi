//! What the output formats share: numbers, and edges clipped to nodes and given arrowheads.
use crate::{
    parse::{Attrs, K},
    scene::{Scene, port},
    shape::{Arrow, Mark, clip},
    types::{Layout, Pt},
};
use std::fmt::{self, Display, Formatter};

pub struct Drawn {
    /// Cubic Bezier control points, without the arrowheads.
    pub points: Vec<Pt>,
    pub marks: Vec<Mark>,
    /// For the tail and the head: the very end, and a point back along the edge.
    pub ends: [(Pt, Pt); 2],
}

/// `None` if the edge has no curve.
pub fn edge(s: &Scene, l: &Layout, i: usize, a: &Attrs) -> Option<Drawn> {
    let mut points = l.edges[i].clone();
    if points.len() < 4 {
        return None;
    }
    let e = &s.g.edges[i];
    let sides = [
        (e.tail as usize, K::tailport, K::tailclip, K::ltail),
        (e.head as usize, K::headport, K::headclip, K::lhead),
    ];
    // Both ends are clipped to their nodes before either gives room to an arrow. Reversing the
    // curve for each side puts the tail last, then the head.
    for (n, port_key, clip_key, cluster_key) in sides {
        points.reverse();
        let (node, at) = (&s.nodes[n], l.nodes[n]);
        let (port, cell) = port(node, a.get(port_key), s.dir);
        if a.flag(clip_key, true) && port.side.is_none() {
            clip(&mut points, |p| {
                let (x, y) = (p.0 - at.0, p.1 - at.1);
                match cell {
                    Some([l, t, r, b]) => x > l && x < r && y > t && y < b,
                    None => node.shape.contains(node.size, (x, y)),
                }
            });
        }
        if let Some(&c) = a.get(cluster_key).and_then(|name| s.cluster_names.get(name)) {
            let (p, q) = l.clusters[c];
            clip(&mut points, |(x, y)| x > p.0 && x < q.0 && y > p.1 && y < q.1);
        }
    }
    let dir = a.get(K::dir).unwrap_or(if s.g.directed { "forward" } else { "none" });
    let scale = a.num(K::arrowsize).unwrap_or(1.0).clamp(0.0, 1e3);
    let mut marks = vec![];
    let ends = [(K::arrowtail, "back"), (K::arrowhead, "forward")].map(|(key, way)| {
        points.reverse();
        let end = |points: &[Pt]| (points[points.len() - 1], points[points.len() - 2]);
        let (tip, mut back) = end(&points);
        let arrow = Arrow::new(a.get(key).unwrap_or("normal"));
        let length = arrow.length() * scale;
        if length > 0.0 && (dir == way || dir == "both") {
            clip(&mut points, |p| (p.0 - tip.0).hypot(p.1 - tip.1) < length);
            if end(&points).0 != tip {
                back = end(&points).0;
            }
            marks.extend(arrow.marks(tip, back, scale));
        }
        (tip, back)
    });
    Some(Drawn { points, marks, ends })
}

/// Shows a number with at most so many decimals. By hand, as `{:.2}` would take most of the time.
pub struct Num(pub f64, pub i32);

impl Display for Num {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let mut places = self.1;
        let n = (self.0 * 10f64.powi(places)).round() as i64;
        let mut a = n.unsigned_abs();
        while places > 0 && a.is_multiple_of(10) {
            a /= 10;
            places -= 1;
        }
        let mut text = [b'-'; 32];
        let mut at = text.len();
        while a > 0 || places >= 0 {
            at -= 1;
            text[at] = b'0' + (a % 10) as u8;
            a /= 10;
            places -= 1;
            if places == 0 {
                at -= 1;
                text[at] = b'.';
            }
        }
        at -= (n < 0) as usize;
        f.write_str(std::str::from_utf8(&text[at..]).unwrap_or("0"))
    }
}
