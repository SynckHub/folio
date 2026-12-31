use std::{
    borrow::Cow,
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use gpui_kit::*;

use crate::{
    Affinity, Anchor, BufferSnapshot, Caret, EditKind, Editor, EditorEvent, Selection,
    buffer::{Rope, byte_range, normalize_newlines},
};

// The input method edits a display projection. Only a committed replacement
// goes through Document, so saving, history and edit events see one edit.
pub(crate) struct Composition {
    source: Range<Anchor>,
    text: String,
    mark: Range<usize>,
    selection: Selection,
    version: u64,
    /// What the input method wrote over the document's own selections, to be
    /// typed there like any other text. None when it chose a range itself.
    typed: Option<String>,
    /// Composed text stays when the user goes somewhere else.
    _blur: Subscription,
}

#[derive(Clone)]
pub(crate) struct PreeditView {
    pub snapshot: BufferSnapshot,
    pub source: Range<usize>,
    pub inserted: Range<usize>,
}

impl PreeditView {
    pub fn to_source(&self, at: usize, right: bool) -> usize {
        translate(at, &self.inserted, self.source.end, right)
    }

    pub fn to_view(&self, at: usize, right: bool) -> usize {
        translate(at, &self.source, self.inserted.end, right)
    }
}

fn translate(at: usize, from: &Range<usize>, to_end: usize, right: bool) -> usize {
    if at < from.start || (at == from.start && !right) {
        at
    } else if at >= from.end {
        to_end + (at - from.end)
    } else if right {
        to_end
    } else {
        from.start
    }
}

impl Composition {
    fn source_range(&self, editor: &Editor) -> Range<usize> {
        let start = self.source.start.to_offset(&editor.document.buffer);
        start
            ..self
                .source
                .end
                .to_offset(&editor.document.buffer)
                .max(start)
    }

    fn marked(&self, editor: &Editor) -> Range<usize> {
        let start = self.source_range(editor).start;
        start + self.mark.start..start + self.mark.end
    }

    fn selection(&self, editor: &Editor) -> Selection {
        let start = self.source_range(editor).start;
        Selection {
            anchor: start + self.selection.anchor,
            head: start + self.selection.head,
        }
    }
}

enum ImeEdit {
    Mark(Option<Range<usize>>),
    Commit,
}

impl Editor {
    pub(crate) fn preedit_view(&self) -> Option<PreeditView> {
        let composition = self.composition.as_ref()?;
        let source = composition.source_range(self);
        Some(PreeditView {
            snapshot: self.snapshot().with_preedit(
                source.clone(),
                &composition.text,
                composition.version,
            ),
            inserted: source.start..source.start + composition.text.len(),
            source,
        })
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.composition.as_ref().map(|mark| mark.marked(self))
    }

    /// The primary selection in `input_snapshot`.
    pub(crate) fn input_selection(&self) -> Selection {
        self.composition
            .as_ref()
            .map_or_else(|| self.document.primary(), |mark| mark.selection(self))
    }

    pub(crate) fn input_caret(&self) -> Caret {
        Caret {
            offset: self.input_selection().head,
            affinity: self.document.affinity(),
        }
    }

    pub(crate) fn cancel_composition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composition.take().is_some() {
            self.composition_changed(window, cx);
        }
    }

    /// Put what is being composed in the document, as if the input method had
    /// ended. Call before anything that reads or leaves the text. Returns
    /// whether anything was being composed.
    pub fn finish_composition(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let composition = self.composition.take();
        composition
            .map(|mark| self.commit(mark, window, cx))
            .is_some()
    }

    pub(crate) fn commit(
        &mut self,
        mark: Composition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(typed) = mark.typed {
            self.composition_changed(window, cx);
            self.type_text(&typed, window, cx);
        } else {
            let source = mark.source_range(self);
            self.commit_composition(source, mark.text, mark.selection, window, cx);
        }
    }

    fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_visible(
            self.selections(),
            text,
            EditKind::Typing(Instant::now()),
            window,
            cx,
        );
        self.improve_typed(text, window, cx);
    }

    /// The first words that somebody dictates, as if they were typed over `range`.
    /// They are a step to undo. Whether they were written.
    pub fn dictate(
        &mut self,
        range: Range<usize>,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.snapshot().generation();
        if !matches!(&self.selections()[..], [one] if one.range() == range) {
            let selection = Selection {
                anchor: range.start,
                head: range.end,
            };
            self.set_selections(vec![selection], window, cx);
        }
        self.replace_visible(self.selections(), words, EditKind::Command, window, cx);
        self.snapshot().generation() != before
    }

    /// Changes words that were dictated, which leaves the primary selection at
    /// `selection`. It is another step to undo unless it `goes_on` with the one
    /// before. Whether it was written.
    pub fn redictate(
        &mut self,
        range: Range<usize>,
        words: &str,
        selection: Range<usize>,
        goes_on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.snapshot().generation();
        let kind = match goes_on {
            true => EditKind::Continued,
            false => EditKind::Command,
        };
        let selection = Selection {
            anchor: selection.start,
            head: selection.end,
        };
        let edits = vec![(range, words.to_owned())];
        self.apply_edits(edits, vec![selection], kind, window, cx);
        self.snapshot().generation() != before
    }

    fn composition_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composition.is_none() {
            self.scroll.preedit_byte = None;
        }
        self.viewport_dirty = true;
        self.reveal_caret = true;
        self.vertical_goal.clear();
        window.notify_text_input_changed(&self.focus);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn commit_composition(
        &mut self,
        source: Range<usize>,
        text: String,
        relative: Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composition_changed(window, cx);
        let selection = Selection {
            anchor: source.start + relative.anchor,
            head: source.start + relative.head,
        };
        if self
            .snapshot()
            .text_for_range(source.clone())
            .equals_str(&text)
        {
            self.set_selections(vec![selection], window, cx);
        } else {
            self.apply_validated_edits(
                vec![(source, text)],
                vec![selection],
                EditKind::Command,
                window,
                cx,
            );
        }
    }

    fn replace_ime_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        edit: ImeEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        static NEXT_VERSION: AtomicU64 = AtomicU64::new(1);
        if self.is_fixed() {
            return;
        }
        // The whole of what is being composed, over the selections it began on.
        let types = range.is_none()
            && self
                .composition
                .as_ref()
                .is_none_or(|mark| mark.typed.is_some() && mark.mark == (0..mark.text.len()));
        if types && matches!(edit, ImeEdit::Commit) {
            self.cancel_composition(window, cx);
            self.type_text(text, window, cx);
            return;
        }
        let composes_at_caret = range.is_none()
            && self.composition.is_none()
            && self.document.primary().range().is_empty();
        let view = self.preedit_view();
        let snapshot = view.as_ref().map_or(self.snapshot(), |view| &view.snapshot);
        let range = range
            .map(|range| snapshot.byte_range(range))
            .or_else(|| self.marked())
            .unwrap_or_else(|| {
                let range = self.document.primary().range();
                if range.is_empty() {
                    let at = self.canonical_offset(range.start);
                    at..at
                } else {
                    range
                }
            });
        // Text composed on a divider starts a line after it.
        let divider = composes_at_caret
            .then(|| self.after_divider(range.start))
            .flatten();
        let range = divider.map_or(range, |at| at..at);
        let source_range = |range: Range<usize>| match &view {
            Some(view) => view.to_source(range.start, false)..view.to_source(range.end, true),
            None => range,
        };
        let selection = match &edit {
            ImeEdit::Mark(selection) => selection.clone(),
            ImeEdit::Commit => None,
        };
        let (encoded, selection) =
            match self.encode_table_composition(source_range(range.clone()), text, selection) {
                Ok(encoded) => encoded,
                Err(refusal) => {
                    cx.emit(EditorEvent::TableRefused(refusal));
                    return;
                }
            };
        let input = text;
        let text = normalize_newlines(Cow::Borrowed(encoded.as_ref()));
        let union = view.as_ref().map_or_else(
            || range.clone(),
            |view| range.start.min(view.inserted.start)..range.end.max(view.inserted.end),
        );
        let source = source_range(union.clone());
        let mut replacement: String = snapshot.text_for_range(union.start..range.start).collect();
        if let Some(at) = divider {
            replacement.push('\n');
            replacement.push_str(&self.held_indent(at));
        }
        let start = replacement.len();
        replacement.push_str(&text);
        let end = replacement.len();
        replacement.extend(snapshot.text_for_range(range.end..union.end));

        if matches!(edit, ImeEdit::Mark(_)) {
            let relative = selection.map_or(text.len()..text.len(), |selection| {
                let raw = byte_range(&Rope::from(encoded.as_ref()), selection);
                let normalized = |offset: usize| {
                    let skip = usize::from(
                        encoded.as_bytes().get(offset) == Some(&b'\n')
                            && encoded.as_bytes().get(offset.wrapping_sub(1)) == Some(&b'\r'),
                    );
                    normalize_newlines(Cow::Borrowed(&encoded[..offset + skip])).len()
                };
                normalized(raw.start)..normalized(raw.end)
            });
            let buffer = &self.document.buffer;
            let source = if source.is_empty() {
                let at = buffer.anchor_after(source.start);
                at..at
            } else {
                buffer.anchor_range_inside(source)
            };
            self.composition = Some(Composition {
                source,
                text: replacement,
                mark: start..end,
                selection: Selection {
                    anchor: start + relative.start,
                    head: start + relative.end,
                },
                version: NEXT_VERSION.fetch_add(1, Ordering::Relaxed),
                typed: types.then(|| input.to_owned()),
                _blur: cx.on_blur(&self.focus, window, |editor, window, cx| {
                    editor.finish_composition(window, cx);
                }),
            });
            self.cancel_text_drag();
            self.reset_occurrences();
            self.composition_changed(window, cx);
        } else {
            self.composition = None;
            self.commit_composition(source, replacement, Selection::caret(end), window, cx);
        }
    }

    /// The text as it is shown: with what an input method is composing.
    pub(crate) fn input_snapshot(&self) -> Cow<'_, BufferSnapshot> {
        self.preedit_view().map_or_else(
            || Cow::Borrowed(self.snapshot()),
            |view| Cow::Owned(view.snapshot),
        )
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let snapshot = self.input_snapshot();
        let range = snapshot.byte_range(range);
        *adjusted_range = Some(snapshot.utf16_range(range.clone()));
        Some(snapshot.text_for_range(range).collect())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.input_selection();
        Some(UTF16Selection {
            range: self.input_snapshot().utf16_range(selection.range()),
            reversed: selection.anchor > selection.head,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked()
            .map(|range| self.input_snapshot().utf16_range(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(window, cx);
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(Some(item), false, window, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A Windows IME clear notification can also arrive after commit.
        if text.is_empty() && range.is_none() {
            self.cancel_composition(window, cx);
        } else if self.composition.is_some() || range.is_some() {
            self.replace_ime_text(range, text, ImeEdit::Commit, window, cx);
        } else {
            self.type_text(text, window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.is_empty() {
            self.cancel_composition(window, cx);
        } else {
            self.replace_ime_text(range, text, ImeEdit::Mark(selection), window, cx);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.input_snapshot().byte_range(range);
        let primary = self.input_caret();
        let viewport = self.input_viewport(window)?;
        if range.is_empty() {
            return viewport.caret_bounds(Caret {
                offset: range.start,
                affinity: if range.start == primary.offset {
                    primary.affinity
                } else {
                    Affinity::After
                },
            });
        }
        (0..viewport.rows.len())
            .flat_map(|row| viewport.highlights(row, range.clone(), true))
            .next()
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let range_bytes = self.input_snapshot().byte_range(range.clone());
        if range_bytes.is_empty() {
            return self
                .bounds_for_range(range, bounds, window, cx)
                .into_iter()
                .collect();
        }
        self.input_viewport(window)
            .map_or_else(Vec::new, |viewport| {
                (0..viewport.rows.len())
                    .flat_map(|row| viewport.highlights(row, range_bytes.clone(), true))
                    .collect()
            })
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let viewport = self.input_viewport(window)?;
        if !viewport.layout.bounds.contains(&point) {
            return None;
        }
        let offset = viewport.character_at(point);
        Some(self.input_snapshot().byte_to_utf16(offset))
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.input_snapshot().byte_range(range);
        if let Some(mark) = self.marked()
            && range.start >= mark.start
            && range.end <= mark.end
        {
            let start = self.composition.as_ref().unwrap().source_range(self).start;
            self.composition.as_mut().unwrap().selection = Selection {
                anchor: range.start - start,
                head: range.end - start,
            };
            self.composition_changed(window, cx);
        } else {
            self.finish_composition(window, cx);
            self.set_selections(
                vec![Selection {
                    anchor: range.start,
                    head: range.end,
                }],
                window,
                cx,
            );
        }
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let snapshot = self.input_snapshot();
        Some(snapshot.byte_to_utf16(snapshot.len()))
    }
}
