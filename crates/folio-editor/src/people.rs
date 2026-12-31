//! Where others in a room are in the text: their cursors, what they have selected, and their
//! names for a moment after they moved.

use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::{
    Editor, Selection,
    buffer::Anchor,
    document::Affinity,
    layout::{Caret, Viewport},
};

/// How long a name stays beside its cursor.
const NAMED: Duration = Duration::from_secs(3);
const NAME_SIZE: Pixels = px(11.);
/// How near the pointer has to be.
const NEAR: Pixels = px(3.);

/// Somebody else in the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Reader {
    /// The same for as long as they are here.
    pub id: u64,
    pub name: SharedString,
    pub color: Hsla,
    pub selections: Vec<Selection>,
}

pub(crate) struct ReaderMark {
    reader: Reader,
    selections: Vec<Selection<Anchor>>,
    moved: Instant,
}

/// The same, ready to paint.
pub(crate) struct ReaderPaint {
    pub color: Hsla,
    pub selections: Vec<Selection>,
    name: SharedString,
    /// They were somewhere else a moment ago.
    has_moved: bool,
}

impl Editor {
    /// Shows these people and nobody else. Their places follow the text until the next time.
    pub fn set_readers(&mut self, readers: Vec<Reader>, cx: &mut Context<Self>) {
        let is_same = readers.len() == self.readers.len()
            && readers.iter().zip(&self.readers).all(|(new, old)| {
                let buffer = &self.document.buffer;
                let places = old.selections.iter().map(|place| place.offsets(buffer));
                *new == old.reader && places.eq(new.selections.iter().copied())
            });
        if is_same {
            return;
        }
        let mut old = std::mem::take(&mut self.readers);
        let now = Instant::now();
        let end = self.document.buffer.len();
        let marks = readers.into_iter().map(|mut reader| {
            reader
                .selections
                .retain(|place| place.anchor.max(place.head) <= end);
            let buffer = &self.document.buffer;
            let known = old.iter().position(|mark| mark.reader.id == reader.id);
            let known = known.map(|at| old.swap_remove(at));
            let stands = known.filter(|mark| {
                let places = mark.selections.iter().map(|place| place.offsets(buffer));
                places.eq(reader.selections.iter().copied())
            });
            let places = reader.selections.iter();
            ReaderMark {
                selections: places.map(|place| place.anchored(buffer)).collect(),
                moved: stands.map_or(now, |mark| mark.moved),
                reader,
            }
        });
        self.readers = marks.collect();
        if self.readers.iter().any(|mark| mark.moved == now) {
            self.names_go = Some(cx.spawn(async move |editor, cx| {
                cx.background_executor().timer(NAMED).await;
                _ = editor.update(cx, |_, cx| cx.notify());
            }));
        }
        cx.notify();
    }

    pub(crate) fn readers(&self) -> Vec<ReaderPaint> {
        let buffer = &self.document.buffer;
        let marks = self.readers.iter().map(|mark| ReaderPaint {
            color: mark.reader.color,
            selections: mark
                .selections
                .iter()
                .map(|place| place.offsets(buffer))
                .collect(),
            name: mark.reader.name.clone(),
            has_moved: mark.moved.elapsed() < NAMED,
        });
        marks.collect()
    }
}

/// Whether the pointer is at a cursor or at the edge of what somebody chose. Paints again when
/// that changes.
pub fn is_pointed_at(rect: Bounds<Pixels>, window: &mut Window) -> bool {
    let around = rect.dilate(NEAR);
    let is_there = around.contains(&window.mouse_position());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
        if phase == DispatchPhase::Bubble && around.contains(&event.position) != is_there {
            window.refresh();
        }
    });
    is_there
}

impl ReaderPaint {
    pub fn paint_cursors(
        &self,
        viewport: &Viewport,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (index, selection) in self.selections.iter().enumerate() {
            let caret = Caret {
                offset: selection.head,
                affinity: Affinity::After,
            };
            let Some(rect) = viewport.caret_bounds(caret) else {
                continue;
            };
            let rect = Bounds::new(rect.origin, size(px(2.), rect.size.height));
            window.paint_quad(fill(rect, self.color));
            let is_named = index == 0 && self.has_moved;
            if !is_pointed_at(rect, window) && !is_named {
                continue;
            }
            let name = self.name.clone();
            let run = TextRun {
                len: name.len(),
                font: window.text_style().font(),
                color: white(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(name, NAME_SIZE, &[run], None);
            let tag = size(line.width + px(8.), px(16.));
            // Above the line, or below the first one.
            let above = rect.top() - tag.height;
            let top = if above < bounds.top() {
                rect.bottom()
            } else {
                above
            };
            let left = rect.left().min(bounds.right() - tag.width);
            let tag = Bounds::new(point(left, top), tag);
            window.paint_quad(fill(tag, self.color).corner_radii(px(3.)));
            let at = tag.origin + point(px(4.), px(0.));
            _ = line.paint(at, tag.size.height, TextAlign::Left, None, window, cx);
        }
    }
}
