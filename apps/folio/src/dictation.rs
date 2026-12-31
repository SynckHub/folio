//! Speaking into the document, the sheet or the presentation in front, from the bar that floats
//! over its end.
use std::{cell::Cell, ops::Range, rc::Rc};

use folio_editor::{Editor, EditorEvent};
use gpui_kit::{prelude::*, *};
use sheet_view::{BookView, spoken_cells};
use shell::{
    agent::{AssistantSettings as _, Assistants, ChatWorkspace as _},
    dictation::{self, Dictation, Edit, Stand, Text, Wanted, difference},
    metrics,
};

use crate::{
    document_view::DocumentView, documents::Mode, palette::Palette, preferences::Settings,
    slides::spoken_slides, tabs::TabId, workspace::Workspace,
};

/// What is in front and takes what is said.
#[derive(Clone, PartialEq)]
pub(crate) enum Spoken {
    Text(Entity<Editor>),
    /// The texts of a presentation, while its slides are on the screen.
    Slides(Entity<DocumentView>),
    /// The cells of one sheet of a book.
    Cells(Entity<BookView>, u32),
}

/// Writes into editors what is said, as if it were typed.
#[derive(Default)]
pub(crate) struct Written {
    /// The text after the last words, while nobody changed it since.
    last: Cell<Option<(EntityId, u64)>>,
}

impl Written {
    pub fn write(
        &self,
        editor: &Entity<Editor>,
        edit: Edit,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let now = (editor.entity_id(), editor.read(cx).snapshot().generation());
        self.put(editor, edit, self.last.get() == Some(now), window, cx)
    }

    /// One undo takes it back with what was written before, if it `goes_on` with that.
    pub fn put(
        &self,
        editor: &Entity<Editor>,
        edit: Edit,
        goes_on: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Edit {
            range,
            text,
            selection,
            is_first,
        } = edit;
        let is_written = editor.update(cx, |editor, cx| {
            if is_first {
                return editor.dictate(range, &text, window, cx);
            }
            // Only what is new in what was heard, which may be long.
            let was: String = editor.snapshot().text_for_range(range.clone()).collect();
            let (old, new) = difference(&was, &text);
            let change = range.start + old.start..range.start + old.end;
            if change.is_empty() && new.is_empty() {
                return true;
            }
            // One undo takes back a sentence.
            let is_next = change.is_empty()
                && was[..old.start].ends_with(['.', '?', '!', '…', '。', '？', '！']);
            editor.redictate(
                change,
                &text[new],
                selection,
                goes_on && !is_next,
                window,
                cx,
            )
        });
        let generation = editor.read(cx).snapshot().generation();
        self.last.set(Some((editor.entity_id(), generation)));
        is_written
    }
}

/// The text of a document.
struct SpokenText {
    editor: Entity<Editor>,
    written: Written,
}

impl Text for SpokenText {
    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.editor.focus_handle(cx).focus(window, cx);
    }

    fn follow(&self, window: &mut Window, cx: &mut Context<Dictation>) -> Subscription {
        cx.subscribe_in(&self.editor, window, |dictation, _, event, window, cx| {
            match event {
                EditorEvent::Edited {
                    edits,
                    snapshot,
                    is_received,
                } => {
                    if *is_received {
                        let edits: Vec<_> = edits
                            .iter()
                            .map(|edit| (edit.old.clone(), edit.new.clone()))
                            .collect();
                        dictation.others_wrote(&edits, &snapshot.text());
                    }
                }
                EditorEvent::SelectionChanged => {}
                _ => return,
            }
            dictation.follow(false, window, cx);
        })
    }

    fn text(&self, cx: &App) -> String {
        self.editor.read(cx).snapshot().text().to_string()
    }

    fn selection(&self, cx: &App) -> Range<usize> {
        self.editor.read(cx).selections()[0].range()
    }

    fn is_composing(&self, cx: &App) -> bool {
        self.editor.read(cx).marked().is_some()
    }

    fn end_composing(&self, window: &mut Window, cx: &mut App) {
        self.editor
            .update(cx, |editor, cx| editor.finish_composition(window, cx));
    }

    fn write(&self, edit: Edit, window: &mut Window, cx: &mut App) -> bool {
        self.written.write(&self.editor, edit, window, cx)
    }

    /// One undo brings it back.
    fn take_back(&self, edits: Vec<Edit>, window: &mut Window, cx: &mut App) {
        for (index, edit) in edits.into_iter().enumerate() {
            self.written.put(&self.editor, edit, index > 0, window, cx);
        }
    }
}

impl Workspace {
    pub(crate) fn see_dictation(&self, cx: &mut Context<Self>) {
        cx.observe(&self.dictation, |_, _, cx| cx.notify()).detach();
    }

    fn spoken_into(&self, cx: &App) -> Option<Spoken> {
        let id = match self.tabs.active_tab()? {
            TabId::Document(id) => id,
            TabId::Sheet(id, sheet) => {
                let view = &self.book(id)?.view;
                let book = view.read(cx);
                if let Some(source) = book.plain_editor() {
                    let takes = !source.read(cx).is_fixed();
                    return takes.then(|| Spoken::Text(source.clone()));
                }
                return book
                    .takes_speech()
                    .then(|| Spoken::Cells(view.clone(), sheet));
            }
            _ => return None,
        };
        let tab = self
            .tabs
            .get(id)
            .filter(|_| !self.tabs.is_unavailable(id))?;
        let view = tab.read(cx);
        if view.shows_slides() {
            return view.takes_speech().then(|| Spoken::Slides(tab.clone()));
        }
        let editor = view.text_target().1;
        let takes = view.mode != Mode::Output && !editor.read(cx).is_fixed();
        takes.then(|| Spoken::Text(editor.clone()))
    }

    /// Nothing is written out of sight, and the last lines stay above the bar.
    pub(crate) fn sync_dictation(&mut self, cx: &mut Context<Self>) {
        let is_shown = cx.global::<Settings>().dictation_bar;
        let front = self.spoken_into(cx).filter(|_| is_shown);
        if self.dictation.read(cx).is_active(cx) {
            if front != self.dictated {
                self.dictation.update(cx, Dictation::stop);
            }
        } else {
            self.dictated = None;
        }
        if let Some(Spoken::Text(editor)) = front.or_else(|| self.spoken_into(cx)) {
            let bar = metrics::DICTATION_GRIP + dictation::bar_height(cx);
            let foot = if is_shown {
                bar + 2. * metrics::S8
            } else {
                Pixels::ZERO
            };
            editor.update(cx, |editor, _| editor.set_foot(foot));
        }
    }

    fn dictate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(front) = self.spoken_into(cx) else {
            return;
        };
        self.dictated = Some(front.clone());
        Assistants::look_for_languages(false, cx);
        let text: Rc<dyn Text> = match front {
            Spoken::Text(editor) => Rc::new(SpokenText {
                editor,
                written: Written::default(),
            }),
            Spoken::Slides(view) => spoken_slides(view),
            Spoken::Cells(view, _) => spoken_cells(view, cx),
        };
        let wanted = Wanted::now::<Settings>(cx);
        self.dictation.update(cx, |dictation, cx| {
            dictation.start(text, wanted, window, cx)
        });
    }

    /// Where the bar of the file in front stands. It is there wherever one can write, also while
    /// no text or cell is chosen that would take the words, so that it does not come and go.
    fn dictation_stand<'a>(&'a self, cx: &'a App) -> Option<&'a Stand> {
        if let TabId::Sheet(id, _) = self.tabs.active_tab()? {
            let view = self.book(id)?.view.read(cx);
            let is_there = view.is_writable() || self.spoken_into(cx).is_some();
            return is_there.then_some(&view.dictation_bar);
        }
        let view = self.tabs.active()?.read(cx);
        let is_there = match view.shows_slides() {
            true => view.may_write(),
            false => self.spoken_into(cx).is_some(),
        };
        is_there.then_some(&view.dictation_bar)
    }

    /// Over the end of what takes what is said, or where it was put.
    pub(crate) fn dictation_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let stand = self.dictation_stand(cx)?;
        let is_shown = cx.global::<Settings>().dictation_bar;
        if !is_shown || !self.dictation.read(cx).is_possible(cx) {
            return None;
        }
        let workspace = cx.weak_entity();
        let (start, turn, hide) = (workspace.clone(), workspace.clone(), workspace);
        let bar = dictation::bar(
            stand,
            &self.dictation,
            cx.global::<Settings>().assistants(),
            dictation::On {
                start: self.spoken_into(cx).map(|_| -> dictation::Act {
                    Rc::new(move |window, cx| {
                        let _ = start.update(cx, |workspace, cx| workspace.dictate(window, cx));
                    })
                }),
                hide: Rc::new(move |window, cx| {
                    let _ = hide.update(cx, |workspace, cx| {
                        workspace.run(crate::commands::Command::ToggleDictationBar, window, cx);
                    });
                }),
                language: Rc::new(move |tag, window, cx| {
                    let _ = turn.update(cx, |workspace, cx| {
                        let dictation = workspace.dictation.clone();
                        workspace.dictate_in(&tag, &dictation, window, cx);
                    });
                }),
            },
            Palette::interface(cx),
            cx,
        );
        Some(bar.into_any_element())
    }

    #[cfg(all(target_os = "macos", feature = "layout-capture"))]
    pub(crate) fn stage_dictation(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ear = dictation::testing::Ear::default();
        self.dictation = ear.dictation(window, cx);
        self.see_dictation(cx);
        if let Some(Spoken::Text(editor)) = self.spoken_into(cx) {
            editor.update(cx, |editor, cx| {
                let end = folio_editor::Selection::caret(editor.snapshot().len());
                editor.set_selections(vec![end], window, cx);
            });
        }
        self.dictate(window, cx);
        ear.say(words, false, cx);
    }
}
