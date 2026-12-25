use std::{
    io::{Read, Write, stdin, stdout},
    process::{ExitCode, exit},
    time::Instant,
};
use sugi::{Laps, layout, parse, plain, scene, svg};

const USAGE: &str = "usage: sugi [-Tsvg|-Tplain|-Tdot] [-o file] [-O] [-Gname=value] [-Nname=value]
           [-Ename=value] [-v] [-V] [file ...]
Reads standard input if no file is given. -O writes next to each input; -v prints times.";

#[derive(Default)]
struct Options<'a> {
    format: &'a str,
    output: Option<&'a str>,
    /// `-O`: name outputs after inputs.
    auto: bool,
    verbose: bool,
    attrs: Vec<(&'static str, &'a str, &'a str)>,
    files: Vec<&'a str>,
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into()).collect();
    match options(&args).and_then(|o| run(&o)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sugi: {e}");
            ExitCode::FAILURE
        }
    }
}

fn options(args: &[String]) -> Result<Options<'_>, String> {
    let mut o = Options { format: "svg", ..Options::default() };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.strip_prefix('-').filter(|f| !f.is_empty()) else {
            o.files.push(arg);
            continue;
        };
        let (letter, mut rest) = flag.split_at_checked(1).unwrap_or((flag, ""));
        if "ToGNEK".contains(letter) && rest.is_empty() {
            rest = args.next().ok_or(format!("-{letter} needs a value"))?;
        }
        match letter {
            // `-Tsvg:renderer` picks a renderer elsewhere; there is only one here.
            "T" => o.format = rest.split(':').next().unwrap_or(""),
            "o" => o.output = Some(rest),
            "G" | "N" | "E" => {
                let kind = match letter {
                    "G" => "graph",
                    "N" => "node",
                    _ => "edge",
                };
                let (key, value) = rest.split_once('=').unwrap_or((rest, "true"));
                o.attrs.push((kind, key, value));
            }
            "O" => o.auto = true,
            "v" => o.verbose = true,
            "K" | "q" => (),
            _ if letter == "V" || arg == "--version" => {
                eprintln!("sugi version {}", env!("CARGO_PKG_VERSION"));
                exit(0);
            }
            "h" | "?" => {
                println!("{USAGE}");
                exit(0);
            }
            _ => return Err(format!("unknown option {arg}\n{USAGE}")),
        }
    }
    if !["svg", "plain", "dot"].contains(&o.format) {
        return Err(format!("format '{}' is not supported; use svg, plain or dot", o.format));
    }
    if o.files.is_empty() {
        o.files.push("-");
    }
    Ok(o)
}

fn run(o: &Options) -> Result<(), String> {
    let write = |path: &str, text| std::fs::write(path, text).map_err(|e| format!("{path}: {e}"));
    let mut out = String::new();
    // What was drawn before an error is still written.
    let mut result = Ok(());
    for &file in &o.files {
        result = draw(file, o, &mut out);
        if o.auto && file != "-" && !out.is_empty() {
            write(&format!("{file}.{}", o.format), std::mem::take(&mut out))?;
        }
        if result.is_err() {
            break;
        }
    }
    match o.output {
        _ if out.is_empty() && result.is_err() => (),
        Some(path) => write(path, out)?,
        None => stdout().write_all(out.as_bytes()).map_err(|e| e.to_string())?,
    }
    result
}

fn draw(file: &str, o: &Options, out: &mut String) -> Result<(), String> {
    let mut bytes = vec![];
    let (name, read) = match file {
        "-" => ("<stdin>", stdin().read_to_end(&mut bytes).map(|_| bytes)),
        _ => (file, std::fs::read(file)),
    };
    let bytes = read.map_err(|e| format!("{name}: {e}"))?;
    // Files that are not UTF-8 are taken to be Latin-1, whose bytes are code points.
    let src = String::from_utf8(bytes)
        .unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect());
    let mut laps = Laps { on: o.verbose, last: Instant::now() };
    let graphs = parse::parse(&src, &o.attrs);
    laps.end("parse");
    for g in &graphs {
        let g = g.as_ref().map_err(|e| format!("{name}: {e}"))?;
        let scene = scene::build(g);
        if o.verbose {
            eprintln!("nodes {} edges {}", g.nodes.len(), g.edges.len());
        }
        laps.end("size");
        let layout = layout(&scene.input, &mut laps);
        let drawing = scene.finish(layout);
        match o.format {
            "plain" => plain::plain(&drawing, out),
            "dot" => plain::dot(&drawing, out),
            _ => svg::draw(&drawing, out),
        }
        laps.end("draw");
    }
    Ok(())
}
