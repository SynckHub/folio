//! Automatic numbers under the pointer. A click on a number puts the caret at
//! the start of its text and picks the number, so commands act on that line
//! and typing never replaces the number.

use std::ops::Range;

use gpui::{Context, Pixels, Point, Window};

use crate::{
    EditKind, Editor, EditorEvent, Selection,
    projection::{Block, Treatment},
};

impl Block {
    /// The source of this block's automatic number, and where its text starts.
    pub(crate) fn number(&self) -> Option<(Range<usize>, usize)> {
        let number = self
            .segments_at(0..self.prefix_end)
            .iter()
            .find(|segment| segment.treatment == Treatment::Number && !segment.is_review_inlay())?;
        Some((number.source.clone(), self.source_at(self.prefix_end)))
    }
}

impl Editor {
    /// The source of the number picked with the pointer.
    pub fn picked_number(&self) -> Option<Range<usize>> {
        if !self.number_picked || self.composition.is_some() || self.drag.is_some() {
            return None;
        }
        self.number_at_caret()
    }

    fn number_at_caret(&self) -> Option<Range<usize>> {
        let options = self.formatted.as_ref()?;
        let [caret] = self.selections()[..] else {
            return None;
        };
        let projection = self.projection.as_ref()?.borrow();
        let (_, block) = projection.at(caret.head, options.show_markup);
        let (number, text) = block.number()?;
        (caret == Selection::caret(text)).then_some(number)
    }

    /// Pick the number under the pointer, once a click on it has put the caret
    /// at the start of its text.
    pub(crate) fn pick_number(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(viewport) = &self.viewport
            && let Some(text) = viewport.number_text_at(at)
            && self.selections() == [Selection::caret(text)]
        {
            self.number_picked = true;
            cx.notify();
        }
    }

    /// A double click on a number asks where it starts.
    pub(crate) fn number_double_click(
        &mut self,
        text: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_selections(vec![Selection::caret(text)], window, cx);
        self.number_picked = true;
        cx.emit(EditorEvent::OpenNumberStart);
    }

    #[cfg(debug_assertions)]
    pub fn feedback_pick_number(
        &mut self,
        text: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_selections(vec![Selection::caret(text)], window, cx);
        self.number_picked = true;
    }

    /// An edit keeps the number picked only while the caret stays beside it.
    pub(crate) fn keep_picked_number(&mut self) {
        self.number_picked = self.number_picked && self.number_at_caret().is_some();
    }

    /// Take away the picked number and keep its text, as Backspace and Delete do.
    pub fn remove_picked_number(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mut number) = self.picked_number() else {
            return false;
        };
        let caret = {
            let projection = self.projection.as_ref().unwrap().borrow();
            let after = &projection.syntax.source()[number.end..];
            number.end += usize::from(after.starts_with(' '));
            Selection::caret(self.document.primary().head - number.len())
        };
        self.apply_edits(
            vec![(number, String::new())],
            vec![caret],
            EditKind::Command,
            window,
            cx,
        );
        true
    }
}
