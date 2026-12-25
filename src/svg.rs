//! SVG output, with the group, class and title structure other dot tools expect.
use crate::{
    draw::{Drawn, edge},
    parse::{Attrs, K},
    scene::{Label, NodeArt, Scene, edge_names, edge_title, limit, node_names, sub_names},
    shape::{Field, Form, Mark, Rect},
    text::{Align, Names, Text, plain},
    types::{Layout, Pt},
};
use std::{borrow::Cow, fmt::Write};

/// Appends `x` with at most two decimals. By hand, as `write!` takes most of the time otherwise.
fn num(out: &mut String, x: f64) {
    let n = (x * 100.0).round() as i64;
    let mut a = n.unsigned_abs();
    let mut digits = [b'0'; 24];
    let mut at = digits.len();
    let mut places = 0;
    while places < 3 || a > 0 {
        if places == 2 {
            at -= 1;
            digits[at] = b'.';
        }
        at -= 1;
        digits[at] = b'0' + (a % 10) as u8;
        a /= 10;
        places += 1;
    }
    if n < 0 {
        out.push('-');
    }
    let text = std::str::from_utf8(&digits[at..]).unwrap_or("0");
    out.push_str(text.trim_end_matches('0').trim_end_matches('.'));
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
    let mut rest = s;
    while let Some(i) = rest.find(['&', '<', '>', '"']) {
        out.push_str(&rest[..i]);
        out.push_str(match rest.as_bytes()[i] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => "&quot;",
        });
        rest = &rest[i + 1..];
    }
    // XML has no way to write the remaining control characters.
    out.extend(rest.chars().filter(|&c| c >= ' ' || c == '\n' || c == '\t'));
}

/// Appends ` name="color"`, plus the opacity if it has one. Of a list the first colour
/// counts; an empty one is none.
pub fn paint(out: &mut String, name: &str, color: &str) {
    let c = color.split(':').next().unwrap_or("");
    let c = c.split(';').next().unwrap_or("").trim();
    // `/scheme/name`.
    let c = c.rsplit('/').next().unwrap_or("");
    let mut opacity = None;
    let mut c = Cow::Borrowed(c);
    let numbers: Vec<f64> = c.split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
    if c.starts_with('#') && c.len() == 9 && c.is_ascii() {
        opacity = u8::from_str_radix(&c[7..], 16).ok();
        c = c[..7].to_string().into();
    } else if let [h, s, v] = numbers[..] {
        c = hsv(h, s, v).into();
    } else if c.is_empty() || c == "transparent" {
        c = "none".into();
    } else if c.ends_with(|x: char| x.is_ascii_digit()) && !c.starts_with('#') {
        // X11 shades such as `gray50` or `red3`, which SVG does not know.
        let base = c.trim_end_matches(|x: char| x.is_ascii_digit());
        let shade = c[base.len()..].parse().unwrap_or(100.0);
        c = match base {
            "gray" | "grey" => hsv(0.0, 0.0, shade / 100.0).into(),
            _ => base.to_string().into(),
        };
    }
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

struct Style {
    filled: bool,
    rounded: bool,
    invisible: bool,
    dash: &'static str,
    width: f64,
}

impl Style {
    fn new(a: &Attrs) -> Style {
        let mut s = Style { filled: false, rounded: false, invisible: false, dash: "", width: 1.0 };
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

    /// Fill and stroke attributes; an empty colour means none.
    fn pen(&self, fill: &str, stroke: &str) -> String {
        let mut out = String::new();
        paint(&mut out, "fill", fill);
        paint(&mut out, "stroke", stroke);
        if self.width != 1.0 {
            attr(&mut out, "stroke-width", self.width);
        }
        if !self.dash.is_empty() {
            let _ = write!(out, " stroke-dasharray=\"{}\"", self.dash);
        }
        out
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

pub fn rect(out: &mut String, pen: &str, r: Rect, rounded: bool) {
    let [l, t, right, b] = r;
    if !rounded {
        return poly(out, "polygon", pen, [(l, t), (right, t), (right, b), (l, b)]);
    }
    let k = 12f64.min((right - l) / 3.0).min((b - t) / 3.0);
    let _ = write!(out, "<path{pen} d=\"M");
    pt(out, (l + k, t));
    for (to, corner, end) in [
        ((right - k, t), (right, t), (right, t + k)),
        ((right, b - k), (right, b), (right - k, b)),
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
            Align::Center => ("middle", at.0),
            Align::Left => ("start", at.0 - half),
            Align::Right => ("end", at.0 + half),
        };
        if !l.text.is_empty() {
            let _ = write!(out, "<text xml:space=\"preserve\" text-anchor=\"{anchor}\"");
            attr(out, "x", x);
            attr(out, "y", y);
            out.push_str(" font-family=\"");
            escape(out, f.name);
            out.push('"');
            attr(out, "font-size", f.size);
            for (on, s) in [
                (f.bold, " font-weight=\"bold\""),
                (f.italic, " font-style=\"italic\""),
                (f.underline, " text-decoration=\"underline\""),
            ] {
                out.push_str(if on { s } else { "" });
            }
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

fn label(out: &mut String, l: &Label, at: Pt, half: f64, pen: &str) {
    match l {
        Label::Text(t) => text(out, t, at, half.max(t.size.0 / 2.0)),
        Label::Record(f) => record(f, at, pen, out),
        Label::Html(h) => h.draw(out, at),
    }
}

/// Opens the group of an object and its link. The result closes them.
fn open(
    out: &mut String,
    class: &str,
    n: usize,
    title: &str,
    a: &Attrs,
    names: Names,
) -> &'static str {
    out.push_str("<g id=\"");
    match a.get(K::id) {
        Some(id) => escape(out, &plain(id, names)),
        None => _ = write!(out, "{}{n}", if class == "cluster" { "clust" } else { class }),
    }
    let _ = write!(out, "\" class=\"{class}");
    if let Some(c) = a.get(K::class) {
        out.push(' ');
        escape(out, c);
    }
    out.push_str("\">\n<title>");
    escape(out, title);
    out.push_str("</title>\n");
    let url = a.get(K::URL).or(a.get(K::href));
    let tip = a.get(K::tooltip);
    if url.is_none() && tip.is_none() {
        return "</g>\n";
    }
    out.push_str("<a");
    for (name, value) in [("xlink:href", url), ("xlink:title", tip), ("target", a.get(K::target))] {
        if let Some(v) = value {
            let _ = write!(out, " {name}=\"");
            escape(out, &plain(v, names));
            out.push('"');
        }
    }
    out.push_str(">\n");
    "</a>\n</g>\n"
}

/// Where a label goes horizontally in `l..r`, by `labeljust`.
fn justify(a: &Attrs, t: &Label, l: f64, r: f64) -> f64 {
    match a.get(K::labeljust) {
        Some("l") => l + 8.0 + t.size().0 / 2.0,
        Some("r") => r - 8.0 - t.size().0 / 2.0,
        _ => (l + r) / 2.0,
    }
}

pub fn draw(s: &Scene, l: &Layout, out: &mut String) {
    let g = s.g;
    let root = g.attrs(g.subs[0].attrs);
    let pad = root.num(K::pad).map_or(4.0, |p| p.clamp(0.0, 1e4) * 72.0);
    let (w, h) = (l.size.0 + 2.0 * pad, l.size.1 + 2.0 * pad);
    let scale = limit(&root).map_or(1.0, |(mw, mh, grow)| {
        let k = (mw / w).min(mh / h);
        if grow { k } else { k.min(1.0) }
    });
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n<svg");
    for (name, x) in [("width", w), ("height", h)] {
        let _ = write!(out, " {name}=\"");
        num(out, x * scale);
        out.push_str("pt\"");
    }
    out.push_str(" viewBox=\"0 0 ");
    num(out, w * scale);
    out.push(' ');
    num(out, h * scale);
    out.push_str(
        "\" xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n\
         <g id=\"graph0\" class=\"graph\" transform=\"",
    );
    if scale != 1.0 {
        let _ = write!(out, "scale({scale:.6}) ");
    }
    out.push_str("translate(");
    num(out, pad);
    out.push(' ');
    num(out, pad);
    out.push_str(")\">\n");
    if !g.subs[0].name.is_empty() {
        out.push_str("<title>");
        escape(out, &g.subs[0].name);
        out.push_str("</title>\n");
    }
    let mut pen = String::new();
    paint(&mut pen, "fill", root.get(K::bgcolor).unwrap_or("white"));
    rect(out, &pen, [-pad, -pad, l.size.0 + pad, l.size.1 + pad], false);
    if let Some(t) = &s.label {
        let half = (t.size().1 + 8.0) / 2.0;
        let y = if root.get(K::labelloc) == Some("t") { half } else { l.size.1 - half };
        label(out, t, (justify(&root, t, 0.0, l.size.0), y), 0.0, "");
    }
    for i in 0..s.clusters.len() {
        cluster(s, l, i, out);
    }
    for i in 0..s.nodes.len() {
        node(s, l.nodes[i], i, out);
    }
    for i in 0..g.edges.len() {
        draw_edge(s, l, i, out);
    }
    out.push_str("</g>\n</svg>\n");
}

fn cluster(s: &Scene, l: &Layout, i: usize, out: &mut String) {
    let (sub, title) = &s.clusters[i];
    let a = s.g.attrs(s.g.subs[*sub].attrs);
    let style = Style::new(&a);
    if style.invisible {
        return;
    }
    let names = sub_names(s.g, *sub);
    let close = open(out, "cluster", i + 1, &s.g.subs[*sub].name, &a, &names);
    let ((x0, y0), (x1, y1)) = l.clusters[i];
    let color = a.get(K::color);
    let fill = match style.filled {
        true => a.get(K::fillcolor).or(color).or(a.get(K::bgcolor)).unwrap_or("lightgrey"),
        false => a.get(K::bgcolor).unwrap_or(""),
    };
    let stroke = match a.num(K::peripheries) {
        Some(0.0) => "",
        _ => a.get(K::pencolor).or(color).unwrap_or("black"),
    };
    rect(out, &style.pen(fill, stroke), [x0, y0, x1, y1], style.rounded);
    if let Some(t) = title {
        let half = (t.size().1 + 8.0) / 2.0;
        let y = if a.get(K::labelloc) == Some("b") { y1 - half } else { y0 + half };
        label(out, t, (justify(&a, t, x0, x1), y), 0.0, "");
    }
    out.push_str(close);
}

fn node(s: &Scene, at: Pt, i: usize, out: &mut String) {
    let n = &s.nodes[i];
    let a = s.g.attrs(s.g.nodes[i].attrs);
    let style = Style::new(&a);
    if style.invisible {
        return;
    }
    let names = node_names(s.g, i);
    let close = open(out, "node", i + 1, &s.g.nodes[i].name, &a, &names);
    let stroke = a.get(K::color).unwrap_or("black");
    let point = a.get(K::shape) == Some("point");
    let fill = match () {
        _ if point => a.get(K::fillcolor).unwrap_or(stroke),
        _ if style.filled => a.get(K::fillcolor).or(a.get(K::color)).unwrap_or("lightgrey"),
        _ => "",
    };
    outline(n, at, &style, fill, stroke, out);
    if let (Some(l), false) = (&n.label, point) {
        let half = if n.shape.form == Form::Box { n.size.0 / 2.0 - 8.0 } else { 0.0 };
        label(out, l, at, half, &style.pen("", stroke));
    }
    out.push_str(close);
}

fn outline(n: &NodeArt, c: Pt, style: &Style, fill: &str, stroke: &str, out: &mut String) {
    let mut pen = match n.shape.rings {
        0 => style.pen(fill, ""),
        _ => style.pen(fill, stroke),
    };
    if n.shape.rings == 0 && fill.is_empty() {
        return;
    }
    for ring in 0..n.shape.rings.max(1) {
        let (x, y) = (n.size.0 / 2.0 - 4.0 * ring as f64, n.size.1 / 2.0 - 4.0 * ring as f64);
        let [l, t, r, b] = [c.0 - x, c.1 - y, c.0 + x, c.1 + y];
        match &n.shape.form {
            Form::Ellipse => ellipse(out, &pen, c, x, y),
            Form::Poly(p) => {
                poly(
                    out,
                    "polygon",
                    &pen,
                    p.iter().map(|p| (c.0 + p.0 * x * 2.0, c.1 + p.1 * y * 2.0)),
                );
            }
            Form::Note => {
                poly(out, "polygon", &pen, [(l, t), (r - 6.0, t), (r, t + 6.0), (r, b), (l, b)]);
                line(out, &pen, (r - 6.0, t), (r - 6.0, t + 6.0));
                line(out, &pen, (r - 6.0, t + 6.0), (r, t + 6.0));
            }
            Form::Cylinder => {
                // Body with both lids, then the front edge of the top one.
                let mut path = String::new();
                let k = (b - t) / 11.0;
                for (command, p, sweep) in [
                    ("M", (l, t + k), None),
                    ("A", (r, t + k), Some(1)),
                    ("L", (r, b - k), None),
                    ("A", (l, b - k), Some(1)),
                    ("zM", (l, t + k), None),
                    ("A", (r, t + k), Some(0)),
                ] {
                    path.push_str(command);
                    if let Some(sweep) = sweep {
                        pt(&mut path, (x, k));
                        let _ = write!(path, " 0 0 {sweep} ");
                    }
                    pt(&mut path, p);
                }
                let _ = writeln!(out, "<path{pen} d=\"{path}\"/>");
            }
            form => rect(out, &pen, [l, t, r, b], style.rounded || *form == Form::Mrecord),
        }
        pen = style.pen("", stroke);
    }
}

fn record(f: &Field, c: Pt, pen: &str, out: &mut String) {
    let [l, t, r, b] = f.rect;
    if let Some(label) = &f.text {
        let half = ((r - l) / 2.0 - 8.0).max(label.size.0 / 2.0);
        text(out, label, (c.0 + (l + r) / 2.0, c.1 + (t + b) / 2.0), half);
    }
    for (i, k) in f.kids.iter().enumerate() {
        if i > 0 {
            // The side it shares with the field before.
            let end =
                if k.rect[1] == t && k.rect[3] == b { (k.rect[0], b) } else { (r, k.rect[1]) };
            line(out, pen, (c.0 + k.rect[0], c.1 + k.rect[1]), (c.0 + end.0, c.1 + end.1));
        }
        record(k, c, pen, out);
    }
}

fn draw_edge(s: &Scene, l: &Layout, i: usize, out: &mut String) {
    let a = s.g.attrs(s.g.edges[i].attrs);
    let style = Style::new(&a);
    if style.invisible {
        return;
    }
    let names = edge_names(s.g, i);
    let close = open(out, "edge", i + 1, &edge_title(s.g, i), &a, &names);
    let color = a.get(K::color).unwrap_or("black");
    if let Some(Drawn { points, marks, ends }) = edge(s, l, i, &a) {
        let _ = write!(out, "<path{} d=\"M", style.pen("", color));
        for (i, &p) in points.iter().enumerate() {
            out.push_str(if i == 1 {
                "C"
            } else if i > 1 {
                " "
            } else {
                ""
            });
            pt(out, p);
        }
        out.push_str("\"/>\n");
        let solid = Style { dash: "", ..style };
        let fill = a.get(K::fillcolor).unwrap_or(color);
        for m in marks {
            let pen = |filled| solid.pen(if filled { fill } else { "" }, color);
            match m {
                Mark::Poly(p, filled) => poly(out, "polygon", &pen(filled), p),
                Mark::Line(a, b) => line(out, &pen(false), a, b),
                Mark::Dot(c, r, filled) => ellipse(out, &pen(filled), c, r, r),
            }
        }
        for (key, (tip, back)) in [(K::taillabel, ends.0), (K::headlabel, ends.1)] {
            if let Some(t) = end_label(&a, key, &names) {
                // Beside the end, a little way back along the edge.
                let (dx, dy) = (back.0 - tip.0, back.1 - tip.1);
                let k = 10.0 / dx.hypot(dy).max(1e-9);
                let side = t.size.0 / 2.0 + 4.0;
                text(out, &t, (tip.0 + dx * k + side, tip.1 + dy * k), t.size.0 / 2.0);
            }
        }
        if let Some(t) = end_label(&a, K::xlabel, &names) {
            let p = points[points.len() / 6 * 3];
            text(out, &t, (p.0 - t.size.0 / 2.0 - 4.0, p.1), t.size.0 / 2.0);
        }
    }
    if let (Some(t), Some(p)) = (&s.edge_labels[i], l.labels[i]) {
        label(out, t, p, 0.0, "");
    }
    out.push_str(close);
}

fn end_label<'g>(a: &Attrs<'g>, key: K, names: Names) -> Option<Text<'g>> {
    Some(Text::new(a.get(key)?, crate::text::Font::new(a), names))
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
