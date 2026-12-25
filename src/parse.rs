//! The DOT language: text in, `Graph` out.
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

/// Attributes the program reads; the discriminant is the interned key.
macro_rules! known {
    ($($id:ident)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Clone, Copy)]
        pub enum K { $($id),* }
        const KNOWN: &[&str] = &[$(stringify!($id)),*];
    };
}
known! {
    URL arrowhead arrowsize arrowtail bgcolor class cluster color compound constraint dir
    fillcolor fixedsize fontcolor fontname fontsize headclip headlabel headport height href id
    label labeljust labelloc lhead ltail margin minlen nodesep pad pencolor penwidth peripheries
    rank rankdir ranksep ratio regular shape sides size splines style tailclip taillabel tailport
    target tooltip weight width xlabel
}

#[derive(Clone, Debug, PartialEq)]
pub struct Val<'a> {
    pub text: Cow<'a, str>,
    pub html: bool,
}

impl<'a> Val<'a> {
    fn plain(text: impl Into<Cow<'a, str>>) -> Self {
        Val { text: text.into(), html: false }
    }
}

/// Interned keys and their values, later ones winning.
type Settings<'a> = Vec<(u32, Val<'a>)>;

/// The attributes of an object.
#[derive(Clone, Default)]
pub struct List<'a> {
    /// Shared by all objects made under the same defaults.
    defaults: Rc<Settings<'a>>,
    own: Settings<'a>,
}

pub struct Node<'a> {
    pub name: Cow<'a, str>,
    pub attrs: List<'a>,
}

pub struct Edge<'a> {
    pub tail: u32,
    pub head: u32,
    pub attrs: List<'a>,
}

pub struct Sub<'a> {
    pub name: Cow<'a, str>,
    /// Index of an earlier subgraph; 0 is the graph itself.
    pub parent: u32,
    pub attrs: List<'a>,
    /// Empty for the graph itself, which holds every node.
    pub nodes: Vec<u32>,
}

#[derive(Default)]
pub struct Graph<'a> {
    pub directed: bool,
    pub strict: bool,
    pub nodes: Vec<Node<'a>>,
    pub edges: Vec<Edge<'a>>,
    pub subs: Vec<Sub<'a>>,
    keys: Vec<Cow<'a, str>>,
}

impl<'a> Graph<'a> {
    /// Everything set in `list`, newest first; a key may repeat.
    pub fn all<'g>(&'g self, list: &'g List<'a>) -> impl Iterator<Item = (&'g str, &'g Val<'a>)> {
        let all = list.defaults.iter().chain(&list.own).rev();
        all.map(|(k, v)| (&*self.keys[*k as usize], v))
    }
}

/// The values of one object, by known key.
pub struct Attrs<'g>([Option<&'g Val<'g>>; KNOWN.len()]);

impl<'g> Attrs<'g> {
    pub fn new(list: &'g List<'g>) -> Self {
        let mut out = Attrs([None; KNOWN.len()]);
        for (k, v) in list.defaults.iter().chain(&list.own) {
            if let Some(slot) = out.0.get_mut(*k as usize) {
                *slot = Some(v);
            }
        }
        out
    }
    pub fn val(&self, k: K) -> Option<&'g Val<'g>> {
        self.0[k as usize]
    }
    /// The text of `k` unless unset or empty.
    pub fn get(&self, k: K) -> Option<&'g str> {
        self.val(k).map(|v| &*v.text).filter(|s| !s.is_empty())
    }
    /// The number `k` starts with, as in `0.5 equally`.
    pub fn num(&self, k: K) -> Option<f64> {
        number(self.get(k)?.split_whitespace().next()?)
    }
    /// `x,y` or one number for both, not negative.
    pub fn pair(&self, k: K) -> Option<(f64, f64)> {
        let size = |s| number(s).map(|x| x.clamp(0.0, 1e5));
        let mut parts = self.get(k)?.trim_end_matches('!').split(',').map(size);
        let x = parts.next()??;
        Some((x, parts.next().flatten().unwrap_or(x)))
    }
    pub fn flag(&self, k: K, default: bool) -> bool {
        self.get(k).map_or(default, |s| {
            s.eq_ignore_ascii_case("true")
                || s.eq_ignore_ascii_case("yes")
                || number(s).is_some_and(|x| x != 0.0)
        })
    }
}

fn number(s: &str) -> Option<f64> {
    s.trim().parse().ok().filter(|x: &f64| x.is_finite())
}

/// FxHash: names are short and the default hasher shows up in profiles.
#[derive(Default)]
struct Fx(u64);

impl Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut b = [0; 8];
            b[..c.len()].copy_from_slice(c);
            let x = u64::from_le_bytes(b);
            self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
}
type Map<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

#[derive(Clone, Debug, Default, PartialEq)]
enum Tok<'a> {
    Id(Val<'a>),
    /// A symbol, or a keyword in lower case.
    Is(&'a str),
    #[default]
    Eof,
}

#[derive(Default)]
struct Lexer<'a> {
    src: &'a str,
    /// Start of the current token, and where to read on.
    at: usize,
    pos: usize,
    tok: Tok<'a>,
}

impl<'a> Lexer<'a> {
    fn fail<T>(&self, what: &str) -> Result<T, String> {
        let (before, rest) = self.src.split_at(self.at);
        let line = 1 + before.matches('\n').count();
        let near: String = rest.chars().take_while(|c| *c != '\n').take(20).collect();
        Err(match near.as_str() {
            "" => format!("line {line}: {what} at end of input"),
            _ => format!("line {line}: {what} near '{near}'"),
        })
    }

    /// Skips blanks and comments.
    fn skip(&mut self) -> Result<(), String> {
        loop {
            let rest = &self.src[self.pos..];
            self.pos += match rest.as_bytes() {
                [b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c | 0, ..] => 1,
                [b'#', ..] | [b'/', b'/', ..] => rest.find('\n').unwrap_or(rest.len()),
                [b'/', b'*', ..] => match rest[2..].find("*/") {
                    Some(n) => n + 4,
                    None => {
                        self.at = self.pos;
                        return self.fail("unterminated comment");
                    }
                },
                _ => return Ok(()),
            };
        }
    }

    /// The next `n` bytes.
    fn take(&mut self, n: usize) -> &'a str {
        self.pos += n;
        &self.src[self.pos - n..self.pos]
    }

    fn next(&mut self) -> Result<(), String> {
        self.skip()?;
        self.at = self.pos;
        let s = &self.src.as_bytes()[self.pos..];
        let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80;
        self.tok = match s {
            [] => Tok::Eof,
            [b'"', ..] => Tok::Id(Val::plain(self.quoted()?)),
            [b'<', ..] => Tok::Id(Val { text: self.html()?.into(), html: true }),
            [b'-', b'-' | b'>', ..] => Tok::Is(self.take(2)),
            [b'0'..=b'9' | b'.' | b'-', ..] => {
                let sign = (s[0] == b'-') as usize;
                let mut dots = 0;
                let part = |b: &&u8| {
                    dots += (**b == b'.') as u32;
                    b.is_ascii_digit() || **b == b'.' && dots == 1
                };
                let n = sign + s[sign..].iter().take_while(part).count();
                if !s[..n].iter().any(u8::is_ascii_digit) {
                    return self.fail("syntax error");
                }
                Tok::Id(Val::plain(self.take(n)))
            }
            [c, ..] if word(c) => {
                let text = self.take(s.iter().take_while(|b| word(b)).count());
                let keywords = ["node", "edge", "graph", "digraph", "subgraph", "strict"];
                match keywords.iter().find(|k| k.eq_ignore_ascii_case(text)) {
                    Some(k) => Tok::Is(k),
                    None => Tok::Id(Val::plain(text)),
                }
            }
            _ => Tok::Is(self.take(1)),
        };
        Ok(())
    }

    /// A quoted string and any others joined to it with `+`.
    fn quoted(&mut self) -> Result<Cow<'a, str>, String> {
        let s = self.src.as_bytes();
        let mut out = Cow::Borrowed("");
        loop {
            // `from` is where the text not yet in `out` starts.
            let mut from = self.pos + 1;
            let mut at = from;
            while s.get(at) != Some(&b'"') {
                // `\"` is a quote and an escaped newline vanishes; other escapes belong to labels.
                let (skip, next) = match s.get(at..).unwrap_or(&[]) {
                    [] => return self.fail("unterminated string"),
                    [b'\\', b'"', ..] => (1, 2),
                    [b'\\', b'\r', b'\n', ..] => (3, 3),
                    [b'\\', b'\n' | b'\r', ..] => (2, 2),
                    [b'\\', ..] => (0, 2),
                    _ => (0, 1),
                };
                if skip > 0 {
                    out += &self.src[from..at];
                    from = at + skip;
                }
                at += next;
            }
            out += &self.src[from..at];
            self.pos = at + 1;
            self.skip()?;
            if !self.src[self.pos..].starts_with('+') {
                return Ok(out);
            }
            self.pos += 1;
            self.skip()?;
            if !self.src[self.pos..].starts_with('"') {
                self.at = self.pos;
                return self.fail("expected a quoted string after '+'");
            }
        }
    }

    fn html(&mut self) -> Result<&'a str, String> {
        let mut depth = 0;
        for (i, b) in self.src.as_bytes()[self.pos..].iter().enumerate() {
            depth += (*b == b'<') as usize;
            depth -= (*b == b'>') as usize;
            if depth == 0 {
                let text = self.take(i + 1);
                return Ok(&text[1..i]);
            }
        }
        self.fail("unterminated HTML string")
    }

    fn eat(&mut self, symbol: &str) -> Result<bool, String> {
        let hit = self.tok == Tok::Is(symbol);
        if hit {
            self.next()?;
        }
        Ok(hit)
    }

    fn expect(&mut self, symbol: &str) -> Result<(), String> {
        if self.eat(symbol)? { Ok(()) } else { self.fail(&format!("expected '{symbol}'")) }
    }

    fn id(&mut self) -> Result<Val<'a>, String> {
        let Tok::Id(v) = &self.tok else { return self.fail("syntax error") };
        let v = v.clone();
        self.next()?;
        Ok(v)
    }

    /// The name of a graph, empty if it has none.
    fn name(&mut self) -> Result<Cow<'a, str>, String> {
        if let Tok::Id(_) = self.tok { Ok(self.id()?.text) } else { Ok("".into()) }
    }
}

/// Whether the language reads `s` as itself without quotes.
pub fn bare(s: &str) -> bool {
    let mut lex = Lexer { src: s, ..Lexer::default() };
    lex.next().is_ok() && lex.tok == Tok::Id(Val::plain(s))
}

/// A node of an edge statement, and its port.
type End<'a> = (u32, Option<Cow<'a, str>>);

/// An open `{ ... }`.
#[derive(Default)]
struct Scope<'a> {
    sub: u32,
    node_defaults: Rc<Settings<'a>>,
    edge_defaults: Rc<Settings<'a>>,
    /// Operands of the current statement: `ends[starts[i]..starts[i + 1]]`.
    starts: Vec<usize>,
    ends: Vec<End<'a>>,
}

#[derive(Default)]
struct Parser<'a> {
    lex: Lexer<'a>,
    g: Graph<'a>,
    keys: Map<Cow<'a, str>, u32>,
    names: Map<Cow<'a, str>, u32>,
    subs: Map<(u32, Cow<'a, str>), u32>,
    members: HashSet<(u32, u32), BuildHasherDefault<Fx>>,
    /// Edges of a strict graph.
    pairs: Map<(u32, u32), u32>,
    /// What the command line set, which beats the defaults of the whole graph.
    fixed: Vec<(&'static str, u32)>,
}

/// Settings from the command line: "graph", "node" or "edge", then name and value.
type Cli<'a> = [(&'static str, &'a str, &'a str)];

/// Every graph in `src` up to the first error, which comes last.
pub fn parse<'a>(src: &'a str, cli: &Cli<'a>) -> Vec<Result<Graph<'a>, String>> {
    let mut out = vec![];
    if let Err(e) = graphs(src, cli, &mut out) {
        out.push(Err(e));
    }
    out
}

fn graphs<'a>(
    src: &'a str,
    cli: &Cli<'a>,
    out: &mut Vec<Result<Graph<'a>, String>>,
) -> Result<(), String> {
    let mut lex = Lexer { src: src.trim_start_matches('\u{feff}'), ..Lexer::default() };
    lex.next()?;
    while lex.tok != Tok::Eof {
        let mut p = Parser { lex, ..Parser::default() };
        p.graph(cli)?;
        out.push(Ok(p.g));
        lex = p.lex;
        lex.next()?;
        while lex.eat(";")? {}
    }
    Ok(())
}

impl<'a> Parser<'a> {
    /// Reads a graph up to its closing brace.
    fn graph(&mut self, cli: &Cli<'a>) -> Result<(), String> {
        for k in KNOWN {
            self.key((*k).into());
        }
        self.g.strict = self.lex.eat("strict")?;
        self.g.directed = self.lex.eat("digraph")?;
        if !self.g.directed && !self.lex.eat("graph")? {
            return self.lex.fail("expected 'graph' or 'digraph'");
        }
        let name = self.lex.name()?;
        self.lex.expect("{")?;
        self.g.subs.push(Sub { name, parent: 0, attrs: List::default(), nodes: vec![] });
        let mut root = Scope::default();
        let mut fixed = vec![];
        for &(kind, k, v) in cli {
            let key = self.key(k.into());
            self.set(&mut root, kind, vec![(key, Val::plain(v))]);
            fixed.push((kind, key));
        }
        self.fixed = fixed;
        self.body(root)
    }

    fn key(&mut self, name: Cow<'a, str>) -> u32 {
        let new = self.g.keys.len() as u32;
        let k = *self.keys.entry(name.clone()).or_insert(new);
        if k == new {
            self.g.keys.push(name);
        }
        k
    }

    /// Changes the graph's own attributes, or the defaults for nodes or edges, from here on.
    fn set(&mut self, s: &mut Scope<'a>, kind: &str, mut attrs: Settings<'a>) {
        if s.sub == 0 {
            attrs.retain(|a| !self.fixed.contains(&(kind, a.0)));
        }
        let defaults = Rc::make_mut(match kind {
            "graph" => &mut self.g.subs[s.sub as usize].attrs.defaults,
            "node" => &mut s.node_defaults,
            _ => &mut s.edge_defaults,
        });
        for (k, v) in attrs {
            defaults.retain(|a| a.0 != k);
            defaults.push((k, v));
        }
    }

    /// Statements up to the brace closing `s`. Nesting uses a stack, not recursion.
    fn body(&mut self, mut s: Scope<'a>) -> Result<(), String> {
        let mut outer: Vec<Scope> = vec![];
        loop {
            // Whether an edge operator is waiting for its right side.
            let pending = !s.starts.is_empty();
            match self.lex.tok {
                Tok::Is("}") if !pending => {
                    let Some(up) = outer.pop() else { return Ok(()) };
                    self.lex.next()?;
                    let sub = std::mem::replace(&mut s, up).sub;
                    s.starts.push(s.ends.len());
                    // Only edges read the members, so skip copying them otherwise.
                    if s.starts.len() > 1 || matches!(self.lex.tok, Tok::Is("->" | "--")) {
                        s.ends.extend(self.g.subs[sub as usize].nodes.iter().map(|&n| (n, None)));
                    }
                }
                Tok::Is("{" | "subgraph") => {
                    let name = if self.lex.eat("subgraph")? { self.lex.name()? } else { "".into() };
                    self.lex.expect("{")?;
                    let sub = self.subgraph(s.sub, name);
                    let (node_defaults, edge_defaults) =
                        (s.node_defaults.clone(), s.edge_defaults.clone());
                    let inner = Scope { sub, node_defaults, edge_defaults, ..Scope::default() };
                    outer.push(std::mem::replace(&mut s, inner));
                    continue;
                }
                Tok::Is(";") if !pending => {
                    self.lex.next()?;
                    continue;
                }
                Tok::Is(kind @ ("graph" | "node" | "edge")) if !pending => {
                    self.lex.next()?;
                    if self.lex.tok != Tok::Is("[") {
                        return self.lex.fail("expected '['");
                    }
                    let attrs = self.attr_lists()?;
                    self.set(&mut s, kind, attrs);
                    continue;
                }
                Tok::Id(_) => {
                    let id = self.lex.id()?.text;
                    if !pending && self.lex.eat("=")? {
                        let val = self.lex.id()?;
                        let key = self.key(id);
                        self.set(&mut s, "graph", vec![(key, val)]);
                        continue;
                    }
                    s.starts.push(s.ends.len());
                    self.node_ref(&mut s, id)?;
                    // `a, b -> c` lists several nodes in one operand.
                    while self.lex.eat(",")? {
                        let id = self.lex.id()?.text;
                        self.node_ref(&mut s, id)?;
                    }
                }
                _ => return self.lex.fail("syntax error"),
            }
            if let Tok::Is(op @ ("->" | "--")) = self.lex.tok {
                if (op == "->") != self.g.directed {
                    let kind = if self.g.directed { "a digraph" } else { "an undirected graph" };
                    return self.lex.fail(&format!("'{op}' in {kind}"));
                }
                self.lex.next()?;
                continue;
            }
            let attrs = self.attr_lists()?;
            self.finish(&mut s, &attrs);
        }
    }

    /// Ends a node or edge statement.
    fn finish(&mut self, s: &mut Scope<'a>, attrs: &Settings<'a>) {
        if s.starts.len() == 1 {
            for (n, _) in &s.ends {
                self.g.nodes[*n as usize].attrs.own.extend_from_slice(attrs);
            }
        }
        s.starts.push(s.ends.len());
        for w in s.starts.windows(3) {
            for t in &s.ends[w[0]..w[1]] {
                for h in &s.ends[w[1]..w[2]] {
                    self.edge(&s.edge_defaults, t, h, attrs);
                }
            }
        }
        s.starts.clear();
        s.ends.clear();
    }

    fn edge(
        &mut self,
        defaults: &Rc<Settings<'a>>,
        t: &End<'a>,
        h: &End<'a>,
        attrs: &Settings<'a>,
    ) {
        let new = self.g.edges.len();
        let mut at = new;
        if self.g.strict {
            let either_way = (t.0.min(h.0), t.0.max(h.0));
            let pair = if self.g.directed { (t.0, h.0) } else { either_way };
            at = *self.pairs.entry(pair).or_insert(new as u32) as usize;
        }
        if at == new {
            let attrs = List { defaults: defaults.clone(), own: vec![] };
            self.g.edges.push(Edge { tail: t.0, head: h.0, attrs });
        }
        // `a -- b` and `b -- a` are one edge if strict.
        let (t, h) = if self.g.edges[at].tail == t.0 { (t, h) } else { (h, t) };
        let own = &mut self.g.edges[at].attrs.own;
        for (k, port) in [(K::tailport, &t.1), (K::headport, &h.1)] {
            own.extend(port.iter().map(|p| (k as u32, Val::plain(p.clone()))));
        }
        own.extend_from_slice(attrs);
    }

    /// Finds or makes a node, puts it in the current subgraph and reads its `:port:compass`.
    fn node_ref(&mut self, s: &mut Scope<'a>, name: Cow<'a, str>) -> Result<(), String> {
        let new = self.g.nodes.len() as u32;
        let n = *self.names.entry(name.clone()).or_insert(new);
        if n == new {
            let attrs = List { defaults: s.node_defaults.clone(), own: vec![] };
            self.g.nodes.push(Node { name, attrs });
        }
        let mut sub = s.sub;
        while sub != 0 && self.members.insert((sub, n)) {
            self.g.subs[sub as usize].nodes.push(n);
            sub = self.g.subs[sub as usize].parent;
        }
        let mut port: Option<Cow<str>> = None;
        while self.lex.eat(":")? {
            let id = self.lex.id()?.text;
            port = Some(match port {
                Some(p) => p + ":" + id,
                None => id,
            });
        }
        s.ends.push((n, port));
        Ok(())
    }

    fn subgraph(&mut self, parent: u32, name: Cow<'a, str>) -> u32 {
        let new = self.g.subs.len() as u32;
        let mut sub = new;
        if !name.is_empty() {
            sub = *self.subs.entry((parent, name.clone())).or_insert(new);
        }
        if sub == new {
            let attrs = self.g.subs[parent as usize].attrs.clone();
            self.g.subs.push(Sub { name, parent, attrs, nodes: vec![] });
        }
        sub
    }

    /// `[a=b, c=d; e=f] [g=h]`.
    fn attr_lists(&mut self) -> Result<Settings<'a>, String> {
        let mut out = vec![];
        while self.lex.eat("[")? {
            while !self.lex.eat("]")? {
                if self.lex.eat(",")? || self.lex.eat(";")? {
                    continue;
                }
                let name = self.lex.id()?.text;
                let key = self.key(name);
                self.lex.expect("=")?;
                out.push((key, self.lex.id()?));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(src: &str) -> Graph<'_> {
        parse(src, &[]).pop().unwrap().unwrap()
    }
    fn edges(g: &Graph) -> Vec<String> {
        let name = |n: u32| &g.nodes[n as usize].name;
        g.edges.iter().map(|e| format!("{}>{}", name(e.tail), name(e.head))).collect()
    }

    #[test]
    fn grammar() {
        let g = one(
            "\u{feff}# line\n/* c */ sTrict DiGraph \"g\\\"1\" { // x\n a -> {b c} -> d:p:ne [color=red];\n\
             a->b[w=1] \"x\"+\"y\\\nz\"; -.5 -> é; <b<i>>; subgraph s {a; e} subgraph s {f} }",
        );
        assert_eq!(g.subs[0].name, "g\"1");
        assert_eq!(edges(&g), ["a>b", "a>c", "b>d", "c>d", "-.5>é"]);
        assert_eq!(g.nodes[4].name, "xyz");
        assert_eq!(g.subs[2].nodes.len(), 3);
        assert_eq!(Attrs::new(&g.edges[2].attrs).get(K::headport), Some("p:ne"));
    }

    #[test]
    fn scopes() {
        let g = one(
            "digraph { node [shape=box]; a; subgraph s { graph [x=1]; node [shape=circle color=red]; b; a }
             c; node [shape=\"\"]; d; a [color=blue] edge [w=1]; a -> b [w=2]; a -> c }",
        );
        let get = |n: usize, k| Attrs::new(&g.nodes[n].attrs).get(k);
        assert_eq!(
            [0, 1, 2, 3].map(|n| get(n, K::shape)),
            [Some("box"), Some("circle"), Some("box"), None]
        );
        assert_eq!([0, 1, 2].map(|n| get(n, K::color)), [Some("blue"), Some("red"), None]);
        let first = |e: &Edge| g.all(&e.attrs).next().unwrap().1.text.to_string();
        assert_eq!(g.edges.iter().map(first).collect::<Vec<_>>(), ["2", "1"]);
        assert_eq!(g.subs[1].nodes, [1, 0]);
    }

    #[test]
    fn errors_name_the_line() {
        for (src, want) in [
            ("digraph {\n a -- b }", "line 2: '--' in a digraph near '-- b }'"),
            ("digraph {\n\n a [x=] }", "line 3: syntax error near '] }'"),
            ("graph { a", "line 1: syntax error at end of input"),
            ("graph {\n \"a\n }", "line 2: unterminated string near '\"a'"),
            ("x", "line 1: expected 'graph' or 'digraph' near 'x'"),
        ] {
            let error = parse(src, &[]).pop().unwrap().err();
            assert_eq!(error.as_deref(), Some(want));
        }
        let fails = |src: &str| parse(src, &[]).iter().any(Result::is_err);
        assert!(fails(&("digraph {".to_string() + &"{".repeat(200_000))));
        let src = r#"strict graph g { a:b:c -- {d; e} [f="\"" + "h"] /* i */ <j> }"#;
        for i in 0..src.len() {
            assert!(fails(&src[..i]) || i == 0);
        }
        // Graphs before the error are kept.
        assert!(parse("graph {} graph { x", &[])[0].is_ok());
    }

    #[test]
    fn command_line_beats_defaults() {
        let src = "digraph { rankdir=TB # comment
            node [shape=box]; a; b [shape=oval]; subgraph { node [shape=star]; c } }";
        let cli =
            [("graph", "rankdir", "BT"), ("graph", "rankdir", "LR"), ("node", "shape", "egg")];
        let g = parse(src, &cli).remove(0).unwrap();
        assert_eq!(Attrs::new(&g.subs[0].attrs).get(K::rankdir), Some("LR"));
        let shape = |n: &Node| Attrs::new(&n.attrs).get(K::shape).unwrap().to_string();
        assert_eq!(g.nodes.iter().map(shape).collect::<Vec<_>>(), ["egg", "oval", "star"]);
    }

    #[test]
    fn strict_edges_keep_their_ports() {
        let g = one("strict graph { a -- b; b:n -- a:s }");
        let ends = Attrs::new(&g.edges[0].attrs);
        assert_eq!((ends.get(K::tailport), ends.get(K::headport)), (Some("s"), Some("n")));
    }
}
