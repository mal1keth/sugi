//! Turns a parsed graph into layout input, and a layout into output coordinates.
use crate::{
    html::Html,
    parse::{Attrs, Edge, Graph, K, Node, Val},
    shape::{Field, Form, Rect, Shape, margin},
    text::{Font, Names, Text},
    types::*,
};
use std::{borrow::Cow, collections::HashMap};

pub enum Label<'g> {
    Text(Text<'g>),
    Record(Field<'g>),
    Html(Html<'g>),
}

impl<'g> Label<'g> {
    /// `None` if empty.
    pub fn new(v: &'g Val<'g>, a: &Attrs<'g>, names: Names) -> Option<Label<'g>> {
        if v.text.is_empty() {
            return None;
        }
        if !v.html {
            return Some(Label::Text(Text::new(&v.text, Font::new(a), names)));
        }
        let mut h = Html::new(&v.text, Font::new(a));
        h.place(centred(h.size()));
        Some(Label::Html(h))
    }

    pub fn size(&self) -> Pt {
        match self {
            Label::Text(t) => t.size,
            Label::Record(f) => f.size,
            Label::Html(h) => h.size(),
        }
    }
}

fn centred(size: Pt) -> Rect {
    let (x, y) = (size.0 / 2.0, size.1 / 2.0);
    [-x, -y, x, y]
}

pub struct NodeArt<'g> {
    pub shape: Shape,
    pub label: Option<Label<'g>>,
    pub size: Pt,
}

/// Everything about a drawing that does not depend on the layout.
pub struct Scene<'g> {
    pub g: &'g Graph<'g>,
    pub input: Input,
    pub nodes: Vec<NodeArt<'g>>,
    pub edge_labels: Vec<Option<Label<'g>>>,
    /// Subgraph and label of each cluster.
    pub clusters: Vec<(usize, Option<Label<'g>>)>,
    /// For `lhead` and `ltail`; empty unless `compound` is set.
    pub cluster_names: HashMap<&'g str, usize>,
    pub label: Option<Label<'g>>,
    pub dir: Dir,
}

/// `rankdir`. The layout always runs top to bottom, so points are turned on the way in and out.
#[derive(Clone, Copy)]
pub struct Dir {
    sideways: bool,
    /// The first rank is at the bottom or on the right.
    back: bool,
}

impl Dir {
    /// Trades the axes if ranks run sideways.
    fn swap(self, (x, y): Pt) -> Pt {
        if self.sideways { (y, x) } else { (x, y) }
    }
    /// Output vector to layout vector.
    fn vec_in(self, p: Pt) -> Pt {
        let (x, y) = self.swap(p);
        (x, if self.back { -y } else { y })
    }
    /// Left, top, right, bottom.
    fn pad_in(self, [l, t, r, b]: Rect) -> Rect {
        let [l, t, r, b] = if self.sideways { [t, l, b, r] } else { [l, t, r, b] };
        if self.back { [l, b, r, t] } else { [l, t, r, b] }
    }
}

pub fn build<'g>(g: &'g Graph<'g>) -> Scene<'g> {
    let root = g.attrs(g.subs[0].attrs);
    let rankdir = root.get(K::rankdir).unwrap_or("TB");
    let dir =
        Dir { sideways: matches!(rankdir, "LR" | "RL"), back: matches!(rankdir, "BT" | "RL") };
    let inches = |k, default: f64| root.num(k).unwrap_or(default).clamp(0.0, 1e4) * 72.0;
    let nodes: Vec<_> = g.nodes.iter().map(|n| node(g, n, dir)).collect();
    // Either way up, as `rankdir` may turn the node.
    let corners = [(0.3, 0.4), (0.4, 0.3)].map(|(x, y)| [(x, y), (-x, y), (x, -y), (-x, -y)]);
    let round = |n: &NodeArt| {
        let (w, h) = n.size;
        corners.iter().flatten().all(|c| !n.shape.contains(n.size, (c.0 * w, c.1 * h)))
    };
    let mut input = Input {
        nodes: nodes.iter().map(|n| dir.swap(n.size)).collect(),
        round: nodes.iter().map(round).collect(),
        nodesep: inches(K::nodesep, 0.25),
        ranksep: inches(K::ranksep, 0.5),
        splines: match root.val(K::splines).map(|v| &*v.text) {
            Some("" | "none") => Splines::None,
            Some("line" | "false" | "no") => Splines::Line,
            Some("polyline") => Splines::Polyline,
            Some("ortho") => Splines::Ortho,
            _ => Splines::Curved,
        },
        ..Input::default()
    };
    let mut edge_labels = Vec::with_capacity(g.edges.len());
    for e in &g.edges {
        let a = g.attrs(e.attrs);
        let int = |k, default: f64| a.num(k).unwrap_or(default).clamp(0.0, 1e6).round() as i64;
        let label =
            a.val(K::label).and_then(|v| Label::new(v, &a, &edge_names(g, e, &edge_title(g, e))));
        input.edges.push(EdgeIn {
            tail: e.tail as usize,
            head: e.head as usize,
            weight: int(K::weight, 1.0),
            minlen: int(K::minlen, 1.0),
            constraint: a.flag(K::constraint, true),
            tail_port: port(&nodes[e.tail as usize], a.get(K::tailport), dir).0,
            head_port: port(&nodes[e.head as usize], a.get(K::headport), dir).0,
            label: label.as_ref().map(|t| dir.swap((t.size().0 + 2.0, t.size().1 + 2.0))),
        });
        edge_labels.push(label);
    }
    let clusters = add_subgraphs(g, dir, &mut input);
    let mut cluster_names = HashMap::new();
    if root.flag(K::compound, false) {
        cluster_names.extend(clusters.iter().enumerate().map(|(c, x)| (&*g.subs[x.0].name, c)));
    }
    let label = root.val(K::label).and_then(|v| Label::new(v, &root, &[('G', &g.subs[0].name)]));
    Scene { g, input, nodes, edge_labels, clusters, cluster_names, label, dir }
}

fn node<'g>(g: &'g Graph<'g>, n: &Node, dir: Dir) -> NodeArt<'g> {
    static NAME: Val = Val { text: Cow::Borrowed("\\N"), html: false };
    let a = g.attrs(n.attrs);
    let shape = Shape::new(&a);
    let names = [('N', &*n.name), ('G', &*g.subs[0].name)];
    let val = a.val(K::label).unwrap_or(&NAME);
    if shape.form == Form::Record && !val.html {
        let across = !dir.sideways;
        if let Some(mut f) = Field::parse(&val.text, &a, &names, across) {
            let size = shape.size(&a, f.size);
            f.place(centred(size), across);
            return NodeArt { shape, label: Some(Label::Record(f)), size };
        }
    }
    let label = Label::new(val, &a, &names);
    let size = shape.size(&a, label.as_ref().map_or((0.0, 0.0), Label::size));
    NodeArt { shape, label, size }
}

pub fn edge_title(g: &Graph, e: &Edge) -> String {
    let [tail, head] = [e.tail, e.head].map(|n| &*g.nodes[n as usize].name);
    [tail, if g.directed { "->" } else { "--" }, head].concat()
}

/// Escapes in the labels of an edge.
pub fn edge_names<'a>(g: &'a Graph, e: &Edge, title: &'a str) -> [(char, &'a str); 4] {
    let [tail, head] = [e.tail, e.head].map(|n| &*g.nodes[n as usize].name);
    [('T', tail), ('H', head), ('G', &g.subs[0].name), ('E', title)]
}

/// The layout port for `name`, `name:compass` or `compass`, and the area edges end at if it is
/// smaller than the node.
pub fn port(node: &NodeArt, spec: Option<&str>, dir: Dir) -> (Port, Option<Rect>) {
    let Some(spec) = spec else { return (Port::default(), None) };
    let (name, compass) = spec.split_once(':').unwrap_or((spec, ""));
    let cell = match &node.label {
        Some(Label::Record(f)) => f.find(name),
        Some(Label::Html(h)) => h.find(name),
        _ => None,
    };
    let compass = if cell.is_none() && compass.is_empty() { name } else { compass };
    let side: Option<Pt> = match compass {
        "n" => Some((0.0, -1.0)),
        "s" => Some((0.0, 1.0)),
        "e" => Some((1.0, 0.0)),
        "w" => Some((-1.0, 0.0)),
        "ne" => Some((1.0, -1.0)),
        "nw" => Some((-1.0, -1.0)),
        "se" => Some((1.0, 1.0)),
        "sw" => Some((-1.0, 1.0)),
        _ => None,
    };
    let at = match (cell, side) {
        (Some([l, t, r, b]), _) => {
            let (dx, dy) = side.unwrap_or((0.0, 0.0));
            (l + (r - l) / 2.0 * (1.0 + dx), t + (b - t) / 2.0 * (1.0 + dy))
        }
        (None, Some(d)) => node.shape.border(node.size, d),
        _ => (0.0, 0.0),
    };
    let side = side.map(|d| dir.vec_in((d.0 / d.0.hypot(d.1), d.1 / d.0.hypot(d.1))));
    (Port { at: dir.vec_in(at), side }, cell)
}

/// Adds clusters and `rank=...` sets to `input`. Returns the subgraph and label of each cluster.
fn add_subgraphs<'g>(
    g: &'g Graph<'g>,
    dir: Dir,
    input: &mut Input,
) -> Vec<(usize, Option<Label<'g>>)> {
    let mut clusters = vec![];
    // Innermost cluster of each subgraph, which may be the subgraph itself.
    let mut inside: Vec<Option<usize>> = vec![None; g.subs.len()];
    input.cluster_of = vec![None; g.nodes.len()];
    for (i, sub) in g.subs.iter().enumerate().skip(1) {
        let a = g.attrs(sub.attrs);
        let up = inside[sub.parent as usize];
        inside[i] = up;
        if !sub.name.starts_with("cluster") && !a.flag(K::cluster, false) {
            let kind = match a.get(K::rank) {
                Some("same") => RankKind::Same,
                Some("min") => RankKind::Min,
                Some("source") => RankKind::Source,
                Some("max") => RankKind::Max,
                Some("sink") => RankKind::Sink,
                _ => continue,
            };
            input.rank_sets.push((kind, sub.nodes.iter().map(|&n| n as usize).collect()));
            continue;
        }
        // The first cluster to claim a node keeps it, except for clusters nested in that one.
        let c = clusters.len();
        let mut empty = true;
        for &n in &sub.nodes {
            let owner = &mut input.cluster_of[n as usize];
            if *owner == up {
                *owner = Some(c);
                empty = false;
            }
        }
        if empty {
            continue;
        }
        inside[i] = Some(c);
        let label = a.val(K::label).and_then(|v| Label::new(v, &a, &[('G', &sub.name)]));
        let (mx, my) = margin(&a).map_or((8.0, 8.0), |m| (m.0 / 72.0, m.1 / 72.0));
        let mut pad = [mx, my, mx, my];
        let mut min_width = 0.0;
        if let Some(t) = &label {
            pad[if a.get(K::labelloc) == Some("b") { 3 } else { 1 }] += t.size().1 + 8.0;
            if !dir.sideways {
                min_width = t.size().0 + 16.0;
            }
        }
        input.clusters.push(ClusterIn { parent: up, pad: dir.pad_in(pad), min_width });
        clusters.push((i, label));
    }
    clusters
}

impl Scene<'_> {
    /// Moves a layout to output coordinates (y down, origin at the top left), applies `ratio` and
    /// makes room for the graph label.
    pub fn finish(&self, l: &mut Layout) {
        let root = self.g.attrs(self.g.subs[0].attrs);
        let depth = l.size.1;
        let (w, h) = self.dir.swap(l.size);
        let ratio = match root.get(K::ratio) {
            Some("fill") => limit(&root).map(|(w, h, _)| h / w),
            _ => root.num(K::ratio),
        };
        let mut stretch = (1.0, 1.0);
        if let Some(r) = ratio.filter(|r| *r > 0.0 && w > 0.0 && h > 0.0) {
            let k = r * w / h;
            stretch = (f64::max(1.0, 1.0 / k), f64::max(1.0, k));
        }
        l.size = (w * stretch.0, h * stretch.1);
        let mut shift = (0.0, 0.0);
        if let Some(t) = &self.label {
            shift.0 = ((t.size().0 + 16.0 - l.size.0) / 2.0).max(0.0);
            l.size.0 += 2.0 * shift.0;
            l.size.1 += t.size().1 + 8.0;
            if root.get(K::labelloc) == Some("t") {
                shift.1 = t.size().1 + 8.0;
            }
        }
        let out = |p: &mut Pt| {
            let (x, y) = self.dir.swap((p.0, if self.dir.back { depth - p.1 } else { p.1 }));
            *p = (x * stretch.0 + shift.0, y * stretch.1 + shift.1);
        };
        l.nodes.iter_mut().for_each(out);
        l.edges.iter_mut().flatten().for_each(out);
        l.labels.iter_mut().flatten().for_each(out);
        for (p, q) in &mut l.clusters {
            out(p);
            out(q);
            (*p, *q) = ((p.0.min(q.0), p.1.min(q.1)), (p.0.max(q.0), p.1.max(q.1)));
        }
    }
}

/// `size` in points and whether it may also enlarge.
pub fn limit(root: &Attrs) -> Option<(f64, f64, bool)> {
    let (w, h) = root.pair(K::size).filter(|s| s.0 > 0.0 && s.1 > 0.0)?;
    Some((w * 72.0, h * 72.0, root.get(K::size)?.ends_with('!')))
}
