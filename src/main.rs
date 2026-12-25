use dot::{Laps, layout, parse, plain, scene, svg};
use std::{
    io::{Read, Write},
    process::ExitCode,
    time::Instant,
};

const USAGE: &str = "usage: dot [-Tsvg|-Tplain|-Tdot] [-o file] [-O] [-Gname=value] [-Nname=value]
           [-Ename=value] [-v] [-V] [file ...]
Reads standard input if no file is given. -O writes next to each input; -v prints times.";

#[derive(Default)]
struct Options {
    format: String,
    output: Option<String>,
    /// `-O`: name outputs after inputs.
    auto: bool,
    verbose: bool,
    attrs: Vec<(String, String, String)>,
    files: Vec<String>,
}

fn main() -> ExitCode {
    match options(std::env::args().skip(1)).and_then(|o| o.map_or(Ok(()), |o| run(&o))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dot: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `None` if there is nothing left to do.
fn options(mut args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let mut o = Options { format: "svg".into(), ..Options::default() };
    while let Some(arg) = args.next() {
        let flag = arg.strip_prefix('-').filter(|f| !f.is_empty()).and_then(|f| f.chars().next());
        let Some(flag) = flag else {
            o.files.push(arg);
            continue;
        };
        let mut rest = arg[1 + flag.len_utf8()..].to_string();
        if "ToGNEK".contains(flag) && rest.is_empty() {
            rest = args.next().ok_or(format!("-{flag} needs a value"))?;
        }
        match flag {
            'T' => o.format = rest,
            'o' => o.output = Some(rest),
            'G' | 'N' | 'E' => {
                let (k, v) = rest.split_once('=').unwrap_or((&rest, "true"));
                o.attrs.push((flag.into(), k.into(), v.into()));
            }
            'O' => o.auto = true,
            'v' => o.verbose = true,
            'K' | 'q' => (),
            'V' => {
                eprintln!("dot version {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            'h' | '?' => {
                println!("{USAGE}");
                return Ok(None);
            }
            _ => return Err(format!("unknown option {arg}\n{USAGE}")),
        }
    }
    // `-Tsvg:renderer` picks a renderer elsewhere; there is only one here.
    o.format = o.format.split(':').next().unwrap_or("").to_string();
    if !["svg", "plain", "dot"].contains(&&*o.format) {
        return Err(format!("format '{}' is not supported; use svg, plain or dot", o.format));
    }
    if o.files.is_empty() {
        o.files.push("-".into());
    }
    Ok(Some(o))
}

fn run(o: &Options) -> Result<(), String> {
    let mut out = String::new();
    for file in &o.files {
        let mut bytes = vec![];
        let (name, read) = match file.as_str() {
            "-" => ("<stdin>", std::io::stdin().read_to_end(&mut bytes)),
            f => (f, std::fs::File::open(f).and_then(|mut f| f.read_to_end(&mut bytes))),
        };
        read.map_err(|e| format!("{name}: {e}"))?;
        // Files that are not UTF-8 are taken to be Latin-1, whose bytes are code points.
        let src = String::from_utf8(bytes)
            .unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect());
        render(&src, o, &mut out).map_err(|e| format!("{name}: {e}"))?;
        if o.auto && name != "<stdin>" {
            let path = format!("{file}.{}", o.format);
            std::fs::write(&path, &out).map_err(|e| format!("{path}: {e}"))?;
            out.clear();
        }
    }
    match &o.output {
        Some(path) => std::fs::write(path, &out).map_err(|e| format!("{path}: {e}")),
        None => std::io::stdout().write_all(out.as_bytes()).map_err(|e| e.to_string()),
    }
}

fn render(src: &str, o: &Options, out: &mut String) -> Result<(), String> {
    let mut laps = Laps { on: o.verbose, last: Instant::now() };
    let attrs: Vec<_> = o.attrs.iter().map(|(c, k, v)| (&**c, &**k, &**v)).collect();
    let graphs = parse::parse(src, &attrs)?;
    laps.end("parse");
    for g in &graphs {
        let scene = scene::build(g);
        if o.verbose {
            eprintln!("nodes {} edges {}", g.nodes.len(), g.edges.len());
        }
        laps.end("size");
        let mut l = layout(&scene.input, &mut laps);
        scene.finish(&mut l);
        match &*o.format {
            "plain" => plain::plain(&scene, &l, out),
            "dot" => plain::dot(&scene, &l, out),
            _ => svg::draw(&scene, &l, out),
        }
        laps.end("draw");
    }
    Ok(())
}
