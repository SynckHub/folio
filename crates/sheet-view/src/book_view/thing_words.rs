//! Writing in a text or a shape that lies on the cells. A small editor stands where the words
//! are, and what it says goes into the book at once: all of it is one step to undo.
use folio_editor::{
    BoxStyle, Editor, EditorAppearance, EditorEvent, PageStyle, Selection,
    command::PasteAndMatchStyle,
};
use folio_print::{line_height, words_over};
use gpui_kit::{prelude::*, *};
use sheet_core::{Id, over::Lies};
use shell::palette::Palette;

use super::{
    BookView, is_in,
    text::{formatted, show_text},
    things::{POINTS, panes},
};
use crate::l10n::tr;

pub(super) struct Writing {
    id: Id,
    key: i32,
    pub editor: Entity<Editor>,
    /// The step to undo is there already, and the next words are a part of it.
    is_written: bool,
    _edited: Subscription,
}

impl BookView {
    pub(super) fn is_writing(&self, id: Id, key: i32) -> bool {
        let writing = self.things.writing.as_ref();
        writing.is_some_and(|writing| (writing.id, writing.key) == (id, key))
    }

    /// Opens the words of one, and writes over them if `text` was typed.
    pub(super) fn write_in_thing(
        &mut self,
        id: Id,
        key: i32,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_writing(id, key) {
            return;
        }
        self.finish_words(window, cx);
        let Some(thing) = self
            .book
            .thing(id, key)
            .filter(|thing| thing.kind.is_text())
        else {
            return;
        };
        let words = thing.lines.join("\n");
        let end = words.len();
        let editor = cx.new(|cx| {
            let mut editor = Editor::from_bytes(words.as_bytes(), cx).expect("text");
            editor.set_whole();
            editor.set_accessible_names(tr("text"), tr("text"));
            let selection = match text {
                Some(_) => Selection {
                    anchor: 0,
                    head: end,
                },
                None => Selection::caret(end),
            };
            editor.set_selections(vec![selection], window, cx);
            editor.focus_handle(cx).focus(window, cx);
            editor
        });
        let edited =
            cx.subscribe_in(
                &editor,
                window,
                move |view, editor, event, window, cx| match event {
                    EditorEvent::Edited { .. } => view.words_written(cx),
                    EditorEvent::PasteFolio(paste) if !paste.pictures().is_empty() => {
                        window.dispatch_action(Box::new(PasteAndMatchStyle), cx);
                    }
                    EditorEvent::PasteFolio(paste) => editor.update(cx, |editor, cx| {
                        let none = Default::default();
                        editor.finish_folio_paste(paste, none, &Default::default(), window, cx);
                    }),
                    _ => cx.notify(),
                },
            );
        self.things.writing = Some(Writing {
            id,
            key,
            editor: editor.clone(),
            is_written: false,
            _edited: edited,
        });
        if let Some(text) = text {
            editor.update(cx, |editor, cx| editor.insert(text, window, cx));
        }
        cx.notify();
    }

    /// The words that somebody writes in have what others wrote there.
    pub(super) fn sync_words_of_thing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(writing) = &self.things.writing else {
            return;
        };
        match self.book.thing(writing.id, writing.key) {
            Some(thing) => {
                show_text(&writing.editor, &thing.lines.join("\n"), true, window, cx);
            }
            None => {
                let is_here = is_in(&writing.editor, window, cx);
                self.things.writing = None;
                if is_here {
                    self.focus_view(window, cx);
                }
            }
        }
    }

    fn words_written(&mut self, cx: &mut Context<Self>) {
        let Some(writing) = &self.things.writing else {
            return;
        };
        let (id, key, goes_on) = (writing.id, writing.key, writing.is_written);
        let text = writing.editor.read(cx).snapshot().text();
        let Some(mut thing) = self.book.thing(id, key) else {
            return;
        };
        let lines = match text.trim().is_empty() {
            true => Vec::new(),
            false => text.split('\n').map(str::to_owned).collect(),
        };
        if thing.lines == lines {
            return;
        }
        thing.lines = lines;
        let done = self.edit("step-text", cx, |book| book.set_thing(id, key, thing));
        if done.is_some() {
            if goes_on {
                self.book.join_steps();
            }
            if let Some(writing) = &mut self.things.writing {
                writing.is_written = true;
            }
        }
    }

    /// Closes the words that somebody writes. A text without any goes away.
    pub(super) fn finish_words(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(writing) = self.things.writing.take() else {
            return false;
        };
        if is_in(&writing.editor, window, cx) {
            self.focus_view(window, cx);
        }
        let (id, key) = (writing.id, writing.key);
        let thing = self.book.thing(id, key);
        let is_empty = thing.is_some_and(|thing| thing.is_empty_text());
        if is_empty {
            let done = self.edit("step-delete", cx, |book| book.delete_things(id, &[key]));
            // One that was only opened leaves nothing to undo.
            if done.is_some() && writing.is_written {
                self.book.join_steps();
            }
            self.things.chosen = None;
        }
        cx.notify();
        true
    }

    /// Whether the caret is in the words of a thing.
    pub(super) fn is_in_words(&self, window: &Window, cx: &App) -> bool {
        let writing = self.things.writing.as_ref();
        writing.is_some_and(|writing| is_in(&writing.editor, window, cx))
    }

    /// The editor over its thing, on the page.
    pub(super) fn words_element(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Point<Pixels>, Size<AvailableSpace>, AnyElement)> {
        let writing = self.things.writing.as_ref()?;
        let (id, key, editor) = (writing.id, writing.key, writing.editor.clone());
        let frame = std::rc::Rc::clone(self.pane.frame.grid(id)?);
        let things = self.things_of(id);
        let on = things.iter().find(|on| on.key == key)?;
        let lies = self.lies_now(&frame.shape, on)?;
        let Lies::Room((left, top), _) = lies else {
            return None;
        };
        let p = Palette::interface(cx);
        let over = self.over(id, on, lies);
        let text = words_over(
            &over,
            &self.over_look(&over.thing, p),
            &*self.things.resources,
        )?;
        let pane = panes(&frame).pop()?;
        let scale = self.zoom / POINTS;
        let origin = point(
            px((left + pane.origin.0) as f32 + text.rect.left * scale),
            px((top + pane.origin.1) as f32 + text.rect.top * scale),
        );
        // A line breaks where the picture breaks it, and not a hair before.
        let width = px(text.rect.width * scale) + shell::metrics::SEPARATOR;
        let color = |[r, g, b]: [u8; 3]| -> Hsla { rgb(u32::from_be_bytes([0, r, g, b])).into() };
        let ink = color(text.ink);
        let family = text.style.font.family();
        let size = px(text.style.size * scale);
        let line = px(line_height(text.style) * scale);
        let look = TextStyleRefinement {
            font_family: Some(family.into()),
            font_size: Some(size.into()),
            line_height: Some(line.into()),
            color: Some(ink),
            ..Default::default()
        };
        let height = window.with_text_style(Some(look), |window| {
            editor.update(cx, |editor, cx| {
                let page = PageStyle {
                    margin: Pixels::ZERO,
                    desk: Pixels::ZERO,
                    text_inset: Pixels::ZERO,
                    radius: Pixels::ZERO,
                    background: transparent_black(),
                    trailing: false,
                };
                let boxed = BoxStyle {
                    alignment: text.alignment,
                    bold: text.bold,
                    lead: text.lead.map(|(times, ink)| (times, color(ink))),
                    paragraph_spacing: px(text.style.paragraph_spacing * scale),
                };
                let appearance = EditorAppearance {
                    line_numbers: false,
                    page: Some(page),
                    boxed: Some(boxed),
                    ..EditorAppearance::default()
                };
                editor.set_appearance(appearance, cx);
                editor.set_formatted(Some(formatted(ink.l > 0.7)), cx);
                editor.height_in(width, window)
            })
        });
        let shown = div()
            .id("thing-words")
            .size_full()
            .font_family(family)
            .text_size(size)
            .line_height(line)
            .text_color(ink)
            .occlude()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    view.finish_words(window, cx);
                }
            }))
            .child(editor);
        let room = gpui_kit::size(width, height.max(line)).into();
        Some((origin, room, shown.into_any_element()))
    }
}
