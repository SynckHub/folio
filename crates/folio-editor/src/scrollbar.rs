use std::{cell::Cell, collections::BTreeMap, rc::Rc};

use gpui_kit::{base::ScrollbarHandle, *};

pub use shell::PageScrollbar;

#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Metrics {
    pub bounds: Bounds<Pixels>,
    pub offset: Pixels,
    pub height: Pixels,
}

#[derive(Clone, Default)]
pub(crate) struct EditorScrollHandle {
    pub metrics: Rc<Cell<Metrics>>,
    pub requested: Rc<Cell<Option<Pixels>>>,
}

impl ScrollbarHandle for EditorScrollHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.metrics.get().bounds
    }

    fn offset(&self) -> Point<Pixels> {
        // Several wheel packets can arrive between two layout passes.
        point(
            px(0.),
            -self.requested.get().unwrap_or(self.metrics.get().offset),
        )
    }

    fn content_size(&self) -> Size<Pixels> {
        let metrics = self.metrics.get();
        size(metrics.bounds.size.width, metrics.height)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let offset = -offset.y;
        self.requested
            .set((offset != self.metrics.get().offset).then_some(offset));
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Measure {
    pub width: Pixels,
    pub font: Font,
    pub font_size: Pixels,
    pub row_height: Pixels,
}

#[derive(Default)]
pub(crate) struct HeightEstimate {
    measure: Option<Measure>,
    /// Each shaped display block supplies the exact height covering these
    /// source lines. Source lines outside the sampled blocks cost one row.
    measured: BTreeMap<u32, (u32, Pixels)>,
    correction: Pixels,
}

impl HeightEstimate {
    pub fn set_measure(&mut self, measure: Measure) {
        if self.measure.as_ref() != Some(&measure) {
            self.measured.clear();
            self.correction = px(0.);
            self.measure = Some(measure);
        }
    }

    fn default_height(&self) -> Pixels {
        self.measure.as_ref().unwrap().row_height
    }

    pub fn record(&mut self, row: u32, count: u32, height: Pixels) {
        if self.measured.contains_key(&row) || (count == 1 && height == self.default_height()) {
            return;
        }
        self.correction += height - self.default_height() * count as usize;
        self.measured.insert(row, (count, height));
    }

    pub fn height(&self, source_rows: u32) -> Pixels {
        self.default_height() * source_rows as usize + self.correction
    }

    pub fn offset(&self, row: u32) -> Pixels {
        let base = self.default_height();
        base * row as usize
            + self
                .measured
                .range(..row)
                .map(|(_, (count, height))| *height - base * *count as usize)
                .sum::<Pixels>()
    }

    pub fn seek(&self, mut y: Pixels) -> (u32, Pixels) {
        let base = self.default_height();
        let mut row = 0;
        for (&start, &(count, height)) in &self.measured {
            let gap = base * (start - row) as usize;
            if y < gap {
                break;
            }
            y -= gap;
            if y < height {
                return (start, y);
            }
            y -= height;
            row = start + count;
        }
        let count = (y / base).floor() as u32;
        (row + count, y - base * count as usize)
    }
}

#[::core::prelude::v1::test]
fn observed_heights_extend_the_estimate_without_moving_earlier_rows() {
    let mut heights = HeightEstimate::default();
    heights.set_measure(Measure {
        width: px(400.),
        font: font("Inter"),
        font_size: px(12.),
        row_height: px(20.),
    });
    heights.record(0, 3, px(20.));
    heights.record(6, 1, px(40.));
    assert_eq!(heights.height(12), px(220.));
    assert_eq!(heights.offset(3), px(20.));
    assert_eq!(heights.offset(7), px(120.));
    assert_eq!(heights.seek(px(110.)), (6, px(30.)));
    assert_eq!(heights.seek(px(147.)), (8, px(7.)));
    heights.record(11, 1, px(50.));
    assert_eq!(heights.height(12), px(250.));
    assert_eq!(heights.offset(7), px(120.));
}

#[::core::prelude::v1::test]
fn track_click_pages_and_thumb_drag_seeks() {
    let scroll = PageScrollbar::new(EditorScrollHandle::default());
    scroll.handle().metrics.set(Metrics {
        bounds: Bounds::new(point(px(0.), px(0.)), size(px(400.), px(100.))),
        offset: px(200.),
        height: px(1000.),
    });
    scroll.set_offset(point(px(0.), px(-600.)));
    assert_eq!(scroll.handle().requested.take(), Some(px(300.)));
    scroll.set_offset(point(px(0.), px(-50.)));
    assert_eq!(scroll.handle().requested.take(), Some(px(100.)));
    scroll.start_drag();
    scroll.set_offset(point(px(0.), px(-600.)));
    assert_eq!(scroll.handle().requested.take(), Some(px(600.)));
    scroll.end_drag();
}
