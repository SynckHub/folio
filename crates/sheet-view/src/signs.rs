//! The bars and the icons that cells have because of their numbers.
use gpui_kit::*;
use sheet_core::{Book, Id, Sign};
use sheet_format::Icon;

use crate::cells::{CellLook, PAD};

/// How much of its colour a bar has, so that the number on it is read well.
pub(crate) const BAR: f32 = 0.5;
/// White space above and below a bar.
const EDGE: f32 = 2.;

/// A box to tick in a square of 1 by 1, each form with its color.
pub(crate) fn tick(is_ticked: bool, color: Hsla) -> Vec<(Vec<(f32, f32)>, Hsla)> {
    // A square with round corners, this far from the edge.
    let square = |edge: f32, round: f32| {
        let corners = [
            (1. - edge, edge),
            (1. - edge, 1. - edge),
            (edge, 1. - edge),
            (edge, edge),
        ];
        let corners = corners.into_iter().enumerate();
        let points = corners.flat_map(move |(index, (x, y))| {
            let center = (
                x + if x > 0.5 { -round } else { round },
                y + if y > 0.5 { -round } else { round },
            );
            (0..=6).map(move |step| {
                let turn = (index as f32 - 1. + step as f32 / 6.) * std::f32::consts::FRAC_PI_2;
                (center.0 + round * turn.cos(), center.1 + round * turn.sin())
            })
        });
        points.collect::<Vec<_>>()
    };
    let mut frame = square(0.03, 0.17);
    if is_ticked {
        let check = [
            (0.2, 0.52),
            (0.29, 0.43),
            (0.43, 0.57),
            (0.71, 0.27),
            (0.8, 0.36),
            (0.43, 0.75),
        ];
        // It is seen on a light color and on a dark one.
        let on = if color.l > 0.6 { black() } else { white() };
        return vec![(frame, color), (check.to_vec(), on)];
    }
    let mut inner = square(0.11, 0.1);
    inner.push(inner[0]);
    inner.reverse();
    frame.push(frame[0]);
    frame.extend(inner);
    vec![(frame, color.opacity(0.6))]
}

pub(crate) fn paint_icon(icon: Icon, color: Hsla, square: Bounds<Pixels>, window: &mut Window) {
    let forms = icon.forms().into_iter();
    paint_forms(forms.map(|form| (form, color)).collect(), square, window);
}

pub(crate) fn paint_forms(
    forms: Vec<(Vec<(f32, f32)>, Hsla)>,
    square: Bounds<Pixels>,
    window: &mut Window,
) {
    for (form, color) in forms {
        let mut path = PathBuilder::fill();
        for (index, (x, y)) in form.into_iter().enumerate() {
            let at = square.origin + point(square.size.width * x, square.size.height * y);
            match index {
                0 => path.move_to(at),
                _ => path.line_to(at),
            }
        }
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

pub(crate) fn hex(color: &str) -> Hsla {
    Rgba::try_from(color).map_or(black(), Hsla::from)
}

/// How large the icon of a cell is beside its text.
pub(crate) fn icon_size(look: &CellLook) -> Pixels {
    look.size * 0.95
}

/// The bar or the icon of a cell, under its text.
pub(crate) fn paint(
    book: &Book,
    (id, row, column): (Id, u32, u32),
    look: &CellLook,
    cell: Bounds<Pixels>,
    zoom: f32,
    window: &mut Window,
) {
    match book.sign(id, row, column) {
        None => {}
        Some(Sign::Bar { color, from, to }) => {
            let edge = px(EDGE * zoom);
            let room = cell.size.width - edge * 2.;
            let bar = Bounds::from_corners(
                point(cell.left() + edge + room * *from, cell.top() + edge),
                point(cell.left() + edge + room * *to, cell.bottom() - edge),
            );
            let color = hex(color).opacity(BAR);
            window.paint_quad(fill(bar, color).corner_radii(px(2. * zoom)));
        }
        Some(Sign::Icon(icon, color)) => {
            let side = icon_size(look);
            let free = (cell.size.height - side).max(Pixels::ZERO);
            let edge = (free / 2.).min(px(5. * zoom));
            let y = cell.top() + edge + (free - edge * 2.) * look.vertical;
            let at = point(cell.left() + px(PAD * zoom), y);
            let square = Bounds::new(at, size(side, side));
            paint_icon(*icon, hex(color), square, window);
        }
    }
}
