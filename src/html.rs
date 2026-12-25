//! The commonly used part of HTML-like labels: styled text and tables. Other tags are ignored.
use crate::{
    shape::Rect,
    svg,
    text::{Font, Names, Text, expand},
    types::Pt,
};

pub enum Html<'g> {
    /// Lines of single-font runs, each with its place: -1 left, 0 centre, 1 right.
    Text(Vec<(Vec<Text<'g>>, f64)>),
    Table(Table<'g>),
}

pub struct Table<'g> {
    frame: Frame<'g>,
    cells: Vec<Cell<'g>>,
    /// Width of each column and height of each row.
    cols: Vec<f64>,
    rows: Vec<f64>,
    spacing: f64,
}

struct Cell<'g> {
    frame: Frame<'g>,
    /// First column and row, and how many.
    across: (usize, usize),
    down: (usize, usize),
    /// Border plus padding.
    inset: f64,
    /// Where the content goes across and down, from -1 to 1.
    align: Pt,
    content: Html<'g>,
}

/// What tables and cells have in common.
struct Frame<'g> {
    fill: Option<&'g str>,
    color: &'g str,
    port: Option<&'g str>,
    rounded: bool,
    border: f64,
    /// The size asked for.
    min: Pt,
    /// Relative to the node centre, once placed.
    rect: Rect,
}

#[derive(Default)]
struct Tag<'g> {
    name: String,
    closing: bool,
    attrs: Vec<(&'g str, &'g str)>,
}

impl<'g> Tag<'g> {
    fn get(&self, key: &str) -> Option<&'g str> {
        self.attrs.iter().find(|a| a.0.eq_ignore_ascii_case(key)).map(|a| a.1)
    }
    fn num(&self, key: &str) -> Option<f64> {
        self.get(key)?.trim().parse().ok().filter(|x| (0.0..1e5).contains(x))
    }
    fn align(&self, key: &str) -> f64 {
        match self.get(key).map(str::to_ascii_lowercase).as_deref() {
            Some("left" | "top") => -1.0,
            Some("right" | "bottom") => 1.0,
            _ => 0.0,
        }
    }
    fn frame(&self, color: &'g str, border: f64) -> Frame<'g> {
        Frame {
            fill: self.get("bgcolor"),
            color: self.get("color").unwrap_or(color),
            port: self.get("port"),
            rounded: self.get("style").is_some_and(|s| s.to_ascii_lowercase().contains("rounded")),
            border: self.num("border").unwrap_or(border),
            min: (self.num("width").unwrap_or(0.0), self.num("height").unwrap_or(0.0)),
            rect: [0.0; 4],
        }
    }
}

/// Reads a tag at the start of `s` and returns the rest. A comment is a tag without a name.
fn tag(s: &str) -> Option<(Tag<'_>, &str)> {
    let s = s.strip_prefix('<')?;
    if let Some(comment) = s.strip_prefix("!--") {
        return Some((Tag::default(), comment.split_once("-->")?.1));
    }
    let closing = s.starts_with('/');
    let s = s.trim_start_matches('/');
    let end = s.find(|c: char| !c.is_ascii_alphanumeric())?;
    let mut tag = Tag { name: s[..end].to_ascii_lowercase(), closing, attrs: vec![] };
    let mut s = s[end..].trim_start();
    loop {
        if let Some(rest) = s.strip_prefix('>') {
            return Some((tag, rest));
        }
        let (key, rest) = s.split_at(s.find(|c: char| c.is_whitespace() || "=>/".contains(c))?);
        s = rest.trim_start();
        let Some(rest) = s.strip_prefix('=') else {
            // A lone word or the slash of `<br/>`.
            s = s.strip_prefix('/').unwrap_or(s);
            continue;
        };
        let rest = rest.trim_start();
        let (value, rest) = match rest.chars().next()? {
            quote @ ('"' | '\'') => rest[1..].split_once(quote)?,
            _ => rest.split_at(rest.find(|c: char| c.is_whitespace() || c == '>')?),
        };
        tag.attrs.push((key, value));
        s = rest.trim_start();
    }
}

/// Parses until the end of the enclosing cell, or of `s`.
fn content<'g>(s: &mut &'g str, mut font: Font<'g>, names: Names, depth: u32) -> Html<'g> {
    let mut outer_fonts = vec![];
    let mut lines = vec![];
    let mut runs: Vec<Text> = vec![];
    let mut table = None;
    while !s.is_empty() {
        let Some((t, rest)) = tag(s) else {
            // A `<` that starts no tag is text.
            let end = s.char_indices().skip(1).find(|c| c.1 == '<').map_or(s.len(), |c| c.0);
            let mut words = String::new();
            for c in s[..end].chars() {
                let c = if c.is_whitespace() && c != '\u{a0}' { ' ' } else { c };
                let first = words.is_empty() && runs.is_empty();
                if c != ' ' || !(first || words.ends_with(' ')) {
                    words.push(c);
                }
            }
            *s = &s[end..];
            if !words.is_empty() {
                // Besides names and `\\`, backslashes are plain characters here.
                let words = expand(&words, names).replace("\\\\", "\\").replace('\\', "\\\\");
                runs.push(Text::new(&words, font, &[]));
            }
            continue;
        };
        if t.closing && matches!(&*t.name, "td" | "th" | "tr" | "table") {
            break;
        }
        *s = rest;
        match &*t.name {
            "table" if depth < 50 => table = Some(self::table(s, &t, font, names, depth + 1)),
            "br" => {
                if runs.is_empty() {
                    runs.push(Text::new("", font, &[]));
                }
                lines.push((std::mem::take(&mut runs), t.align("align")));
            }
            "b" | "i" | "u" | "font" if t.closing => font = outer_fonts.pop().unwrap_or(font),
            "b" | "i" | "u" | "font" => {
                outer_fonts.push(font);
                font = Font {
                    name: t.get("face").unwrap_or(font.name),
                    size: t.num("point-size").unwrap_or(font.size),
                    color: t.get("color").unwrap_or(font.color),
                    bold: font.bold || t.name == "b",
                    italic: font.italic || t.name == "i",
                    underline: font.underline || t.name == "u",
                };
            }
            _ => (),
        }
    }
    if let Some(t) = table {
        return Html::Table(t);
    }
    if !runs.is_empty() || lines.is_empty() {
        lines.push((runs, 0.0));
    }
    Html::Text(lines)
}

/// Parses rows and cells up to and including `</table>`.
fn table<'g>(s: &mut &'g str, t: &Tag<'g>, font: Font<'g>, names: Names, depth: u32) -> Table<'g> {
    let frame = t.frame("black", 1.0);
    let mut cells: Vec<Cell> = vec![];
    // First free row of each column, and the current row, both counted from 1.
    let mut free: Vec<usize> = vec![];
    let mut row = 0;
    while let Some(start) = s.find('<') {
        *s = &s[start..];
        let Some((c, rest)) = tag(s) else { break };
        *s = rest;
        match (&*c.name, c.closing) {
            ("table", true) => break,
            ("tr", false) => row += 1,
            ("td" | "th", false) => {
                row = row.max(1);
                let span = |key| c.num(key).map_or(1, |n| (n as usize).clamp(1, 1000));
                let (rowspan, colspan) = (span("rowspan"), span("colspan"));
                let fits = |at: &usize| free.iter().skip(*at).take(colspan).all(|&f| f < row);
                let col = (0..free.len()).find(fits).unwrap_or(free.len());
                free.resize(free.len().max(col + colspan), 0);
                free[col..col + colspan].fill(row + rowspan - 1);
                let frame = c.frame(frame.color, t.num("cellborder").unwrap_or(frame.border));
                let padding = c.num("cellpadding").or(t.num("cellpadding")).unwrap_or(2.0);
                cells.push(Cell {
                    across: (col, colspan),
                    down: (row - 1, rowspan),
                    inset: frame.border + padding,
                    align: (c.align("align"), c.align("valign")),
                    content: content(s, font, names, depth),
                    frame,
                });
            }
            _ => (),
        }
    }
    let spacing = t.num("cellspacing").unwrap_or(2.0);
    let size = |c: &Cell| {
        let (w, h) = c.content.size();
        ((w + 2.0 * c.inset).max(c.frame.min.0), (h + 2.0 * c.inset).max(c.frame.min.1))
    };
    let cols = tracks(cells.iter().map(|c| (c.across, size(c).0)), spacing);
    let rows = tracks(cells.iter().map(|c| (c.down, size(c).1)), spacing);
    Table { frame, cells, cols, rows, spacing }
}

/// Sizes of columns or rows that hold cells of ((start, span), size).
fn tracks(cells: impl Iterator<Item = ((usize, usize), f64)>, spacing: f64) -> Vec<f64> {
    let mut cells: Vec<_> = cells.collect();
    cells.sort_by_key(|c| c.0.1);
    let mut out = vec![0.0; cells.iter().map(|c| c.0.0 + c.0.1).max().unwrap_or(0)];
    for ((start, span), size) in cells {
        let part = &mut out[start..start + span];
        let have = part.iter().sum::<f64>() + spacing * (span - 1) as f64;
        let more = (size - have).max(0.0) / span as f64;
        part.iter_mut().for_each(|x| *x += more);
    }
    out
}

fn line_size(runs: &[Text]) -> Pt {
    runs.iter().fold((0.0, 0.0), |(w, h), r| (w + r.size.0, f64::max(h, r.size.1)))
}

impl<'g> Html<'g> {
    pub fn new(mut s: &'g str, font: Font<'g>, names: Names) -> Html<'g> {
        content(&mut s, font, names, 0)
    }

    pub fn size(&self) -> Pt {
        match self {
            Html::Text(lines) => lines.iter().fold((0.0, 0.0), |(w, h), (runs, _)| {
                let (lw, lh) = line_size(runs);
                (f64::max(w, lw), h + lh)
            }),
            Html::Table(t) => {
                (t.along(&t.cols).max(t.frame.min.0), t.along(&t.rows).max(t.frame.min.1))
            }
        }
    }

    /// Fits tables into `rect`.
    pub fn place(&mut self, rect: Rect) {
        let Html::Table(t) = self else { return };
        t.frame.rect = rect;
        // Where each track starts, and one more after the last.
        let starts = |from: f64, to: f64, sizes: &[f64]| {
            let spare = (to - from - t.along(sizes)) / sizes.len().max(1) as f64;
            let mut out = vec![from + t.frame.border + t.spacing];
            for (i, size) in sizes.iter().enumerate() {
                out.push(out[i] + size + spare + t.spacing);
            }
            out
        };
        let (xs, ys) = (starts(rect[0], rect[2], &t.cols), starts(rect[1], rect[3], &t.rows));
        for c in &mut t.cells {
            let ends =
                |starts: &[f64], (i, n): (usize, usize)| (starts[i], starts[i + n] - t.spacing);
            let ((l, r), (t, b), i) = (ends(&xs, c.across), ends(&ys, c.down), c.inset);
            c.frame.rect = [l, t, r, b];
            c.content.place([l + i, t + i, r - i, b - i]);
        }
    }

    pub fn find(&self, port: &str) -> Option<Rect> {
        let Html::Table(t) = self else { return None };
        let own = |f: &Frame| (f.port == Some(port)).then_some(f.rect);
        let in_cell = |c: &Cell| own(&c.frame).or_else(|| c.content.find(port));
        own(&t.frame).or_else(|| t.cells.iter().find_map(in_cell))
    }

    /// Draws around `at`; text is centred there, tables go where they were placed.
    pub fn draw(&self, out: &mut String, at: Pt) {
        match self {
            Html::Text(lines) => {
                let (w, h) = self.size();
                let mut y = at.1 - h / 2.0;
                for (runs, align) in lines {
                    let (lw, lh) = line_size(runs);
                    let mut x = at.0 - lw / 2.0 + (w - lw) / 2.0 * align;
                    for run in runs {
                        svg::text(out, run, (x + run.size.0 / 2.0, y + lh / 2.0), 0.0);
                        x += run.size.0;
                    }
                    y += lh;
                }
            }
            Html::Table(t) => {
                t.frame.draw(out, at);
                for c in &t.cells {
                    c.frame.draw(out, at);
                    if let Html::Table(_) = c.content {
                        c.content.draw(out, at);
                        continue;
                    }
                    let (w, h) = c.content.size();
                    let [l, t, r, b] = c.frame.rect;
                    let dx = ((r - l - w) / 2.0 - c.inset).max(0.0);
                    let dy = ((b - t - h) / 2.0 - c.inset).max(0.0);
                    let (x, y) = (at.0 + (l + r) / 2.0, at.1 + (t + b) / 2.0);
                    c.content.draw(out, (x + dx * c.align.0, y + dy * c.align.1));
                }
            }
        }
    }
}

impl Table<'_> {
    /// Room taken by columns or rows with their spacing and the border.
    fn along(&self, sizes: &[f64]) -> f64 {
        let gaps = self.spacing * (sizes.len() + 1) as f64;
        sizes.iter().sum::<f64>() + gaps + 2.0 * self.frame.border
    }
}

impl Frame<'_> {
    fn draw(&self, out: &mut String, at: Pt) {
        if self.fill.is_none() && self.border == 0.0 {
            return;
        }
        let stroke = if self.border > 0.0 { self.color } else { "" };
        let pen = svg::pen(self.fill.unwrap_or(""), stroke, self.border.max(1.0), "");
        // Strokes straddle the outline, so move it in by half the border.
        let i = self.border / 2.0;
        let [l, t, r, b] = self.rect;
        let rect = [at.0 + l + i, at.1 + t + i, at.0 + r - i, at.1 + b - i];
        svg::rect(out, &pen, rect, self.rounded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{Attrs, parse};

    #[test]
    fn spans_and_ports() {
        let g = parse("graph { fontname=Courier fontsize=10 }", &[]).remove(0).unwrap();
        let font = Font::new(&Attrs::new(&g.subs[0].attrs));
        let src = "<TABLE BORDER='0' CELLBORDER='1' CELLSPACING='0' CELLPADDING='1'>\
            <TR><TD ROWSPAN='2' PORT='a'>ab<BR/>c</TD><TD>&lt;</TD></TR><TR><TD PORT='b'><X>d</X></TD></TR></TABLE>";
        let mut h = Html::new(src, font, &[]);
        // Columns of 12 + 4 and 6 + 4, rows of 12 + 4.
        assert_eq!(h.size(), (26.0, 32.0));
        h.place([-13.0, -16.0, 13.0, 16.0]);
        assert_eq!(h.find("a"), Some([-13.0, -16.0, 3.0, 16.0]));
        assert_eq!(h.find("b"), Some([3.0, 0.0, 13.0, 16.0]));
        let broken =
            ["<", "<table", "<table><tr><td", "</b>x<font a=", "<table></table>", "é<b>ü<é"];
        for src in broken {
            let mut h = Html::new(src, font, &[]);
            h.place([0.0; 4]);
            h.draw(&mut String::new(), (0.0, 0.0));
        }
    }
}
