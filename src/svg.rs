//! SVG output, with the group, class and title structure other dot tools expect.
use crate::{
    draw::{Num, edge},
    parse::{Attrs, K},
    scene::{Label, NodeArt, Scene, edge_names, edge_title, limit},
    shape::{Field, Form, Mark, Rect},
    text::{Names, Text, plain},
    types::{Layout, Pt},
};
use std::{borrow::Cow, fmt::Write};

fn n(x: f64) -> Num {
    Num(x, 2)
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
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
    out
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
        c.strip_prefix("gray").or(c.strip_prefix("grey")).and_then(|x| x.parse().ok());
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
    let _ = write!(out, " {name}=\"{}\"", escape(&c));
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
        let _ = write!(out, " stroke-width=\"{}\"", n(width));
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

/// Appends points with a space after each.
fn points(out: &mut String, points: impl IntoIterator<Item = Pt>) {
    for p in points {
        let _ = write!(out, "{},{} ", n(p.0), n(p.1));
    }
}

/// A `polygon` or `polyline`.
fn poly(out: &mut String, tag: &str, pen: &str, corners: impl IntoIterator<Item = Pt>) {
    let _ = write!(out, "<{tag}{pen} points=\"");
    points(out, corners);
    out.pop();
    out.push_str("\"/>\n");
}

fn line(out: &mut String, pen: &str, a: Pt, b: Pt) {
    poly(out, "polyline", pen, [a, b]);
}

fn ellipse(out: &mut String, pen: &str, c: Pt, rx: f64, ry: f64) {
    let [x, y, rx, ry] = [c.0, c.1, rx, ry].map(n);
    let _ = writeln!(out, "<ellipse{pen} cx=\"{x}\" cy=\"{y}\" rx=\"{rx}\" ry=\"{ry}\"/>");
}

pub fn rect(out: &mut String, pen: &str, [l, t, r, b]: Rect, rounded: bool) {
    if !rounded {
        return poly(out, "polygon", pen, [(l, t), (r, t), (r, b), (l, b)]);
    }
    let k = 12f64.min((r - l) / 3.0).min((b - t) / 3.0);
    let [l1, t1, r1, b1] = [l + k, t + k, r - k, b - k].map(n);
    let [l, t, r, b] = [l, t, r, b].map(n);
    let _ = writeln!(
        out,
        "<path{pen} d=\"M{l1},{t}L{r1},{t}Q{r},{t} {r},{t1}L{r},{b1}Q{r},{b} {r1},{b}\
         L{l1},{b}Q{l},{b} {l},{b1}L{l},{t1}Q{l},{t} {l1},{t}z\"/>"
    );
}

/// Draws the lines centred on `at`; left and right aligned ones move `half` to the side.
pub fn text(out: &mut String, t: &Text, at: Pt, half: f64) {
    let f = &t.font;
    let mut look = format!(" font-family=\"{}\" font-size=\"{}\"", escape(f.name), n(f.size));
    look += if f.bold { " font-weight=\"bold\"" } else { "" };
    look += if f.italic { " font-style=\"italic\"" } else { "" };
    look += if f.underline { " text-decoration=\"underline\"" } else { "" };
    if f.color != "black" {
        paint(&mut look, "fill", f.color);
    }
    let mut y = at.1 - t.size.1 / 2.0 + f.height() / 2.0 + f.size * 0.33;
    for l in &t.lines {
        let (anchor, x) = match l.align {
            'l' => ("start", at.0 - half),
            'r' => ("end", at.0 + half),
            _ => ("middle", at.0),
        };
        if !l.text.is_empty() {
            let (x, y, words) = (n(x), n(y), escape(&l.text));
            let _ = writeln!(
                out,
                "<text xml:space=\"preserve\" text-anchor=\"{anchor}\" x=\"{x}\" y=\"{y}\"{look}>{words}</text>"
            );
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
    (class, i): (&str, usize),
    title: &str,
    a: &Attrs,
    names: Names,
    body: impl FnOnce(&mut String, &Style),
) {
    let style = Style::new(a);
    if style.invisible {
        return;
    }
    let id = match a.get(K::id) {
        Some(id) => escape(&plain(id, names)),
        None => format!("{}{}", if class == "cluster" { "clust" } else { class }, i + 1),
    };
    let more = a.get(K::class).map_or(String::new(), |c| format!(" {}", escape(c)));
    let title = escape(title);
    let _ = write!(out, "<g id=\"{id}\" class=\"{class}{more}\">\n<title>{title}</title>\n");
    let url = a.get(K::URL).or(a.get(K::href));
    let tip = a.get(K::tooltip);
    let link = url.or(tip).is_some();
    if link {
        out.push_str("<a");
        for (key, value) in
            [("xlink:href", url), ("xlink:title", tip), ("target", a.get(K::target))]
        {
            if let Some(v) = value {
                let _ = write!(out, " {key}=\"{}\"", escape(&plain(v, names)));
            }
        }
        out.push_str(">\n");
    }
    body(out, &style);
    out.push_str(if link { "</a>\n</g>\n" } else { "</g>\n" });
}

pub fn draw(s: &Scene, l: &Layout, out: &mut String) {
    let graph = &s.g.subs[0];
    let root = Attrs::new(&graph.attrs);
    let pad = root.num(K::pad).map_or(4.0, |p| p.clamp(0.0, 1e4) * 72.0);
    let (w, h) = (l.size.0 + 2.0 * pad, l.size.1 + 2.0 * pad);
    let scale = limit(&root).map_or(1.0, |(mw, mh, grow)| {
        let k = (mw / w).min(mh / h);
        if grow { k } else { k.min(1.0) }
    });
    let scaling = if scale == 1.0 { String::new() } else { format!("scale({scale:.6}) ") };
    let [out_w, out_h, origin] = [w * scale, h * scale, pad].map(n);
    let _ = write!(
        out,
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n\
         <svg width=\"{out_w}pt\" height=\"{out_h}pt\" viewBox=\"0 0 {out_w} {out_h}\" \
         xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">\n\
         <g id=\"graph0\" class=\"graph\" transform=\"{scaling}translate({origin} {origin})\">\n"
    );
    if !graph.name.is_empty() {
        let _ = writeln!(out, "<title>{}</title>", escape(&graph.name));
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
    let a = Attrs::new(&sub.attrs);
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
    let (art, name) = (&s.nodes[i], &*s.g.nodes[i].name);
    let a = Attrs::new(&s.g.nodes[i].attrs);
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
        outline(out, art, at, style, fill, stroke);
        if let (Some(l), false) = (&art.label, point) {
            let half = match art.shape.form {
                Form::Ellipse | Form::Poly(..) => 0.0,
                _ => art.size.0 / 2.0 - 8.0,
            };
            draw_label(out, l, at, half, &style.pen("", stroke));
        }
    });
}

fn outline(out: &mut String, art: &NodeArt, c: Pt, style: &Style, fill: &str, stroke: &str) {
    let rings = art.shape.rings;
    if rings == 0 && fill.is_empty() {
        return;
    }
    for ring in 0..rings.max(1) {
        let fill = if ring == 0 { fill } else { "" };
        let pen = &style.pen(fill, if rings == 0 { "" } else { stroke });
        let (x, y) = (art.size.0 / 2.0 - 4.0 * ring as f64, art.size.1 / 2.0 - 4.0 * ring as f64);
        let [l, t, r, b] = [c.0 - x, c.1 - y, c.0 + x, c.1 + y];
        match &art.shape.form {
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
                // Body with both lids, then the front edge of the top one, the same way round so that
                // it does not cut a hole.
                let k = (b - t) / 11.0;
                let [l, r, top, bottom, x, k] = [l, r, t + k, b - k, x, k].map(n);
                let _ = writeln!(
                    out,
                    "<path{pen} d=\"M{l},{top}A{x},{k} 0 0 1 {r},{top}L{r},{bottom}A{x},{k} 0 0 1 {l},{bottom}\
                     zM{r},{top}A{x},{k} 0 0 1 {l},{top}\"/>"
                );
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
    let a = Attrs::new(&e.attrs);
    let name = edge_title(s.g, e);
    let names = &edge_names(s.g, e, &name);
    group(out, ("edge", i), &name, &a, names, |out, style| {
        let color = a.get(K::color).unwrap_or("black");
        if let Some(d) = edge(s, l, i, &a) {
            let (x, y) = d.points[0];
            let _ = write!(out, "<path{} d=\"M{},{}C", style.pen("", color), n(x), n(y));
            points(out, d.points[1..].iter().copied());
            out.pop();
            out.push_str("\"/>\n");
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
        let numbers = [0.0, -0.001, 100.0, -1.5, 0.05, 12.345, 1e6].map(|x| n(x).to_string());
        assert_eq!(numbers, ["0", "0", "100", "-1.5", "0.05", "12.35", "1000000"]);
        for (color, want) in [
            ("#11223380:red", " fill=\"#112233\" fill-opacity=\"0.502\""),
            ("0.5 1.0 1.0", " fill=\"#00ffff\""),
            ("gray50", " fill=\"#7f7f7f\""),
            ("/x11/red3", " fill=\"red\""),
        ] {
            let mut out = String::new();
            paint(&mut out, "fill", color);
            assert_eq!(out, want);
        }
    }
}
