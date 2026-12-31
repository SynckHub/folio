//! Sections that are folded away, and the margin that shows where
//! each begins and ends. To fold is only a way to look at a book, so the file
//! does not have it.
use gpui_kit::{prelude::*, *};
use sheet_core::Id;
use shell::{
    icons::regular,
    metrics,
    palette::Palette,
    widgets::{icon, tooltip},
};

use super::{BookView, page::TITLE, pointer::is_click, text::Key};
use crate::commands::Command;

/// From the edge of the paper to the sections.
pub(super) const MARGIN: f32 = 36.;
const SIGN: f32 = 18.;

impl BookView {
    pub(crate) fn is_folded(&self, block: usize) -> bool {
        !self.folded.is_empty() && self.folded.contains(&self.key(block))
    }

    pub(crate) fn is_section_folded(&self, id: Id) -> bool {
        self.folded.contains(&Key::Section(id))
    }

    /// What one goes to or changes is seen.
    pub(super) fn unfold_section(&mut self, id: Id) {
        self.folded.remove(&Key::Section(id));
    }

    /// The text with the caret is seen.
    pub(super) fn unfold_focused(&mut self, window: &Window, cx: &App) {
        if !self.folded.is_empty()
            && let Some(key) = self.focused_key(window, cx)
        {
            self.folded.remove(&key);
        }
    }

    pub(crate) fn set_folded(
        &mut self,
        block: usize,
        folds: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.key(block);
        if !folds {
            self.folded.remove(&key);
        } else {
            if self.typing.is_some() && !self.commit(window, cx) {
                return;
            }
            if self.focused_key(window, cx) == Some(key) {
                self.focus_view(window, cx);
            }
            self.pane.reveal = false;
            self.folded.insert(key);
        }
        cx.notify();
    }

    pub(super) fn run_fold(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plain.is_some() {
            return;
        }
        match command {
            Command::Fold | Command::Unfold => {
                if let Some(block) = self.block_with_caret(window, cx) {
                    self.set_folded(block, command == Command::Fold, window, cx);
                }
            }
            Command::FoldAll => {
                for block in 0..self.blocks().len() {
                    self.set_folded(block, true, window, cx);
                }
                self.pane.scroll.set_top(0.);
            }
            _ => {
                self.folded.clear();
                self.pane.reveal = true;
                cx.notify();
            }
        }
    }

    /// The block where one writes or where the selected cells are.
    pub(crate) fn block_with_caret(&self, window: &Window, cx: &App) -> Option<usize> {
        if let Some(plain) = &self.plain {
            return plain.block(cx);
        }
        let selected = || Some(Key::Section(self.selected.as_ref()?.id));
        self.block_of(self.focused_key(window, cx).or_else(selected)?)
    }

    /// Beside a block: a line as long as it is, and the sign that folds it. One
    /// takes the block here to put it in another place. It has colour only under the pointer.
    pub(super) fn margin(&self, block: usize, cx: &Context<Self>) -> AnyElement {
        let p = Palette::interface(cx);
        let is_folded = self.is_folded(block);
        let group = SharedString::from(format!("margin-{block}"));
        // Nothing else is to be taken while one drags.
        let lights = !self.is_lifted();
        let command = if is_folded {
            Command::Unfold
        } else {
            Command::Fold
        };
        let glyph = if is_folded {
            regular::CHEVRON_RIGHT
        } else {
            regular::CHEVRON_DOWN
        };
        let label = command.label();
        let sign = div()
            .id(("fold", block))
            .absolute()
            .top(px((TITLE as f32 - SIGN) / 2.))
            .left(px((MARGIN - SIGN) / 2.))
            .size(px(SIGN))
            .flex()
            .items_center()
            .justify_center()
            .rounded(metrics::RADIUS)
            .cursor_pointer()
            .hover(|sign| sign.bg(p.paper))
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_expanded(!is_folded)
            .child(icon(glyph, metrics::SMALL_ICON, p.muted))
            .tooltip(move |window, cx| tooltip(label.clone(), cx).build(window, cx))
            .on_click(cx.listener(move |view, event, window, cx| {
                cx.stop_propagation();
                if is_click(event) {
                    view.set_folded(block, !is_folded, window, cx);
                }
            }));
        let line = div()
            .absolute()
            .left(px((MARGIN - 2.) / 2.))
            .top(px((TITLE as f32 + SIGN) / 2. + 2.))
            .bottom(px(4.))
            .w(px(2.))
            .rounded(px(1.))
            .bg(p.border)
            .when(lights, |line| {
                line.group_hover(group.clone(), |line| line.bg(p.accent))
            });
        div()
            .id(("margin", block))
            .group(group.clone())
            .size_full()
            .relative()
            .cursor(CursorStyle::OpenHand)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .mx(px(3.))
                    .rounded(metrics::RADIUS)
                    .when(lights, |tint| {
                        tint.group_hover(group.clone(), |tint| tint.bg(p.selection))
                    }),
            )
            .when(!is_folded, |margin| margin.child(line))
            .child(sign)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event, window, cx| {
                    view.take_block(block, event, window, cx);
                }),
            )
            .on_click(cx.listener(move |view, event, window, cx| {
                if is_click(event) {
                    view.select_block(block, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let p = Palette::interface(cx);
                    view.open_popup(event.position, window, cx, move |menu, _, _| {
                        menu.item(Command::FoldAll.menu_item(p))
                            .item(Command::UnfoldAll.menu_item(p))
                    });
                }),
            )
            .into_any_element()
    }
}
