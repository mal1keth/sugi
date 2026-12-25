//! Draws edges as Bezier curves through the free space between vertices.
use crate::{
    position::Coords,
    types::{Input, Layers, Pt},
};

/// Curves and label centres, one per input edge.
pub fn route(input: &Input, layers: &Layers, at: &Coords) -> (Vec<Vec<Pt>>, Vec<Option<Pt>>) {
    let _ = (input, layers, at);
    todo!()
}
