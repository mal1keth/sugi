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
    Box,
    Ellipse,
    /// Corners in a unit square centred on the origin, and how much wider than an ellipse the
    /// polygon must be to hold the same label.
    Poly(Vec<Pt>, f64),
    Cylinder,
    Note,
    Record,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub form: Form,
    /// Outlines drawn 4 points apart; 0 hides the border.
    pub rings: u32,
    /// Width equals height.
    regular: bool,
}

/// A polygon with a flat bottom, stretched to the unit square.
fn ngon(n: u32) -> Form {
    let n = n.clamp(3, 100);
    let corner = |k: u32| (PI * (0.5 + (2 * k + 1) as f64 / n as f64)).sin_cos();
    let mut points: Vec<Pt> = (0..n).map(corner).map(|(y, x)| (x, y)).collect();
    let (w, h) = points.iter().fold((0f64, 0f64), |m, p| (m.0.max(p.0.abs()), m.1.max(p.1.abs())));
    points.iter_mut().for_each(|p| *p = (p.0 / (w * 2.0), p.1 / (h * 2.0)));
    Form::Poly(points, 1.0 / (PI / n as f64).cos())
}

impl Shape {
    pub fn new(a: &Attrs) -> Shape {
        let name = a.get(K::shape).unwrap_or("ellipse");
        let quad = |points: [Pt; 4]| Form::Poly(points.to_vec(), 2f64.sqrt());
        let mut form = match name.strip_prefix("inv").unwrap_or(name) {
            "ellipse" | "oval" | "circle" | "doublecircle" | "Mcircle" | "egg" | "point" => {
                Form::Ellipse
            }
            "record" | "Mrecord" => Form::Record,
            "cylinder" => Form::Cylinder,
            "note" => Form::Note,
            "diamond" | "Mdiamond" => quad([(0.0, -0.5), (0.5, 0.0), (0.0, 0.5), (-0.5, 0.0)]),
            "trapezium" => quad([(-0.29, -0.5), (0.29, -0.5), (0.5, 0.5), (-0.5, 0.5)]),
            "parallelogram" => quad([(-0.3, -0.5), (0.5, -0.5), (0.3, 0.5), (-0.5, 0.5)]),
            "house" => {
                let points = [(0.0, -0.5), (0.5, -0.15), (0.5, 0.4), (-0.5, 0.4), (-0.5, -0.15)];
                Form::Poly(points.to_vec(), 1.236)
            }
            "triangle" => ngon(3),
            "pentagon" => ngon(5),
            "hexagon" => ngon(6),
            "septagon" => ngon(7),
            "octagon" | "doubleoctagon" | "tripleoctagon" => ngon(8),
            "polygon" => match a.num(K::sides).unwrap_or(4.0) as u32 {
                4 => Form::Box,
                0..=2 => Form::Ellipse,
                n => ngon(n),
            },
            _ => Form::Box,
        };
        if let (true, Form::Poly(points, _)) = (name.starts_with("inv"), &mut form) {
            points.iter_mut().for_each(|p| p.1 = -p.1);
        }
        let rings = match name {
            "none" | "plain" | "plaintext" => 0.0,
            "doublecircle" | "doubleoctagon" => 2.0,
            "tripleoctagon" => 3.0,
            _ => 1.0,
        };
        let rings = a.num(K::peripheries).unwrap_or(rings).clamp(0.0, 20.0) as u32;
        let regular = ["circle", "doublecircle", "Mcircle", "square", "Msquare", "point"];
        let regular = regular.contains(&name) || a.flag(K::regular, false);
        Shape { form, rings, regular }
    }

    /// Outer size for a label of the given size, without margins.
    pub fn size(&self, a: &Attrs, label: Pt) -> Pt {
        let inches = |k| a.num(k).map(|x| x.clamp(0.0, 1e5) * 72.0);
        let (width, height) = (inches(K::width), inches(K::height));
        let given = width.into_iter().chain(height);
        let mut min = (width.unwrap_or(54.0), height.unwrap_or(36.0));
        let square = |d: f64| (d, d);
        match a.get(K::shape) {
            Some("point") => return square(given.reduce(f64::min).unwrap_or(3.6)),
            Some("plain") => return label,
            _ if self.regular => min = square(given.reduce(f64::max).unwrap_or(36.0)),
            _ => (),
        }
        if a.get(K::fixedsize) == Some("shape") || a.flag(K::fixedsize, false) {
            return min;
        }
        // The fields of a record already have their own margins.
        let margin = if self.form == Form::Record { (0.0, 0.0) } else { label_margin(a) };
        let (mut w, mut h) = (label.0 + 2.0 * margin.0, label.1 + 2.0 * margin.1);
        let grow = match self.form {
            Form::Ellipse => 1.0,
            Form::Poly(_, grow) => grow,
            _ => 0.0,
        };
        if self.form == Form::Cylinder {
            h *= 1.375;
        }
        if grow > 0.0 {
            // The narrowest ellipse of the minimum height through the label's corners, if any.
            let k = h / min.1;
            if k < 0.7 {
                w /= (1.0 - k * k).sqrt();
            } else {
                (w, h) = (w * 2f64.sqrt(), h * 2f64.sqrt());
            }
            (w, h) = (w * grow, h * grow);
        }
        let extra = 8.0 * self.rings.saturating_sub(1) as f64;
        (w, h) = (w.max(min.0) + extra, h.max(min.1) + extra);
        if self.regular { (w.max(h), w.max(h)) } else { (w, h) }
    }

    /// Whether `p`, relative to the centre, is inside.
    pub fn contains(&self, size: Pt, p: Pt) -> bool {
        let (x, y) = (p.0 / size.0.max(1e-9), p.1 / size.1.max(1e-9));
        match &self.form {
            Form::Ellipse => x * x + y * y < 0.25,
            Form::Poly(points, _) => (0..points.len()).all(|i| {
                let (a, b) = (points[i], points[(i + 1) % points.len()]);
                let turn = (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
                // Flipped shapes run the other way round; the centre is always inside.
                turn * ((b.1 - a.1) * a.0 - (b.0 - a.0) * a.1) > 0.0
            }),
            _ => x.abs() < 0.5 && y.abs() < 0.5,
        }
    }

    /// See `Input::round`. Either way up, as `rankdir` may turn the shape.
    pub fn round(&self) -> bool {
        [(0.3, 0.4), (0.4, 0.3)].iter().all(|&(x, y)| {
            let corners = [(x, y), (-x, y), (x, -y), (-x, -y)];
            corners.iter().all(|&p| !self.contains((1.0, 1.0), p))
        })
    }

    /// Where a ray from the centre leaves the shape.
    pub fn border(&self, size: Pt, dir: Pt) -> Pt {
        let at = |t: f64| (dir.0 * size.0 * t, dir.1 * size.1 * t);
        at(bisect(0.0, 1.0, |t| self.contains(size, at(t))))
    }
}

/// Room left and right, above and below a node's label.
fn label_margin(a: &Attrs) -> Pt {
    a.pair(K::margin).map_or((8.0, 4.0), |(x, y)| (x * 72.0, y * 72.0))
}

/// The point between `yes` and `no` where `f` turns false.
fn bisect(mut yes: f64, mut no: f64, f: impl Fn(f64) -> bool) -> f64 {
    for _ in 0..14 {
        let mid = (yes + no) / 2.0;
        if f(mid) { yes = mid } else { no = mid }
    }
    (yes + no) / 2.0
}

/// Splits a cubic at `t`: the control points of the first part, whose last is the point there.
pub fn split(c: &[Pt], t: f64) -> [Pt; 4] {
    let mix = |a: Pt, b: Pt| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let (a, b, d) = (mix(c[0], c[1]), mix(c[1], c[2]), mix(c[2], c[3]));
    let (e, f) = (mix(a, b), mix(b, d));
    [c[0], a, e, mix(e, f)]
}

/// Cuts the end of the curve where it leaves the area holding that end, if it ever does.
pub fn clip(curve: &mut Vec<Pt>, inside: impl Fn(Pt) -> bool) {
    if !inside(curve[curve.len() - 1]) {
        return;
    }
    for first in (0..curve.len() - 1).step_by(3).rev() {
        let c = &curve[first..first + 4];
        let within = |t: f64| inside(split(c, t)[3]);
        if let Some(i) = (0..8).rev().find(|&i| !within(i as f64 / 8.0)) {
            let cut = split(c, bisect((i + 1) as f64 / 8.0, i as f64 / 8.0, within));
            curve.truncate(first);
            curve.extend(cut);
            return;
        }
    }
}

/// A piece of an arrowhead; the flags tell whether it is filled.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Poly(Vec<Pt>, bool),
    Line(Pt, Pt),
    Dot(Pt, f64, bool),
}

/// Name, length and corners (distance from the tip, offset to the side) of a simple arrowhead.
type Simple = (&'static str, f64, &'static [Pt]);
const SIMPLE: [Simple; 9] = [
    ("normal", 10.0, &[(0.0, 0.0), (10.0, 3.5), (10.0, -3.5)]),
    ("inv", 10.0, &[(10.0, 0.0), (0.0, 3.5), (0.0, -3.5)]),
    ("vee", 10.0, &[(0.0, 0.0), (10.0, 4.5), (6.0, 0.0), (10.0, -4.5)]),
    ("crow", 10.0, &[(10.0, 0.0), (0.0, 4.5), (5.0, 0.0), (0.0, -4.5)]),
    ("diamond", 12.0, &[(0.0, 0.0), (6.0, 4.0), (12.0, 0.0), (6.0, -4.0)]),
    ("box", 8.0, &[(0.0, 4.0), (8.0, 4.0), (8.0, -4.0), (0.0, -4.0)]),
    ("tee", 5.0, &[(1.0, 5.0), (3.0, 5.0), (3.0, -5.0), (1.0, -5.0)]),
    ("dot", 8.0, &[]),
    ("none", 0.0, &[]),
];

/// An arrow type such as `normal`, `odot` or `teevee`, as (part, filled, side) from the tip.
pub struct Arrow(Vec<(&'static Simple, bool, char)>);

impl Arrow {
    pub fn new(spec: &str) -> Arrow {
        let mut rest = match spec {
            "empty" => "onormal",
            "open" => "vee",
            "halfopen" => "lvee",
            "invempty" => "oinv",
            "ediamond" => "odiamond",
            _ => spec,
        };
        let mut parts = vec![];
        let (mut filled, mut side) = (true, ' ');
        while parts.len() < 4 {
            if let Some(part) = SIMPLE.iter().find(|p| rest.starts_with(p.0)) {
                parts.push((part, filled, side));
                (filled, side) = (true, ' ');
                rest = &rest[part.0.len()..];
                continue;
            }
            match rest.chars().next() {
                Some('o') => filled = false,
                Some(c @ ('l' | 'r')) => side = c,
                _ => break,
            }
            rest = &rest[1..];
        }
        Arrow(parts)
    }

    pub fn length(&self) -> f64 {
        self.0.iter().map(|p| p.0.1).sum()
    }

    /// Shapes for an arrow ending at `tip`, with the edge arriving from `base`.
    pub fn marks(&self, tip: Pt, base: Pt, scale: f64) -> Vec<Mark> {
        let (dx, dy) = (base.0 - tip.0, base.1 - tip.1);
        let len = dx.hypot(dy).max(1e-9);
        let (dx, dy) = (dx / len * scale, dy / len * scale);
        let mut out = vec![];
        let mut from = 0.0;
        for &(&(name, len, corners), filled, side) in &self.0 {
            let at = |(a, b): Pt| {
                let b = match side {
                    'l' => b.min(0.0),
                    'r' => b.max(0.0),
                    _ => b,
                };
                let a = a + from;
                (tip.0 + dx * a - dy * b, tip.1 + dy * a + dx * b)
            };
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
#[derive(Clone, Debug, Default)]
pub struct Field<'g> {
    pub text: Option<Text<'g>>,
    port: Option<String>,
    pub kids: Vec<Field<'g>>,
    /// Smallest size.
    pub size: Pt,
    /// Relative to the node centre, once placed.
    pub rect: Rect,
}

impl<'g> Field<'g> {
    /// `None` if the braces do not match.
    pub fn parse(label: &str, a: &Attrs<'g>, names: Names, across: bool) -> Option<Self> {
        let mut chars = label.chars().peekable();
        let leaf = |text: &str| {
            let text = Text::new(text, Font::new(a), names);
            let (w, h) = label_margin(a);
            let size = (text.size.0 + 2.0 * w, text.size.1 + 2.0 * h);
            Field { text: Some(text), size, ..Field::default() }
        };
        let root = Self::fields(&mut chars, &leaf, across, 0)?;
        chars.next().is_none().then_some(root)
    }

    /// Fields up to a `}` or the end, side by side if `across`.
    fn fields(
        s: &mut Peekable<Chars>,
        leaf: &dyn Fn(&str) -> Self,
        across: bool,
        depth: u32,
    ) -> Option<Self> {
        let mut all = Field::default();
        loop {
            let (mut text, mut port, mut group) = (String::new(), None, None);
            while let Some(c) = s.next_if(|c| !"|}".contains(*c)) {
                match c {
                    '{' if depth < 100 => {
                        group = Some(Self::fields(s, leaf, !across, depth + 1)?);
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
            let blank = |c: char| c.is_whitespace() && c != '\u{a0}';
            let field = group.unwrap_or_else(|| leaf(text.trim_matches(blank)));
            let ((w, h), (kw, kh)) = (all.size, field.size);
            all.size = if across { (w + kw, h.max(kh)) } else { (w.max(kw), h + kh) };
            all.kids.push(Field { port, ..field });
            if s.next_if_eq(&'|').is_none() {
                return Some(all);
            }
        }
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
        let src = "graph { a [margin=0 fontname=Courier fontsize=10] }";
        let g = parse(src, &[]).remove(0).unwrap();
        let a = Attrs::new(&g.nodes[0].attrs);
        let field = |s| Field::parse(s, &a, &[], true);
        let mut f = field(r"<a>x\|y | {<b> 1|{2|<c>\{}}").unwrap();
        assert_eq!(f.size, (30.0, 24.0));
        f.place([0.0, 0.0, 34.0, 24.0], true);
        assert_eq!(f.find("a"), Some([0.0, 0.0, 20.0, 24.0]));
        assert_eq!(f.find("b"), Some([20.0, 0.0, 34.0, 12.0]));
        assert_eq!(f.find("c"), Some([27.0, 12.0, 34.0, 24.0]));
        assert!(field("{a|b").is_none() && field("a}").is_none() && field("<p").is_none());
    }

    #[test]
    fn clipping() {
        let mut c = vec![(0.0, 0.0), (0.0, 30.0), (0.0, 60.0), (0.0, 90.0)];
        clip(&mut c, |p| p.1 > 60.0);
        assert!(c[0].1 == 0.0 && (c[3].1 - 60.0).abs() < 0.1);
        let before = c.clone();
        clip(&mut c, |_| true);
        assert_eq!(c, before);
    }

    #[test]
    fn arrows() {
        let a = Arrow::new("odotnormal");
        assert_eq!(a.length(), 18.0);
        assert_eq!(a.marks((0.0, 0.0), (0.0, -9.0), 1.0)[0], Mark::Dot((0.0, -4.0), 4.0, false));
        for odd in ["", "o", "lll", "zz", "normalé", "none"] {
            assert!(Arrow::new(odd).marks((0.0, 0.0), (0.0, 0.0), 1.0).len() < 2);
        }
    }
}
