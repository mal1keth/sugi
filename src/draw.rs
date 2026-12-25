//! What the output formats share: numbers, edges clipped to nodes and given arrowheads, and the
//! area it all takes.
use crate::{
    parse::{Attrs, K},
    scene::{Label, Scene, edge_names, edge_title, port},
    shape::{Arrow, Mark, Rect, clip, split},
    types::{Layout, Pt},
};
use std::fmt::{self, Display, Formatter};

/// A scene in its place, in output coordinates.
pub struct Drawing<'g> {
    pub scene: &'g Scene<'g>,
    pub layout: Layout,
    /// `None` for edges without a curve.
    pub edges: Vec<Option<Drawn<'g>>>,
    /// Holds everything.
    pub area: Rect,
}

pub struct Drawn<'g> {
    /// Cubic Bezier control points, without the arrowheads.
    pub points: Vec<Pt>,
    pub marks: Vec<Mark>,
    /// The very ends at the tail and the head.
    pub ends: [Pt; 2],
    /// `taillabel`, `headlabel` and `xlabel`, with their centres.
    pub labels: Vec<(Label<'g>, Pt)>,
}

impl<'g> Drawing<'g> {
    pub fn new(scene: &'g Scene<'g>, layout: Layout) -> Self {
        let edges = (0..scene.g.edges.len()).map(|i| edge(scene, &layout, i)).collect();
        let area = [0.0, 0.0, layout.size.0, layout.size.1];
        let mut d = Drawing { scene, layout, edges, area };
        d.area = d.measure();
        d
    }

    fn measure(&self) -> Rect {
        let l = &self.layout;
        let mut area = self.area;
        let mut cover = |(x, y): Pt, (w, h): Pt| {
            let [left, top, right, bottom] = area;
            area = [
                left.min(x - w / 2.0),
                top.min(y - h / 2.0),
                right.max(x + w / 2.0),
                bottom.max(y + h / 2.0),
            ];
        };
        for (n, &at) in self.scene.nodes.iter().zip(&l.nodes) {
            cover(at, n.size);
            n.label.iter().for_each(|t| cover(at, t.size()));
        }
        for ((sub, label), &(p, q)) in self.scene.clusters.iter().zip(&l.clusters) {
            cover(p, (0.0, 0.0));
            cover(q, (0.0, 0.0));
            if let Some(t) = label {
                let a = Attrs::new(&self.scene.g.subs[*sub].attrs);
                let top = a.get(K::labelloc) != Some("b");
                cover(title_at(&a, t.size(), [p.0, p.1, q.0, q.1], top), t.size());
            }
        }
        for (label, at) in self.scene.edge_labels.iter().zip(&l.labels) {
            label.iter().zip(at).for_each(|(t, &at)| cover(at, t.size()));
        }
        for d in self.edges.iter().flatten() {
            for curve in d.points.windows(4).step_by(3) {
                // Curves bulge less than their control points do.
                let [_, _, right, bottom] = self.area;
                if curve.iter().any(|p| p.0 < 0.0 || p.1 < 0.0 || p.0 > right || p.1 > bottom) {
                    (0..=64).for_each(|i| cover(split(curve, i as f64 / 64.0)[3], (0.0, 0.0)));
                }
            }
            for mark in &d.marks {
                match mark {
                    Mark::Poly(points, _) => points.iter().for_each(|&p| cover(p, (0.0, 0.0))),
                    Mark::Line(a, b) => [*a, *b].iter().for_each(|&p| cover(p, (0.0, 0.0))),
                    Mark::Dot(p, r, _) => cover(*p, (2.0 * r, 2.0 * r)),
                }
            }
            d.labels.iter().for_each(|(t, at)| cover(*at, t.size()));
        }
        // The label of the graph goes above or below the rest.
        if let Some(t) = &self.scene.label {
            let (w, h) = t.size();
            let [left, top, right, bottom] = area;
            let more = ((w + 16.0 - (right - left)) / 2.0).max(0.0);
            let root = Attrs::new(&self.scene.g.subs[0].attrs);
            let (above, below) =
                if root.get(K::labelloc) == Some("t") { (h + 8.0, 0.0) } else { (0.0, h + 8.0) };
            area = [left - more, top - above, right + more, bottom + below];
        }
        area
    }
}

/// The centre of a label at the top or bottom of a graph or cluster.
pub fn title_at(a: &Attrs, (w, h): Pt, [l, t, r, b]: Rect, top: bool) -> Pt {
    let x = match a.get(K::labeljust) {
        Some("l") => l + 8.0 + w / 2.0,
        Some("r") => r - 8.0 - w / 2.0,
        _ => (l + r) / 2.0,
    };
    (x, if top { t + (h + 8.0) / 2.0 } else { b - (h + 8.0) / 2.0 })
}

/// `None` if the edge has no curve.
fn edge<'g>(s: &'g Scene<'g>, l: &Layout, i: usize) -> Option<Drawn<'g>> {
    let mut points = l.edges[i].clone();
    if points.len() < 4 {
        return None;
    }
    let e = &s.g.edges[i];
    let a = Attrs::new(&e.attrs);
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
    let mut labels = vec![];
    if [K::taillabel, K::headlabel, K::xlabel].iter().any(|&k| a.get(k).is_some()) {
        // Right of the ends, a little way back along the edge, and left of the middle.
        let beside = |(tip, back): (Pt, Pt)| {
            let (dx, dy) = (back.0 - tip.0, back.1 - tip.1);
            let k = 10.0 / dx.hypot(dy).max(1e-9);
            (tip.0 + dx * k, tip.1 + dy * k)
        };
        let title = edge_title(s.g, e);
        for (key, (x, y), side) in [
            (K::taillabel, beside(ends[0]), 1.0),
            (K::headlabel, beside(ends[1]), 1.0),
            (K::xlabel, points[points.len() / 6 * 3], -1.0),
        ] {
            if let Some(t) = a.val(key).and_then(|v| Label::new(v, &a, &edge_names(s.g, e, &title)))
            {
                let x = x + side * (t.size().0 / 2.0 + 4.0);
                labels.push((t, (x, y)));
            }
        }
    }
    Some(Drawn { points, marks, ends: ends.map(|e| e.0), labels })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse::parse, scene::build};

    #[test]
    fn area_holds_curves_and_labels() {
        let src = "digraph { a -> b [xlabel=\"a long external label\"] }";
        let g = parse(src, &[]).remove(0).unwrap();
        let scene = build(&g);
        let d = scene.finish(Layout {
            nodes: vec![(27.0, 18.0), (27.0, 90.0)],
            edges: vec![vec![(27.0, 18.0), (99.0, 18.0), (99.0, 90.0), (27.0, 90.0)]],
            labels: vec![None],
            size: (54.0, 108.0),
            ..Layout::default()
        });
        let drawn = d.edges[0].as_ref().unwrap();
        let (label, at) = &drawn.labels[0];
        assert!(d.area[0] < 0.0 && d.area[0] <= at.0 - label.size().0 / 2.0);
        // The curve reaches 81, its control points 99.
        assert!((d.area[2] - 81.0).abs() < 1.0, "{:?}", d.area);
        assert_eq!((d.area[1], d.area[3]), (0.0, 108.0));
    }
}
