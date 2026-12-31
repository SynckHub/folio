//! The table of contents under the pointer. A click on its first line picks it, so what it lists
//! can be chosen beside it. A click on an entry goes to what the entry names.

use std::ops::Range;

use folio_format::{
    ContentsLook,
    commands::{NewWord, set_words_of},
};
use gpui::{Bounds, Context, Pixels, Window, size};

use crate::{EditKind, Editor, Selection, projection::Contents};

impl Editor {
    /// The line of the table of contents and what it says, while the pointer has it picked.
    pub fn picked_contents(&self) -> Option<(Range<usize>, ContentsLook)> {
        if !self.contents_picked || self.composition.is_some() || self.drag.is_some() {
            return None;
        }
        self.contents_at_caret()
    }

    fn contents_at_caret(&self) -> Option<(Range<usize>, ContentsLook)> {
        self.formatted.as_ref()?;
        let [caret] = self.selections()[..] else {
            return None;
        };
        let projection = self.projection.as_ref()?.borrow();
        let Contents::Here(_) = projection.contents else {
            return None;
        };
        let (line, look) = projection.syntax.contents_line()?;
        let span = line.span();
        // The end of the line is on it, and the start of the next one is not.
        let text = span.start..span.start + line.text().trim_end().len();
        let is_on_it = caret.range().is_empty() && (text.start..=text.end).contains(&caret.head);
        is_on_it.then_some((text, look))
    }

    pub(crate) fn pick_contents(&mut self, cx: &mut Context<Self>) {
        if self.contents_at_caret().is_some() {
            self.contents_picked = true;
            cx.notify();
        }
    }

    #[cfg(debug_assertions)]
    pub fn feedback_pick_contents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let line = {
            let projection = self.projection.as_ref().unwrap().borrow();
            let (line, _) = projection.syntax.contents_line().expect("a contents line");
            line.span().start
        };
        self.set_selections(vec![Selection::caret(line)], window, cx);
        self.pick_contents(cx);
    }

    /// An edit keeps it picked only while the caret stays on it.
    pub(crate) fn keep_picked_contents(&mut self) {
        self.contents_picked = self.contents_picked && self.contents_at_caret().is_some();
    }

    /// Where the first line of the picked table is.
    pub(crate) fn picked_contents_bounds(&self) -> Option<Bounds<Pixels>> {
        self.picked_contents()?;
        let caret = self.caret_bounds()?;
        let bounds = Bounds::new(caret.origin, size(caret.size.height, caret.size.height));
        self.visible_bounds.intersects(&bounds).then_some(bounds)
    }

    /// Writes words of the picked table, such as `levels=2`, or takes them away.
    pub fn set_contents_words(
        &mut self,
        words: &[NewWord<'_>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((line, _)) = self.picked_contents() else {
            return;
        };
        let edit = {
            let projection = self.projection.as_ref().unwrap().borrow();
            set_words_of(&projection.syntax, line.start, words)
        };
        let Some(edit) = edit else {
            return;
        };
        let caret = Selection::caret(line.start);
        self.apply_edits(vec![edit], vec![caret], EditKind::Command, window, cx);
        self.contents_picked = true;
        cx.notify();
    }
}
