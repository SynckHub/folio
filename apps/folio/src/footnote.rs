//! The box that edits a footnote beside its number. The sentence keeps the
//! note's text, and every change in the box is written there at once.
use std::ops::Range;

use folio_editor::{Editor, EditorAppearance, EditorEvent, PageStyle, Selection};
use folio_format::{
    Document,
    commands::{self, Change},
    parse_note,
};
use gpui_kit::{component::ActiveTheme, prelude::*, *};
use shell::{
    interaction::{OverlayPlacement, floating_overlay, floating_surface},
    metrics,
    palette::Palette,
};

use crate::{
    commands::Command,
    document_view::{DocumentView, formatted_options, spelling_options},
    documents::Mode,
    l10n::tr,
};

/// How many lines of a note show at once.
const LINES: f32 = 4.;

pub(crate) struct FootnoteBox {
    editor: Entity<Editor>,
    syntax: Document,
    /// Where the note is in the document. Empty while it has no text.
    place: Range<usize>,
    /// The text of the document that `place` is in.
    generation: u64,
    /// One undo in the document takes back what the box did.
    written: bool,
    _subscription: Subscription,
}

/// Follow a reference in a footnote. Without a file its target is in the same
/// document.
pub(crate) struct FootnoteReference {
    pub file: Option<String>,
    pub label: String,
}
impl EventEmitter<FootnoteReference> for DocumentView {}

/// Open the address of a link in a footnote.
pub(crate) struct FootnoteLink(pub String);
impl EventEmitter<FootnoteLink> for DocumentView {}

fn caret_at(at: usize) -> commands::Selection {
    commands::Selection {
        anchor: at,
        head: at,
    }
}

impl Command {
    /// A command for the text of a footnote, while its box is open.
    pub(crate) fn in_footnote(self) -> bool {
        self.inline_style().is_some()
            || matches!(
                self,
                Self::ClearFormatting
                    | Self::InsertLink
                    | Self::OpenLink
                    | Self::RemoveLink
                    | Self::InsertCrossReference
                    | Self::InsertFootnote
                    | Self::InsertField
                    | Self::InsertDate
                    | Self::InsertSymbol
                    | Self::InsertCheckbox
                    | Self::Undo
                    | Self::Redo
            )
    }
}

impl DocumentView {
    /// The text that formatting works on: the open footnote or the document.
    pub(crate) fn text_target(&self) -> (&Document, &Entity<Editor>) {
        if let Some(writing) = self.slides_writing() {
            return writing;
        }
        self.footnote
            .as_ref()
            .map_or((&self.syntax.document, &self.editor), |note| {
                (&note.syntax, &note.editor)
            })
    }

    /// Open the footnote beside the caret, or a new one there. `false` where
    /// no footnote can stand.
    pub(crate) fn insert_footnote(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.footnote.is_some() {
            return true;
        }
        let selection = self.format_selections(cx)[0];
        let Some(place) = commands::footnote_place(&self.syntax.document, selection) else {
            return false;
        };
        if self.mode == Mode::RichText && !self.show_markup {
            self.open_footnote(place, window, cx);
            return true;
        }
        // Where the source shows, the note is written there.
        let new = "[footnote: ]";
        let caret = if place.is_empty() {
            place.start + new.len() - 1
        } else {
            place.end - 1
        };
        self.editor.update(cx, |editor, cx| {
            if place.is_empty() {
                let change = Change {
                    edits: vec![(place, new.to_owned())],
                    selections: vec![caret_at(caret)],
                };
                editor.apply_format_change(change, window, cx);
            } else {
                editor.set_selections(vec![Selection::caret(caret)], window, cx);
            }
            editor.focus_handle(cx).focus(window, cx);
        });
        true
    }

    pub(crate) fn open_footnote(
        &mut self,
        place: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = self
            .syntax
            .document
            .footnotes()
            .find(|note| note.span() == place);
        let lines = note.map_or_else(String::new, |note| note.note_lines());
        let document = self.editor.read(cx);
        let generation = document.snapshot().generation();
        let references = document.footnote_references();
        let fields = document.package_fields().cloned();
        let folio = self.folio_path();
        let editor = cx.new(|cx| {
            let mut editor = Editor::footnote(&lines, cx);
            editor.set_accessible_names(tr("footnote"), tr("footnote"));
            editor.set_folio_references(references, cx);
            editor.set_package_fields(fields, cx);
            editor.set_missing_reference_label(crate::diagnostics::missing_reference);
            editor.set_clipboard_folio(folio);
            editor.set_selections(vec![Selection::caret(lines.len())], window, cx);
            editor.focus_handle(cx).focus(window, cx);
            editor
        });
        let subscription =
            cx.subscribe_in(
                &editor,
                window,
                |view, editor, event, window, cx| match event {
                    EditorEvent::Edited {
                        is_received: false, ..
                    } => view.write_footnote(window, cx),
                    EditorEvent::SelectionChanged => cx.notify(),
                    EditorEvent::PointerSelected => view.paint_look(window, cx),
                    // A note holds no pictures.
                    EditorEvent::PasteFolio(paste) if !paste.pictures().is_empty() => {
                        let text = folio_editor::command::PasteAndMatchStyle;
                        window.dispatch_action(Box::new(text), cx);
                    }
                    EditorEvent::PasteFolio(paste) => editor.update(cx, |editor, cx| {
                        editor.finish_folio_paste(
                            paste,
                            Default::default(),
                            &Default::default(),
                            window,
                            cx,
                        );
                    }),
                    EditorEvent::FollowReference { file, label } => {
                        let file = (!file.is_empty()).then(|| file.clone());
                        let label = label.clone();
                        view.close_footnote(window, cx);
                        cx.emit(FootnoteReference { file, label });
                    }
                    EditorEvent::OpenLink(address) => cx.emit(FootnoteLink(address.clone())),
                    _ => {}
                },
            );
        self.footnote = Some(FootnoteBox {
            editor,
            syntax: parse_note(&lines),
            place,
            generation,
            written: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn write_footnote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_footnote(window, cx);
        let Some(note) = &mut self.footnote else {
            return;
        };
        let lines = note.editor.read(cx).snapshot().text();
        note.syntax = parse_note(&lines);
        let (edit, place) =
            commands::set_footnote(&self.syntax.document, note.place.clone(), &lines);
        if self.syntax.document.source()[edit.0.clone()] != edit.1 {
            self.editor.update(cx, |editor, cx| {
                if note.written {
                    editor.continue_source_edit(edit.0, &edit.1, window, cx);
                } else {
                    let change = Change {
                        edits: vec![edit],
                        selections: vec![caret_at(place.end)],
                    };
                    editor.apply_format_change(change, window, cx);
                }
                note.generation = editor.snapshot().generation();
            });
            note.written = true;
            note.place = place;
        }
        cx.notify();
    }

    /// Change the open footnote after other edits of its document.
    pub(crate) fn change_footnote(
        &mut self,
        change: Change,
        edits: &[(Range<usize>, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = &mut self.footnote else {
            return;
        };
        let at = |at| crate::formatting::relocate(edits, at, false);
        note.place = at(note.place.start)..at(note.place.end);
        note.generation = self.editor.read(cx).snapshot().generation();
        self.apply_format_change(change, window, cx);
    }

    /// Others changed the document. The box stays with its footnote, and has what they wrote in it.
    pub(crate) fn follow_footnote(
        &mut self,
        edits: &[folio_editor::Edit],
        now: &folio_editor::BufferSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = &mut self.footnote else {
            return;
        };
        let edits = edits.iter().map(|edit| {
            let new: String = now.text_for_range(edit.new.clone()).collect();
            (edit.old.clone(), new)
        });
        let edits: Vec<_> = edits.collect();
        let was_empty = note.place.is_empty();
        let start = crate::formatting::relocate(&edits, note.place.start, true);
        let there = self.syntax.document.footnotes().find(|there| {
            let span = there.span();
            span.start <= start && start < span.end
        });
        let there = there.map(|there| (there.span(), there.note_lines()));
        match there {
            Some((place, lines)) => {
                note.place = place;
                note.syntax = parse_note(&lines);
                let editor = note.editor.clone();
                editor.update(cx, |editor, cx| {
                    let was = editor.snapshot().text();
                    let edits = folio_room::edits_between(&was, &lines, Vec::new());
                    if !edits.is_empty() {
                        editor.receive(edits, window, cx);
                    }
                });
            }
            // Nothing was written yet.
            None if was_empty => note.place = start..start,
            None => return self.close_footnote(window, cx),
        }
        note.generation = self.editor.read(cx).snapshot().generation();
        cx.notify();
    }

    /// Close the box when the document changed some other way or its text is
    /// being edited again.
    pub(crate) fn sync_footnote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = &self.footnote else {
            return;
        };
        let editor = self.editor.read(cx);
        if editor.snapshot().generation() != note.generation
            || editor.focus_handle(cx).is_focused(window)
            || self.mode != Mode::RichText
            || self.show_markup
        {
            self.close_footnote(window, cx);
        }
    }

    pub(crate) fn close_footnote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.footnote.take() else {
            return;
        };
        if note.editor.focus_handle(cx).is_focused(window) && self.mode != Mode::Output {
            self.editor.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_footnote(
        &self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let note = self.footnote.as_ref()?;
        let number = self.editor.read(cx).footnote_number(note.place.clone())?;
        let (family, size, line_height) = self.text_look(window, cx);
        let dark = cx.theme().is_dark();
        note.editor.update(cx, |editor, cx| {
            let appearance = EditorAppearance {
                line_numbers: false,
                page: Some(PageStyle {
                    margin: Pixels::ZERO,
                    desk: Pixels::ZERO,
                    text_inset: Pixels::ZERO,
                    radius: Pixels::ZERO,
                    background: transparent_black(),
                    trailing: false,
                }),
                ..EditorAppearance::default()
            };
            editor.set_appearance(appearance, cx);
            editor.set_spelling(spelling_options(cx), cx);
            editor.set_smart_typing(
                cx.global::<crate::preferences::Settings>()
                    .editor
                    .smart_typing,
            );
            editor.set_formatted(Some(formatted_options(dark, false)), cx);
        });
        let place = note.place.clone();
        let document = self.editor.clone();
        let content = floating_surface(p)
            .bg(p.paper)
            .id("footnote")
            .role(Role::Dialog)
            .aria_label(tr("footnote"))
            .test_support()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    view.close_footnote(window, cx);
                }
            }))
            .w(metrics::NOTE_EDITOR_WIDTH)
            .h(LINES * line_height + 2. * metrics::S12)
            .p(metrics::S12)
            .flex()
            .gap(metrics::S8)
            .font_family(family)
            .text_size(size)
            .line_height(line_height)
            .text_color(p.document_ink)
            .child(
                div()
                    .flex_none()
                    .text_color(p.muted)
                    .child(format!("{number}.")),
            )
            .child(div().flex_1().h_full().child(note.editor.clone()));
        let overlay = floating_overlay(
            OverlayPlacement::Below,
            move |_, cx| document.read(cx).footnote_anchor(place),
            content.into_any_element(),
        );
        Some(overlay.into_any_element())
    }
}
