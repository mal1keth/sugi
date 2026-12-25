//! Turns a parsed graph into layout input, and a layout into output coordinates.
use crate::{
    html::Html,
    parse::{Attrs, Graph, K, Val, truthy},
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
    pub fn new(v: Option<&'g Val<'g>>, font: Font<'g>, names: Names) -> Option<Label<'g>> {
        let v = v.filter(|v| !v.text.is_empty())?;
        if !v.html {
            return Some(Label::Text(Text::new(&v.text, font, names)));
        }
        let mut h = Html::new(&v.text, font);
        let (x, y) = (h.size().0 / 2.0, h.size().1 / 2.0);
        h.place([-x, -y, x, y]);
        Some(Label::Html(h))
    }

    pub fn size(&self) -> Pt {
        match self {
            Label::Text(t) => t.size,
            Label::Record(f) => f.size(),
            Label::Html(h) => h.size(),
        }
    }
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

/// `rankdir`. The layout always runs top to bottom.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dir {
    TB,
    BT,
    LR,
    RL,
}

impl Dir {
    pub fn sideways(self) -> bool {
        matches!(self, Dir::LR | Dir::RL)
    }
    /// Output vector to layout vector.
    fn vec_in(self, (x, y): Pt) -> Pt {
        match self {
            Dir::TB => (x, y),
            Dir::BT => (x, -y),
            Dir::LR => (y, x),
            Dir::RL => (y, -x),
        }
    }
    fn size_in(self, (w, h): Pt) -> Pt {
        if self.sideways() { (h, w) } else { (w, h) }
    }
    /// Left, top, right, bottom.
    fn pad_in(self, [l, t, r, b]: [f64; 4]) -> [f64; 4] {
        match self {
            Dir::TB => [l, t, r, b],
            Dir::BT => [l, b, r, t],
            Dir::LR => [t, l, b, r],
            Dir::RL => [t, r, b, l],
        }
    }
    /// Layout point to output point; `h` is the height of the layout.
    fn out(self, h: f64, (x, y): Pt) -> Pt {
        match self {
            Dir::TB => (x, y),
            Dir::BT => (x, h - y),
            Dir::LR => (y, x),
            Dir::RL => (h - y, x),
        }
    }
}

pub fn build<'g>(g: &'g Graph<'g>) -> Scene<'g> {
    let root = g.attrs(g.subs[0].attrs);
    let dir = match root.get(K::rankdir) {
        Some("LR") => Dir::LR,
        Some("RL") => Dir::RL,
        Some("BT") => Dir::BT,
        _ => Dir::TB,
    };
    let inches = |k, default: f64| root.num(k).unwrap_or(default).clamp(0.0, 1e4) * 72.0;
    let splines = match root.val(K::splines).map(|v| &*v.text) {
        Some("" | "none") => Splines::None,
        Some("line" | "false" | "no") => Splines::Line,
        Some("polyline") => Splines::Polyline,
        Some("ortho") => Splines::Ortho,
        _ => Splines::Curved,
    };
    let mut input = Input {
        nodesep: inches(K::nodesep, 0.25),
        // Accepts "0.5 equally".
        ranksep: match root.get(K::ranksep).and_then(|s| s.split_whitespace().next()?.parse().ok())
        {
            Some(x) => f64::clamp(x, 0.0, 1e4) * 72.0,
            None => 36.0,
        },
        splines,
        ..Input::default()
    };

    let nodes: Vec<_> = (0..g.nodes.len()).map(|n| node(g, n, dir)).collect();
    input.nodes = nodes.iter().map(|n| dir.size_in(n.size)).collect();
    // Either way up, as `rankdir` may turn the node.
    let corners = [(0.3, 0.4), (0.4, 0.3)].map(|(x, y)| [(x, y), (-x, y), (x, -y), (-x, -y)]);
    let round = |n: &NodeArt| {
        let (w, h) = n.size;
        corners.iter().flatten().all(|c| !n.shape.contains(n.size, (c.0 * w, c.1 * h)))
    };
    input.round = nodes.iter().map(round).collect();
    let mut edge_labels = Vec::with_capacity(g.edges.len());
    for (i, e) in g.edges.iter().enumerate() {
        let a = g.attrs(e.attrs);
        let text = Label::new(a.val(K::label), Font::new(&a), &edge_names(g, i));
        let int = |k, default: f64| a.num(k).unwrap_or(default).clamp(0.0, 1e6).round() as i64;
        input.edges.push(EdgeIn {
            tail: e.tail as usize,
            head: e.head as usize,
            weight: int(K::weight, 1.0),
            minlen: int(K::minlen, 1.0),
            constraint: a.flag(K::constraint, true),
            tail_port: port(&nodes[e.tail as usize], a.get(K::tailport), dir).0,
            head_port: port(&nodes[e.head as usize], a.get(K::headport), dir).0,
            label: text.as_ref().map(|t| dir.size_in((t.size().0 + 2.0, t.size().1 + 2.0))),
        });
        edge_labels.push(text);
    }

    let mut scene = Scene {
        g,
        input,
        nodes,
        edge_labels,
        clusters: vec![],
        cluster_names: HashMap::new(),
        label: None,
        dir,
    };
    scene.label = Label::new(root.val(K::label), Font::new(&root), &sub_names(g, 0));
    scene.add_subgraphs();
    if root.flag(K::compound, false) {
        let names = scene.clusters.iter().enumerate().map(|(c, x)| (&*g.subs[x.0].name, c));
        scene.cluster_names = names.collect();
    }
    scene
}

pub fn is_cluster(name: &str, a: &Attrs) -> bool {
    name.starts_with("cluster") || a.get(K::cluster).is_some_and(truthy)
}

/// Escapes for subgraph `s`.
pub fn sub_names<'g>(g: &'g Graph, s: usize) -> impl Fn(char) -> Option<String> + 'g {
    move |c| (c == 'G').then(|| g.subs[s].name.to_string())
}

pub fn node_names<'g>(g: &'g Graph, n: usize) -> impl Fn(char) -> Option<String> + 'g {
    move |c| match c {
        'N' => Some(g.nodes[n].name.to_string()),
        'G' => Some(g.subs[0].name.to_string()),
        _ => None,
    }
}

pub fn edge_names<'g>(g: &'g Graph, e: usize) -> impl Fn(char) -> Option<String> + 'g {
    let (t, h) = (g.edges[e].tail as usize, g.edges[e].head as usize);
    move |c| match c {
        'T' => Some(g.nodes[t].name.to_string()),
        'H' => Some(g.nodes[h].name.to_string()),
        'G' => Some(g.subs[0].name.to_string()),
        'E' => Some(edge_title(g, e)),
        _ => None,
    }
}

pub fn edge_title(g: &Graph, e: usize) -> String {
    let name = |n: u32| &g.nodes[n as usize].name;
    let op = if g.directed { "->" } else { "--" };
    format!("{}{op}{}", name(g.edges[e].tail), name(g.edges[e].head))
}

fn node<'g>(g: &'g Graph<'g>, n: usize, dir: Dir) -> NodeArt<'g> {
    let a = g.attrs(g.nodes[n].attrs);
    let shape = Shape::new(&a);
    let font = Font::new(&a);
    let names = node_names(g, n);
    static NAME: Val = Val { text: Cow::Borrowed("\\N"), html: false };
    let val = a.val(K::label).unwrap_or(&NAME);
    if let (Form::Record | Form::Mrecord, false) = (&shape.form, val.html) {
        let across = !dir.sideways();
        if let Some(mut f) = Field::parse(&val.text, font, &names, &a, across) {
            let size = shape.size(&a, f.size());
            let (x, y) = (size.0 / 2.0, size.1 / 2.0);
            f.place([-x, -y, x, y], across);
            return NodeArt { shape, label: Some(Label::Record(f)), size };
        }
    }
    let label = Label::new(Some(val), font, &names);
    let size = shape.size(&a, label.as_ref().map_or((0.0, 0.0), Label::size));
    NodeArt { shape, label, size }
}

/// The layout port for `name`, `name:compass` or `compass`, and the area edges end at if it is
/// smaller than the node.
pub fn port(node: &NodeArt, spec: Option<&str>, dir: Dir) -> (Port, Option<Rect>) {
    let Some(spec) = spec else { return (Port::default(), None) };
    let find = |name: &str| match &node.label {
        Some(Label::Record(f)) => f.find(name),
        Some(Label::Html(h)) => h.find(name),
        _ => None,
    };
    let (name, compass) = spec.split_once(':').unwrap_or((spec, ""));
    let cell = find(name);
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
        (Some(r), _) => {
            let (dx, dy) = side.unwrap_or((0.0, 0.0));
            let (rx, ry) = ((r[2] - r[0]) / 2.0, (r[3] - r[1]) / 2.0);
            (r[0] + rx * (1.0 + dx), r[1] + ry * (1.0 + dy))
        }
        (None, Some(d)) => node.shape.border(node.size, d),
        _ => (0.0, 0.0),
    };
    let side = side.map(|d| dir.vec_in((d.0 / d.0.hypot(d.1), d.1 / d.0.hypot(d.1))));
    (Port { at: dir.vec_in(at), side }, cell)
}

impl<'g> Scene<'g> {
    /// Clusters and `rank=...` sets.
    fn add_subgraphs(&mut self) {
        let g = self.g;
        // Cluster of each subgraph: its own if it is one, else that of its parent.
        let mut inside: Vec<Option<usize>> = vec![None; g.subs.len()];
        self.input.cluster_of = vec![None; g.nodes.len()];
        let mut used = vec![];
        for (i, sub) in g.subs.iter().enumerate().skip(1) {
            let a = g.attrs(sub.attrs);
            let up = inside[sub.parent as usize];
            inside[i] = up;
            if !is_cluster(&sub.name, &a) {
                let kind = match a.get(K::rank) {
                    Some("same") => RankKind::Same,
                    Some("min") => RankKind::Min,
                    Some("source") => RankKind::Source,
                    Some("max") => RankKind::Max,
                    Some("sink") => RankKind::Sink,
                    _ => continue,
                };
                let set = sub.nodes.iter().map(|&n| n as usize).collect();
                self.input.rank_sets.push((kind, set));
                continue;
            }
            let c = self.clusters.len();
            // The first cluster to claim a node keeps it, except for clusters nested in that one.
            for &n in &sub.nodes {
                let owner = &mut self.input.cluster_of[n as usize];
                if *owner == up {
                    *owner = Some(c);
                }
            }
            inside[i] = Some(c);
            let text = Label::new(a.val(K::label), Font::new(&a), &sub_names(g, i));
            let (mx, my) = margin(&a).map_or((8.0, 8.0), |m| (m.0 / 72.0, m.1 / 72.0));
            let mut pad = [mx, my, mx, my];
            let mut min_width = 0.0;
            if let Some(t) = &text {
                pad[if a.get(K::labelloc) == Some("b") { 3 } else { 1 }] += t.size().1 + 8.0;
                if !self.dir.sideways() {
                    min_width = t.size().0 + 16.0;
                }
            }
            self.clusters.push((i, text));
            self.input.clusters.push(ClusterIn {
                parent: up,
                pad: self.dir.pad_in(pad),
                min_width,
            });
            used.push(false);
        }
        self.drop_empty_clusters(used);
    }

    fn drop_empty_clusters(&mut self, mut used: Vec<bool>) {
        self.input.cluster_of.iter().flatten().for_each(|&c| used[c] = true);
        for c in (0..used.len()).rev() {
            if let (true, Some(p)) = (used[c], self.input.clusters[c].parent) {
                used[p] = true;
            }
        }
        let mut next = 0;
        let index: Vec<usize> = used.iter().map(|&u| (next, next += u as usize).0).collect();
        let parents = self.input.clusters.iter_mut().map(|c| &mut c.parent);
        for c in self.input.cluster_of.iter_mut().chain(parents).flatten() {
            *c = index[*c];
        }
        let mut keep = used.iter();
        self.clusters.retain(|_| *keep.next().unwrap());
        let mut keep = used.iter();
        self.input.clusters.retain(|_| *keep.next().unwrap());
    }

    /// Moves a layout to output coordinates (y down, origin at the top left) and applies `ratio`.
    /// Returns the size of the drawing including the graph label.
    pub fn finish(&self, l: &mut Layout) {
        let h = l.size.1;
        let root = self.g.attrs(self.g.subs[0].attrs);
        let (w0, h0) = self.dir.size_in(l.size);
        let aspect = match root.get(K::ratio) {
            Some("fill") => limit(&root).map(|(w, h, _)| h / w),
            _ => root.num(K::ratio),
        };
        let stretch = match aspect {
            Some(r) if r > 0.0 && w0 > 0.0 && h0 > 0.0 => {
                let k = r * w0 / h0;
                if k > 1.0 { (1.0, k) } else { (1.0 / k, 1.0) }
            }
            _ => (1.0, 1.0),
        };
        let mut size = (w0 * stretch.0, h0 * stretch.1);
        let mut shift = (0.0, 0.0);
        if let Some(t) = &self.label {
            shift.0 = ((t.size().0 + 16.0 - size.0) / 2.0).max(0.0);
            size.0 += 2.0 * shift.0;
            if root.get(K::labelloc) == Some("t") {
                shift.1 = t.size().1 + 8.0;
            }
            size.1 += t.size().1 + 8.0;
        }
        let out = |p: Pt| {
            let p = self.dir.out(h, p);
            (p.0 * stretch.0 + shift.0, p.1 * stretch.1 + shift.1)
        };
        l.nodes.iter_mut().for_each(|p| *p = out(*p));
        l.edges.iter_mut().flatten().for_each(|p| *p = out(*p));
        l.labels.iter_mut().flatten().for_each(|p| *p = out(*p));
        for (a, b) in &mut l.clusters {
            let (p, q) = (out(*a), out(*b));
            *a = (p.0.min(q.0), p.1.min(q.1));
            *b = (p.0.max(q.0), p.1.max(q.1));
        }
        l.size = size;
    }
}

/// `size` in points and whether it may also enlarge.
pub fn limit(root: &Attrs) -> Option<(f64, f64, bool)> {
    let s = root.get(K::size)?;
    let mut parts = s.trim_end_matches('!').split(',').map(|x| x.trim().parse::<f64>().ok());
    let w = parts.next()??;
    let h = parts.next().flatten().unwrap_or(w);
    (w > 0.0 && h > 0.0).then_some((w * 72.0, h * 72.0, s.ends_with('!')))
}
