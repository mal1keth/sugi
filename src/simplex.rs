//! Exact solver behind ranking and x placement.

/// Penalty on `x[v] - x[u]`: `over` per unit above `len`, `under` per unit below it.
#[derive(Clone, Copy, Debug)]
pub struct Arc {
    pub u: u32,
    pub v: u32,
    pub len: i64,
    pub over: i64,
    pub under: i64,
}

/// `under` value of a constraint that must hold. Hard arcs must be satisfiable together.
pub const HARD: i64 = 1 << 40;

/// Integer `x` minimising the total penalty, each connected component shifted to start at 0.
/// `start` is an optional guess; it affects speed, never the optimum.
pub fn solve(n: usize, arcs: &[Arc], start: Option<&[i64]>) -> Vec<i64> {
    let _ = (n, arcs, start);
    todo!()
}
