//! Orders each rank to reduce edge crossings.
use crate::types::{Input, Layers};

/// Permutes `layers.ranks`. Clusters stay contiguous, and sibling clusters keep one
/// left-to-right order on every rank they share.
pub fn order(input: &Input, layers: &mut Layers) {
    let _ = (input, layers);
    todo!()
}
