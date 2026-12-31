//! `{align=center title="By month"}`: the words between braces, which documents and slides
//! write in the same way.

use crate::{Document, Kind};
use std::{borrow::Cow, ops::Range};

/// One word of a group. Its places are in the text that was read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Word<'a> {
    pub name: &'a str,
    /// What stands after the `=`, without quotes. `None` for a word alone.
    pub value: Option<Cow<'a, str>>,
    pub span: Range<usize>,
}

/// The words between two braces, which are not in `text`. `None` if it is not only words.
pub fn read_words(text: &str) -> Option<Vec<Word<'_>>> {
    let mut words = Vec::new();
    let mut at = text.len() - text.trim_start().len();
    while at < text.len() {
        let rest = &text[at..];
        let end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        let (name, after) = rest.split_at(end);
        if name.is_empty() || name.contains(['"', '{', '}', '\\']) {
            return None;
        }
        let (value, after) = match after.strip_prefix('=') {
            Some(text) => {
                let (value, after) = read_value(text)?;
                (Some(value), after)
            }
            None => (None, after),
        };
        if !after.is_empty() && !after.starts_with(char::is_whitespace) {
            return None;
        }
        let end = text.len() - after.len();
        words.push(Word {
            name,
            value,
            span: at..end,
        });
        at = text.len() - after.trim_start().len();
    }
    Some(words)
}

fn read_value(text: &str) -> Option<(Cow<'_, str>, &str)> {
    let Some(quoted) = text.strip_prefix('"') else {
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        let (value, after) = text.split_at(end);
        let is_plain = !value.is_empty() && !value.contains(['"', '{', '}', '\\']);
        return is_plain.then_some((value.into(), after));
    };
    let mut value = String::new();
    let mut chars = quoted.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' if value.len() == index => {
                return Some((quoted[..index].into(), &quoted[index + 1..]));
            }
            '"' => return Some((value.into(), &quoted[index + 1..])),
            '\\' => value.push(chars.next()?.1),
            c => value.push(c),
        }
    }
    None
}

/// `name=value`, with quotes only if the value needs them.
pub fn write_word(name: &str, value: &str) -> String {
    let is_plain = |c: char| !c.is_whitespace() && !"{}\"\\".contains(c);
    if !value.is_empty() && !value.starts_with('=') && value.chars().all(is_plain) {
        return format!("{name}={value}");
    }
    let value = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{name}=\"{value}\"")
}

impl Document {
    /// The words of groups that say nothing where they stand, and why.
    pub fn unknown_words(&self) -> Vec<(Range<usize>, String)> {
        let mut found = Vec::new();
        for group in self.nodes().filter(|node| node.kind() == Kind::Attributes) {
            let start = group.span().start;
            let inside = group.text().find('{').map_or(0, |open| open + 1);
            let words = read_words(&group.text()[inside..group.text().len() - 1]);
            let words = words.unwrap_or_default();
            for (index, word) in words.iter().enumerate() {
                let span = start + inside + word.span.start..start + inside + word.span.end;
                let is_unknown = |node: crate::Node<'_>| {
                    node.kind() == Kind::Unknown && node.span().start == span.start
                };
                if group.children().any(is_unknown) {
                    let is_twice = words[index + 1..].iter().any(|later| {
                        later.name == word.name
                            || word.name.starts_with('#') && later.name.starts_with('#')
                    });
                    let text = &self.source()[span.clone()];
                    let why = match is_twice {
                        true => "it is there twice, and the last one counts".into(),
                        false => match expected(word.name) {
                            Some(expected) => format!("write {expected}"),
                            None => "it is not known here".into(),
                        },
                    };
                    found.push((span, format!("`{text}` does nothing: {why}")));
                }
            }
        }
        for kind in [Kind::Header, Kind::Footer] {
            let mut seen = Vec::new();
            for node in self.blocks().filter(|node| node.kind() == kind) {
                let pages = node.running_pages();
                if seen.contains(&pages) {
                    let line = node.text().lines().next().unwrap_or_default().trim_end();
                    let start = node.span().start;
                    let why = "the document has another one above for the same pages";
                    let span = start..start + line.len();
                    found.push((span, format!("`{line}` does nothing: {why}")));
                }
                seen.push(pages);
            }
        }
        let lines = self.nodes().filter(|node| node.kind() == Kind::Paragraph);
        for line in lines.filter(|line| line.text().trim_start().starts_with("[text] {")) {
            let text = line.text().trim();
            let start = line.span().end - line.text().trim_start().len();
            let why = "a box in the text is `::: box {…}`, its lines and `:::`, and `[text]` \
                       needs a place, such as `at=2,1`";
            found.push((
                start..start + text.len(),
                format!("`{text}` is shown as text: {why}"),
            ));
        }
        for text in self.nodes().filter(|node| node.kind() == Kind::Text) {
            let start = text.span().start;
            if text.text().starts_with("[page break] {") {
                let why = "pages with another paper, margins or orientation are another document";
                let found_text = format!("`{}` is shown as text: {why}", text.text());
                found.push((text.span(), found_text));
                continue;
            }
            found.extend(misplaced(text.text()).map(|span| {
                let group = &text.text()[span.clone()];
                let why = "it goes after the words, at the end of the cell or of the line";
                let span = start + span.start..start + span.end;
                (span, format!("`{group}` is shown as text: {why}"))
            }));
        }
        found.sort_by_key(|(span, _)| span.start);
        found
    }
}

/// The groups in a text that say how something looks, and are in no place where they can.
fn misplaced(text: &str) -> impl Iterator<Item = Range<usize>> {
    text.match_indices('{').filter_map(|(start, _)| {
        if text[..start].ends_with(['{', '\\']) {
            return None;
        }
        let end = start + text[start..].find('}')?;
        let words = read_words(&text[start + 1..end])?;
        let is_look = |word: &Word| word.value.is_some() && expected(word.name).is_some();
        (!words.is_empty() && words.iter().all(is_look)).then_some(start..end + 1)
    })
}

/// What a word that is known can be, and where.
fn expected(name: &str) -> Option<&'static str> {
    Some(match name {
        "align" => "`align=left`, `align=center` or `align=right`, or `align=justify` in a line",
        "color" => "a colour such as `red`, `#1f4e79` or `accent`",
        "fill" => "a colour such as `#eef3f8` or `accent-20`",
        "border" | "top" | "right" | "bottom" | "left" => {
            "a line such as `thin` or `\"2 dashed accent\"`, of a line of text, a cell or a row"
        }
        "bold" => {
            "`bold=no`, of a heading, a header cell or its row; bold words are written `**so**`"
        }
        "caps" => "`caps=small`, of a line or of `[some words]`",
        "language" => {
            "a language such as `es-ES`, or `none` for words whose spelling is not checked, of a line or of `[some words]`"
        }
        "above" | "below" => {
            "points from 0 to 200, with at most one decimal, such as `above=12` or `above=9.5`, of a line"
        }
        "line-spacing" => {
            "a number from 0.5 to 5, with at most two decimals, such as `line-spacing=1.15`, of a line"
        }
        "indent" => {
            "centimetres with at most two decimals such as `indent=1.27`, or `indent=1.5,2` from both sides, of a line"
        }
        "first-line" => {
            "centimetres with at most two decimals such as `first-line=1.27`, of a line"
        }
        "tabs" => "places in centimetres such as `tabs=\"8 center, 16 right dots\"`, of a line",
        "lines" => {
            "`lines=all`, `lines=rows` or `lines=none`, or with a line such as `lines=\"all thin grey\"`, in the first cell of a table"
        }
        "padding" => {
            "points with at most one decimal such as `padding=2,5`, in the first cell of a table or of a `::: box`"
        }
        "corner" => "points such as `corner=10`, of a `::: box`, a `[text]` or a picture",
        "height" => "centimetres such as `height=1.2`, after the last `|` of a row",
        "vertical" => "`vertical=top`, `vertical=middle` or `vertical=bottom`, of a cell or a row",
        "levels" => "`levels=1`, `levels=2` or `levels=3`, of `[contents]`",
        "only" => "`only=documents`, of `[contents]`",
        "pages" => "`pages=first` or `pages=even`, of a `[header]` or a `[footer]`",
        "at" => {
            "centimetres from the left and from above such as `at=2,1.5`, of a `[text]`, a `[line]` or a picture"
        }
        "box" => "centimetres such as `box=6x2.5`, of a `[text]` or a picture",
        "to" => "centimetres such as `to=16,1.5`, of a `[line]` with `at`",
        "wrap" => "`wrap=around`, of a `[text]` or a picture",
        "layer" => "a whole number such as `layer=-1`, of a `[text]`, a `[line]` or a picture",
        "size" => {
            "points from 6 to 72, with at most one decimal, such as `size=14`, of a line, of `[some words]` or of a table in its first cell"
        }
        "font" => {
            "a name such as `Georgia` or `\"Times New Roman\"`, of a line, of `[some words]` or of a table in its first cell"
        }
        "width" => "a part of the page such as `width=40%`, of a picture or a column",
        "crop" => {
            "what is cut from a picture above, right, below and left, such as `crop=10,0,5.5,0`"
        }
        "from" => "it in the first cell of a table",
        "start" => "a whole number from 1, of a line with a clause number",
        name if name.starts_with('#') => "a name only for a whole line or a picture",
        _ => return None,
    })
}
