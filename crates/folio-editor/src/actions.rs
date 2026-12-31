use crate::buffer::Buffer;
use gpui_kit::{prelude::*, *};
use unicode_segmentation::UnicodeSegmentation;

use crate::{Affinity, Caret, EditKind, Editor, KEY_CONTEXT, Selection, document::grapheme};

/// Named actions the application can bind in its own keymap.
pub mod command {
    use gpui_kit::actions;

    actions!(
        editor,
        [
            MoveLeft,
            MoveLineLeft,
            MoveLineRight,
            SelectLineLeft,
            SelectLineRight,
            MoveRight,
            MoveUp,
            MoveDown,
            MoveWordLeft,
            MoveWordRight,
            MoveLineStart,
            MoveLineEnd,
            MoveParagraphStart,
            MoveParagraphEnd,
            MoveDocumentStart,
            MoveDocumentEnd,
            SelectLeft,
            SelectRight,
            SelectUp,
            SelectDown,
            SelectWordLeft,
            SelectWordRight,
            SelectLineStart,
            SelectLineEnd,
            SelectParagraphStart,
            SelectParagraphEnd,
            SelectDocumentStart,
            SelectDocumentEnd,
            Backspace,
            Delete,
            DeleteWordLeft,
            DeleteWordRight,
            Enter,
            SoftEnter,
            Tab,
            Outdent,
            SelectAll,
            Copy,
            Cut,
            Paste,
            PasteAndMatchStyle,
            Undo,
            Redo,
        ]
    );
}
use command::*;

/// Register the default desktop bindings. Call once during application setup.
pub fn bind_keys(cx: &mut App) {
    macro_rules! bindings {
        ($($key:literal => $action:ident),* $(,)?) => {
            cx.bind_keys([$(KeyBinding::new($key, $action, Some(KEY_CONTEXT))),*]);
        };
    }

    bindings! {
        "left" => MoveLeft, "right" => MoveRight, "up" => MoveUp, "down" => MoveDown,
        "shift-left" => SelectLeft, "shift-right" => SelectRight, "shift-up" => SelectUp,
        "shift-down" => SelectDown, "home" => MoveLineStart, "end" => MoveLineEnd,
        "shift-home" => SelectLineStart, "shift-end" => SelectLineEnd,
        "backspace" => Backspace, "delete" => Delete, "enter" => Enter, "shift-enter" => SoftEnter, "tab" => Tab, "shift-tab" => Outdent,
    }
    if cfg!(target_os = "macos") {
        bindings! {
            "alt-left" => MoveWordLeft, "alt-right" => MoveWordRight,
            "alt-shift-left" => SelectWordLeft, "alt-shift-right" => SelectWordRight,
            "alt-up" => MoveParagraphStart, "alt-down" => MoveParagraphEnd,
            "alt-shift-up" => SelectParagraphStart, "alt-shift-down" => SelectParagraphEnd,
            "cmd-left" => MoveLineLeft, "cmd-right" => MoveLineRight,
            "cmd-shift-left" => SelectLineLeft, "cmd-shift-right" => SelectLineRight,
            "cmd-up" => MoveDocumentStart, "cmd-down" => MoveDocumentEnd,
            "cmd-shift-up" => SelectDocumentStart, "cmd-shift-down" => SelectDocumentEnd,
            "alt-backspace" => DeleteWordLeft, "alt-delete" => DeleteWordRight,
            "cmd-a" => SelectAll, "cmd-c" => Copy, "cmd-x" => Cut, "cmd-v" => Paste,
            "cmd-alt-shift-v" => PasteAndMatchStyle, "cmd-z" => Undo, "cmd-shift-z" => Redo,
        }
    } else {
        bindings! {
            "ctrl-left" => MoveWordLeft, "ctrl-right" => MoveWordRight,
            "ctrl-shift-left" => SelectWordLeft, "ctrl-shift-right" => SelectWordRight,
            "ctrl-up" => MoveParagraphStart, "ctrl-down" => MoveParagraphEnd,
            "ctrl-shift-up" => SelectParagraphStart, "ctrl-shift-down" => SelectParagraphEnd,
            "ctrl-home" => MoveDocumentStart, "ctrl-end" => MoveDocumentEnd,
            "ctrl-shift-home" => SelectDocumentStart, "ctrl-shift-end" => SelectDocumentEnd,
            "ctrl-backspace" => DeleteWordLeft, "ctrl-delete" => DeleteWordRight,
            "ctrl-a" => SelectAll, "ctrl-c" => Copy, "ctrl-x" => Cut, "ctrl-v" => Paste,
            "ctrl-alt-shift-v" => PasteAndMatchStyle, "ctrl-z" => Undo, "ctrl-y" => Redo, "ctrl-shift-z" => Redo,
        }
    }
}

pub(crate) fn listen(mut element: Div, cx: &Context<Editor>) -> Div {
    macro_rules! movement {
        ($($unit:ident $forward:literal => $move:ident $select:ident),* $(,)?) => {
            element = element$(
                .on_action(cx.listener(|editor, _: &$move, window, cx| {
                    editor.move_selections(Unit::$unit, $forward, false, window, cx);
                }))
                .on_action(cx.listener(|editor, _: &$select, window, cx| {
                    editor.move_selections(Unit::$unit, $forward, true, window, cx);
                }))
            )*;
        };
    }
    movement! {
        Grapheme false => MoveLeft SelectLeft, Grapheme true => MoveRight SelectRight,
        Vertical false => MoveUp SelectUp, Vertical true => MoveDown SelectDown,
        Word false => MoveWordLeft SelectWordLeft, Word true => MoveWordRight SelectWordRight,
        Line false => MoveLineStart SelectLineStart, Line true => MoveLineEnd SelectLineEnd,
        Side false => MoveLineLeft SelectLineLeft, Side true => MoveLineRight SelectLineRight,
        Paragraph false => MoveParagraphStart SelectParagraphStart,
        Paragraph true => MoveParagraphEnd SelectParagraphEnd,
        Document false => MoveDocumentStart SelectDocumentStart,
        Document true => MoveDocumentEnd SelectDocumentEnd,
    }
    element
        .on_action(
            cx.listener(|editor, _: &Backspace, window, cx| {
                editor.delete(false, false, window, cx)
            }),
        )
        .on_action(
            cx.listener(|editor, _: &Delete, window, cx| editor.delete(true, false, window, cx)),
        )
        .on_action(cx.listener(|editor, _: &DeleteWordLeft, window, cx| {
            editor.delete(false, true, window, cx)
        }))
        .on_action(cx.listener(|editor, _: &DeleteWordRight, window, cx| {
            editor.delete(true, true, window, cx)
        }))
        .on_action(cx.listener(|editor, _: &Enter, window, cx| editor.enter(window, cx)))
        .on_action(cx.listener(|editor, _: &SoftEnter, window, cx| editor.enter(window, cx)))
        .on_action(cx.listener(|editor, _: &Tab, window, cx| {
            if !editor.table_tab(true, window, cx) && !editor.indent_item(false, window, cx) {
                editor.insert("\t", window, cx);
            }
        }))
        .on_action(cx.listener(|editor, _: &Outdent, window, cx| {
            if !editor.table_tab(false, window, cx) && !editor.indent_item(true, window, cx) {
                cx.propagate();
            }
        }))
        .on_action(cx.listener(|editor, _: &SelectAll, window, cx| {
            editor.set_selections(
                vec![Selection {
                    anchor: 0,
                    head: editor.snapshot().len(),
                }],
                window,
                cx,
            );
        }))
        .on_action(cx.listener(|editor, _: &Copy, window, cx| {
            editor.copy_or_cut(false, window, cx);
        }))
        .on_action(cx.listener(|editor, _: &Cut, window, cx| {
            editor.copy_or_cut(true, window, cx);
        }))
        .on_action(cx.listener(|editor, _: &Paste, window, cx| {
            editor.paste_clipboard(cx.read_from_clipboard(), false, window, cx);
        }))
        .on_action(cx.listener(|editor, _: &PasteAndMatchStyle, window, cx| {
            editor.paste_clipboard(cx.read_from_clipboard(), true, window, cx);
        }))
        .on_action(
            cx.listener(|editor, _: &Undo, window, cx| editor.undo_or_redo(false, window, cx)),
        )
        .on_action(
            cx.listener(|editor, _: &Redo, window, cx| editor.undo_or_redo(true, window, cx)),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Grapheme,
    Word,
    Vertical,
    Line,
    /// The left or the right end of a line.
    Side,
    Paragraph,
    Document,
}

impl Editor {
    /// Whether what goes to the right goes back: in a line that is read from right to left.
    fn is_turned(&self, unit: Unit, caret: Caret, window: &Window) -> bool {
        matches!(unit, Unit::Grapheme | Unit::Word | Unit::Side)
            && self.viewport.as_ref().is_some_and(|view| {
                let buffer = &self.document.buffer;
                view.layout.is_right_to_left(buffer, caret, window)
            })
    }

    fn move_selections(
        &mut self,
        unit: Unit,
        forward: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composition.is_some() {
            self.finish_composition(window, cx);
            self.input_viewport(window);
        }
        let head = Caret {
            offset: self.document.primary().head,
            affinity: self.document.affinity(),
        };
        if forward != self.is_turned(unit, head, window)
            && !extend
            && matches!(unit, Unit::Grapheme | Unit::Vertical)
            && self.leave_last_table(unit == Unit::Vertical, window, cx)
        {
            return;
        }
        let buffer = &self.document.buffer;
        if matches!(unit, Unit::Grapheme | Unit::Vertical)
            && let Some(figure) = self.selected_figure()
        {
            let offset = if forward {
                figure.end
            } else {
                grapheme(buffer, figure.start, false)
            };
            let target = self.canonical_offset(offset);
            let selection = Selection {
                anchor: if extend {
                    self.document.primary().anchor
                } else {
                    target
                },
                head: target,
            };
            self.set_selections(vec![selection], window, cx);
            return;
        }
        let mut goals = Vec::new();
        let mut affinity = Affinity::After;
        let selections = self
            .selections()
            .into_iter()
            .enumerate()
            .map(|(index, selection)| {
                let from = Caret {
                    offset: selection.head,
                    affinity: if index == 0 {
                        self.document.affinity()
                    } else {
                        Affinity::After
                    },
                };
                let range = selection.range();
                let layout = self.viewport.as_ref().map(|view| &view.layout);
                let forward = forward != self.is_turned(unit, from, window);
                let target = match unit {
                    Unit::Grapheme if !extend && !range.is_empty() => {
                        let offset = if forward { range.end } else { range.start };
                        Caret {
                            offset,
                            affinity: Affinity::After,
                        }
                    }
                    Unit::Vertical if let Some(layout) = layout => {
                        let goal = self.vertical_goal.get(index).copied();
                        let (target, goal) = layout.vertical(buffer, from, goal, forward, window);
                        goals.push(goal);
                        target
                    }
                    Unit::Line | Unit::Side if let Some(layout) = layout => {
                        layout.line_end(buffer, from, forward, window)
                    }
                    _ => Caret {
                        offset: match unit {
                            Unit::Grapheme => self
                                .formatted_step(from.offset, forward, false)
                                .unwrap_or_else(|| grapheme(buffer, from.offset, forward)),
                            Unit::Word => self
                                .formatted_step(from.offset, forward, true)
                                .unwrap_or_else(|| word_boundary(buffer, from.offset, forward)),
                            Unit::Paragraph => self
                                .formatted_paragraph_edge(from.offset, forward)
                                .unwrap_or_else(|| {
                                    paragraph_boundary(buffer, from.offset, forward)
                                }),
                            Unit::Document => {
                                if forward {
                                    buffer.len()
                                } else {
                                    0
                                }
                            }
                            Unit::Line | Unit::Side | Unit::Vertical => {
                                let line =
                                    source_line(buffer, buffer.offset_to_point(from.offset).row);
                                if forward { line.end } else { line.start }
                            }
                        },
                        affinity: Affinity::After,
                    },
                };
                let target = if matches!(unit, Unit::Grapheme | Unit::Document) {
                    Caret {
                        offset: self.canonical_offset(target.offset),
                        ..target
                    }
                } else {
                    target
                };
                if index == 0 {
                    affinity = target.affinity;
                }
                Selection {
                    anchor: if extend {
                        selection.anchor
                    } else {
                        target.offset
                    },
                    head: target.offset,
                }
            })
            .collect::<Vec<_>>();
        let count = selections.len();
        self.select(selections, affinity, true, window, cx);
        if count == self.selections().len() {
            self.vertical_goal = goals;
        } else {
            self.vertical_goal.clear();
        }
    }

    fn delete(&mut self, forward: bool, word: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.remove_picked_number(window, cx)
            || self.delete_in_table(forward, word, window, cx)
            || !forward && !word && self.backspace_item(window, cx)
        {
            return;
        }
        let buffer = &self.document.buffer;
        let ranges = self
            .selections()
            .into_iter()
            .map(|mut selection| {
                if selection.anchor == selection.head {
                    let offset = selection.head;
                    if let Some(target) = self.formatted_step(offset, forward, word) {
                        selection.anchor = self.canonical_offset(offset);
                        selection.head = target;
                        return selection;
                    }
                    selection.head = if word {
                        word_boundary(buffer, offset, forward)
                    } else {
                        grapheme(buffer, offset, forward)
                    };
                    if !word
                        && selection.head != offset
                        && grapheme(buffer, selection.head, !forward) != offset
                    {
                        // A native selection can land between the scalars of one grapheme.
                        selection.anchor = grapheme(buffer, offset, !forward);
                    }
                }
                selection
            })
            .collect();
        self.replace_visible(ranges, "", EditKind::Command, window, cx);
    }

    /// Write text at the caret, or in place of what is selected, as one step to
    /// undo.
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_visible(self.selections(), text, EditKind::Command, window, cx);
    }

    pub fn undo_or_redo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.composition.is_some() {
            self.cancel_composition(window, cx);
            return;
        }
        if let Some(group) = self.linked_history(redo) {
            cx.emit(crate::EditorEvent::LinkedHistory { group, redo });
        } else {
            self.apply_history(redo, window, cx);
        }
    }

    pub fn apply_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.selections();
        let was_marked = self.composition.take().is_some();
        self.scroll.preedit_byte = None;
        let (edits, changed_encoding, effect) = self.document.undo_or_redo(redo);
        match effect {
            Some(crate::HistoryEffect::Review(decision)) => {
                cx.emit(crate::EditorEvent::ReviewHistory {
                    decision,
                    redo,
                    text_changed: !edits.is_empty(),
                })
            }
            Some(crate::HistoryEffect::Fields { before, after })
                if self.package_fields.is_some() =>
            {
                self.set_package_fields(Some(if redo { after } else { before }), cx);
            }
            _ => {}
        }
        if changed_encoding && edits.is_empty() {
            self.emit_edit(Vec::new(), cx);
        }
        if was_marked && edits.is_empty() {
            window.notify_text_input_changed(&self.focus);
        }
        self.vertical_goal.clear();
        self.changed(old, edits, true, window, cx);
        if self.document.followed() {
            cx.emit(crate::EditorEvent::FollowAgain);
        }
    }
}

fn source_line(buffer: &Buffer, row: u32) -> std::ops::Range<usize> {
    let start = buffer.point_to_offset(crate::buffer::Point::new(row, 0));
    start..start + buffer.line_len(row) as usize
}

fn word_boundary(buffer: &Buffer, offset: usize, forward: bool) -> usize {
    let mut row = buffer.offset_to_point(offset).row;
    let last = buffer.max_point().row;
    loop {
        let range = source_line(buffer, row);
        let start = range.start;
        let line: String = buffer.text_for_range(range).collect();
        let segments = line
            .split_word_bound_indices()
            .filter(|(_, s)| !s.chars().all(char::is_whitespace));
        if forward {
            if let Some(end) = segments
                .map(|(i, s)| start + i + s.len())
                .find(|&end| end > offset)
            {
                return end;
            }
            if row == last {
                return buffer.len();
            }
            row += 1;
        } else {
            if let Some(start) = segments
                .map(|(i, _)| start + i)
                .take_while(|&start| start < offset)
                .last()
            {
                return start;
            }
            if row == 0 {
                return 0;
            }
            row -= 1;
        }
    }
}

fn paragraph_boundary(buffer: &Buffer, offset: usize, forward: bool) -> usize {
    let row = buffer.offset_to_point(offset).row;
    let line = source_line(buffer, row);
    if forward {
        if offset == line.end && row < buffer.max_point().row {
            return source_line(buffer, row + 1).end;
        }
        line.end
    } else {
        if offset == line.start && row > 0 {
            return source_line(buffer, row - 1).start;
        }
        line.start
    }
}
