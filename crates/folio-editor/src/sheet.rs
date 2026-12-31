use gpui_kit::{BoxShadow, Hsla, Window, fill, hsla, px, rgb, *};

/// A sheet of paper on the desk, which looks the same wherever a page shows.
/// A side that runs out of view has no edge and no rounded corners.
#[derive(Clone, Copy)]
pub struct Sheet {
    pub bounds: Bounds<Pixels>,
    corners: Corners<Pixels>,
    edges: Edges<Pixels>,
}

impl Sheet {
    pub fn new(bounds: Bounds<Pixels>, radius: Pixels) -> Self {
        Self {
            bounds,
            corners: Corners::all(radius),
            edges: Edges::all(px(1.)),
        }
    }

    pub fn corners(&self) -> Corners<Pixels> {
        self.corners
    }

    pub(crate) fn runs_off_top(&mut self) {
        self.corners.top_left = px(0.);
        self.corners.top_right = px(0.);
        self.edges.top = px(0.);
    }

    pub(crate) fn runs_off_bottom(&mut self) {
        self.corners.bottom_left = px(0.);
        self.corners.bottom_right = px(0.);
        self.edges.bottom = px(0.);
    }

    pub fn paint_paper(&self, paper: Hsla, window: &mut Window) {
        window.paint_drop_shadows(
            self.bounds,
            self.corners,
            &[
                BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.1)).blur_radius(px(3.)),
                BoxShadow::new(px(0.), px(1.), hsla(0., 0., 0., 0.1))
                    .blur_radius(px(2.))
                    .spread_radius(px(-1.)),
            ],
        );
        window.paint_quad(fill(self.bounds, paper).corner_radii(self.corners));
    }

    /// The outline, over what the page shows. A dark desk needs none.
    pub fn paint_edge(&self, dark: bool, window: &mut Window) {
        if !dark {
            window.paint_quad(
                fill(self.bounds, gpui::transparent_black())
                    .corner_radii(self.corners)
                    .border_widths(self.edges)
                    .border_color(rgb(0xc6c6c6)),
            );
        }
    }
}
