//! Where a thing is on the slide, also deep in groups that are turned, flipped and stretched.

use folio_print::{Rect, turned};
use pptx_parse::ShapeTransform;

/// Where something is, in points of a slide of Folio.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub rect: Rect,
    /// Degrees to the right.
    pub turn: f32,
    pub flips: (bool, bool),
}

/// The room that a transform is measured in.
#[derive(Clone, Copy, Debug)]
pub struct Space {
    /// The corner there, and where it is on the slide before it is turned.
    from: (f64, f64),
    to: (f64, f64),
    scale: (f64, f64),
    /// It is flipped and turned around this.
    around: (f64, f64),
    turn: f64,
    flips: (bool, bool),
}

impl Space {
    /// The slide itself.
    pub fn slide(scale: f64, corner: (f64, f64)) -> Self {
        Self {
            from: (0., 0.),
            to: corner,
            scale: (scale, scale),
            around: (0., 0.),
            turn: 0.,
            flips: (false, false),
        }
    }

    pub fn place(&self, own: &ShapeTransform) -> Placed {
        let (width, height) = (
            own.width as f64 * self.scale.0,
            own.height as f64 * self.scale.1,
        );
        let middle = |at: i64, size: i64, from: f64, to: f64, scale: f64| {
            to + (at as f64 + size as f64 / 2. - from) * scale
        };
        let mut x = middle(own.x, own.width, self.from.0, self.to.0, self.scale.0);
        let mut y = middle(own.y, own.height, self.from.1, self.to.1, self.scale.1);
        if self.flips.0 {
            x = 2. * self.around.0 - x;
        }
        if self.flips.1 {
            y = 2. * self.around.1 - y;
        }
        let around = (self.around.0 as f32, self.around.1 as f32);
        let (x, y) = turned((x as f32, y as f32), around, self.turn as f32);
        let turn = match self.flips.0 != self.flips.1 {
            true => self.turn - own.rotation_deg,
            false => self.turn + own.rotation_deg,
        };
        Placed {
            rect: Rect {
                left: x - width as f32 / 2.,
                top: y - height as f32 / 2.,
                width: width as f32,
                height: height as f32,
            },
            turn: turn.rem_euclid(360.) as f32,
            flips: (self.flips.0 != own.flip_h, self.flips.1 != own.flip_v),
        }
    }

    /// The room of what is in a group.
    pub fn group(&self, own: &ShapeTransform) -> Self {
        let placed = self.place(own);
        let corner = (own.child_x.unwrap_or(own.x), own.child_y.unwrap_or(own.y));
        let width = own.child_width.unwrap_or(own.width);
        let height = own.child_height.unwrap_or(own.height);
        let rect = placed.rect;
        let scale = |now: f32, was: i64, outer: f64| match was {
            ..=0 => outer,
            was => f64::from(now) / was as f64,
        };
        Self {
            from: (corner.0 as f64, corner.1 as f64),
            to: (rect.left.into(), rect.top.into()),
            scale: (
                scale(rect.width, width, self.scale.0),
                scale(rect.height, height, self.scale.1),
            ),
            around: (
                f64::from(rect.left + rect.width / 2.),
                f64::from(rect.top + rect.height / 2.),
            ),
            turn: placed.turn.into(),
            flips: placed.flips,
        }
    }
}

impl Placed {
    /// A place in the room, where both sides are one.
    pub fn at(&self, (x, y): (f64, f64)) -> (f32, f32) {
        let x = if self.flips.0 { 1. - x } else { x } as f32;
        let y = if self.flips.1 { 1. - y } else { y } as f32;
        let rect = self.rect;
        let point = (rect.left + x * rect.width, rect.top + y * rect.height);
        turned(point, self.middle(), self.turn)
    }

    pub fn middle(&self) -> (f32, f32) {
        let rect = self.rect;
        (rect.left + rect.width / 2., rect.top + rect.height / 2.)
    }
}
