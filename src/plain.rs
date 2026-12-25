//! The `plain` and `dot` output formats. Both count y upwards.
use crate::{
    draw::{edge, number},
    parse::{Attrs, Graph, K, Val, bare},
    scene::Scene,
    types::{Layout, Pt},
};
use std::fmt::Write;

/// Appends `x` with five significant digits, and at least three decimals in large drawings.
fn num(out: &mut String, x: f64) {
    let places = 4.0 - x.abs().max(1e-9).log10().floor();
    number(out, x, places.clamp(3.0, 9.0) as i32);
}

/// Appends a DOT id, quoted if need be.
fn id(out: &mut String, s: &str) {
    if bare(s) {
        out.push_str(s);
    } else {
        let _ = write!(out, "\"{}\"", s.replace('"', "\\\""));
    }
}

fn value(out: &mut String, v: &Val) {
    if v.html {
        let _ = write!(out, "<{}>", v.text);
    } else {
        id(out, &v.text);
    }
}

/// Inches, in the documented field order.
pub fn plain(s: &Scene, l: &Layout, out: &mut String) {
    let word = |out: &mut String, a: &Attrs, k: K, default: &str| {
        out.push(' ');
        id(out, a.get(k).unwrap_or(default));
    };
    let numbers = |out: &mut String, numbers: &[f64]| {
        for x in numbers {
            out.push(' ');
            num(out, x / 72.0);
        }
    };
    let point = |out: &mut String, p: Pt| numbers(out, &[p.0, l.size.1 - p.1]);
    out.push_str("graph 1");
    numbers(out, &[l.size.0, l.size.1]);
    for (i, n) in s.g.nodes.iter().enumerate() {
        let a = s.g.attrs(n.attrs);
        out.push_str("\nnode ");
        id(out, &n.name);
        point(out, l.nodes[i]);
        numbers(out, &[s.nodes[i].size.0, s.nodes[i].size.1]);
        out.push(' ');
        match a.val(K::label) {
            Some(v) if v.text != "\\N" => value(out, v),
            _ => id(out, &n.name),
        }
        word(out, &a, K::style, "solid");
        word(out, &a, K::shape, "ellipse");
        word(out, &a, K::color, "black");
        word(out, &a, K::fillcolor, "lightgrey");
    }
    for (i, e) in s.g.edges.iter().enumerate() {
        let a = s.g.attrs(e.attrs);
        out.push_str("\nedge ");
        id(out, &s.g.nodes[e.tail as usize].name);
        out.push(' ');
        id(out, &s.g.nodes[e.head as usize].name);
        let points = edge(s, l, i, &a).map_or(vec![], |d| d.points);
        let _ = write!(out, " {}", points.len());
        points.iter().for_each(|&p| point(out, p));
        if let (Some(p), Some(v)) = (l.labels[i], a.val(K::label)) {
            out.push(' ');
            value(out, v);
            point(out, p);
        }
        word(out, &a, K::style, "solid");
        word(out, &a, K::color, "black");
    }
    out.push_str("\nstop\n");
}

/// DOT again, with positions added.
pub fn dot(s: &Scene, l: &Layout, out: &mut String) {
    let g = s.g;
    let show = |x: f64| {
        let mut t = String::new();
        num(&mut t, x);
        t
    };
    let point = |p: Pt| show(p.0) + "," + &show(l.size.1 - p.1);
    let bb = |p: Pt, q: Pt| ("bb", point((p.0, q.1)) + "," + &point((q.0, p.1)));
    out.push_str(if g.strict { "strict " } else { "" });
    open(out, g, 0, if g.directed { "digraph" } else { "graph" }, &[bb((0.0, 0.0), l.size)]);
    for (n, (art, &at)) in g.nodes.iter().zip(s.nodes.iter().zip(&l.nodes)) {
        out.push('\t');
        id(out, &n.name);
        let (w, h) = art.size;
        let new = [("height", show(h / 72.0)), ("pos", point(at)), ("width", show(w / 72.0))];
        attrs(out, g, n.attrs, &new);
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
        let cluster = s.clusters.binary_search_by_key(&i, |c| c.0).ok();
        let new: Vec<_> =
            cluster.map(|c| bb(l.clusters[c].0, l.clusters[c].1)).into_iter().collect();
        open(out, g, i, "\tsubgraph", &new);
        for &n in &sub.nodes {
            out.push('\t');
            id(out, &g.nodes[n as usize].name);
            out.push_str(";\n");
        }
        todo.push(usize::MAX);
        todo.extend(&kids[i]);
    }

    for (i, e) in g.edges.iter().enumerate() {
        out.push('\t');
        id(out, &g.nodes[e.tail as usize].name);
        out.push_str(if g.directed { " -> " } else { " -- " });
        id(out, &g.nodes[e.head as usize].name);
        let mut new = vec![];
        if let Some(d) = edge(s, l, i, &g.attrs(e.attrs)) {
            let mut pos: Vec<_> = d.points.iter().map(|&p| point(p)).collect();
            let [tail, head] = d.ends.map(|e| e.0);
            if head != d.points[d.points.len() - 1] {
                pos.insert(0, "e,".to_string() + &point(head));
            }
            if tail != d.points[0] {
                pos.insert(0, "s,".to_string() + &point(tail));
            }
            new.push(("pos", pos.join(" ")));
        }
        if let Some(p) = l.labels[i] {
            new.push(("lp", point(p)));
        }
        attrs(out, g, e.attrs, &new);
    }
    out.push_str("}\n");
}

/// The start of a graph or subgraph.
fn open(out: &mut String, g: &Graph, sub: usize, kind: &str, new: &[(&str, String)]) {
    let sub = &g.subs[sub];
    let _ = write!(out, "{kind} ");
    if !sub.name.is_empty() {
        id(out, &sub.name);
        out.push(' ');
    }
    out.push_str("{\n\tgraph");
    attrs(out, g, sub.attrs, new);
}

/// ` [a=b, ...];`, with `new` values taking the place of old ones.
fn attrs(out: &mut String, g: &Graph, head: u32, new: &[(&str, String)]) {
    let mut seen: Vec<&str> = new.iter().map(|n| n.0).collect();
    out.push_str(" [");
    for (k, v) in new {
        let _ = write!(out, "{k}=\"{v}\", ");
    }
    for (k, v) in g.all_attrs(head) {
        if !seen.contains(&k) {
            seen.push(k);
            id(out, k);
            out.push('=');
            value(out, v);
            out.push_str(", ");
        }
    }
    if out.ends_with(", ") {
        out.truncate(out.len() - 2);
    }
    out.push_str("];\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse::parse, scene::build};

    #[test]
    fn formats() {
        let src = "digraph{rankdir=BT; subgraph cluster_x{a} a->\"b c\"[label=l style=bold]; \"b c\"[shape=box]}";
        let graphs = parse(src, &[]).unwrap();
        let s = build(&graphs[0]);
        let mut l = Layout {
            nodes: vec![(27.0, 18.0), (27.0, 126.0)],
            edges: vec![vec![(27.0, 18.0), (27.0, 54.0), (27.0, 90.0), (27.0, 126.0)]],
            labels: vec![Some((36.0, 72.0))],
            clusters: vec![((0.0, 0.0), (54.0, 36.0))],
            size: (54.0, 144.0),
        };
        s.finish(&mut l);
        let mut out = String::new();
        plain(&s, &l, &mut out);
        let want = "graph 1 0.75 2\n\
            node a 0.375 0.25 0.75 0.5 a solid ellipse black lightgrey\n\
            node \"b c\" 0.375 1.75 0.75 0.5 \"b c\" solid box black lightgrey\n\
            edge a \"b c\" 4 0.375 0.5 0.375 0.78704 0.375 1.0741 0.375 1.3611 l 0.5 1 bold black\n\
            stop\n";
        assert_eq!(out, want);

        out.clear();
        dot(&s, &l, &mut out);
        assert!(out.contains("e,27,108 27,36"), "{out}");
        assert!(out.contains("bb=\"0,0,54,36\""), "{out}");
        assert_eq!(parse(&out, &[]).unwrap()[0].nodes.len(), 2);
    }
}
