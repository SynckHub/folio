use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
};

use gpui_kit::{
    accesskit::{
        Action, ActionData, Node, NodeId, Rect, TextDirection, TextPosition, TextSelection,
    },
    prelude::*,
    *,
};
use unicode_bidi::BidiInfo;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Anchor, EditKind, Editor, Selection,
    layout::{AccessibleRow, Caret, Viewport},
    projection::{Block, Treatment},
};

mod structure;
use structure::{Object, Structure};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Accessibility {
    scope: u64,
    document: Option<Text>,
    dirty: bool,
    frame: Option<Frame>,
    spelling: Option<SpellingDescription>,
}

struct SpellingDescription {
    key: crate::spelling::SuggestionKey,
    description: String,
}

impl Default for Accessibility {
    fn default() -> Self {
        Self {
            scope: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            document: None,
            dirty: true,
            frame: None,
            spelling: None,
        }
    }
}

impl Accessibility {
    pub fn invalidate(&mut self) {
        self.dirty = true;
        self.frame = None;
    }

    pub fn retire(&mut self) {
        *self = Self::default();
    }
}

impl Editor {
    pub(crate) fn accessible_editor(&self, root: Div, cx: &Context<Self>) -> Stateful<Div> {
        let semantics = self.accessibility.clone();
        let scope = semantics.borrow().scope;
        let editor = cx.weak_entity();
        root.id(ElementId::NamedInteger("folio-editor".into(), scope))
            .role(Role::MultilineTextInput)
            .accessibility_id("folio-editor")
            .aria_label(if self.formatted.is_some() {
                self.accessible_names[1].clone()
            } else {
                self.accessible_names[0].clone()
            })
            .a11y_synthetic_children(move |builder| {
                let mut semantics = semantics.borrow_mut();
                let Accessibility {
                    document,
                    frame,
                    spelling,
                    ..
                } = &mut *semantics;
                if let (Some(document), Some(frame)) = (document, frame) {
                    let parent = builder.parent_node();
                    parent.set_value(document.value.as_str());
                    parent.set_text_selection(frame.selection);
                    if let Some(spelling) = spelling {
                        parent.set_description(spelling.description.as_str());
                    }
                    for action in [
                        Action::SetTextSelection,
                        Action::ReplaceSelectedText,
                        Action::SetValue,
                    ] {
                        parent.add_action(action);
                    }
                    for object in frame.objects.drain(..) {
                        builder.push_child(object.id, object.node);
                    }
                    for run in &mut frame.runs {
                        if let Some(node) = run.node.take() {
                            builder.push_child(run.id, node);
                        }
                    }
                    // Register all nodes with GPUI, then install the actual roots.
                    // Text runs remain descendants of the same text provider.
                    builder
                        .parent_node()
                        .set_children(std::mem::take(&mut frame.children));
                }
            })
            .on_a11y_action(Action::SetTextSelection, {
                let editor = editor.clone();
                move |data, window, cx| {
                    let Some(ActionData::SetTextSelection(selection)) = data else {
                        return;
                    };
                    let _ = editor.update(cx, |editor, cx| {
                        if let Some(selection) = editor.accessible_selection(scope, *selection) {
                            editor.focus.focus(window, cx);
                            editor.set_selections(vec![selection], window, cx);
                        }
                    });
                }
            })
            .on_a11y_action(Action::ReplaceSelectedText, {
                let editor = editor.clone();
                move |data, window, cx| {
                    let Some(ActionData::Value(value)) = data else {
                        return;
                    };
                    let _ = editor.update(cx, |editor, cx| {
                        if editor.accessible_frame_is_current(scope) {
                            editor.accessible_replace(editor.document.primary(), value, window, cx);
                        }
                    });
                }
            })
            .on_a11y_action(Action::SetValue, move |data, window, cx| {
                let Some(ActionData::Value(value)) = data else {
                    return;
                };
                let _ = editor.update(cx, |editor, cx| {
                    if editor.accessible_frame_is_current(scope) {
                        editor.accessible_set_value(value, window, cx);
                    }
                });
            })
    }

    fn accessible_frame_is_current(&self, scope: u64) -> bool {
        let semantics = self.accessibility.borrow();
        semantics.scope == scope
            && semantics
                .frame
                .as_ref()
                .is_some_and(|frame| frame.source_selection == self.document.primary())
    }

    fn accessible_selection(&self, scope: u64, selection: TextSelection) -> Option<Selection> {
        let semantics = self.accessibility.borrow();
        if scope != semantics.scope {
            return None;
        }
        let frame = semantics.frame.as_ref()?;
        let document = semantics.document.as_ref()?;
        let (anchor, ai) = frame.resolve(document, selection.anchor)?;
        let (head, hi) = frame.resolve(document, selection.focus)?;
        let a = anchor.value_start + anchor.boundaries[ai].0;
        let h = head.value_start + head.boundaries[hi].0;
        Some(Selection {
            anchor: anchor.source_at(ai, a < h),
            head: head.source_at(hi, h < a),
        })
    }

    fn accessible_replace(
        &mut self,
        selection: Selection,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.replace_visible(vec![selection], value, EditKind::Command, window, cx);
    }

    fn accessible_set_value(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let semantics = self.accessibility.clone();
        let semantics = semantics.borrow();
        let Some(document) = &semantics.document else {
            return;
        };
        let value = crate::buffer::normalize_newlines(std::borrow::Cow::Borrowed(value));
        if value == document.value {
            return;
        }
        let selection = self.document.primary();
        let display = document.display_at(selection.range().start)
            ..document.display_at(selection.range().end);
        let selected = replacement(&document.value, &value, display);
        let (selection, inserted) = if let Some(inserted) = selected {
            (selection, inserted)
        } else {
            let Some(changed) = unique_change(&document.value, &value) else {
                return;
            };
            let Some(inserted) = replacement(&document.value, &value, changed.clone()) else {
                return;
            };
            let Some(anchor) = document.exact_source_at(changed.start, true) else {
                return;
            };
            let Some(head) = document.exact_source_at(changed.end, changed.is_empty()) else {
                return;
            };
            // Without a matching selection there is no intent to replace
            // hidden syntax, field tokens, or multiple separately edited lines.
            let removed = &document.value[changed];
            if anchor > head
                || self
                    .snapshot()
                    .text_for_range(anchor..head)
                    .collect::<String>()
                    != removed
                || (removed.contains('\n') && inserted.contains('\n'))
            {
                return;
            }
            (Selection { anchor, head }, inserted)
        };
        drop(semantics);
        self.accessible_replace(selection, inserted, window, cx);
    }

    pub(crate) fn prepare_accessibility(
        &self,
        viewport: &Viewport,
        window: &mut Window,
        cx: &Context<Self>,
    ) {
        if !window.is_a11y_active() {
            return;
        }
        let mut semantics = self.accessibility.borrow_mut();
        let selection = self.document.primary();
        let spelling = self.spelling.suggestions_at(selection.head, cx);
        match spelling {
            Some((key, checker))
                if semantics.spelling.as_ref().is_none_or(|old| old.key != key) =>
            {
                let suggestions = key.query(checker);
                let mut description = structure::message("ax-misspelled", &key.word);
                if !suggestions.is_empty() {
                    description.push(' ');
                    description.push_str(&structure::message(
                        "ax-spelling-suggestions",
                        &suggestions.join(", "),
                    ));
                }
                semantics.spelling = Some(SpellingDescription { key, description });
            }
            None => semantics.spelling = None,
            _ => {}
        }
        let scope = semantics.scope;
        if semantics.dirty {
            semantics.document = Some(Text::capture(self, scope, semantics.document.take()));
            semantics.dirty = false;
        }
        let document = semantics.document.as_ref().unwrap();
        let frame = Frame::new(
            document,
            scope,
            selection,
            viewport,
            self.visible_bounds,
            window.scale_factor(),
        );
        let editor = cx.weak_entity();
        for object in &frame.objects {
            let Some(offset) = object.offset else {
                continue;
            };
            let id = object.id;
            for action in [Action::Click, Action::ScrollIntoView] {
                let editor = editor.clone();
                window.on_a11y_action(id, action, move |_, window, cx| {
                    let _ = editor.update(cx, |editor, cx| {
                        if !editor.accessible_frame_is_current(scope) {
                            return;
                        }
                        if action == Action::Click {
                            editor.focus.focus(window, cx);
                            editor.set_selections(vec![Selection::caret(offset)], window, cx);
                        } else {
                            editor.reveal_accessible_offset(offset, window, cx);
                        }
                    });
                });
            }
        }
        for run in &frame.runs {
            let id = run.id;
            let editor = editor.clone();
            window.on_a11y_action(id, Action::ScrollIntoView, move |_, window, cx| {
                let _ = editor.update(cx, |editor, cx| {
                    let at = editor.accessible_selection(
                        scope,
                        TextSelection {
                            anchor: TextPosition {
                                node: id,
                                character_index: 0,
                            },
                            focus: TextPosition {
                                node: id,
                                character_index: 0,
                            },
                        },
                    );
                    if let Some(at) = at {
                        editor.reveal_accessible_offset(at.head, window, cx);
                    }
                });
            });
        }
        semantics.frame = Some(frame);
    }

    fn reveal_accessible_offset(
        &mut self,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .folds
            .reveal(&[Selection::caret(offset)], &self.document.buffer)
        {
            self.folds_changed();
        }
        self.input_viewport(window);
        let caret = Caret {
            offset,
            affinity: crate::Affinity::After,
        };
        if let Some(viewport) = &self.viewport
            && let Some(scroll) = viewport.reveal(&self.document.buffer, caret, self.foot, window)
        {
            self.scroll = scroll;
            self.viewport_dirty = true;
            cx.notify();
        }
    }
}

fn replacement<'a>(old: &str, new: &'a str, span: Range<usize>) -> Option<&'a str> {
    new.strip_prefix(&old[..span.start])?
        .strip_suffix(&old[span.end..])
}

fn unique_change(old: &str, new: &str) -> Option<Range<usize>> {
    let prefix: usize = old
        .graphemes(true)
        .zip(new.graphemes(true))
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum();
    let suffix: usize = old
        .graphemes(true)
        .rev()
        .zip(new.graphemes(true).rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum();
    (prefix + suffix <= old.len().min(new.len())).then(|| prefix..old.len() - suffix)
}

struct Text {
    value: String,
    parts: Vec<Part>,
    structure: Structure,
}

struct Part {
    generation: u64,
    source: Range<usize>,
    anchor: Anchor,
    signature: u64,
    value_start: usize,
    /// Relative display and source byte offsets, including the end.
    boundaries: Vec<(usize, usize)>,
    /// A range starting after hidden markup uses the right-hand source edge.
    /// The left edge remains the ordinary caret and range end.
    right_edges: Vec<(usize, usize)>,
    words: Vec<usize>,
    runs: Vec<LogicalRun>,
    ends_line: bool,
    /// Separators between table cells have no painted glyphs.
    separator: bool,
}

impl Part {
    fn source_at(&self, index: usize, range_start: bool) -> usize {
        let left = self.boundaries[index].1;
        let offset = if range_start {
            self.right_edges
                .binary_search_by_key(&index, |&(i, _)| i)
                .map_or(left, |i| self.right_edges[i].1)
        } else {
            left
        };
        self.source.start + offset
    }
}

struct LogicalRun {
    characters: Range<usize>,
    direction: TextDirection,
}

struct PartInput<'a> {
    source: Range<usize>,
    text: &'a str,
    newline: Option<usize>,
    separator: bool,
    mapping: u64,
}

struct Capture<'a> {
    snapshot: &'a crate::buffer::Buffer,
    result: Text,
    previous_value: String,
    previous: HashMap<(Anchor, bool), Part>,
}

impl Text {
    fn capture(editor: &Editor, scope: u64, previous: Option<Self>) -> Self {
        let snapshot = &editor.document.buffer;
        let (previous_value, previous) = previous.map_or_else(Default::default, |previous| {
            (
                previous.value,
                previous
                    .parts
                    .into_iter()
                    .map(|part| ((part.anchor, part.separator), part))
                    .collect(),
            )
        });
        let mut capture = Capture {
            snapshot,
            result: Self {
                value: String::new(),
                parts: Vec::new(),
                structure: Structure::default(),
            },
            previous_value,
            previous,
        };
        if let Some(options) = &editor.formatted {
            let projection = editor.projection.as_ref().unwrap().borrow();
            let source = projection.syntax.source();
            for root in 0..projection.syntax.blocks().len() {
                for block in projection.blocks(root, options.show_markup) {
                    if block.kind == folio_format::Kind::Bom {
                        continue;
                    }
                    let newline = source[block.source.clone()].ends_with('\n');
                    if let Some(table) = &block.table {
                        for (i, cell) in table.cells.iter().enumerate() {
                            if i > 0 {
                                let previous = &table.cells[i - 1].block;
                                let start = previous.source_at(previous.text.len());
                                let end = cell.block.source_at(0);
                                capture.push(
                                    PartInput {
                                        source: start..end,
                                        text: " ",
                                        newline: None,
                                        separator: true,
                                        mapping: (end - start) as u64,
                                    },
                                    |at| {
                                        let offset = if at == 0 { start } else { end };
                                        (offset, offset)
                                    },
                                );
                            }
                            let newline = (i + 1 == table.cells.len() && newline)
                                .then(|| block.source.end - 1);
                            capture.push_block(&cell.block, newline);
                        }
                    } else {
                        capture.push_block(&block, newline.then(|| block.source.end - 1));
                    }
                }
            }
        } else {
            let source = snapshot.text();
            let mut start = 0;
            for line in source.split_inclusive('\n') {
                let end = start + line.len();
                capture.push(
                    PartInput {
                        source: start..end,
                        text: line.strip_suffix('\n').unwrap_or(line),
                        newline: line.ends_with('\n').then(|| end - 1),
                        separator: false,
                        mapping: 0,
                    },
                    |at| (start + at, start + at),
                );
                start = end;
            }
        }
        if capture.result.parts.is_empty() || capture.result.value.ends_with('\n') {
            let end = snapshot.len();
            capture.push(
                PartInput {
                    source: end..end,
                    text: "",
                    newline: None,
                    separator: false,
                    mapping: 0,
                },
                |_| (end, end),
            );
        }
        let mut text = capture.result;
        if editor.accessible_structure {
            let projection = editor
                .projection
                .as_ref()
                .map(|projection| projection.borrow());
            let parsed;
            let syntax = if let Some(projection) = &projection {
                &projection.syntax
            } else {
                parsed = folio_format::parse(&text.value);
                &parsed
            };
            text.structure =
                Structure::capture(syntax, &text, snapshot, scope, editor.formatted.is_some());
        }
        text
    }

    fn display_at(&self, source: usize) -> usize {
        let index = self
            .parts
            .partition_point(|part| part.source.end <= source)
            .min(self.parts.len() - 1);
        let part = &self.parts[index];
        let offset = source.saturating_sub(part.source.start);
        let mut i = part.boundaries.partition_point(|&(_, byte)| byte < offset);
        if i > 0 && part.source_at(i - 1, true) >= source {
            i -= 1;
        }
        let i = i.min(part.boundaries.len() - 1);
        part.value_start + part.boundaries[i].0
    }

    fn exact_source_at(&self, display: usize, range_start: bool) -> Option<usize> {
        let index = self
            .parts
            .partition_point(|part| part.value_start <= display)
            .saturating_sub(1);
        let part = &self.parts[index];
        let i = part
            .boundaries
            .binary_search_by_key(&(display - part.value_start), |&(byte, _)| byte)
            .ok()?;
        let source = part.boundaries[i].1;
        if i > 0 && part.boundaries[i - 1].1 == source {
            return None;
        }
        Some(part.source_at(i, range_start))
    }
}

impl Capture<'_> {
    fn push_block(&mut self, block: &Block, newline: Option<usize>) {
        let end = block
            .segments
            .iter()
            .find(|segment| segment.treatment == Treatment::Tag)
            .map_or(block.text.len(), |segment| segment.display.start);
        let mut mapping = DefaultHasher::new();
        block.prefix_end.hash(&mut mapping);
        (block.source_at(0) - block.source.start).hash(&mut mapping);
        for segment in block.segments_at(0..end) {
            segment.display.hash(&mut mapping);
            (segment.source.start - block.source.start).hash(&mut mapping);
            segment.source.len().hash(&mut mapping);
            segment.atomic.hash(&mut mapping);
        }
        self.push(
            PartInput {
                source: block.source.start..newline.map_or(block.source.end, |at| at + 1),
                text: &block.text[..end],
                newline,
                separator: false,
                mapping: mapping.finish(),
            },
            |at| {
                let left = block.source_at(at);
                let right = if at >= block.prefix_end {
                    block
                        .segments_at(at..at + 1)
                        .first()
                        .map_or(left, |part| part.source_at(at))
                } else {
                    left
                };
                (left, right)
            },
        );
    }

    fn push(&mut self, input: PartInput<'_>, source_at: impl Fn(usize) -> (usize, usize)) {
        let PartInput {
            source,
            text,
            newline,
            separator,
            mapping,
        } = input;
        let value_start = self.result.value.len();
        self.result.value.push_str(text);
        if newline.is_some() {
            self.result.value.push('\n');
        }
        let value = &self.result.value[value_start..];
        let anchor = self.snapshot.anchor_after(source.start);
        let mut hash = DefaultHasher::new();
        (
            value,
            mapping,
            source.len(),
            newline.map(|at| at - source.start),
        )
            .hash(&mut hash);
        let signature = hash.finish();
        if let Some(mut part) = self.previous.remove(&(anchor, separator))
            && part.signature == signature
            && self
                .previous_value
                .get(part.value_start..part.value_start + part.boundaries.last().unwrap().0)
                == Some(value)
        {
            part.source = source;
            part.value_start = value_start;
            self.result.parts.push(part);
            return;
        }

        let bidi = (!value.is_ascii()).then(|| BidiInfo::new(value, None));
        let mut boundaries = Vec::new();
        let mut right_edges = Vec::new();
        let mut boundary = |byte: usize, (left, right): (usize, usize)| {
            if left != right {
                right_edges.push((boundaries.len(), right - source.start));
            }
            boundaries.push((byte, left - source.start));
        };
        let mut characters = 0;
        let mut runs: Vec<LogicalRun> = Vec::new();
        for (byte, cluster) in text.grapheme_indices(true) {
            // AccessKit stores each cluster's byte length in a u8. Split an
            // exceptionally long cluster at scalar boundaries.
            let scalars = (cluster.len() > u8::MAX as usize).then(|| {
                cluster
                    .char_indices()
                    .skip(1)
                    .map(|(offset, _)| byte + offset)
            });
            for byte in std::iter::once(byte).chain(scalars.into_iter().flatten()) {
                boundary(byte, source_at(byte));
                let direction = if bidi.as_ref().is_some_and(|bidi| bidi.levels[byte].is_rtl()) {
                    TextDirection::RightToLeft
                } else {
                    TextDirection::LeftToRight
                };
                push_character(&mut runs, characters, direction);
                characters += 1;
            }
        }
        if let Some(newline) = newline {
            let direction = runs
                .last()
                .map_or(TextDirection::LeftToRight, |run| run.direction);
            push_character(&mut runs, characters, direction);
            boundary(text.len(), (source_at(text.len()).0, newline));
        }
        boundary(
            value.len(),
            newline.map_or_else(|| source_at(text.len()), |at| (at + 1, at + 1)),
        );
        if runs.is_empty() {
            runs.push(LogicalRun {
                characters: 0..0,
                direction: TextDirection::LeftToRight,
            });
        }
        let words = value
            .unicode_word_indices()
            .map(|(byte, _)| boundaries.partition_point(|&(position, _)| position < byte))
            .collect();
        self.result.parts.push(Part {
            generation: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            anchor,
            signature,
            source,
            value_start,
            boundaries,
            right_edges,
            words,
            runs,
            ends_line: newline.is_some(),
            separator,
        });
    }
}

fn push_character(runs: &mut Vec<LogicalRun>, index: usize, direction: TextDirection) {
    if let Some(run) = runs.last_mut()
        && run.direction == direction
        && run.characters.len() < u8::MAX as usize
    {
        run.characters.end += 1;
    } else {
        runs.push(LogicalRun {
            characters: index..index + 1,
            direction,
        });
    }
}

struct Frame {
    runs: Vec<Run>,
    by_id: HashMap<NodeId, usize>,
    selection: TextSelection,
    source_selection: Selection,
    objects: Vec<Object>,
    children: Vec<NodeId>,
}

struct Run {
    id: NodeId,
    part: usize,
    characters: Range<usize>,
    node: Option<Node>,
}

impl Frame {
    fn new(
        text: &Text,
        scope: u64,
        source_selection: Selection,
        viewport: &Viewport,
        visible: Bounds<Pixels>,
        scale: f32,
    ) -> Self {
        let mut rows = HashMap::<_, Vec<_>>::new();
        for row in viewport.accessibility_rows() {
            rows.entry(row.source_start()).or_default().push(row);
        }
        let mut runs = Vec::new();
        let mut previous_line = None;
        let edges = &text.structure.edges;
        debug_assert!(edges.is_sorted_by_key(|edge| edge.at));
        let mut next_edge = 0;
        for (index, part) in text.parts.iter().enumerate() {
            let value =
                &text.value[part.value_start..part.value_start + part.boundaries.last().unwrap().0];
            let mut visual = Vec::new();
            if !part.separator
                && let Some(rows) = rows.get(&part.source.start)
            {
                for row in rows {
                    let display = row.display();
                    let content_len = value.len() - usize::from(part.ends_line);
                    let end = display.end.min(content_len);
                    if display.start > end
                        || row.text().get(..end - display.start) != value.get(display.start..end)
                    {
                        continue;
                    }
                    let end = if end == content_len { value.len() } else { end };
                    let start = part
                        .boundaries
                        .partition_point(|&(byte, _)| byte < display.start);
                    let end = part.boundaries.partition_point(|&(byte, _)| byte < end);
                    visual.push((start..end, *row));
                }
            }

            // Preserve a physical line link across storage runs and table cells,
            // but break it at a wrap known to the painted layout.
            for logical in &part.runs {
                let mut start = logical.characters.start;
                loop {
                    // An empty row, such as an empty line in a cell, holds none
                    // of the characters there are.
                    let row_at = visual.partition_point(|(range, _)| {
                        range.end <= start && !(range.is_empty() && logical.characters.is_empty())
                    });
                    let row = visual.get(row_at);
                    let (end, row) = match row {
                        Some((range, row)) if range.start <= start => {
                            (logical.characters.end.min(range.end), Some(*row))
                        }
                        Some((range, _)) => (logical.characters.end.min(range.start), None),
                        None => (logical.characters.end, None),
                    };
                    let at = part.value_start + part.boundaries[start].0;
                    next_edge += edges[next_edge..].partition_point(|edge| edge.at <= at);
                    let end = if let Some(edge) = edges.get(next_edge)
                        && edge.at < part.value_start + part.boundaries[end].0
                    {
                        part.boundaries
                            .partition_point(|&(byte, _)| part.value_start + byte < edge.at)
                    } else {
                        end
                    };
                    debug_assert!(end > start || logical.characters.is_empty());
                    let character_range = start..end;
                    let begin = part.boundaries[start].0;
                    let finish = part.boundaries[end].0;
                    let mut hash = DefaultHasher::new();
                    ("folio-accessibility", scope, part.generation, begin, finish).hash(&mut hash);
                    let id = NodeId(hash.finish());
                    let mut node = Node::new(Role::TextRun);
                    node.set_value(&value[begin..finish]);
                    node.set_character_lengths(
                        part.boundaries[start..=end]
                            .windows(2)
                            .map(|pair| (pair[1].0 - pair[0].0) as u8)
                            .collect::<Vec<_>>(),
                    );
                    let words = part.words.partition_point(|&word| word < start)
                        ..part.words.partition_point(|&word| word < end);
                    node.set_word_starts(
                        part.words[words]
                            .iter()
                            .map(|word| (word - start) as u8)
                            .collect::<Vec<_>>(),
                    );
                    node.set_text_direction(logical.direction);
                    node.add_action(Action::ScrollIntoView);
                    if let Some(row) = row {
                        geometry(
                            &mut node,
                            logical.direction,
                            part,
                            character_range.clone(),
                            row,
                            visible,
                            scale,
                        );
                    }
                    let new_line =
                        row.is_some_and(|row| row.display().start == begin && begin != 0);
                    if !new_line && let Some(previous) = previous_line {
                        let previous: &mut Run = &mut runs[previous];
                        node.set_previous_on_line(previous.id);
                        previous.node.as_mut().unwrap().set_next_on_line(id);
                    }
                    previous_line = Some(runs.len());
                    runs.push(Run {
                        id,
                        part: index,
                        characters: character_range,
                        node: Some(node),
                    });
                    if end >= logical.characters.end {
                        break;
                    }
                    start = end;
                }
            }
            if part.ends_line {
                previous_line = None;
            }
        }
        let selection = TextSelection {
            anchor: position(text, &runs, source_selection.anchor),
            focus: position(text, &runs, source_selection.head),
        };
        let by_id = runs
            .iter()
            .enumerate()
            .map(|(index, run)| (run.id, index))
            .collect();
        let (children, objects) = text.structure.attach(text, &runs);
        Self {
            runs,
            by_id,
            selection,
            source_selection,
            objects,
            children,
        }
    }

    fn resolve<'a>(&self, text: &'a Text, position: TextPosition) -> Option<(&'a Part, usize)> {
        let run = &self.runs[*self.by_id.get(&position.node)?];
        (position.character_index <= run.characters.len()).then(|| {
            (
                &text.parts[run.part],
                run.characters.start + position.character_index,
            )
        })
    }

    #[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
    fn source_at(&self, text: &Text, position: TextPosition) -> Option<usize> {
        let (part, index) = self.resolve(text, position)?;
        Some(part.source_at(index, false))
    }
}

fn position(text: &Text, runs: &[Run], source: usize) -> TextPosition {
    let display = text.display_at(source);
    let next = runs.partition_point(|run| {
        text.parts[run.part].value_start + text.parts[run.part].boundaries[run.characters.start].0
            <= display
    });
    let run = &runs[next.saturating_sub(1)];
    let part = &text.parts[run.part];
    let candidates = &part.boundaries[run.characters.start..=run.characters.end];
    let character_index =
        candidates.partition_point(|&(byte, _)| part.value_start + byte < display);
    TextPosition {
        node: run.id,
        character_index: character_index.min(run.characters.len()),
    }
}

fn geometry(
    node: &mut Node,
    direction: TextDirection,
    part: &Part,
    characters: Range<usize>,
    row: AccessibleRow,
    visible: Bounds<Pixels>,
    scale: f32,
) {
    let rtl = direction == TextDirection::RightToLeft;
    let display = row.display();
    let mut edges = Vec::with_capacity(characters.len());
    for &(byte, _) in &part.boundaries[characters] {
        let (leading, trailing) = row.edges(byte.min(display.end), rtl);
        edges.push((leading.min(trailing), leading.max(trailing)));
    }
    let left = edges
        .iter()
        .map(|&(left, _)| left)
        .min()
        .unwrap_or(row.left());
    let right = edges.iter().map(|&(_, right)| right).max().unwrap_or(left);
    let bounds = row.bounds(left, right.max(left + px(1.)));
    if !bounds.intersects(&visible) || !row.is_visible(bounds) {
        return;
    }
    let pixels = |p: Pixels| f32::from(p) * scale;
    node.set_bounds(Rect {
        x0: pixels(bounds.left()).into(),
        y0: pixels(bounds.top()).into(),
        x1: pixels(bounds.right()).into(),
        y1: pixels(bounds.bottom()).into(),
    });
    let edge = |(left, right)| {
        if rtl {
            bounds.right() - right
        } else {
            left - bounds.left()
        }
    };
    node.set_character_positions(
        edges
            .iter()
            .copied()
            .map(|edges| pixels(edge(edges)))
            .collect::<Vec<_>>(),
    );
    node.set_character_widths(
        edges
            .into_iter()
            .map(|(left, right)| pixels(right - left))
            .collect::<Vec<_>>(),
    );
}

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
mod tests;
