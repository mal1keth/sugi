use dot::{parse, scene};
use std::io::Read;

fn main() {
    let mut src = vec![];
    match std::env::args().nth(1) {
        Some(f) => src = std::fs::read(f).unwrap(),
        None => _ = std::io::stdin().read_to_end(&mut src),
    }
    let src = String::from_utf8_lossy(&src);
    let t = std::time::Instant::now();
    let graphs = parse::parse(&src, &[]).unwrap();
    let t1 = t.elapsed();
    for g in &graphs {
        let s = scene::build(g);
        let i = &s.input;
        println!(
            "nodes {} edges {} clusters {} sets {} parse {t1:?} total {:?}",
            i.nodes.len(),
            i.edges.len(),
            i.clusters.len(),
            i.rank_sets.len(),
            t.elapsed()
        );
    }
}
