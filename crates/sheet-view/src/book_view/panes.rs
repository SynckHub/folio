//! The parts of the page that one sees at once: all of it, or two parts of a long sheet, one
//! above the other. One is in one of them, and all else works in that one.
use std::{collections::HashMap, rc::Rc};

use gpui_kit::*;
use sheet_core::Id;
use shell::{metrics, page_scrollbar::PageScrollbar, palette::Palette};

use super::{
    BookView, TextBlock,
    page::{PageFrame, PageScroll, SidewaysScroll, Stays},
    text,
};
use crate::shape::Shape;

/// A part of the page that would be less high is closed.
const LEAST: Pixels = px(72.);
/// Between the two parts.
const EDGE: Pixels = px(4.);

/// How a part of the page shows the sheet.
pub(super) struct Pane {
    pub is_low: bool,
    pub scroll: PageScroll,
    pub scrollbar: PageScrollbar<PageScroll>,
    pub sideways: HashMap<Id, PageScrollbar<SidewaysScroll>>,
    pub frame: PageFrame,
    pub shapes: HashMap<Id, Rc<Shape>>,
    /// How many empty rows are shown after the end of a grid that has something
    /// under it.
    pub tails: HashMap<Id, u32>,
    pub texts: HashMap<text::Key, TextBlock>,
    /// The state, the tab and the comment that the texts have marks for.
    pub words_of: Option<(u64, usize, Option<String>)>,
    /// The selection moved and has to be seen.
    pub reveal: bool,
    /// The block that has to be seen from its beginning.
    pub to_top: Option<usize>,
    /// The block that was just added, to be brought into view.
    pub added: Option<usize>,
    /// What stays where it is once the page has its new size.
    pub stays: Option<Stays>,
}

impl Pane {
    pub fn new(is_low: bool, top: f64) -> Self {
        let scroll = PageScroll::default();
        scroll.set_top(top);
        Self {
            is_low,
            scrollbar: PageScrollbar::new(scroll.clone()),
            scroll,
            sideways: HashMap::new(),
            frame: PageFrame::default(),
            shapes: HashMap::new(),
            tails: HashMap::new(),
            texts: HashMap::new(),
            words_of: None,
            reveal: false,
            to_top: None,
            added: None,
            stays: None,
        }
    }
}

pub(super) struct Split {
    /// The part where one is not.
    other: Pane,
    /// Something is done for that one now, which has changed places with the one where one is.
    is_away: bool,
    /// How much of the height the upper one has.
    share: f32,
    is_dragged: bool,
}

/// How a sheet was split when one went to another.
#[derive(Clone, Copy)]
pub(super) struct WasSplit {
    is_low: bool,
    other_top: f64,
    share: f32,
}

impl BookView {
    pub(crate) fn is_split(&self) -> bool {
        self.split.is_some()
    }

    /// Whether what is done now is for the part where one is.
    pub(super) fn is_here(&self) -> bool {
        self.split.as_ref().is_none_or(|split| !split.is_away)
    }

    fn swap(&mut self) {
        if let Some(split) = &mut self.split {
            std::mem::swap(&mut self.pane, &mut split.other);
        }
    }

    /// Does something for one of the parts, and one stays in the part where one is.
    pub(super) fn in_pane<T>(&mut self, is_low: bool, act: impl FnOnce(&mut Self) -> T) -> T {
        if self.pane.is_low == is_low || self.split.is_none() {
            return act(self);
        }
        let set_away = |view: &mut Self, is_away| {
            if let Some(split) = &mut view.split {
                split.is_away = is_away;
            }
        };
        self.swap();
        set_away(self, true);
        let done = act(self);
        set_away(self, false);
        self.swap();
        done
    }

    pub(crate) fn in_each_pane(&mut self, mut act: impl FnMut(&mut Self)) {
        act(self);
        let is_low = self.pane.is_low;
        if self.is_split() {
            self.in_pane(!is_low, act);
        }
    }

    /// Goes to a part of the page.
    pub(crate) fn go_to_pane(&mut self, is_low: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.is_low == is_low || self.split.is_none() {
            return;
        }
        if self.focused_text(window, cx).is_some() {
            self.focus_view(window, cx);
        }
        self.swap();
        cx.notify();
    }

    /// What one sees stays where it is, and each half of it then goes its own way.
    pub(super) fn split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_split() {
            self.close_pane(!self.pane.is_low, window, cx);
            return;
        }
        let card = self.pane.frame.card;
        let half = f64::from(card.size.height) / 2.;
        let active = self.selected.as_ref().map(|now| (now.id, now.active));
        let active = active.and_then(|(id, cell)| self.cell_rect(id, cell));
        let is_low = active.is_some_and(|cell| cell.top() >= card.center().y);
        let top = self.pane.scroll.top();
        self.pane
            .scroll
            .set_top(if is_low { top + half } else { top });
        let other_top = if is_low { top } else { top + half };
        self.split_as(WasSplit {
            is_low,
            other_top,
            share: 0.5,
        });
        cx.notify();
    }

    pub(super) fn split_as(&mut self, was: WasSplit) {
        self.pane.is_low = was.is_low;
        self.split = Some(Split {
            other: Pane::new(!was.is_low, was.other_top),
            is_away: false,
            share: was.share,
            is_dragged: false,
        });
    }

    /// The sheet is seen whole again, and as it was split.
    pub(super) fn take_split(&mut self) -> Option<WasSplit> {
        let split = self.split.take()?;
        let is_low = std::mem::take(&mut self.pane.is_low);
        Some(WasSplit {
            is_low,
            other_top: split.other.scroll.top(),
            share: split.share,
        })
    }

    fn close_pane(&mut self, is_low: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_pane(!is_low, window, cx);
        self.take_split();
        cx.notify();
    }

    /// The page, or its two parts with the line between them, which one drags.
    pub(super) fn panes(&self, cx: &Context<Self>) -> Div {
        let pane = |pane: &Pane| {
            div()
                .relative()
                .min_h(Pixels::ZERO)
                .child(self.page(pane, cx))
                // Inside the card, beside the cells.
                .child(pane.scrollbar.overlay().right(metrics::S8))
        };
        let all = div().size_full().flex().flex_col();
        let Some(split) = &self.split else {
            return all.child(pane(&self.pane).flex_1());
        };
        let (upper, lower) = match self.pane.is_low {
            true => (&split.other, &self.pane),
            false => (&self.pane, &split.other),
        };
        all.child(pane(upper).h(relative(split.share)).flex_none())
            .child(self.edge(split.is_dragged, cx))
            .child(pane(lower).flex_1())
    }

    fn edge(&self, is_dragged: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::interface(cx);
        let view = cx.weak_entity();
        // Also while the pointer is far from the edge.
        let follows = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                if !is_dragged {
                    return;
                }
                window.set_window_cursor_style(CursorStyle::ResizeRow);
                let moved = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moved.update(cx, |view, cx| view.drag_edge(event.position.y, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = view.update(cx, |view, cx| view.drop_edge(window, cx));
                    }
                });
            },
        );
        div()
            .id("split-edge")
            .test_support()
            .relative()
            .flex_none()
            .h(EDGE)
            .mx(metrics::S8)
            .bg(if is_dragged { p.accent } else { p.border })
            .hover(|edge| edge.bg(p.accent))
            .cursor(CursorStyle::ResizeRow)
            .child(follows.absolute().size_full())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        view.split(window, cx);
                    } else if let Some(split) = &mut view.split {
                        split.is_dragged = true;
                    }
                    cx.notify();
                }),
            )
    }

    /// The top of the upper part and the end of the lower one.
    fn room_of_panes(&self) -> Option<(Pixels, Pixels)> {
        let other = self.split.as_ref()?.other.frame.card;
        let here = self.pane.frame.card;
        Some((
            here.top().min(other.top()),
            here.bottom().max(other.bottom()),
        ))
    }

    fn drag_edge(&mut self, to: Pixels, cx: &mut Context<Self>) {
        if let Some((top, end)) = self.room_of_panes()
            && let Some(split) = &mut self.split
        {
            split.share = ((to - top) / (end - top)).clamp(0., 1.);
            cx.notify();
        }
    }

    /// At the top or at the end of the page the line is gone.
    fn drop_edge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((top, end)) = self.room_of_panes() else {
            return;
        };
        let split = self.split.as_mut().expect("it has a room");
        split.is_dragged = false;
        let upper = (end - top) * split.share;
        if upper < LEAST {
            self.close_pane(false, window, cx);
        } else if end - top - upper < LEAST {
            self.close_pane(true, window, cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn tops(&self) -> (f64, Option<f64>) {
        let other = self.split.as_ref().map(|split| split.other.scroll.top());
        (self.pane.scroll.top(), other)
    }
}
