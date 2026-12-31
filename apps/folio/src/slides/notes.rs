//! What the one who presents says, below the slide while somebody works on it.

use folio_editor::{Editor, EditorAppearance, EditorEvent, PageStyle, command::PasteAndMatchStyle};
use folio_format::{Document, parse};
use folio_room::edits_between;
use gpui_kit::{
    component::resizable::{HandleEdge, resize_handle},
    prelude::*,
    *,
};
use slide_format::Deck;

use crate::{
    document_view::{DocumentView, formatted_options, spelling_options},
    l10n::tr,
    metrics,
    palette::Palette,
    preferences::Settings,
};

/// How high it is at first, and at least.
const HEIGHT: f32 = 128.;
const LEAST: f32 = 56.;
/// How much of the room it can take.
const MOST: f32 = 0.6;
const LINE: f32 = 1.5;

pub(super) struct Notes {
    slide: usize,
    /// What the slide had when the two were the same.
    said: String,
    editor: Entity<Editor>,
    syntax: Document,
    /// It has the keys, and the tools of the ribbon work on it.
    is_active: bool,
    /// The step to undo is there already.
    is_written: bool,
    _subscriptions: [Subscription; 2],
}

/// Its upper edge, while it is dragged.
#[derive(Clone, Copy)]
struct NotesEdge;

impl Render for NotesEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Notes {
    pub fn writing(&self) -> Option<(&Document, &Entity<Editor>)> {
        self.is_active.then_some((&self.syntax, &self.editor))
    }

    /// Somebody else changed the slides, and one of them has another place now.
    pub fn follow(&mut self, from: usize, to: usize) {
        self.part();
        if self.slide == from {
            self.slide = to;
        }
    }

    /// The next words are another step to undo.
    pub fn part(&mut self) {
        self.is_written = false;
    }

    /// The slide has another place.
    pub fn move_to(&mut self, from: usize, to: usize) {
        if self.slide == from {
            self.slide = to;
        }
    }

    pub fn leave(&mut self) {
        self.is_active = false;
        self.part();
    }
}

impl DocumentView {
    /// The box has what the slide has: another slide came, or a step was undone.
    fn follow_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &self.slides else {
            return;
        };
        let (index, said) = (slides.slide, slides.current().map(|slide| slide.notes()));
        let said = said.unwrap_or_default();
        let was = slides.notes.as_ref();
        if was.is_some_and(|notes| notes.slide == index && notes.said == said) {
            return;
        }
        let was = was.filter(|notes| notes.slide == index);
        let has_focus = was.is_some_and(|notes| notes.editor.focus_handle(cx).is_focused(window));
        let main = self.editor.read(cx);
        let (fields, resources) = (main.package_fields().cloned(), main.resources());
        let editor = cx.new(|cx| {
            let mut editor = Editor::from_bytes(said.as_bytes(), cx).expect("text");
            editor.set_accessible_names(tr("slides-notes"), tr("slides-notes"));
            editor.set_missing_reference_label(crate::diagnostics::missing_reference);
            editor.set_resources(resources, cx);
            editor.set_package_fields(fields, cx);
            editor
        });
        let focus = editor.focus_handle(cx);
        let subscriptions = [
            cx.subscribe_in(&editor, window, |view, _, event, window, cx| match event {
                EditorEvent::Edited {
                    is_received: false, ..
                } => {
                    view.write_notes(window, cx);
                }
                EditorEvent::SelectionChanged => cx.notify(),
                EditorEvent::PointerSelected => view.paint_look(window, cx),
                EditorEvent::PasteFolio(_) => {
                    window.dispatch_action(Box::new(PasteAndMatchStyle), cx);
                }
                _ => {}
            }),
            cx.on_focus(&focus, window, |view, window, cx| {
                view.finish_writing(window, cx);
                if let Some(slides) = &mut view.slides {
                    slides.choose(None);
                    if let Some(notes) = &mut slides.notes {
                        notes.is_active = true;
                    }
                }
                cx.notify();
            }),
        ];
        if has_focus {
            focus.focus(window, cx);
        }
        if let Some(slides) = &mut self.slides {
            slides.notes = Some(Notes {
                slide: index,
                syntax: parse(&said),
                said,
                editor,
                is_active: has_focus,
                is_written: false,
                _subscriptions: subscriptions,
            });
        }
    }

    /// What others wrote goes in between the words that somebody writes.
    pub(super) fn follow_said(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let said = slides.deck.slide(slides.slide).map(|slide| slide.notes());
        let notes = slides.notes.as_mut();
        let notes = notes.filter(|notes| notes.slide == slides.slide);
        let Some((notes, said)) = notes.zip(said).filter(|(notes, said)| notes.said != *said)
        else {
            return;
        };
        notes.editor.update(cx, |editor, cx| {
            let edits = edits_between(&editor.snapshot().text(), &said, Vec::new());
            if !edits.is_empty() {
                editor.receive(edits, window, cx);
            }
        });
        notes.syntax = parse(&said);
        notes.said = said;
    }

    /// Whether these words are a step to undo.
    pub(super) fn write_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(slides) = &self.slides else {
            return false;
        };
        let Some(notes) = &slides.notes else {
            return false;
        };
        let (index, continues) = (notes.slide, notes.is_written);
        let words = notes.editor.read(cx).snapshot().text();
        let change = |deck: &mut Deck| {
            let slide = deck.slide_mut(index);
            slide.is_some_and(|slide| slide.write_notes(&words))
        };
        let is_changed = self.change_deck(continues, change, window, cx);
        let Some(slides) = &mut self.slides else {
            return false;
        };
        let said = slides.deck.slide(index).map(|slide| slide.notes());
        let Some(notes) = &mut slides.notes else {
            return false;
        };
        notes.said = said.unwrap_or_default();
        notes.syntax = parse(&words);
        notes.is_written |= is_changed;
        cx.notify();
        notes.is_written
    }

    /// Puts the caret into the notes, which are on the screen with the next frame.
    pub(crate) fn go_to_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_notes(window, cx);
        let notes = self
            .slides
            .as_ref()
            .and_then(|slides| slides.notes.as_ref());
        if let Some(notes) = notes {
            notes.editor.focus_handle(cx).focus(window, cx);
        }
    }

    /// `None` where somebody hid them, and where all slides are on the screen.
    pub(super) fn render_notes(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let slides = self.slides.as_mut()?;
        if slides.is_all() || slides.count() == 0 || !cx.global::<Settings>().slide_notes {
            let had_focus = slides.notes.take().is_some_and(|notes| {
                let focus = notes.editor.focus_handle(cx);
                focus.is_focused(window)
            });
            if had_focus {
                slides.focus.clone().focus(window, cx);
            }
            return None;
        }
        self.follow_notes(window, cx);
        let fields = self.editor.read(cx).package_fields().cloned();
        let slides = self.slides.as_ref()?;
        let notes = slides.notes.as_ref()?;
        let editor = notes.editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_appearance(
                EditorAppearance {
                    line_numbers: false,
                    page: Some(PageStyle {
                        margin: Pixels::ZERO,
                        desk: Pixels::ZERO,
                        text_inset: metrics::S12,
                        radius: Pixels::ZERO,
                        background: transparent_black(),
                        trailing: false,
                    }),
                    ..EditorAppearance::default()
                },
                cx,
            );
            editor.set_spelling(spelling_options(cx), cx);
            editor.set_smart_typing(cx.global::<Settings>().editor.smart_typing);
            editor.set_formatted(Some(formatted_options(p.dark, false)), cx);
            editor.set_package_fields(fields, cx);
        });
        let hint = notes.said.is_empty() && editor.read(cx).snapshot().text().is_empty();
        let hint = hint.then(|| {
            div()
                .absolute()
                .top(metrics::S12)
                .left(metrics::S12)
                .text_color(p.muted)
                .child(tr("slides-notes-hint"))
        });
        let size = metrics::text(cx);
        let pane = div()
            .id("slide-notes")
            .key_context("SlideNotes")
            .role(Role::Group)
            .aria_label(tr("slides-notes"))
            .test_support()
            .relative()
            .flex_none()
            .h(px(slides.notes_height.unwrap_or(HEIGHT)))
            .w_full()
            .overflow_hidden()
            .bg(p.paper)
            .border_t(metrics::SEPARATOR)
            .border_color(p.border)
            .text_size(size)
            .line_height(size * LINE)
            .text_color(p.ink)
            .cursor_text()
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && let Some(slides) = &view.slides
                {
                    slides.focus.clone().focus(window, cx);
                    view.finish_writing(window, cx);
                    cx.stop_propagation();
                }
            }))
            .children(hint)
            .child(editor)
            .child(
                resize_handle("resize-notes", Axis::Vertical)
                    .inside(HandleEdge::Leading)
                    .on_drag(NotesEdge, |_, _, _, cx| cx.new(|_| NotesEdge)),
            );
        Some(pane.into_any_element())
    }

    /// The room in which the edge of the notes is dragged.
    pub(super) fn watch_notes_edge(room: Div, cx: &Context<Self>) -> Div {
        room.on_drag_move(
            cx.listener(|view, event: &DragMoveEvent<NotesEdge>, _, cx| {
                let bounds = event.bounds;
                let height = f32::from(bounds.bottom() - event.event.position.y);
                let most = (f32::from(bounds.size.height) * MOST).max(LEAST);
                if let Some(slides) = &mut view.slides {
                    slides.notes_height = Some(height.clamp(LEAST, most));
                    cx.notify();
                }
            }),
        )
    }
}
