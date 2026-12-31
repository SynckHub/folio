//! The small charts that SPARKLINE makes in cells.

use gpui_kit::*;
use sheet_core::{Sparkline, UNDER};

use crate::signs::hex;

/// White space around a chart, and how thick its line is.
pub(crate) const EDGE: f32 = 3.;
pub(crate) const LINE: f32 = 1.5;

/// A part of a chart, with its color.
#[derive(Clone, Debug)]
pub(crate) struct Stroke {
    pub points: Vec<(f32, f32)>,
    pub is_line: bool,
    pub color: Hsla,
}

pub(crate) fn strokes(chart: &Sparkline, color: Hsla) -> Vec<Stroke> {
    let strokes = sheet_core::strokes(chart).into_iter();
    strokes
        .map(|stroke| Stroke {
            points: stroke.points,
            is_line: stroke.is_line,
            color: if stroke.is_under { hex(UNDER) } else { color },
        })
        .collect()
}

pub(crate) fn paint(strokes: &[Stroke], cell: Bounds<Pixels>, zoom: f32, window: &mut Window) {
    let room = cell.inset(px(EDGE * zoom));
    if room.size.width <= Pixels::ZERO || room.size.height <= Pixels::ZERO {
        return;
    }
    for stroke in strokes {
        let mut path = match stroke.is_line {
            true => PathBuilder::stroke(px(LINE * zoom)),
            false => PathBuilder::fill(),
        };
        for (index, (x, y)) in stroke.points.iter().enumerate() {
            let at = room.origin + point(room.size.width * *x, room.size.height * *y);
            match index {
                0 => path.move_to(at),
                _ => path.line_to(at),
            }
        }
        if !stroke.is_line {
            path.close();
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, stroke.color);
        }
    }
}
