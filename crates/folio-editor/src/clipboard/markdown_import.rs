//! Markdown pasted from another app becomes Folio Text.
//!
//! Markdown recognition lives only on the foreign clipboard path. The Folio
//! parser never reads Markdown spellings from its own files.

use std::collections::HashMap;

use markdown::mdast::{AlignKind, Node};
use markdown::{Constructs, ParseOptions};

use super::Imported;

pub(super) fn import(text: &str) -> Option<Imported> {
    let options = ParseOptions {
        constructs: Constructs {
            frontmatter: true,
            ..Constructs::gfm()
        },
        ..ParseOptions::gfm()
    };
    // markdown 1.0.0 panics on some input (for example a definition, then
    // `===`, a table row and `===`); such text pastes literally.
    // The options are dropped with the failed parse, so no state outlives it.
    let parse = std::panic::AssertUnwindSafe(|| markdown::to_mdast(text, &options));
    let root = std::panic::catch_unwind(parse).ok()?.ok()?;
    if !is_markdown(&root, text) {
        return None;
    }
    let mut writer = Writer {
        source: text,
        text: String::with_capacity(text.len()),
        syntax: Vec::new(),
        prefix: Vec::new(),
        line_start: false,
        definitions: HashMap::new(),
        notes: HashMap::new(),
        in_note: false,
    };
    collect_definitions(&root, &mut writer.definitions, &mut writer.notes);
    writer.blocks(root.children().map_or(&[][..], Vec::as_slice), true);
    if text.ends_with('\n') && !writer.text.ends_with('\n') {
        writer.text.push('\n');
    }
    Some(Imported {
        text: writer.text,
        syntax: writer.syntax,
        ..Imported::default()
    })
}

/// Markdown structure that plain text rarely has by accident. A lone
/// `*word*`, an indented line or a bare address is not enough.
fn is_markdown(node: &Node, source: &str) -> bool {
    let first = || {
        node.position()
            .and_then(|position| source.as_bytes().get(position.start.offset).copied())
    };
    match node {
        Node::Heading(_)
        | Node::List(_)
        | Node::Blockquote(_)
        | Node::Table(_)
        | Node::ThematicBreak(_)
        | Node::Yaml(_)
        | Node::Toml(_)
        | Node::Strong(_)
        | Node::Delete(_)
        | Node::InlineCode(_)
        | Node::Image(_)
        | Node::LinkReference(_)
        | Node::ImageReference(_)
        | Node::Definition(_)
        | Node::FootnoteDefinition(_) => true,
        // An indented code block has no fence.
        Node::Code(_) => node.position().is_some_and(|position| {
            source[position.start.offset..]
                .trim_start_matches([' ', '\t'])
                .starts_with(['`', '~'])
        }),
        // `[text](url)` and `<url>`; a literal address is a link in Folio too.
        Node::Link(_) => matches!(first(), Some(b'[' | b'<')),
        _ => node
            .children()
            .is_some_and(|nodes| nodes.iter().any(|node| is_markdown(node, source))),
    }
}

fn collect_definitions(
    node: &Node,
    definitions: &mut HashMap<String, (String, Option<String>)>,
    notes: &mut HashMap<String, Vec<Node>>,
) {
    if let Node::FootnoteDefinition(note) = node {
        notes
            .entry(note.identifier.clone())
            .or_insert_with(|| note.children.clone());
    }
    if let Node::Definition(definition) = node {
        definitions
            .entry(definition.identifier.clone())
            .or_insert_with(|| (definition.url.clone(), definition.title.clone()));
    }
    for child in node.children().into_iter().flatten() {
        collect_definitions(child, definitions, notes);
    }
}

/// Whether link text is the address itself, so the link can be written as
/// a bare address that Folio recognizes.
fn address(text: &str, url: &str) -> bool {
    let bare = url.strip_prefix("mailto:").unwrap_or(url);
    text == bare
        && (bare.starts_with("https://")
            || bare.starts_with("http://")
            || url.starts_with("mailto:"))
}

#[derive(Clone)]
enum Prefix {
    Indent(usize),
    Quote,
}

struct Writer<'a> {
    source: &'a str,
    text: String,
    syntax: Vec<usize>,
    prefix: Vec<Prefix>,
    /// A line ending was written and the container prefix is still due.
    line_start: bool,
    definitions: HashMap<String, (String, Option<String>)>,
    notes: HashMap<String, Vec<Node>>,
    /// A footnote is one line, wherever Markdown has it.
    in_note: bool,
}

impl Writer<'_> {
    fn begin(&mut self) {
        if !self.line_start {
            return;
        }
        self.line_start = false;
        for piece in self.prefix.clone() {
            match piece {
                Prefix::Indent(width) => self.text.extend(std::iter::repeat_n(' ', width)),
                Prefix::Quote => self.syntax("> "),
            }
        }
    }

    fn newline(&mut self) {
        self.text.push('\n');
        self.line_start = true;
    }

    fn syntax(&mut self, text: &str) {
        self.begin();
        self.syntax.push(self.text.len());
        self.text.push_str(text);
    }

    /// Closing delimiters are syntax but never escaped, so they need no mark.
    fn close(&mut self, text: &str) {
        self.begin();
        self.text.push_str(text);
    }

    fn literal(&mut self, text: &str) {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                if self.in_note {
                    self.text.push(' ');
                } else {
                    self.newline();
                }
            }
            if !line.is_empty() {
                self.begin();
                self.text.push_str(line);
            }
        }
    }

    /// The blank lines that separated two blocks in the Markdown. A list's
    /// own span can include a trailing blank line, so count from the end of
    /// its last content.
    fn gap(&mut self, previous: &Node, next: &Node) {
        let (Some(from), Some(to)) = (content_end(previous), next.position()) else {
            return;
        };
        let Some(between) = self.source.get(from..to.start.offset) else {
            return;
        };
        let lines: Vec<_> = between.split('\n').collect();
        let blank = lines[1..lines.len().saturating_sub(1).max(1)]
            .iter()
            .filter(|line| line.trim_matches([' ', '\t', '\r']).is_empty())
            .count();
        for _ in 0..blank {
            self.newline();
        }
    }

    fn blocks(&mut self, nodes: &[Node], gaps: bool) {
        let mut previous: Option<&Node> = None;
        for node in nodes {
            if matches!(
                node,
                Node::Definition(_) | Node::FootnoteDefinition(_) | Node::Yaml(_) | Node::Toml(_)
            ) {
                continue;
            }
            if let Some(previous) = previous {
                self.newline();
                if gaps {
                    self.gap(previous, node);
                }
            }
            self.block(node);
            previous = Some(node);
        }
    }

    fn block(&mut self, node: &Node) {
        match node {
            Node::Heading(heading) => {
                self.syntax(&"#".repeat(usize::from(heading.depth)));
                self.close(" ");
                self.inlines(&heading.children);
            }
            Node::Paragraph(paragraph) => self.inlines(&paragraph.children),
            Node::ThematicBreak(_) => self.syntax("[line]"),
            Node::Blockquote(quote) => {
                // Folio quotes have one level and hold lines of text.
                let nested = self
                    .prefix
                    .iter()
                    .any(|piece| matches!(piece, Prefix::Quote));
                if !nested {
                    // The first line takes its marker now; later lines take
                    // it from the prefix.
                    self.syntax("> ");
                    self.prefix.push(Prefix::Quote);
                }
                self.blocks(&quote.children, false);
                if !nested {
                    self.prefix.pop();
                }
            }
            Node::List(list) => self.list(list),
            Node::Code(code) => self.code(code),
            Node::Table(table) => self.table(table),
            Node::Html(html) => self.literal(&html.value),
            Node::Definition(_) | Node::FootnoteDefinition(_) | Node::Yaml(_) | Node::Toml(_) => {}
            other => self.inlines(std::slice::from_ref(other)),
        }
    }

    fn list(&mut self, list: &markdown::mdast::List) {
        let mut previous: Option<&Node> = None;
        for (index, item) in list.children.iter().enumerate() {
            let Node::ListItem(item_node) = item else {
                continue;
            };
            if let Some(previous) = previous {
                self.newline();
                self.gap(previous, item);
            }
            previous = Some(item);
            let marker = if list.ordered { "#." } else { "-" };
            self.syntax(marker);
            self.close(" ");
            // The lead line's own line breaks continue inside the item.
            self.prefix.push(Prefix::Indent(marker.len() + 1));
            let lead_start = self.text.len();
            if let Some(checked) = item_node.checked {
                self.text.push_str(if checked { "[x] " } else { "[ ] " });
            }
            let (lead, rest) = match item_node.children.split_first() {
                Some((Node::Paragraph(paragraph), rest)) => (Some(paragraph), rest),
                _ => (None, item_node.children.as_slice()),
            };
            if let Some(paragraph) = lead {
                self.inlines(&paragraph.children);
            }
            // Markdown numbers each list from its own start; Folio counts
            // across the document unless told where to start.
            if list.ordered
                && index == 0
                && let Some(start) = list.start.filter(|&start| start > 0)
            {
                let end = self.text[lead_start..]
                    .find('\n')
                    .map_or(self.text.len(), |at| lead_start + at);
                self.insert(end, &format!(" {{start={start}}}"), 1);
            }
            for child in rest {
                self.newline();
                self.block(child);
            }
            self.prefix.pop();
        }
    }

    /// Insert syntax inside text already written. `mark` is the offset of
    /// the escapable opener within the inserted text.
    fn insert(&mut self, at: usize, text: &str, mark: usize) {
        self.text.insert_str(at, text);
        for offset in &mut self.syntax {
            if *offset >= at {
                *offset += text.len();
            }
        }
        let position = self.syntax.partition_point(|&offset| offset < at);
        self.syntax.insert(position, at + mark);
    }

    fn code(&mut self, code: &markdown::mdast::Code) {
        let longest = code
            .value
            .lines()
            .map(|line| line.trim_start().bytes().take_while(|&b| b == b'`').count())
            .max()
            .unwrap_or(0);
        let fence = "`".repeat(longest.max(2) + 1);
        self.syntax(&fence);
        if let Some(lang) = &code.lang {
            self.text.push_str(lang);
        }
        self.newline();
        if !code.value.is_empty() {
            self.literal(&code.value);
            self.newline();
        }
        self.close(&fence);
    }

    fn table(&mut self, table: &markdown::mdast::Table) {
        for (row_index, row) in table.children.iter().enumerate() {
            if row_index > 0 {
                self.newline();
            }
            for (column, cell) in row.children().into_iter().flatten().enumerate() {
                if row_index == 0 {
                    self.syntax("|=");
                } else {
                    self.syntax("|");
                }
                self.close(" ");
                let start = self.text.len();
                self.inlines(cell.children().map_or(&[][..], Vec::as_slice));
                // A body cell that starts with `=` would read as a header cell.
                if row_index > 0 && self.text[start..].starts_with('=') {
                    self.insert(start, "\\", 0);
                }
                if row_index == 0 {
                    match table.align.get(column) {
                        Some(AlignKind::Center) => self.syntax(" {align=center}"),
                        Some(AlignKind::Right) => self.syntax(" {align=right}"),
                        _ => {}
                    }
                    // The attribute group's opener is its brace, after the space.
                    if let Some(last) = self.syntax.last_mut()
                        && self.text[*last..].starts_with(" {")
                    {
                        *last += 1;
                    }
                }
                self.close(" ");
            }
            self.syntax("|");
        }
    }

    fn inlines(&mut self, nodes: &[Node]) {
        for node in nodes {
            self.inline(node);
        }
    }

    fn inline(&mut self, node: &Node) {
        match node {
            Node::Text(text) => self.literal(&text.value),
            Node::Emphasis(emphasis) => self.wrap("*", &emphasis.children),
            Node::Strong(strong) => self.wrap("**", &strong.children),
            Node::Delete(delete) => self.wrap("~~", &delete.children),
            Node::InlineCode(code) if !code.value.contains('`') && !code.value.is_empty() => {
                self.syntax("`");
                self.text.push_str(&code.value);
                self.close("`");
            }
            Node::InlineCode(code) => self.literal(&code.value),
            Node::Break(_) if self.in_note => self.text.push_str(" \\ "),
            Node::Break(_) => self.newline(),
            Node::Html(html) => self.literal(&html.value),
            Node::Link(link) => self.link(&link.children, &link.url, link.title.as_deref()),
            Node::LinkReference(reference) => {
                match self.definitions.get(&reference.identifier).cloned() {
                    Some((url, title)) => self.link(&reference.children, &url, title.as_deref()),
                    None => self.inlines(&reference.children),
                }
            }
            Node::Image(image) => self.picture(&image.alt, &image.url, image.title.as_deref()),
            Node::ImageReference(reference) => {
                match self.definitions.get(&reference.identifier).cloned() {
                    Some((url, title)) => self.picture(&reference.alt, &url, title.as_deref()),
                    None => self.literal(&reference.alt),
                }
            }
            Node::FootnoteReference(reference) => {
                if let Some(note) = self.notes.get(&reference.identifier).cloned()
                    && !self.in_note
                {
                    self.note(&note);
                }
            }
            other => {
                if let Some(children) = other.children() {
                    self.inlines(children);
                }
            }
        }
    }

    fn wrap(&mut self, delimiter: &str, children: &[Node]) {
        self.syntax(delimiter);
        self.inlines(children);
        self.close(delimiter);
    }

    fn link(&mut self, children: &[Node], url: &str, title: Option<&str>) {
        if title.is_none()
            && let [Node::Text(text)] = children
            && address(&text.value, url)
        {
            self.literal(&text.value);
            return;
        }
        if children.is_empty() {
            self.literal(url);
            return;
        }
        self.syntax("[");
        let start = self.text.len();
        self.inlines(children);
        self.escape_brackets(start);
        self.close("](");
        self.text.push_str(&target(url));
        if let Some(title) = title {
            self.text.push_str(" \"");
            self.text.push_str(&title.replace('"', "\\\""));
            self.text.push('"');
        }
        self.close(")");
    }

    /// The paragraphs of a footnote, in the sentence with its mark.
    fn note(&mut self, blocks: &[Node]) {
        let opening = self.text.len();
        self.syntax("[footnote:");
        let start = self.text.len();
        self.in_note = true;
        self.note_blocks(blocks, start);
        self.in_note = false;
        if self.text[start..].trim().is_empty() {
            self.text.truncate(opening);
            self.syntax.pop();
            return;
        }
        self.escape_brackets(start);
        self.close("]");
    }

    fn note_blocks(&mut self, blocks: &[Node], start: usize) {
        for block in blocks {
            if let Some(children) = block.children()
                && !matches!(block, Node::Paragraph(_) | Node::Heading(_))
            {
                self.note_blocks(children, start);
                continue;
            }
            if self.text.len() > start {
                self.text.push_str(" \\");
            }
            self.text.push(' ');
            match block {
                Node::Code(code) => self.literal(&code.value),
                block => self.inlines(block.children().map_or(&[][..], Vec::as_slice)),
            }
        }
    }

    /// Escape what would end the text in brackets early.
    fn escape_brackets(&mut self, start: usize) {
        let mut at = start;
        while let Some(found) = self.text[at..].find(['[', ']']) {
            let position = at + found;
            if !self.syntax.contains(&position) {
                self.insert(position, "\\", 0);
                at = position + 2;
            } else {
                at = position + 1;
            }
        }
    }

    /// A picture from elsewhere is not in the folio's assets, so it stays a
    /// link to where it lives.
    fn picture(&mut self, alt: &str, url: &str, title: Option<&str>) {
        if alt.is_empty() {
            self.literal(url);
        } else {
            let text = markdown::mdast::Text {
                value: alt.to_owned(),
                position: None,
            };
            self.link(&[Node::Text(text)], url, title);
        }
    }
}

fn content_end(node: &Node) -> Option<usize> {
    match node.children().and_then(|children| children.last()) {
        Some(last) => content_end(last),
        None => node.position().map(|position| position.end.offset),
    }
}

/// A link target on one line, without characters that would end it.
fn target(url: &str) -> String {
    let mut target = String::with_capacity(url.len());
    for ch in url.chars() {
        match ch {
            ' ' => target.push_str("%20"),
            '\t' => target.push_str("%09"),
            '"' => target.push_str("%22"),
            '(' | ')' => {
                target.push('\\');
                target.push(ch);
            }
            _ => target.push(ch),
        }
    }
    target
}
