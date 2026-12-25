# sugi

Draws directed graphs in layers, like the `dot` program of Graphviz, and reads the same language.
Written from scratch in Rust with no dependencies; it contains no Graphviz code.

Benchmarks: to be added.

## Install

    cargo install --path .

## Use

    sugi graph.gv -o graph.svg
    sugi -Tplain graph.gv
    sugi -Grankdir=LR -Nshape=box -v graph.gv > graph.svg

`-T` takes `svg` (the default), `plain` or `dot` (the input with positions added). `-O` writes
`graph.gv.svg` next to each input and `-v` prints the time spent in each phase. As a library:
`parse::parse`, `scene::build`, `layout`, `Scene::finish`, then `svg::draw`.

## Supported

- The whole DOT grammar, in UTF-8 or Latin-1, with several graphs per file.
- `rankdir`, `nodesep`, `ranksep`, `rank=same|min|max|source|sink`, nested clusters, `weight`,
  `minlen`, `constraint`, ports, `lhead`/`ltail`, `splines`, `size`, `ratio` as a number or `fill`.
- Common shapes, records, `polygon` with `sides`; the usual arrowheads and their combinations.
- HTML-like labels made of tables, `BR`, `B`, `I`, `U` and `FONT`.
- Colours, fonts, `style`, `penwidth`, links and tooltips.

## Differences from Graphviz

- Only layered layout; `-K` is ignored.
- Only the three formats above. Convert the SVG for PNG or PDF.
- Text is measured with built-in Times, Helvetica and Courier widths, whatever fonts are installed.
- Shapes it does not know are drawn as boxes.

## Not supported

Node `xlabel`, parallel edges from colour lists, Brewer colours (drawn black), gradients (the first
colour is used), `concentrate`, `ordering`, `group`, `newrank`, `clusterrank`, `samehead`,
`sametail`, `rotate`, `landscape`, `dpi`, `image`, `skew`, `distortion`, less common HTML entities
and other HTML tags.

MIT licensed.
