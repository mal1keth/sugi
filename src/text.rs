//! Label text: escapes, entities and built-in font metrics.
use crate::parse::{Attrs, K};
use std::borrow::Cow;

/// Advance widths of ASCII 32..=126 in 1/1000 em, from the public Adobe font metrics.
type Widths = [u16; 95];
#[rustfmt::skip]
const TIMES: Widths = [
    250,333,408,500,500,833,778,180,333,333,500,564,250,333,250,278,500,500,500,500,500,500,500,500,
    500,500,278,278,564,564,564,444,921,722,667,667,722,611,556,722,722,333,389,722,611,889,722,722,
    556,722,667,556,611,722,722,944,722,722,611,333,278,333,469,500,333,444,500,444,500,444,333,500,
    500,278,278,500,278,778,500,500,500,500,333,389,278,500,500,722,500,500,444,480,200,480,541,
];
#[rustfmt::skip]
const TIMES_BOLD: Widths = [
    250,333,555,500,500,1000,833,278,333,333,500,570,250,333,250,278,500,500,500,500,500,500,500,500,
    500,500,333,333,570,570,570,500,930,722,667,722,722,667,611,778,778,389,500,778,667,944,722,778,
    611,778,722,556,667,722,722,1000,722,722,667,333,278,333,581,500,333,500,556,444,556,444,333,500,
    556,278,333,556,278,833,556,500,556,556,444,389,333,556,500,722,500,500,444,394,220,394,520,
];
#[rustfmt::skip]
const HELVETICA: Widths = [
    278,278,355,556,556,889,667,191,333,333,389,584,278,333,278,278,556,556,556,556,556,556,556,556,
    556,556,278,278,584,584,584,556,1015,667,667,722,722,667,611,778,722,278,500,667,556,833,722,778,
    667,778,722,667,611,722,667,944,667,667,611,278,278,278,469,556,333,556,556,500,556,556,278,556,
    556,222,222,500,222,833,556,556,556,556,333,500,278,556,500,722,500,500,500,334,260,334,584,
];
#[rustfmt::skip]
const HELVETICA_BOLD: Widths = [
    278,333,474,556,556,889,722,238,333,333,389,584,278,333,278,278,556,556,556,556,556,556,556,556,
    556,556,333,333,584,584,584,611,975,722,722,722,722,667,611,778,722,278,556,722,611,833,722,778,
    667,778,722,667,611,722,667,944,667,667,611,333,278,333,584,556,333,556,611,556,611,556,333,611,
    611,278,278,556,278,889,611,611,611,611,389,556,333,611,556,778,556,556,500,389,280,389,584,
];
const COURIER: Widths = [600; 95];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font<'g> {
    pub name: &'g str,
    pub size: f64,
    pub color: &'g str,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl<'g> Font<'g> {
    pub fn new(a: &Attrs<'g>) -> Self {
        Font {
            name: a.get(K::fontname).unwrap_or("Times,serif"),
            size: a.num(K::fontsize).unwrap_or(14.0).clamp(1.0, 1e4),
            color: a.get(K::fontcolor).unwrap_or("black"),
            bold: false,
            italic: false,
            underline: false,
        }
    }

    pub fn height(&self) -> f64 {
        self.size * 1.2
    }

    pub fn width(&self, text: &str) -> f64 {
        let name = self.name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        let bold = self.bold || has(&["bold", "black", "heavy"]);
        let table = if has(&["courier", "mono", "consol", "menlo"]) {
            &COURIER
        } else if has(&["times", "roman", "georgia", "garamond"]) {
            if bold { &TIMES_BOLD } else { &TIMES }
        } else if bold {
            &HELVETICA_BOLD
        } else {
            &HELVETICA
        };
        let units: u32 = text
            .chars()
            .map(|c| match c as u32 {
                c @ 32..=126 => table[c as usize - 32] as u32,
                // Controls and combining marks, then CJK and emoji.
                0..32 | 0x300..0x370 | 0x200b..0x2010 | 0xfe00..0xfe10 => 0,
                0x1100..0x1160
                | 0x2e80..0xd7a4
                | 0xf900..0xfb00
                | 0xfe30..0xfe70
                | 0xff00..0xff61
                | 0x1f300..0x40000 => 1000,
                _ => table[b'n' as usize - 32] as u32,
            })
            .sum();
        units as f64 * self.size / 1000.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// `l` or `r` if aligned to that side, `n` if centred: the escape that ended it.
    pub align: char,
}

/// Lines of one font.
#[derive(Clone, Debug)]
pub struct Text<'g> {
    pub lines: Vec<Line>,
    pub font: Font<'g>,
    pub size: (f64, f64),
}

impl<'g> Text<'g> {
    pub fn new(label: &str, font: Font<'g>, names: Names) -> Self {
        let lines = lines(&expand(label, names));
        let w = lines.iter().map(|l| font.width(&l.text)).fold(0.0, f64::max);
        let size = (w, lines.len() as f64 * font.height());
        Text { lines, font, size }
    }
}

/// What `\N`, `\G` and the like stand for.
pub type Names<'a> = &'a [(char, &'a str)];

/// Puts in names. As they may hold escapes themselves, this comes before `lines`.
pub fn expand<'a>(label: &'a str, names: Names<'a>) -> Cow<'a, str> {
    let mut out = Cow::Borrowed("");
    let mut rest = label;
    while let Some(at) = rest.find('\\') {
        let letter = rest[at + 1..].chars().next();
        let end = at + 1 + letter.map_or(0, char::len_utf8);
        match names.iter().find(|n| Some(n.0) == letter) {
            Some((_, name)) => {
                out += &rest[..at];
                out += *name;
            }
            None => out += &rest[..end],
        }
        rest = &rest[end..];
    }
    out + rest
}

/// Splits a label at `\n`, `\l`, `\r` and newlines, and replaces entities. Other escaped letters
/// stand for themselves.
fn lines(label: &str) -> Vec<Line> {
    let mut out = vec![];
    let mut text = String::with_capacity(label.len());
    let mut rest = label;
    while let Some(at) = rest.find(['\\', '\n', '\r', '&']) {
        text.push_str(&rest[..at]);
        let (special, after) = rest[at..].split_at(1);
        let mut chars = after.chars();
        let mut end = None;
        match special {
            "\n" => end = Some('n'),
            "\\" => match chars.next() {
                Some(c @ ('n' | 'l' | 'r')) => end = Some(c),
                c => text.push(c.unwrap_or('\\')),
            },
            "&" => {
                let (c, len) = entity(after).unwrap_or(('&', 0));
                text.push(c);
                chars = after[len..].chars();
            }
            _ => (),
        }
        rest = chars.as_str();
        if let Some(align) = end {
            out.push(Line { text: std::mem::take(&mut text), align });
        }
    }
    text.push_str(rest);
    if !text.is_empty() || out.is_empty() {
        out.push(Line { text, align: 'n' });
    }
    out
}

/// Escapes expanded in an attribute that is not a label, such as a URL.
pub fn plain(s: &str, names: Names) -> String {
    let parts: Vec<_> = lines(&expand(s, names)).into_iter().map(|l| l.text).collect();
    parts.join("\n")
}

#[rustfmt::skip]
const ENTITIES: [(&str, char); 40] = [
    ("amp", '&'), ("lt", '<'), ("gt", '>'), ("quot", '"'), ("apos", '\''), ("nbsp", '\u{a0}'),
    ("copy", '©'), ("reg", '®'), ("deg", '°'), ("plusmn", '±'), ("middot", '·'), ("times", '×'),
    ("laquo", '«'), ("raquo", '»'), ("sect", '§'), ("micro", 'µ'), ("euro", '€'), ("bull", '•'),
    ("hellip", '…'), ("ndash", '–'), ("mdash", '—'), ("larr", '←'), ("uarr", '↑'), ("rarr", '→'),
    ("darr", '↓'), ("harr", '↔'), ("rArr", '⇒'), ("le", '≤'), ("ge", '≥'), ("ne", '≠'),
    ("infin", '∞'), ("alpha", 'α'), ("beta", 'β'), ("gamma", 'γ'), ("delta", 'δ'), ("lambda", 'λ'),
    ("mu", 'μ'), ("pi", 'π'), ("sigma", 'σ'), ("omega", 'ω'),
];

/// The character an entity stands for and its length, given the text after `&`.
fn entity(s: &str) -> Option<(char, usize)> {
    let name = &s[..s.bytes().take(12).position(|b| b == b';')?];
    let c = match name.strip_prefix('#') {
        Some(n) => char::from_u32(match n.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => n.parse().ok()?,
        })?,
        None => ENTITIES.iter().find(|e| e.0 == name)?.1,
    };
    Some((c, name.len() + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        let names = &[('N', r"m\e\l\N")];
        let got = lines(&expand(r"\N&lt;x\\\l&#233;&bogus;\r&\\N", names));
        let want = [("me", 'l'), ("N<x\\", 'l'), ("é&bogus;", 'r'), ("&\\N", 'n')];
        assert_eq!(got, want.map(|(t, align)| Line { text: t.into(), align }));
        assert_eq!(lines("").len(), 1);
        assert_eq!(lines("a\\n").len(), 1);
    }
}
