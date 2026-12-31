use super::footnote::{change_in_note, in_note};
use super::{Change, Edit, InlineState, InlineStyle, Selection, ToggleState, overlaps, relocate};
use crate::marks::{Emphasis, Part, STYLES, nest};
use crate::{Document, Kind, Node, Run, RunKind, Script, TextLook, TextRole, TextStyle, parse};
use std::ops::Range;

impl InlineStyle {
    pub(crate) fn from_kind(kind: Kind) -> Option<Self> {
        Some(match kind {
            Kind::Bold => Self::Bold,
            Kind::Italic => Self::Italic,
            Kind::Underline => Self::Underline,
            Kind::Strike => Self::Strike,
            Kind::Superscript => Self::Superscript,
            Kind::Subscript => Self::Subscript,
            Kind::Highlight => Self::Highlight,
            Kind::Code => Self::Code,
            _ => return None,
        })
    }

    /// What stands before and after the words.
    pub fn sign(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Underline => "__",
            Self::Strike => "~~",
            Self::Highlight => "==",
            Self::Superscript => "^",
            Self::Subscript => "~",
            Self::Code => "`",
        }
    }
}

impl From<TextStyle> for Emphasis {
    fn from(style: TextStyle) -> Self {
        let flags = [
            (style.bold, Self::BOLD),
            (style.italic, Self::ITALIC),
            (style.underline, Self::UNDERLINE),
            (style.strike, Self::STRIKE),
            (style.highlight, Self::HIGHLIGHT),
            (style.script == Script::Super, Self::SUPERSCRIPT),
            (style.script == Script::Sub, Self::SUBSCRIPT),
            (style.code, Self::CODE),
        ];
        let on = flags.into_iter().filter(|(is_on, _)| *is_on);
        on.fold(Self::NONE, |all, (_, one)| all | one)
    }
}

pub(super) fn inline_runs(block: Node<'_>) -> impl Iterator<Item = Run> + '_ {
    let mut clause_numbers = block
        .descendants()
        .filter(|node| node.kind() == Kind::LiteralNumber)
        .map(Node::span)
        .peekable();
    block.visible_runs().into_iter().filter(move |run| {
        while clause_numbers
            .next_if(|span| span.end <= run.source.start)
            .is_some()
        {}
        !clause_numbers
            .peek()
            .is_some_and(|span| span.contains(&run.source.start))
    })
}

/// Report the style flags shared by, or mixed across, the selected text.
pub fn inline_state(doc: &Document, selections: &[Selection]) -> InlineState {
    if let Some((_, state)) = in_note(doc, selections, inline_state) {
        return state;
    }
    let selections: Vec<_> = selections
        .iter()
        .filter(|s| s.valid(doc.source()))
        .copied()
        .collect();
    let ranges: Vec<_> = selections
        .iter()
        .map(|&s| word_or_selection(doc, s))
        .collect();
    let script_ranges: Vec<_> = selections
        .iter()
        .zip(&ranges)
        .map(|(&s, range)| script_at_caret(doc, s).unwrap_or_else(|| range.clone()))
        .collect();
    let state = states(doc, &ranges);
    let scripts = if ranges == script_ranges {
        state
    } else {
        states(doc, &script_ranges)
    };
    InlineState {
        bold: state(InlineStyle::Bold),
        italic: state(InlineStyle::Italic),
        underline: state(InlineStyle::Underline),
        strike: state(InlineStyle::Strike),
        superscript: scripts(InlineStyle::Superscript),
        subscript: scripts(InlineStyle::Subscript),
        highlight: state(InlineStyle::Highlight),
        code: state(InlineStyle::Code),
    }
}

fn states(
    doc: &Document,
    ranges: &[Range<usize>],
) -> impl Copy + Fn(InlineStyle) -> ToggleState + use<> {
    let mut any = Emphasis::NONE;
    let mut all = None;
    for block in doc.blocks().filter(|block| {
        ranges.iter().any(|range| {
            overlaps(range, &block.span())
                || (range.is_empty() && block.span().contains(&range.start))
        })
    }) {
        for run in inline_runs(block) {
            if let RunKind::Visible(style) = run.kind
                && ranges.iter().any(|range| {
                    if range.is_empty() {
                        run.source.contains(&range.start)
                    } else {
                        selected_content(doc.source(), range, &run.source)
                    }
                })
            {
                let flags = Emphasis::from(style);
                any |= flags;
                all = Some(all.unwrap_or(flags) & flags);
            }
        }
    }
    move |style: InlineStyle| {
        if all.unwrap_or_default().has(Emphasis::of(style)) {
            ToggleState::On
        } else if any.has(Emphasis::of(style)) {
            ToggleState::Mixed
        } else {
            ToggleState::Off
        }
    }
}

/// Remove the mark from a uniformly styled selection, or apply it to a
/// mixed or unstyled selection. Whitespace at delimiter edges stays outside.
/// A caret within a word targets that word. Otherwise the inserted pair is
/// pending markup for the editor to maintain.
pub fn toggle_inline(doc: &Document, selections: &[Selection], style: InlineStyle) -> Change {
    transform(doc, selections, Some(style))
}

/// Remove the styles and the look of the selected text, keeping links and blocks.
pub fn clear_formatting(doc: &Document, selections: &[Selection]) -> Change {
    let look = super::set_look(doc, selections, super::LookChange::Clear);
    if look.edits.is_empty() {
        return transform(doc, selections, None);
    }
    let doc = parse(&look.apply(doc.source()));
    let styles = transform(&doc, &look.selections, None);
    look.then(styles, doc.source())
}

pub(super) fn at_caret(doc: &Document, offset: usize) -> Option<Node<'_>> {
    doc.blocks().find(|block| {
        block.span().contains(&offset) || offset == doc.source().len() && block.span().end == offset
    })
}

fn script_at_caret(doc: &Document, selection: Selection) -> Option<Range<usize>> {
    let caret = selection.head;
    if caret != selection.anchor {
        return None;
    }
    // A script can begin or end inside a word (as in H~2~O). The caret
    // in the script targets that span rather than the surrounding word.
    at_caret(doc, caret)?
        .descendants()
        .filter(|node| {
            matches!(node.kind(), Kind::Superscript | Kind::Subscript)
                && node.span().start < caret
                && node.span().contains(&caret)
        })
        .last()
        .map(Node::span)
}

pub(super) fn word_or_selection(doc: &Document, selection: Selection) -> Range<usize> {
    let range = selection.range();
    if !range.is_empty() {
        return range;
    }
    // A word can cross a hidden style delimiter. Search the parsed text runs
    // up to the nearest visible non-word character on either side.
    let caret = range.start;
    let Some(mut block) = at_caret(doc, caret) else {
        return range;
    };
    if block.kind() == Kind::Table {
        let cell = block.descendants().find(|node| {
            matches!(node.kind(), Kind::Cell | Kind::HeaderCell)
                && node.span().start <= caret
                && caret <= node.span().end
        });
        let Some(cell) = cell else {
            return range;
        };
        block = cell;
    }
    let mut left = None;
    let mut right = None;
    for run in block.visible_runs() {
        let text = match run.kind {
            RunKind::Visible(style) => style.role == TextRole::Text,
            RunKind::Break => false,
            RunKind::Hidden => continue,
        };
        if !text {
            if run.source.end <= caret {
                left = None;
                continue;
            }
            break;
        }
        for (offset, ch) in doc.source()[run.source.clone()].char_indices() {
            let at = run.source.start + offset;
            let word = ch.is_alphanumeric() || ch == '_';
            if at < caret {
                if word {
                    left.get_or_insert(at);
                } else {
                    left = None;
                }
            } else if word {
                right = Some(at + ch.len_utf8());
            } else {
                return match (left, right) {
                    (Some(start), Some(end)) => start..end,
                    _ => range,
                };
            }
        }
    }
    match (left, right) {
        (Some(start), Some(end)) => start..end,
        _ => range,
    }
}

#[derive(Clone, Copy)]
enum Action {
    Add(InlineStyle),
    Remove(InlineStyle),
    Clear,
}

impl Action {
    fn apply(self, before: Emphasis) -> Emphasis {
        match self {
            Self::Add(style) => before.with(Emphasis::of(style)),
            Self::Remove(style) => before - Emphasis::of(style),
            Self::Clear => Emphasis::NONE,
        }
    }
}

fn transform(doc: &Document, selections: &[Selection], style: Option<InlineStyle>) -> Change {
    let command = |note: &Document, selections: &[Selection]| transform(note, selections, style);
    if let Some(change) = change_in_note(doc, selections, command) {
        return change;
    }
    let source = doc.source();
    let mut pending = Vec::new();
    let mut requests = Vec::new();
    let mut before_closer = Vec::new();
    for (index, &selection) in selections.iter().enumerate() {
        if !selection.valid(source) {
            continue;
        }
        let range = if matches!(
            style,
            Some(InlineStyle::Superscript | InlineStyle::Subscript)
        ) {
            script_at_caret(doc, selection)
        } else {
            None
        }
        .inspect(|script| {
            if selection.head + 1 == script.end {
                before_closer.push(index);
            }
        })
        .unwrap_or_else(|| word_or_selection(doc, selection));
        if range.is_empty() {
            if let Some(style) = style
                && at_caret(doc, range.start)
                    .is_none_or(|node| matches!(node.kind(), Kind::Blank) || editable(node.kind()))
            {
                pending.push((range.start, style.sign()));
            }
            continue;
        }
        let action = match style {
            None => Action::Clear,
            Some(style) if uniformly_styled(doc, &range, style) => Action::Remove(style),
            Some(style) => Action::Add(style),
        };
        requests.push((range, action));
    }

    let mut edits = Vec::new();
    for block in doc.blocks().filter(|block| editable(block.kind())) {
        let requests: Vec<_> = requests
            .iter()
            .filter(|(range, _)| overlaps(range, &block.span()))
            .collect();
        if !requests.is_empty() {
            edits.extend(rewrite(doc.source(), block, &requests));
        }
    }
    let mut actual_pending = Vec::new();
    for (at, delimiter) in pending {
        if edits
            .iter()
            .any(|(span, _)| span.start <= at && at <= span.end)
        {
            continue;
        }
        actual_pending.push(at);
        edits.push((at..at, delimiter.repeat(2)));
    }

    let mut change = Change::new(edits, selections);
    for index in before_closer {
        let offset = relocate(&change.edits, selections[index].head, false);
        change.selections[index] = selections[index].with_range(offset..offset);
    }
    if let Some(style) = style {
        let width = style.sign().len();
        for (old, new) in selections.iter().zip(&mut change.selections) {
            if old.anchor == old.head && actual_pending.contains(&old.head) {
                let offset = relocate(&change.edits, old.head, false) + width;
                *new = old.with_range(offset..offset);
            }
        }
    }
    change
}

fn uniformly_styled(doc: &Document, range: &Range<usize>, target: InlineStyle) -> bool {
    let mut content = false;
    for block in doc.blocks().filter(|block| overlaps(range, &block.span())) {
        for run in inline_runs(block) {
            if let RunKind::Visible(style) = run.kind
                && selected_content(doc.source(), range, &run.source)
            {
                if !Emphasis::from(style).has(Emphasis::of(target)) {
                    return false;
                }
                content = true;
            }
        }
    }
    content
}

fn selected_content(source: &str, selection: &Range<usize>, run: &Range<usize>) -> bool {
    let start = run.start.max(selection.start);
    let end = run.end.min(selection.end);
    start < end && source[start..end].chars().any(|ch| !ch.is_whitespace())
}

pub(super) fn editable(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Paragraph
            | Kind::Heading(_)
            | Kind::Bullet
            | Kind::Clause
            | Kind::Quote
            | Kind::Table
            | Kind::HeaderRow
            | Kind::Row
            | Kind::HeaderCell
            | Kind::Cell
    )
}

/// The marks that are open at a place, the outer ones first.
#[derive(Clone, Copy)]
struct Stack {
    entries: [InlineStyle; STYLES.len()],
    len: usize,
}

impl Default for Stack {
    fn default() -> Self {
        Self {
            entries: STYLES,
            len: 0,
        }
    }
}

impl Stack {
    fn iter(&self) -> impl DoubleEndedIterator<Item = InlineStyle> + ExactSizeIterator + '_ {
        self.entries[..self.len].iter().copied()
    }

    fn push(&mut self, style: InlineStyle) {
        self.entries[self.len] = style;
        self.len += 1;
    }

    fn emphasis(&self) -> Emphasis {
        self.iter()
            .fold(Emphasis::NONE, |all, style| all.with(Emphasis::of(style)))
    }

    fn common(self, other: Self) -> usize {
        self.iter()
            .zip(other.iter())
            .take_while(|(a, b)| a == b)
            .count()
    }
}

enum Content {
    Text(char),
    /// What a link or a piece shows, between the marks around it.
    Container(Range<usize>, Vec<Piece>),
    Atom(Range<usize>),
    Trivia,
    ClauseEscape,
    Boundary,
}

struct Piece {
    span: Range<usize>,
    stack: Stack,
    wanted: Emphasis,
    /// The marks of the source that open here.
    opens: Emphasis,
    /// Those that close before it and open again.
    reopens: Emphasis,
    output: Stack,
    content: Content,
}

impl Piece {
    /// What it has, or all the words in it.
    fn all_over(&self) -> Emphasis {
        let Content::Container(_, label) = &self.content else {
            return self.wanted;
        };
        let mut words = label.iter().filter(|piece| !piece.whitespace()).peekable();
        match words.peek() {
            Some(_) => self.wanted | words.fold(MOVABLE, |all, piece| all & piece.all_over()),
            None => self.wanted,
        }
    }

    fn is_changed(&self) -> bool {
        self.wanted != self.stack.emphasis()
            || matches!(&self.content, Content::Container(_, label)
                if label.iter().any(Self::is_changed))
    }

    fn visible(&self) -> Range<usize> {
        match &self.content {
            Content::Boundary | Content::Trivia | Content::ClauseEscape => {
                self.span.end..self.span.end
            }
            Content::Atom(span) => span.clone(),
            Content::Text(ch) => self.span.end - ch.len_utf8()..self.span.end,
            Content::Container(_, label) => {
                label.first().unwrap().visible().start..label.last().unwrap().visible().end
            }
        }
    }

    fn whitespace(&self) -> bool {
        matches!(self.content, Content::Trivia)
            || matches!(self.content, Content::Text(ch) if ch.is_whitespace())
    }
}

fn piece(pieces: &mut Vec<Piece>, span: Range<usize>, stack: Stack, content: Content) {
    pieces.push(Piece {
        span,
        stack,
        wanted: stack.emphasis(),
        opens: Emphasis::NONE,
        reopens: Emphasis::NONE,
        output: Stack::default(),
        content,
    });
}

fn collect_block(pieces: &mut Vec<Piece>, root: Node<'_>) {
    let mut blocks = vec![(root.children(), root.span().end)];
    boundary(pieces, root.span().start);
    while let Some((children, end)) = blocks.last_mut() {
        match children.next() {
            Some(child) if editable(child.kind()) => {
                boundary(pieces, child.span().start);
                blocks.push((child.children(), child.span().end));
            }
            Some(child) => collect(pieces, child, Stack::default()),
            None => {
                boundary(pieces, *end);
                blocks.pop();
            }
        }
    }
}

fn boundary(pieces: &mut Vec<Piece>, at: usize) {
    piece(pieces, at..at, Stack::default(), Content::Boundary);
}

fn collect(pieces: &mut Vec<Piece>, node: Node<'_>, stack: Stack) {
    if let Some(style) = InlineStyle::from_kind(node.kind()) {
        let mut inside = stack;
        inside.push(style);
        let mut children = node.children();
        children.next();
        let mut children: Vec<_> = children.collect();
        children.pop();
        let start = pieces.len();
        for child in children {
            collect(pieces, child, inside);
        }
        if let Some(first) = pieces.get_mut(start) {
            first.opens |= Emphasis::of(style);
        }
        return;
    }
    match node.kind() {
        Kind::Text | Kind::CodeText => {
            for (offset, ch) in node.text().char_indices() {
                let start = node.span().start + offset;
                piece(
                    pieces,
                    start..start + ch.len_utf8(),
                    stack,
                    Content::Text(ch),
                );
            }
        }
        Kind::Escape => piece(
            pieces,
            node.span(),
            stack,
            Content::Text(node.text().chars().last().unwrap()),
        ),
        Kind::ClauseEscape => piece(pieces, node.span(), stack, Content::ClauseEscape),
        Kind::Markup => piece(pieces, node.span(), stack, Content::Trivia),
        Kind::Link | Kind::CrossReference if node.child(Kind::LinkText).is_some() => {
            let label = node.child(Kind::LinkText).unwrap();
            let mut inside = Vec::new();
            for child in label.children() {
                collect(&mut inside, child, Stack::default());
            }
            piece(
                pieces,
                node.span(),
                stack,
                Content::Container(label.span(), inside),
            );
        }
        Kind::Styled if node.children().nth(2).is_some() => {
            let mut children: Vec<_> = node.children().skip(1).collect();
            let end = children.pop().unwrap().span().start;
            let start = children[0].span().start;
            let mut inside = Vec::new();
            for child in children {
                collect(&mut inside, child, Stack::default());
            }
            piece(
                pieces,
                node.span(),
                stack,
                Content::Container(start..end, inside),
            );
        }
        Kind::Styled => piece(pieces, node.span(), stack, Content::Trivia),
        Kind::Field | Kind::Formula => {
            let span = node.children().nth(1).unwrap().span();
            piece(pieces, node.span(), stack, Content::Atom(span));
        }
        Kind::RecordValue => {
            let span = node.span();
            let inside = span.start + 2..span.end - 2;
            piece(pieces, span, stack, Content::Atom(inside));
        }
        Kind::Autolink | Kind::Footnote | Kind::Picture => {
            piece(pieces, node.span(), stack, Content::Atom(node.span()))
        }
        _ => piece(pieces, node.span(), stack, Content::Boundary),
    }
}

fn mark(pieces: &mut [Piece], requests: &[&(Range<usize>, Action)], inherited: Emphasis) -> bool {
    let mut changed = false;
    for entry in pieces {
        let visible = entry.visible();
        if visible.is_empty() {
            continue;
        }
        entry.wanted = inherited.with(entry.wanted);
        if let Content::Container(_, label) = &mut entry.content {
            changed |= mark(label, requests, entry.wanted);
            // What all of it still has can stay around it.
            for child in label.iter() {
                if !child.visible().is_empty() {
                    entry.wanted = entry.wanted & child.wanted;
                }
            }
            for child in label {
                child.wanted = child.wanted - entry.wanted;
            }
        } else {
            let before = entry.wanted;
            for (range, action) in requests.iter().copied() {
                if range.start <= visible.start && visible.end <= range.end {
                    let has = |one| !(entry.wanted & one).is_none();
                    let is_kept = match (&entry.content, action) {
                        (Content::Atom(_), Action::Add(InlineStyle::Code)) => true,
                        (
                            Content::Text(ch),
                            Action::Add(InlineStyle::Superscript | InlineStyle::Subscript),
                        ) => *ch == '\r' || ch.is_whitespace() && has(Emphasis::CODE),
                        (Content::Text(ch), Action::Add(InlineStyle::Code)) => {
                            ch.is_whitespace() && has(Emphasis::SCRIPTS)
                        }
                        _ => false,
                    };
                    if !is_kept {
                        entry.wanted = action.apply(entry.wanted);
                    }
                }
            }
            changed |= entry.wanted != before;
        }
    }
    changed
}

/// Leave out the marks of a style that the text at an offset has on its own.
fn keep_header_weight(pieces: &mut [Piece], own: &impl Fn(usize) -> Emphasis) {
    for entry in pieces {
        entry.wanted = entry.wanted - (own(entry.span.start) - entry.stack.emphasis());
        if let Content::Container(_, label) = &mut entry.content {
            keep_header_weight(label, own);
        }
    }
}

fn trim(pieces: &mut [Piece]) {
    // Structural prefixes between physical lines can sit inside any span
    // that crosses the break. They do not carry a projected style themselves.
    let mut before = Emphasis::NONE;
    for entry in pieces.iter_mut() {
        if matches!(entry.content, Content::Trivia) {
            entry.wanted = before;
        }
        before = entry.wanted;
    }
    let mut after = Emphasis::NONE;
    for entry in pieces.iter_mut().rev() {
        if matches!(entry.content, Content::Trivia) {
            entry.wanted = entry.wanted & after;
        }
        after = entry.wanted;
    }
    for entry in pieces.iter_mut() {
        if let Content::Container(_, label) = &mut entry.content {
            trim(label);
        }
    }
}

/// The marks that can stand inside a link as well as around it.
const MOVABLE: Emphasis = Emphasis::ALL.minus(Emphasis::SCRIPTS).minus(Emphasis::CODE);

/// Which words with marks get them in their order.
#[derive(Clone, Copy)]
enum Scope<'a> {
    /// Those that change.
    Changed,
    /// Those in one of these ranges.
    In(&'a [Range<usize>]),
    All,
}

/// Puts the marks of the words in their order. The words in between keep their spelling.
fn schedule(pieces: &mut [Piece], scope: Scope<'_>) {
    let mut start = 0;
    while start < pieces.len() {
        let end = start + words_with_marks(&pieces[start..]);
        let words = &mut pieces[start..end];
        let is_changed = words.iter().any(Piece::is_changed);
        let is_in = match scope {
            Scope::All => true,
            Scope::Changed => is_changed,
            Scope::In(ranges) => {
                let from = words[0].visible().start;
                let to = words[words.len() - 1].visible().end;
                let holds = |range: &Range<usize>| range.start <= from && to <= range.end;
                ranges.iter().any(holds)
            }
        };
        if is_in {
            put_in_order(words);
        } else {
            for piece in words.iter_mut() {
                (piece.output, piece.reopens) = (piece.stack, piece.opens);
            }
        }
        for piece in words {
            if let Content::Container(_, label) = &mut piece.content {
                schedule(label, scope);
            }
        }
        start = end;
    }
}

/// How many pieces go with the first one: up to a word without marks, or to a space between words
/// that have none in common.
fn words_with_marks(pieces: &[Piece]) -> usize {
    let has_marks = |piece: &Piece| !piece.all_over().is_none() || piece.stack.len > 0;
    let mut at = 0;
    if !has_marks(&pieces[0]) {
        return pieces.iter().take_while(|piece| !has_marks(piece)).count();
    }
    while at < pieces.len() {
        let rest = pieces[at..].iter();
        let spaces = rest.take_while(|piece| piece.whitespace()).count();
        let next = at + spaces;
        let Some(after) = pieces.get(next) else {
            return next;
        };
        let goes_on = pieces[at..next].iter().any(has_marks)
            || at > 0
                && !(pieces[at - 1].all_over()
                    & after.all_over()
                    & (Emphasis::BOLD | Emphasis::ITALIC))
                    .is_none();
        if !has_marks(after) || spaces > 0 && at > 0 && !goes_on {
            return if at == 0 { next } else { at };
        }
        at = next + 1;
    }
    at
}

fn put_in_order(words: &mut [Piece]) {
    // What a link or a piece of text has all over goes on over it, if the words beside it have it.
    fn lift(pieces: &mut [Piece]) {
        for piece in pieces {
            let all = piece.all_over();
            piece.wanted = all;
            if let Content::Container(_, label) = &mut piece.content {
                for piece in label.iter_mut() {
                    piece.wanted = piece.all_over() - all;
                }
                lift(label);
            }
        }
    }
    lift(words);
    let parts: Vec<_> = words
        .iter()
        .map(|piece| Part {
            emphasis: piece.wanted,
            is_space: piece.whitespace(),
        })
        .collect();
    for piece in words.iter_mut() {
        (piece.output, piece.reopens) = (Stack::default(), Emphasis::NONE);
    }
    for (run, style) in nest(&parts) {
        let one = Emphasis::of(style);
        if run.len() == 1
            && MOVABLE.has(one)
            && let Content::Container(_, label) = &mut words[run.start].content
        {
            // Around the same words it stands inside.
            for piece in label {
                piece.wanted |= one;
            }
            continue;
        }
        for piece in &mut words[run] {
            piece.output.push(style);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Visible {
    pub(super) ch: char,
    flags: Emphasis,
    link: bool,
    pub(super) role: TextRole,
    look: TextLook,
}

impl Visible {
    /// Without what a link takes away or gives.
    pub(super) fn unlinked(self) -> Self {
        Self {
            link: false,
            look: TextLook::default(),
            ..self
        }
    }
}

pub(super) fn visible_text(doc: &Document) -> impl Iterator<Item = Visible> + '_ {
    doc.blocks().flat_map(projected_chars)
}

pub(super) fn projected_chars(node: Node<'_>) -> impl Iterator<Item = Visible> + '_ {
    node.visible_runs().into_iter().flat_map(move |run| {
        let style = match run.kind {
            RunKind::Visible(style) => Some(style),
            RunKind::Break | RunKind::Hidden => None,
        };
        node.source[run.source].chars().filter_map(move |ch| {
            style.map(|style| Visible {
                ch,
                flags: Emphasis::from(style),
                link: style.link,
                role: style.role,
                look: style.look,
            })
        })
    })
}

fn expected_flags(
    pieces: &[Piece],
    inherited: Emphasis,
    flags: &mut Vec<(Range<usize>, Emphasis)>,
) {
    for entry in pieces {
        match &entry.content {
            Content::Container(_, label) => {
                expected_flags(label, inherited.with(entry.output.emphasis()), flags)
            }
            _ => {
                let visible = entry.visible();
                if !visible.is_empty() {
                    flags.push((visible, inherited.with(entry.output.emphasis())));
                }
            }
        }
    }
}

fn rewrite(source: &str, block: Node<'_>, requests: &[&(Range<usize>, Action)]) -> Vec<Edit> {
    let mut pieces = Vec::new();
    collect_block(&mut pieces, block);
    if !mark(&mut pieces, requests, Emphasis::NONE) {
        return Vec::new();
    }
    let edits = write(source, block, pieces, &[Scope::Changed, Scope::All]);
    edits.unwrap_or_default()
}

/// Puts the marks around the words in these ranges in their order, where they are not.
pub fn order_marks(doc: &Document, ranges: &[Range<usize>]) -> Vec<Edit> {
    let mut edits = Vec::new();
    let has_marks = |node: Node<'_>| InlineStyle::from_kind(node.kind()).is_some();
    for block in doc.blocks().filter(|block| editable(block.kind())) {
        if !ranges.iter().any(|range| overlaps(range, &block.span()))
            || !block.descendants().any(has_marks)
        {
            continue;
        }
        let mut pieces = Vec::new();
        collect_block(&mut pieces, block);
        mark(&mut pieces, &[], Emphasis::NONE);
        edits.extend(write(doc.source(), block, pieces, &[Scope::In(ranges)]).unwrap_or_default());
    }
    let is_in = |(span, _): &Edit| {
        let holds = |range: &Range<usize>| range.start <= span.start && span.end <= range.end;
        ranges.iter().any(holds)
    };
    match edits.iter().all(is_in) {
        true => edits,
        false => Vec::new(),
    }
}

/// The edits that give the pieces what they want, in the first of these ways that reads as that.
fn write(
    source: &str,
    block: Node<'_>,
    mut pieces: Vec<Piece>,
    ways: &[Scope<'_>],
) -> Option<Vec<Edit>> {
    // A header cell is bold by itself.
    let headers: Vec<_> = block
        .descendants()
        .filter(|node| node.kind() == Kind::HeaderCell)
        .map(Node::span)
        .collect();
    let own = |at| {
        if headers.iter().any(|span| span.contains(&at)) {
            Emphasis::BOLD
        } else {
            Emphasis::NONE
        }
    };
    keep_header_weight(&mut pieces, &own);
    trim(&mut pieces);

    for scope in ways {
        schedule(&mut pieces, *scope);
        let mut flags = Vec::new();
        expected_flags(&pieces, Emphasis::NONE, &mut flags);
        let mut flags = flags.into_iter().peekable();
        let mut expected = Vec::new();
        for run in block.visible_runs() {
            if let RunKind::Visible(style) = run.kind {
                let before = Emphasis::from(style);
                for (offset, ch) in source[run.source.clone()].char_indices() {
                    let at = run.source.start + offset;
                    while flags.peek().is_some_and(|(span, _)| span.end <= at) {
                        flags.next();
                    }
                    let after = flags
                        .peek()
                        .filter(|(span, _)| span.contains(&at))
                        .map_or(before, |(_, flags)| *flags | own(at));
                    expected.push(Visible {
                        ch,
                        flags: after,
                        link: style.link,
                        role: style.role,
                        look: style.look,
                    });
                }
            }
        }
        let matches = |edits: &[Edit]| {
            let mut candidate = block.text().to_owned();
            for (span, text) in edits.iter().rev() {
                candidate.replace_range(
                    span.start - block.span().start..span.end - block.span().start,
                    text,
                );
            }
            visible_text(&parse(&candidate)).eq(expected.iter().copied())
        };
        for escape in [false, true] {
            let mut writer = Writer::new(source, block.span().start);
            render(&pieces, &mut writer, escape, Emphasis::NONE);
            writer.copy(block.span().end..block.span().end);
            if writer.edits.is_empty() {
                return Some(Vec::new());
            }
            if matches(&writer.edits) {
                for (edit, offset) in writer.escapes.into_iter().rev() {
                    writer.edits[edit].1.remove(offset);
                    if !matches(&writer.edits) {
                        writer.edits[edit].1.insert(offset, '\\');
                    }
                }
                writer
                    .edits
                    .retain(|(span, text)| source[span.clone()] != *text);
                return Some(writer.edits);
            }
        }
    }
    None
}

struct Writer<'a> {
    source: &'a str,
    at: usize,
    insert: String,
    edits: Vec<Edit>,
    escapes: Vec<(usize, usize)>,
    inserted_escapes: Vec<usize>,
}

impl<'a> Writer<'a> {
    fn new(source: &'a str, at: usize) -> Self {
        Self {
            source,
            at,
            insert: String::new(),
            edits: Vec::new(),
            escapes: Vec::new(),
            inserted_escapes: Vec::new(),
        }
    }

    fn copy(&mut self, span: Range<usize>) {
        let old = &self.source[self.at..span.start];
        if old != self.insert {
            let prefix = old
                .bytes()
                .zip(self.insert.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let suffix = old[prefix..]
                .bytes()
                .rev()
                .zip(self.insert[prefix..].bytes().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let end = self.insert.len() - suffix;
            self.escapes.extend(
                self.inserted_escapes
                    .iter()
                    .copied()
                    .filter(|offset| (prefix..end).contains(offset))
                    .map(|offset| (self.edits.len(), offset - prefix)),
            );
            self.edits.push((
                self.at + prefix..span.start - suffix,
                self.insert[prefix..self.insert.len() - suffix].into(),
            ));
        }
        self.insert.clear();
        self.inserted_escapes.clear();
        self.at = span.end;
    }
}

fn render(pieces: &[Piece], writer: &mut Writer<'_>, escape: bool, inherited: Emphasis) {
    let mut current = Stack::default();
    for (index, entry) in pieces.iter().enumerate() {
        let desired = entry.output;
        let mut common = current
            .iter()
            .take(current.common(desired))
            .take_while(|style| !entry.reopens.has(Emphasis::of(*style)))
            .count();
        let code = desired.emphasis().has(Emphasis::CODE);
        if code
            && common == desired.len
            && matches!(entry.content, Content::Text('`'))
            && index > 0
            && !pieces[index - 1].whitespace()
        {
            // Escapes are literal inside code. Put a backtick that would
            // close the span at the start of a new span, where it is literal.
            common -= 1;
        }
        for style in current.iter().skip(common).rev() {
            writer.insert.push_str(style.sign());
        }
        for style in desired.iter().skip(common) {
            writer.insert.push_str(style.sign());
        }
        current = desired;

        match &entry.content {
            Content::Text(ch) => {
                let visible = entry.visible();
                let marker = matches!(
                    ch,
                    '*' | '_'
                        | '~'
                        | '^'
                        | '='
                        | '`'
                        | '\\'
                        | '['
                        | ']'
                        | '{'
                        | '<'
                        | '!'
                        | '#'
                        | '>'
                        | '-'
                );
                let script_space = !code
                    && ch.is_whitespace()
                    && !(inherited.with(desired.emphasis()) & Emphasis::SCRIPTS).is_none();
                if !code
                    && entry.span.start < visible.start
                    && (!ch.is_whitespace() || script_space)
                {
                    writer.copy(entry.span.clone());
                } else {
                    if script_space {
                        writer.insert.push('\\');
                    } else if !code && escape && marker {
                        writer.inserted_escapes.push(writer.insert.len());
                        writer.insert.push('\\');
                    }
                    writer.copy(visible);
                }
            }
            Content::Container(label_span, children) => {
                writer.copy(entry.span.start..label_span.start);
                render(children, writer, escape, inherited.with(desired.emphasis()));
                writer.copy(label_span.end..entry.span.end);
            }
            Content::ClauseEscape
                if pieces
                    .get(index + 1)
                    .is_some_and(|next| next.output.len > 0) =>
            {
                // Styling interrupts the number token, so the guard is no
                // longer necessary and would otherwise become visible.
            }
            _ => writer.copy(entry.span.clone()),
        }
    }
    for style in current.iter().rev() {
        writer.insert.push_str(style.sign());
    }
}
