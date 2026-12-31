//! Texts that go up or down in their cells, have raised or lowered letters, or reach both sides of
//! their cells. The screen has none of these, so what the paper has is shown as a picture.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use folio_print::{SheetAlign, SheetCell, paint_turned, turned_align, turned_top};
use gpui_kit::*;

/// More than any screen shows.
const MOST_KEPT: usize = 400;

type Picture = (Arc<RenderImage>, (f32, f32));

/// The pictures are the same after a change elsewhere in the book.
#[derive(Default)]
struct Kept {
    pictures: HashMap<String, Option<Picture>>,
    old: Vec<Arc<RenderImage>>,
}

thread_local! {
    static KEPT: RefCell<Kept> = RefCell::default();
}

/// A text ready to be painted, in the pixels of its zoom.
pub(crate) struct Turned {
    pub cell: Rc<SheetCell>,
    /// The room that it takes in one line.
    pub height: Pixels,
}

/// The room of a line of this size when it is turned.
pub(crate) fn room(width: Pixels, height: Pixels, degrees: f32) -> Size<Pixels> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    size(width * cos + height * sin, width * sin + height * cos)
}

impl Turned {
    /// One that is not turned, as the paper has it. Its lines are at most this wide.
    pub fn upright(self, wide: Pixels, scale: f32) -> Self {
        let picture = self.kept(wide, scale);
        let height = picture.map_or(self.height, |(_, (_, height))| px(height));
        Self { height, ..self }
    }

    fn picture(&self, along: Pixels, window: &mut Window) -> Option<Picture> {
        KEPT.with_borrow_mut(|kept| {
            for old in kept.old.drain(..) {
                let _ = window.drop_image(old);
            }
        });
        self.kept(along, window.scale_factor())
    }

    fn kept(&self, along: Pixels, scale: f32) -> Option<Picture> {
        // It only matters for several lines.
        let along = match self.cell.look.wrap {
            true => f32::from(along).round(),
            false => 0.,
        };
        let key = format!("{:?} {along} {scale}", self.cell);
        KEPT.with_borrow_mut(|kept| {
            if let Some(there) = kept.pictures.get(&key) {
                return there.clone();
            }
            if kept.pictures.len() >= MOST_KEPT {
                let all = kept.pictures.drain();
                kept.old.extend(all.filter_map(|(_, there)| Some(there?.0)));
            }
            let painted = paint_turned(&self.cell, along, scale).ok();
            let picture = painted.map(|(mut pixels, size)| {
                for pixel in pixels.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
                let image = RenderImage::new([image::Frame::new(pixels)]);
                (Arc::new(image), size)
            });
            kept.pictures.insert(key, picture.clone());
            picture
        })
    }

    /// Paints it in a cell. `x` says where the left side of something this wide is.
    pub fn paint(
        &self,
        cell: Bounds<Pixels>,
        [pad, edge]: [Pixels; 2],
        x: impl Fn(Pixels) -> Pixels,
        window: &mut Window,
    ) {
        let along = match self.cell.look.turn {
            0. => cell.size.width - pad * 2. - px(self.cell.look.indent),
            _ => cell.size.height - edge * 2.,
        };
        let Some((image, (width, height))) = self.picture(along, window) else {
            return;
        };
        let down = turned_top(
            &self.cell.look,
            cell.size.height.into(),
            height,
            edge.into(),
        );
        let top = cell.top() + px(down);
        let room = f32::from(cell.size.width - pad * 2.);
        let left = match turned_align(&self.cell.look, room, width) {
            side if side == self.cell.look.align => x(px(width)),
            SheetAlign::Right => cell.right() - pad - px(width),
            _ => cell.left() + pad,
        };
        let at = Bounds::new(point(left, top), size(px(width), px(height)));
        let scale = window.scale_factor();
        // Its dots are those of the screen.
        let whole = |side: Pixels| px((f32::from(side) * scale).round() / scale);
        let at = Bounds::new(point(whole(at.left()), whole(at.top())), at.size);
        let _ = window.paint_image(at, at, Corners::default(), image, 0, false);
    }
}
