# To do

## Drawing

- About 1 self-loop in 200 on odd random graphs still passes over its own node.
- Short edges beside a label bend more sharply than Graphviz's.
- More bends than Graphviz on `root`, `fromTwitter`, `issue2088_0_Dot` and `broken`.
- Labels of edges within a rank sit some way above their edge.
- `headlabel` and `taillabel` can overlap each other, or the node, on short edges.
- An edge to an inner record field is drawn across the fields in front of it.
- Absurd sizes (1e9 and up) give absurd coordinates.

## Speed

- Horizontal placement takes over a second on `ns`, `issue2621_0`, `4elt` and `veryWide0`, and is
  not exact there: 3 to 6% above the best cost where that is known.
- Wide, tangled graphs grow faster than linearly in the exact solver.
- `ns` needs several hundred MB.
- Only one thread is used. Connected components could be ordered in parallel.

## Not supported yet

- `concentrate`, `ordering`, `group`, node `xlabel`, parallel lines for `color="red:blue"`,
  gradients, Brewer colour schemes, `rotate`/`landscape`, `dpi`, graph `margin`, `pad="x,y"`,
  `HREF` in HTML-like cells, most named HTML entities, several `-T` in one run.

## Testing

- Graphviz takes too long on many of the benchmark graphs, so drawings of those are not compared.
  Give it more time (`SUGI_CAP`) and compare.
- `lhead`/`ltail`, tooltips and links are only lightly tested. Fonts were only checked on Linux.
- The fuzzer and invariant checks used during development are not in the repo yet.

## Simplify

- `order.rs` is the largest file by far. Look for one mechanism that replaces several, but only
  if the benchmark's crossings do not get worse.
- The cluster height penalty in `rank.rs` is a guess.
