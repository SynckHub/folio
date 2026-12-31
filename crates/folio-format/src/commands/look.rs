//! Colour, font and size. A whole line says its look at its end, and a part of
//! it between brackets: `[late]{color=red}`.

use super::footnote::{change_in_note, in_note};
use super::inline::{at_caret, editable, inline_runs, word_or_selection};
use super::{Change, Edit, InlineStyle, Selection, block, overlaps, relocate};
use crate::{
    Document, Kind, Language, Node, PageFont, RunKind, TextColor, TextLook, TextSize, TextStyle,
};
use std::ops::Range;

/// What to change. `None` goes back to the look of the text around it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LookChange {
    Color(Option<TextColor>),
    Font(Option<PageFont>),
    Size(Option<TextSize>),
    /// The colour behind the text.
    Fill(Option<TextColor>),
    SmallCaps(bool),
    Language(Option<Language>),
    /// All of these, but not the language, which is no look.
    Clear,
}

impl LookChange {
    fn apply(self, look: &mut TextLook) {
        match self {
            Self::Color(color) => look.color = color,
            Self::Font(font) => look.font = font,
            Self::Size(size) => look.size = size,
            Self::Fill(fill) => look.fill = fill,
            Self::SmallCaps(on) => look.small_caps = on,
            Self::Language(language) => look.language = language,
            Self::Clear => {
                *look = TextLook {
                    bold: look.bold,
                    language: look.language,
                    ..TextLook::default()
                }
            }
        }
    }
}

/// What all of the selected text has in common, or `None` where it differs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LookState {
    pub color: Option<Option<TextColor>>,
    pub font: Option<Option<PageFont>>,
    pub size: Option<Option<TextSize>>,
    pub fill: Option<Option<TextColor>>,
    pub small_caps: Option<bool>,
    pub language: Option<Option<Language>>,
    /// Of whole lines, which no part of one can say.
    pub bold: Option<Option<bool>>,
}

impl Default for LookState {
    fn default() -> Self {
        Self::of(TextLook::default())
    }
}

impl LookState {
    fn of(look: TextLook) -> Self {
        Self {
            color: Some(look.color),
            font: Some(look.font),
            size: Some(look.size),
            fill: Some(look.fill),
            small_caps: Some(look.small_caps),
            language: Some(look.language),
            bold: Some(look.bold),
        }
    }

    fn and(self, look: TextLook) -> Self {
        Self {
            color: self.color.filter(|&color| color == look.color),
            font: self.font.filter(|&font| font == look.font),
            size: self.size.filter(|&size| size == look.size),
            fill: self.fill.filter(|&fill| fill == look.fill),
            small_caps: self.small_caps.filter(|&on| on == look.small_caps),
            language: self.language.filter(|&of| of == look.language),
            bold: self.bold.filter(|&bold| bold == look.bold),
        }
    }
}

pub fn look_state(doc: &Document, selections: &[Selection]) -> LookState {
    if let Some((_, state)) = in_note(doc, selections, look_state) {
        return state;
    }
    let mut state: Option<LookState> = None;
    let mut add = |look| state = Some(state.map_or_else(|| LookState::of(look), |s| s.and(look)));
    for &selection in selections.iter().filter(|s| s.valid(doc.source())) {
        if let Some(piece) = empty_piece(doc, selection) {
            add(piece.look());
            continue;
        }
        let range = word_or_selection(doc, selection);
        for block in doc.blocks().filter(|block| {
            overlaps(&range, &block.span())
                || range.is_empty() && block.span().contains(&range.start)
        }) {
            for run in inline_runs(block) {
                if let RunKind::Visible(style) = run.kind
                    && (overlaps(&range, &run.source)
                        || range.is_empty() && run.source.contains(&range.start))
                {
                    add(style.look);
                }
            }
        }
    }
    state.unwrap_or_default()
}

/// What a change is for: the selected text. A caret stands for its word, and for its whole
/// line or cell when the language is chosen.
fn place_of(doc: &Document, selection: Selection, change: LookChange) -> Range<usize> {
    let word = word_or_selection(doc, selection);
    if !matches!(change, LookChange::Language(_)) || !selection.range().is_empty() {
        return word;
    }
    let is_line = |kind| {
        matches!(
            kind,
            Kind::Paragraph
                | Kind::Heading(_)
                | Kind::Clause
                | Kind::Bullet
                | Kind::Cell
                | Kind::HeaderCell
        )
    };
    let nodes = at_caret(doc, selection.head).into_iter();
    let nodes = nodes.flat_map(|node| std::iter::once(node).chain(node.descendants()));
    let lines = nodes.filter(|node| {
        is_line(node.kind()) && (node.span().contains(&word.start) || node.span().end == word.start)
    });
    lines.last().map_or(word, |line| match line.kind() {
        Kind::Clause | Kind::Bullet => line.span().start..super::lead_end(line),
        _ => line.span(),
    })
}

/// Give the selected text a colour, font or size, or take it away. A caret in a
/// word means that word. In an empty place, what is typed next gets the look.
pub fn set_look(doc: &Document, selections: &[Selection], change: LookChange) -> Change {
    let command = |note: &Document, selections: &[Selection]| set_look(note, selections, change);
    if let Some(change) = change_in_note(doc, selections, command) {
        return change;
    }
    let source = doc.source();
    let mut requests = Vec::new();
    let mut edits: Vec<Edit> = Vec::new();
    let mut carets = Vec::new();
    for (index, &selection) in selections.iter().enumerate() {
        if !selection.valid(source) {
            continue;
        }
        if let Some(piece) = empty_piece(doc, selection) {
            let mut look = piece.look();
            change.apply(&mut look);
            let group = piece.child(Kind::Attributes).unwrap().span();
            edits.push(if look.is_empty() {
                (piece.span(), String::new())
            } else {
                // The caret stands before the bracket.
                (group.start + 1..group.end, closing(look)[1..].into())
            });
            continue;
        }
        let range = place_of(doc, selection, change);
        if !range.is_empty() {
            requests.push(range);
            continue;
        }
        let mut look = TextLook::default();
        change.apply(&mut look);
        let at = range.start;
        let edit = (range, format!("[{}", closing(look)));
        // Not inside a field, code, or the address of a link.
        let fits = at_caret(doc, at).is_none_or(|node| {
            node.kind() == Kind::Blank
                || editable(node.kind())
                    && says(source, node, std::slice::from_ref(&edit), &[], change)
        });
        if !look.is_empty() && fits {
            carets.push((index, at));
            edits.push(edit);
        }
    }
    for root in doc.blocks() {
        if requests.iter().any(|range| overlaps(range, &root.span())) {
            edits.extend(rewrite(doc, root, &requests, change));
        }
    }
    let mut change = Change::new(edits, selections);
    for (index, at) in carets {
        let at = relocate(&change.edits, at, false) + 1;
        change.selections[index] = selections[index].with_range(at..at);
    }
    change
}

fn closing(look: TextLook) -> String {
    format!("]{{{look}}}")
}

/// The piece that the caret is in, if nothing is written in it yet.
fn empty_piece(doc: &Document, selection: Selection) -> Option<Node<'_>> {
    let caret = selection.head;
    (caret == selection.anchor).then_some(())?;
    at_caret(doc, caret)?.descendants().find(|node| {
        node.kind() == Kind::Styled
            && node.span().start + 1 == caret
            && node.children().nth(1).unwrap().span().start == caret
    })
}

/// Text that is styled as one: a character, or a link or field as a whole. A
/// container holds the parts of bold and such.
struct Unit {
    span: Range<usize>,
    /// `None` when the parts differ.
    look: Option<TextLook>,
    blank: bool,
    changed: bool,
    parts: Vec<Unit>,
}

struct Rewrite<'a> {
    requests: &'a [Range<usize>],
    change: LookChange,
    /// Pieces that the command does not touch stay as they are written.
    keep: bool,
    /// The marks of the pieces that are written again, with what they say.
    old: Vec<(Range<usize>, Range<usize>, TextLook)>,
}

impl Rewrite<'_> {
    fn requested(&self, span: &Range<usize>) -> bool {
        self.requests.iter().any(|range| overlaps(range, span))
    }

    fn gather(&mut self, node: Node<'_>, look: TextLook, units: &mut Vec<Unit>) {
        let span = node.span();
        let inner = || {
            let mut children: Vec<_> = node.children().skip(1).collect();
            children.pop();
            children
        };
        match node.kind() {
            Kind::Styled if self.keep && !self.requested(&span) => units.push(Unit {
                span,
                look: None,
                blank: false,
                changed: false,
                parts: Vec::new(),
            }),
            Kind::Styled => {
                let group = node.child(Kind::Attributes).unwrap().span();
                self.old
                    .push((span.start..span.start + 1, group, node.look()));
                for child in inner() {
                    self.gather(child, look.with(node.look()), units);
                }
            }
            Kind::Text => {
                for (offset, ch) in node.text().char_indices() {
                    let start = span.start + offset;
                    self.unit(
                        start..start + ch.len_utf8(),
                        look,
                        ch.is_whitespace(),
                        units,
                    );
                }
            }
            Kind::LineBreak => self.unit(span, look, true, units),
            Kind::Markup
            | Kind::LiteralNumber
            | Kind::AutomaticNumber
            | Kind::ClauseEscape
            | Kind::Attributes => {}
            kind if InlineStyle::from_kind(kind)
                .is_some_and(|style| style != InlineStyle::Code) =>
            {
                let mut parts = Vec::new();
                for child in inner() {
                    self.gather(child, look, &mut parts);
                }
                let mut written = parts.iter().filter(|part| !part.blank);
                let first = written.next().and_then(|part| part.look);
                units.push(Unit {
                    span,
                    look: first.filter(|_| written.all(|part| part.look == first)),
                    blank: parts.iter().all(|part| part.blank),
                    changed: false,
                    parts,
                });
            }
            _ => self.unit(span, look, false, units),
        }
    }

    fn unit(&self, span: Range<usize>, mut look: TextLook, blank: bool, units: &mut Vec<Unit>) {
        let changed = self.requested(&span);
        if changed {
            self.change.apply(&mut look);
        }
        units.push(Unit {
            span,
            look: Some(look),
            blank,
            changed,
            parts: Vec::new(),
        });
    }
}

/// The smallest parts that are not blank.
fn leaves<'a>(units: &'a [Unit], out: &mut Vec<&'a Unit>) {
    for unit in units.iter().filter(|unit| !unit.blank) {
        if unit.parts.is_empty() {
            out.push(unit);
        } else {
            leaves(&unit.parts, out);
        }
    }
}

/// The pieces to write: the longest runs that differ alike from their line.
fn pieces(units: &[Unit], line: TextLook, out: &mut Vec<(Range<usize>, TextLook)>) {
    let first = out.len();
    let mut open = false;
    for unit in units.iter().filter(|unit| !unit.blank) {
        let Some(look) = unit.look else {
            open = false;
            pieces(&unit.parts, line, out);
            continue;
        };
        let look = look.beyond(line);
        if look.is_empty() {
            open = false;
        } else if let Some(last) = out[first..]
            .last_mut()
            .filter(|last| open && last.1 == look)
        {
            last.0.end = unit.span.end;
        } else {
            open = true;
            out.push((unit.span.clone(), look));
        }
    }
}

/// The lines and cells of a block, and whether each can end in a group.
fn lines<'a>(node: Node<'a>, plain: bool, out: &mut Vec<(Node<'a>, bool)>) {
    match node.kind() {
        Kind::Paragraph | Kind::Heading(_) | Kind::Clause | Kind::Bullet => out.push((node, plain)),
        Kind::Cell | Kind::HeaderCell => out.push((node, false)),
        Kind::Quote
        | Kind::Table
        | Kind::Row
        | Kind::HeaderRow
        | Kind::Header
        | Kind::Footer
        | Kind::TextBox => {}
        _ => return,
    }
    let plain = node.kind() != Kind::Quote;
    for child in node.children() {
        lines(child, plain, out);
    }
}

/// Which signs in the text to keep from meaning something in their new place.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Escape {
    Nothing,
    /// Those in or beside a new piece.
    Near,
    All,
}

fn rewrite(
    doc: &Document,
    root: Node<'_>,
    requests: &[Range<usize>],
    change: LookChange,
) -> Vec<Edit> {
    let source = doc.source();
    let mut all = Vec::new();
    lines(root, true, &mut all);
    // The last way is for a line that a group at its end would make another kind.
    for (ends, escape) in [
        (true, Escape::Nothing),
        (true, Escape::Near),
        (true, Escape::All),
        (false, Escape::All),
    ] {
        let mut edits = Vec::new();
        for &(line, grouped) in &all {
            if requests.iter().any(|range| overlaps(range, &line.span())) {
                let grouped = grouped && ends;
                edits.extend(rewrite_line(doc, line, grouped, requests, change, escape));
            }
        }
        let edits = Change::new(edits, &[]).edits;
        if edits.is_empty() || says(source, root, &edits, requests, change) {
            return edits;
        }
    }
    Vec::new()
}

/// Gives the character at a place in the source another look.
type Restyle<'a> = dyn Fn(Range<usize>, &mut TextLook) + 'a;

/// Whether the edited block shows the same text, with only the change asked for.
fn says(
    source: &str,
    root: Node<'_>,
    edits: &[Edit],
    requests: &[Range<usize>],
    change: LookChange,
) -> bool {
    // A blank shows no colour, and which piece holds it does not matter.
    let signs = |node: Node<'_>, at: Option<&Restyle<'_>>| {
        let source = node.source;
        let mut signs: Vec<(char, TextStyle)> = Vec::new();
        for run in inline_runs(node) {
            if let RunKind::Visible(style) = run.kind {
                for (offset, ch) in source[run.source.clone()].char_indices() {
                    let mut style = style;
                    style.look.bold = None;
                    let start = run.source.start + offset;
                    if ch.is_whitespace() {
                        style.look = TextLook::default();
                    } else if let Some(at) = at {
                        at(start..start + ch.len_utf8(), &mut style.look);
                    }
                    signs.push((ch, style));
                }
            }
        }
        signs
    };
    // A link or field changes as a whole, wherever it is selected.
    let mut wholes: Vec<Range<usize>> = root
        .descendants()
        .filter(|node| {
            matches!(
                node.kind(),
                Kind::Link
                    | Kind::CrossReference
                    | Kind::Autolink
                    | Kind::Picture
                    | Kind::Field
                    | Kind::Formula
                    | Kind::RecordValue
                    | Kind::Footnote
                    | Kind::Code
            )
        })
        .map(Node::span)
        .filter(|span| requests.iter().any(|range| overlaps(range, span)))
        .collect();
    wholes.extend(requests.iter().cloned());
    let expected = signs(
        root,
        Some(&|sign, look| {
            if wholes.iter().any(|range| overlaps(range, &sign)) {
                change.apply(look);
            }
        }),
    );
    let from = root.span().start;
    let edits = edits
        .iter()
        .map(|(range, text)| (range.start - from..range.end - from, text.clone()))
        .collect();
    let edited = Change::new(edits, &[]).apply(&source[root.span()]);
    let edited = crate::parse(&edited);
    let found = edited.blocks().flat_map(|block| signs(block, None));
    found.eq(expected)
}

fn rewrite_line(
    doc: &Document,
    line: Node<'_>,
    grouped: bool,
    requests: &[Range<usize>],
    change: LookChange,
    escape: Escape,
) -> Vec<Edit> {
    let before = line.look();
    let gather = |keep| {
        let mut rewrite = Rewrite {
            requests,
            change,
            keep,
            old: Vec::new(),
        };
        let mut units = Vec::new();
        for child in line.children() {
            if !super::is_block(child.kind())
                && !matches!(child.kind(), Kind::Cell | Kind::HeaderCell)
            {
                rewrite.gather(child, before, &mut units);
            }
        }
        (units, rewrite.old)
    };
    let (units, _) = gather(false);
    let mut written = Vec::new();
    leaves(&units, &mut written);
    let Some(first) = written.first().and_then(|unit| unit.look) else {
        return Vec::new();
    };
    if !written.iter().any(|unit| unit.changed) {
        return Vec::new();
    }
    // The line says what all of it has in common once all of it is chosen, and
    // stops saying what a part of it no longer has.
    let whole = written.iter().all(|unit| unit.changed);
    let shared = written.iter().fold(LookState::of(first), |state, unit| {
        state.and(unit.look.unwrap())
    });
    let lacks = |has: fn(TextLook) -> bool| written.iter().any(|unit| !has(unit.look.unwrap()));
    let mut after = TextLook::default();
    if grouped {
        after.color = shared
            .color
            .filter(|_| whole)
            .unwrap_or_else(|| before.color.filter(|_| !lacks(|look| look.color.is_some())));
        after.font = shared
            .font
            .filter(|_| whole)
            .unwrap_or_else(|| before.font.filter(|_| !lacks(|look| look.font.is_some())));
        after.size = shared
            .size
            .filter(|_| whole)
            .unwrap_or_else(|| before.size.filter(|_| !lacks(|look| look.size.is_some())));
        after.small_caps = match whole {
            true => shared.small_caps == Some(true),
            false => before.small_caps && !lacks(|look| look.small_caps),
        };
        after.language = shared.language.filter(|_| whole).unwrap_or_else(|| {
            before
                .language
                .filter(|_| !lacks(|look| look.language.is_some()))
        });
        // Only a whole line says that it is not bold.
        after.bold = before
            .bold
            .filter(|_| !(whole && matches!(change, LookChange::Clear)));
    }

    let (units, mut old) = gather(before == after);
    let mut new = Vec::new();
    pieces(&units, after, &mut new);
    let source = doc.source();
    let mut edits: Vec<Edit> = Vec::new();
    // Brackets that stay where they are only say something else.
    new.retain(|(span, look)| {
        let same = old
            .iter()
            .position(|(open, group, _)| open.end == span.start && group.start == span.end);
        if let Some((_, group, said)) = same.map(|index| old.remove(index))
            && said != *look
        {
            edits.push((group.start + 1..group.end, closing(*look)[1..].into()));
        }
        same.is_none()
    });
    for (open, group, _) in old {
        // Text that a bracket kept from being a number or a heading.
        let freed = escape != Escape::Nothing
            && block::is_blank(&source[line.span().start..open.start])
            && new.iter().all(|(span, _)| span.start != open.end);
        edits.push((open, if freed { "\\" } else { "" }.into()));
        edits.push((group, String::new()));
    }
    for (span, look) in &new {
        // The bracket does what the escape before a number did.
        if let Some(guard) = line.child(Kind::ClauseEscape)
            && guard.span().end == span.start
        {
            edits.push((guard.span(), String::new()));
        }
        edits.push((span.start..span.start, "[".into()));
        edits.push((span.end..span.end, closing(*look)));
    }
    if escape != Escape::Nothing {
        for node in line.descendants().filter(|node| node.kind() == Kind::Text) {
            for (at, ch) in node.text().char_indices() {
                let at = node.span().start + at;
                let mut spans = new.iter().map(|(span, _)| span);
                let guard = match ch {
                    '[' | ']' => escape == Escape::All || spans.any(|span| span.contains(&at)),
                    '*' | '_' | '~' | '^' | '=' | '`' => {
                        escape == Escape::All
                            || spans.any(|span| {
                                [at, at + 1]
                                    .iter()
                                    .any(|at| [span.start, span.end].contains(at))
                            })
                    }
                    _ => false,
                };
                if guard && !source[..at].ends_with('\\') {
                    edits.push((at..at, "\\".into()));
                }
            }
        }
    }
    edits.extend(block::set_line_look(doc, line, before, after));
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    // Several marks in one place are one edit, in the order they were made.
    let mut merged: Vec<Edit> = Vec::new();
    for (range, text) in edits {
        match merged.last_mut() {
            Some((last, before)) if *last == (range.start..range.start) => {
                last.end = range.end;
                before.push_str(&text);
            }
            _ => merged.push((range, text)),
        }
    }
    merged
}
