//! Cells that lead to an address or to another section.
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use sheet_core::Id;
use sheet_format::{Attribute, Cells, Input, Look, is_address};
use shell::palette::Palette;

use super::{BookView, ask::Question, edits::sentence};
use crate::{commands::Command, frame::Hit, l10n::tr};

/// What someone wrote as a link, as it is in the file. Most leave out the
/// beginning of an address.
fn link_of(text: &str, is_section: impl Fn(&str) -> bool) -> String {
    let has_space = text.contains(char::is_whitespace);
    if text.starts_with('#') || is_address(text) || text.contains("://") {
        text.into()
    } else if is_section(text) {
        format!("#{text}")
    } else if !has_space && !text.contains(':') && text.contains('@') {
        format!("mailto:{text}")
    } else if !has_space && !text.contains(':') && text.contains('.') {
        format!("https://{text}")
    } else {
        text.into()
    }
}

impl BookView {
    pub(crate) fn has_link(&self) -> bool {
        self.active()
            .is_some_and(|(id, row, column)| self.book.link(id, row, column).is_some())
    }

    /// Whether the pointer is on a cell that a click opens now.
    pub(super) fn is_on_link(&self, window: &Window, cx: &App) -> bool {
        let Some((id, Hit::Cell(row, column))) = self.pane.frame.hovered else {
            return false;
        };
        window.modifiers().secondary(cx)
            && !self.can_pick(cx)
            && (self.book.link(id, row, column).is_some()
                || self.book.record_of(id, row, column).is_some())
    }

    pub(super) fn open_link(
        &mut self,
        (id, row, column): (Id, u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.book.link(id, row, column) else {
            return;
        };
        self.notice = None;
        if let Some(name) = link.strip_prefix('#') {
            match self.book.doc().named(name).map(|section| section.id) {
                Some(there) => self.go_to(there, Cells::cell(1, 1), window, cx),
                None => self.notice = Some(tr("link-to-nothing")),
            }
            cx.notify();
            return;
        }
        if !is_address(&link) {
            self.notice = Some(tr("blocked-link"));
            cx.notify();
            return;
        }
        cx.open_url(&link);
    }

    pub(super) fn ask_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, row, column)) = self.active() else {
            return;
        };
        let now = self.book.link(id, row, column).unwrap_or_default();
        let title = tr(if now.is_empty() {
            "insert-link"
        } else {
            "edit-link"
        });
        let field = Question::line("link-destination", now, "link-example");
        let areas = self.areas();
        self.ask(
            title,
            tr("link-about"),
            vec![field],
            window,
            cx,
            move |view, answers, _, cx| {
                let link = link_of(&answers[0], |name| view.book.doc().named(name).is_some());
                let mut look = Look::default();
                let value = if link.is_empty() { "none" } else { &link };
                if let Err(error) = look.try_set(Attribute::Link, value) {
                    view.notice = Some(sentence(&error).into());
                    return false;
                }
                let is_empty = matches!(view.book.input(id, row, column), Input::Empty);
                view.edit_here("step-link", cx, |book| {
                    // An empty cell shows where it leads to.
                    if is_empty && !link.is_empty() {
                        let text = link.trim_start_matches('#').to_string();
                        book.set_input(id, row, column, Input::Text(text))?;
                        if is_address(&link) && book.link(id, row, column).as_ref() == Some(&link) {
                            return Ok(());
                        }
                    }
                    for area in &areas {
                        book.set_look(id, *area, &look)?;
                    }
                    Ok(())
                })
                .is_some()
            },
        );
    }

    /// The lines of a menu about the link of a cell.
    pub(super) fn link_items(menu: PopupMenu, p: Palette) -> PopupMenu {
        let edit = PopupMenuItem::new(tr("edit-link")).action(Command::InsertLink.action());
        menu.item(Command::OpenLink.menu_item(p))
            .item(match Command::EditCell.icon(p) {
                Some(icon) => edit.icon(icon.menu()),
                None => edit,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::link_of;

    #[test]
    fn the_beginning_of_an_address_can_be_left_out() {
        for (written, link) in [
            ("example.com/a", "https://example.com/a"),
            ("http://example.com", "http://example.com"),
            ("ann@example.com", "mailto:ann@example.com"),
            ("Terms", "#Terms"),
            ("#Terms", "#Terms"),
            ("file:///a", "file:///a"),
            ("javascript:a.b", "javascript:a.b"),
            ("two words", "two words"),
        ] {
            assert_eq!(link_of(written, |name| name == "Terms"), link);
        }
    }
}
