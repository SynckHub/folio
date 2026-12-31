use gpui_kit::{Bounds, Pixels, Point, point, px, size};

use crate::Editor;

impl Editor {
    /// Source offset and window bounds of the nearest block edge.
    pub fn file_drop_boundary(
        &self,
        document: &folio_format::Document,
        position: Point<Pixels>,
    ) -> Option<(usize, Bounds<Pixels>)> {
        let viewport = self.viewport.as_ref()?;
        let bounds = viewport.layout.bounds;
        if !bounds.contains(&position) {
            return None;
        }
        let (offset, y) = viewport.block_boundary(document, position.y);
        let height = px(2.).min(bounds.size.height);
        let y = y.clamp(bounds.top(), bounds.bottom() - height);
        let edge = Bounds::new(point(bounds.left(), y), size(bounds.size.width, height));
        Some((offset, edge))
    }
}
