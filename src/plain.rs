//! The `plain` and `dot` output formats. Both count y upwards.
use crate::{
    draw::{Drawing, Num},
    parse::{Attrs, Graph, K, List, Val, bare},
    types::Pt,
};
use std::{borrow::Cow, fmt::Write};

/// Five significant digits, and at least three decimals in large drawings.
fn n(x: f64) -> Num {
    let places = 4.0 - x.abs().max(1e-9).log10().floor();
    Num(x, places.clamp(3.0, 9.0) as i32)
}

/// A DOT id, quoted if need be.
fn id(s: &str) -> Cow<'_, str> {
    if bare(s) { s.into() } else { format!("\"{}\"", s.replace('"', "\\\"")).into() }
}

fn value<'a>(v: &'a Val) -> Cow<'a, str> {
    if v.html { format!("<{}>", v.text).into() } else { id(&v.text) }
}

/// Inches, in the documented field order.
pub fn plain(d: &Drawing, out: &mut String) {
    let (s, l) = (d.scene, &d.layout);
    let [left, top, right, bottom] = d.area;
    let pair = |(x, y): Pt| format!("{} {}", n(x / 72.0), n(y / 72.0));
    let point = |p: Pt| pair((p.0 - left, bottom - p.1));
    let word = |a: &Attrs, k, default| id(a.get(k).unwrap_or(default)).into_owned();
    let _ = writeln!(out, "graph 1 {}", pair((right - left, bottom - top)));
    for (i, node) in s.g.nodes.iter().enumerate() {
        let a = Attrs::new(&node.attrs);
        let label = a.val(K::label).filter(|v| v.text != "\\N");
        let _ = writeln!(
            out,
            "node {} {} {} {} {} {} {} {}",
            id(&node.name),
            point(l.nodes[i]),
            pair(s.nodes[i].size),
            label.map_or(id(&node.name), value),
            word(&a, K::style, "solid"),
            word(&a, K::shape, "ellipse"),
            word(&a, K::color, "black"),
            word(&a, K::fillcolor, "lightgrey"),
        );
    }
    for (i, e) in s.g.edges.iter().enumerate() {
        let a = Attrs::new(&e.attrs);
        let [tail, head] = [e.tail, e.head].map(|n| id(&s.g.nodes[n as usize].name));
        let points = d.edges[i].as_ref().map_or(&[][..], |d| &d.points);
        let _ = write!(out, "edge {tail} {head} {}", points.len());
        for &p in points {
            let _ = write!(out, " {}", point(p));
        }
        if let (Some(p), Some(v)) = (l.labels[i], a.val(K::label)) {
            let _ = write!(out, " {} {}", value(v), point(p));
        }
        let (style, color) = (word(&a, K::style, "solid"), word(&a, K::color, "black"));
        let _ = writeln!(out, " {style} {color}");
    }
    out.push_str("stop\n");
}

/// DOT again, with positions added.
pub fn dot(d: &Drawing, out: &mut String) {
    let (s, l, g) = (d.scene, &d.layout, d.scene.g);
    let [left, top, right, bottom] = d.area;
    let point = |p: Pt| format!("{},{}", n(p.0 - left), n(bottom - p.1));
    let bb = |(p, q): (Pt, Pt)| ("bb", format!("{},{}", point((p.0, q.1)), point((q.0, p.1))));
    out.push_str(if g.strict { "strict " } else { "" });
    let kind = if g.directed { "digraph" } else { "graph" };
    open(out, g, 0, kind, &[bb(((left, top), (right, bottom)))]);
    for (i, node) in g.nodes.iter().enumerate() {
        let (w, h) = s.nodes[i].size;
        let [w, h] = [w, h].map(|x| n(x / 72.0).to_string());
        let new = [("height", h), ("pos", point(l.nodes[i])), ("width", w)];
        let _ = write!(out, "\t{}", id(&node.name));
        attrs(out, g, &node.attrs, &new);
    }

    // Subgraphs nested as in the source; an index past the end closes one.
    let mut kids = vec![vec![]; g.subs.len()];
    for (i, sub) in g.subs.iter().enumerate().skip(1).rev() {
        kids[sub.parent as usize].push(i);
    }
    let mut todo = kids[0].clone();
    while let Some(i) = todo.pop() {
        let Some(sub) = g.subs.get(i) else {
            out.push_str("\t}\n");
            continue;
        };
        let cluster = s.clusters.binary_search_by_key(&i, |c| c.0);
        let new: Vec<_> = cluster.iter().map(|&c| bb(l.clusters[c])).collect();
        open(out, g, i, "\tsubgraph", &new);
        for &n in &sub.nodes {
            let _ = writeln!(out, "\t{};", id(&g.nodes[n as usize].name));
        }
        todo.push(usize::MAX);
        todo.extend(&kids[i]);
    }

    for (i, e) in g.edges.iter().enumerate() {
        let [tail, head] = [e.tail, e.head].map(|n| id(&g.nodes[n as usize].name));
        let _ = write!(out, "\t{tail} {} {head}", if g.directed { "->" } else { "--" });
        let mut new = vec![];
        if let Some(d) = &d.edges[i] {
            let mut pos = vec![];
            let [tail, head] = d.ends;
            if tail != d.points[0] {
                pos.push(format!("s,{}", point(tail)));
            }
            if head != d.points[d.points.len() - 1] {
                pos.push(format!("e,{}", point(head)));
            }
            pos.extend(d.points.iter().map(|&p| point(p)));
            new.push(("pos", pos.join(" ")));
        }
        new.extend(l.labels[i].map(|p| ("lp", point(p))));
        attrs(out, g, &e.attrs, &new);
    }
    out.push_str("}\n");
}

/// The start of a graph or subgraph.
fn open(out: &mut String, g: &Graph, sub: usize, kind: &str, new: &[(&str, String)]) {
    let sub = &g.subs[sub];
    let name = if sub.name.is_empty() { "".into() } else { id(&sub.name) + " " };
    let _ = write!(out, "{kind} {name}{{\n\tgraph");
    attrs(out, g, &sub.attrs, new);
}

/// ` [a=b, ...];`, with `new` values taking the place of old ones.
fn attrs(out: &mut String, g: &Graph, list: &List, new: &[(&str, String)]) {
    let mut seen: Vec<&str> = new.iter().map(|n| n.0).collect();
    let mut parts: Vec<_> = new.iter().map(|(k, v)| format!("{k}=\"{v}\"")).collect();
    for (k, v) in g.all(list) {
        if !seen.contains(&k) {
            seen.push(k);
            parts.push(format!("{}={}", id(k), value(v)));
        }
    }
    let _ = writeln!(out, " [{}];", parts.join(", "));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse::parse, scene::build, types::Layout};

    #[test]
    fn formats() {
        let src = "digraph{rankdir=BT; subgraph cluster_x{a} a->\"b c\"[label=l style=bold]; \"b c\"[shape=box]}";
        let g = parse(src, &[]).remove(0).unwrap();
        let s = build(&g);
        let l = Layout {
            nodes: vec![(27.0, 18.0), (27.0, 126.0)],
            edges: vec![vec![(27.0, 18.0), (27.0, 54.0), (27.0, 90.0), (27.0, 126.0)]],
            labels: vec![Some((36.0, 72.0))],
            clusters: vec![((0.0, 0.0), (54.0, 36.0))],
            size: (54.0, 144.0),
        };
        let d = s.finish(l);
        let mut out = String::new();
        plain(&d, &mut out);
        let want = "graph 1 0.75 2\n\
            node a 0.375 0.25 0.75 0.5 a solid ellipse black lightgrey\n\
            node \"b c\" 0.375 1.75 0.75 0.5 \"b c\" solid box black lightgrey\n\
            edge a \"b c\" 4 0.375 0.5 0.375 0.78704 0.375 1.0741 0.375 1.3611 l 0.5 1 bold black\n\
            stop\n";
        assert_eq!(out, want);

        out.clear();
        dot(&d, &mut out);
        assert!(out.contains("e,27,108 27,36"), "{out}");
        assert!(out.contains("bb=\"0,0,54,36\""), "{out}");
        assert_eq!(parse(&out, &[])[0].as_ref().unwrap().nodes.len(), 2);
    }
}
