//! Clean Up Formatting: the document shows how it looks without what nobody chose, and one says
//! whether it stays so.

use std::sync::Arc;

use fluent_bundle::FluentArgs;
use folio_editor::{BufferSnapshot, Editor};
use folio_format::{
    Fields,
    commands::{Selection, clean_up},
    parse,
};
use folio_room::Role;
use gpui_kit::{component::Selectable, prelude::*, *};
use shell::widgets::primary_button;

use crate::{
    chrome::{ButtonLabel, banner, button},
    documents::DocumentView,
    l10n::{tr, tr_args},
    metrics,
    palette::Palette,
    workspace::Workspace,
};

/// What was cleaned, as long as nothing else changes.
pub(crate) struct Cleaning {
    selections: Vec<Selection>,
    is_alone: bool,
    keeps_look: bool,
    lines: usize,
    /// Whether anything is different now.
    is_done: bool,
    after: BufferSnapshot,
    fields: Option<Arc<Fields>>,
}

impl Workspace {
    pub(crate) fn clean_up_formatting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let root = tab.read(cx).folio_path();
        // The page setup is that of all documents of a folio.
        let is_alone = root.is_none_or(|root| self.members(&root, cx).len() <= 1);
        tab.update(cx, |view, cx| {
            // Who may only suggest does not change the page setup.
            let is_alone = is_alone && view.role.is_none_or(|role| role == Role::Edit);
            if view.shown_cleaning(cx).is_some() {
                return;
            }
            let selections = view.format_selections(cx);
            view.clean_up(selections, is_alone, true, window, cx);
        });
    }
}

impl DocumentView {
    fn clean_up(
        &mut self,
        selections: Vec<Selection>,
        is_alone: bool,
        keeps_look: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_document() || self.editor.read(cx).is_fixed() {
            return;
        }
        let before = self.editor.read(cx).package_fields().cloned();
        let old = before.as_deref().cloned().unwrap_or_default();
        // The view learns only later of what was just taken back.
        let document = parse(&self.editor.read(cx).snapshot().text());
        let cleaned = clean_up(
            &document,
            &old,
            &selections,
            is_alone && before.is_some(),
            keeps_look,
        );
        let fields = before.map(|_| Arc::new(cleaned.fields));
        let is_whole = selections.iter().all(|of| of.anchor == of.head);
        let is_done = !cleaned.change.edits.is_empty()
            || fields.as_ref().is_some_and(|fields| **fields != old);
        if !is_done && keeps_look && !(is_whole && is_alone && has_look(&old)) {
            self.notice = Some(tr("clean-up-nothing"));
            cx.notify();
            return;
        }
        let is_allowed = self.editor.update(cx, |editor, cx| {
            editor.apply_change_with_fields(cleaned.change, fields, window, cx)
        });
        if !is_allowed {
            return;
        }
        let editor = self.editor.read(cx);
        self.cleaning = Some(Cleaning {
            selections,
            is_alone,
            keeps_look,
            lines: cleaned.lines,
            is_done,
            after: editor.snapshot().clone(),
            fields: editor.package_fields().cloned(),
        });
        cx.notify();
    }

    /// The document as it was before.
    fn take_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Cleaning> {
        let is_shown = self.shown_cleaning(cx).is_some();
        let cleaning = self.cleaning.take().filter(|_| is_shown)?;
        if cleaning.is_done {
            self.editor
                .update(cx, |editor, cx| editor.undo_or_redo(false, window, cx));
        }
        cx.notify();
        Some(cleaning)
    }

    /// Whatever else one does means that it stays.
    fn shown_cleaning(&self, cx: &App) -> Option<&Cleaning> {
        let editor: &Editor = self.editor.read(cx);
        self.cleaning.as_ref().filter(|cleaning| {
            cleaning.after.is_same(editor.snapshot())
                && cleaning.fields.as_ref() == editor.package_fields()
        })
    }

    pub(crate) fn cleaning_bar(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cleaning = self.shown_cleaning(cx)?;
        let mut args = FluentArgs::new();
        args.set("count", cleaning.lines);
        let is_whole = cleaning.selections.iter().all(|of| of.anchor == of.head);
        let look = |keeps_look: bool, name: &'static str| {
            let is_on = cleaning.keeps_look == keeps_look;
            button(name, p, cx)
                .label_text(tr(name), cx)
                .selected(is_on)
                .toggled(is_on)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if is_on {
                        return;
                    }
                    if let Some(old) = view.take_back(window, cx) {
                        view.clean_up(old.selections, old.is_alone, keeps_look, window, cx);
                    }
                }))
        };
        // The look is that of the whole folio.
        let looks = (is_whole && cleaning.is_alone && cleaning.fields.is_some()).then(|| {
            div()
                .flex()
                .gap(metrics::S4)
                .child(look(true, "clean-up-own-look"))
                .child(look(false, "clean-up-folio-look"))
        });
        let actions = div()
            .flex()
            .gap(metrics::S4)
            .child(
                button("clean-up-cancel", p, cx)
                    .label_text(tr("cancel"), cx)
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.take_back(window, cx);
                    })),
            )
            .child(
                primary_button("clean-up-keep", p, cx)
                    .label_text(tr("clean-up-keep"), cx)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.cleaning = None;
                        cx.notify();
                    })),
            );
        let bar = banner(p)
            .id("clean-up-bar")
            .test_support()
            .justify_between()
            .child(tr_args("clean-up-done", &args))
            .child(
                div()
                    .flex()
                    .gap(metrics::S16)
                    .children(looks)
                    .child(actions),
            );
        Some(bar.into_any_element())
    }
}

/// Whether the page setup says how the text looks.
fn has_look(fields: &Fields) -> bool {
    fields
        .iter()
        .any(|(name, _)| folio_format::commands::is_look(name))
}
