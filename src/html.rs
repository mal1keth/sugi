//! The commonly used part of HTML-like labels: styled text and tables. Other tags are ignored.
use crate::{
    shape::Rect,
    svg,
    text::{Align, Font, Text},
    types::Pt,
};

pub enum Html<'g> {
    /// Lines of single-font runs.
    Text(Vec<(Vec<Text<'g>>, Align)>),
    Table(Table<'g>),
}

pub struct Table<'g> {
    cells: Vec<Cell<'g>>,
    /// Width of each column and height of each row.
    cols: Vec<f64>,
    rows: Vec<f64>,
    border: f64,
    spacing: f64,
    look: Look<'g>,
}

/// What tables and cells have in common.
struct Look<'g> {
    fill: Option<&'g str>,
    color: &'g str,
    port: Option<&'g str>,
    rounded: bool,
    /// Relative to the node centre, once placed.
    rect: Rect,
}

struct Cell<'g> {
    row: usize,
    col: usize,
    rowspan: usize,
    colspan: usize,
    /// Border plus padding.
    inset: f64,
    border: f64,
    min: Pt,
    align: Align,
    /// -1 top, 0 middle, 1 bottom.
    valign: f64,
    look: Look<'g>,
    content: Html<'g>,
}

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
    fn align(&self) -> Align {
        match self.get("align").map(str::to_ascii_lowercase).as_deref() {
            Some("left") => Align::Left,
            Some("right") => Align::Right,
            _ => Align::Center,
        }
    }
    fn look(&self, color: &'g str) -> Look<'g> {
        Look {
            fill: self.get("bgcolor"),
            color: self.get("color").unwrap_or(color),
            port: self.get("port"),
            rounded: self.get("style").is_some_and(|s| s.to_ascii_lowercase().contains("rounded")),
            rect: [0.0; 4],
        }
    }
}

/// Reads a tag at the start of `s` and returns the rest.
fn tag(s: &str) -> Option<(Tag<'_>, &str)> {
    let s = s.strip_prefix('<')?;
    if let Some(comment) = s.strip_prefix("!--") {
        let end = comment.find("-->")?;
        return Some((
            Tag { name: String::new(), closing: false, attrs: vec![] },
            &comment[end + 3..],
        ));
    }
    let closing = s.starts_with('/');
    let s = s.trim_start_matches('/');
    let end = s.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(s.len());
    let mut tag = Tag { name: s[..end].to_ascii_lowercase(), closing, attrs: vec![] };
    let mut s = s[end..].trim_start();
    while !s.is_empty() {
        if let Some(rest) = s.strip_prefix('>') {
            return Some((tag, rest));
        }
        let end = s.find(|c: char| c.is_whitespace() || "=>/".contains(c)).unwrap_or(s.len());
        let key = &s[..end];
        s = s[end..].trim_start();
        let Some(rest) = s.strip_prefix('=') else {
            // A lone word or the slash of `<br/>`.
            s = s.strip_prefix('/').unwrap_or(s);
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| "\"'".contains(*c));
        let (value, rest) = match quote {
            Some(q) => rest[1..].split_once(q)?,
            None => rest.split_at(rest.find(|c: char| c.is_whitespace() || c == '>')?),
        };
        tag.attrs.push((key, value));
        s = rest.trim_start();
    }
    None
}

/// Parses until the end of the enclosing cell, or of `s`.
fn content<'g>(s: &mut &'g str, base: Font<'g>, depth: u32) -> Html<'g> {
    let mut fonts = vec![base];
    let mut done = vec![];
    let mut runs: Vec<Text> = vec![];
    let mut table = None;
    while !s.is_empty() {
        let font = fonts[fonts.len() - 1];
        let Some((t, rest)) = tag(s) else {
            let end = s[1..].find('<').map_or(s.len(), |i| i + 1);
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
                // Backslashes are plain characters here; entities are not.
                runs.push(Text::new(&words.replace('\\', "\\\\"), font, &|_| None));
            }
            continue;
        };
        match (&*t.name, t.closing) {
            ("td" | "th" | "tr" | "table", true) => break,
            ("table", false) if depth < 50 => {
                *s = rest;
                table = Some(self::table(s, &t, font, depth + 1));
                continue;
            }
            ("br", _) => {
                if runs.is_empty() {
                    runs.push(Text::new("", font, &|_| None));
                }
                done.push((std::mem::take(&mut runs), t.align()));
            }
            ("b" | "i" | "u" | "font", true) => {
                if fonts.len() > 1 {
                    fonts.pop();
                }
            }
            (name @ ("b" | "i" | "u" | "font"), false) => fonts.push(Font {
                name: t.get("face").unwrap_or(font.name),
                size: t.num("point-size").unwrap_or(font.size),
                color: t.get("color").unwrap_or(font.color),
                bold: font.bold || name == "b",
                italic: font.italic || name == "i",
                underline: font.underline || name == "u",
            }),
            _ => (),
        }
        *s = rest;
    }
    if let Some(t) = table {
        return Html::Table(t);
    }
    if !runs.is_empty() || done.is_empty() {
        done.push((runs, Align::Center));
    }
    Html::Text(done)
}

/// Parses rows and cells up to and including `</table>`.
fn table<'g>(s: &mut &'g str, t: &Tag<'g>, font: Font<'g>, depth: u32) -> Table<'g> {
    let border = t.num("border").unwrap_or(1.0);
    let look = t.look("black");
    let mut cells: Vec<Cell> = vec![];
    // First free row of each column, and the current row counted from 1.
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
                let fits = |at: usize| free.iter().skip(at).take(colspan).all(|&f| f < row);
                let col = (0..=free.len()).find(|&at| fits(at)).unwrap_or(0);
                free.resize(free.len().max(col + colspan), 0);
                free[col..col + colspan].fill(row + rowspan - 1);
                let border = c.num("border").or(t.num("cellborder")).unwrap_or(border);
                cells.push(Cell {
                    row: row - 1,
                    col,
                    rowspan,
                    colspan,
                    inset: border + c.num("cellpadding").or(t.num("cellpadding")).unwrap_or(2.0),
                    border,
                    min: (c.num("width").unwrap_or(0.0), c.num("height").unwrap_or(0.0)),
                    align: c.align(),
                    valign: match c.get("valign").map(str::to_ascii_lowercase).as_deref() {
                        Some("top") => -1.0,
                        Some("bottom") => 1.0,
                        _ => 0.0,
                    },
                    look: c.look(look.color),
                    content: content(s, font, depth),
                });
            }
            _ => (),
        }
    }
    let spacing = t.num("cellspacing").unwrap_or(2.0);
    let size = |c: &Cell| {
        let (w, h) = c.content.size();
        ((w + 2.0 * c.inset).max(c.min.0), (h + 2.0 * c.inset).max(c.min.1))
    };
    let cols = tracks(cells.iter().map(|c| (c.col, c.colspan, size(c).0)), spacing);
    let rows = tracks(cells.iter().map(|c| (c.row, c.rowspan, size(c).1)), spacing);
    let mut out = Table { cells, cols, rows, border, spacing, look };
    let (w, h) = out.size();
    let more =
        |min: Option<f64>, size: f64, n: usize| (min.unwrap_or(0.0) - size).max(0.0) / n as f64;
    let (dx, dy) =
        (more(t.num("width"), w, out.cols.len()), more(t.num("height"), h, out.rows.len()));
    out.cols.iter_mut().for_each(|x| *x += dx);
    out.rows.iter_mut().for_each(|y| *y += dy);
    out
}

/// Sizes of columns or rows that hold cells of (start, span, size).
fn tracks(cells: impl Iterator<Item = (usize, usize, f64)>, spacing: f64) -> Vec<f64> {
    let mut cells: Vec<_> = cells.collect();
    cells.sort_by_key(|c| c.1);
    let mut out = vec![0.0; cells.iter().map(|c| c.0 + c.1).max().unwrap_or(0)];
    for (start, span, size) in cells {
        let part = &mut out[start..start + span];
        let have = part.iter().sum::<f64>() + spacing * (span - 1) as f64;
        let more = (size - have).max(0.0) / span as f64;
        part.iter_mut().for_each(|x| *x += more);
    }
    out
}

impl<'g> Html<'g> {
    pub fn new(mut s: &'g str, font: Font<'g>) -> Html<'g> {
        content(&mut s, font, 0)
    }

    pub fn size(&self) -> Pt {
        match self {
            Html::Text(lines) => lines.iter().fold((0.0, 0.0), |(w, h), (runs, _)| {
                let (lw, lh) = line_size(runs);
                (f64::max(w, lw), h + lh)
            }),
            Html::Table(t) => t.size(),
        }
    }

    /// Fits tables into `rect`.
    pub fn place(&mut self, rect: Rect) {
        let Html::Table(t) = self else { return };
        t.look.rect = rect;
        let (w, h) = t.size();
        let dx = (rect[2] - rect[0] - w) / t.cols.len().max(1) as f64;
        let dy = (rect[3] - rect[1] - h) / t.rows.len().max(1) as f64;
        // Start of each track.
        let starts = |from: f64, sizes: &[f64], more: f64| {
            let mut at = from + t.border + t.spacing;
            let step = |s: &f64| (at, at += s + more + t.spacing).0;
            sizes.iter().map(step).chain([0.0]).collect::<Vec<_>>()
        };
        let (mut xs, mut ys) = (starts(rect[0], &t.cols, dx), starts(rect[1], &t.rows, dy));
        // The end of the last track, as if another followed.
        let end = |v: &mut Vec<f64>, x: f64| *v.last_mut().unwrap() = x - t.border;
        end(&mut xs, rect[2]);
        end(&mut ys, rect[3]);
        for c in &mut t.cells {
            let (r, b) = (xs[c.col + c.colspan] - t.spacing, ys[c.row + c.rowspan] - t.spacing);
            let (l, t, i) = (xs[c.col], ys[c.row], c.inset);
            c.look.rect = [l, t, r, b];
            c.content.place([l + i, t + i, r - i, b - i]);
        }
    }

    pub fn find(&self, port: &str) -> Option<Rect> {
        let Html::Table(t) = self else { return None };
        if t.look.port == Some(port) {
            return Some(t.look.rect);
        }
        t.cells.iter().find_map(|c| {
            if c.look.port == Some(port) { Some(c.look.rect) } else { c.content.find(port) }
        })
    }

    /// Draws around `at`; text is centred there, tables go where they were placed.
    pub fn draw(&self, out: &mut String, at: Pt) {
        match self {
            Html::Text(lines) => {
                let (w, h) = self.size();
                let mut y = at.1 - h / 2.0;
                for (runs, align) in lines {
                    let (lw, lh) = line_size(runs);
                    let mut x = match align {
                        Align::Left => at.0 - w / 2.0,
                        Align::Center => at.0 - lw / 2.0,
                        Align::Right => at.0 + w / 2.0 - lw,
                    };
                    for run in runs {
                        svg::text(out, run, (x + run.size.0 / 2.0, y + lh / 2.0), 0.0);
                        x += run.size.0;
                    }
                    y += lh;
                }
            }
            Html::Table(t) => {
                t.look.draw(out, at, t.border);
                for c in &t.cells {
                    c.look.draw(out, at, c.border);
                    let (w, h) = c.content.size();
                    let [l, t, r, b] = c.look.rect;
                    let dx = ((r - l - w) / 2.0 - c.inset).max(0.0);
                    let dy = ((b - t - h) / 2.0 - c.inset).max(0.0);
                    let x = match c.align {
                        Align::Left => -dx,
                        Align::Center => 0.0,
                        Align::Right => dx,
                    };
                    let (mut x, mut y) =
                        ((l + r) / 2.0 + x + at.0, (t + b) / 2.0 + dy * c.valign + at.1);
                    if let Html::Table(_) = c.content {
                        (x, y) = at;
                    }
                    c.content.draw(out, (x, y));
                }
            }
        }
    }
}

fn line_size(runs: &[Text]) -> Pt {
    runs.iter().fold((0.0, 0.0), |(w, h), r| (w + r.size.0, f64::max(h, r.size.1)))
}

impl Table<'_> {
    fn size(&self) -> Pt {
        let along = |v: &[f64]| {
            v.iter().sum::<f64>() + self.spacing * (v.len() + 1) as f64 + 2.0 * self.border
        };
        (along(&self.cols), along(&self.rows))
    }
}

impl Look<'_> {
    fn draw(&self, out: &mut String, at: Pt, border: f64) {
        let mut pen = String::new();
        svg::paint(&mut pen, "fill", self.fill.unwrap_or("none"));
        svg::paint(&mut pen, "stroke", if border > 0.0 { self.color } else { "none" });
        if border > 1.0 {
            pen.push_str(&format!(" stroke-width=\"{border}\""));
        }
        if self.fill.is_some() || border > 0.0 {
            // Strokes straddle the outline, so move it in by half the border.
            let i = border / 2.0;
            let [l, t, r, b] = self.rect;
            let r = [at.0 + l + i, at.1 + t + i, at.0 + r - i, at.1 + b - i];
            svg::rect(out, &pen, r, self.rounded);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_and_ports() {
        let font = Font {
            name: "Courier",
            size: 10.0,
            color: "",
            bold: false,
            italic: false,
            underline: false,
        };
        let src = "<TABLE BORDER='0' CELLBORDER='1' CELLSPACING='0' CELLPADDING='1'>\
            <TR><TD ROWSPAN='2' PORT='a'>ab<BR/>c</TD><TD>&lt;</TD></TR><TR><TD PORT='b'><X>d</X></TD></TR></TABLE>";
        let mut h = Html::new(src, font);
        // Columns of 12 + 4 and 6 + 4, rows of 12 + 4.
        assert_eq!(h.size(), (26.0, 32.0));
        h.place([-13.0, -16.0, 13.0, 16.0]);
        assert_eq!(h.find("a"), Some([-13.0, -16.0, 3.0, 16.0]));
        assert_eq!(h.find("b"), Some([3.0, 0.0, 13.0, 16.0]));
        for broken in ["<", "<table", "<table><tr><td", "</b>x<font a=", "<table></table>", "a<b>c"]
        {
            let mut h = Html::new(broken, font);
            h.place([0.0; 4]);
            h.draw(&mut String::new(), (0.0, 0.0));
        }
    }
}
