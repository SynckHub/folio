use gpui_kit::*;

use crate::{
    Affinity, Drag, Editor, Selection,
    clipboard::CopyRange,
    layout::{Caret, Viewport},
};

const THRESHOLD: f32 = 4.;

pub(super) struct TextDrag {
    origin: Point<Pixels>,
    press: Caret,
    copied: Vec<CopyRange>,
    pub active: bool,
    _blur: Subscription,
}

impl TextDrag {
    pub fn advance(&mut self, position: Point<Pixels>) {
        let delta = position - self.origin;
        self.active |= f32::from(delta.x).hypot(f32::from(delta.y)) >= THRESHOLD;
    }
}

impl Editor {
    pub(super) fn arm_text_drag(
        &mut self,
        view: &Viewport,
        press: Caret,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.click_count > 1
            || (event.modifiers.number_of_modifiers() != 0
                && !(event.modifiers.number_of_modifiers() == 1 && copy_modifier(event.modifiers)))
            || view.layout.in_gutter(event.position.x)
            || !self.selections().into_iter().any(|selection| {
                let range = selection.range();
                !range.is_empty() && view.selection_at(event.position, range)
            })
        {
            return false;
        }
        self.row_settle = None;
        self.drag = Some(Drag::Text(TextDrag {
            origin: event.position,
            press,
            copied: self.copy_ranges(None),
            active: false,
            _blur: cx.on_blur(&self.focus, window, |editor, _, cx| {
                if editor.cancel_text_drag() {
                    cx.notify();
                }
            }),
        }));
        true
    }

    pub(super) fn active_text_drag(&self) -> Option<&TextDrag> {
        match &self.drag {
            Some(Drag::Text(drag)) if drag.active => Some(drag),
            _ => None,
        }
    }

    pub(super) fn cancel_text_drag(&mut self) -> bool {
        if matches!(self.drag, Some(Drag::Text(_))) {
            self.drag = None;
            true
        } else {
            false
        }
    }

    pub(super) fn text_drop_target(
        &self,
        drag: &TextDrag,
        view: &Viewport,
        position: Point<Pixels>,
        copy: bool,
    ) -> Option<(Caret, Bounds<Pixels>)> {
        if !self.visible_bounds.contains(&position) || view.layout.in_gutter(position.x) {
            return None;
        }
        let caret = view.hit(position);
        let offset = self.text_drag_destination(&drag.copied, caret.offset, copy)?;
        let caret = if offset == caret.offset {
            caret
        } else {
            Caret {
                offset,
                affinity: Affinity::After,
            }
        };
        Some((caret, view.caret_bounds(caret)?))
    }

    pub(super) fn finish_text_drag(
        &mut self,
        event: &MouseUpEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Drag::Text(mut drag)) = self.drag.take() else {
            return;
        };
        cx.notify();
        if !inside {
            return;
        }
        drag.advance(event.position);
        if !drag.active {
            self.select(
                vec![Selection::caret(drag.press.offset)],
                drag.press.affinity,
                false,
                window,
                cx,
            );
            self.pick_number(event.position, cx);
            self.pick_contents(cx);
            self.click_checkbox(event, window, cx);
            return;
        }
        let copy = copy_modifier(event.modifiers);
        self.input_viewport(window);
        if let Some(view) = &self.viewport
            && let Some((caret, _)) = self.text_drop_target(&drag, view, event.position, copy)
        {
            self.drop_text(&drag.copied, caret.offset, copy, window, cx);
        }
    }
}

pub(super) fn copy_modifier(modifiers: Modifiers) -> bool {
    if cfg!(target_os = "windows") {
        modifiers.control
    } else {
        modifiers.alt
    }
}

pub(super) fn cursor(valid: bool, copy: bool) -> CursorStyle {
    if !valid {
        CursorStyle::OperationNotAllowed
    } else if copy {
        CursorStyle::DragCopy
    } else if cfg!(target_os = "windows") {
        CursorStyle::PointingHand
    } else {
        CursorStyle::ClosedHand
    }
}

pub(super) fn paint_drop_caret(rect: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    window.paint_quad(fill(
        Bounds::new(
            point(rect.left() - px(0.5), rect.top()),
            size(px(2.5), rect.size.height),
        ),
        color,
    ));
}

// GPUI's Windows backend maps DragCopy to the arrow cursor.
#[cfg(target_os = "windows")]
pub(super) fn paint_copy_badge(
    pointer: Point<Pixels>,
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    let origin = point(
        (pointer.x + px(12.))
            .min(bounds.right() - px(10.))
            .max(bounds.left()),
        (pointer.y + px(14.))
            .min(bounds.bottom() - px(10.))
            .max(bounds.top()),
    );
    let cross = if color.l > 0.6 { black() } else { white() };
    window.paint_quad(fill(Bounds::new(origin, size(px(10.), px(10.))), color));
    for (offset, extent) in [
        (point(px(2.), px(4.)), size(px(6.), px(2.))),
        (point(px(4.), px(2.)), size(px(2.), px(6.))),
    ] {
        window.paint_quad(fill(Bounds::new(origin + offset, extent), cross));
    }
}
