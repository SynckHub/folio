//! The results of a repeat, below its lines.
use gpui_kit::*;

use crate::{Affinity, Editor, EditorEvent, Selection, layout::Viewport};

impl Editor {
    /// Shows or hides the results of the repeat that starts at a place.
    pub(crate) fn toggle_results(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(projection) = &self.projection else {
            return;
        };
        let mut projection = projection.borrow_mut();
        let Some(shows) = projection.shows_results(start) else {
            return;
        };
        projection.shown.insert(start, !shows);
        drop(projection);
        self.folds_changed();
        cx.notify();
    }

    pub(crate) fn results_cursor(
        &self,
        view: &Viewport,
        at: Point<Pixels>,
        window: &Window,
    ) -> Option<CursorStyle> {
        if view.results_label_at(at, window).is_some() {
            return Some(CursorStyle::PointingHand);
        }
        view.results_at(at, window).map(|_| CursorStyle::Arrow)
    }

    /// The label of a repeat shows and hides its results. A click on one of those goes to the line
    /// that it was made of, and following it to its record.
    pub(crate) fn results_mouse_down(
        &mut self,
        view: &Viewport,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(start) = view.results_label_at(event.position, window) {
            self.toggle_results(start, cx);
            return true;
        }
        let Some(results) = view.results_at(event.position, window) else {
            return false;
        };
        let modifiers = event.modifiers;
        if modifiers.number_of_modifiers() == 1
            && modifiers.secondary(cx)
            && let Some((repeat, row)) = results.record_at(event.position)
        {
            let projection = self.projection.as_ref().map(|one| one.borrow());
            let from = projection.and_then(|one| Some(one.repeat_from(repeat)?.to_owned()));
            if let Some(from) = from {
                cx.emit(EditorEvent::FollowRecord { from, row });
            }
            return true;
        }
        let at = results.written_at(event.position);
        self.select(
            vec![Selection::caret(at)],
            Affinity::After,
            true,
            window,
            cx,
        );
        true
    }
}
