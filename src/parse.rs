//! The DOT language: text in, `Graph` out.
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// Attributes the program reads; the discriminant is the interned key.
macro_rules! known {
    ($($id:ident),*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[derive(Clone, Copy)]
        pub enum K { $($id),* }
        const KNOWN: &[&str] = &[$(stringify!($id)),*];
    };
}
known!(
    label,
    width,
    height,
    fixedsize,
    margin,
    shape,
    style,
    fontsize,
    fontname,
    fontcolor,
    color,
    fillcolor,
    bgcolor,
    pencolor,
    penwidth,
    sides,
    peripheries,
    regular,
    labelloc,
    labeljust,
    id,
    class,
    URL,
    href,
    tooltip,
    target,
    rank,
    cluster,
    weight,
    minlen,
    constraint,
    tailport,
    headport,
    tailclip,
    headclip,
    lhead,
    ltail,
    compound,
    dir,
    arrowhead,
    arrowtail,
    arrowsize,
    xlabel,
    headlabel,
    taillabel,
    nodesep,
    ranksep,
    rankdir,
    splines,
    size,
    ratio,
    pad,
    orientation
);

const NONE: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct Val<'a> {
    pub text: Cow<'a, str>,
    pub html: bool,
}

/// One link of a persistent list, newest first, so objects can share their defaults.
struct Attr<'a> {
    key: u32,
    next: u32,
    val: Val<'a>,
}

pub struct Node<'a> {
    pub name: Cow<'a, str>,
    pub attrs: u32,
}

pub struct Edge {
    pub tail: u32,
    pub head: u32,
    pub attrs: u32,
}

pub struct Sub<'a> {
    pub name: Cow<'a, str>,
    /// Index of an earlier subgraph; 0 is the graph itself.
    pub parent: u32,
    pub attrs: u32,
    /// Empty for the graph itself, which holds every node.
    pub nodes: Vec<u32>,
}

#[derive(Default)]
pub struct Graph<'a> {
    pub directed: bool,
    pub strict: bool,
    pub nodes: Vec<Node<'a>>,
    pub edges: Vec<Edge>,
    pub subs: Vec<Sub<'a>>,
    attrs: Vec<Attr<'a>>,
    keys: Vec<Cow<'a, str>>,
}

/// The values of one object, by known key.
pub struct Attrs<'g>([Option<&'g Val<'g>>; KNOWN.len()]);

impl<'g> Attrs<'g> {
    pub fn val(&self, k: K) -> Option<&'g Val<'g>> {
        self.0[k as usize]
    }
    /// The text of `k` unless unset or empty.
    pub fn get(&self, k: K) -> Option<&'g str> {
        self.val(k).map(|v| &*v.text).filter(|s| !s.is_empty())
    }
    pub fn num(&self, k: K) -> Option<f64> {
        self.get(k)?.trim().parse().ok().filter(|x: &f64| x.is_finite())
    }
    pub fn flag(&self, k: K, default: bool) -> bool {
        self.get(k).map_or(default, truthy)
    }
}

pub fn truthy(s: &str) -> bool {
    s.eq_ignore_ascii_case("true")
        || s.eq_ignore_ascii_case("yes")
        || s.trim().parse::<f64>().is_ok_and(|x| x != 0.0)
}

impl<'a> Graph<'a> {
    pub fn attrs(&self, head: u32) -> Attrs<'_> {
        let mut out = Attrs([None; KNOWN.len()]);
        for a in self.chain(head) {
            if let Some(slot @ None) = out.0.get_mut(a.key as usize) {
                *slot = Some(&a.val);
            }
        }
        out
    }

    /// Every attribute set from `head`, newest first; a key may repeat.
    pub fn all_attrs(&self, head: u32) -> impl Iterator<Item = (&str, &Val<'a>)> {
        self.chain(head).map(|a| (&*self.keys[a.key as usize], &a.val))
    }

    fn chain(&self, mut head: u32) -> impl Iterator<Item = &Attr<'a>> {
        std::iter::from_fn(move || {
            let a = self.attrs.get(head as usize)?;
            head = a.next;
            Some(a)
        })
    }

    fn push(&mut self, head: &mut u32, key: u32, val: Val<'a>) {
        self.attrs.push(Attr { key, next: *head, val });
        *head = self.attrs.len() as u32 - 1;
    }

    /// Like `push`, but drops an older value so that lists of defaults stay short.
    fn replace(&mut self, head: &mut u32, key: u32, val: Val<'a>) {
        if self.chain(*head).any(|a| a.key == key) {
            let old: Vec<_> = self
                .chain(*head)
                .filter(|a| a.key != key)
                .map(|a| (a.key, a.val.clone()))
                .collect();
            *head = NONE;
            for (k, v) in old.into_iter().rev() {
                self.push(head, k, v);
            }
        }
        self.push(head, key, val);
    }
}

/// FxHash: names are short and the default hasher shows up in profiles.
#[derive(Default)]
struct Fx(u64);

impl Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut b = [0; 8];
            b[..c.len()].copy_from_slice(c);
            self.write_u64(u64::from_le_bytes(b));
        }
    }
    fn write_u8(&mut self, x: u8) {
        self.write_u64(x as u64);
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(x as u64);
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
}
type Map<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

#[derive(Clone, Debug, PartialEq)]
enum Tok<'a> {
    Id(Val<'a>),
    /// Lower-case keyword.
    Kw(&'static str),
    Sym(u8),
    /// True for `->`.
    Op(bool),
    Eof,
}

struct Lexer<'a> {
    src: &'a str,
    /// Start of the current token, and where to read on.
    at: usize,
    pos: usize,
    tok: Tok<'a>,
}

impl<'a> Lexer<'a> {
    fn fail<T>(&self, what: &str) -> Result<T, String> {
        let line = 1 + self.src.as_bytes()[..self.at].iter().filter(|&&b| b == b'\n').count();
        let near: String =
            self.src[self.at..].chars().take_while(|c| *c != '\n').take(20).collect();
        Err(match near.as_str() {
            "" if self.at == self.src.len() => format!("line {line}: {what} at end of input"),
            _ => format!("line {line}: {what} near '{near}'"),
        })
    }

    /// Skips blanks and comments.
    fn skip(&mut self) -> Result<(), String> {
        let s = self.src.as_bytes();
        loop {
            let rest = &s[self.pos..];
            let line_start = self.pos == 0 || s[self.pos - 1] == b'\n';
            match rest {
                [b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c | 0, ..] => self.pos += 1,
                [b'#', ..] if line_start => self.line(),
                [b'/', b'/', ..] => self.line(),
                [b'/', b'*', ..] => match self.src[self.pos + 2..].find("*/") {
                    Some(n) => self.pos += n + 4,
                    None => {
                        self.at = self.pos;
                        return self.fail("unterminated comment");
                    }
                },
                _ => return Ok(()),
            }
        }
    }

    fn line(&mut self) {
        let rest = &self.src[self.pos..];
        self.pos += rest.find('\n').unwrap_or(rest.len());
    }

    fn next(&mut self) -> Result<Tok<'a>, String> {
        self.skip()?;
        self.at = self.pos;
        let s = &self.src.as_bytes()[self.pos..];
        let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80;
        let new = match s {
            [] => Tok::Eof,
            [b'"', ..] => Tok::Id(Val { text: self.quoted()?, html: false }),
            [b'<', ..] => Tok::Id(Val { text: self.html()?.into(), html: true }),
            [b'-', c @ (b'-' | b'>'), ..] => {
                self.pos += 2;
                Tok::Op(*c == b'>')
            }
            [b'0'..=b'9' | b'.' | b'-', ..] => {
                let sign = (s[0] == b'-') as usize;
                let digits =
                    |from: usize| s[from..].iter().take_while(|b| b.is_ascii_digit()).count();
                let mut n = sign + digits(sign);
                let mut any = n > sign;
                if s.get(n) == Some(&b'.') {
                    let frac = digits(n + 1);
                    any |= frac > 0;
                    n += 1 + frac;
                }
                if !any {
                    return self.fail("syntax error");
                }
                self.word(n)
            }
            [c, ..] if word(c) => {
                let n = s.iter().take_while(|b| word(b)).count();
                let kw = ["node", "edge", "graph", "digraph", "subgraph", "strict"];
                match kw.iter().find(|k| k.len() == n && k.as_bytes().eq_ignore_ascii_case(&s[..n]))
                {
                    Some(k) => {
                        self.pos += n;
                        Tok::Kw(k)
                    }
                    None => self.word(n),
                }
            }
            [c, ..] => {
                self.pos += 1;
                Tok::Sym(*c)
            }
        };
        Ok(std::mem::replace(&mut self.tok, new))
    }

    fn word(&mut self, n: usize) -> Tok<'a> {
        let text = &self.src[self.pos..self.pos + n];
        self.pos += n;
        Tok::Id(Val { text: text.into(), html: false })
    }

    /// A quoted string and any others joined to it with `+`.
    fn quoted(&mut self) -> Result<Cow<'a, str>, String> {
        let mut out = Cow::Borrowed("");
        loop {
            let from = self.pos + 1;
            let mut special = false;
            let mut bytes = self.src.as_bytes()[from..].iter().enumerate();
            let end = loop {
                match bytes.next() {
                    Some((i, b'"')) => break from + i,
                    Some((_, b'\\')) => {
                        special |= matches!(bytes.next(), Some((_, b'"' | b'\n' | b'\r')));
                    }
                    Some(_) => (),
                    None => return self.fail("unterminated string"),
                }
            };
            let mut part = Cow::Borrowed(&self.src[from..end]);
            if special {
                part = unescape(&part).into();
            }
            if out.is_empty() {
                out = part;
            } else {
                out.to_mut().push_str(&part);
            }
            self.pos = end + 1;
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
        let from = self.pos + 1;
        let mut depth = 0;
        for (i, b) in self.src.as_bytes()[from..].iter().enumerate() {
            match b {
                b'<' => depth += 1,
                b'>' if depth == 0 => {
                    self.pos = from + i + 1;
                    return Ok(&self.src[from..from + i]);
                }
                b'>' => depth -= 1,
                _ => (),
            }
        }
        self.fail("unterminated HTML string")
    }

    fn eat(&mut self, c: u8) -> Result<bool, String> {
        let hit = self.tok == Tok::Sym(c);
        if hit {
            self.next()?;
        }
        Ok(hit)
    }

    fn id(&mut self) -> Result<Val<'a>, String> {
        match self.tok {
            Tok::Id(_) => match self.next()? {
                Tok::Id(v) => Ok(v),
                _ => unreachable!(),
            },
            _ => self.fail("syntax error"),
        }
    }
}

/// `\"` becomes `"` and an escaped newline vanishes; other escapes belong to labels.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('"')) => out.push(chars.next().unwrap()),
            ('\\', Some('\n')) => _ = chars.next(),
            ('\\', Some('\r')) => {
                chars.next();
                chars.next_if_eq(&'\n');
            }
            ('\\', Some(_)) => out.extend([c, chars.next().unwrap()]),
            _ => out.push(c),
        }
    }
    out
}

/// An open `{ ... }`.
struct Scope<'a> {
    sub: u32,
    node_attrs: u32,
    edge_attrs: u32,
    /// Operands of the current statement: `ends[starts[i]..starts[i + 1]]`.
    starts: Vec<usize>,
    ends: Vec<(u32, Option<Cow<'a, str>>)>,
}

struct Parser<'a> {
    lex: Lexer<'a>,
    g: Graph<'a>,
    keys: Map<Cow<'a, str>, u32>,
    names: Map<Cow<'a, str>, u32>,
    subs: Map<(u32, Cow<'a, str>), u32>,
    members: HashSet<(u32, u32), BuildHasherDefault<Fx>>,
    /// Edges of a strict graph.
    pairs: Map<(u32, u32), u32>,
}

/// Reads every graph in `src`, after adding the command line's `-G`, `-N` and `-E` settings.
pub fn parse<'a>(src: &'a str, cli: &[(char, &'a str, &'a str)]) -> Result<Vec<Graph<'a>>, String> {
    let src = src.trim_start_matches('\u{feff}');
    let mut lex = Lexer { src, at: 0, pos: 0, tok: Tok::Eof };
    lex.next()?;
    let mut out = vec![];
    while lex.tok != Tok::Eof {
        let mut p = Parser {
            lex,
            g: Graph::default(),
            keys: Map::default(),
            names: Map::default(),
            subs: Map::default(),
            members: HashSet::default(),
            pairs: Map::default(),
        };
        p.graph(cli)?;
        out.push(p.g);
        lex = p.lex;
        while lex.eat(b';')? {}
    }
    Ok(out)
}

impl<'a> Parser<'a> {
    fn graph(&mut self, cli: &[(char, &'a str, &'a str)]) -> Result<(), String> {
        for k in KNOWN {
            self.key((*k).into());
        }
        self.g.strict = self.lex.tok == Tok::Kw("strict");
        if self.g.strict {
            self.lex.next()?;
        }
        self.g.directed = self.lex.tok == Tok::Kw("digraph");
        if !self.g.directed && self.lex.tok != Tok::Kw("graph") {
            return self.lex.fail("expected 'graph' or 'digraph'");
        }
        self.lex.next()?;
        let name = if let Tok::Id(_) = self.lex.tok { self.lex.id()?.text } else { "".into() };
        if self.lex.tok != Tok::Sym(b'{') {
            return self.lex.fail("expected '{'");
        }
        self.lex.next()?;
        self.g.subs.push(Sub { name, parent: 0, attrs: NONE, nodes: vec![] });
        let mut root =
            Scope { sub: 0, node_attrs: NONE, edge_attrs: NONE, starts: vec![], ends: vec![] };
        for &(kind, k, v) in cli {
            let list = match kind {
                'G' => &mut self.g.subs[0].attrs,
                'N' => &mut root.node_attrs,
                _ => &mut root.edge_attrs,
            };
            let mut head = *list;
            let key = self.key(k.into());
            self.g.replace(&mut head, key, Val { text: v.into(), html: false });
            match kind {
                'G' => self.g.subs[0].attrs = head,
                'N' => root.node_attrs = head,
                _ => root.edge_attrs = head,
            }
        }
        self.body(root)
    }

    fn key(&mut self, name: Cow<'a, str>) -> u32 {
        if let Some(&k) = self.keys.get(&name) {
            return k;
        }
        let k = self.g.keys.len() as u32;
        self.g.keys.push(name.clone());
        self.keys.insert(name, k);
        k
    }

    /// Statements up to the brace closing `root`. Nesting uses a stack, not recursion.
    fn body(&mut self, root: Scope<'a>) -> Result<(), String> {
        let mut outer: Vec<Scope> = vec![];
        let mut s = root;
        loop {
            // Whether an edge operator is waiting for its right side.
            let pending = !s.starts.is_empty();
            match self.lex.tok {
                Tok::Sym(b'}') if !pending => {
                    let Some(up) = outer.pop() else {
                        return self.lex.next().map(|_| ());
                    };
                    let sub = std::mem::replace(&mut s, up).sub;
                    self.lex.next()?;
                    s.starts.push(s.ends.len());
                    // Only edges read the members, so skip copying them otherwise.
                    if s.starts.len() > 1 || matches!(self.lex.tok, Tok::Op(_)) {
                        s.ends.extend(self.g.subs[sub as usize].nodes.iter().map(|&n| (n, None)));
                    }
                }
                Tok::Sym(b'{') | Tok::Kw("subgraph") => {
                    let mut name = Cow::Borrowed("");
                    if self.lex.next()? != Tok::Sym(b'{') {
                        if let Tok::Id(_) = self.lex.tok {
                            name = self.lex.id()?.text;
                        }
                        if !self.lex.eat(b'{')? {
                            return self.lex.fail("expected '{'");
                        }
                    }
                    let sub = self.subgraph(s.sub, name);
                    let inner = Scope { sub, starts: vec![], ends: vec![], ..s };
                    outer.push(std::mem::replace(&mut s, inner));
                    continue;
                }
                Tok::Sym(b';') if !pending => {
                    self.lex.next()?;
                    continue;
                }
                Tok::Kw(kind @ ("graph" | "node" | "edge")) if !pending => {
                    self.lex.next()?;
                    if self.lex.tok != Tok::Sym(b'[') {
                        return self.lex.fail("expected '['");
                    }
                    let attrs = self.attr_lists()?;
                    let mut head = match kind {
                        "graph" => self.g.subs[s.sub as usize].attrs,
                        "node" => s.node_attrs,
                        _ => s.edge_attrs,
                    };
                    for (k, v) in attrs {
                        self.g.replace(&mut head, k, v);
                    }
                    match kind {
                        "graph" => self.g.subs[s.sub as usize].attrs = head,
                        "node" => s.node_attrs = head,
                        _ => s.edge_attrs = head,
                    }
                    continue;
                }
                Tok::Id(_) => {
                    let id = self.lex.id()?.text;
                    if !pending && self.lex.eat(b'=')? {
                        let val = self.lex.id()?;
                        let key = self.key(id);
                        let mut head = self.g.subs[s.sub as usize].attrs;
                        self.g.replace(&mut head, key, val);
                        self.g.subs[s.sub as usize].attrs = head;
                        continue;
                    }
                    s.starts.push(s.ends.len());
                    self.node_ref(&mut s, id)?;
                    // `a, b -> c` lists several nodes in one operand.
                    while self.lex.tok == Tok::Sym(b',') {
                        self.lex.next()?;
                        let id = self.lex.id()?.text;
                        self.node_ref(&mut s, id)?;
                    }
                }
                _ => return self.lex.fail("syntax error"),
            }
            if let Tok::Op(arrow) = self.lex.tok {
                if arrow != self.g.directed {
                    let hint =
                        if arrow { "'->' in an undirected graph" } else { "'--' in a digraph" };
                    return self.lex.fail(hint);
                }
                self.lex.next()?;
                continue;
            }
            let attrs = self.attr_lists()?;
            self.finish(&mut s, attrs);
        }
    }

    /// Ends a node or edge statement.
    fn finish(&mut self, s: &mut Scope<'a>, attrs: Vec<(u32, Val<'a>)>) {
        if s.starts.len() == 1 {
            for (n, _) in &s.ends {
                let mut head = self.g.nodes[*n as usize].attrs;
                for (k, v) in &attrs {
                    self.g.push(&mut head, *k, v.clone());
                }
                self.g.nodes[*n as usize].attrs = head;
            }
        }
        s.starts.push(s.ends.len());
        for w in s.starts.windows(3) {
            for t in &s.ends[w[0]..w[1]] {
                for h in &s.ends[w[1]..w[2]] {
                    self.edge(s.edge_attrs, t, h, &attrs);
                }
            }
        }
        s.starts.clear();
        s.ends.clear();
    }

    fn edge(
        &mut self,
        defaults: u32,
        tail: &(u32, Option<Cow<'a, str>>),
        head: &(u32, Option<Cow<'a, str>>),
        attrs: &[(u32, Val<'a>)],
    ) {
        let mut e = Edge { tail: tail.0, head: head.0, attrs: defaults };
        let mut at = self.g.edges.len();
        if self.g.strict {
            let mut pair = (e.tail, e.head);
            if !self.g.directed && pair.0 > pair.1 {
                pair = (pair.1, pair.0);
            }
            at = *self.pairs.entry(pair).or_insert(at as u32) as usize;
            if let Some(old) = self.g.edges.get(at) {
                e = Edge { ..*old };
            }
        }
        for (k, port) in [(K::tailport, &tail.1), (K::headport, &head.1)] {
            if let Some(p) = port {
                self.g.push(&mut e.attrs, k as u32, Val { text: p.clone(), html: false });
            }
        }
        for (k, v) in attrs {
            self.g.push(&mut e.attrs, *k, v.clone());
        }
        match self.g.edges.get_mut(at) {
            Some(old) => *old = e,
            None => self.g.edges.push(e),
        }
    }

    /// Finds or makes a node, puts it in the current subgraph and reads its `:port:compass`.
    fn node_ref(&mut self, s: &mut Scope<'a>, name: Cow<'a, str>) -> Result<(), String> {
        let n = match self.names.get(&name) {
            Some(&n) => n,
            None => {
                let n = self.g.nodes.len() as u32;
                self.names.insert(name.clone(), n);
                self.g.nodes.push(Node { name, attrs: s.node_attrs });
                n
            }
        };
        let mut sub = s.sub;
        while sub != 0 && self.members.insert((sub, n)) {
            self.g.subs[sub as usize].nodes.push(n);
            sub = self.g.subs[sub as usize].parent;
        }
        let mut port: Option<Cow<str>> = None;
        while self.lex.eat(b':')? {
            let id = self.lex.id()?.text;
            port = Some(match port {
                Some(p) => (p + ":") + id,
                None => id,
            });
        }
        s.ends.push((n, port));
        Ok(())
    }

    fn subgraph(&mut self, parent: u32, name: Cow<'a, str>) -> u32 {
        let new = self.g.subs.len() as u32;
        if !name.is_empty() {
            let id = *self.subs.entry((parent, name.clone())).or_insert(new);
            if id != new {
                return id;
            }
        }
        let attrs = self.g.subs[parent as usize].attrs;
        self.g.subs.push(Sub { name, parent, attrs, nodes: vec![] });
        new
    }

    /// `[a=b, c=d; e=f] [g=h]`.
    fn attr_lists(&mut self) -> Result<Vec<(u32, Val<'a>)>, String> {
        let mut out = vec![];
        while self.lex.eat(b'[')? {
            while !self.lex.eat(b']')? {
                if self.lex.eat(b',')? || self.lex.eat(b';')? {
                    continue;
                }
                let name = self.lex.id()?.text;
                let key = self.key(name);
                if !self.lex.eat(b'=')? {
                    return self.lex.fail("expected '='");
                }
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
        parse(src, &[]).unwrap().pop().unwrap()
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
        assert_eq!(g.attrs(g.edges[2].attrs).get(K::headport), Some("p:ne"));
    }

    #[test]
    fn scopes() {
        let g = one(
            "digraph { node [shape=box]; a; subgraph s { graph [x=1]; node [shape=circle color=red]; b; a }
             c; node [shape=\"\"]; d; a [color=blue] edge [w=1]; a -> b [w=2]; a -> c }",
        );
        let get = |n: usize, k| g.attrs(g.nodes[n].attrs).get(k);
        assert_eq!(
            [0, 1, 2, 3].map(|n| get(n, K::shape)),
            [Some("box"), Some("circle"), Some("box"), None]
        );
        assert_eq!([0, 1, 2].map(|n| get(n, K::color)), [Some("blue"), Some("red"), None]);
        let first = |e: &Edge| g.all_attrs(e.attrs).next().map(|a| a.1.text.to_string());
        assert_eq!(
            g.edges.iter().map(first).collect::<Vec<_>>(),
            [Some("2".into()), Some("1".into())]
        );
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
            assert_eq!(parse(src, &[]).err().as_deref(), Some(want));
        }
        let deep = "digraph {".to_string() + &"{".repeat(200_000);
        assert!(parse(&deep, &[]).is_err());
        for (i, _) in
            "strict graph g { a:b:c -- {d; e} [f=\"\\\"\" + \"h\"] /* i */ <j> }".char_indices()
        {
            let _ = parse(
                &"strict graph g { a:b:c -- {d; e} [f=\"\\\"\" + \"h\"] /* i */ <j> }"[..i],
                &[],
            );
        }
    }
}
