use std::fmt::Write as _;
use url::Url;

use super::Imported;

pub(super) const BOLD: u8 = 1;
pub(super) const ITALIC: u8 = 2;
pub(super) const UNDERLINE: u8 = 4;
pub(super) const STRIKE: u8 = 8;
const MARKS: [(u8, &str); 4] = [
    (BOLD, "**"),
    (ITALIC, "*"),
    (UNDERLINE, "__"),
    (STRIKE, "~~"),
];

#[derive(Default)]
pub(super) struct Line {
    pub text: Imported,
    pub structural: bool,
    pub table_row: bool,
    /// A figure, which has a line of its own.
    pub picture: bool,
    marks: Vec<(u8, &'static str)>,
    pub pending_space: bool,
}

impl Line {
    pub(super) fn set_marks(&mut self, style: u8) {
        let desired = MARKS.into_iter().filter(|(flag, _)| style & flag != 0);
        let common = self
            .marks
            .iter()
            .zip(desired.clone())
            .take_while(|(a, b)| **a == *b)
            .count();
        while self.marks.len() > common {
            self.text.text.push_str(self.marks.pop().unwrap().1);
        }
        for mark in desired.skip(common) {
            self.text.mark(mark.1);
            self.marks.push(mark);
        }
    }

    pub(super) fn space(&mut self, style: u8) {
        if self.pending_space && !self.text.text.is_empty() {
            let retained = self
                .marks
                .iter()
                .take_while(|(flag, _)| flag & style != 0)
                .fold(0, |flags, (flag, _)| flags | flag);
            self.set_marks(retained);
            self.text.text.push(' ');
        }
        self.pending_space = false;
    }

    fn styled_text(&mut self, text: &str, style: u8) {
        for ch in text.chars() {
            let conflict = match ch {
                '*' => style & (BOLD | ITALIC) != 0,
                '_' => style & UNDERLINE != 0,
                '~' => style & STRIKE != 0,
                '\\' => style & (BOLD | ITALIC | UNDERLINE | STRIKE) != 0,
                _ => false,
            };
            if conflict {
                self.text.mark("\\");
            }
            self.text.text.push(ch);
        }
    }

    pub(super) fn push(&mut self, content: &str, style: u8) {
        for word in content.split_inclusive(html_space) {
            let body = word.trim_end_matches(html_space);
            if !body.is_empty() {
                self.space(style);
                self.set_marks(style);
                self.styled_text(body, style);
            }
            self.pending_space |= body.len() < word.len();
        }
    }

    pub fn push_exact(&mut self, text: &str, style: u8) {
        if !text.is_empty() {
            self.space(style);
        }
        let content = text.trim_matches(char::is_whitespace);
        if let Some(start) = text.find(content).filter(|_| !content.is_empty()) {
            if start != 0 {
                self.set_marks(0);
            }
            self.text.text.push_str(&text[..start]);
            self.set_marks(style);
            self.styled_text(content, style);
            if start + content.len() == text.len() {
                return;
            }
            self.set_marks(0);
            self.text.text.push_str(&text[start + content.len()..]);
        } else if !text.is_empty() {
            self.set_marks(0);
            self.text.text.push_str(text);
        }
    }

    pub fn link(
        &mut self,
        mut label: Imported,
        href: &str,
        target: Option<&str>,
        title: Option<&str>,
    ) {
        self.space(0);
        self.set_marks(0);
        if let Some(target) = target.filter(|_| !label.text.is_empty()) {
            label.escape(['[', ']', '\\']);
            self.text.mark("[");
            self.text.append(label);
            write!(self.text.text, "]({target}").unwrap();
            if let Some(title) = title.filter(|title| !title.contains(['\n', '\r'])) {
                let mut value = Imported {
                    text: title.to_owned(),
                    ..Imported::default()
                };
                value.escape(['\\', '"']);
                self.text.text.push_str(" \"");
                self.text.append(value);
                self.text.text.push('"');
            }
            self.text.text.push(')');
        } else {
            self.text.append(label);
            write!(self.text.text, " ({href})").unwrap();
        }
    }
}

pub(super) fn html_space(c: char) -> bool {
    c.is_ascii_whitespace() || c == '\u{a0}'
}

#[derive(Default)]
pub(super) struct Output {
    pub lines: Vec<Line>,
    pub line: Line,
}

pub(super) struct TableCell {
    pub header: bool,
    pub colspan: usize,
    pub rowspan: usize,
    pub lines: Vec<Line>,
}

fn table_positions(rows: &[Vec<TableCell>]) -> Option<(usize, Vec<Vec<usize>>)> {
    // Spans can multiply the number of places we write. Keep the original
    // cells and their text if the grid is too big.
    const MAX_GRID_SLOTS: usize = 1 << 20;
    let limit = MAX_GRID_SLOTS / rows.len().max(1);
    // Each column holds the first row that can use it again.
    let mut occupied_until = Vec::new();
    let mut positions = Vec::with_capacity(rows.len());
    for (row_index, row) in rows.iter().enumerate() {
        let mut column = 0;
        let mut starts = Vec::with_capacity(row.len());
        for cell in row {
            // Find a whole free range. Even overlapping spans in malformed
            // input must leave room for every cell's contents.
            while let Some(blocked) = occupied_until
                .iter()
                .skip(column)
                .take(cell.colspan)
                .position(|&end| end > row_index)
            {
                column += blocked + 1;
            }
            let end = column + cell.colspan;
            if end > limit {
                return None;
            }
            if end > occupied_until.len() {
                occupied_until.resize(end, 0);
            }
            occupied_until[column..end].fill(row_index + cell.rowspan);
            starts.push(column);
            column = end;
        }
        positions.push(starts);
    }
    Some((occupied_until.len(), positions))
}

impl Output {
    pub fn end(&mut self, empty: bool) {
        let mut line = std::mem::take(&mut self.line);
        if empty || !line.text.text.is_empty() {
            line.set_marks(0);
            self.lines.push(line);
        }
    }

    pub fn push_lines(&mut self, text: &str, style: u8) {
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.end(true);
            }
            self.line.push_exact(line, style);
        }
    }

    /// `width` is in CSS pixels, of a page whose text is 624 wide.
    pub fn picture(&mut self, index: usize, alt: &str, width: Option<f32>) {
        self.end(false);
        let mut line = Line {
            structural: true,
            picture: true,
            ..Line::default()
        };
        let mut label = Imported {
            text: alt.split_whitespace().collect::<Vec<_>>().join(" "),
            ..Imported::default()
        };
        label.escape(['[', ']', '\\']);
        line.text.mark("![");
        line.text.append(label);
        write!(line.text.text, "]({})", super::picture_name(index)).unwrap();
        if let Some(width) = width.filter(|width| *width > 0.) {
            let part = (width / 6.24).round().clamp(1., 100.);
            line.text.text.push(' ');
            line.text.mark(&format!("{{width={part}%}}"));
        }
        self.lines.push(line);
    }

    /// End a paragraph. One that ends with a picture has no more lines.
    pub fn end_paragraph(&mut self) {
        let empty = self.lines.last().is_none_or(|line| !line.picture);
        self.end(empty);
    }

    pub fn finish(mut self) -> Vec<Line> {
        self.end(false);
        self.lines
    }

    pub fn into_import(self) -> Option<Imported> {
        let mut out = Imported::default();
        let lines = self.finish();
        for (i, line) in lines.into_iter().enumerate() {
            if i > 0 {
                out.text.push('\n');
            }
            out.append(line.text);
        }
        (!out.text.is_empty()).then_some(out)
    }

    pub(super) fn item(
        &mut self,
        mut lines: Vec<Line>,
        ordered: bool,
        start: Option<i64>,
        label: Option<&str>,
        indent: usize,
    ) -> usize {
        let marker = if ordered { "#." } else { "-" };
        if lines.first().is_none_or(|line| line.structural) {
            lines.insert(0, Line::default());
        }
        // Blank Folio lines end the item. Keep the line, and promote the
        // remaining lines by one level so they still form their own blocks.
        lines[0].prefix(marker, start, label);
        let width = marker.len() + 1;
        let mut continuation = indent + width;
        for (i, mut line) in lines.into_iter().enumerate() {
            if line.text.text.is_empty() {
                continuation = 0;
            } else {
                line.text.indent(if i == 0 { indent } else { continuation });
            }
            self.lines.push(line);
        }
        width
    }

    /// A cell holds no figure, so the pictures of a table follow it.
    pub fn table(&mut self, mut rows: Vec<Vec<TableCell>>) {
        let mut pictures = Vec::new();
        for cell in rows.iter_mut().flatten() {
            pictures.extend(cell.lines.extract_if(.., |line| line.picture));
        }
        self.table_rows(rows);
        self.lines.extend(pictures);
    }

    fn table_rows(&mut self, rows: Vec<Vec<TableCell>>) {
        if rows.is_empty() {
            return;
        }
        self.end(false);
        if self.lines.last().is_some_and(|line| line.table_row) {
            self.end(true);
        }
        let Some((width, positions)) = table_positions(&rows) else {
            for row in rows {
                self.row(row.into_iter().map(Slot::Cell));
            }
            return;
        };
        // The cells that continue below: their first column, width and last row.
        let mut open: Vec<(usize, usize, usize)> = Vec::new();
        for (index, (row, starts)) in rows.into_iter().zip(positions).enumerate() {
            let header = !row.is_empty() && row.iter().all(|cell| cell.header);
            let mut slots: Vec<_> = (0..width).map(|_| Slot::Empty(header)).collect();
            open.retain(|&(_, _, last)| last >= index);
            for &(column, width, _) in &open {
                slots[column] = Slot::Above;
                slots[column + 1..column + width].fill_with(|| Slot::Left);
            }
            for (cell, column) in row.into_iter().zip(starts) {
                slots[column + 1..column + cell.colspan].fill_with(|| Slot::Left);
                if cell.rowspan > 1 {
                    open.push((column, cell.colspan, index + cell.rowspan - 1));
                }
                slots[column] = Slot::Cell(cell);
            }
            self.row(slots);
        }
    }

    fn row(&mut self, slots: impl IntoIterator<Item = Slot>) {
        let mut line = Line {
            structural: true,
            table_row: true,
            ..Line::default()
        };
        for slot in slots {
            let (mark, lines) = match slot {
                Slot::Cell(cell) => (if cell.header { "|= " } else { "| " }, cell.lines),
                Slot::Empty(header) => (if header { "|= " } else { "| " }, Vec::new()),
                Slot::Left => ("|< ", Vec::new()),
                Slot::Above => ("|^ ", Vec::new()),
            };
            line.text.mark(mark);
            let end = lines
                .iter()
                .rposition(|line| !line.text.text.is_empty())
                .map_or(0, |last| last + 1);
            for (index, mut content) in lines.into_iter().take(end).enumerate() {
                if index > 0 {
                    line.text.mark("\\ ");
                }
                if !content.text.text.is_empty() {
                    content.text.escape(['|', '\\']);
                    line.text.append(content.text);
                    line.text.text.push(' ');
                }
            }
        }
        if !line.text.text.is_empty() {
            line.text.mark("|");
            self.lines.push(line);
        }
    }
}

/// One place of a table's grid.
enum Slot {
    Cell(TableCell),
    Empty(bool),
    Left,
    Above,
}

impl Line {
    pub(super) fn prefix(&mut self, marker: &str, start: Option<i64>, label: Option<&str>) {
        let mut body = std::mem::take(&mut self.text);
        if let Some(range) = label.and_then(|label| repeated_label(&body, label)) {
            body.text.drain(range.clone());
            body.syntax.retain_mut(|at| {
                if range.contains(at) {
                    return false;
                }
                if *at >= range.end {
                    *at -= range.len();
                }
                true
            });
        }
        if let Some(start) = start.filter(|n| *n < 1) {
            write!(self.text.text, "{start}. ").unwrap();
        } else {
            self.text.mark(marker);
            self.text.text.push(' ');
        }
        self.text.append(body);
        if let Some(start) = start.filter(|n| *n > 0) {
            if !self.text.text.ends_with(' ') {
                self.text.text.push(' ');
            }
            self.text.mark(&format!("{{start={start}}}"));
        }
        self.structural = true;
    }
}

/// Match a cached list label even when the producer styled the number or the
/// whole item. Preserve a style opener when its run continues past the label.
fn repeated_label(body: &Imported, label: &str) -> Option<std::ops::Range<usize>> {
    let mut start = 0;
    let mut opened = Vec::new();
    while body.syntax.binary_search(&start).is_ok()
        && let Some((_, mark)) = MARKS
            .into_iter()
            .find(|(_, mark)| body.text[start..].starts_with(mark))
    {
        start += mark.len();
        opened.push(mark);
    }
    let rest = body.text[start..].strip_prefix(label)?;
    let punctuation = usize::from(rest.starts_with(['.', ')']));
    if punctuation == 0 && !label.contains('.') {
        return None;
    }
    let end = start + label.len() + punctuation;
    if body.text[end..].starts_with(' ') {
        return Some(start..end + 1);
    }
    let mut closed = &body.text[end..];
    for mark in opened.into_iter().rev() {
        closed = closed.strip_prefix(mark)?;
    }
    if closed.starts_with(' ') {
        return Some(0..body.text.len() - closed.len() + 1);
    }

    None
}

pub(super) fn link_target(href: &str, base: Option<&Url>) -> Option<String> {
    let href = href.trim();
    if href.chars().any(char::is_control) {
        return None;
    }
    let url = Url::parse(href)
        .or_else(|_| {
            base.ok_or(url::ParseError::RelativeUrlWithoutBase)?
                .join(href)
        })
        .ok()?;
    if !matches!(url.scheme(), "http" | "https" | "mailto" | "tel") {
        return None;
    }
    // Keep an absolute target's spelling. Folio permits escaping punctuation
    // in the target, but a space must be percent encoded.
    let target = if Url::parse(href).is_ok() {
        href
    } else {
        url.as_str()
    };
    Some(
        target
            .replace(' ', "%20")
            .replace('\\', "%5C")
            .replace('|', "%7C")
            .replace('(', "%28")
            .replace(')', "%29")
            .replace('"', "%22"),
    )
}
