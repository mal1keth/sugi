//! Draws edges as Bezier curves through the free space between vertices.
//!
//! Every layer an edge passes is a gate, as wide as the space between the nodes either side of its
//! bend. The shortest path through the gates (a taut string) is found in linear time, then rounded
//! by cubics that are functions of y, which makes staying inside the gates cheap to check.
use crate::{
    position::Coords,
    types::{Input, Kind, Layers, Port, Pt, Splines, Vertex},
};
use std::collections::VecDeque;

/// Free space kept beside nodes and between edges squeezed past the same node.
const CLEAR: f64 = 4.0;

/// Curves and label centres, one per input edge.
pub fn route(input: &Input, layers: &Layers, at: &Coords) -> (Vec<Vec<Pt>>, Vec<Option<Pt>>) {
    let mut labels = vec![None; input.edges.len()];
    for (v, p) in layers.verts.iter().zip(&at.verts) {
        if let Kind::Label(e) = v.kind {
            labels[e as usize] = Some((p.0 + (v.right - v.left) / 2.0, p.1));
        }
    }
    let mut curves = vec![Vec::new(); input.edges.len()];
    if input.splines == Splines::None {
        return (curves, labels);
    }
    let paths = &layers.paths;
    let key = |e: usize| {
        let p = &paths[e];
        let (a, b) = (p.first().copied(), p.last().copied());
        (a.min(b), a.max(b), p.get(1).filter(|_| p.len() > 2))
    };
    let mut edges: Vec<usize> = (0..curves.len()).filter(|&e| !paths[e].is_empty()).collect();
    edges.sort_by_key(|&e| key(e));
    let view = View::new(input, layers, at);
    let slots = slots(layers);
    let mut router = Router { input, layers, at, view, slots, gates: vec![], out: vec![] };
    for group in edges.chunk_by(|&a, &b| key(a) == key(b)) {
        let mut reach = 0.0;
        for (i, &e) in group.iter().enumerate() {
            let path = &paths[e];
            router.out.clear();
            if path.len() == 1 {
                labels[e] = router.around(e, path[0], &mut reach);
            } else if router.rank(path[0]) == router.rank(path[1]) {
                router.beside(e, path, (i, group.len()), labels[e]);
            } else {
                router.down(e, path, (i, group.len()));
            }
            curves[e] = router.out.clone();
        }
    }
    (curves, labels)
}

/// Distance between `n` parallel edges.
pub fn fan(input: &Input, n: usize) -> f64 {
    input.nodesep / 2.0 / (1.0 + n as f64 / 16.0)
}

/// A place among so many side by side.
type Slot = (usize, usize);

/// The slots of each edge among all that leave its upper end downwards and its lower end upwards,
/// ordered by where they go, so that edges squeezed past the same corner do not merge.
fn slots(layers: &Layers) -> Vec<[Slot; 2]> {
    let mut pos = vec![0; layers.verts.len()];
    for row in &layers.ranks {
        for (i, &v) in row.iter().enumerate() {
            pos[v as usize] = i;
        }
    }
    let mut ends = Vec::with_capacity(2 * layers.paths.len());
    for (e, path) in layers.paths.iter().enumerate() {
        if let [a, b, ..] = path[..] {
            let (y, z) = (path[path.len() - 2], path[path.len() - 1]);
            ends.extend([(a, 0, pos[b as usize], e), (z, 1, pos[y as usize], e)]);
        }
    }
    ends.sort_unstable();
    let mut slots = vec![[(0, 1); 2]; layers.paths.len()];
    for group in ends.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        for (i, &(_, end, _, e)) in group.iter().enumerate() {
            slots[e][end] = (i, group.len());
        }
    }
    slots
}

/// Nothing in sight, and a cluster border, which is as tall as its layer.
const OPEN: u32 = u32::MAX;
const BORDER: u32 = u32::MAX - 1;

/// What each vertex sees on its layer, to the left and to the right.
struct View {
    /// Half the height of nodes and labels.
    tall: Vec<f64>,
    /// Nodes with empty corners.
    round: Vec<bool>,
    /// How far it can see at its centre line, and what is there.
    free: Vec<(f64, f64)>,
    near: [Vec<u32>; 2],
    /// The first thing beyond a node or label that is taller than it.
    taller: [Vec<u32>; 2],
    /// Number of nodes and labels up to and including it.
    solid: Vec<u32>,
}

impl View {
    fn new(input: &Input, layers: &Layers, at: &Coords) -> View {
        let n = layers.verts.len();
        let tall = layers.verts.iter().map(|v| match v.kind {
            Kind::Node(i) => input.nodes[i as usize].1 / 2.0,
            Kind::Label(e) => input.edges[e as usize].label.map_or(0.0, |l| l.1 / 2.0),
            _ => 0.0,
        });
        // Self-loops fill the corners.
        let round = |v: &Vertex| match v.kind {
            Kind::Node(i) => input.round.get(i as usize).is_some_and(|&r| r) && v.left == v.right,
            _ => false,
        };
        let mut view = View {
            tall: tall.collect(),
            round: layers.verts.iter().map(round).collect(),
            free: vec![(f64::NEG_INFINITY, f64::INFINITY); n],
            near: [vec![OPEN; n], vec![OPEN; n]],
            taller: [vec![OPEN; n], vec![OPEN; n]],
            solid: vec![0; n],
        };
        let mut stack = Vec::new();
        for row in &layers.ranks {
            view.scan(layers, at, 0, row.iter(), &mut stack);
            view.scan(layers, at, 1, row.iter().rev(), &mut stack);
            let mut n = 0;
            for &v in row {
                let kind = layers.verts[v as usize].kind;
                n += u32::from(matches!(kind, Kind::Node(_) | Kind::Label(_)));
                view.solid[v as usize] = n;
            }
        }
        view
    }

    /// Looks back along a row for each of its vertices. Bends do not block the view, but each
    /// keeps its distance so that edges stay apart.
    fn scan<'a>(
        &mut self,
        layers: &Layers,
        at: &Coords,
        side: usize,
        row: impl Iterator<Item = &'a u32>,
        stack: &mut Vec<u32>,
    ) {
        // Mirrored when looking right, so that the scan always goes up.
        let s = if side == 0 { 1.0 } else { -1.0 };
        let mut wall = f64::NEG_INFINITY;
        let mut last = None;
        // Nodes and labels passed, without those behind a taller one.
        stack.clear();
        for v in row.map(|&v| v as usize) {
            let vert = &layers.verts[v];
            let x = s * at.verts[v].0;
            let (near, far) =
                if side == 0 { (vert.left, vert.right) } else { (vert.right, vert.left) };
            // Borders of the clusters left behind and entered.
            let mut c = vert.cluster;
            while last != c {
                let out = last > c;
                let climb = if out { &mut last } else { &mut c };
                let Some(k) = *climb else { break };
                let (a, b) = at.clusters[k as usize];
                let border = if out == (side == 0) { b.0 } else { a.0 };
                wall = wall.max(s * border + CLEAR);
                stack.clear();
                stack.push(BORDER);
                *climb = at.parents[k as usize];
            }
            last = vert.cluster;
            let mut see =
                |x: f64| *if side == 0 { &mut self.free[v].0 } else { &mut self.free[v].1 } = s * x;
            self.near[side][v] = stack.last().copied().unwrap_or(OPEN);
            match vert.kind {
                Kind::Spine(_) => continue,
                Kind::Bend(_) => {
                    wall = wall.min(x);
                    see(wall);
                    wall += CLEAR;
                    continue;
                }
                Kind::Node(_) => see(wall.min(x - near)),
                // An edge keeps to one side of its own label.
                Kind::Label(_) if near > far => {
                    see(x);
                    self.near[side][v] = v as u32;
                }
                Kind::Label(_) => see(wall.min(x)),
            }
            wall = x + far + CLEAR;
            while stack
                .last()
                .is_some_and(|&w| w != BORDER && self.tall[w as usize] <= self.tall[v])
            {
                stack.pop();
            }
            self.taller[side][v] = stack.last().copied().unwrap_or(OPEN);
            stack.push(v as u32);
        }
    }
}

struct Router<'a> {
    input: &'a Input,
    layers: &'a Layers,
    at: &'a Coords,
    view: View,
    slots: Vec<[Slot; 2]>,
    gates: Vec<Gate>,
    out: Vec<Pt>,
}

/// The string must stay between `left` and `right` from `top` to `bottom`.
#[derive(Clone, Copy)]
struct Gate {
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

impl Router<'_> {
    fn rank(&self, v: u32) -> usize {
        self.layers.verts[v as usize].rank as usize
    }

    /// Where a port sits.
    fn port(&self, v: u32, port: &Port) -> Pt {
        let c = self.at.verts[v as usize];
        (c.0 + port.at.0, c.1 + port.at.1)
    }

    fn size(&self, v: u32) -> (f64, f64) {
        match self.layers.verts[v as usize].kind {
            Kind::Node(n) => self.input.nodes[n as usize],
            _ => (0.0, 0.0),
        }
    }

    /// Adds the free space around `v` between two heights, which gets wider with the distance from
    /// its centre line as shorter neighbours end.
    fn gate(&mut self, v: u32, from: f64, to: f64, (i, n): Slot, step: f64) {
        let (view, verts, v) = (&self.view, &self.at.verts, v as usize);
        let band = self.at.bands[self.layers.verts[v].rank as usize].1 - verts[v].1;
        let (left, right) = view.free[v];
        let step = step.min((right - left) / 2.0 / n as f64);
        let edge = |side: usize, w: u32| match (side, &self.layers.verts[w as usize]) {
            (0, vert) => verts[w as usize].0 + vert.right,
            (_, vert) => verts[w as usize].0 - vert.left,
        };
        let mut by = [view.near[0][v], view.near[1][v]];
        let mut x = [left, right];
        // Its own label is no measure for the distance to what is beyond.
        let gap = [CLEAR, -CLEAR];
        let gap = [0, 1].map(|k| match by[k] {
            w if w < BORDER && w as usize != v => x[k] - edge(k, w),
            _ => gap[k],
        });
        // Round neighbours end in three steps, others in one: the number still to come.
        let steps = |w: u32| if w < BORDER && view.round[w as usize] { 2 } else { 0 };
        let mut corner = by.map(steps);
        let top = |w: u32, corner: i32| match (w, corner) {
            (OPEN | BORDER, _) => f64::INFINITY,
            (w, 0) => view.tall[w as usize] + CLEAR,
            (w, c) => view.tall[w as usize] * (1.0 - 0.2 * f64::from(c)),
        };
        let first = self.gates.len();
        let mut below = 0.0;
        for more in (0..8).rev() {
            let height = top(by[0], corner[0]).min(top(by[1], corner[1])).min(band);
            let height = if more > 0 { height } else { band };
            let (left, right) = (x[0] + step * i as f64, x[1] - step * (n - 1 - i) as f64);
            let mut add = |top: f64, bottom: f64| {
                let (top, bottom) = (top.max(from), bottom.min(to));
                if top <= bottom && (left.is_finite() || right.is_finite()) {
                    self.gates.push(Gate { top, bottom, left, right });
                }
            };
            let y = verts[v].1;
            if below == 0.0 {
                add(y - height, y + height);
            } else {
                add(y - height, y - below);
                add(y + below, y + height);
            }
            if height >= band {
                break;
            }
            below = height;
            for k in 0..2 {
                while top(by[k], corner[k]) <= height {
                    if corner[k] > 0 {
                        corner[k] -= 1;
                        x[k] += [-0.2, 0.2][k] * self.size(by[k]).0 / 2.0;
                        continue;
                    }
                    by[k] = view.taller[k][by[k] as usize];
                    corner[k] = steps(by[k]);
                    x[k] = match by[k] {
                        OPEN => [f64::NEG_INFINITY, f64::INFINITY][k],
                        BORDER => x[k],
                        w => edge(k, w) + gap[k],
                    };
                }
            }
        }
        self.gates[first..].sort_by(|a, b| a.top.total_cmp(&b.top));
    }

    /// The `i`th of `n` parallel edges between different layers.
    fn down(&mut self, e: usize, path: &[u32], (i, n): Slot) {
        let edge = &self.input.edges[e];
        let (top, bottom) = (path[0], path[path.len() - 1]);
        let up = self.layers.verts[top as usize].kind != Kind::Node(edge.tail as u32);
        let (a, b) = (&edge.tail_port, &edge.head_port);
        let (a, b) = if up { (b, a) } else { (a, b) };
        let toward = |v: u32, p: &Port| self.port(v, p).0;
        let (lead, start, enter) = self.leave(top, a, 1.0, toward(bottom, b));
        let (tail, end, exit) = self.leave(bottom, b, -1.0, toward(top, a));
        self.out.extend(lead);

        self.gates.clear();
        let [first, last] = self.slots[e];
        let band = |v: u32| self.at.bands[self.layers.verts[v as usize].rank as usize];
        let (after, before) = (band(top).1, band(bottom).0);
        self.gate(top, start.1, after, first, CLEAR);
        for &v in &path[1..path.len() - 1] {
            self.gate(v, f64::NEG_INFINITY, f64::INFINITY, (i, n), fan(self.input, n));
        }
        self.gate(bottom, before, end.1, last, CLEAR);

        if self.out.is_empty() {
            self.out.push(start);
        }
        if end.1 - start.1 < 1.0 || self.input.splines == Splines::Line {
            self.line(end);
        } else if self.input.splines == Splines::Ortho {
            self.steps(end, e);
        } else {
            let direct = slope(start, end);
            let free = [enter, exit].iter().flatten().next().is_none();
            let straight = free && self.clear((start, direct), (end, direct), 0, CLEAR * 0.75);
            let knots = if straight { vec![start, end] } else { taut(start, end, &self.gates) };
            if self.input.splines == Splines::Polyline {
                knots[1..].iter().for_each(|&k| self.line(k));
            } else {
                let offset = fan(self.input, n) * (i as f64 - (n - 1) as f64 / 2.0);
                self.smooth(&knots, enter, exit, offset);
            }
        }
        self.out.extend(tail.iter().rev().skip(1));
        if up {
            self.out.reverse();
        }
    }

    /// How an edge gets from its port to the open: a curve around the node if the port faces the
    /// wrong way, the point it then starts from, and its direction (dx/dy) there if that matters.
    /// `s` is 1 for edges going down, -1 for up.
    fn leave(&self, v: u32, port: &Port, s: f64, toward: f64) -> (Vec<Pt>, Pt, Option<f64>) {
        let p = self.port(v, port);
        let Some((dx, dy)) = port.side else { return (vec![], p, None) };
        if dy * s > 0.1 || matches!(self.input.splines, Splines::Line | Splines::Ortho) {
            return (vec![], p, Some(dx / dy.abs().max(0.1) * s));
        }
        let turn = if dx != 0.0 { dx.signum() } else { (toward - p.0).signum() };
        let ((left, right), x) = (self.view.free[v as usize], self.at.verts[v as usize].0);
        let edge = x + turn * self.size(v).0 / 2.0;
        let room = if turn > 0.0 { right - edge } else { edge - left };
        let lane = edge + turn * (room / 2.0).clamp(1.0, self.input.nodesep / 2.0);
        let band = self.at.bands[self.rank(v)];
        let out = if s > 0.0 { band.1 + 2.0 } else { band.0 - 2.0 };
        let mut lead = vec![p];
        if dy * s < -0.1 {
            let over = p.1 - s * CLEAR * 2.0;
            lead.extend([(p.0, over), (lane, over), (lane, p.1)]);
        } else {
            let y = p.1 + s * (out - p.1).abs().min(CLEAR * 2.0);
            lead.extend([((p.0 + lane) / 2.0, p.1), (lane, (p.1 + y) / 2.0), (lane, y)]);
        }
        line(&mut lead, (lane, out));
        (lead, (lane, out), Some(0.0))
    }

    /// An edge between neighbours on one layer, or over the top of what is between them.
    fn beside(&mut self, e: usize, path: &[u32], (i, n): Slot, label: Option<Pt>) {
        let edge = &self.input.edges[e];
        let (a, b) = (self.port(path[0], &edge.tail_port), self.port(path[1], &edge.head_port));
        let (u, v) = (path[0] as usize, path[1] as usize);
        let between = self.view.solid[u].abs_diff(self.view.solid[v]);
        let faces = |p: &Port, s: f64| p.side.is_some_and(|d| d.1 * s > 0.5);
        let under = faces(&edge.tail_port, 1.0) && faces(&edge.head_port, 1.0);
        self.out.push(a);
        if self.input.splines == Splines::Line || (between <= 1 && label.is_none() && !under) {
            let bow = fan(self.input, n) * (i as f64 - (n - 1) as f64 / 2.0) * 4.0 / 3.0;
            let reach = (b.0 - a.0) / 3.0;
            // Stay clear of the layers above and below.
            let out = reach.abs().min(self.input.ranksep / 2.0);
            let pull = |p: Pt, port: &Port, dx: f64| match port.side {
                Some(d) => (p.0 + d.0 * out, p.1 + d.1 * out),
                None => (p.0 + dx, p.1 + bow),
            };
            let c = pull(a, &edge.tail_port, reach);
            self.out.extend([c, pull(b, &edge.head_port, -reach), b]);
            return;
        }
        let band = self.at.bands[self.rank(path[0])];
        let span = f64::from(between);
        let rise = CLEAR * (1 + i) as f64 + self.input.ranksep / 2.0 * span / (span + 4.0);
        let y = match (label, edge.label) {
            (Some(p), Some(l)) => p.1 + l.1 / 2.0 + 1.0,
            _ if under => band.1 + rise,
            _ => band.0 - rise,
        };
        let (left, right) = if a.0 < b.0 { (u, v) } else { (v, u) };
        let mid = (a.0 + b.0) / 2.0;
        let mut x = (self.view.free[left].1.min(mid), self.view.free[right].0.max(mid));
        if left == v {
            x = (x.1, x.0);
        }
        if self.input.splines == Splines::Curved {
            // Quarter ellipses.
            let k = 0.55;
            let mut bend = |p: Pt, q: Pt, vertical: bool| {
                let (dx, dy) = ((q.0 - p.0) * k, (q.1 - p.1) * k);
                let ends = [(p.0, p.1 + dy), (q.0 - dx, q.1), (p.0 + dx, p.1), (q.0, q.1 - dy)];
                self.out.extend(if vertical {
                    [ends[0], ends[1], q]
                } else {
                    [ends[2], ends[3], q]
                });
            };
            bend(a, (x.0, y), true);
            line(&mut self.out, (x.1, y));
            let mut bend = |p: Pt, q: Pt| {
                let (dx, dy) = ((q.0 - p.0) * k, (q.1 - p.1) * k);
                self.out.extend([(p.0 + dx, p.1), (q.0, q.1 - dy), q]);
            };
            bend((x.1, y), b);
        } else {
            [(a.0, y), (b.0, y), b].iter().for_each(|&p| self.line(p));
        }
    }

    /// A self-loop on the right, outside those already drawn up to `reach`. Returns its label.
    fn around(&mut self, e: usize, v: u32, reach: &mut f64) -> Option<Pt> {
        let edge = &self.input.edges[e];
        let (a, b) = (self.port(v, &edge.tail_port), self.port(v, &edge.head_port));
        let ((w, h), sep) = (self.size(v), self.input.nodesep);
        let c = self.at.verts[v as usize];
        let x = c.0 + w / 2.0 + *reach + sep * 0.75;
        let y = h * (0.2 + 0.2 * *reach / (*reach + 2.0 * sep));
        *reach += sep + edge.label.map_or(0.0, |l| l.0);
        self.out.push(a);
        if self.input.splines == Splines::Ortho {
            let corners = [(a.0, c.1 - y), (x, c.1 - y), (x, c.1 + y), (b.0, c.1 + y), b];
            corners.iter().for_each(|&p| self.line(p));
        } else {
            let pull = |p: Pt, port: &Port, y: f64| match port.side {
                Some(d) => (p.0 + d.0 * sep, p.1 + d.1 * sep),
                None => ((p.0 + x) / 2.0, c.1 + y),
            };
            self.out.extend([pull(a, &edge.tail_port, -y * 1.5), (x, c.1 - y), (x, c.1)]);
            self.out.extend([(x, c.1 + y), pull(b, &edge.head_port, y * 1.5), b]);
        }
        edge.label.map(|l| (x + sep / 8.0 + l.0 / 2.0, c.1))
    }

    fn line(&mut self, to: Pt) {
        line(&mut self.out, to);
    }

    /// Axis-parallel route: straight down, stepping aside only where a gate demands it.
    fn steps(&mut self, end: Pt, e: usize) {
        let mut at = *self.out.last().unwrap();
        // Spread the horizontal parts of different edges over the space between layers.
        let share = 0.2 + 0.6 * (e as f64 * 0.618_034).fract();
        for i in 0..=self.gates.len() {
            let gate = self.gates.get(i).copied();
            let gate =
                gate.unwrap_or(Gate { top: end.1, bottom: end.1, left: end.0, right: end.0 });
            let x = at.0.min(gate.right).max(gate.left);
            if x != at.0 {
                let y = at.1 + (gate.top - at.1) * share;
                self.line((at.0, y));
                self.line((x, y));
            }
            at = (x, gate.bottom);
        }
        self.line(end);
    }

    /// Rounds the string into few cubics that still pass the gates.
    fn smooth(&mut self, knots: &[Pt], enter: Option<f64>, exit: Option<f64>, offset: f64) {
        let n = knots.len();
        let first = slope(knots[0], knots[1]);
        let last = slope(knots[n - 2], knots[n - 1]);
        if n == 2 && offset != 0.0 {
            // A parallel edge without corners: bow it as far as the gates allow.
            let bow = 4.0 * offset / (knots[1].1 - knots[0].1);
            for bow in [bow, bow / 2.0, bow / 4.0, bow / 8.0] {
                let ends = [(knots[0], first + bow), (knots[1], last - bow)];
                if self.clear(ends[0], ends[1], 0, CLEAR / 2.0) {
                    return self.cubic(ends[0], ends[1]);
                }
            }
        }
        let mut dirs = vec![enter.unwrap_or(first)];
        dirs.extend(knots.windows(3).map(|k| {
            // The steeper side stays straight and the flatter one turns, in the gap between
            // layers. This keeps x monotone, and edges that meet at a node from crossing.
            let (s, t) = (slope(k[0], k[1]), slope(k[1], k[2]));
            if s * t <= 0.0 { 0.0 } else { s.abs().min(t.abs()).copysign(s) }
        }));
        dirs.push(exit.unwrap_or(last));
        let ends: Vec<(Pt, f64)> = knots.iter().copied().zip(dirs).collect();
        let mut gate = 0;
        let mut i = 0;
        while i + 1 < n {
            // Skip as many knots as one cubic can; doubling the reach keeps this linear.
            let mut j = i;
            let mut step = 1;
            while j + 1 < n && self.clear(ends[i], ends[(i + step).min(n - 1)], gate, CLEAR / 2.0) {
                j = (i + step).min(n - 1);
                step *= 2;
            }
            if j > i {
                self.cubic(ends[i], ends[j]);
            } else {
                j = i + 1;
                self.tight(ends[i], ends[j], gate);
            }
            while self.gates.get(gate).is_some_and(|g| g.bottom <= ends[j].0.1) {
                gate += 1;
            }
            i = j;
        }
    }

    /// Joins two knots by their straight line, rounding only a bit at each end.
    fn tight(&mut self, a: (Pt, f64), b: (Pt, f64), gate: usize) {
        let s = slope(a.0, b.0);
        let part = |t: f64| ((a.0.0 + (b.0.0 - a.0.0) * t, a.0.1 + (b.0.1 - a.0.1) * t), s);
        let sizes = || [0.5, 0.25, 0.125, 0.0625].into_iter();
        let head = sizes().find(|&t| self.clear(a, part(t), gate, CLEAR / 2.0));
        let tail = sizes().find(|&t| self.clear(part(1.0 - t), b, gate, CLEAR / 2.0));
        if let Some(t) = head {
            self.cubic(a, part(t));
        }
        if head.unwrap_or(0.0) + tail.unwrap_or(0.0) < 1.0 {
            self.line(part(1.0 - tail.unwrap_or(0.0)).0);
        }
        if let Some(t) = tail {
            self.cubic(part(1.0 - t), b);
        }
    }

    /// Whether the cubic x(y) with these end points and slopes stays inside the gates from
    /// number `gate` on.
    fn clear(&self, (a, da): (Pt, f64), (b, db): (Pt, f64), gate: usize, slack: f64) -> bool {
        let h = b.1 - a.1;
        // Coefficients of x(t), with t from 0 to 1.
        let (c1, w) = (da * h, b.0 - a.0);
        let (c2, c3) = (3.0 * w - 2.0 * c1 - db * h, c1 + db * h - 2.0 * w);
        let x = |t: f64| a.0 + t * (c1 + t * (c2 + t * c3));
        // Where x turns back. A straight line gives infinities or NaN, which match no gate.
        let root = (c2 * c2 - 3.0 * c1 * c3).sqrt();
        let turns = [(-c2 - root) / (3.0 * c3), (-c2 + root) / (3.0 * c3), -c1 / (2.0 * c2)];
        self.gates[gate..].iter().take_while(|g| g.top < b.1).all(|g| {
            let from = ((g.top - a.1) / h).max(0.0);
            let to = ((g.bottom - a.1) / h).min(1.0);
            let inside = |t: f64| {
                let x = x(t);
                x > g.left - slack && x < g.right + slack
            };
            inside(from) && inside(to) && turns.iter().all(|&t| !(t > from && t < to) || inside(t))
        })
    }

    fn cubic(&mut self, (a, da): (Pt, f64), (b, db): (Pt, f64)) {
        let h = (b.1 - a.1) / 3.0;
        self.out.extend([(a.0 + da * h, a.1 + h), (b.0 - db * h, b.1 - h), b]);
    }
}

/// Extends a curve by a straight segment.
fn line(out: &mut Vec<Pt>, to: Pt) {
    let from = *out.last().unwrap();
    let part = |t: f64| (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
    out.extend([part(1.0 / 3.0), part(2.0 / 3.0), to]);
}

/// dx/dy
fn slope(a: Pt, b: Pt) -> f64 {
    (b.0 - a.0) / (b.1 - a.1)
}

/// Shortest path from `start` to `end` through gates of increasing y (the funnel algorithm).
fn taut(start: Pt, end: Pt, gates: &[Gate]) -> Vec<Pt> {
    let mut knots = vec![start];
    // From the last knot, the tightest strings along the left and the right ends of the gates.
    let mut sides = [VecDeque::new(), VecDeque::new()];
    let goal = Gate { top: end.1, bottom: end.1, left: end.0, right: f64::INFINITY };
    let mut portals: Vec<Gate> = Vec::with_capacity(2 * gates.len() + 1);
    for gate in gates {
        for y in [gate.top, gate.bottom] {
            match portals.last_mut() {
                _ if y < start.1 + 0.5 || y > end.1 - 0.5 => {}
                // Where two gates meet, both hold.
                Some(p) if y < p.top + 0.5 => {
                    (p.left, p.right) = (p.left.max(gate.left), p.right.min(gate.right));
                }
                _ => portals.push(Gate { top: y, ..*gate }),
            }
        }
    }
    portals.push(goal);
    for gate in &portals {
        let y = gate.top;
        for (k, x, s) in [(0, gate.left, 1.0), (1, gate.right, -1.0)] {
            if x.is_infinite() {
                continue;
            }
            let p = (x, y);
            while let Some(&b) = sides[k].back() {
                let n = sides[k].len();
                let a = if n > 1 { sides[k][n - 2] } else { knots[knots.len() - 1] };
                if s * (slope(b, p) - slope(a, b)) < 0.0 {
                    break;
                }
                sides[k].pop_back();
            }
            sides[k].push_back(p);
            while sides[k].len() == 1 {
                // Seen straight from the last knot: whatever it passes on the other side is a corner.
                let last = knots[knots.len() - 1];
                let Some(&q) = sides[1 - k].front() else { break };
                if s * (slope(last, p) - slope(last, q)) < 0.0 {
                    break;
                }
                knots.push(q);
                sides[1 - k].pop_front();
                if q.1 >= p.1 {
                    sides[k].clear();
                }
            }
        }
    }
    knots.extend(&sides[0]);
    knots
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::position::tests::random;

    fn sample(c: &[Pt], t: f64) -> Pt {
        let u = 1.0 - t;
        let mix =
            |p: [f64; 4]| u * u * u * p[0] + 3.0 * u * t * (u * p[1] + t * p[2]) + t * t * t * p[3];
        (mix([c[0].0, c[1].0, c[2].0, c[3].0]), mix([c[0].1, c[1].1, c[2].1, c[3].1]))
    }

    #[test]
    fn curves_join_ports_and_avoid_nodes() {
        let styles = [Splines::Curved, Splines::Polyline, Splines::Ortho, Splines::Line];
        for seed in 1..300 {
            let (mut input, layers, at) = random(seed);
            input.splines = styles[seed as usize % 4];
            let (curves, _) = route(&input, &layers, &at);
            for (e, (edge, curve)) in input.edges.iter().zip(&curves).enumerate() {
                assert_eq!(curve.len() % 3, 1, "seed {seed} edge {e}");
                for (v, port, p) in [
                    (edge.tail, &edge.tail_port, curve[0]),
                    (edge.head, &edge.head_port, curve[curve.len() - 1]),
                ] {
                    let c = at.verts[v];
                    assert_eq!((c.0 + port.at.0, c.1 + port.at.1), p, "seed {seed} edge {e}");
                }
                if input.splines == Splines::Line {
                    continue;
                }
                for piece in curve.windows(4).step_by(3) {
                    for p in (0..=32).map(|i| sample(piece, f64::from(i) / 32.0)) {
                        assert!(p.0.is_finite() && p.1.is_finite());
                        for (n, &(w, h)) in input.nodes.iter().enumerate() {
                            let c = at.verts[n];
                            let (dx, dy) = ((p.0 - c.0) / w * 2.0, (p.1 - c.1) / h * 2.0);
                            let inside = if input.round[n] {
                                dx * dx + dy * dy < 1.0
                            } else {
                                dx.abs() < 1.0 && dy.abs() < 1.0
                            };
                            let own = n == edge.tail || n == edge.head;
                            assert!(
                                own || !inside,
                                "seed {seed} edge {e} hits {n} {edge:?} {curve:?} at {:?} node {c:?} {w} {h}",
                                layers.paths[e]
                                    .iter()
                                    .map(|&v| (
                                        layers.verts[v as usize].kind,
                                        at.verts[v as usize],
                                        at.bands[layers.verts[v as usize].rank as usize]
                                    ))
                                    .collect::<Vec<_>>()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn string_is_taut() {
        let gate = |y: f64, left: f64, right: f64| Gate { top: y, bottom: y, left, right };
        // Straight if it can be; otherwise it turns only where a gate forces it.
        let gates = [gate(1.0, -9.0, 9.0), gate(2.0, 5.0, 6.0), gate(3.0, -9.0, 9.0)];
        assert_eq!(taut((0.0, 0.0), (0.0, 4.0), &gates[..1]), [(0.0, 0.0), (0.0, 4.0)]);
        assert_eq!(taut((0.0, 0.0), (0.0, 4.0), &gates), [(0.0, 0.0), (5.0, 2.0), (0.0, 4.0)]);
        let zigzag = [gate(1.0, 5.0, 9.0), gate(2.0, -9.0, -5.0), gate(3.0, -5.0, -5.0)];
        let knots = [(0.0, 0.0), (5.0, 1.0), (-5.0, 2.0), (-5.0, 3.0), (0.0, 4.0)];
        assert_eq!(taut((0.0, 0.0), (0.0, 4.0), &zigzag), knots);
    }
}
