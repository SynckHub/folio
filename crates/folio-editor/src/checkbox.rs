//! A click ticks a checkbox in Rich Text.
use folio_format::commands::ticked;
use gpui::{Context, MouseUpEvent, Pixels, Point, Window};

use crate::{EditKind, Editor, Selection, layout::Viewport};

impl Editor {
    /// Where the checkbox under the pointer is, and its other state.
    pub(crate) fn checkbox_at(
        &self,
        view: &Viewport,
        position: Point<Pixels>,
    ) -> Option<(usize, char)> {
        self.formatted
            .as_ref()
            .filter(|options| !options.show_markup)?;
        let at = view.source_character_at(position)?;
        let projection = self.projection.as_ref()?.borrow();
        let checkbox = projection.syntax.source().get(at..)?.chars().next()?;
        Some((at, ticked(checkbox)?))
    }

    /// Tick the checkbox under the pointer, once a click on it has put the caret
    /// beside it. A drag from there selects text.
    pub(crate) fn click_checkbox(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let checkbox = self
            .viewport
            .as_ref()
            .and_then(|view| self.checkbox_at(view, event.position));
        let Some((at, other)) = checkbox.filter(|_| !event.modifiers.modified()) else {
            return;
        };
        let place = at..at + other.len_utf8();
        let caret = self.document.primary();
        if self.selections() == [Selection::caret(caret.head)]
            && (place.start..=place.end).contains(&caret.head)
        {
            let edits = vec![(place, other.to_string())];
            self.apply_edits(edits, vec![caret], EditKind::Command, window, cx);
        }
    }
}
