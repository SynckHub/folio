use folio_format::Kind as Block;

use std::sync::Arc;

use crate::{Attributes, Deck, Kind, Part, Problem, Slide, Thing, deck::Was, identity::Ids};

/// How many things can hold one another. What goes deeper stands beside the last of them.
pub(crate) const DEEPEST: usize = 64;

/// What a line of a slide is.
enum Line {
    Blank,
    Head(Kind, Attributes),
    Row,
    Text,
}

/// The line without its ending and the spaces around it. Other characters that look like
/// spaces are text.
fn bare(line: &str) -> &str {
    line.trim_matches([' ', '\t', '\r', '\n'])
}

pub(crate) fn is_blank(line: &str) -> bool {
    bare(line).is_empty()
}

fn read(line: &str) -> Line {
    let text = bare(line);
    if text.is_empty() {
        Line::Blank
    } else if text.starts_with('|') {
        Line::Row
    } else if let Some((kind, attributes)) = head(text) {
        Line::Head(kind, attributes)
    } else {
        Line::Text
    }
}

pub(crate) fn head(text: &str) -> Option<(Kind, Attributes)> {
    if !text.starts_with('[') && !text.starts_with("![") {
        return None;
    }
    let (head, attributes) = Attributes::split(text)?;
    if text.starts_with('!') {
        // Folio Text says what a picture is. Here it only has to be one line of it.
        let is_picture = head.contains("](") && head.ends_with(')') && !head.contains("]()");
        return is_picture.then(|| (Kind::Picture(head.into()), attributes));
    }
    // `[text]{bold}` is a piece of a line.
    if !attributes.is_empty() && !text[head.len()..].starts_with(char::is_whitespace) {
        return None;
    }
    Some((
        kind(head.strip_prefix('[')?.strip_suffix(']')?)?,
        attributes,
    ))
}

/// The kind that a head has between its brackets.
fn kind(inner: &str) -> Option<Kind> {
    match inner.strip_prefix("window ") {
        Some(name) if !name.trim().is_empty() => return Some(Kind::Window(name.trim().into())),
        _ => {}
    }
    match inner.strip_prefix("series ") {
        Some(from) if !from.trim().is_empty() => Some(Kind::Series(from.trim().into())),
        _ => Kind::named(inner),
    }
}

/// Whether the line would be read as something else than text.
pub(crate) fn is_not_text(line: &str) -> bool {
    !matches!(read(line), Line::Text)
}

pub(crate) fn is_row(line: &str) -> bool {
    matches!(read(line), Line::Row)
}

/// The spaces at the start of a line, and to which column they go.
pub(crate) fn indent_of(line: &str) -> (&str, usize) {
    let end = line.find(|c| c != ' ' && c != '\t').unwrap_or(line.len());
    (&line[..end], column(&line[..end]))
}

fn column(spaces: &str) -> usize {
    spaces.chars().fold(0, |column, c| match c {
        '\t' => (column / 4 + 1) * 4,
        _ => column + 1,
    })
}

/// The line without its ending and without the spaces up to a column.
fn dedent(line: &str, to: usize) -> String {
    let line = line.trim_end_matches('\n');
    let line = line.strip_suffix('\r').unwrap_or(line);
    let (spaces, column) = indent_of(line);
    let text = &line[spaces.len()..];
    match text.is_empty() {
        true => String::new(),
        false => " ".repeat(column.saturating_sub(to)) + text,
    }
}

/// The spaces before a row mean nothing.
fn row(line: &str) -> String {
    dedent(line, usize::MAX)
}

impl Deck {
    pub fn parse(text: &str) -> Self {
        let ids = Ids::default();
        let mut parts = Vec::new();
        let mut plain = String::new();
        // The section that is open: its first line, its number and what follows.
        let mut open: Option<(usize, Vec<&str>)> = None;
        let flush = |plain: &mut String, parts: &mut Vec<Part>| {
            if !plain.is_empty() {
                parts.push(Part::Text(0, std::mem::take(plain)));
            }
        };
        for (index, line) in text.split_inclusive('\n').enumerate() {
            let starts = line.starts_with(":::");
            let ends = starts && line.trim() == ":::";
            if starts && !ends {
                if let Some((first, lines)) = open.take() {
                    parts.push(broken(first, &lines, &ids));
                }
                flush(&mut plain, &mut parts);
                open = Some((index + 1, vec![line]));
            } else if let Some((_, lines)) = &mut open {
                lines.push(line);
                if ends {
                    let (first, lines) = open.take().unwrap();
                    parts.push(section(first, &lines, &ids));
                }
            } else {
                plain.push_str(line);
            }
        }
        if let Some((first, lines)) = open {
            parts.push(broken(first, &lines, &ids));
        }
        flush(&mut plain, &mut parts);
        let mut deck = Self { parts, ids };
        deck.name_parts();
        deck
    }
}

/// Reads one thing that starts on the first of these lines, which have no endings, and says how
/// many are its own. `None` if there is none.
pub fn read_thing(lines: &[&str], line: usize) -> Option<(Thing, usize)> {
    if !matches!(read(lines.first()?), Line::Head(..)) {
        return None;
    }
    let lines: Vec<String> = lines.iter().map(|line| format!("{line}\n")).collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut parser = Parser {
        lines: &lines,
        first: line,
        at: 0,
        end: lines.len(),
        depth: 0,
        ids: &Ids::default(),
    };
    let min = indent_of(lines[0]).1;
    let thing = parser.thing(String::new(), min, None);
    Some((thing, parser.at))
}

fn broken(line: usize, lines: &[&str], ids: &Ids) -> Part {
    Part::Broken(
        ids.next(),
        lines.concat(),
        Problem::new(line, "it has no end: write a line with only `:::`"),
    )
}

fn section(first: usize, lines: &[&str], ids: &Ids) -> Part {
    let (kind, attributes) = match Attributes::split(lines[0]) {
        Some((head, attributes)) => (head.trim_start_matches(':').trim(), attributes),
        None => ("", Attributes::default()),
    };
    if kind.is_empty() || kind.contains('{') {
        let message = "the words between `{` and `}` cannot be read";
        return Part::Broken(ids.next(), lines.concat(), Problem::new(first, message));
    }
    match kind {
        "look" => Part::Look(ids.next(), attributes, lines.concat()),
        "slide" => Part::Slide(Arc::new(slide(first, attributes, lines, ids))),
        _ => {
            let message = format!("`{kind}` is not known here: write `slide` or `look`");
            Part::Broken(ids.next(), lines.concat(), Problem::new(first, message))
        }
    }
}

fn slide(first: usize, attributes: Attributes, lines: &[&str], ids: &Ids) -> Slide {
    let mut parser = Parser {
        lines,
        first,
        at: 1,
        end: lines.len() - 1,
        depth: 0,
        ids,
    };
    let mut root = Thing::new(Kind::Slide);
    root.id = ids.next();
    root.attributes = attributes.clone();
    root.things = parser.things(0, true);
    root.was = Some(Was {
        kind: Kind::Slide,
        attributes: attributes.clone(),
        lines: Vec::new(),
        things: root.things.iter().map(|thing| thing.id).collect(),
        is_bare: false,
        line: first,
        indent: String::new(),
        before: String::new(),
        raw: Vec::new(),
    });
    Slide {
        root,
        head: lines[0].into(),
        was: attributes,
        tail: lines[parser.at..].concat(),
        newline: match lines[0].ends_with("\r\n") {
            true => "\r\n",
            false => "\n",
        },
        ids: ids.clone(),
    }
}

struct Parser<'a> {
    lines: &'a [&'a str],
    /// The number of the first of them in the file.
    first: usize,
    at: usize,
    end: usize,
    /// How many things hold the one that is read.
    depth: usize,
    ids: &'a Ids,
}

impl Parser<'_> {
    /// The things whose lines go at least to this column. Blank lines after the
    /// last are left.
    fn things(&mut self, min: usize, is_root: bool) -> Vec<Thing> {
        let mut things: Vec<Thing> = Vec::new();
        loop {
            let start = self.at;
            while self.at < self.end && is_blank(self.lines[self.at]) {
                self.at += 1;
            }
            if self.at == self.end || indent_of(self.lines[self.at]).1 < min {
                self.at = start;
                return things;
            }
            let before = self.lines[start..self.at].concat();
            let titles = match &things[..] {
                [] if is_root => Some(Kind::Title),
                [title] if is_root && before.is_empty() && is_bare_title(title) => {
                    Some(Kind::Subtitle)
                }
                _ => None,
            };
            things.push(self.thing(before, min, titles));
        }
    }

    fn thing(&mut self, before: String, min: usize, title: Option<Kind>) -> Thing {
        let id = self.ids.next();
        let start = self.at;
        let (indent, column) = indent_of(self.lines[start]);
        let line = self.lines[start];
        let mut thing = Thing::new(Kind::Text);
        thing.id = id;
        let mut is_bare = true;
        let mut own = start..start;
        match read(line) {
            Line::Head(kind, attributes) => {
                is_bare = false;
                self.at += 1;
                thing.kind = kind;
                thing.attributes = attributes;
                if thing.kind.is_text() {
                    thing.lines = self.text_below(column);
                } else if thing.kind == Kind::Table {
                    thing.lines = self.rows_below(column);
                }
                own.end = self.at;
                if !thing.kind.is_text() && self.depth < DEEPEST {
                    self.depth += 1;
                    thing.things = self.things(column + 1, false);
                    self.depth -= 1;
                }
            }
            Line::Row => {
                thing.kind = Kind::Table;
                while self.at < self.end && is_row(self.lines[self.at]) {
                    if indent_of(self.lines[self.at]).1 < min {
                        break;
                    }
                    thing.lines.push(row(self.lines[self.at]));
                    self.at += 1;
                }
                own.end = self.at;
            }
            _ => {
                let text = dedent(line, column);
                let marker = match title {
                    Some(Kind::Title) => "# ",
                    _ => "## ",
                };
                match (title, text.strip_prefix(marker)) {
                    (Some(kind), Some(title)) => {
                        thing.kind = kind;
                        thing.lines.push(title.into());
                        self.at += 1;
                    }
                    _ => self.bare_text(&mut thing.lines, min, column),
                }
                own.end = self.at;
            }
        }
        thing.was = Some(Was {
            kind: thing.kind.clone(),
            attributes: thing.attributes.clone(),
            lines: thing.lines.clone(),
            things: thing.things.iter().map(|thing| thing.id).collect(),
            is_bare,
            line: self.first + start,
            indent: indent.into(),
            before,
            raw: self.lines[own]
                .iter()
                .map(|line| line.to_string())
                .collect(),
        });
        thing
    }

    fn bare_text(&mut self, lines: &mut Vec<String>, min: usize, column: usize) {
        while self.at < self.end
            && matches!(read(self.lines[self.at]), Line::Text)
            && indent_of(self.lines[self.at]).1 >= min
        {
            lines.push(dedent(self.lines[self.at], column));
            self.at += 1;
        }
    }

    /// All lines that go further than the head. The blank ones after the last
    /// belong to what follows.
    fn text_below(&mut self, head: usize) -> Vec<String> {
        let mut end = self.at;
        let mut column = None;
        for at in self.at..self.end {
            if is_blank(self.lines[at]) {
                continue;
            }
            let own = indent_of(self.lines[at]).1;
            if own <= head {
                break;
            }
            column.get_or_insert(own);
            end = at + 1;
        }
        let lines = &self.lines[self.at..end];
        self.at = end;
        let column = column.unwrap_or_default();
        lines.iter().map(|line| dedent(line, column)).collect()
    }

    fn rows_below(&mut self, head: usize) -> Vec<String> {
        let mut rows = Vec::new();
        while self.at < self.end && is_row(self.lines[self.at]) {
            let column = indent_of(self.lines[self.at]).1;
            if column <= head {
                break;
            }
            rows.push(row(self.lines[self.at]));
            self.at += 1;
        }
        rows
    }
}

fn is_bare_title(thing: &Thing) -> bool {
    thing.kind == Kind::Title && thing.was.as_ref().is_some_and(|was| was.is_bare)
}

/// Why a line of text is perhaps not what somebody meant. `holds` says that the next line has
/// more spaces before it, as below a head.
pub(crate) fn why_only_text(line: &str, holds: bool) -> Option<String> {
    let line = bare(line);
    let end = line.starts_with('[').then(|| line.find(']')).flatten();
    let (head, after) = line.split_at(end.map_or(0, |end| end + 1));
    let group = Attributes::parse(after.trim_start());
    // A blank to fill in can stand alone on a line, and any line can say how its text looks.
    let is_look = |name: &str| {
        name.starts_with('#') || ["align", "color", "font", "size", "start"].contains(&name)
    };
    let has_place = |name: &str| ["at", "box", "width", "height"].contains(&name);
    let mut names = group.iter().flat_map(Attributes::iter);
    let is_like_head = holds || names.any(|(name, _)| !is_look(name));
    if !head.is_empty() && (after.is_empty() || after.trim_start().starts_with('{')) {
        let inner = &head[1..head.len() - 1];
        let small = inner.to_lowercase();
        let (word, rest) = small.split_once(' ').unwrap_or((&small, ""));
        let is_kind = kind(&small).is_some();
        let is_apart = after.starts_with([' ', '\t']);
        if !after.is_empty() && group.is_none() {
            let is_word = rest.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase());
            return (is_kind || is_word && is_apart).then(|| {
                format!(
                    "what follows `{head}` cannot be read, so the line is shown as text: write words such as `at=2,1` between `{{` and `}}`"
                )
            });
        }
        if ["image", "picture", "photo"].contains(&word) && rest.contains(['.', '/']) {
            return Some(format!(
                "`{head}` is shown as text: a picture is written `![what it shows](assets/photo.jpg)`"
            ));
        }
        if word == "chart" {
            return Some(format!(
                "`{head}` is shown as text: a part of a sheet is written with its name, `[window Payments by month]`"
            ));
        }
        if is_kind && is_like_head {
            return Some(match (small == inner, after.is_empty() || is_apart) {
                (false, _) => format!(
                    "`{head}` is shown as text: a kind has small letters, `{}`",
                    head.to_lowercase()
                ),
                (_, false) => format!(
                    "`{head}` is shown as text: write a space between it and what follows, `{head} {{`"
                ),
                _ => format!(
                    "`{head}` stands inside a text, so it is shown as text: give it the spaces of the head above, or fewer"
                ),
            });
        }
        if is_like_head && (after.is_empty() || is_apart) {
            return Some(format!(
                "`{head}` is not known here, so it is shown as text: write `\\{head}` if that is right"
            ));
        }
    }
    let group = line
        .rfind(" {")
        .and_then(|at| Attributes::parse(&line[at + 1..]))?;
    group.iter().any(|(name, _)| has_place(name)).then(|| {
        "a text has its place in a head: write `[text] {…}`, and the text below it with two spaces more".into()
    })
}

/// Why something in a text is not on the slide, with the index of its line. A text has no
/// tables, no pictures and no pages.
pub(crate) fn not_shown(lines: &[String]) -> Vec<(usize, &'static str)> {
    if !lines.iter().any(|line| line.contains(['|', '['])) {
        return Vec::new();
    }
    let document = folio_format::parse(&lines.join("\n"));
    let message = |kind| match kind {
        Block::Table => Some(
            "a table inside a text is not shown: write it below the text, after a blank line and with the spaces of the head",
        ),
        Block::Figure => Some(
            "a picture inside a text is not shown: write it below the text, with the spaces of the head",
        ),
        Block::Contents => Some("a slide has no table of contents, so nobody sees this"),
        Block::PageBreak => {
            Some("a slide has no page breaks, so nobody sees this: start another slide")
        }
        _ => None,
    };
    let found = document.blocks().filter_map(|node| {
        let before = &document.source()[..node.span().start];
        Some((before.matches('\n').count(), message(node.kind())?))
    });
    found.collect()
}
