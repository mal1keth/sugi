# Design

sugi (after Sugiyama, whose layered method it uses): DOT in, layered drawing out. Goal: drawings at least as good as
Graphviz `dot` (crossings, edge length), in near-linear time. Zero dependencies.
Built from published papers, never from Graphviz source code.

## Pipeline

    parse -> Input -> rank -> layers -> order -> position -> route -> Layout -> svg/plain

`Input` and `Layout` (`types.rs`) are pure geometry in points, y down, ranks top to bottom.
Attributes, fonts, shapes and `rankdir` live outside the core: the frontend transposes sizes
on the way in and points on the way out, then clips edge ends to node shapes.

## Why it is fast

1. **One exact solver** (`simplex.rs`). Ranking and x placement both minimise a sum of penalties
   on differences `x[v] - x[u]`. The dual is a min-cost circulation where zero flow is feasible,
   so there is no phase one and no helper node per edge, and solved parts side by side are a
   feasible start for the whole: small blocks first, then pairs of them, up to everything.
2. **Empty ranks cost nothing.** Runs of ranks holding only edge bends collapse to one.
3. **Crossing counts are O(E log V)** with flat arrays, not pointer chasing.
4. **Routing is linear** in the ranks an edge spans.
