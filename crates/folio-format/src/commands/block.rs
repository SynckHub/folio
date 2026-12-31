use super::inline::visible_text;
use super::{BlockStyle, Change, Edit, Selection, line_ending, overlaps};
use crate::{
    BlockAlignment, CellLine, CellLook, CellSide, Crop, Document, Kind, Node, TextColor, TextLook,
    parse, write_word,
};
use std::ops::Range;

fn style(node: Node<'_>) -> Option<BlockStyle> {
    Some(match node.kind() {
        Kind::Paragraph => BlockStyle::Normal,
        Kind::Heading(level) => BlockStyle::Heading(level),
        Kind::Quote => BlockStyle::Quote,
        Kind::Bullet => BlockStyle::Bullet,
        Kind::Clause if node.child(Kind::LiteralNumber).is_some() => BlockStyle::NumberedLiteral,
        Kind::Clause => BlockStyle::Clause,
        _ => return None,
    })
}

/// A line of text at any level of a list. An item is its own line, without the
/// lines it owns.
pub(super) struct Line<'a> {
    pub node: Node<'a>,
    pub style: Option<BlockStyle>,
    /// An item owns this line.
    pub owned: bool,
}

fn lines_of(root: Node<'_>) -> Vec<Line<'_>> {
    fn walk<'a>(node: Node<'a>, owned: bool, out: &mut Vec<Line<'a>>) {
        if node.kind() == Kind::Quote {
            out.extend(node.children().map(|node| Line {
                node,
                style: Some(BlockStyle::Quote),
                owned,
            }));
            return;
        }
        out.push(Line {
            node,
            style: style(node),
            owned,
        });
        if is_item(node.kind()) || node.is_apart() {
            for child in node.children().filter(|child| is_block(child.kind())) {
                walk(child, true, out);
            }
        }
    }
    let mut lines = Vec::new();
    walk(root, false, &mut lines);
    lines
}

pub(super) fn selected_lines<'a>(
    doc: &'a Document,
    selections: &[Selection],
) -> impl Iterator<Item = Line<'a>> {
    doc.blocks()
        .filter(|root| touched(doc, &root.span(), selections))
        .flat_map(lines_of)
        .filter(|line| line.touched(doc, selections))
}

impl Line<'_> {
    fn touched(&self, doc: &Document, selections: &[Selection]) -> bool {
        let lead = self.node.span().start..lead_end(self.node);
        touched(doc, &lead, selections)
    }
}

/// Return the common style of the selected lines.
pub fn block_state(doc: &Document, selections: &[Selection]) -> Option<BlockStyle> {
    let mut styles = selected_lines(doc, selections)
        .filter(|line| !matches!(line.node.kind(), Kind::Bom | Kind::Blank))
        .map(|line| line.style);
    let first = styles.next()??;
    styles.all(|style| style == Some(first)).then_some(first)
}

/// Change the style of each selected line of text. A style is how a line looks,
/// so `Normal` leaves a list item alone and a numbered heading its number.
pub fn set_block(doc: &Document, selections: &[Selection], kind: BlockStyle) -> Change {
    let mut edits = Vec::new();
    if matches!(kind, BlockStyle::Heading(level) if !(1..=6).contains(&level)) {
        return Change::new(edits, selections);
    }
    let source = doc.source();
    let lines: Vec<_> = doc.blocks().flat_map(lines_of).collect();
    for (index, line) in lines.iter().enumerate() {
        let node = line.node;
        let span = node.span();
        let mut block_edits = Vec::new();
        if line.touched(doc, selections) {
            if let Some(old) = line.style {
                let kind = match (node.kind(), kind) {
                    (Kind::Bullet | Kind::Clause, BlockStyle::Normal) => old,
                    (Kind::Heading(_), BlockStyle::Normal) if node.number().is_some() => {
                        BlockStyle::Clause
                    }
                    _ => kind,
                };
                if old != kind {
                    block_edits = change_block(source, node, old, kind);
                }
            } else if node.kind() == Kind::Blank {
                for selection in selections
                    .iter()
                    .filter(|s| s.anchor == s.head && span.contains(&s.head))
                {
                    let before = &source[span.start..selection.head];
                    let start = selection.head - before.rsplit('\n').next().unwrap().len();
                    let line = source[start..span.end]
                        .split_inclusive('\n')
                        .next()
                        .unwrap();
                    let end = start + line.len() - line_ending(line).len();
                    let marker = prefix(kind);
                    if !marker.is_empty()
                        && !block_edits.iter().any(|(range, _)| range.start == end)
                    {
                        debug_assert!(source[start..end].bytes().all(crate::inline::horizontal));
                        block_edits.push((end..end, marker));
                    }
                }
            }
        }
        if !block_edits.is_empty()
            && let Some(next) = lines[index + 1..]
                .iter()
                .map(|line| line.node)
                .find(|next| next.span().start >= span.end)
            && next.kind() != Kind::Blank
        {
            let text = apply_to_span(source, span, &block_edits);
            let parsed = parse(&text);
            if parsed
                .blocks()
                .next_back()
                .filter(|last| is_item(last.kind()))
                .map(content_column)
                .is_some_and(|content| columns(indentation(next.text())) >= content)
            {
                // Changing the prefix would absorb the next block. A
                // separator would create a visible line the user did not add.
                continue;
            }
        }
        edits.extend(block_edits);
    }
    if doc.blocks().all(|node| node.kind() == Kind::Bom)
        && selections
            .iter()
            .any(|s| s.head == source.len() && s.anchor == s.head)
    {
        let marker = prefix(kind);
        if !marker.is_empty() {
            edits.push((source.len()..source.len(), marker));
        }
    }
    Change::new(edits, selections)
}

fn prefix(kind: BlockStyle) -> String {
    match kind {
        BlockStyle::Heading(level) => format!("{} ", "#".repeat(usize::from(level))),
        BlockStyle::Quote => "> ".into(),
        BlockStyle::Bullet => "- ".into(),
        BlockStyle::Clause => "#. ".into(),
        BlockStyle::NumberedLiteral => "1. ".into(),
        BlockStyle::Normal => String::new(),
    }
}

pub(super) fn touched(doc: &Document, span: &Range<usize>, selections: &[Selection]) -> bool {
    selections
        .iter()
        .filter(|s| s.valid(doc.source()))
        .any(|s| {
            let range = s.range();
            if range.is_empty() {
                span.contains(&range.start)
                    || (range.start == span.end && span.end == doc.source().len())
            } else {
                overlaps(span, &range)
            }
        })
}

pub(crate) fn is_item(kind: Kind) -> bool {
    matches!(kind, Kind::Clause | Kind::Bullet)
}

/// Whether lines of their own can stand in it.
pub(crate) fn holds_lines(kind: Kind) -> bool {
    is_item(kind) || matches!(kind, Kind::Header | Kind::Footer | Kind::TextBox)
}

pub(crate) fn is_block(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Paragraph
            | Kind::Heading(_)
            | Kind::Quote
            | Kind::Clause
            | Kind::Bullet
            | Kind::CodeFence
            | Kind::Table
            | Kind::Figure
            | Kind::PageBreak
            | Kind::HorizontalLine
            | Kind::Contents
            | Kind::Repeat
            | Kind::Box
            | Kind::BlockEnd
            | Kind::Header
            | Kind::Footer
            | Kind::TextBox
    )
}

pub(crate) fn lead_end(node: Node<'_>) -> usize {
    node.children()
        .find(|child| is_block(child.kind()))
        .map_or(node.span().end, |child| child.span().start)
}

pub(super) fn indentation(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Whether a line, with or without its ending, or a part of one is blank. Only
/// spaces and tabs are: other white space is text.
pub(super) fn is_blank(line: &str) -> bool {
    matches!(&line[indentation(line).len()..], "" | "\n" | "\r\n")
}

pub(super) fn columns(indentation: &str) -> usize {
    indentation.bytes().fold(0, |col, byte| {
        col + if byte == b'\t' { 4 - col % 4 } else { 1 }
    })
}

fn change_block(source: &str, node: Node<'_>, old: BlockStyle, kind: BlockStyle) -> Vec<Edit> {
    let span = node.span();
    let lead = lead_end(node);
    let indent = indentation(node.text());
    let start = span.start + indent.len();
    let marker_end = start
        + match node.kind() {
            Kind::Heading(level) => usize::from(level) + 1,
            Kind::Bullet => 2,
            Kind::Paragraph if old == BlockStyle::Quote => 2,
            _ => 0,
        };
    let number = node
        .child(Kind::LiteralNumber)
        .or_else(|| node.child(Kind::AutomaticNumber));
    let literal = number.filter(|n| n.kind() == Kind::LiteralNumber);
    let body = number.map_or(marker_end, |n| n.span().end + 1);
    let existing_attrs = node.child(Kind::Attributes);
    if existing_attrs.is_some() && kind == BlockStyle::Quote {
        // The lines of a quote have no attributes.
        return Vec::new();
    }

    let keep_number = match kind {
        BlockStyle::Heading(_) => true,
        BlockStyle::Bullet => literal.is_some(),
        BlockStyle::Clause => literal.is_some() && matches!(node.kind(), Kind::Heading(_)),
        BlockStyle::Normal | BlockStyle::Quote | BlockStyle::NumberedLiteral => literal.is_some(),
    };
    let mut prefix = match kind {
        BlockStyle::Normal if keep_number => "\\".into(),
        BlockStyle::Clause | BlockStyle::NumberedLiteral if keep_number => String::new(),
        _ => prefix(kind),
    };
    let replacement_end = if keep_number { marker_end } else { body };
    if existing_attrs.is_some_and(|attrs| attrs.span().start == body)
        && prefix.is_empty()
        && !keep_number
    {
        prefix.push(' ');
    }
    let new_prefix_width = prefix.len() + if keep_number { body - marker_end } else { 0 };
    let mut edits = Vec::new();
    replace(source, &mut edits, start..replacement_end, prefix);

    let new_item = matches!(
        kind,
        BlockStyle::Bullet | BlockStyle::Clause | BlockStyle::NumberedLiteral
    );
    if new_item && lead < span.end {
        let old_width = body - start;
        if new_prefix_width > old_width {
            shift_lines(
                source,
                lead..span.end,
                old_width.abs_diff(new_prefix_width) as isize,
                &mut edits,
            );
        }
    }

    let matches = |edits: &[Edit]| {
        let candidate = apply_to_span(source, span.clone(), edits);
        let parsed = parse(&candidate);
        let Some(first) = parsed.block(0) else {
            return false;
        };
        if !(style(first) == Some(kind)
            || kind == BlockStyle::Clause && style(first) == Some(BlockStyle::NumberedLiteral))
            || first.child_attributes() != node.child_attributes()
        {
            return false;
        }
        let old_skip = if !keep_number {
            literal.map_or(0, |n| n.text().chars().count() + 1)
        } else {
            0
        };
        let new_skip = if !keep_number && kind == BlockStyle::NumberedLiteral {
            3
        } else {
            0
        };
        let original = super::inline::projected_chars(node).skip(old_skip);
        visible_text(&parsed).skip(new_skip).eq(original)
    };
    if matches(&edits) {
        return edits;
    }

    // Removing a block prefix can expose a marker that was ordinary text.
    // Escape the exposed marker if doing so retains the original projection.
    if kind == BlockStyle::Normal && literal.is_none() {
        let line = &source[body..lead];
        if line.starts_with(|ch: char| ch.is_ascii_punctuation() || ch.is_ascii_digit()) {
            edits[0].1.push('\\');
            if matches(&edits) {
                return edits;
            }
        }
    }
    Vec::new()
}

// An attribute group can abut an empty heading or item, where the space is
// part of the prefix and not part of the group's span.
impl<'a> Node<'a> {
    fn child_attributes(self) -> Option<&'a str> {
        self.child(Kind::Attributes)
            .map(|child| child.text().trim_start_matches(' '))
    }
}

fn replace(source: &str, edits: &mut Vec<Edit>, span: Range<usize>, text: String) {
    if source[span.clone()] != text {
        edits.push((span, text));
    }
}

fn apply_to_span(source: &str, span: Range<usize>, edits: &[Edit]) -> String {
    let mut text = source[span.clone()].to_owned();
    for (range, replacement) in edits.iter().rev() {
        text.replace_range(
            range.start - span.start..range.end - span.start,
            replacement,
        );
    }
    text
}

fn align_token(alignment: BlockAlignment) -> String {
    format!("align={}", alignment.name())
}

/// Set a figure's width in percent (1–100) and alignment. `None` selects
/// natural width or left alignment. The change leaves a caret at the figure's
/// start. An invalid width or a position without a figure produces no edits.
pub fn set_figure_attributes(
    doc: &Document,
    figure_start: usize,
    width: Option<u8>,
    alignment: Option<BlockAlignment>,
) -> Change {
    let source = doc.source();
    let selection = Selection {
        anchor: figure_start,
        head: figure_start,
    };
    if !selection.valid(source) {
        return Change::new(Vec::new(), &[]);
    }
    let selections = &[selection];
    let mut edits = Vec::new();
    if width.is_some_and(|width| !(1..=100).contains(&width))
        || alignment == Some(BlockAlignment::Justify)
    {
        return Change::new(edits, selections);
    }
    let Some(figure) = doc
        .nodes()
        .find(|node| node.kind() == Kind::Figure && node.span().start == figure_start)
    else {
        return Change::new(edits, selections);
    };
    let end = figure.span().end - line_ending(figure.text()).len();
    let edit = placement(
        source,
        figure.child(Kind::Attributes),
        end..end,
        width,
        alignment,
        None,
    );
    replace(source, &mut edits, edit.0, edit.1);
    Change::new(edits, selections)
}

/// Cut away parts of the picture of the figure whose start is `figure_start`, and give it
/// the width that what is left has.
pub fn crop_figure(doc: &Document, figure_start: usize, crop: Crop, width: Option<u8>) -> Change {
    let source = doc.source();
    let selections = &[Selection {
        anchor: figure_start,
        head: figure_start,
    }];
    let figure = doc
        .nodes()
        .find(|node| node.kind() == Kind::Figure && node.span().start == figure_start);
    let Some(figure) = figure.filter(|_| crop.is_valid()) else {
        return Change::new(Vec::new(), selections);
    };
    let end = figure.span().end - line_ending(figure.text()).len();
    let mut group = Group::read(source, figure.child(Kind::Attributes), end..end);
    let mut crop = (!crop.is_none()).then_some(crop);
    let mut width = width;
    group.change(|token| match token.kind() {
        Kind::Crop(old) => match crop.take() {
            Some(new) if old == new => Token::Stays,
            Some(new) => Token::Is(format!("crop={new}")),
            None => Token::Goes,
        },
        Kind::Width(old) => match width.take() {
            Some(new) if old == new => Token::Stays,
            Some(new) => Token::Is(format!("width={new}%")),
            None => Token::Goes,
        },
        _ => Token::Stays,
    });
    let new = [
        width.map(|width| format!("width={width}%")),
        crop.map(|crop| format!("crop={crop}")),
    ];
    let edit = group.write(new.into_iter().flatten());
    let mut edits = Vec::new();
    replace(source, &mut edits, edit.0, edit.1);
    Change::new(edits, selections)
}

/// Set the width and alignment that a table cell gives its column, and the
/// source that the first cell gives its table. `None` leaves the column to its
/// content or to the left, and the table without a source.
pub fn set_cell_attributes(
    source: &str,
    cell: Node<'_>,
    width: Option<u8>,
    alignment: Option<BlockAlignment>,
    from: Option<&str>,
) -> Option<Edit> {
    let at = group_end(cell);
    let edit = placement(
        source,
        cell.child(Kind::Attributes),
        at..at,
        width,
        alignment,
        from,
    );
    (source[edit.0.clone()] != edit.1).then_some(edit)
}

/// Where the first group of a cell goes.
pub(super) fn group_end(cell: Node<'_>) -> usize {
    let content = crate::table::cell_content(cell);
    if content.is_empty() {
        cell.span().start + usize::from(cell.kind() == Kind::HeaderCell)
    } else {
        content.end
    }
}

/// The width, alignment and source in an attribute group, with the rest of the group
/// as written. A new group goes to `end`.
fn placement(
    source: &str,
    attrs: Option<Node<'_>>,
    end: Range<usize>,
    mut width: Option<u8>,
    mut alignment: Option<BlockAlignment>,
    mut from: Option<&str>,
) -> Edit {
    let mut group = Group::read(source, attrs, end);
    group.change(|token| match token.kind() {
        Kind::Width(old) => match width.take() {
            Some(new) if old == new => Token::Stays,
            Some(new) => Token::Is(format!("width={new}%")),
            None => Token::Goes,
        },
        Kind::Alignment(old) => match alignment.take() {
            new if old == new => Token::Stays,
            Some(new) => Token::Is(align_token(new)),
            None => Token::Goes,
        },
        Kind::Source => {
            let old = crate::table::read_source(token.text());
            match from.take() {
                Some(new) if old == Some(new) => Token::Stays,
                Some(new) => crate::table::source_token(new).map_or(Token::Goes, Token::Is),
                None => Token::Goes,
            }
        }
        _ => Token::Stays,
    });
    let new = [
        width.map(|width| format!("width={width}%")),
        alignment.map(align_token),
        from.and_then(crate::table::source_token),
    ];
    group.write(new.into_iter().flatten())
}

/// What a cell or a row said about its look before a change, and has to say after it.
#[derive(Clone, Copy)]
pub(super) struct NewLook {
    /// What is said around it: by the row, for a cell.
    pub around: [CellLook; 2],
    pub look: [CellLook; 2],
}

/// Gives a cell or a row another look, with the rest of its group as written. A new group
/// goes to `end`.
pub(super) fn set_cell_look(
    source: &str,
    group: Option<Node<'_>>,
    end: usize,
    NewLook { around, look }: NewLook,
) -> Option<Edit> {
    let mut group = Group::read(source, group, end..end);
    let keeps_fill = around[0].fill == around[1].fill && look[0].fill == look[1].fill;
    let keeps_color = around[0].color == around[1].color && look[0].color == look[1].color;
    let keeps_lines = around[0].lines == around[1].lines && look[0].lines == look[1].lines;
    let ([_, around], [_, look]) = (around, look);
    if keeps_fill && keeps_color && keeps_lines {
        return None;
    }
    // Only what is not said around it.
    let word = |name: &str, own: Option<TextColor>, around: Option<TextColor>| {
        let value = own.map_or_else(|| "none".into(), |color| color.to_string());
        (own != around).then(|| write_word(name, &value))
    };
    let mut fill = (!keeps_fill && look.fill != around.fill).then(|| {
        let fill = look.fill.flatten();
        write_word(
            "fill",
            &fill.map_or_else(|| "none".into(), |fill| fill.to_string()),
        )
    });
    let mut color = word("color", look.color, around.color).filter(|_| !keeps_color);
    let becomes = |new: Option<String>| new.map_or(Token::Goes, Token::Is);
    group.change(|token| match token.kind() {
        Kind::Fill(_) if !keeps_fill => becomes(fill.take()),
        Kind::Color(_) if !keeps_color => becomes(color.take()),
        Kind::Border(..) if !keeps_lines => Token::Goes,
        _ => Token::Stays,
    });
    let line = |side: CellSide, line| write_word(side.name(), &CellLine::write(line));
    let sides = CellSide::EACH.into_iter().zip(look.lines).zip(around.lines);
    let sides = sides.filter(|((_, own), around)| own != around);
    let sides: Vec<_> = sides
        .map(|((side, own), _)| (side, own.flatten()))
        .filter(|_| !keeps_lines)
        .collect();
    let mut new: Vec<_> = fill.into_iter().chain(color).collect();
    match sides[..] {
        [(_, all), ..] if sides.len() == 4 && sides.iter().all(|(_, own)| *own == all) => {
            new.push(line(CellSide::All, all));
        }
        _ => new.extend(sides.into_iter().map(|(side, own)| line(side, own))),
    }
    let edit = group.write(new);
    (source[edit.0.clone()] != edit.1).then_some(edit)
}

/// The colours that a cell or a row says, for another one that is put beside it.
pub fn look_tokens(of: Node<'_>) -> Option<String> {
    let group = of.child(Kind::Attributes)?;
    let words = group.children().filter_map(|token| match token.kind() {
        Kind::Fill(_) => Some(format!("fill={}", token.text())),
        Kind::Color(_) => Some(format!("color={}", token.text())),
        _ => None,
    });
    let words: Vec<_> = words.collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// What becomes of a token in a group.
pub(super) enum Token {
    Stays,
    Is(String),
    Goes,
}

/// An attribute group while it is changed.
pub(super) struct Group<'a> {
    source: &'a str,
    span: Range<usize>,
    attrs: Option<Node<'a>>,
    leading: &'a str,
    text: String,
    trailing: &'a str,
}

impl<'a> Group<'a> {
    /// A new group goes to `end`.
    pub(super) fn read(source: &'a str, attrs: Option<Node<'a>>, end: Range<usize>) -> Self {
        Self {
            source,
            span: attrs.map_or(end, Node::span),
            attrs,
            leading: "",
            text: String::new(),
            trailing: "",
        }
    }

    pub(super) fn change(&mut self, mut change: impl FnMut(Node<'a>) -> Token) {
        let Some(attrs) = self.attrs else {
            return;
        };
        let (source, span) = (self.source, self.span.clone());
        let is_space = |c: char| matches!(c, ' ' | '\t');
        // A heading's own space can stand before the braces.
        let mut before = span.start + source[span.clone()].find('{').map_or(0, |open| open + 1);
        let body = &source[before..span.end - 1];
        self.leading = &body[..body.len() - body.trim_start_matches(is_space).len()];
        let tokens = attrs.children();
        for token in tokens.filter(|token| token.kind() != Kind::Markup) {
            let mut range = token.span();
            // Its name stands before the value.
            range.start -= source[before..range.start]
                .chars()
                .rev()
                .take_while(|c| !is_space(*c))
                .map(char::len_utf8)
                .sum::<usize>();
            let new = match change(token) {
                Token::Stays => source[range.clone()].to_owned(),
                Token::Is(new) => new,
                Token::Goes => {
                    before = range.end;
                    continue;
                }
            };
            if !self.text.is_empty() {
                self.text.push_str(&source[before..range.start]);
            }
            self.text.push_str(&new);
            before = range.end;
        }
        self.trailing = &source[before..span.end - 1];
    }

    pub(super) fn write(mut self, new: impl IntoIterator<Item = String>) -> Edit {
        for token in new {
            if !self.text.is_empty() {
                self.text.push(' ');
            }
            self.text.push_str(&token);
        }
        if !self.text.is_empty() {
            let Self {
                leading, trailing, ..
            } = self;
            let space = match self.source[self.span.clone()].starts_with('{') {
                true => "",
                false => " ",
            };
            self.text = format!("{space}{{{leading}{}{trailing}}}", self.text);
        }
        (self.span, self.text)
    }
}

/// Whether a group at its end says something. The lines of a quote have none.
fn has_group(line: &Line<'_>) -> bool {
    let is_line = matches!(
        line.node.kind(),
        Kind::Paragraph | Kind::Heading(_) | Kind::Clause | Kind::Bullet
    );
    is_line && line.style != Some(BlockStyle::Quote)
}

/// Return the common alignment of the selected alignable blocks.
/// `Some(None)` is left aligned; `None` is mixed or has no alignable blocks.
pub fn alignment_state(doc: &Document, selections: &[Selection]) -> Option<Option<BlockAlignment>> {
    let mut alignments = selected_lines(doc, selections)
        .filter(has_group)
        .map(|line| line.node.alignment());
    let first = alignments.next()?;
    alignments
        .all(|alignment| alignment == first)
        .then_some(first)
}

/// Change the alignment attribute of each selected line that supports it.
pub fn set_alignment(
    doc: &Document,
    selections: &[Selection],
    align: Option<BlockAlignment>,
) -> Change {
    let token = align.map(align_token);
    let edits = selected_lines(doc, selections)
        .filter(has_group)
        .map(|line| line.node)
        .filter(|node| node.alignment() != align)
        .filter_map(|node| {
            let current = attribute(node, |kind| matches!(kind, Kind::Alignment(_)), "align=");
            attribute_edit(doc, node, current, token.as_deref())
        })
        .collect();
    Change::new(edits, selections)
}

/// The numbered block at the first selection: its start value, and whether its
/// number is typed, so displays as written whatever the start. `None` when that
/// line has no clause number.
pub fn start_state(doc: &Document, selections: &[Selection]) -> Option<(Option<u64>, bool)> {
    let node = numbered_at(doc, selections.first()?)?;
    Some((start_value(node), node.child(Kind::LiteralNumber).is_some()))
}

/// Make the numbered block at each selection start counting at `start`, or
/// continue the count with `None`. A line without a clause number is left alone.
pub fn set_start(doc: &Document, selections: &[Selection], start: Option<u64>) -> Change {
    let token = start.map(|start| format!("start={start}"));
    let mut edits: Vec<Edit> = Vec::new();
    for node in selections.iter().filter_map(|s| numbered_at(doc, s)) {
        if start_value(node) == start
            || edits
                .iter()
                .any(|(range, _)| node.span().contains(&range.start))
        {
            continue;
        }
        let current = attribute(node, |kind| matches!(kind, Kind::Start(_)), "start=");
        edits.extend(attribute_edit(doc, node, current, token.as_deref()));
    }
    edits.sort_by_key(|(range, _)| range.start);
    Change::new(edits, selections)
}

fn numbered_at<'a>(doc: &'a Document, selection: &Selection) -> Option<Node<'a>> {
    let caret = Selection {
        anchor: selection.range().start,
        head: selection.range().start,
    };
    // The innermost: a block comes before the blocks it owns.
    let block = doc
        .blocks()
        .find(|node| touched(doc, &node.span(), &[caret]))?;
    std::iter::once(block)
        .chain(block.descendants())
        .filter(|node| is_block(node.kind()) && node.number().is_some())
        .filter(|node| touched(doc, &node.span(), &[caret]))
        .last()
}

fn start_value(node: Node<'_>) -> Option<u64> {
    let attrs = node.child(Kind::Attributes)?;
    attrs.children().find_map(|token| match token.kind() {
        Kind::Start(start) => Some(start),
        _ => None,
    })
}

/// The whole source range of a block's attribute token, written `prefix` and a
/// value.
fn attribute(node: Node<'_>, kind: impl Fn(Kind) -> bool, prefix: &str) -> Option<Range<usize>> {
    let token = node
        .child(Kind::Attributes)?
        .children()
        .find(|token| kind(token.kind()))?;
    let span = token.span();
    Some(span.start - prefix.len()..span.end)
}

/// Set, replace or remove one token of a block's attribute group, keeping the
/// rest of the group as written. `current` is the token's whole source range.
fn attribute_edit(
    doc: &Document,
    node: Node<'_>,
    current: Option<Range<usize>>,
    token: Option<&str>,
) -> Option<Edit> {
    let source = doc.source();
    let Some(attrs) = node.child(Kind::Attributes) else {
        let token = token?;
        let lead = lead_end(node);
        let at = source[..lead].trim_end_matches(['\r', '\n']).len();
        let marker_space = node.children().any(|child| {
            child.kind() == Kind::Markup && child.span().end == at && child.text().ends_with(' ')
        }) || node
            .child(Kind::LiteralNumber)
            .is_some_and(|child| child.span().end + 1 == at);
        let space = if marker_space { "" } else { " " };
        return Some((at..at, format!("{space}{{{token}}}")));
    };
    match (current, token) {
        (Some(current), Some(token)) => Some((current, token.into())),
        (None, Some(token)) => {
            let end = attrs.span().end - 1;
            Some((end..end, format!(" {token}")))
        }
        (Some(span), None) => {
            let group = attrs.span();
            let open = group.end - attrs.text().trim_start_matches(' ').len();
            let before = &source[open + 1..span.start];
            let after = &source[span.end..group.end - 1];
            let range = if before.trim().is_empty() && after.trim().is_empty() {
                group
            } else if before.trim().is_empty() {
                span.start..span.end + (after.len() - after.trim_start_matches([' ', '\t']).len())
            } else {
                open + 1 + before.trim_end_matches([' ', '\t']).len()..span.end
            };
            Some((range, String::new()))
        }
        (None, None) => None,
    }
}

/// Write what a line says about its look at its end, with the rest of its group
/// as it is.
pub(super) fn set_line_look(
    doc: &Document,
    node: Node<'_>,
    before: TextLook,
    after: TextLook,
) -> Option<Edit> {
    if before == after {
        return None;
    }
    let Some(attrs) = node.child(Kind::Attributes) else {
        return attribute_edit(doc, node, None, Some(&after.to_string()));
    };
    let end = attrs.span().end;
    let mut group = Group::read(doc.source(), Some(attrs), end..end);
    group.change(|token| match token.kind() {
        Kind::Color(_)
        | Kind::Font(_)
        | Kind::Size(_)
        | Kind::SmallCaps
        | Kind::Language(_)
        | Kind::NotBold => Token::Goes,
        _ => Token::Stays,
    });
    let after = after.to_string();
    Some(group.write((!after.is_empty()).then_some(after)))
}

/// What a line, a table's row or something that stands apart is given: a word of its group, and
/// its new value, or none to take it away.
pub type NewWord<'a> = (&'a str, Option<String>);

/// Gives the selected lines these words in their groups, with the text boxes and lines across
/// the page whose first line is selected, and leaves the others as they are. A box around lines
/// that is selected gets its colour and its border itself, and the lines in it do not.
pub fn set_words(doc: &Document, selections: &[Selection], words: &[NewWord<'_>]) -> Change {
    let is_box = |node: &Node<'_>| {
        let is_known = matches!(node.kind(), Kind::TextBox | Kind::HorizontalLine);
        let head = node
            .text()
            .trim_start()
            .find('\n')
            .unwrap_or(node.text().len());
        let start = node.span().start;
        is_known && touched(doc, &(start..start + head), selections)
    };
    let boxes = doc.nodes().filter(is_box);
    let around = doc.boxes().into_iter();
    let around: Vec<_> = around
        .filter(|one| touched(doc, &one.start.span(), selections))
        .collect();
    let is_free = |line: &Line<'_>| {
        let start = line.node.span().start;
        !around.iter().any(|one| one.span().contains(&start))
    };
    let of_box = words
        .iter()
        .filter(|(name, _)| matches!(*name, "fill" | "border"));
    let of_box: Vec<_> = of_box.cloned().collect();
    let around_edits = around
        .iter()
        .filter_map(|one| words_edit(doc, one.start, &of_box));
    let lines = selected_lines(doc, selections)
        .filter(has_group)
        .filter(is_free);
    let mut edits: Vec<_> = lines
        .map(|line| line.node)
        .chain(boxes)
        .filter_map(|node| words_edit(doc, node, words))
        .chain(around_edits)
        .collect();
    edits.sort_by_key(|(range, _)| range.start);
    Change::new(edits, selections)
}

/// The same for what starts at a place and is no line of text: `[text]`, `[line]`, `[contents]`, a
/// header, a picture among words.
pub fn set_words_of(doc: &Document, start: usize, words: &[NewWord<'_>]) -> Option<Edit> {
    let node = doc.nodes().find(|node| {
        let is_known = matches!(
            node.kind(),
            Kind::HorizontalLine | Kind::Picture | Kind::Contents
        );
        node.span().start == start && (node.is_apart() || is_known)
    })?;
    let mut edit = words_edit(doc, node, words)?;
    if node.kind() == Kind::Picture && node.child(Kind::Attributes).is_none() {
        // Its group stands right behind it.
        let end = node.span().end;
        edit = (end..end, edit.1.trim_start().into());
    }
    Some(edit)
}

fn words_edit(doc: &Document, node: Node<'_>, words: &[NewWord<'_>]) -> Option<Edit> {
    let source = doc.source();
    let attrs = node.child(Kind::Attributes);
    let written = |(name, value): &NewWord<'_>| Some(write_word(name, value.as_deref()?));
    let Some(attrs) = attrs else {
        let words: Vec<_> = words.iter().filter_map(written).collect();
        return (!words.is_empty())
            .then(|| attribute_edit(doc, node, None, Some(&words.join(" "))))?;
    };
    let mut group = Group::read(source, Some(attrs), attrs.span());
    let mut left: Vec<_> = words.iter().collect();
    group.change(|token| {
        // The value stands right after the name.
        let before = &source[attrs.span().start..token.span().end];
        let word = before.len() - token.text().len();
        let from = before[..word]
            .rfind([' ', '\t', '{'])
            .map_or(0, |at| at + 1);
        let name = before[from..].split('=').next().unwrap_or_default();
        match left.iter().position(|(new, _)| *new == name) {
            Some(at) => written(left.remove(at)).map_or(Token::Goes, Token::Is),
            None if words.iter().any(|(new, _)| *new == name) => Token::Goes,
            None => Token::Stays,
        }
    });
    let edit = group.write(left.into_iter().filter_map(written));
    (source[edit.0.clone()] != edit.1).then_some(edit)
}

pub(super) struct Item<'a> {
    pub node: Node<'a>,
    pub parent: Option<usize>,
    pub column: usize,
    pub content: usize,
}

pub(super) fn content_column(node: Node<'_>) -> usize {
    let start = node.span().start;
    let indent = indentation(node.text());
    let marker = node
        .child(Kind::LiteralNumber)
        .or_else(|| node.child(Kind::AutomaticNumber))
        .map_or(if node.kind() == Kind::Bullet { 2 } else { 0 }, |number| {
            number.span().end + 1 - start - indent.len()
        });
    columns(indent) + marker
}

pub(super) fn items(doc: &Document) -> Vec<Item<'_>> {
    let mut items: Vec<Item<'_>> = Vec::new();
    let mut ancestors: Vec<usize> = Vec::new();
    for node in doc.nodes().filter(|node| is_item(node.kind())) {
        let start = node.span().start;
        while ancestors
            .last()
            .is_some_and(|&index| items[index].node.span().end <= start)
        {
            ancestors.pop();
        }
        let indent = indentation(node.text());
        let column = columns(indent);
        let parent = ancestors.last().copied();
        ancestors.push(items.len());
        items.push(Item {
            node,
            parent,
            column,
            content: content_column(node),
        });
    }
    items
}

pub(super) fn shift_lines(source: &str, span: Range<usize>, amount: isize, edits: &mut Vec<Edit>) {
    let mut start = span.start;
    for line in source[span].split_inclusive('\n') {
        let indent = indentation(line);
        let width = columns(indent);
        if amount > 0 {
            edits.push((
                start + indent.len()..start + indent.len(),
                " ".repeat(amount as usize),
            ));
        } else {
            let target = width.saturating_sub(amount.unsigned_abs());
            let mut prefix = 0;
            let mut col = 0;
            for byte in indent.bytes() {
                let next = col + if byte == b'\t' { 4 - col % 4 } else { 1 };
                if next > target {
                    break;
                }
                col = next;
                prefix += 1;
            }
            replace(
                source,
                edits,
                start + prefix..start + indent.len(),
                " ".repeat(target - col),
            );
        }
        start += line.len();
    }
}

/// Move selected list items and their descendants one level.
pub fn indent(doc: &Document, selections: &[Selection], outdent: bool) -> Change {
    let source = doc.source();
    let items = items(doc);
    let mut edits = Vec::new();
    let mut covered = 0;
    let mut parents: Vec<_> = items.iter().map(|item| item.parent).collect();
    let mut new_parent = None;
    for (index, item) in items.iter().enumerate() {
        let span = item.node.span();
        if span.start < covered {
            continue;
        }
        if !touched(doc, &(span.start..lead_end(item.node)), selections) {
            new_parent = None;
            continue;
        }
        let (parent, column) = if outdent {
            let Some(parent) = item.parent else { continue };
            (items[parent].parent, items[parent].column)
        } else {
            // A preceding sibling must touch the item. A blank line ends a
            // list, and a sibling underneath another selected item moves with it.
            let previous = items[..index].iter().rposition(|sibling| {
                sibling.parent == item.parent && sibling.node.span().end == span.start
            });
            let Some(previous) = previous else { continue };
            let parent = new_parent.unwrap_or(previous);
            new_parent = Some(parent);
            (Some(parent), items[parent].content)
        };
        if column == item.column || !outdent && column < item.column {
            continue;
        }
        shift_lines(
            source,
            span.clone(),
            column as isize - item.column as isize,
            &mut edits,
        );
        parents[index] = parent;
        covered = span.end;
    }

    if !edits.is_empty() {
        let candidate = parse(&apply_to_span(source, doc.span(), &edits));
        let actual = self::items(&candidate);
        if actual.iter().map(|item| item.parent).ne(parents)
            || !visible_text(&candidate).eq(visible_text(doc))
        {
            return Change::new(Vec::new(), selections);
        }
    }
    Change::new(edits, selections)
}
