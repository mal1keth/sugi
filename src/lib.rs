//! Fast layered graph drawing. See `DESIGN.md`.
pub mod draw;
pub mod html;
pub mod layers;
pub mod order;
pub mod parse;
pub mod plain;
pub mod position;
pub mod rank;
pub mod route;
pub mod scene;
pub mod shape;
pub mod simplex;
pub mod svg;
pub mod text;
pub mod types;

use std::time::Instant;
use types::{Input, Kind, Layout};

/// Prints how long each phase took if `on`.
pub struct Laps {
    pub on: bool,
    pub last: Instant,
}

impl Laps {
    pub fn end(&mut self, phase: &str) {
        if self.on {
            eprintln!("{phase:9}{:8.3} s", self.last.elapsed().as_secs_f64());
            self.last = Instant::now();
        }
    }
}

pub fn layout(input: &Input, laps: &mut Laps) -> Layout {
    let rank = rank::assign(input);
    laps.end("rank");
    let mut layers = layers::build(input, &rank);
    laps.end("layers");
    order::order(input, &mut layers);
    laps.end("order");
    if laps.on {
        eprintln!("crossings {}", order::crossings(&layers));
    }
    let mut at = position::place(input, &layers);
    if let Some(ratio) = input.ratio {
        at.stretch(ratio);
    }
    laps.end("position");
    let (edges, labels) = route::route(input, &layers, &at);
    laps.end("route");
    let mut nodes = vec![(0.0, 0.0); input.nodes.len()];
    for (v, p) in layers.verts.iter().zip(&at.verts) {
        if let Kind::Node(n) = v.kind {
            nodes[n as usize] = *p;
        }
    }
    Layout { nodes, edges, labels, clusters: at.clusters, size: at.size }
}
