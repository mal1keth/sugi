//! Fast layered graph drawing. See `DESIGN.md`.
pub mod layers;
pub mod order;
pub mod parse;
pub mod position;
pub mod rank;
pub mod route;
pub mod scene;
pub mod shape;
pub mod simplex;
pub mod text;
pub mod types;

use types::{Input, Kind, Layout};

pub fn layout(input: &Input) -> Layout {
    let rank = rank::assign(input);
    let mut layers = layers::build(input, &rank);
    order::order(input, &mut layers);
    let at = position::place(input, &layers);
    let (edges, labels) = route::route(input, &layers, &at);
    let mut nodes = vec![(0.0, 0.0); input.nodes.len()];
    for (v, p) in layers.verts.iter().zip(&at.verts) {
        if let Kind::Node(n) = v.kind {
            nodes[n as usize] = *p;
        }
    }
    Layout { nodes, edges, labels, clusters: at.clusters, size: at.size }
}
