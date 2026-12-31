use folio_editor::{BufferSnapshot, Editor, Selection};
use gpui_kit::{prelude::*, *};
use shell::{
    interaction::{OverlayPlacement, floating_overlay, selection_toolbar},
    local_ai::{self, Action, Error, Event, Panel},
    palette::Palette,
};

use super::Workspace;
use crate::{documents::Mode, l10n::tr, tabs::TabId};

pub(super) struct SelectionAction {
    tab: TabId,
    selection: Selection,
    source: BufferSnapshot,
    panel: Entity<Panel>,
    _subscription: Subscription,
}

impl Workspace {
    fn ai_selection(&self, cx: &App) -> Option<(TabId, Entity<Editor>, Selection)> {
        let tab = self.tabs.active_tab()?;
        let editor = match tab {
            TabId::Document(id) => {
                let view = self.tabs.get(id)?.read(cx);
                if view.mode == Mode::Output || view.shows_slides() || self.tabs.is_unavailable(id)
                {
                    return None;
                }
                &view.editor
            }
            TabId::Sheet(..) if !self.output_fills(cx) => {
                self.active_view()?.read(cx).plain_editor()?
            }
            _ => return None,
        };
        let selections = editor.read(cx).selections();
        let [selection] = selections.as_slice() else {
            return None;
        };
        (!selection.range().is_empty()).then(|| (tab, editor.clone(), *selection))
    }

    fn ai_editor(&self, cx: &App) -> Option<Entity<Editor>> {
        let draft = self.local_ai.as_ref()?;
        let (tab, editor, selection) = self.ai_selection(cx)?;
        (draft.tab == tab
            && draft.selection == selection
            && draft.source.generation() == editor.read(cx).snapshot().generation())
        .then_some(editor)
    }

    pub(super) fn sync_local_ai(&mut self, cx: &App) {
        if self.local_ai.is_some() && self.ai_editor(cx).is_none() {
            self.local_ai = None;
        }
    }

    /// Formatting beside a selection made with the pointer, numbering beside a
    /// number, or the open summary or rewrite of the selected text.
    pub(crate) fn selection_controls(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some((editor, controls)) = self.number_controls(p, cx) {
            return Some(above_selection(editor, selection_toolbar(p, controls)));
        }
        if let Some((editor, controls)) = self.contents_controls(p, cx) {
            return Some(above_selection(editor, selection_toolbar(p, controls)));
        }
        let (tab, editor, _) = self.ai_selection(cx)?;
        let view = match tab {
            TabId::Document(id) => Some(self.tabs.get(id)?.read(cx)),
            _ => None,
        };
        if view.is_some_and(|view| view.footnote.is_some()) {
            return None;
        }
        let content = if let Some(action) = &self.local_ai {
            action.panel.clone().into_any_element()
        } else {
            if !editor.read(cx).selected_by_pointer() || !view?.is_document() {
                return None;
            }
            let mut controls = self.formatting_controls(p, cx);
            if local_ai::is_ready() {
                let host = cx.weak_entity();
                controls.push(shell::interaction::toolbar_divider(p).into_any_element());
                controls.extend(local_ai::controls(
                    move |action, window, cx| {
                        let _ = host.update(cx, |workspace, cx| {
                            workspace.start_local_ai(action, window, cx)
                        });
                    },
                    p,
                    cx,
                ));
            }
            selection_toolbar(p, controls).into_any_element()
        };
        Some(above_selection(editor, content))
    }

    pub(crate) fn start_local_ai(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let problem = match local_ai::system().availability().reason() {
            Some(reason) => Some(reason),
            None if self.ai_selection(cx).is_none() => Some(tr("selection-needed")),
            None => None,
        };
        if let Some(problem) = problem {
            self.status = Some(problem);
            cx.notify();
            return;
        }
        self.open_local_ai(Panel::new(action), window, cx);
    }

    pub(crate) fn open_local_ai(
        &mut self,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((tab, editor, selection)) = self.ai_selection(cx) else {
            return;
        };
        let source = editor.read(cx).snapshot().clone();
        let range = selection.range();
        let text = if range.len() > local_ai::MAX_SELECTION_BYTES {
            Err(Error::TooLong)
        } else {
            Ok(source.text_for_range(range).collect())
        };
        let panel = cx.new(|_| panel);
        let _subscription =
            cx.subscribe_in(&panel, window, |workspace, panel, event, window, cx| {
                if workspace
                    .local_ai
                    .as_ref()
                    .is_none_or(|action| action.panel != *panel)
                {
                    return;
                }
                match event {
                    Event::Close => {
                        workspace.local_ai = None;
                        workspace.focus_document(window, cx);
                        cx.notify();
                    }
                    Event::Accept(replacement) => {
                        workspace.accept_local_ai(replacement, window, cx)
                    }
                }
            });
        self.local_ai = Some(SelectionAction {
            tab,
            selection,
            source,
            panel: panel.clone(),
            _subscription,
        });
        panel.update(cx, |panel, cx| panel.selection(text, true, window, cx));
        cx.notify();
    }

    fn accept_local_ai(&mut self, replacement: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.ai_editor(cx) else {
            self.sync_local_ai(cx);
            cx.notify();
            return;
        };
        let action = self.local_ai.as_ref().unwrap();
        let range = action.selection.range();
        let applied = editor.update(cx, |editor, cx| {
            editor.replace_match(range, replacement, window, cx)
        });
        if applied {
            self.local_ai = None;
            self.focus_document(window, cx);
            cx.notify();
        } else {
            action.panel.update(cx, Panel::copy_only);
        }
    }
}

fn above_selection(editor: Entity<Editor>, content: impl IntoElement) -> AnyElement {
    floating_overlay(
        OverlayPlacement::Above,
        move |_, cx| editor.read(cx).selection_anchor(),
        content.into_any_element(),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests;
