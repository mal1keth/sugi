//! `score [-H] file...`: drawing quality from Graphviz `-Tplain` output, one tab separated line
//! per file (`-H` adds a header). Lengths are in inches.
use std::collections::HashMap;

type Pt = (f64, f64);
type Seg = (Pt, Pt);

/// Curves this close run together: hits along such a stretch are one crossing.
const HAIR: f64 = 0.02;
/// Edges stop an arrowhead short of a node; meetings this close to a shared end are not crossings.
const ARROW: f64 = 0.15;
/// Largest distance between a flattened curve and the real one.
const FLAT: f64 = 0.01;
/// Segment pairs to test before crossings are estimated from the edges done so far.
const BUDGET: u64 = 500_000_000;

const HEADER: &str = "file\tnodes\tedges\tcrossings\tedge_len\tlen_per_edge\twidth\theight\tarea\t\
                      node_overlaps\tedge_node_hits\tup_edges\tbends";

fn main() {
    for arg in std::env::args().skip(1) {
        if arg == "-H" {
            println!("{HEADER}");
            continue;
        }
        match std::fs::read(&arg) {
            Ok(text) => {
                println!("{arg}\t{}", score(&parse(&String::from_utf8_lossy(&text)), BUDGET))
            }
            Err(e) => {
                eprintln!("{arg}: {e}");
                std::process::exit(1);
            }
        }
    }
}

#[derive(Default)]
struct Drawing {
    /// Lower left and upper right corners.
    nodes: Vec<Seg>,
    /// Tail, head and flattened curve.
    edges: Vec<(usize, usize, Vec<Pt>)>,
}

/// Splits off the next word of a record: bare, "quoted" or <html>. Drops an edge's `:port`.
fn word<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let s = rest.trim_start_matches([' ', '\r']);
    let b = s.as_bytes();
    let (mut i, mut quoted, mut depth, mut name) = (0, false, 0, None);
    while i < b.len() {
        match b[i] {
            b'\\' if quoted => i += 1,
            b'"' if depth == 0 => quoted = !quoted,
            _ if quoted => {}
            b'<' if i == 0 || depth > 0 => depth += 1,
            b'>' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            b':' => name = name.or(Some(i)),
            b' ' | b'\n' => break,
            _ => {}
        }
        i += 1;
    }
    let i = i.min(b.len());
    *rest = &s[i..];
    (i > 0).then(|| &s[..name.unwrap_or(i)])
}

fn parse(text: &str) -> Drawing {
    let mut d = Drawing::default();
    let mut ids = HashMap::new();
    let mut rest = text;
    // Graphviz prints five significant digits, a visible error in wide drawings. Rounding every
    // file that way gives no tool credit for printing more.
    let num = |s: &mut &str| {
        let x: f64 = word(s).and_then(|w| w.parse().ok()).unwrap_or(0.0);
        let unit = 10f64.powf(x.abs().max(1e-9).log10().floor() - 4.0);
        (x / unit).round() * unit
    };
    while !rest.is_empty() {
        match word(&mut rest) {
            Some("node") => {
                ids.insert(word(&mut rest).unwrap_or(""), d.nodes.len());
                let [x, y, w, h] = [(); 4].map(|_| num(&mut rest));
                d.nodes.push(((x - w / 2.0, y - h / 2.0), (x + w / 2.0, y + h / 2.0)));
            }
            Some("edge") => {
                let [t, h] = [(); 2].map(|_| word(&mut rest).and_then(|w| ids.get(w)).copied());
                let n = num(&mut rest) as usize;
                let points: Vec<Pt> = (0..n).map(|_| (num(&mut rest), num(&mut rest))).collect();
                let (t, h) = (t.unwrap_or(usize::MAX), h.unwrap_or(usize::MAX));
                d.edges.push((t, h, flatten(&points)));
            }
            _ => {}
        }
        while word(&mut rest).is_some() {}
        rest = rest.strip_prefix('\n').unwrap_or(rest);
    }
    d
}

fn dist(a: Pt, b: Pt) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Distance from `p` to a box, 0 inside.
fn gap(p: Pt, (lo, hi): Seg) -> f64 {
    let out = |v: f64, lo: f64, hi: f64| (lo - v).max(v - hi).max(0.0);
    out(p.0, lo.0, hi.0).hypot(out(p.1, lo.1, hi.1))
}

/// Points on a chain of cubic Beziers. With `concentrate=true` Graphviz lists several chains back
/// to back, each starting 2pt after the last; the point count tells how many to look for.
fn flatten(p: &[Pt]) -> Vec<Pt> {
    let mut chains = (p.len() + 2) % 3;
    let mut out: Vec<Pt> = p.first().copied().into_iter().collect();
    let mut i = 0;
    while i + 3 < p.len() {
        let [a, b, c, d] = [p[i], p[i + 1], p[i + 2], p[i + 3]];
        let bow = |a: Pt, b: Pt, c: Pt| (a.0 - 2.0 * b.0 + c.0).hypot(a.1 - 2.0 * b.1 + c.1);
        let n = (0.75 * bow(a, b, c).max(bow(b, c, d)) / FLAT).sqrt().ceil().max(1.0);
        for k in 1..=n as usize {
            let t = k as f64 / n;
            let s = 1.0 - t;
            let w = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
            let at = |a, b, c, d| w[0] * a + w[1] * b + w[2] * c + w[3] * d;
            out.push((at(a.0, b.0, c.0, d.0), at(a.1, b.1, c.1, d.1)));
        }
        i += 3;
        if chains > 0 && i + 4 < p.len() && dist(p[i], p[i + 1]) < 0.03 {
            chains -= 1;
            i += 1;
            out.push(p[i]);
        }
    }
    out.extend(p.iter().skip(i + 1));
    straighten(&out)
}

/// Drops points that repeat or lie on a straight run.
fn straighten(p: &[Pt]) -> Vec<Pt> {
    let mut out: Vec<Pt> = vec![];
    for (i, &q) in p.iter().enumerate() {
        let last = i + 1 == p.len();
        if out.last().is_some_and(|&o| dist(o, q) < FLAT && !last) {
            continue;
        }
        if let [.., a, b] = out[..] {
            let (u, v) = ((b.0 - a.0, b.1 - a.1), (q.0 - b.0, q.1 - b.1));
            let cross = (u.0 * v.1 - u.1 * v.0).abs();
            if cross <= 1e-9 && u.0 * v.0 + u.1 * v.1 >= 0.0 {
                out.pop();
            }
        }
        out.push(q);
    }
    out
}

/// Uniform buckets over the drawing; each cell lists the items that touch it.
struct Grid {
    lo: Pt,
    cell: Pt,
    cols: usize,
    rows: usize,
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    fn new((lo, hi): Seg, cell: Pt) -> Grid {
        let cell = (cell.0.max(HAIR), cell.1.max(HAIR));
        let cols = ((hi.0 - lo.0) / cell.0) as usize + 1;
        let rows = ((hi.1 - lo.1) / cell.1) as usize + 1;
        Grid { lo, cell, cols, rows, start: vec![0; cols * rows + 1], items: vec![] }
    }

    /// `visit(i, f)` must call `f` with every cell of item `i`.
    fn fill(&mut self, n: usize, visit: impl Fn(&Grid, usize, &mut dyn FnMut(usize))) {
        let mut start = vec![0u32; self.start.len()];
        for i in 0..n {
            visit(self, i, &mut |c| start[c + 1] += 1);
        }
        for c in 1..start.len() {
            start[c] += start[c - 1];
        }
        let mut next = start.clone();
        let mut items = vec![0; start[start.len() - 1] as usize];
        for i in 0..n {
            visit(self, i, &mut |c| {
                items[next[c] as usize] = i as u32;
                next[c] += 1;
            });
        }
        (self.start, self.items) = (start, items);
    }

    fn col(&self, x: f64) -> usize {
        (((x - self.lo.0) / self.cell.0) as usize).min(self.cols - 1)
    }

    fn row(&self, y: f64) -> usize {
        (((y - self.lo.1) / self.cell.1) as usize).min(self.rows - 1)
    }

    fn at(&self, p: Pt) -> usize {
        self.row(p.1) * self.cols + self.col(p.0)
    }

    fn cell(&self, c: usize) -> &[u32] {
        &self.items[self.start[c] as usize..self.start[c + 1] as usize]
    }

    fn rect(&self, (lo, hi): Seg, f: &mut dyn FnMut(usize)) {
        for r in self.row(lo.1)..=self.row(hi.1) {
            for c in self.col(lo.0)..=self.col(hi.0) {
                f(r * self.cols + c);
            }
        }
    }

    /// Cells along a segment, a little generous so that rounding never misses one.
    fn along(&self, (a, b): Seg, f: &mut dyn FnMut(usize)) {
        const EPS: f64 = 1e-6;
        let (a, b) = if a.1 <= b.1 { (a, b) } else { (b, a) };
        let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
        for r in self.row(a.1 - EPS)..=self.row(b.1 + EPS) {
            let y = self.lo.1 + r as f64 * self.cell.1;
            let x = |y: f64| a.0 + (b.0 - a.0) * ((y - a.1) / (b.1 - a.1)).clamp(0.0, 1.0);
            let (p, q) = if b.1 - a.1 < 10.0 * EPS {
                (lo, hi)
            } else {
                (x(y - EPS), x(y + self.cell.1 + EPS))
            };
            for c in self.col(p.min(q) - EPS)..=self.col(p.max(q) + EPS) {
                f(r * self.cols + c);
            }
        }
    }
}

/// Where two segments cross. A point on the other line counts as above it, so crossing exactly at
/// a joint of a polyline is seen once, and coincident runs never cross.
fn cross((a, b): Seg, (c, d): Seg) -> Option<Pt> {
    let side = |p: Pt, q: Pt, r: Pt| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (s, t) = (side(c, d, a), side(c, d, b));
    if (s < 0.0) == (t < 0.0) || (side(a, b, c) < 0.0) == (side(a, b, d) < 0.0) {
        return None;
    }
    let k = s / (s - t);
    Some((a.0 + k * (b.0 - a.0), a.1 + k * (b.1 - a.1)))
}

/// A crossing of two edges: the other edge, the segment and distance along it on the lower numbered
/// edge, the segment on the higher one, the point.
type Hit = (u32, usize, f64, usize, Pt);

/// Whether two curves stay within a hair of each other between consecutive hits.
fn together(segs: &[Seg], p: &Hit, q: &Hit) -> bool {
    let mut from = p.4;
    (p.1..=q.1).all(|s| {
        let to = if s == q.1 { q.4 } else { segs[s].1 };
        let mid = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
        from = to;
        (p.3.min(q.3)..=p.3.max(q.3)).any(|t| {
            let (a, b) = segs[t];
            let (ab, am) = ((b.0 - a.0, b.1 - a.1), (mid.0 - a.0, mid.1 - a.1));
            let along = (ab.0 * am.0 + ab.1 * am.1) / (ab.0 * ab.0 + ab.1 * ab.1).max(1e-18);
            let k = along.clamp(0.0, 1.0);
            dist(mid, (a.0 + k * ab.0, a.1 + k * ab.1)) < HAIR
        })
    })
}

/// Counts proper crossings between different edges, and whether the count is an estimate.
fn crossings(d: &Drawing, bounds: Seg, budget: u64) -> (f64, bool) {
    let mut segs: Vec<Seg> = vec![];
    let mut owner = vec![];
    let mut first = vec![0];
    for (e, (_, _, line)) in d.edges.iter().enumerate() {
        segs.extend(line.windows(2).map(|w| (w[0], w[1])));
        owner.resize(segs.len(), e as u32);
        first.push(segs.len());
    }
    if segs.is_empty() {
        return (0.0, false);
    }
    // About one cell per segment, shaped like the average segment, which keeps bundles of nearly
    // parallel edges apart; larger if long segments would each fill many cells.
    let n = segs.len() as f64;
    let mean = |f: fn(&Seg) -> f64| segs.iter().map(f).sum::<f64>() / n;
    let (dx, dy) = (mean(|s| (s.0.0 - s.1.0).abs()), mean(|s| (s.0.1 - s.1.1).abs()));
    let area = (bounds.1.0 - bounds.0.0) * (bounds.1.1 - bounds.0.1);
    let scale = (area / n / (dx * dy).max(1e-9)).sqrt().max(0.5);
    let mut grid = Grid::new(bounds, (dx * scale, dy * scale));
    grid.fill(segs.len(), |g, i, f| g.along(segs[i], f));

    // Edges in a scattered fixed order, each against all others: every crossing is seen twice, and
    // stopping early leaves an even sample.
    let count = d.edges.len();
    let mut step = (count as f64 * 0.618) as usize + 1;
    let gcd = |mut a: usize, mut b: usize| {
        while b > 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    while gcd(step, count) != 1 {
        step += 1;
    }
    let (mut tests, mut total) = (0, 0u64);
    let mut hits: Vec<Hit> = vec![];
    for k in 0..count {
        if tests > budget {
            return (total as f64 / 2.0 * count as f64 / k as f64, true);
        }
        let e = k * step % count;
        hits.clear();
        for s in first[e]..first[e + 1] {
            grid.along(segs[s], &mut |c| {
                tests += grid.cell(c).len() as u64;
                for &t in grid.cell(c) {
                    // The same argument order both times gives the same point both times.
                    let (o, t) = (owner[t as usize], t as usize);
                    let (lower, upper) = (s.min(t), s.max(t));
                    if let Some(p) = cross(segs[lower], segs[upper])
                        && o != e as u32
                        && grid.at(p) == c
                    {
                        hits.push((o, lower, dist(segs[lower].0, p), upper, p));
                    }
                }
            });
        }
        hits.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in hits.chunk_by(|a, b| a.0 == b.0) {
            let (t, h, _) = d.edges[e];
            let (u, v, _) = d.edges[pair[0].0 as usize];
            let shared = [t, h].map(|n| d.nodes.get(n).filter(|_| n == u || n == v));
            let mut last = None;
            for hit in pair {
                if !shared.iter().flatten().any(|&&n| gap(hit.4, n) < ARROW) {
                    total += !last.is_some_and(|l| together(&segs, l, hit)) as u64;
                    last = Some(hit);
                }
            }
        }
    }
    (total as f64 / 2.0, false)
}

/// Whether a segment enters the open box.
fn enters((a, b): Seg, (lo, hi): Seg) -> bool {
    let (mut from, mut to) = (0f64, 1f64);
    for (p, q, lo, hi) in [(a.0, b.0, lo.0, hi.0), (a.1, b.1, lo.1, hi.1)] {
        let (s, t) = ((lo - p) / (q - p), (hi - p) / (q - p));
        if p == q {
            if p <= lo || p >= hi {
                return false;
            }
        } else {
            from = from.max(s.min(t));
            to = to.min(s.max(t));
        }
    }
    from < to
}

/// Overlapping node pairs, and passes of an edge through the inner 80% of a node not its own.
fn node_clashes(d: &Drawing, bounds: Seg) -> (usize, usize) {
    let area = |(lo, hi): Seg| (hi.0 - lo.0).max(0.0) * (hi.1 - lo.1).max(0.0);
    let cell = (area(bounds) / (d.nodes.len() + 1) as f64).sqrt();
    let mut grid = Grid::new(bounds, (cell, cell));
    grid.fill(d.nodes.len(), |g, i, f| g.rect(d.nodes[i], f));

    let mut overlaps = 0;
    for c in 0..grid.start.len() - 1 {
        let list = grid.cell(c);
        for (i, &a) in list.iter().enumerate() {
            for &b in &list[i + 1..] {
                let (a, b) = (d.nodes[a as usize], d.nodes[b as usize]);
                let both =
                    ((a.0.0.max(b.0.0), a.0.1.max(b.0.1)), (a.1.0.min(b.1.0), a.1.1.min(b.1.1)));
                let share = area(both) > 0.01 * area(a).min(area(b));
                overlaps += (share && grid.at(both.0) == c) as usize;
            }
        }
    }

    let (mut hits, mut seen) = (0, vec![usize::MAX; d.nodes.len()]);
    for (e, (t, h, line)) in d.edges.iter().enumerate() {
        for w in line.windows(2) {
            grid.along((w[0], w[1]), &mut |c| {
                for &n in grid.cell(c) {
                    let n = n as usize;
                    let (lo, hi) = d.nodes[n];
                    let (dx, dy) = ((hi.0 - lo.0) * 0.1, (hi.1 - lo.1) * 0.1);
                    let inner = ((lo.0 + dx, lo.1 + dy), (hi.0 - dx, hi.1 - dy));
                    if n != *t && n != *h && seen[n] != e && enters((w[0], w[1]), inner) {
                        seen[n] = e;
                        hits += 1;
                    }
                }
            });
        }
    }
    (overlaps, hits)
}

/// Edges running against the flow: along the axis and direction that most edges agree on.
fn against_flow(d: &Drawing) -> usize {
    let mut n = [[0; 2]; 2];
    for &(t, h, _) in &d.edges {
        if let (Some(t), Some(h)) = (d.nodes.get(t), d.nodes.get(h)) {
            let delta = [h.0.0 + h.1.0 - t.0.0 - t.1.0, h.0.1 + h.1.1 - t.0.1 - t.1.1];
            for (n, delta) in n.iter_mut().zip(delta) {
                if delta.abs() > HAIR {
                    n[(delta > 0.0) as usize] += 1;
                }
            }
        }
    }
    let [x, y] = n.map(|n| (n[0].max(n[1]), n[0].min(n[1])));
    if x.0 > y.0 { x.1 } else { y.1 }
}

fn score(d: &Drawing, budget: u64) -> String {
    let (mut length, mut bends) = (0.0, 0.0);
    for (_, _, line) in &d.edges {
        length += line.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();
        for w in line.windows(3) {
            let (u, v) = ((w[1].0 - w[0].0, w[1].1 - w[0].1), (w[2].0 - w[1].0, w[2].1 - w[1].1));
            bends += (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1).abs();
        }
    }
    bends /= std::f64::consts::FRAC_PI_2;
    let corners = d.nodes.iter().flat_map(|n| [n.0, n.1]);
    let bounds = corners
        .chain(d.edges.iter().flat_map(|e| e.2.iter().copied()))
        .map(|p| (p, p))
        .reduce(|(l, h), (p, _)| ((l.0.min(p.0), l.1.min(p.1)), (h.0.max(p.0), h.1.max(p.1))))
        .unwrap_or_default();
    let (width, height) = (bounds.1.0 - bounds.0.0, bounds.1.1 - bounds.0.1);
    let (crossings, sampled) = crossings(d, bounds, budget);
    let (overlaps, hits) = node_clashes(d, bounds);
    format!(
        "{}\t{}\t{}{crossings:.0}\t{length:.1}\t{:.3}\t{width:.2}\t{height:.2}\t{:.1}\t{overlaps}\t{hits}\t{}\t{bends:.1}",
        d.nodes.len(),
        d.edges.len(),
        if sampled { "~" } else { "" },
        length / d.edges.len().max(1) as f64,
        width * height,
        against_flow(d),
    )
}

// Run with `cargo test --release --example score`.
#[cfg(test)]
mod tests {
    use super::*;

    /// A square of nodes with both diagonals, a side through a fifth node, an upward side, and a
    /// sixth node on top of a corner.
    const SQUARE: &str = r#"graph 1 4 4
node "a \"1\"" 1 3 0.5 0.5 <<b>x
"y</b>> solid box black lightgrey
node b 3 3 0.5 0.5 "two
lines" solid box black lightgrey
node "c c" 1 1 0.5 0.5 "" solid box black lightgrey
node d 3 1 0.5 0.5 d solid box black lightgrey
node e 1 2 0.5 0.5 e solid box black lightgrey
node f 3.2 1 0.5 0.5 f solid box black lightgrey
edge "a \"1\"":p:s d 4 1 3 1.5 2.5 2.5 1.5 3 1 "a label" 2 2 solid black
edge b "c c":"q r" 4 3 3 2.5 2.5 1.5 1.5 1 1 solid black
edge "a \"1\"" "c c" 4 1 3 1 2.5000004 1 1.5 0.9999999 1 solid black
edge d b 7 3 1 3 1.2 3 1.5 3 2 3 2.5 3 2.6 3 3 solid black
stop
"#;

    #[test]
    fn known_drawing() {
        // Two diagonals and two sides of 2 inches: 4 sqrt 2 + 4.
        let expect = "6\t4\t1\t9.7\t2.414\t2.70\t2.50\t6.8\t1\t1\t1\t0.0";
        assert_eq!(score(&parse(SQUARE), BUDGET), expect);
    }

    #[test]
    fn meetings_at_a_shared_end_do_not_count() {
        // Both edges end at `a`: the crossing half way counts, the one beside `a` does not.
        let text = "node a 0 0 1 1 a\nnode b 9 9 1 1 b\nnode c 0 9 1 1 c\n\
            edge b a 4 9 9 6 6 3 3 0 0\n\
            edge c a 7 0 9 0 9 6 3 6 3 6 3 0.45 0.505 0.45 0.505\n";
        let d = parse(text);
        assert_eq!(crossings(&d, ((-0.5, -0.5), (9.5, 9.5)), BUDGET), (1.0, false));
    }

    #[test]
    fn a_shared_stretch_is_one_crossing() {
        // `b` weaves around `a` within a hair, leaves it and crosses back.
        let line = |ys: &[f64]| ys.iter().enumerate().map(|(i, &y)| (i as f64, y)).collect();
        let a = line(&[0.0; 9]);
        let b = line(&[1.0, -0.01, 0.01, -0.01, 0.01, -0.01, -1.0, 0.5, 1.0]);
        let d = Drawing { nodes: vec![], edges: vec![(0, 1, a), (2, 3, b)] };
        assert_eq!(crossings(&d, ((0.0, -1.0), (8.0, 1.0)), BUDGET), (2.0, false));
    }

    #[test]
    fn curves() {
        // A quarter circle turns by one right angle.
        let k = 0.5523;
        let arc = flatten(&[(0.0, 1.0), (k, 1.0), (1.0, k), (1.0, 0.0)]);
        let length: f64 = arc.windows(2).map(|w| dist(w[0], w[1])).sum();
        assert!((length - std::f64::consts::FRAC_PI_2).abs() < 0.01);
        // Two chains back to back, as `concentrate=true` prints them.
        let y = [9.0, 8.0, 6.0, 5.0, 4.98, 4.0, 3.0, 1.0];
        assert_eq!(flatten(&y.map(|y| (0.0, y))), [(0.0, 9.0), (0.0, 1.0)]);
    }

    #[test]
    fn crossings_match_brute_force() {
        let mut seed = 7u64;
        let mut random = |scale: f64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 40) as f64 / (1u64 << 24) as f64 * scale
        };
        for (edges, size, stride) in [(40, 10.0, 10.0), (300, 60.0, 3.0), (300, 2.0, 0.4)] {
            let mut d = Drawing::default();
            for _ in 0..edges {
                let mut p = (random(size), random(size));
                let line = (0..12).map(|_| {
                    p = (p.0 + random(stride) - stride / 2.0, p.1 + random(stride) - stride / 2.0);
                    p
                });
                d.edges.push((usize::MAX, usize::MAX, line.collect()));
            }
            let mut brute = 0;
            for (i, a) in d.edges.iter().enumerate() {
                for b in &d.edges[i + 1..] {
                    let segs: Vec<Seg> = [&a.2, &b.2]
                        .iter()
                        .flat_map(|l| l.windows(2))
                        .map(|w| (w[0], w[1]))
                        .collect();
                    let mut hits: Vec<Hit> = vec![];
                    for (i, &(p, q)) in segs[..11].iter().enumerate() {
                        for (j, &(r, s)) in segs.iter().enumerate().skip(11) {
                            // Solve p + t (q - p) = r + u (s - r).
                            let (ax, ay, bx, by) = (q.0 - p.0, q.1 - p.1, s.0 - r.0, s.1 - r.1);
                            let det = ax * by - ay * bx;
                            let t = ((r.0 - p.0) * by - (r.1 - p.1) * bx) / det;
                            let u = ((r.0 - p.0) * ay - (r.1 - p.1) * ax) / det;
                            if (0.0..1.0).contains(&t) && (0.0..1.0).contains(&u) {
                                hits.push((0, i, t, j, (p.0 + t * ax, p.1 + t * ay)));
                            }
                        }
                    }
                    hits.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    brute += hits.len()
                        - hits.windows(2).filter(|w| together(&segs, &w[0], &w[1])).count();
                }
            }
            let far = size + 12.0 * stride;
            let bounds = ((-far, -far), (far, far));
            assert_eq!(crossings(&d, bounds, u64::MAX), (brute as f64, false));
            // An estimate from part of the work lands close.
            let work = (12..).find(|w| !crossings(&d, bounds, 2 << w).1).unwrap();
            let (guess, sampled) = crossings(&d, bounds, 1 << work);
            assert!(sampled && (guess / brute as f64 - 1.0).abs() < 0.2, "{guess} for {brute}");
        }
    }
}
