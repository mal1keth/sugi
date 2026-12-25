//! Node outlines, record labels, arrowheads and curve clipping, in output orientation (y down).
use crate::{
    parse::{Attrs, K},
    text::{Font, Names, Text},
    types::Pt,
};
use std::{f64::consts::PI, iter::Peekable, str::Chars};

/// Left, top, right, bottom.
pub type Rect = [f64; 4];

#[derive(Clone, Debug, PartialEq)]
pub enum Form {
    /// No outline.
    Blank,
    Box,
    Ellipse,
    /// Corners in a unit square centred on the origin.
    Poly(Vec<Pt>),
    Cylinder,
    Note,
    Record,
    Mrecord,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub form: Form,
    /// Outlines drawn 4 points apart; 0 hides the border.
    pub rings: u32,
    /// How much wider than an ellipse the shape must be to hold the same label.
    grow: f64,
    /// Width equals height.
    regular: bool,
}

/// A polygon with a flat bottom, stretched to the unit square.
fn ngon(n: u32) -> (Form, f64) {
    let n = n.clamp(3, 100);
    let corner = |k: u32| (PI * (0.5 + (2 * k + 1) as f64 / n as f64)).sin_cos();
    let points: Vec<Pt> = (0..n).map(corner).map(|(y, x)| (x, y)).collect();
    (stretch(points), 1.0 / (PI / n as f64).cos())
}

fn stretch(mut points: Vec<Pt>) -> Form {
    let mx = points.iter().fold(0.0, |m, p| p.0.abs().max(m)) * 2.0;
    let my = points.iter().fold(0.0, |m, p| p.1.abs().max(m)) * 2.0;
    points.iter_mut().for_each(|p| *p = (p.0 / mx, p.1 / my));
    Form::Poly(points)
}

impl Shape {
    pub fn new(a: &Attrs) -> Shape {
        let name = a.get(K::shape).unwrap_or("ellipse");
        let quad = |points: [Pt; 4]| (Form::Poly(points.to_vec()), 2f64.sqrt());
        let (form, grow) = match name.strip_prefix("inv").unwrap_or(name) {
            "ellipse" | "oval" | "circle" | "doublecircle" | "Mcircle" | "egg" | "point" => {
                (Form::Ellipse, 1.0)
            }
            "none" | "plain" | "plaintext" => (Form::Blank, 0.0),
            "record" => (Form::Record, 0.0),
            "Mrecord" => (Form::Mrecord, 0.0),
            "cylinder" => (Form::Cylinder, 0.0),
            "note" => (Form::Note, 0.0),
            "diamond" | "Mdiamond" => quad([(0.0, -0.5), (0.5, 0.0), (0.0, 0.5), (-0.5, 0.0)]),
            "trapezium" => quad([(-0.29, -0.5), (0.29, -0.5), (0.5, 0.5), (-0.5, 0.5)]),
            "parallelogram" => quad([(-0.3, -0.5), (0.5, -0.5), (0.3, 0.5), (-0.5, 0.5)]),
            "house" => {
                let points =
                    vec![(0.0, -0.5), (0.5, -0.15), (0.5, 0.4), (-0.5, 0.4), (-0.5, -0.15)];
                (Form::Poly(points), 1.236)
            }
            "triangle" => ngon(3),
            "pentagon" => ngon(5),
            "hexagon" => ngon(6),
            "septagon" => ngon(7),
            "octagon" | "doubleoctagon" | "tripleoctagon" => ngon(8),
            "polygon" => match a.num(K::sides).unwrap_or(4.0) as u32 {
                4 => (Form::Box, 0.0),
                0..=2 => (Form::Ellipse, 1.0),
                n => ngon(n),
            },
            _ => (Form::Box, 0.0),
        };
        let mut form = form;
        if let (true, Form::Poly(points)) = (name.starts_with("inv"), &mut form) {
            points.iter_mut().for_each(|p| p.1 = -p.1);
        }
        let rings = match name {
            "none" | "plain" | "plaintext" => 0,
            "doublecircle" | "doubleoctagon" => 2,
            "tripleoctagon" => 3,
            _ => 1,
        };
        let rings = a.num(K::peripheries).map_or(rings, |n| n.clamp(0.0, 20.0) as u32);
        let regular = ["circle", "doublecircle", "Mcircle", "square", "Msquare", "point"];
        let regular = regular.contains(&name) || a.flag(K::regular, false);
        Shape { form, rings, grow, regular }
    }

    /// Outer size for a label of the given size, without margins.
    pub fn size(&self, a: &Attrs, label: (f64, f64)) -> Pt {
        let inches = |k| a.num(k).map(|x| x.clamp(0.0, 1e5) * 72.0);
        let (mut w, mut h) = (inches(K::width), inches(K::height));
        match a.get(K::shape) {
            Some("point") => {
                let d = w.into_iter().chain(h).reduce(f64::min).unwrap_or(3.6);
                return (d, d);
            }
            Some("plain") => return label,
            _ => (),
        }
        if self.regular {
            let d = w.into_iter().chain(h).reduce(f64::max).unwrap_or(36.0);
            (w, h) = (Some(d), Some(d));
        }
        let min = (w.unwrap_or(54.0), h.unwrap_or(36.0));
        if a.get(K::fixedsize).is_some_and(|v| v == "shape" || crate::parse::truthy(v)) {
            return min;
        }
        let (mx, my) = match self.form {
            // Each field already has its own margin.
            Form::Record | Form::Mrecord => (0.0, 0.0),
            _ => margin(a).unwrap_or((8.0, 4.0)),
        };
        let (mut w, mut h) = (label.0 + 2.0 * mx, label.1 + 2.0 * my);
        if self.form == Form::Cylinder {
            h *= 1.375;
        }
        if self.grow > 0.0 {
            // The narrowest ellipse of the minimum height through the label's corners, if any.
            let k = h / min.1;
            if k < 0.7 {
                w /= (1.0 - k * k).sqrt();
            } else {
                (w, h) = (w * 2f64.sqrt(), h * 2f64.sqrt());
            }
            (w, h) = (w * self.grow, h * self.grow);
        }
        let extra = 8.0 * self.rings.saturating_sub(1) as f64;
        (w, h) = (w.max(min.0) + extra, h.max(min.1) + extra);
        if self.regular {
            (w, h) = (w.max(h), w.max(h));
        }
        (w, h)
    }

    /// Whether `p`, relative to the centre, is inside.
    pub fn contains(&self, size: Pt, p: Pt) -> bool {
        let (x, y) = (p.0 / size.0.max(1e-9), p.1 / size.1.max(1e-9));
        match &self.form {
            Form::Ellipse => x * x + y * y < 0.25,
            Form::Poly(points) => (0..points.len()).all(|i| {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let turn = (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
                // Flipped shapes run the other way round; the centre is always inside.
                turn * ((b.1 - a.1) * a.0 - (b.0 - a.0) * a.1) > 0.0
            }),
            _ => x.abs() < 0.5 && y.abs() < 0.5,
        }
    }

    /// Where a ray from the centre leaves the shape.
    pub fn border(&self, size: Pt, dir: Pt) -> Pt {
        let at = |t: f64| (dir.0 * size.0 * t, dir.1 * size.1 * t);
        let t = bisect(0.0, 1.0, |t| self.contains(size, at(t)));
        at(t)
    }
}

/// `margin` in points: one number or `x,y`, in inches.
pub fn margin(a: &Attrs) -> Option<Pt> {
    let mut parts = a.get(K::margin)?.split(',').map(|s| s.trim().parse::<f64>());
    let x = parts.next()?.ok().filter(|x| x.is_finite())?.clamp(0.0, 1e5);
    let y =
        parts.next().and_then(Result::ok).filter(|y| y.is_finite()).unwrap_or(x).clamp(0.0, 1e5);
    Some((x * 72.0, y * 72.0))
}

/// The point between `yes` and `no` where `f` turns false.
fn bisect(mut yes: f64, mut no: f64, f: impl Fn(f64) -> bool) -> f64 {
    for _ in 0..14 {
        let mid = (yes + no) / 2.0;
        if f(mid) { yes = mid } else { no = mid }
    }
    (yes + no) / 2.0
}

fn mix(a: Pt, b: Pt, t: f64) -> Pt {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// Splits a cubic at `t`: the point there and the control points of the first part.
fn split(c: &[Pt], t: f64) -> [Pt; 4] {
    let (a, b, d) = (mix(c[0], c[1], t), mix(c[1], c[2], t), mix(c[2], c[3], t));
    let (e, f) = (mix(a, b, t), mix(b, d, t));
    [c[0], a, e, mix(e, f, t)]
}

/// Cuts one end of the curve where it leaves the area holding that end, if it ever does.
pub fn clip(curve: &mut Vec<Pt>, start: bool, inside: impl Fn(Pt) -> bool) {
    if start {
        curve.reverse();
        clip(curve, false, inside);
        return curve.reverse();
    }
    if !curve.last().is_some_and(|&p| inside(p)) {
        return;
    }
    for first in (0..curve.len() - 1).step_by(3).rev() {
        let c = &curve[first..first + 4];
        let within = |t: f64| inside(split(c, t)[3]);
        if let Some(i) = (0..8).rev().find(|&i| !within(i as f64 / 8.0)) {
            let t = bisect((i + 1) as f64 / 8.0, i as f64 / 8.0, within);
            let cut = split(c, t);
            curve.truncate(first);
            curve.extend(cut);
            return;
        }
    }
}

/// A piece of an arrowhead.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Poly(Vec<Pt>, bool),
    Line(Pt, Pt),
    Dot(Pt, f64, bool),
}

/// An arrow type such as `normal`, `odot` or `teevee`, as (name, filled, side) parts from the tip.
pub struct Arrow(Vec<(&'static str, bool, char)>);

impl Arrow {
    pub fn new(spec: &str) -> Arrow {
        const NAMES: [&str; 9] =
            ["normal", "inv", "vee", "crow", "diamond", "box", "tee", "dot", "none"];
        let mut rest = match spec {
            "empty" => "onormal",
            "open" => "vee",
            "halfopen" => "lvee",
            "invempty" => "oinv",
            "ediamond" => "odiamond",
            _ => spec,
        };
        let mut parts = vec![];
        while parts.len() < 4 && !rest.is_empty() {
            let (mut filled, mut side) = (true, ' ');
            let mut name = rest;
            loop {
                if let Some(n) = NAMES.iter().find(|n| name.starts_with(**n)) {
                    parts.push((*n, filled, side));
                    rest = &name[n.len()..];
                    break;
                }
                match name.chars().next() {
                    Some('o') => filled = false,
                    Some(c @ ('l' | 'r')) => side = c,
                    _ => return Arrow(parts),
                }
                name = &name[1..];
            }
        }
        Arrow(parts)
    }

    /// Length and corners (distance from the tip, offset to the side) of one part.
    fn part(name: &str) -> (f64, &'static [Pt]) {
        match name {
            "normal" => (10.0, &[(0.0, 0.0), (10.0, 3.5), (10.0, -3.5)]),
            "inv" => (10.0, &[(10.0, 0.0), (0.0, 3.5), (0.0, -3.5)]),
            "vee" => (10.0, &[(0.0, 0.0), (10.0, 4.5), (6.0, 0.0), (10.0, -4.5)]),
            "crow" => (10.0, &[(10.0, 0.0), (0.0, 4.5), (5.0, 0.0), (0.0, -4.5)]),
            "diamond" => (12.0, &[(0.0, 0.0), (6.0, 4.0), (12.0, 0.0), (6.0, -4.0)]),
            "box" => (8.0, &[(0.0, 4.0), (8.0, 4.0), (8.0, -4.0), (0.0, -4.0)]),
            "tee" => (5.0, &[(1.0, 5.0), (3.0, 5.0), (3.0, -5.0), (1.0, -5.0)]),
            "dot" => (8.0, &[]),
            _ => (0.0, &[]),
        }
    }

    pub fn len(&self) -> f64 {
        self.0.iter().map(|p| Self::part(p.0).0).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0.0
    }

    /// Shapes for an arrow ending at `tip`, with the edge arriving from `base`.
    pub fn marks(&self, tip: Pt, base: Pt, scale: f64) -> Vec<Mark> {
        let (dx, dy) = (base.0 - tip.0, base.1 - tip.1);
        let len = dx.hypot(dy).max(1e-9);
        let (dx, dy) = (dx / len * scale, dy / len * scale);
        let mut out = vec![];
        let mut from = 0.0;
        for &(name, filled, side) in &self.0 {
            let at = |(a, b): Pt| {
                let b = match side {
                    'l' => b.min(0.0),
                    'r' => b.max(0.0),
                    _ => b,
                };
                let a = a + from;
                (tip.0 + dx * a - dy * b, tip.1 + dy * a + dx * b)
            };
            let (len, corners) = Self::part(name);
            match name {
                "dot" => out.push(Mark::Dot(at((4.0, 0.0)), 4.0 * scale, filled)),
                "tee" | "crow" => out.push(Mark::Line(at((0.0, 0.0)), at((len, 0.0)))),
                _ => (),
            }
            if !corners.is_empty() {
                out.push(Mark::Poly(corners.iter().map(|&p| at(p)).collect(), filled));
            }
            from += len;
        }
        out
    }
}

/// A record label: a leaf with text, or a row or column of fields.
#[derive(Clone, Debug)]
pub struct Field<'g> {
    pub text: Option<Text<'g>>,
    pub port: Option<String>,
    pub kids: Vec<Field<'g>>,
    /// Relative to the node centre, once placed.
    pub rect: Rect,
    size: Pt,
}

impl<'g> Field<'g> {
    /// `None` if the braces do not match.
    pub fn parse(
        label: &str,
        font: Font<'g>,
        names: Names,
        a: &Attrs,
        across: bool,
    ) -> Option<Self> {
        let pad = margin(a).unwrap_or((8.0, 4.0));
        let mut chars = label.chars().peekable();
        let kids = Self::fields(&mut chars, font, names, 0)?;
        let mut root = Field { text: None, port: None, kids, rect: [0.0; 4], size: (0.0, 0.0) };
        chars.next().is_none().then(|| {
            root.measure(pad, across);
            root
        })
    }

    fn fields(
        s: &mut Peekable<Chars>,
        font: Font<'g>,
        names: Names,
        depth: u32,
    ) -> Option<Vec<Self>> {
        let mut out = vec![];
        loop {
            let (mut text, mut port, mut kids) = (String::new(), None, vec![]);
            while let Some(c) = s.next_if(|c| !"|}".contains(*c)) {
                match c {
                    '{' if depth < 100 => {
                        kids = Self::fields(s, font, names, depth + 1)?;
                        s.next_if_eq(&'}')?;
                    }
                    '{' => return None,
                    '<' => {
                        let mut name = String::new();
                        while let Some(c) = s.next_if(|c| *c != '>') {
                            name.push(c);
                        }
                        s.next()?;
                        port = Some(name.trim().to_string());
                    }
                    '\\' => match s.next()? {
                        ' ' => text.push('\u{a0}'),
                        c if "{}|<>".contains(c) => text.push(c),
                        c => text.extend(['\\', c]),
                    },
                    c => text.push(c),
                }
            }
            let text = kids.is_empty().then(|| {
                Text::new(
                    text.trim_matches(|c: char| c.is_whitespace() && c != '\u{a0}'),
                    font,
                    names,
                )
            });
            out.push(Field { text, port, kids, rect: [0.0; 4], size: (0.0, 0.0) });
            if s.next_if_eq(&'|').is_none() {
                return Some(out);
            }
        }
    }

    fn measure(&mut self, pad: Pt, across: bool) -> Pt {
        self.size = match &self.text {
            Some(t) => (t.size.0 + 2.0 * pad.0, t.size.1 + 2.0 * pad.1),
            None => {
                self.kids.iter_mut().map(|k| k.measure(pad, !across)).fold((0.0, 0.0), |s, k| {
                    if across { (s.0 + k.0, k.1.max(s.1)) } else { (k.0.max(s.0), s.1 + k.1) }
                })
            }
        };
        self.size
    }

    pub fn size(&self) -> Pt {
        self.size
    }

    /// Fills `rect`, sharing spare room equally among the fields.
    pub fn place(&mut self, rect: Rect, across: bool) {
        self.rect = rect;
        let [mut x, mut y, x1, y1] = rect;
        let n = self.kids.len().max(1) as f64;
        let spare = ((x1 - x - self.size.0) / n, (y1 - y - self.size.1) / n);
        for k in &mut self.kids {
            let (w, h) = (k.size.0 + spare.0, k.size.1 + spare.1);
            if across {
                k.place([x, y, x + w, y1], false);
                x += w;
            } else {
                k.place([x, y, x1, y + h], true);
                y += h;
            }
        }
    }

    pub fn find(&self, port: &str) -> Option<Rect> {
        if self.port.as_deref() == Some(port) {
            return Some(self.rect);
        }
        self.kids.iter().find_map(|k| k.find(port))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn records() {
        let g = &parse("graph { a [margin=0] }", &[]).unwrap()[0];
        let a = g.attrs(g.nodes[0].attrs);
        let font = Font { name: "Courier", size: 10.0, ..Font::new(&a) };
        let field = |s| Field::parse(s, font, &|_| None, &a, true);
        let mut f = field(r"<a>x\|y | {<b> 1|{2|<c>\{}}").unwrap();
        assert_eq!(f.size(), (30.0, 24.0));
        f.place([0.0, 0.0, 34.0, 24.0], true);
        assert_eq!(f.find("a"), Some([0.0, 0.0, 20.0, 24.0]));
        assert_eq!(f.find("b"), Some([20.0, 0.0, 34.0, 12.0]));
        assert_eq!(f.find("c"), Some([27.0, 12.0, 34.0, 24.0]));
        assert!(field("{a|b").is_none() && field("a}").is_none() && field("<p").is_none());
    }

    #[test]
    fn clipping() {
        let mut c = vec![(0.0, 0.0), (0.0, 30.0), (0.0, 60.0), (0.0, 90.0)];
        clip(&mut c, false, |p| p.1 > 60.0);
        clip(&mut c, true, |p| p.1 < 15.0);
        assert!((c[0].1 - 15.0).abs() < 0.1 && (c[3].1 - 60.0).abs() < 0.1);
        let before = c.clone();
        clip(&mut c, false, |_| true);
        assert_eq!(c, before);
    }

    #[test]
    fn arrows() {
        let a = Arrow::new("odotnormal");
        assert_eq!(a.len(), 18.0);
        assert_eq!(a.marks((0.0, 0.0), (0.0, -9.0), 1.0)[0], Mark::Dot((0.0, -4.0), 4.0, false));
        for odd in ["", "o", "lll", "zz", "normalé", "none"] {
            assert!(Arrow::new(odd).marks((0.0, 0.0), (0.0, 0.0), 1.0).len() < 2);
        }
    }
}
