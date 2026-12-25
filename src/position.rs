//! Turns layer orders into coordinates.
use crate::types::{Input, Layers, Pt};

pub struct Coords {
    /// Centre of each layer vertex.
    pub verts: Vec<Pt>,
    pub clusters: Vec<(Pt, Pt)>,
    pub size: Pt,
}

pub fn place(input: &Input, layers: &Layers) -> Coords {
    let _ = (input, layers);
    todo!()
}
