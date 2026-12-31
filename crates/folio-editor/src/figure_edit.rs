use std::ops::Range;

use folio_format::{
    BlockAlignment, Crop, Document, Kind, Node,
    commands::{crop_figure, set_figure_attributes, set_words_of},
};
use gpui_kit::*;

use crate::{
    Affinity, EditKind, Editor, EditorEvent, Selection, layout::Viewport, projection::unescape,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Handle(i8, i8);

impl Handle {
    const ALL: [Self; 8] = [
        Self(-1, -1),
        Self(0, -1),
        Self(1, -1),
        Self(1, 0),
        Self(1, 1),
        Self(0, 1),
        Self(-1, 1),
        Self(-1, 0),
    ];

    fn is_corner(self) -> bool {
        self.0 != 0 && self.1 != 0
    }

    fn bounds(self, image: Bounds<Pixels>) -> Bounds<Pixels> {
        let side = px(8.);
        let center = image.center()
            + point(
                (image.size.width - side).max(px(0.)) / 2. * f32::from(self.0),
                (image.size.height - side).max(px(0.)) / 2. * f32::from(self.1),
            );
        Bounds::new(center - point(side / 2., side / 2.), size(side, side))
    }

    pub fn hit(image: Bounds<Pixels>, at: Point<Pixels>) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|handle| handle.bounds(image).contains(&at))
    }

    pub fn cursor(self) -> CursorStyle {
        match (self.0, self.1) {
            (0, 0) => CursorStyle::OpenHand,
            (0, _) => CursorStyle::ResizeUpDown,
            (_, 0) => CursorStyle::ResizeLeftRight,
            (x, y) if x == y => CursorStyle::ResizeUpLeftDownRight,
            _ => CursorStyle::ResizeUpRightDownLeft,
        }
    }

    pub fn paint_all(image: Bounds<Pixels>, accent: Hsla, paper: Hsla, window: &mut Window) {
        window.paint_quad(quad(
            image,
            px(0.),
            transparent_black(),
            px(1.),
            accent,
            BorderStyle::Solid,
        ));
        for handle in Self::ALL {
            window.paint_quad(quad(
                handle.bounds(image),
                px(0.),
                paper,
                px(1.),
                accent,
                BorderStyle::Solid,
            ));
        }
    }
}

pub(crate) struct Resize {
    handle: Handle,
    origin: Point<Pixels>,
    image: Size<Pixels>,
    column: Pixels,
    pub width: Option<u8>,
    /// Where it is written, of one that stands among words.
    picture: Option<usize>,
    /// How much wider that one gets.
    scale: f32,
}

impl Resize {
    pub fn cursor(&self) -> CursorStyle {
        self.handle.cursor()
    }

    fn percent(&self, width: Pixels) -> u8 {
        (100. * (width / self.column)).round().clamp(1., 100.) as u8
    }

    fn wide_at(&self, position: Point<Pixels>) -> Pixels {
        let delta = position - self.origin;
        let x = delta.x * f32::from(self.handle.0);
        let y = delta.y * f32::from(self.handle.1);
        let aspect = self.image.height / self.image.width;
        let width_delta = match self.handle {
            Handle(0, _) => y / aspect,
            Handle(_, 0) => x,
            _ => (x + y * aspect) / (1. + aspect * aspect),
        };
        self.image.width + width_delta
    }

    fn width_at(&self, position: Point<Pixels>) -> Option<u8> {
        let percent = self.percent(self.wide_at(position));
        (percent != self.percent(self.image.width)).then_some(percent)
    }
}

/// The crop of the selected figure while the whole picture shows.
#[derive(Clone, Copy)]
pub(crate) struct Cropping {
    start: usize,
    pub frame: CropFrame,
    /// The size that the whole picture shows with.
    whole: Size<Pixels>,
    /// How wide the whole picture would be on the page, and how high.
    width: Pixels,
    height: Pixels,
}

impl Cropping {
    pub fn whole(&self) -> (usize, Size<Pixels>) {
        (self.start, self.whole)
    }
}

/// The frame around what is left of a picture, over the whole picture.
#[derive(Clone, Copy)]
pub struct CropFrame {
    crop: Crop,
    drag: Option<(Handle, Point<Pixels>, Crop)>,
}

impl CropFrame {
    /// The frame itself, which moves over the picture.
    const FRAME: Handle = Handle(0, 0);
    /// The least that is left, in tenths of a percent.
    const LEAST: u16 = 20;

    pub fn new(crop: Crop) -> Self {
        Self { crop, drag: None }
    }

    pub fn crop(&self) -> Crop {
        self.crop
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Takes the edge, the corner or the frame at a point. `false` if none is there.
    pub fn press(&mut self, whole: Bounds<Pixels>, at: Point<Pixels>) -> bool {
        let handle = self.hit(whole, at);
        self.drag = handle.map(|handle| (handle, at, self.crop));
        handle.is_some()
    }

    pub fn drag_to(&mut self, whole: Size<Pixels>, at: Point<Pixels>) {
        self.crop = self.crop_at(whole, at);
    }

    pub fn release(&mut self) {
        self.drag = None;
    }

    pub fn cursor(&self, whole: Bounds<Pixels>, at: Point<Pixels>) -> Option<CursorStyle> {
        let held = self.drag.map(|(handle, ..)| handle);
        Some(held.or_else(|| self.hit(whole, at))?.cursor())
    }

    /// The part of the whole picture that stays.
    fn left_of(&self, whole: Bounds<Pixels>) -> Bounds<Pixels> {
        let part = |cut: u16| f32::from(cut) / f32::from(Crop::WHOLE);
        let (width, height) = (whole.size.width, whole.size.height);
        Bounds::from_corners(
            whole.origin + point(width * part(self.crop.left), height * part(self.crop.top)),
            whole.bottom_right()
                - point(
                    width * part(self.crop.right),
                    height * part(self.crop.bottom),
                ),
        )
    }

    /// Shades what is cut away, and marks the edges to drag as the marks for cutting do.
    pub fn paint(&self, whole: Bounds<Pixels>, accent: Hsla, paper: Hsla, window: &mut Window) {
        let frame = self.left_of(whole);
        for (from, to) in [
            (whole.origin, point(whole.right(), frame.top())),
            (point(whole.left(), frame.bottom()), whole.bottom_right()),
            (point(whole.left(), frame.top()), frame.bottom_left()),
            (frame.top_right(), point(whole.right(), frame.bottom())),
        ] {
            window.paint_quad(fill(Bounds::from_corners(from, to), rgba(0x20242a99)));
        }
        let (thick, long) = (px(4.), px(16.));
        for Handle(x, y) in Handle::ALL {
            let at = |side: i8, from: Pixels, whole: Pixels, part: Pixels| match side {
                ..0 => from,
                0 => from + (whole - part) / 2.,
                _ => from + whole - part,
            };
            let mut bar = |bar: Size<Pixels>| {
                let left = at(x, frame.left(), frame.size.width, bar.width);
                let top = at(y, frame.top(), frame.size.height, bar.height);
                let bar = Bounds::new(point(left, top), bar);
                window.paint_quad(quad(
                    bar.dilate(px(1.)),
                    px(1.),
                    accent,
                    px(1.),
                    paper,
                    BorderStyle::Solid,
                ));
            };
            if y != 0 {
                bar(size(long, thick));
            }
            if x != 0 {
                bar(size(thick, long));
            }
        }
    }

    fn hit(&self, whole: Bounds<Pixels>, at: Point<Pixels>) -> Option<Handle> {
        let frame = self.left_of(whole);
        Handle::hit(frame, at).or_else(|| frame.contains(&at).then_some(Self::FRAME))
    }

    fn crop_at(&self, whole: Size<Pixels>, position: Point<Pixels>) -> Crop {
        let Some((Handle(x, y), origin, old)) = self.drag else {
            return self.crop;
        };
        let delta = position - origin;
        let tenths =
            |delta: Pixels, whole: Pixels| (delta / whole * f32::from(Crop::WHOLE)).round() as i32;
        // Of one axis: what is cut before and after what is left.
        let cut = |side: i8, before: u16, after: u16, delta: i32| {
            let most = |other: u16| i32::from(Crop::WHOLE - Self::LEAST - other).max(0);
            let (old_before, old_after) = (i32::from(before), i32::from(after));
            let is_moved = (x, y) == (0, 0);
            let shift = delta.clamp(-old_before, old_after);
            match side {
                0 if is_moved => ((old_before + shift) as u16, (old_after - shift) as u16),
                0 => (before, after),
                ..0 => ((old_before + delta).clamp(0, most(after)) as u16, after),
                _ => (before, (old_after - delta).clamp(0, most(before)) as u16),
            }
        };
        let (left, right) = cut(x, old.left, old.right, tenths(delta.x, whole.width));
        let (top, bottom) = cut(y, old.top, old.bottom, tenths(delta.y, whole.height));
        Crop {
            top,
            right,
            bottom,
            left,
        }
    }
}

/// The picture that starts there, alone on its line or among words.
fn image_at(document: &Document, start: usize) -> Option<Node<'_>> {
    let mut nodes = document.block_at(start)?.descendants();
    figure_at(document, start)
        .or_else(|| nodes.find(|node| node.span().start == start && node.kind() == Kind::Picture))
}

fn figure_at(document: &Document, start: usize) -> Option<Node<'_>> {
    let block = document.block_at(start)?;
    std::iter::once(block)
        .chain(block.descendants())
        .take_while(|node| node.span().start <= start)
        .find(|node| node.span().start == start && node.kind() == Kind::Figure)
}

/// The size of a picture among words, in centimetres.
fn box_of(size: Size<Pixels>, view: &Viewport) -> String {
    let cm = view.point_scale() * 72. / 2.54;
    let [wide, high] =
        [size.width, size.height].map(|side| (f32::from(side) / cm * 10.).round().max(1.) / 10.);
    format!("{wide}x{high}")
}

impl Editor {
    #[cfg(debug_assertions)]
    pub fn feedback_select_figure(
        &mut self,
        start: usize,
        width: Option<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        assert!(self.select_figure_at(start, window, cx), "capture figure");
        self.feedback = width.map(crate::Feedback::FigureWidth);
    }

    /// Select the figure at a source boundary in Rich Text.
    pub fn select_figure_at(
        &mut self,
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.formatted.is_none() {
            return false;
        }
        self.ensure_projection();
        let span = self.projection.as_ref().and_then(|projection| {
            figure_at(&projection.borrow().syntax, start).map(|figure| figure.span())
        });
        if let Some(span) = span {
            self.select_figure(span, window, cx);
            true
        } else {
            false
        }
    }

    /// The picture among words that is selected.
    fn selected_picture(&self) -> Option<Range<usize>> {
        let selection = self.document.primary().range();
        let projection = self.projection.as_ref()?.borrow();
        self.formatted.as_ref()?;
        let block = projection.syntax.block_at(selection.start)?;
        let mut nodes = block.descendants();
        nodes
            .any(|node| node.kind() == Kind::Picture && node.span() == selection)
            .then_some(selection)
    }

    /// The selected picture, alone on its line or among words.
    fn selected_image(&self) -> Option<Range<usize>> {
        self.selected_figure().or_else(|| self.selected_picture())
    }

    pub fn has_selected_picture(&self) -> bool {
        self.selected_image().is_some()
    }

    fn visible_image(&self, view: &Viewport) -> Option<Bounds<Pixels>> {
        let among_words = || Some(self.visible_picture(view)?.1);
        self.visible_figure(view).or_else(among_words)
    }

    /// The place of the selected picture among words.
    pub(crate) fn visible_picture(&self, view: &Viewport) -> Option<(usize, Bounds<Pixels>)> {
        let start = self.selected_picture()?.start;
        let mut pictures = view.rows.iter().flat_map(|row| row.pictures(&view.layout));
        let (.., bounds) = pictures.find(|(at, ..)| *at == start)?;
        Some((start, bounds))
    }

    /// Selects the picture among words at a place, if one is there.
    fn pick_picture(
        &mut self,
        view: &Viewport,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pictures = view.row_at_y(at.y).pictures(&view.layout);
        let start = pictures
            .into_iter()
            .find(|(.., bounds)| bounds.contains(&at))
            .map(|(start, ..)| start);
        let span = start.and_then(|start| {
            let projection = self.projection.as_ref()?.borrow();
            let mut nodes = projection.syntax.block_at(start)?.descendants();
            nodes
                .find(|node| node.kind() == Kind::Picture && node.span().start == start)
                .map(|node| node.span())
        });
        let Some(span) = span else {
            return false;
        };
        let selection = Selection {
            anchor: span.start,
            head: span.end,
        };
        self.select(vec![selection], Affinity::Before, false, window, cx);
        true
    }

    /// How large the picture that is being resized shows.
    pub(crate) fn picture_preview(&self) -> Option<(usize, f32)> {
        let resize = self.figure_resize.as_ref()?;
        Some((resize.picture?, resize.scale))
    }

    /// Gives the selected picture among words a size, or its own.
    fn resize_picture(
        &mut self,
        size: Option<Size<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(span) = self.selected_picture() else {
            return;
        };
        let value = size.zip(self.viewport.as_ref());
        let value = value.map(|(size, view)| box_of(size, view));
        let edit = {
            let projection = self.projection.as_ref().unwrap().borrow();
            set_words_of(&projection.syntax, span.start, &[("box", value)])
        };
        self.apply_figure_edits(span, edit.into_iter().collect(), window, cx);
    }

    pub(crate) fn figure_preview_width(&self) -> Option<u8> {
        #[cfg(debug_assertions)]
        if let Some(crate::Feedback::FigureWidth(width)) = self.feedback {
            return Some(width);
        }
        self.figure_resize.as_ref().and_then(|resize| resize.width)
    }

    /// The selected figure's LF-normalized source span, including its line ending.
    pub fn selected_figure(&self) -> Option<Range<usize>> {
        if self.formatted.is_none() || !self.document.figure_selected() {
            return None;
        }
        let selection = self.document.primary().range();
        let projection = self.projection.as_ref()?.borrow();
        let figure = figure_at(&projection.syntax, selection.start)?;
        (selection == figure.span()).then_some(selection)
    }

    fn select_figure(&mut self, span: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.selections();
        let was_figure = self.document.figure_selected();
        self.cancel_composition(window, cx);
        let selection = Selection {
            anchor: span.start,
            head: span.end,
        };
        let notify = !was_figure && old == [selection];
        self.document.select_figure(selection);
        self.drag = None;
        self.vertical_goal.clear();
        self.changed(old, Vec::new(), false, window, cx);
        if notify {
            cx.emit(EditorEvent::SelectionChanged);
        }
    }

    pub(crate) fn deselect_figure(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(span) = self.selected_figure() else {
            return false;
        };
        self.cancel_figure_resize();
        self.select(
            vec![Selection::caret(span.end)],
            Affinity::After,
            false,
            window,
            cx,
        );
        true
    }

    pub fn resize_figure(
        &mut self,
        width: Option<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_figure_attributes(|figure| (width, figure.alignment()), window, cx);
    }

    pub fn align_figure(
        &mut self,
        alignment: Option<BlockAlignment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_figure_attributes(|figure| (figure.width(), alignment), window, cx);
    }

    fn change_figure_attributes(
        &mut self,
        change: impl FnOnce(Node<'_>) -> (Option<u8>, Option<BlockAlignment>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(span) = self.selected_figure() else {
            return;
        };
        let edits = {
            let projection = self.projection.as_ref().unwrap().borrow();
            let figure = figure_at(&projection.syntax, span.start).unwrap();
            let (width, alignment) = change(figure);
            set_figure_attributes(&projection.syntax, span.start, width, alignment).edits
        };
        self.apply_figure_edits(span, edits, window, cx);
    }

    /// The whole of the selected picture, as large as it is by itself.
    pub fn reset_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(span) = self.selected_image() else {
            return;
        };
        self.cancel_figure_resize();
        let edits = {
            let projection = self.projection.as_ref().unwrap().borrow();
            match figure_at(&projection.syntax, span.start).is_some() {
                true => crop_figure(&projection.syntax, span.start, Crop::default(), None).edits,
                false => {
                    let words = [("box", None), ("crop", None)];
                    let edit = set_words_of(&projection.syntax, span.start, &words);
                    edit.into_iter().collect()
                }
            }
        };
        self.apply_figure_edits(span, edits, window, cx);
        cx.notify();
    }

    pub fn selected_picture_alt(&self) -> Option<String> {
        let span = self.selected_image()?;
        let projection = self.projection.as_ref()?.borrow();
        let alt = image_at(&projection.syntax, span.start)?
            .children()
            .find(|node| node.kind() == Kind::Alt)?;
        Some(unescape(alt.text()))
    }

    pub fn set_picture_alt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(span) = self.selected_image() else {
            return;
        };
        let edit = {
            let projection = self.projection.as_ref().unwrap().borrow();
            let image = image_at(&projection.syntax, span.start).unwrap();
            let alt = image
                .children()
                .find(|node| node.kind() == Kind::Alt)
                .unwrap();
            if unescape(alt.text()) == text || text.contains(['\n', '\r']) {
                return;
            }
            let mut escaped = String::new();
            for ch in text.chars() {
                if matches!(ch, '\\' | '[' | ']') {
                    escaped.push('\\');
                }
                escaped.push(ch);
            }
            (alt.span(), escaped)
        };
        self.apply_figure_edits(span, vec![edit], window, cx);
    }

    fn apply_figure_edits(
        &mut self,
        span: Range<usize>,
        edits: Vec<(Range<usize>, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() {
            return;
        }
        let end = edits.iter().fold(span.end, |end, (range, text)| {
            end - range.len() + text.len()
        });
        self.apply_edits(
            edits,
            vec![Selection {
                anchor: span.start,
                head: end,
            }],
            EditKind::Figure,
            window,
            cx,
        );
    }

    pub fn is_cropping(&self) -> bool {
        self.cropping.is_some()
    }

    /// Shows the whole of the selected picture, to drag the edges of what is seen of it. Once
    /// more, and it is done.
    pub fn crop_picture(&mut self, cx: &mut Context<Self>) {
        if self.is_cropping() {
            return self.stop_cropping(cx);
        }
        let cropping = self.selected_image().and_then(|span| {
            let view = self.viewport.as_ref()?;
            let shown = self.visible_image(view)?;
            let projection = self.projection.as_ref()?.borrow();
            let crop = image_at(&projection.syntax, span.start)?.crop();
            let (across, down) = crop.left_over();
            let whole = size(shown.size.width / across, shown.size.height / down);
            let fit = (view.layout.figure_column() / whole.width).min(1.);
            Some(Cropping {
                start: span.start,
                frame: CropFrame::new(crop),
                whole: size(whole.width * fit, whole.height * fit),
                width: whole.width,
                height: whole.height,
            })
        });
        self.cancel_figure_resize();
        self.viewport_dirty |= cropping.is_some();
        self.cropping = cropping;
        cx.notify();
    }

    pub fn stop_cropping(&mut self, cx: &mut Context<Self>) {
        self.cancel_figure_resize();
        cx.notify();
    }

    pub(crate) fn is_dragging_crop(&self) -> bool {
        let cropping = self.cropping.as_ref();
        cropping.is_some_and(|cropping| cropping.frame.is_dragging())
    }

    pub(crate) fn drag_crop(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(cropping) = &mut self.cropping {
            cropping.frame.drag_to(cropping.whole, position);
            cx.notify();
        }
    }

    /// What is left keeps the size that it has.
    pub(crate) fn finish_crop(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drag_crop(position, cx);
        let Some(mut cropping) = self.cropping.take() else {
            return;
        };
        cropping.frame.release();
        let crop = cropping.frame.crop();
        let change = self.selected_image().and_then(|span| {
            let view = self.viewport.as_ref()?;
            let column = view.layout.figure_column();
            let projection = self.projection.as_ref()?.borrow();
            let figure = image_at(&projection.syntax, span.start)?;
            let target = figure.child(Kind::Target)?;
            let image = self.figures.image(&unescape(target.text()), crop)?;
            let shown = cropping.width * crop.left_over().0;
            if figure.kind() == Kind::Picture {
                let had = figure.apart().iter().any(|word| word.name == "box");
                let across = cropping.width * crop.left_over().0;
                let down = cropping.height * crop.left_over().1;
                let own = image.size(0).width.0 as f32 * 0.75 * view.point_scale();
                // One that is as large as it is by itself does not say so.
                let is_own = !had && (f32::from(across) - own).abs() < 1.5;
                let size = (!is_own).then(|| box_of(size(across, down), view));
                let cut = (!crop.is_none()).then(|| crop.to_string());
                let words = [("box", size), ("crop", cut)];
                let edit = set_words_of(&projection.syntax, span.start, &words);
                return Some((span.clone(), edit.into_iter().collect()));
            }
            let own = px(image.size(0).width.0 as f32).min(column);
            let is_own = figure.width().is_none() && (shown - own).abs() < px(1.5);
            let percent = (100. * (shown / column)).round().clamp(1., 100.) as u8;
            let width = (!is_own).then_some(percent);
            let change = crop_figure(&projection.syntax, span.start, crop, width);
            Some((span.clone(), change.edits))
        });
        if let Some((span, edits)) = change {
            self.apply_figure_edits(span, edits, window, cx);
            self.cropping = Some(cropping);
        }
        self.viewport_dirty = true;
        cx.notify();
    }

    pub(crate) fn visible_figure(&self, view: &Viewport) -> Option<Bounds<Pixels>> {
        let span = self.selected_figure()?;
        view.rows
            .iter()
            .find(|row| row.drag_start() == span.start)?
            .figure()
            .map(|(_, bounds)| bounds)
    }

    /// The cursor over a figure, its handles and the edges of table columns.
    pub(crate) fn resize_cursor(&self, view: &Viewport, at: Point<Pixels>) -> Option<CursorStyle> {
        if let Some(resize) = &self.figure_resize {
            return Some(resize.cursor());
        }
        if let Some(cropping) = &self.cropping {
            return cropping.frame.cursor(self.visible_image(view)?, at);
        }
        if let Some(bounds) = self.visible_figure(view)
            && let Some(handle) = Handle::hit(bounds, at)
        {
            return Some(handle.cursor());
        }
        if let Some((_, bounds)) = self.visible_picture(view)
            && let Some(handle) = Handle::hit(bounds, at)
        {
            return Some(handle.cursor());
        }
        if let Some(cursor) = self
            .table_head_cursor(view, at)
            .or_else(|| self.column_cursor(view, at))
        {
            return Some(cursor);
        }
        let row = view.row_at_y(at.y);
        let pictures = row.pictures(&view.layout);
        let figure = row.figure();
        (pictures.iter().any(|(.., bounds)| bounds.contains(&at))
            || figure.is_some_and(|(_, bounds)| bounds.contains(&at))
            || view.number_text_at(at).is_some()
            || self.checkbox_at(view, at).is_some())
        .then_some(CursorStyle::PointingHand)
    }

    pub(crate) fn figure_mouse_down(
        &mut self,
        view: &Viewport,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_cropping() {
            let bounds = self.visible_image(view);
            if let Some(bounds) = bounds
                && let Some(cropping) = &mut self.cropping
                && cropping.frame.press(bounds, event.position)
            {
                return true;
            }
            self.stop_cropping(cx);
            if bounds.is_some_and(|bounds| bounds.contains(&event.position)) {
                return true;
            }
        }
        if let Some(bounds) = self.visible_figure(view)
            && let Some(handle) = Handle::hit(bounds, event.position)
        {
            if event.click_count == 2 && handle.is_corner() {
                self.resize_figure(None, window, cx);
            } else {
                self.figure_resize = Some(Resize {
                    handle,
                    origin: event.position,
                    image: bounds.size,
                    column: view.layout.figure_column(),
                    width: None,
                    picture: None,
                    scale: 1.,
                });
                cx.notify();
            }
            return true;
        }
        if let Some((start, bounds)) = self.visible_picture(view)
            && let Some(handle) = Handle::hit(bounds, event.position)
        {
            if event.click_count == 2 && handle.is_corner() {
                self.resize_picture(None, window, cx);
            } else {
                self.figure_resize = Some(Resize {
                    handle,
                    origin: event.position,
                    image: bounds.size,
                    column: view.layout.figure_column(),
                    width: None,
                    picture: Some(start),
                    scale: 1.,
                });
                cx.notify();
            }
            return true;
        }
        let is_picked = self.pick_figure(view, event.position, window, cx)
            || event.click_count <= 2
                && !event.modifiers.shift
                && self.pick_picture(view, event.position, window, cx);
        if is_picked && event.click_count == 2 {
            cx.emit(EditorEvent::OpenPicture);
        }
        is_picked
    }

    /// Selects the figure at a place, if one is there.
    pub(crate) fn pick_figure(
        &mut self,
        view: &Viewport,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let row = view.row_at_y(at.y);
        let is_there = row.figure().is_some_and(|(_, bounds)| bounds.contains(&at));
        let Some(span) = row.figure_span().filter(|_| is_there) else {
            return false;
        };
        self.select_figure(span, window, cx);
        true
    }

    pub(crate) fn update_figure_resize(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(resize) = &mut self.figure_resize else {
            return;
        };
        if resize.picture.is_some() {
            let wide = resize
                .wide_at(position)
                .clamp(px(8.), resize.column.max(px(8.)));
            resize.scale = wide / resize.image.width;
            self.viewport_dirty = true;
            cx.notify();
            return;
        }
        let width = resize.width_at(position);
        if width != resize.width {
            resize.width = width;
            self.viewport_dirty = true;
            cx.notify();
        }
    }

    pub(crate) fn finish_figure_resize(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_figure_resize(position, cx);
        if let Some(resize) = self.figure_resize.take() {
            self.viewport_dirty = true;
            if resize.picture.is_some() {
                if resize.scale != 1. {
                    let shown = resize.image.map(|side| side * resize.scale);
                    self.resize_picture(Some(shown), window, cx);
                }
            } else if let Some(width) = resize.width_at(position) {
                self.resize_figure(Some(width), window, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn cancel_figure_resize(&mut self) {
        self.viewport_dirty |= self.figure_resize.take().is_some();
        self.viewport_dirty |= self.cropping.take().is_some();
    }
}

/// A small label with its right edge near a corner, and below it.
pub(crate) fn paint_width(
    label: SharedString,
    corner: Point<Pixels>,
    accent: Hsla,
    foreground: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let height = px(21.);
    let run = TextRun {
        len: label.len(),
        font: font("Inter"),
        color: foreground,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = window
        .text_system()
        .shape_line(label, px(12.), &[run], None);
    let width = text.width + px(14.);
    let editor = window.content_mask().bounds;
    let origin = point(
        (corner.x - width - px(12.)).max(editor.left() + px(2.)),
        corner.y.max(editor.top()) + px(12.),
    );
    window.paint_quad(quad(
        Bounds::new(origin, size(width, height)),
        px(4.),
        accent,
        px(0.),
        transparent_black(),
        BorderStyle::Solid,
    ));
    text.paint(
        origin + point(px(7.), px(0.)),
        height,
        TextAlign::Left,
        None,
        window,
        cx,
    )
    .expect("paint figure width");
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Handle, Resize, point, px, size};

    #[test]
    fn all_eight_handles_hit_their_own_square() {
        let image = Bounds::new(point(px(30.), px(40.)), size(px(200.), px(100.)));
        let centers = [
            (34., 44.),
            (130., 44.),
            (226., 44.),
            (226., 90.),
            (226., 136.),
            (130., 136.),
            (34., 136.),
            (34., 90.),
        ];
        for (handle, (x, y)) in Handle::ALL.into_iter().zip(centers) {
            assert_eq!(Handle::hit(image, point(px(x), px(y))), Some(handle));
        }
        assert_eq!(Handle::hit(image, image.center()), None);
        assert_eq!(Handle::hit(image, point(px(29.), px(39.))), None);
    }

    #[test]
    fn corners_project_pointer_motion_and_edges_change_width_with_limits() {
        let width = |handle, dx: f32, dy: f32| {
            let resize = Resize {
                handle,
                origin: point(px(10.), px(20.)),
                image: size(px(200.), px(100.)),
                column: px(400.),
                width: None,
                picture: None,
                scale: 1.,
            };
            resize.width_at(point(px(10. + dx), px(20. + dy)))
        };
        assert_eq!(width(Handle(1, 1), 40., 20.), Some(60));
        assert_eq!(width(Handle(-1, -1), -40., -20.), Some(60));
        assert_eq!(width(Handle(1, -1), 0., -100.), Some(60));
        assert_eq!(width(Handle(-1, 1), 40., -20.), Some(40));
        assert_eq!(width(Handle(1, 0), 42., 100.), Some(61));
        assert_eq!(width(Handle(0, -1), 100., -20.), Some(60));
        assert_eq!(width(Handle(-1, 0), -900., 0.), Some(100));
        assert_eq!(width(Handle(0, 1), 0., -900.), Some(1));
        assert_eq!(width(Handle(1, 1), 0., 0.), None);
    }
}
