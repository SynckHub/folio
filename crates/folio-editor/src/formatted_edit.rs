mod lines;

use std::{borrow::Cow, ops::Range, sync::Arc};

use crate::buffer::normalize_newlines;
use folio_format::{Kind, Node, Number, commands};
use gpui_kit::*;

use crate::{
    EditKind, Editor, Selection,
    projection::{Block, Projection, TableCell, TableRow},
};
use lines::{
    Fill, Joins, TextLine, can_join_next, clear_between, drop_escapes, drop_orphans, escapes,
    visible,
};

type Edit = (Range<usize>, String);

fn own_cells(row: &TableRow) -> impl DoubleEndedIterator<Item = &TableCell> {
    row.cells.iter().filter(|cell| cell.above.is_none())
}

impl Editor {
    pub(crate) fn formatted_step(&self, offset: usize, forward: bool, word: bool) -> Option<usize> {
        let options = self.formatted.as_ref()?;
        let projection = self.projection.as_ref()?.borrow();
        if let Some(cell) = projection.cell_at(offset, options.show_markup)
            && let Some(at) = cell.step(offset, forward, word)
        {
            return Some(at);
        }
        let (id, block) = projection.at(offset, options.show_markup);
        if let Some(table) = &block.table {
            let target = if forward {
                own_cells(table).find(|cell| cell.span.start > offset)
            } else {
                own_cells(table).rfind(|cell| cell.span.end < offset)
            };
            if let Some(target) = target {
                return Some(target.block.source_at(if forward {
                    0
                } else {
                    target.block.text.len()
                }));
            }
        } else if let Some(offset) = block.step(offset, forward, word) {
            return Some(offset);
        }
        let count = projection.blocks(id.root, options.show_markup).len();
        let next = projection.adjacent_root(id, count, forward).map(|root| {
            let blocks = projection.blocks(root, options.show_markup);
            let id = projection.next_id(id, count, forward, blocks.len());
            let next = &blocks[id.part];
            let next = match &next.table {
                None => next,
                Some(table) => {
                    let mut own = own_cells(table);
                    match if forward { own.next() } else { own.next_back() } {
                        Some(cell) => &cell.block,
                        // Every cell of this row is joined to the one above.
                        None => {
                            return Err(if forward {
                                next.source.end - 1
                            } else {
                                next.source.start
                            });
                        }
                    }
                }
            };
            Ok(next.source_at(if forward {
                next.prefix_end
            } else {
                next.text.len()
            }))
        });
        let next = match next {
            Some(Err(row)) => {
                drop(projection);
                return self.formatted_step(row, forward, word);
            }
            next => next.map(Result::unwrap),
        };
        Some(next.unwrap_or_else(|| {
            projection.cell_at(offset, options.show_markup).map_or_else(
                || block.source_at(block.display_at(offset)),
                |cell| cell.source_at(cell.display_at(offset)),
            )
        }))
    }

    pub(crate) fn canonical_offset(&self, offset: usize) -> usize {
        let Some(options) = &self.formatted else {
            return offset;
        };
        let projection = self.projection.as_ref().unwrap().borrow();
        let offset = projection.home(offset);
        if in_empty_piece(&projection, offset) {
            return offset;
        }
        let block = projection
            .cell_at(offset, options.show_markup)
            .unwrap_or_else(|| projection.at(offset, options.show_markup).1);
        let display = block.display_at(offset);
        block.source_at(display)
    }

    pub(crate) fn formatted_paragraph_edge(&self, offset: usize, forward: bool) -> Option<usize> {
        let options = self.formatted.as_ref()?;
        let edge = |at| {
            let projection = self.projection.as_ref().unwrap().borrow();
            let block = projection
                .cell_at(at, options.show_markup)
                .unwrap_or_else(|| projection.at(at, options.show_markup).1);
            block.source_at(if forward {
                block.text.len()
            } else {
                block.prefix_end
            })
        };
        let current = edge(offset);
        if current == offset {
            self.formatted_step(current, forward, false).map(edge)
        } else {
            Some(current)
        }
    }

    pub(crate) fn backspace_item(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let selections = self.selections();
        let [selection] = selections.as_slice() else {
            return false;
        };
        if !selection.range().is_empty()
            || self
                .formatted
                .as_ref()
                .is_none_or(|options| options.show_markup)
        {
            return false;
        }
        let edit = {
            let projection = self.projection.as_ref().unwrap().borrow();
            let (_, block) = projection.at(selection.head, false);
            let start = block.source_at(block.prefix_end);
            if selection.head != start || !matches!(block.kind, Kind::Bullet | Kind::Clause) {
                return false;
            }
            let raw = &projection.syntax.source()[block.source.clone()];
            let lead = raw.trim_start_matches([' ', '\t']);
            let marker_start = block.source.start + raw.len() - lead.len();
            // The first visible caret can sit after an opening inline delimiter.
            // Count the item marker itself, leaving the inline syntax in place.
            let len = match block.kind {
                Kind::Bullet if lead.starts_with("- #. ") => 5,
                Kind::Bullet => 2,
                Kind::Clause if lead.starts_with("#. ") => 3,
                // A literal number is visible and has an ordinary text caret.
                _ => return false,
            };
            let marker_end = marker_start + len;
            marker_start..marker_end
        };
        let caret = Selection::caret(selection.head - edit.len());
        self.apply_edits(
            vec![(edit, String::new())],
            vec![caret],
            EditKind::Command,
            window,
            cx,
        );
        true
    }

    pub(crate) fn replace_visible(
        &mut self,
        selections: Vec<Selection>,
        input: &str,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.replace_in_table(
            selections.clone(),
            input,
            crate::table::CellInput::Typed,
            kind,
            window,
            cx,
        ) {
            return;
        }
        let Some(options) = &self.formatted else {
            self.replace(selections, input, kind, window, cx);
            return;
        };
        if self.selected_figure().is_some() && selections == [self.document.primary()] {
            self.replace(selections, input, kind, window, cx);
            return;
        }
        let selections: Vec<_> = selections
            .into_iter()
            .map(|selection| {
                let range = selection.range();
                if range.is_empty() {
                    Selection::caret(self.canonical_offset(selection.head))
                } else if !input.is_empty()
                    && self
                        .divider_at(range.end)
                        .is_some_and(|line| line.start == range.end)
                {
                    // Keep the divider on its own line below the new text.
                    Selection {
                        anchor: range.start,
                        head: range.end - 1,
                    }
                } else {
                    selection
                }
            })
            .collect();
        if !input.is_empty()
            && let [selection] = selections.as_slice()
            && selection.range().is_empty()
            && let Some(at) = self.after_divider(selection.head)
        {
            let indent = self.held_indent(selection.head);
            let text = match input.strip_prefix('\n') {
                Some(line) => format!("\n{indent}{line}"),
                None => format!("\n{indent}{input}"),
            };
            self.replace(vec![Selection::caret(at)], &text, kind, window, cx);
            return;
        }
        let projection = self.projection.as_ref().unwrap().borrow();
        let plain = options.show_markup
            || selections.iter().all(|selection| {
                selection.range().is_empty() && escapes(&projection, &selection.range()).is_empty()
            });
        drop(projection);
        if plain {
            self.replace(selections, input, kind, window, cx);
            return;
        }
        let input = normalize_newlines(Cow::Borrowed(input));
        let (edits, after) = {
            let projection = self.projection.as_ref().unwrap().borrow();
            visible_edit(&projection, &selections, &input, goes_on(kind))
        };
        self.apply_edits(edits, after, kind, window, cx);
    }

    /// Replaces words that marks stand between, such as those of bold, in a single undo
    /// transaction. The new ones look as the first of the old ones, and the marks of other words
    /// stay.
    pub fn replace_through_marks(
        &mut self,
        ranges: &[Range<usize>],
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selections: Vec<_> = ranges
            .iter()
            .map(|range| Selection {
                anchor: range.start,
                head: range.end,
            })
            .collect();
        let input = normalize_newlines(Cow::Borrowed(text));
        let document = folio_format::parse(&self.snapshot().text());
        let projection = Projection::from_document(document);
        let (edits, after) = visible_edit(&projection, &selections, &input, false);
        if let Some(reason) = self.verify_cell_edits(&edits) {
            cx.emit(crate::EditorEvent::TableRefused(reason));
            return false;
        }
        if let [_] = ranges {
            self.apply_validated_edits(edits, after, EditKind::Command, window, cx);
        } else {
            let old = self.selections();
            let edits = self.document.edit_around(edits);
            self.vertical_goal.clear();
            self.changed(old, edits, false, window, cx);
        }
        true
    }

    /// The line at `offset` when it is a page break, horizontal line or
    /// contents list in Rich Text, which hold no text of their own.
    fn divider_at(&self, offset: usize) -> Option<Range<usize>> {
        self.formatted
            .as_ref()
            .filter(|options| !options.show_markup)?;
        let projection = self.projection.as_ref()?.borrow();
        let (_, block) = projection.at(offset, false);
        is_divider(block.kind).then_some(block.source)
    }

    /// Text typed on a divider starts a line after it.
    pub(crate) fn after_divider(&self, offset: usize) -> Option<usize> {
        let line = self.divider_at(offset)?;
        let projection = self.projection.as_ref()?.borrow();
        Some(line_end(projection.syntax.source(), &line))
    }

    /// What a new line starts with after the divider at `offset`: what the lines start with that
    /// it holds, or what it starts with itself, as in an item.
    pub(crate) fn held_indent(&self, offset: usize) -> String {
        let projection = self.projection.as_ref().unwrap().borrow();
        let source = projection.syntax.source();
        let (_, block) = projection.at(offset, false);
        if is_head(block.kind) {
            return own_indent(source, &block);
        }
        let line = &source[block.source];
        let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
        line[..lead].to_owned()
    }

    /// Whether Enter takes the item a level up before it ends the list.
    fn in_empty_nested_item(&self, at: usize) -> bool {
        let projection = self.projection.as_ref().unwrap().borrow();
        let block = projection.at(at, false).1;
        let line = projection.syntax.source()[block.source.clone()].trim_end_matches('\n');
        line.starts_with(' ')
            && matches!(block.kind, Kind::Bullet | Kind::Clause)
            && matches!(line.trim_start(), "#. " | "- " | "- #. ")
    }

    pub(crate) fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.number_picked = false;
        if self.is_cropping() {
            return self.stop_cropping(cx);
        }
        if self.table_enter(window, cx) {
            return;
        }
        if self.selected_figure().is_some() {
            self.insert("\n", window, cx);
            return;
        }
        let Some(options) = &self.formatted else {
            self.insert("\n", window, cx);
            return;
        };
        let selections = self.selections();
        if let [caret] = selections[..]
            && caret.range().is_empty()
            && self.in_empty_nested_item(caret.head)
        {
            self.indent_item(true, window, cx);
            return;
        }
        let (edits, after) = {
            let projection = self.projection.as_ref().unwrap().borrow();
            let source = projection.syntax.source();
            let mut removed = Vec::new();
            let mut inserted = Vec::new();
            let mut others = Vec::new();
            for selection in &selections {
                let range = selection.range();
                if !options.show_markup
                    && let Some(at) = clear_between(&projection, &range, &mut removed)
                {
                    inserted.push((at, String::new()));
                    continue;
                }
                let line = TextLine::at(&projection, range.start).filter(|_| !options.show_markup);
                let (_, block) = projection.at(range.start, false);
                let mut at = block.source_at(block.display_at(range.start));
                let line_end =
                    block.source.end - usize::from(source[block.source.clone()].ends_with('\n'));
                let raw = &source[block.source.start..line_end];
                let lead = raw.trim_start_matches([' ', '\t']);
                let indent = match is_head(block.kind) {
                    true => &own_indent(source, &block),
                    false => &raw[..raw.len() - lead.len()],
                };
                let bullet = block.kind == Kind::Bullet;
                let item = bullet || block.kind == Kind::Clause;
                let marker = if bullet { &lead[2..] } else { lead };
                let auto = item && marker.starts_with("#. ");
                // Enter on an empty item or quoted line ends the list or quote.
                let empty = item && matches!(lead, "#. " | "- " | "- #. ")
                    || block.kind == Kind::Quote && lead == "> "
                    // One below a header, a footer or a text box ends that.
                    || block.kind == Kind::Blank
                        && !indent.is_empty()
                        && block
                            .held
                            .as_ref()
                            .is_none_or(|held| held.end <= block.source.start);
                if range.is_empty() && empty {
                    removed.push(block.source.start..line_end);
                    inserted.push((block.source.start, String::new()));
                    continue;
                }
                if range.is_empty()
                    && let Some(line) = &line
                    && matches!(block.kind, Kind::Heading(_))
                    && line.starts_at(at)
                    && !line.is_empty()
                {
                    // The title stays a title, below an empty line.
                    inserted.push((at, String::new()));
                    others.push((line.start..line.start, "\n".to_owned()));
                    continue;
                }
                let ends = line.as_ref().map_or_else(
                    || block.display_at(at) == block.text.len(),
                    |line| line.ends_at(at),
                );
                if range.is_empty() && ends {
                    at = line_end;
                } else if range.is_empty() {
                    at = before_opening_style(&projection, at);
                } else if options.show_markup {
                    at = range.start;
                    removed.push(range.clone());
                } else {
                    remove_visible(&projection, &range, true, &mut removed);
                }
                let (mut close, open) =
                    split_styles(&projection, at, range.end.max(at), &mut removed);
                if let Some(line) = &line
                    && let Some((first, second)) = line.split(&projection, &(at..range.end))
                {
                    close.push_str(first);
                    others.push(second);
                }
                let prefix = if auto {
                    if bullet { "- #. " } else { "#. " }
                } else if bullet && !is_literal_bullet(&projection, &block) {
                    "- "
                } else {
                    ""
                };
                let prefix = match block.kind {
                    Kind::Quote => "> ",
                    _ => prefix,
                };
                // A row of a table is one line.
                inserted.push((
                    at,
                    if block.table.is_some() {
                        String::new()
                    } else {
                        format!("{close}\n{indent}{prefix}{open}")
                    },
                ));
            }
            complete_edit(
                &projection,
                removed,
                inserted,
                others,
                formatted_blocks,
                true,
            )
        };
        self.apply_edits(edits, after, EditKind::Command, window, cx);
    }

    pub(crate) fn indent_item(
        &mut self,
        outdent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(projection) = &self.projection else {
            return false;
        };
        if self.formatted.is_none() {
            return false;
        }
        let selections = self.selections();
        let change = {
            let projection = projection.borrow();
            if !selections.iter().any(|selection| {
                matches!(
                    projection.at(selection.head, false).1.kind,
                    Kind::Clause | Kind::Bullet
                )
            }) {
                return false;
            }
            let selections: Vec<_> = selections.into_iter().map(command_selection).collect();
            commands::indent(&projection.syntax, &selections, outdent)
        };
        self.apply_format_change(change, window, cx);
        true
    }

    pub fn formatting_selections(&self) -> Vec<commands::Selection> {
        self.selections()
            .into_iter()
            .map(|selection| {
                let selection = if selection.range().is_empty() {
                    Selection::caret(self.canonical_offset(selection.head))
                } else {
                    selection
                };
                command_selection(selection)
            })
            .collect()
    }

    pub fn apply_format_change(
        &mut self,
        change: commands::Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !change.edits.is_empty() {
            let selections = change
                .selections
                .into_iter()
                .map(|selection| Selection {
                    anchor: selection.anchor,
                    head: selection.head,
                })
                .collect();
            self.apply_edits(change.edits, selections, EditKind::Command, window, cx);
        }
    }

    /// Changes the text and the page setup in one step to undo. If a table does not allow it,
    /// neither changes.
    pub fn apply_change_with_fields(
        &mut self,
        change: commands::Change,
        fields: Option<Arc<folio_format::Fields>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(reason) = self.verify_cell_edits(&change.edits) {
            cx.emit(crate::EditorEvent::TableRefused(reason));
            return false;
        }
        let before = self.package_fields.clone();
        let is_text = !change.edits.is_empty();
        if fields != before {
            self.set_package_fields(fields, cx);
        }
        self.apply_format_change(change, window, cx);
        if let (Some(before), Some(after)) = (before, self.package_fields.clone()) {
            match is_text && before != after {
                true => self.document.add_fields_to_last_edit(before, after),
                false => _ = self.record_field_edit(before),
            }
        }
        true
    }

    /// Plan moves on the physical source so a relocated line keeps its ending.
    pub fn plan_structure_change(
        &self,
        syntax: &folio_format::Document,
        plan: impl FnOnce(&folio_format::Document, &dyn Fn(usize) -> usize) -> commands::Change,
    ) -> StructureChange {
        let Some(raw) = self.document.mixed_source() else {
            return StructureChange {
                change: plan(syntax, &|at| at),
                raw: None,
                row: None,
            };
        };
        // The editor treats a bare CR as a line ending, but the grammar does
        // not. As in gutter drag, those two structures cannot be mapped.
        if raw
            .match_indices('\r')
            .any(|(at, _)| raw.as_bytes().get(at + 1) != Some(&b'\n'))
        {
            return StructureChange {
                change: commands::Change {
                    edits: Vec::new(),
                    selections: Vec::new(),
                },
                raw: None,
                row: None,
            };
        }
        let mut change = plan(&folio_format::parse(raw), &|at| {
            crate::row_drag::physical_offset(raw, at)
        });
        if change.edits.is_empty() {
            return StructureChange::new(change);
        }
        let mut result = raw.to_owned();
        for (range, replacement) in change.edits.iter().rev() {
            result.replace_range(range.clone(), replacement);
        }
        let offset = |source: &str, at: usize| {
            at - source.as_bytes()[..at]
                .iter()
                .filter(|&&byte| byte == b'\r')
                .count()
        };
        for (range, replacement) in &mut change.edits {
            *range = offset(raw, range.start)..offset(raw, range.end);
            *replacement = replacement.replace("\r\n", "\n");
        }
        for selection in &mut change.selections {
            selection.anchor = offset(&result, selection.anchor);
            selection.head = offset(&result, selection.head);
        }
        StructureChange {
            change,
            raw: Some(result),
            row: None,
        }
    }

    pub fn apply_structure_change(
        &mut self,
        planned: StructureChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let StructureChange { change, raw, row } = planned;
        if let Some(row) = row {
            self.commit_row_drop(change, raw, row, window, cx);
        } else if let Some(raw) = raw {
            if let Some(reason) = self.verify_cell_edits(&change.edits) {
                cx.emit(crate::EditorEvent::TableRefused(reason));
                return;
            }
            let selections = change
                .selections
                .into_iter()
                .map(|selection| Selection {
                    anchor: selection.anchor,
                    head: selection.head,
                })
                .collect();
            let old = self.selections();
            let edits = self.document.reorder(change.edits, selections, Some(raw));
            self.vertical_goal.clear();
            self.changed(old, edits, true, window, cx);
        } else {
            self.apply_format_change(change, window, cx);
        }
    }

    pub(crate) fn replace_spelling(
        &mut self,
        pieces: &[Range<usize>],
        suggestion: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pieces.len() == 1 {
            self.replace_match(pieces[0].clone(), suggestion, window, cx);
        } else {
            let (edits, selections) = complete_edit(
                &self.projection.as_ref().unwrap().borrow(),
                pieces.to_vec(),
                vec![(pieces[0].start, suggestion.to_owned())],
                Vec::new(),
                Projection::text_blocks,
                true,
            );
            self.apply_edits(edits, selections, EditKind::Command, window, cx);
        }
    }

    pub(crate) fn apply_edits(
        &mut self,
        edits: Vec<Edit>,
        selections: Vec<Selection>,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = self.verify_cell_edits(&edits) {
            cx.emit(crate::EditorEvent::TableRefused(reason));
            return;
        }
        self.apply_validated_edits(edits, selections, kind, window, cx);
    }

    pub(crate) fn apply_validated_edits(
        &mut self,
        edits: Vec<Edit>,
        selections: Vec<Selection>,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.selections();
        let edits = self.document.edit(edits, selections, kind);
        self.vertical_goal.clear();
        self.changed(old, edits, !matches!(kind, EditKind::Figure), window, cx);
    }
}

pub struct StructureChange {
    change: commands::Change,
    raw: Option<String>,
    pub(crate) row: Option<crate::row_drag::RowDropView>,
}

impl StructureChange {
    pub fn new(change: commands::Change) -> Self {
        Self {
            change,
            raw: None,
            row: None,
        }
    }

    pub(crate) fn row(
        change: commands::Change,
        raw: Option<String>,
        row: crate::row_drag::RowDropView,
    ) -> Self {
        Self {
            change,
            raw,
            row: Some(row),
        }
    }

    pub fn edits(&self) -> &[Edit] {
        &self.change.edits
    }

    pub fn is_empty(&self) -> bool {
        self.change.edits.is_empty()
    }
}

pub(crate) fn command_selection(selection: Selection) -> commands::Selection {
    commands::Selection {
        anchor: selection.anchor,
        head: selection.head,
    }
}

fn root_node(projection: &Projection, at: usize) -> Option<Node<'_>> {
    projection.syntax.block(projection.root_at(at))
}

fn is_literal_bullet(projection: &Projection, block: &Block) -> bool {
    root_node(projection, block.source.start).is_some_and(|node| {
        std::iter::once(node).chain(node.descendants()).any(|node| {
            node.span().start == block.source.start
                && node.kind() == Kind::Bullet
                && matches!(node.number(), Some(Number::Literal(_)))
        })
    })
}

fn inline_style(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Bold
            | Kind::Italic
            | Kind::Underline
            | Kind::Strike
            | Kind::Superscript
            | Kind::Subscript
            | Kind::Highlight
            | Kind::Styled
            | Kind::Code
    )
}

/// Styles, and links that show their own text.
fn splits(node: Node<'_>) -> bool {
    inline_style(node.kind())
        || matches!(node.kind(), Kind::Link | Kind::CrossReference) && link_text(node).is_some()
}

fn link_text(node: Node<'_>) -> Option<Node<'_>> {
    node.children().find(|node| node.kind() == Kind::LinkText)
}

/// What a style or link holds between its delimiters.
fn content(node: Node<'_>) -> Range<usize> {
    link_text(node).map_or_else(
        || {
            let last = node.children().last().unwrap();
            node.children().next().unwrap().span().end..last.span().start
        },
        Node::span,
    )
}

/// Whether the caret is in a piece of text that waits for its first letter. It
/// shows nothing, so no other caret can tell it from the text around it.
fn in_empty_piece(projection: &Projection, at: usize) -> bool {
    projection.syntax.source()[..at].ends_with('[')
        && projection.syntax.source()[at..].starts_with("]{")
        && root_node(projection, at).is_some_and(|root| {
            root.descendants()
                .any(|node| node.kind() == Kind::Styled && node.span().start + 1 == at)
        })
}

fn before_opening_style(projection: &Projection, mut at: usize) -> usize {
    if let Some(root) = root_node(projection, at) {
        for node in root
            .descendants()
            .filter(|node| splits(*node))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if content(node).start == at {
                at = node.span().start;
            }
        }
    }
    at
}

fn after_closing_style(projection: &Projection, mut at: usize) -> usize {
    if let Some(root) = root_node(projection, at) {
        let nodes: Vec<_> = root.descendants().filter(|node| splits(*node)).collect();
        for node in nodes.into_iter().rev() {
            if content(node).end == at {
                at = node.span().end;
            }
        }
    }
    at
}

/// What stands in `range` without half a pair of marks: the marks that go on outside it are
/// closed or opened again around what is left. `text` gives the source of a range.
pub(crate) fn whole_marks(
    projection: &Projection,
    range: &Range<usize>,
    text: impl Fn(Range<usize>) -> String,
) -> String {
    let source = projection.syntax.source();
    let nodes = |at| {
        let nodes = root_node(projection, at).into_iter();
        nodes.flat_map(Node::descendants).filter(move |node| {
            let span = node.span();
            splits(*node) && span.start < at && at < span.end
        })
    };
    // Marks around all of it stay where they are: the words go without them.
    let is_around = |node: Node<'_>| {
        let content = content(node);
        content.start <= range.start && range.end <= content.end
    };
    let (mut start, mut end) = (range.start, range.end);
    let (mut open, mut close) = (String::new(), String::new());
    for node in nodes(range.start).filter(|node| !is_around(*node)) {
        let (span, content) = (node.span(), content(node));
        if range.start >= content.end {
            start = start.max(span.end);
        } else {
            start = start.max(content.start);
            open.push_str(&source[span.start..content.start]);
        }
    }
    for node in nodes(range.end).filter(|node| !is_around(*node)) {
        let (span, content) = (node.span(), content(node));
        if range.end <= content.start {
            end = end.min(span.start);
        } else {
            end = end.min(content.end);
            close.insert_str(0, &source[content.end..span.end]);
        }
    }
    let text = text(start..end.max(start));
    // Marks stand at the words, not at the spaces around them.
    let words = text.trim();
    if words.is_empty() {
        return text;
    }
    let at = text.len() - text.trim_start().len();
    let (before, after) = (&text[..at], &text[at + words.len()..]);
    format!("{before}{open}{words}{close}{after}")
}

/// The pieces of the text that takes the place of `range`, and where each goes. It has not the
/// marks that already stand around it there, since the same ones cannot hold each other, and the
/// spaces at its ends stand outside marks that begin or end there. Where it meets words of its own
/// style they become one, without the marks between them, which `removed` gets.
pub(crate) fn fit_marks(
    projection: &Projection,
    range: &Range<usize>,
    at: usize,
    text: &str,
    removed: &mut Vec<Range<usize>>,
) -> Vec<(usize, String)> {
    let around: Vec<_> = root_node(projection, range.start)
        .into_iter()
        .flat_map(Node::descendants)
        .filter(|node| splits(*node))
        .filter(|node| {
            let content = content(*node);
            content.start <= range.start
                && range.start <= content.end
                && (content.start < range.start || range.end < content.end)
        })
        .collect();
    // Several lines stand between the styles around them, which end before them.
    if text.contains('\n') && !around.is_empty() {
        return vec![(at, text.to_owned())];
    }
    let document = folio_format::parse(text);
    let mut marks: Vec<_> = document
        .blocks()
        .flat_map(Node::descendants)
        .filter(|node| {
            splits(*node)
                && node.kind() != Kind::Styled
                && around.iter().any(|other| other.kind() == node.kind())
        })
        .flat_map(|node| {
            let (span, content) = (node.span(), content(node));
            [span.start..content.start, content.end..span.end]
        })
        .collect();
    marks.sort_unstable_by_key(|range| range.start);
    let mut text = text.to_owned();
    for range in marks.into_iter().rev() {
        text.replace_range(range, "");
    }

    let (mut before, mut after) = (range.start, range.end);
    for node in around.iter().rev() {
        if before == content(*node).start {
            before = node.span().start;
        }
        if after >= content(*node).end {
            after = after.max(node.span().end);
        }
    }
    let mut pieces = Vec::new();
    if before < range.start {
        let words = text.trim_start().len();
        pieces.push((before, text[..text.len() - words].to_owned()));
        text.drain(..text.len() - words);
    }
    let ends = |node: &Node<'_>| after >= content(*node).end;
    let spaces = if around.last().is_some_and(ends) {
        text.split_off(text.trim_end().len())
    } else {
        String::new()
    };
    let document = folio_format::parse(&text);
    let joins = |kind| inline_style(kind) && !matches!(kind, Kind::Styled | Kind::Code);
    let beside = |here: &dyn Fn(Range<usize>) -> bool, there: &dyn Fn(Range<usize>) -> bool| {
        let ours = document.blocks().flat_map(Node::descendants);
        let ours = ours.filter(|node| joins(node.kind()) && here(node.span()));
        ours.into_iter().find_map(|our| {
            let mut others = root_node(projection, range.start)?.descendants();
            let other = others.find(|node| node.kind() == our.kind() && there(node.span()))?;
            Some((our, other))
        })
    };
    let next = beside(&|span| span.end == text.len(), &|span| {
        span.start == range.end
    });
    let previous = beside(&|span| span.start == 0, &|span| span.end == range.start);
    let (mut from, mut to) = (0, text.len());
    if let Some((our, other)) = next {
        to = content(our).end;
        removed.push(other.span().start..content(other).start);
    }
    if let Some((our, other)) = previous {
        from = content(our).start;
        removed.push(content(other).end..other.span().end);
    }
    let text = text[from..to].to_owned();
    pieces.push((at, text));
    pieces.push((after, spaces));
    pieces.retain(|(_, text)| !text.is_empty());
    pieces
}

fn split_styles(
    projection: &Projection,
    at: usize,
    end: usize,
    removed: &mut Vec<Range<usize>>,
) -> (String, String) {
    let mut close = String::new();
    let mut open = String::new();
    if let Some(root) = root_node(projection, at) {
        for node in root
            .descendants()
            .filter(|node| splits(*node) && node.span().start < at && at < node.span().end)
        {
            let (span, content) = (node.span(), content(node));
            let source = projection.syntax.source();
            let (first, last) = (span.start..content.start, content.end..span.end);
            let left = first.end < at;
            let right = end < last.start;
            match (left, right) {
                (true, true) => {
                    open.push_str(&source[first]);
                    close.insert_str(0, &source[last]);
                }
                (true, false) => {
                    close.insert_str(0, &source[last.clone()]);
                    removed.push(last);
                }
                (false, true) => {
                    open.push_str(&source[first.clone()]);
                    removed.push(first);
                }
                (false, false) => removed.push(node.span()),
            }
        }
    }
    (close, open)
}

fn is_divider(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::PageBreak | Kind::HorizontalLine | Kind::Contents
    ) || folio_format::is_fence(kind)
        || is_head(kind)
}

/// The first line of what holds the lines below it, apart from the text.
fn is_head(kind: Kind) -> bool {
    matches!(kind, Kind::Header | Kind::Footer | Kind::TextBox)
}

/// What the lines start with that a head holds. Empty for another line.
fn own_indent(source: &str, head: &Block) -> String {
    if !is_head(head.kind) {
        return String::new();
    }
    let line = &source[head.source.clone()];
    let start = line.len() - line.trim_start_matches([' ', '\t']).len();
    format!("{}  ", &line[..start])
}

/// The indentation of the lines that a head holds, which goes with the head.
fn held_indents(source: &str, head: &Block) -> Vec<Range<usize>> {
    let Some(held) = head.held.as_ref().filter(|_| is_head(head.kind)) else {
        return Vec::new();
    };
    let own = own_indent(source, head).len();
    let mut at = head.source.end;
    let mut indents = Vec::new();
    for line in source[at..held.end.max(at)].split_inclusive('\n') {
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces >= own {
            indents.push(at + own - 2..at + own);
        }
        at += line.len();
    }
    indents
}

fn line_end(source: &str, line: &Range<usize>) -> usize {
    line.end - usize::from(source[line.clone()].ends_with('\n'))
}

/// Pasted text replaces what `range` shows. Over several lines it stands between
/// the styles around it, which end before it and start again after it. Nothing
/// when it would break a row of a table.
pub(crate) fn paste_edit(
    projection: &Projection,
    range: &Range<usize>,
    text: &str,
) -> Option<(Vec<Edit>, Vec<Selection>)> {
    let mut removed = Vec::new();
    let mut joins = Joins::default();
    let lines = text.split_once('\n');
    let place = if lines.is_some() && lines::in_row(projection, range.start) {
        Some(lines::leave_table(projection, range, &mut removed)?)
    } else {
        joins.remove(projection, range, Fill::Pasted, &mut removed)
    };
    let joined = !joins.is_empty();
    let mut others = joins.attributes(projection);
    let mut at = place.unwrap_or_else(|| {
        // Not on the line that opens code.
        let (_, block) = projection.at(range.start, false);
        range.start.max(block.source.start)
    });
    let (mut close, mut open, mut kept) = (String::new(), String::new(), "");
    if place.is_none() {
        remove_visible(projection, range, true, &mut removed);
        removed.extend(lines::selected_marker(projection, range));
    }
    if let Some((first, _)) = lines
        && (joined || place.is_none())
    {
        at = before_opening_style(projection, at);
        if range.is_empty() {
            at = after_closing_style(projection, at);
        }
        (close, open) = split_styles(projection, at, range.end.max(at), &mut removed);
        if !joined
            && !first.ends_with('}')
            && let Some(line) = TextLine::at(projection, at)
            && let Some((first, second)) = line.split(projection, &(at..range.end.max(at)))
        {
            kept = first;
            others.push(second);
        }
    }
    let text = lines.map_or_else(
        || text.to_owned(),
        |(first, rest)| format!("{close}{first}{kept}\n{rest}{open}"),
    );
    // Lines pasted at the start of a style stand before it, and at its end after it.
    let place = if lines.is_some() && range.is_empty() {
        at..at
    } else {
        range.clone()
    };
    let inserted = fit_marks(projection, &place, at, &text, &mut removed);
    let (edits, mut after) = complete_edit(
        projection,
        removed,
        inserted,
        others,
        formatted_blocks,
        true,
    );
    after.drain(..after.len().saturating_sub(1));
    for caret in &mut after {
        *caret = Selection::caret(caret.head - open.len());
    }
    Some((edits, after))
}

pub(crate) fn visible_edit(
    projection: &Projection,
    selections: &[Selection],
    input: &str,
    goes_on: bool,
) -> (Vec<Edit>, Vec<Selection>) {
    let mut removed = Vec::new();
    let mut inserted = Vec::new();
    let mut joins = Joins::default();
    let fill = if input.is_empty() {
        Fill::Nothing
    } else {
        Fill::Typed
    };
    for selection in selections {
        let range = selection.range();
        let mut at = range.start;
        if let Some(at) = joins.remove(projection, &range, fill, &mut removed) {
            inserted.push((at, input.to_owned()));
            continue;
        }
        if !range.is_empty() {
            let before = removed.len();
            remove_visible(projection, &range, !input.is_empty(), &mut removed);
            // Mouse word selections can start inside a styled run even
            // when the caret at the same display position sits before it.
            if !removed[before..]
                .iter()
                .any(|span| span.start == range.start)
            {
                let (_, block) = projection.at(at, false);
                at = block.source_at(block.display_at(at));
            }
        }
        inserted.push((at, input.to_owned()));
    }
    let others = joins.attributes(projection);
    complete_edit(
        projection,
        removed,
        inserted,
        others,
        formatted_blocks,
        goes_on,
    )
}

fn remove_visible(
    projection: &Projection,
    range: &Range<usize>,
    replaced: bool,
    removed: &mut Vec<Range<usize>>,
) {
    let source = projection.syntax.source();
    for root in projection.root_at(range.start)..=projection.root_at(range.end) {
        for block in projection.blocks(root, false) {
            if is_divider(block.kind) {
                // Without its line ending a divider would join the next text
                // and spell itself out, so the two go together.
                let line = &block.source;
                let end = line_end(source, line);
                let reaches = range.end > end || range.start <= line.start && range.end == end;
                if range.start <= end && reaches {
                    // New text does not join a table or code after it.
                    removed.push(
                        line.start..if replaced {
                            end
                        } else {
                            line.end.min(range.end)
                        },
                    );
                    removed.extend(held_indents(source, &block));
                    // One of the two lines around others means nothing without the other.
                    if let Some(other) = projection.other_fence(line.start) {
                        let end = source[other..].find('\n');
                        let end = end.map_or(source.len(), |end| other + end + 1);
                        removed.push(other..end);
                    }
                }
                continue;
            }
            if let Some(table) = &block.table
                && let Some(table) = crate::table::Table::at(&projection.syntax, table.start)
                && range.start <= table.span().start
                && range.end >= table.span().end
            {
                let span = table.span();
                let end = if replaced {
                    line_end(source, &span)
                } else {
                    span.end
                };
                removed.push(span.start..end);
                continue;
            }
            visible(&block, range, removed);
            let end = block.source.end;
            if block.table.is_none()
                && end > 0
                && range.contains(&(end - 1))
                && source.as_bytes()[end - 1] == b'\n'
                && can_join_next(projection, &block, range, replaced)
            {
                removed.push(end - 1..end);
            }
        }
    }
}

fn formatted_blocks(projection: &Projection, root: usize) -> Vec<crate::projection::Block> {
    projection.blocks(root, false)
}

/// Whether somebody may write on after a removal, in the style before the caret.
pub(crate) fn goes_on(kind: EditKind) -> bool {
    !matches!(kind, EditKind::Clipboard)
}

/// An opening mark before a space, or a closing one after it, would be text. Where a removal
/// leaves one there it moves to the words that are left, or goes with the last of them. With
/// `goes_on` a closing one stays, for what is written before it.
fn move_marks(
    projection: &Projection,
    removed: &mut Vec<Range<usize>>,
    goes_on: bool,
) -> Vec<Edit> {
    let source = projection.syntax.source();
    let mut moved: Vec<Edit> = Vec::new();
    let (Some(first), Some(last)) = (removed.first(), removed.last()) else {
        return moved;
    };
    for root in projection.root_at(first.start)..=projection.root_at(last.end) {
        let Some(root) = projection.syntax.block(root) else {
            continue;
        };
        let nodes: Vec<_> = root
            .descendants()
            .filter(|node| {
                inline_style(node.kind()) && !matches!(node.kind(), Kind::Styled | Kind::Code)
            })
            .collect();
        // Those inside first, whose marks then stand between the words and the outer ones.
        for node in nodes.into_iter().rev() {
            let (span, content) = (node.span(), content(node));
            if !removed.iter().any(|range| overlap(range, &content))
                || removed
                    .iter()
                    .any(|range| overlap(range, &(span.start..content.start)))
            {
                continue;
            }
            let left = |(i, _): &(usize, char)| {
                !removed
                    .iter()
                    .any(|range| range.contains(&(content.start + i)))
            };
            let mut chars = source[content.clone()].char_indices().filter(left);
            let is_word = |(_, ch): &(usize, char)| !ch.is_whitespace();
            let (Some(first), Some(last)) = (chars.clone().next(), chars.clone().next_back())
            else {
                continue;
            };
            let Some(start) = chars.clone().find(is_word) else {
                removed.extend([span.start..content.start, content.end..span.end]);
                continue;
            };
            let end = chars.rfind(is_word).unwrap();
            if first.1.is_whitespace() {
                let at = content.start + start.0;
                let mark = &source[span.start..content.start];
                match moved.iter_mut().find(|(range, _)| range.start == at) {
                    Some((_, marks)) => marks.insert_str(0, mark),
                    None => moved.push((at..at, mark.to_owned())),
                }
                removed.push(span.start..content.start);
            }
            if last.1.is_whitespace() && !goes_on {
                let at = content.start + end.0 + end.1.len_utf8();
                let mark = &source[content.end..span.end];
                match moved.iter_mut().find(|(range, _)| range.start == at) {
                    Some((_, marks)) => marks.push_str(mark),
                    None => moved.push((at..at, mark.to_owned())),
                }
                removed.push(content.end..span.end);
            }
        }
    }
    merge_ranges(removed);
    moved
}

pub(crate) fn complete_edit(
    projection: &Projection,
    mut removed: Vec<Range<usize>>,
    inserted: Vec<(usize, String)>,
    mut others: Vec<Edit>,
    blocks: impl Fn(&Projection, usize) -> Vec<crate::projection::Block>,
    goes_on: bool,
) -> (Vec<Edit>, Vec<Selection>) {
    let affected: Vec<_> = removed.clone();
    merge_ranges(&mut removed);
    if let (Some(first), Some(last)) = (removed.first(), removed.last()) {
        for root in projection.root_at(first.start)..=projection.root_at(last.end) {
            let Some(node) = projection.syntax.block(root) else {
                continue;
            };
            let blocks = blocks(projection, root);
            for inline in node.descendants().filter(|node| {
                matches!(
                    node.kind(),
                    Kind::Bold
                        | Kind::Italic
                        | Kind::Underline
                        | Kind::Strike
                        | Kind::Superscript
                        | Kind::Subscript
                        | Kind::Highlight
                        | Kind::Styled
                        | Kind::Code
                        | Kind::Link
                        | Kind::Escape
                )
            }) {
                let span = inline.span();
                if !affected.iter().any(|range| overlap(range, &span))
                    || inserted
                        .iter()
                        .any(|(at, text)| span.contains(at) && *at > span.start && !text.is_empty())
                {
                    continue;
                }
                let fully_removed = blocks
                    .iter()
                    .flat_map(Block::inline_blocks)
                    .flat_map(|block| block.segments_at(block.prefix_end..block.text.len()))
                    .filter(|segment| overlap(&segment.source, &span))
                    .all(|segment| {
                        let start = span.start.max(segment.source.start);
                        let end = span.end.min(segment.source.end);
                        removed
                            .get(removed.partition_point(|range| range.end <= start))
                            .is_some_and(|range| range.start <= start && range.end >= end)
                    });
                if fully_removed {
                    removed.push(span);
                    merge_ranges(&mut removed);
                }
            }
        }
    }
    if inserted.iter().all(|(_, text)| text.is_empty()) {
        others.extend(move_marks(projection, &mut removed, goes_on));
    }
    let carets = inserted.iter().map(|(at, _)| *at).collect();
    let mut edits: Vec<_> = removed
        .into_iter()
        .map(|range| (range, String::new()))
        .collect();
    for (at, text) in inserted {
        if text.is_empty() {
            continue;
        }
        if let Some((_, replacement)) = edits.iter_mut().find(|(range, _)| range.contains(&at)) {
            replacement.push_str(&text);
        } else {
            edits.push((at..at, text));
        }
    }
    edits.extend(
        others
            .into_iter()
            .filter(|(range, text)| !range.is_empty() || !text.is_empty()),
    );
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    drop_orphans(projection, &mut edits);
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    drop_escapes(projection, &mut edits);
    finish_edits(edits, carets)
}

fn overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn merge_ranges(ranges: &mut Vec<Range<usize>>) {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut end = 0;
    for index in 0..ranges.len() {
        if end > 0 && ranges[index].start <= ranges[end - 1].end {
            ranges[end - 1].end = ranges[end - 1].end.max(ranges[index].end);
        } else {
            ranges.swap(index, end);
            end += 1;
        }
    }
    ranges.truncate(end);
}

fn finish_edits(mut edits: Vec<Edit>, carets: Vec<usize>) -> (Vec<Edit>, Vec<Selection>) {
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    debug_assert!(
        edits
            .windows(2)
            .all(|pair| pair[0].0.end <= pair[1].0.start)
    );
    let after = carets
        .into_iter()
        .map(|at| {
            let mut old = 0;
            let mut new = 0;
            for (range, text) in &edits {
                if at < range.start {
                    break;
                }
                new += range.start - old + text.len();
                old = range.end;
                if at < old {
                    return Selection::caret(new);
                }
            }
            Selection::caret(new + at - old)
        })
        .collect();
    (edits, after)
}
