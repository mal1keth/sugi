//! SVG output, with the group, class and title structure other dot tools expect.
use crate::{
    draw::{edge, number},
    parse::{Attrs, K},
    scene::{Label, NodeArt, Scene, edge_names, edge_title, limit},
    shape::{Field, Form, Mark, Rect},
    text::{Names, Text, plain},
    types::{Layout, Pt},
};
use std::{borrow::Cow, fmt::Write};

fn num(out: &mut String, x: f64) {
    number(out, x, 2);
}

fn pt(out: &mut String, p: Pt) {
    num(out, p.0);
    out.push(',');
    num(out, p.1);
}

/// Appends ` name="x"`.
fn attr(out: &mut String, name: &str, x: f64) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    num(out, x);
    out.push('"');
}

fn escape(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' | ' '.. => out.push(c),
            // XML has no way to write other control characters.
            _ => (),
        }
    }
}

/// Appends ` name="color"`, plus the opacity if it has one. Of a list the first colour
/// counts; an empty one is none.
fn paint(out: &mut String, name: &str, color: &str) {
    let c = color.split([':', ';']).next().unwrap_or("").trim();
    // `/scheme/name`.
    let c = c.rsplit('/').next().unwrap_or("");
    let mut opacity = None;
    let numbers: Vec<f64> = c.split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
    let gray: Option<u32> =
        c.strip_prefix("gray").or(c.strip_prefix("grey")).and_then(|n| n.parse().ok());
    let c: Cow<str> = if c.starts_with('#') && c.len() == 9 && c.is_ascii() {
        opacity = u8::from_str_radix(&c[7..], 16).ok();
        c[..7].into()
    } else if let [h, s, v] = numbers[..] {
        hsv(h, s, v).into()
    } else if c.is_empty() || c == "transparent" {
        "none".into()
    } else if let Some(percent) = gray {
        hsv(0.0, 0.0, percent as f64 / 100.0).into()
    } else if c.starts_with('#') {
        c.into()
    } else {
        // SVG does not know the shades of X11 such as `red3`.
        c.trim_end_matches(|x: char| x.is_ascii_digit()).into()
    };
    let _ = write!(out, " {name}=\"");
    escape(out, &c);
    out.push('"');
    if let Some(a) = opacity {
        let _ = write!(out, " {name}-opacity=\"{:.3}\"", a as f64 / 255.0);
    }
}

fn hsv(h: f64, s: f64, v: f64) -> String {
    let (h, s, v) = (h.clamp(0.0, 1.0) * 6.0, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    let channel = |n: f64| {
        let k = (n + h) % 6.0;
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0) as u8
    };
    format!("#{:02x}{:02x}{:02x}", channel(5.0), channel(3.0), channel(1.0))
}

/// Fill and stroke attributes; an empty colour means none.
pub fn pen(fill: &str, stroke: &str, width: f64, dash: &str) -> String {
    let mut out = String::new();
    paint(&mut out, "fill", fill);
    paint(&mut out, "stroke", stroke);
    if width != 1.0 {
        attr(&mut out, "stroke-width", width);
    }
    if !dash.is_empty() {
        let _ = write!(out, " stroke-dasharray=\"{dash}\"");
    }
    out
}

struct Style {
    filled: bool,
    rounded: bool,
    invisible: bool,
    dash: &'static str,
    width: f64,
}

impl Style {
    fn new(a: &Attrs) -> Style {
        let rounded = a.get(K::shape) == Some("Mrecord");
        let mut s = Style { filled: false, rounded, invisible: false, dash: "", width: 1.0 };
        for word in a.get(K::style).unwrap_or("").split(',') {
            match word.trim() {
                "filled" | "radial" | "striped" | "wedged" => s.filled = true,
                "rounded" => s.rounded = true,
                "invis" | "invisible" => s.invisible = true,
                "dashed" => s.dash = "5,2",
                "dotted" => s.dash = "1,5",
                "bold" => s.width = 2.0,
                w => {
                    let arg = w.strip_prefix("setlinewidth(").and_then(|w| w.strip_suffix(')'));
                    s.width = arg.and_then(|w| w.parse().ok()).unwrap_or(s.width);
                }
            }
        }
        s.width = a.num(K::penwidth).unwrap_or(s.width).max(0.0);
        s
    }

    fn pen(&self, fill: &str, stroke: &str) -> String {
        pen(fill, stroke, self.width, self.dash)
    }
}

/// A `polygon` or `polyline`.
fn poly(out: &mut String, tag: &str, pen: &str, points: impl IntoIterator<Item = Pt>) {
    let _ = write!(out, "<{tag}{pen} points=\"");
    for p in points {
        pt(out, p);
        out.push(' ');
    }
    out.pop();
    out.push_str("\"/>\n");
}

fn line(out: &mut String, pen: &str, a: Pt, b: Pt) {
    poly(out, "polyline", pen, [a, b]);
}

fn ellipse(out: &mut String, pen: &str, c: Pt, rx: f64, ry: f64) {
    let _ = write!(out, "<ellipse{pen}");
    for (name, x) in [("cx", c.0), ("cy", c.1), ("rx", rx), ("ry", ry)] {
        attr(out, name, x);
    }
    out.push_str("/>\n");
}

/// A path of commands, each followed by a point.
fn path<'a>(out: &mut String, pen: &str, steps: impl IntoIterator<Item = (&'a str, Pt)>) {
    let _ = write!(out, "<path{pen} d=\"");
    for (command, p) in steps {
        out.push_str(command);
        pt(out, p);
    }
    out.push_str("\"/>\n");
}

pub fn rect(out: &mut String, pen: &str, [l, t, r, b]: Rect, rounded: bool) {
    if !rounded {
        return poly(out, "polygon", pen, [(l, t), (r, t), (r, b), (l, b)]);
    }
    let k = 12f64.min((r - l) / 3.0).min((b - t) / 3.0);
    let _ = write!(out, "<path{pen} d=\"M");
    pt(out, (l + k, t));
    for (to, corner, end) in [
        ((r - k, t), (r, t), (r, t + k)),
        ((r, b - k), (r, b), (r - k, b)),
        ((l + k, b), (l, b), (l, b - k)),
        ((l, t + k), (l, t), (l + k, t)),
    ] {
        for (command, p) in [("L", to), ("Q", corner), (" ", end)] {
            out.push_str(command);
            pt(out, p);
        }
    }
    out.push_str("z\"/>\n");
}

/// Draws the lines centred on `at`; left and right aligned ones move `half` to the side.
pub fn text(out: &mut String, t: &Text, at: Pt, half: f64) {
    let f = &t.font;
    let mut y = at.1 - t.size.1 / 2.0 + f.height() / 2.0 + f.size * 0.33;
    for l in &t.lines {
        let (anchor, x) = match l.align {
            'l' => ("start", at.0 - half),
            'r' => ("end", at.0 + half),
            _ => ("middle", at.0),
        };
        if !l.text.is_empty() {
            let _ = write!(out, "<text xml:space=\"preserve\" text-anchor=\"{anchor}\"");
            attr(out, "x", x);
            attr(out, "y", y);
            out.push_str(" font-family=\"");
            escape(out, f.name);
            out.push('"');
            attr(out, "font-size", f.size);
            out.push_str(if f.bold { " font-weight=\"bold\"" } else { "" });
            out.push_str(if f.italic { " font-style=\"italic\"" } else { "" });
            out.push_str(if f.underline { " text-decoration=\"underline\"" } else { "" });
            if f.color != "black" {
                paint(out, "fill", f.color);
            }
            out.push('>');
            escape(out, &l.text);
            out.push_str("</text>\n");
        }
        y += f.height();
    }
}

fn draw_label(out: &mut String, l: &Label, at: Pt, half: f64, pen: &str) {
    match l {
        Label::Text(t) => text(out, t, at, half.max(t.size.0 / 2.0)),
        Label::Record(f) => record(out, f, at, pen),
        Label::Html(h) => h.draw(out, at),
    }
}

/// The label at the top or bottom of a graph or cluster.
fn title(out: &mut String, a: &Attrs, label: &Label, [l, t, r, b]: Rect, at_top: bool) {
    let (w, h) = label.size();
    let x = match a.get(K::labeljust) {
        Some("l") => l + 8.0 + w / 2.0,
        Some("r") => r - 8.0 - w / 2.0,
        _ => (l + r) / 2.0,
    };
    let y = if at_top { t + (h + 8.0) / 2.0 } else { b - (h + 8.0) / 2.0 };
    draw_label(out, label, (x, y), 0.0, "");
}

/// Draws an object, unless invisible, as a group with a title and perhaps a link around `body`.
fn group(
    out: &mut String,
    (class, n): (&str, usize),
    name: &str,
    a: &Attrs,
    names: Names,
    body: impl FnOnce(&mut String, &Style),
) {
    let style = Style::new(a);
    if style.invisible {
        return;
    }
    out.push_str("<g id=\"");
    match a.get(K::id) {
        Some(id) => escape(out, &plain(id, names)),
        None => _ = write!(out, "{}{}", if class == "cluster" { "clust" } else { class }, n + 1),
    }
    let _ = write!(out, "\" class=\"{class}");
    if let Some(c) = a.get(K::class) {
        out.push(' ');
        escape(out, c);
    }
    out.push_str("\">\n<title>");
    escape(out, name);
    out.push_str("</title>\n");
    let url = a.get(K::URL).or(a.get(K::href));
    let tip = a.get(K::tooltip);
    let link = url.or(tip).is_some();
    if link {
        out.push_str("<a");
        for (key, value) in
            [("xlink:href", url), ("xlink:title", tip), ("target", a.get(K::target))]
        {
            if let Some(v) = value {
                let _ = write!(out, " {key}=\"");
                escape(out, &plain(v, names));
                out.push('"');
            }
        }
        out.push_str(">\n");
    }
    body(out, &style);
    out.push_str(if link { "</a>\n</g>\n" } else { "</g>\n" });
}

pub fn draw(s: &Scene, l: &Layout, out: &mut String) {
    let graph = &s.g.subs[0];
    let root = s.g.attrs(graph.attrs);
    let pad = root.num(K::pad).map_or(4.0, |p| p.clamp(0.0, 1e4) * 72.0);
    let (w, h) = (l.size.0 + 2.0 * pad, l.size.1 + 2.0 * pad);
    let scale = limit(&root).map_or(1.0, |(mw, mh, grow)| {
        let k = (mw / w).min(mh / h);
        if grow { k } else { k.min(1.0) }
    });
    let show = |x: f64| {
        let mut s = String::new();
        num(&mut s, x);
        s
    };
    let (sw, sh, pad_text) = (show(w * scale), show(h * scale), show(pad));
    let scaling = if scale == 1.0 { String::new() } else { format!("scale({scale:.6}) ") };
    let _ = write!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n\
         <svg width=\"{sw}pt\" height=\"{sh}pt\" viewBox=\"0 0 {sw} {sh}\" \
         xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n\
         <g id=\"graph0\" class=\"graph\" transform=\"{scaling}translate({pad_text} {pad_text})\">\n"
    );
    if !graph.name.is_empty() {
        out.push_str("<title>");
        escape(out, &graph.name);
        out.push_str("</title>\n");
    }
    let mut pen = String::new();
    paint(&mut pen, "fill", root.get(K::bgcolor).unwrap_or("white"));
    rect(out, &pen, [-pad, -pad, l.size.0 + pad, l.size.1 + pad], false);
    if let Some(t) = &s.label {
        title(out, &root, t, [0.0, 0.0, l.size.0, l.size.1], root.get(K::labelloc) == Some("t"));
    }
    for i in 0..s.clusters.len() {
        cluster(s, l, i, out);
    }
    for i in 0..s.nodes.len() {
        node(s, l.nodes[i], i, out);
    }
    for i in 0..s.g.edges.len() {
        draw_edge(s, l, i, out);
    }
    out.push_str("</g>\n</svg>\n");
}

fn cluster(s: &Scene, l: &Layout, i: usize, out: &mut String) {
    let (sub, name) = &s.clusters[i];
    let sub = &s.g.subs[*sub];
    let a = s.g.attrs(sub.attrs);
    group(out, ("cluster", i), &sub.name, &a, &[('G', &sub.name)], |out, style| {
        let ((x0, y0), (x1, y1)) = l.clusters[i];
        let (color, back) = (a.get(K::color), a.get(K::bgcolor));
        let fill = match style.filled {
            true => a.get(K::fillcolor).or(color).or(back).unwrap_or("lightgrey"),
            false => back.unwrap_or(""),
        };
        let stroke = match a.num(K::peripheries) {
            Some(0.0) => "",
            _ => a.get(K::pencolor).or(color).unwrap_or("black"),
        };
        rect(out, &style.pen(fill, stroke), [x0, y0, x1, y1], style.rounded);
        if let Some(t) = name {
            title(out, &a, t, [x0, y0, x1, y1], a.get(K::labelloc) != Some("b"));
        }
    });
}

fn node(s: &Scene, at: Pt, i: usize, out: &mut String) {
    let (n, name) = (&s.nodes[i], &*s.g.nodes[i].name);
    let a = s.g.attrs(s.g.nodes[i].attrs);
    group(out, ("node", i), name, &a, &[('N', name), ('G', &s.g.subs[0].name)], |out, style| {
        let color = a.get(K::color);
        let stroke = color.unwrap_or("black");
        let point = a.get(K::shape) == Some("point");
        let fill = match style.filled || point {
            true => {
                a.get(K::fillcolor).or(color).unwrap_or(if point { stroke } else { "lightgrey" })
            }
            false => "",
        };
        outline(out, n, at, style, fill, stroke);
        if let (Some(l), false) = (&n.label, point) {
            let half = match n.shape.form {
                Form::Ellipse | Form::Poly(..) => 0.0,
                _ => n.size.0 / 2.0 - 8.0,
            };
            draw_label(out, l, at, half, &style.pen("", stroke));
        }
    });
}

fn outline(out: &mut String, n: &NodeArt, c: Pt, style: &Style, fill: &str, stroke: &str) {
    let rings = n.shape.rings;
    if rings == 0 && fill.is_empty() {
        return;
    }
    for ring in 0..rings.max(1) {
        let fill = if ring == 0 { fill } else { "" };
        let pen = &style.pen(fill, if rings == 0 { "" } else { stroke });
        let (x, y) = (n.size.0 / 2.0 - 4.0 * ring as f64, n.size.1 / 2.0 - 4.0 * ring as f64);
        let [l, t, r, b] = [c.0 - x, c.1 - y, c.0 + x, c.1 + y];
        match &n.shape.form {
            Form::Ellipse => ellipse(out, pen, c, x, y),
            Form::Poly(points, _) => {
                let corners = points.iter().map(|p| (c.0 + p.0 * x * 2.0, c.1 + p.1 * y * 2.0));
                poly(out, "polygon", pen, corners);
            }
            Form::Note => {
                let fold = (r - 6.0, t + 6.0);
                poly(out, "polygon", pen, [(l, t), (fold.0, t), (r, fold.1), (r, b), (l, b)]);
                line(out, pen, (fold.0, t), fold);
                line(out, pen, fold, (r, fold.1));
            }
            Form::Cylinder => {
                // Body with both lids, then the front edge of the top one.
                let (top, bottom) = (t + (b - t) / 11.0, b - (b - t) / 11.0);
                let mut arc = String::from("A");
                pt(&mut arc, (x, (b - t) / 11.0));
                let (over, under) = (format!("{arc} 0 0 1 "), format!("{arc} 0 0 0 "));
                let steps = [
                    ("M", (l, top)),
                    (&*over, (r, top)),
                    ("L", (r, bottom)),
                    (&*over, (l, bottom)),
                    ("zM", (l, top)),
                    (&*under, (r, top)),
                ];
                path(out, pen, steps);
            }
            Form::Box | Form::Record => rect(out, pen, [l, t, r, b], style.rounded),
        }
    }
}

fn record(out: &mut String, f: &Field, c: Pt, pen: &str) {
    let [l, t, r, b] = f.rect;
    if let Some(label) = &f.text {
        let half = ((r - l) / 2.0 - 8.0).max(label.size.0 / 2.0);
        text(out, label, (c.0 + (l + r) / 2.0, c.1 + (t + b) / 2.0), half);
    }
    for (i, k) in f.kids.iter().enumerate() {
        if i > 0 {
            // The side it shares with the field before.
            let [x, y, _, bottom] = k.rect;
            let end = if y == t && bottom == b { (x, b) } else { (r, y) };
            line(out, pen, (c.0 + x, c.1 + y), (c.0 + end.0, c.1 + end.1));
        }
        record(out, k, c, pen);
    }
}

fn draw_edge(s: &Scene, l: &Layout, i: usize, out: &mut String) {
    let e = &s.g.edges[i];
    let a = s.g.attrs(e.attrs);
    let name = edge_title(s.g, e);
    let names = &edge_names(s.g, e, &name);
    group(out, ("edge", i), &name, &a, names, |out, style| {
        let color = a.get(K::color).unwrap_or("black");
        if let Some(d) = edge(s, l, i, &a) {
            let command = |i| ["M", "C", " "][usize::min(i, 2)];
            let steps = d.points.iter().enumerate().map(|(i, &p)| (command(i), p));
            path(out, &style.pen("", color), steps);
            let fill = a.get(K::fillcolor).unwrap_or(color);
            for m in d.marks {
                let pen = |filled| pen(if filled { fill } else { "" }, color, style.width, "");
                match m {
                    Mark::Poly(p, filled) => poly(out, "polygon", &pen(filled), p),
                    Mark::Line(a, b) => line(out, &pen(false), a, b),
                    Mark::Dot(c, r, filled) => ellipse(out, &pen(filled), c, r, r),
                }
            }
            // Labels sit right of the ends, a little way back along the edge, and left of the middle.
            let [tail, head] = d.ends.map(|(tip, back)| {
                let (dx, dy) = (back.0 - tip.0, back.1 - tip.1);
                let k = 10.0 / dx.hypot(dy).max(1e-9);
                (tip.0 + dx * k, tip.1 + dy * k)
            });
            let middle = d.points[d.points.len() / 6 * 3];
            for (key, (x, y), side) in
                [(K::taillabel, tail, 1.0), (K::headlabel, head, 1.0), (K::xlabel, middle, -1.0)]
            {
                if let Some(t) = a.val(key).and_then(|v| Label::new(v, &a, names)) {
                    draw_label(out, &t, (x + side * (t.size().0 / 2.0 + 4.0), y), 0.0, "");
                }
            }
        }
        if let (Some(t), Some(p)) = (&s.edge_labels[i], l.labels[i]) {
            draw_label(out, t, p, 0.0, "");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_colors() {
        let show = |f: &dyn Fn(&mut String)| {
            let mut s = String::new();
            f(&mut s);
            s
        };
        let numbers = [0.0, -0.001, 100.0, -1.5, 0.05, 12.345, 1e6].map(|x| show(&|s| num(s, x)));
        assert_eq!(numbers, ["0", "0", "100", "-1.5", "0.05", "12.35", "1000000"]);
        for (color, want) in [
            ("#11223380:red", " fill=\"#112233\" fill-opacity=\"0.502\""),
            ("0.5 1.0 1.0", " fill=\"#00ffff\""),
            ("gray50", " fill=\"#7f7f7f\""),
            ("/x11/red3", " fill=\"red\""),
        ] {
            assert_eq!(show(&|s| paint(s, "fill", color)), want);
        }
    }
}
