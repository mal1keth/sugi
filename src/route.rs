//! Draws edges as Bezier curves through the free space between vertices.
//!
//! Every layer an edge passes is a gate, as wide as the space between the nodes either side of its
//! bend. The shortest path through the gates (a taut string) is found in linear time, then rounded
//! by cubics that are functions of y, which makes staying inside the gates cheap to check.
use crate::{
    position::Coords,
    types::{EdgeIn, Input, Kind, Layers, Port, Pt, Splines, Vertex},
};
use std::collections::VecDeque;

/// Free space kept beside nodes and between edges squeezed past the same node.
const CLEAR: f64 = 4.0;

/// Curves and label centres, one per input edge.
pub fn route(input: &Input, layers: &Layers, at: &Coords) -> (Vec<Vec<Pt>>, Vec<Option<Pt>>) {
    let mut labels = vec![None; input.edges.len()];
    for (v, p) in layers.verts.iter().zip(&at.verts) {
        if let Kind::Label(e) = v.kind {
            // Beside its edge, or above a flat one.
            let gap = if v.left < v.right { CLEAR } else { 0.0 };
            labels[e as usize] = Some((p.0 + (v.right - v.left) / 2.0 + gap, p.1));
        }
    }
    let mut curves = vec![Vec::new(); input.edges.len()];
    if input.splines == Splines::None {
        return (curves, labels);
    }
    let paths = &layers.paths;
    let ends = |e: usize| {
        let p = &paths[e];
        (p.first().min(p.last()), p.first().max(p.last()))
    };
    let key = |e: usize| (ends(e), paths[e].get(1).filter(|_| paths[e].len() > 2));
    let mut edges: Vec<usize> = (0..curves.len()).filter(|&e| !paths[e].is_empty()).collect();
    // Of flat edges those with a label come first, on top, then those with ports facing up.
    let facing = |p: &Port| p.side.map_or(0, |d| (d.1 * 2.0) as i32);
    let lane = |e: &EdgeIn| (e.label.is_none(), facing(&e.tail_port) + facing(&e.head_port));
    edges.sort_by_key(|&e| (key(e), lane(&input.edges[e])));
    let view = View::new(input, layers, at);
    let slots = slots(layers, at);
    let mut router = Router { input, layers, at, view, slots, gates: vec![], out: vec![] };
    for pair in edges.chunk_by(|&a, &b| ends(a) == ends(b)) {
        let mut reach = [0.0; 2];
        for group in pair.chunk_by(|&a, &b| key(a) == key(b)) {
            for (i, &e) in group.iter().enumerate() {
                let (path, slot) = (&paths[e], (i, group.len()));
                router.out.clear();
                if path.len() == 1 {
                    labels[e] = router.around(e, path[0], &mut reach);
                } else if router.rank(path[0]) == router.rank(path[1]) {
                    router.beside(e, path, slot, labels[e]);
                } else {
                    router.down(e, path, slot, pair.len() > 1);
                }
                curves[e] = router.out.clone();
            }
        }
    }
    (curves, labels)
}

/// Distance between `n` parallel edges.
fn fan(input: &Input, n: usize) -> f64 {
    input.nodesep * 0.6 / (1.0 + n as f64 / 16.0)
}

/// A place among so many side by side.
type Slot = (usize, usize);

/// The slots of each edge among all that leave its upper end downwards and its lower end upwards,
/// ordered by where they go, so that edges squeezed past the same corner do not merge.
fn slots(layers: &Layers, at: &Coords) -> Vec<[Slot; 2]> {
    let pos = |v: u32| (at.verts[v as usize].0 * 8.0) as i64;
    let mut ends = Vec::with_capacity(2 * layers.paths.len());
    for (e, path) in layers.paths.iter().enumerate() {
        if let [a, b, ..] = path[..] {
            let (y, z) = (path[path.len() - 2], path[path.len() - 1]);
            ends.extend([(a, 0, pos(b), e), (z, 1, pos(y), e)]);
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
        // Self-loops fill the corners.
        let round = |v: &Vertex| match v.kind {
            Kind::Node(i) => input.round.get(i as usize).is_some_and(|&r| r) && v.left == v.right,
            _ => false,
        };
        let mut view = View {
            round: layers.verts.iter().map(round).collect(),
            free: vec![(f64::NEG_INFINITY, f64::INFINITY); n],
            near: [vec![OPEN; n], vec![OPEN; n]],
            taller: [vec![OPEN; n], vec![OPEN; n]],
            solid: vec![0; n],
        };
        let mut stack = Vec::new();
        for row in &layers.ranks {
            view.scan(input, layers, at, 0, row.iter(), &mut stack);
            view.scan(input, layers, at, 1, row.iter().rev(), &mut stack);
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
        input: &Input,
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
                *climb = input.clusters[k as usize].parent.map(|p| p as u32);
            }
            last = vert.cluster;
            let free = &mut self.free[v];
            let mut see = |x: f64| *if side == 0 { &mut free.0 } else { &mut free.1 } = s * x;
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
                    see(x + 1.0);
                    self.near[side][v] = v as u32;
                }
                Kind::Label(_) => see(wall.min(x)),
            }
            wall = x + far + CLEAR;
            while stack.last().is_some_and(|&w| w != BORDER && at.tall[w as usize] <= at.tall[v]) {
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

    /// Half the height of the layer of `v`, or of the space it needs if that is more.
    fn half(&self, v: usize) -> f64 {
        let band = self.at.bands[self.layers.verts[v].rank as usize];
        (band.1 - self.at.verts[v].1).max(self.at.tall[v] + CLEAR)
    }

    /// Adds the free space around `v` between two heights, which gets wider with the distance from
    /// its centre line as shorter neighbours end.
    fn gate(&mut self, v: u32, from: f64, to: f64, (i, n): Slot, step: f64) {
        let (view, verts, v) = (&self.view, &self.at.verts, v as usize);
        let band = self.half(v);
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
            (w, 0) => self.at.tall[w as usize] + CLEAR,
            (w, c) => self.at.tall[w as usize] * (1.0 - 0.2 * f64::from(c)),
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

    /// The `i`th of `n` edges along one path between different layers. If it is not the only one
    /// between its ends, a point halfway keeps it apart from the others.
    fn down(&mut self, e: usize, path: &[u32], (i, n): Slot, apart: bool) {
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
        let offset = fan(self.input, n) * (i as f64 - (n - 1) as f64 / 2.0);
        if apart && path.len() == 2 {
            // The offset counts across the edge, which may run nearly sideways.
            let (y, lean) = ((after + before) / 2.0, slope(start, end));
            let x = start.0 + (y - start.1) * lean + offset * lean.hypot(1.0);
            self.gates.push(Gate { top: y, bottom: y, left: x, right: x });
        }
        for (k, &v) in path.iter().enumerate().take(path.len() - 1).skip(1) {
            if apart && k == path.len() / 2 {
                let ((left, right), (x, y)) =
                    (self.view.free[v as usize], self.at.verts[v as usize]);
                let (x, half) = ((x + offset).max(left).min(right), self.half(v as usize));
                self.gates.push(Gate { top: y - half, bottom: y + half, left: x, right: x });
            } else {
                self.gate(v, f64::NEG_INFINITY, f64::INFINITY, (i, n), fan(self.input, n));
            }
        }
        self.gate(bottom, before, end.1, last, CLEAR);

        if self.out.is_empty() {
            self.out.push(start);
        }
        // Absurd sizes give no sensible height.
        let sane = (1.0..1e12).contains(&(end.1 - start.1));
        if !sane || self.input.splines == Splines::Line {
            line(&mut self.out, end);
        } else if self.input.splines == Splines::Ortho {
            self.steps(end, e);
        } else {
            let knots = taut(start, end, &self.gates);
            if self.input.splines == Splines::Polyline {
                knots[1..].iter().for_each(|&k| line(&mut self.out, k));
            } else {
                self.smooth(&knots, enter, exit);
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
        let lane = edge + turn * (room / 2.0).min(self.input.nodesep / 2.0).max(1.0);
        let band = self.at.bands[self.rank(v)];
        let out = if s > 0.0 { band.1 + 2.0 } else { band.0 - 2.0 };
        let mut lead = vec![p];
        if dy * s < -0.1 {
            let over = p.1 - s * CLEAR * 2.0;
            lead.extend([(p.0, over), (lane, over), (lane, p.1)]);
        } else {
            let y = p.1 + s * (out - p.1).abs().min(CLEAR * 2.0);
            corner(&mut lead, (lane, y), false);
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
        // Lanes stay between the layers above and below.
        let (r, bands) = (self.rank(path[0]), &self.at.bands);
        let band = bands[r];
        let near = bands[r.saturating_sub(1)..bands.len().min(r + 2)].windows(2);
        let least = self.input.ranksep.max(CLEAR * 2.0);
        let room = near.map(|b| b[1].0 - b[0].1).fold(least, f64::min);
        let lane = |room: f64| fan(self.input, n).min(room / (n - 1).max(1) as f64);
        self.out.push(a);
        if self.input.splines == Splines::Line || (between <= 1 && label.is_none() && !under) {
            let lane = lane(band.1 - band.0 + room - CLEAR * 2.0);
            let bow = lane * (i as f64 - (n - 1) as f64 / 2.0) * 4.0 / 3.0;
            let reach = (b.0 - a.0) / 3.0;
            // Stay clear of the layers above and below.
            let out = reach.abs().min(room / 2.0);
            let pull = |p: Pt, port: &Port, dx: f64| match port.side {
                Some(d) => (p.0 + d.0 * out, p.1 + d.1 * out + bow),
                None => (p.0 + dx, p.1 + bow),
            };
            let c = pull(a, &edge.tail_port, reach);
            self.out.extend([c, pull(b, &edge.head_port, -reach), b]);
            return;
        }
        let span = f64::from(between);
        // Lanes from the top down, first those next to a label. A lone edge rises with its span.
        let lane = lane(room - CLEAR * 1.5);
        let over = if n == 1 { (room - CLEAR * 1.5) / 2.0 * span / (span + 4.0) } else { 0.0 };
        let rise = CLEAR + lane * (n - 1 - i) as f64 + over;
        let y = match (label, edge.label) {
            (Some(p), Some(l)) => {
                let top = p.1 + l.1 / 2.0 + CLEAR;
                top + (lane * i as f64).min((band.0 - CLEAR - top).max(0.0))
            }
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
            corner(&mut self.out, (x.0, y), true);
            line(&mut self.out, (x.1, y));
            corner(&mut self.out, b, false);
        } else {
            [(a.0, y), (b.0, y), b].iter().for_each(|&p| line(&mut self.out, p));
        }
    }

    /// A self-loop on the right, or on the left if both its ports are there, outside those already
    /// drawn up to `reach`. Returns its label.
    fn around(&mut self, e: usize, v: u32, reach: &mut [f64; 2]) -> Option<Pt> {
        let edge = &self.input.edges[e];
        let (a, b) = (self.port(v, &edge.tail_port), self.port(v, &edge.head_port));
        let ((w, h), sep) = (self.size(v), self.input.nodesep);
        let c = self.at.verts[v as usize];
        let left = edge.loops_left();
        let (s, reach) = if left { (-1.0, &mut reach[0]) } else { (1.0, &mut reach[1]) };
        let x = c.0 + s * (w / 2.0 + *reach + sep * 0.75);
        let y = h * (0.2 + 0.2 * *reach / (*reach + 2.0 * sep).max(1.0));
        // From the upper port to the lower one.
        let up = |p: &Port| p.side.map_or(0.0, |d| d.1);
        let (rise, fall) = (up(&edge.tail_port), up(&edge.head_port));
        let y = if fall < rise { -y } else { y };
        *reach += sep + edge.label.map_or(0.0, |l| l.0);
        let label = edge.label.map(|l| (x + s * (CLEAR + l.0 / 2.0), c.1));
        if !left && (edge.tail_port.faces_left() || edge.head_port.faces_left()) {
            self.across(edge, c, (a, b), x);
            return label;
        }
        // How far from the centre line each end runs outwards: past the node if the port is there.
        let past = h / 2.0 + CLEAR * 2.0;
        let faces = |d: f64, y: f64| d * y > 0.1;
        let level = |d: f64, y: f64| c.1 + if faces(d, y) { past * y.signum() } else { y };
        let (first, last) = (level(rise, -y), level(fall, y));
        self.out.push(a);
        if rise * fall > 0.1 {
            // Both on top or both below: a drop on that side, between the layers.
            let (y, out) = (CLEAR * 2.0 * rise.signum(), if a.0 <= b.0 { sep } else { -sep });
            self.out.extend([(a.0 - out, a.1 + y), (b.0 + out, b.1 + y), b]);
        } else if self.input.splines == Splines::Ortho {
            let corners = [(a.0, first), (x, first), (x, last), (b.0, last), b];
            corners.iter().for_each(|&p| line(&mut self.out, p));
        } else {
            let pull = |p: Pt, port: &Port, y: f64| match port.side {
                Some(d) if faces(d.1, y) => (p.0, p.1 + CLEAR * 2.0 * y.signum()),
                Some(d) => (p.0 + d.0 * sep, p.1 + d.1 * sep),
                None => ((p.0 + x) / 2.0, c.1 + y * 1.5),
            };
            self.out.extend([pull(a, &edge.tail_port, -y), (x, first), (x, c.1)]);
            self.out.extend([(x, last), pull(b, &edge.head_port, y), b]);
        }
        label
    }

    /// A self-loop between a port on the left and another one: over the top of the node, or below
    /// it if the ports face down. `right` is where it turns if it starts on that side.
    fn across(&mut self, edge: &EdgeIn, c: Pt, (a, b): (Pt, Pt), right: f64) {
        let (w, h) = self.input.nodes[edge.tail];
        let (from, to, port) = match edge.head_port.faces_left() {
            true => (a, b, &edge.tail_port),
            false => (b, a, &edge.head_port),
        };
        let side = |p: &Port| p.side.unwrap_or_default();
        let down = side(&edge.tail_port).1 + side(&edge.head_port).1 > 0.1;
        let y = c.1 + (h / 2.0 + CLEAR * 1.5) * if down { 1.0 } else { -1.0 };
        let left = c.0 - w / 2.0 - (self.input.nodesep / 2.0).max(1.0);
        let mut turns = vec![(from.0, y), (left, y), (left, to.1), to];
        if side(port).0 > 0.1 {
            turns.splice(..1, [(right, from.1), (right, y)]);
        }
        self.out.push(from);
        if self.input.splines == Splines::Ortho {
            turns.iter().for_each(|&p| line(&mut self.out, p));
        } else {
            // Round each turn between the middles of the lines that meet there.
            for (k, t) in turns.windows(2).enumerate() {
                let end = if k + 2 == turns.len() { 1.0 } else { 0.5 };
                let mid = (t[0].0 + (t[1].0 - t[0].0) * end, t[0].1 + (t[1].1 - t[0].1) * end);
                let vertical = t[0].0 != t[1].0;
                corner(&mut self.out, mid, vertical);
            }
        }
        if edge.tail_port.faces_left() {
            self.out.reverse();
        }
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
                line(&mut self.out, (at.0, y));
                line(&mut self.out, (x, y));
            }
            at = (x, gate.bottom);
        }
        line(&mut self.out, end);
    }

    /// Rounds the string into few cubics that still pass the gates.
    fn smooth(&mut self, knots: &[Pt], enter: Option<f64>, exit: Option<f64>) {
        let n = knots.len();
        let first = slope(knots[0], knots[1]);
        let last = slope(knots[n - 2], knots[n - 1]);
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
        for pair in ends.windows(2) {
            if self.clear(pair[0], pair[1], gate) {
                self.cubic(pair[0], pair[1]);
            } else {
                self.tight(pair[0], pair[1], gate);
            }
            while self.gates.get(gate).is_some_and(|g| g.bottom <= pair[1].0.1) {
                gate += 1;
            }
        }
    }

    /// Joins two knots by their straight line, rounding only a bit at each end.
    fn tight(&mut self, a: (Pt, f64), b: (Pt, f64), gate: usize) {
        let s = slope(a.0, b.0);
        let part = |t: f64| ((a.0.0 + (b.0.0 - a.0.0) * t, a.0.1 + (b.0.1 - a.0.1) * t), s);
        let size = |fits: &dyn Fn(f64) -> bool| {
            [0.5, 0.25, 0.125, 0.0625].into_iter().find(|&t| fits(t)).unwrap_or(0.0)
        };
        let head = size(&|t| self.clear(a, part(t), gate));
        let tail = size(&|t| self.clear(part(1.0 - t), b, gate));
        if head > 0.0 {
            self.cubic(a, part(head));
        }
        if head + tail < 1.0 {
            line(&mut self.out, part(1.0 - tail).0);
        }
        if tail > 0.0 {
            self.cubic(part(1.0 - tail), b);
        }
    }

    /// Whether the cubic x(y) with these end points and slopes stays inside the gates from
    /// number `gate` on.
    fn clear(&self, (a, da): (Pt, f64), (b, db): (Pt, f64), gate: usize) -> bool {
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
                x > g.left - CLEAR / 2.0 && x < g.right + CLEAR / 2.0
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

/// Extends a curve by a quarter ellipse that sets off vertically or horizontally.
fn corner(out: &mut Vec<Pt>, to: Pt, vertical: bool) {
    let from = *out.last().unwrap();
    let (dx, dy) = ((to.0 - from.0) * 0.55, (to.1 - from.1) * 0.55);
    out.extend(match vertical {
        true => [(from.0, from.1 + dy), (to.0 - dx, to.1), to],
        false => [(from.0 + dx, from.1), (to.0, to.1 - dy), to],
    });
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
    // Absurd sizes give slopes that are not numbers, and then nothing is certain.
    if knots[knots.len() - 1] != end {
        knots.push(end);
    }
    knots
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::position::tests::{place_ranked, random, random_with};

    fn points(curve: &[Pt]) -> Vec<Pt> {
        let mid = |a: Pt, b: Pt, t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let point = |c: &[Pt], t: f64| {
            let (p, q, r) = (mid(c[0], c[1], t), mid(c[1], c[2], t), mid(c[2], c[3], t));
            mid(mid(p, q, t), mid(q, r, t), t)
        };
        let pieces = curve.windows(4).step_by(3);
        pieces.flat_map(|c| (0..=32).map(move |i| point(c, f64::from(i) / 32.0))).collect()
    }

    #[test]
    fn curves_join_ports_and_avoid_nodes() {
        let styles = [Splines::Curved, Splines::Polyline, Splines::Ortho, Splines::Line];
        for seed in 1..300 {
            // Tight and wide spacing, too.
            let (nodesep, ranksep) =
                [(18.0, 36.0), (0.0, 0.0), (1.0, 36.0), (72.0, 0.0), (72.0, 36.0)]
                    [seed as usize % 5];
            let (mut input, layers, at) = random_with(seed, nodesep, ranksep);
            input.splines = styles[seed as usize % 4];
            let (curves, _) = route(&input, &layers, &at);
            for (e, (edge, curve)) in input.edges.iter().zip(&curves).enumerate() {
                assert_eq!(curve.len() % 3, 1, "seed {seed} edge {e}");
                let at_port = |v: usize, port: &Port, p: Pt| {
                    let c = at.verts[v];
                    assert_eq!((c.0 + port.at.0, c.1 + port.at.1), p, "seed {seed} edge {e}");
                };
                at_port(edge.tail, &edge.tail_port, curve[0]);
                at_port(edge.head, &edge.head_port, curve[curve.len() - 1]);
                for p in points(curve).into_iter().filter(|_| input.splines != Splines::Line) {
                    assert!(p.0.is_finite() && p.1.is_finite());
                    for (n, &(w, h)) in input.nodes.iter().enumerate() {
                        let c = at.verts[n];
                        let (dx, dy) = ((p.0 - c.0).abs() * 2.0, (p.1 - c.1).abs() * 2.0);
                        // Nodes may touch: then a side port opens into the next one.
                        let slack = if nodesep < CLEAR { 3.0 } else { 0.0 };
                        let (w, h) = ((w - slack).max(0.0), (h - slack).max(0.0));
                        let inside = match input.round[n] {
                            true => (dx * h).hypot(dy * w) < w * h,
                            false => dx < w && dy < h,
                        };
                        let own = n == edge.tail || n == edge.head;
                        assert!(own || !inside, "seed {seed} edge {e} {edge:?} hits {n}");
                    }
                }
            }
        }
    }

    #[test]
    fn labels_keep_off_their_edge() {
        for seed in 1..300 {
            let (input, layers, at) = random(seed);
            let (curves, labels) = route(&input, &layers, &at);
            for (e, edge) in input.edges.iter().enumerate() {
                let Some(((w, h), c)) = edge.label.zip(labels[e]) else { continue };
                for p in points(&curves[e]) {
                    let (dx, dy) = ((p.0 - c.0).abs() - w / 2.0, (p.1 - c.1).abs() - h / 2.0);
                    let gap = dx.max(0.0).hypot(dy.max(0.0));
                    assert!(gap > 2.9, "seed {seed} edge {e} {gap} {edge:?}");
                }
            }
        }
    }

    #[test]
    fn edges_between_the_same_nodes_are_apart() {
        for seed in 1..300 {
            let (input, layers, at) = random(seed);
            let (curves, _) = route(&input, &layers, &at);
            let curves: Vec<_> = curves.iter().map(|c| points(c)).collect();
            for (e, a) in input.edges.iter().enumerate().filter(|(_, a)| a.tail != a.head) {
                let same =
                    |b: &EdgeIn| [(b.tail, b.head), (b.head, b.tail)].contains(&(a.tail, a.head));
                // Three or more on one layer share the space above it.
                let count = input.edges.iter().filter(|b| same(b)).count();
                let least = if count > 2 { 3.9 } else { 5.9 };
                for f in (0..e).filter(|&f| same(&input.edges[f])) {
                    let gap = |p: &Pt| {
                        let gaps = curves[f].iter().map(|q| (p.0 - q.0).hypot(p.1 - q.1));
                        gaps.fold(f64::INFINITY, f64::min)
                    };
                    let widest = curves[e].iter().map(gap).fold(0.0, f64::max);
                    assert!(widest > least, "seed {seed} edges {e} {f} {widest}");
                }
            }
        }
    }

    #[test]
    fn loops_go_around_their_node() {
        let sides =
            [None, Some((0.0, -1.0)), Some((1.0, 0.0)), Some((0.0, 1.0)), Some((-1.0, 0.0))];
        let port = |s: Option<Pt>| Port {
            at: s.map_or((0.0, 0.0), |s| (s.0 * 27.0, s.1 * 18.0)),
            side: s,
        };
        let pairs = sides.into_iter().flat_map(|t| sides.map(|h| (t, h)));
        for (i, (tail, head)) in pairs.clone().chain(pairs).enumerate() {
            let edge = EdgeIn {
                tail: 0,
                head: 0,
                weight: 1,
                minlen: 1,
                constraint: true,
                tail_port: port(tail),
                head_port: port(head),
                label: Some((30.0, 12.0)),
            };
            let nodes = vec![(54.0, 36.0)];
            let splines = if i < 25 { Splines::Curved } else { Splines::Ortho };
            let input =
                Input { nodes, edges: vec![edge], nodesep: 18.0, splines, ..Default::default() };
            let (layers, at) = place_ranked(&input, &[0]);
            let (curves, labels) = route(&input, &layers, &at);
            let c = at.verts[0];
            // Once out, it stays out until it arrives.
            let inside = |p: &Pt| (p.0 - c.0).abs() < 26.5 && (p.1 - c.1).abs() < 17.5;
            let mut points = points(&curves[0]);
            points.dedup();
            let visits = points.chunk_by(|p, q| inside(p) == inside(q));
            let visits: Vec<bool> = visits.map(|v| inside(&v[0])).collect();
            let through = visits.iter().skip(1).rev().skip(1).any(|&v| v);
            assert!(
                !through && visits.contains(&false),
                "{splines:?} {tail:?} {head:?} {visits:?}"
            );
            assert!((labels[0].unwrap().0 - c.0).abs() > 27.0 + 15.0, "{tail:?} {head:?}");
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
        let absurd = [gate(1.0, f64::NAN, f64::NAN), gate(2.0, 1e308, 1e308)];
        assert_eq!(taut((-1e308, 0.0), (1e308, 4.0), &absurd).last(), Some(&(1e308, 4.0)));
    }
}
