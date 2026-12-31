//! What the lines of a repeat make, one copy for each record, below the lines as they are written.
//! Nobody can write there.
use folio_format::NumberedLines;
use shell::palette::Palette;

use super::*;
use crate::projection::Results;

/// The arrow beside a label, and the space before it.
const ARROW: Pixels = px(11.);
const ARROW_GAP: Pixels = px(4.);
/// The sign before the label of a repeat, with the space after it.
const SIGN: Pixels = px(13.);
const SIGN_ROOM: Pixels = px(19.);
/// How much wider the box of a repeat is than its text.
const BOX_PAD: Pixels = px(10.);

/// The rows of what a repeat makes, and how far down each is.
pub(super) struct ResultRows {
    results: Rc<Results>,
    layout: Layout,
    rows: Vec<(Row, Pixels)>,
    pub height: Pixels,
}

/// What a repeat makes, where it shows.
pub(crate) struct ResultsView {
    pub results: Rc<Results>,
    view: Viewport,
}

impl Layout {
    /// What the repeat that a line ends makes, with the look of the text around it.
    pub(super) fn results(&self, id: BlockId, end: usize, window: &Window) -> Option<ResultRows> {
        let view = self.formatted.as_ref().unwrap();
        let projection = view.projection.borrow();
        let start = projection.repeat_ended_at(end)?;
        if view.options.show_markup || !projection.shows_results(start)? {
            return None;
        }
        let results = projection.results()?.clone();
        let copies = results.made.copies(start);
        let lines = copies.first()?.lines.start..copies.last()?.lines.end;
        let table = id.root.checked_sub(1).and_then(|root| {
            let rows = projection.blocks(root, false);
            let is_table = rows.first().is_some_and(|row| row.table.is_some());
            is_table.then(|| self.table_widths(root, &rows, window))
        });
        let mut formatted = FormattedLayout::new(
            results.projection.clone(),
            view.options.clone(),
            view.figures.clone(),
        );
        formatted.widths = table;
        let layout = Layout {
            formatted: Some(formatted),
            color: rgb(if self.dark { 0xa2a9b5 } else { 0x697786 }).into(),
            styles: Default::default(),
            review: Rc::default(),
            folds: Rc::default(),
            fold_controls: None,
            preedit: None,
            ..self.clone()
        };
        let first = Caret {
            offset: lines.start,
            affinity: Affinity::After,
        };
        let mut next = Some(layout.row_at(&results.buffer, first, window));
        let (mut rows, mut height) = (Vec::new(), px(0.));
        while let Some(row) = next.filter(|row| row.line.start < lines.end) {
            let top = height;
            height += row.height(&layout);
            next = layout.adjacent(&row, &results.buffer, true, window);
            rows.push((row, top));
        }
        Some(ResultRows {
            results,
            layout,
            rows,
            height,
        })
    }
}

impl ResultsView {
    /// The written place of the text at a position.
    pub fn written_at(&self, position: Point<Pixels>) -> usize {
        self.results.made.old(self.view.hit(position).offset)
    }

    /// The repeat and the record of the copy at a position.
    pub fn record_at(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let at = self.view.row_at_y(position.y).range().start;
        let copy = self.results.made.copy_at(at)?;
        Some((copy.repeat, copy.row))
    }

    #[cfg(test)]
    pub fn labels(&self, numbered: &NumberedLines) -> Vec<String> {
        let rows = self.view.rows.iter().filter(|row| row.number().is_some());
        let label = |row: &VisualRow| self.results.line_label(row.range().start, numbered);
        rows.filter_map(label).collect()
    }

    /// Where a character of a row that starts with some words is.
    #[cfg(test)]
    pub fn place_of(&self, words: &str, character: usize) -> Option<Point<Pixels>> {
        let mut rows = self.view.rows.iter();
        let row = rows.find(|row| {
            let line = row.source.line.formatted.as_ref();
            line.is_some_and(|line| line.block.text.starts_with(words))
        })?;
        let caret = Caret {
            offset: row.range().start + character - 1,
            affinity: Affinity::After,
        };
        Some(point(row.x(caret) + px(2.), row.text_y() + row.height / 2.))
    }

    pub fn paint(&self, numbered: &NumberedLines, window: &mut Window, cx: &mut App) {
        let view = &self.view;
        let dark = view.layout.dark;
        for frame in view.frames() {
            frame.paint(view.point_scale(), dark, window);
        }
        for (index, row) in view.rows.iter().enumerate() {
            row.paint_grid(false, None, None, Palette::shade(dark, cx), window);
            for (rect, background) in view.style_backgrounds(index) {
                window.paint_quad(fill(rect, background).corner_radii(px(3.)));
            }
            if let Some((image, bounds)) = row.figure() {
                paint_figure(image.clone(), bounds, dark, window);
            }
            for (_, image, bounds) in row.pictures(&view.layout) {
                paint_picture(image, bounds, dark, window);
            }
            view.paint_decorations(row, window, cx);
            row.paint_text(window, cx);
            if view.layout.shows_numbers() && row.number().is_some() {
                let at = row.range().start;
                if let Some(label) = self.results.line_label(at, numbered) {
                    view.paint_number(row, label, false, window, cx);
                }
            }
        }
    }
}

impl Viewport {
    /// The results that show, with their rows that do.
    pub fn results(&self, window: &Window) -> Vec<ResultsView> {
        let rows = self.rows.iter().filter(|row| row.source.index == 0);
        let of_row = |row: &VisualRow| {
            let made = row.source.line.formatted.as_ref()?.results.as_ref()?;
            let seen = made.rows.iter().filter_map(|(one, down)| {
                let top = row.top + *down;
                let is_seen = top < self.layout.bounds.bottom()
                    && top + one.height(&made.layout) > self.layout.bounds.top();
                is_seen.then(|| {
                    let buffer = &made.results.buffer;
                    let mut row = one.clone().shape(&made.layout, buffer, window);
                    row.top = top;
                    row
                })
            });
            let rows: Vec<_> = seen.collect();
            (!rows.is_empty()).then(|| ResultsView {
                results: made.results.clone(),
                view: Self {
                    layout: made.layout.clone(),
                    bottom: row.top + made.height,
                    rows,
                },
            })
        };
        rows.filter_map(of_row).collect()
    }

    /// The results at a position, beside the line numbers.
    pub fn results_at(&self, position: Point<Pixels>, window: &Window) -> Option<ResultsView> {
        if position.x < self.layout.text_left || !self.layout.bounds.contains(&position) {
            return None;
        }
        let row = self.row_at_y(position.y);
        let made = row.source.line.formatted.as_ref()?.results.as_ref()?;
        if row.source.index > 0 || position.y >= row.top + made.height {
            return None;
        }
        let mut all = self.results(window).into_iter();
        all.find(|results| (results.view.rows[0].top..results.view.bottom).contains(&position.y))
    }

    /// The start of the repeat whose label is at a position, if it has results to show.
    pub fn results_label_at(&self, position: Point<Pixels>, window: &Window) -> Option<usize> {
        let row = self.row_at_y(position.y);
        let line = row.source.line.formatted.as_ref()?;
        line.shows_results.filter(|_| row.source.index == 0)?;
        let (_, bounds) = self.repeat_label(row, line.label.as_ref()?, window);
        bounds
            .contains(&position)
            .then_some(line.block.source.start)
    }

    /// A label in the middle of the column, and its room.
    fn middle_label(
        &self,
        row: &VisualRow,
        label: &SharedString,
        window: &Window,
    ) -> (ShapedLine, Bounds<Pixels>) {
        let line = self.shape_label(label, window);
        let left = self.layout.text_left + (self.layout.figure_column() - line.width) / 2.;
        let at = point(left - px(7.), row.text_y() + px(2.));
        let room = size(line.width + px(14.), row.height - px(4.));
        (line, Bounds::new(at, room))
    }

    /// The label of a repeat, and its room with the sign before it and the arrow after it.
    fn repeat_label(
        &self,
        row: &VisualRow,
        label: &SharedString,
        window: &Window,
    ) -> (ShapedLine, Bounds<Pixels>) {
        let line = self.shape_label(label, window);
        let arrow = match row.shows_results() {
            Some(_) => ARROW_GAP + ARROW,
            None => px(0.),
        };
        let at = point(self.layout.text_left, row.text_y());
        let room = size(SIGN_ROOM + line.width + arrow, row.height);
        (line, Bounds::new(at, room))
    }

    /// The head and the end of a repeat are part of its box, and say so at its left.
    fn paint_repeat_label(
        &self,
        row: &VisualRow,
        kind: Kind,
        label: &SharedString,
        window: &mut Window,
        cx: &mut App,
    ) {
        let height = row.height;
        if kind == Kind::BlockEnd {
            let at = point(self.layout.text_left, row.text_y());
            let line = self.shape_label(label, window);
            let _ = line.paint(at, height, TextAlign::Left, None, window, cx);
            return;
        }
        let ink = self.label_ink();
        let (line, room) = self.repeat_label(row, label, window);
        let paint = |path: &'static str, left: Pixels, side: Pixels, window: &mut Window| {
            let at = point(left, room.top() + (height - side) / 2.);
            let _ = window.paint_svg(
                Bounds::new(at, size(side, side)),
                path.into(),
                None,
                TransformationMatrix::unit(),
                ink,
                cx,
            );
        };
        paint("icons/repeat.svg", room.left(), SIGN, window);
        if let Some(shows) = row.shows_results() {
            let path = match shows {
                true => "icons/chevron-down.svg",
                false => "icons/chevron-right.svg",
            };
            paint(path, room.right() - ARROW, ARROW, window);
        }
        let at = point(room.left() + SIGN_ROOM, room.top());
        let _ = line.paint(at, height, TextAlign::Left, None, window, cx);
    }

    /// The boxes of the repeats: one around all that is written and made, darker behind its head
    /// and as white as the page behind its results.
    pub fn paint_repeats(&self, window: &mut Window) {
        let Some(view) = &self.layout.formatted else {
            return;
        };
        let projection = view.projection.borrow();
        if view.options.show_markup || !projection.has_repeats() {
            return;
        }
        let dark = self.layout.dark;
        let ink = |light, black| Hsla::from(rgb(if dark { black } else { light }));
        let (edge, head) = (ink(0xc3d3ea, 0x43536b), ink(0xe3ecf8, 0x2e3a4b));
        let (body, page) = (ink(0xf3f7fc, 0x252b34), ink(0xffffff, 0x1f1f1f));
        let left = self.layout.text_left - BOX_PAD;
        let width = self.layout.figure_column() + BOX_PAD * 2.;
        let of = |row: &VisualRow| projection.repeat_at(row.range().start);
        for rows in self.rows.chunk_by(|a, b| of(a) == of(b)) {
            let (first, last) = (&rows[0], &rows[rows.len() - 1]);
            let Some(start) = of(first) else {
                continue;
            };
            // The rest of one that goes on out of sight is beyond the edge.
            let is_head = first.range().start == start;
            let is_end = projection.repeat_ended_at(last.range().start) == Some(start);
            let beyond = |is_there| if is_there { px(0.) } else { px(20.) };
            let top = first.top - beyond(is_head);
            let bottom = last.top + last.total_height + beyond(is_end);
            let all = Bounds::new(point(left, top), size(width, bottom - top));
            let radius = px(6.);
            window.paint_quad(fill(all, body).corner_radii(radius));
            if is_head {
                let band = Bounds::new(all.origin, size(width, first.total_height));
                let corners = Corners {
                    top_left: radius,
                    top_right: radius,
                    ..Corners::default()
                };
                window.paint_quad(fill(band, head).corner_radii(corners));
            }
            let line = last.source.line.formatted.as_ref();
            if let Some(results) = line.and_then(|line| line.results.as_ref()) {
                let at = point(left, last.top);
                let white = Bounds::new(at, size(width, results.height));
                window.paint_quad(fill(white, page));
                for y in [white.top(), white.bottom()] {
                    let line = Bounds::new(point(left, y), size(width, px(1.)));
                    window.paint_quad(fill(line, edge));
                }
            }
            window.paint_quad(quad(
                all,
                radius,
                transparent_black(),
                px(1.),
                edge,
                BorderStyle::Solid,
            ));
        }
    }

    fn shape_label(&self, label: &SharedString, window: &Window) -> ShapedLine {
        let run = TextRun {
            len: label.len(),
            font: font("Inter"),
            color: self.label_ink(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let text = window.text_system();
        text.shape_line(label.clone(), px(11.), &[run], None)
    }

    fn label_ink(&self) -> Hsla {
        rgb(if self.layout.dark { 0xa2a9b5 } else { 0x697786 }).into()
    }

    /// The bar of a quote, the line across the page, and the words that say what a line does.
    pub fn paint_decorations(&self, row: &VisualRow, window: &mut Window, cx: &mut App) {
        let Some((kind, label)) = row.decorations() else {
            return;
        };
        let dark = self.layout.dark;
        let (left, column) = (self.layout.text_left, self.layout.figure_column());
        let (y, height) = (row.text_y(), row.height);
        let rule: Hsla = rgb(if dark { 0x5a6471 } else { 0xb8c3ce }).into();
        let rule_y = y + height / 2.;
        let is_across = matches!(
            kind,
            Kind::HorizontalLine | Kind::PageBreak | Kind::Contents
        );
        if kind == Kind::Quote {
            let x = match row.shaped.rtl {
                true => row.left + row.shaped.width() + px(6.),
                false => row.left - px(8.),
            };
            let bar = Bounds::new(point(x, y), size(px(2.), height));
            window.paint_quad(fill(bar, rule));
        } else if kind == Kind::HorizontalLine && row.rule().is_some() {
            let at = point(left, rule_y);
            for (bounds, ink) in line_parts(row.rule(), at, column, false, self.point_scale(), dark)
            {
                window.paint_quad(fill(bounds, ink));
            }
        } else if is_across {
            let line = Bounds::new(point(left, rule_y), size(column, px(1.)));
            window.paint_quad(fill(line, rule));
        }
        let Some(label) = label else {
            return;
        };
        if matches!(kind, Kind::Repeat | Kind::BlockEnd) {
            return self.paint_repeat_label(row, kind, label, window, cx);
        }
        let (line, x) = if is_across {
            let (line, room) = self.middle_label(row, label, window);
            window.paint_quad(fill(room, rgb(if dark { 0x1f1f1f } else { 0xffffff })));
            (line, room.left() + px(7.))
        } else {
            (self.shape_label(label, window), row.left)
        };
        line.paint(point(x, y), height, TextAlign::Left, None, window, cx)
            .expect("paint block label");
    }

    /// A number is centred on its line's first row; a picture's number is centred on the picture.
    pub fn paint_number(
        &self,
        row: &VisualRow,
        label: String,
        is_active: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = &self.layout;
        let label = layout.shape_number(label, is_active, layout.dark, window);
        let (y, height) = row
            .figure()
            .map_or((row.text_y(), row.height), |(_, bounds)| {
                let height = layout.row_height;
                (bounds.top() + (bounds.size.height - height) / 2., height)
            });
        let at = point(layout.number_right - label.width, y);
        label
            .paint(at, height, TextAlign::Left, None, window, cx)
            .expect("paint line number");
    }
}

impl VisualRow {
    fn shows_results(&self) -> Option<bool> {
        self.source.line.formatted.as_ref()?.shows_results
    }
}

/// Pictures are made for white paper. Give them some, or dark ink on a clear background vanishes
/// into a dark page.
pub(crate) fn paint_figure(
    image: Arc<RenderImage>,
    bounds: Bounds<Pixels>,
    dark: bool,
    window: &mut Window,
) {
    if dark {
        let pad = px(4.);
        window.paint_quad(fill(bounds.dilate(pad), rgb(0xffffff)).corner_radii(pad));
    }
    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
}

/// A picture among words, or the place of one that cannot be read.
pub(crate) fn paint_picture(
    image: Option<Arc<RenderImage>>,
    bounds: Bounds<Pixels>,
    dark: bool,
    window: &mut Window,
) {
    let Some(image) = image else {
        window.paint_quad(quad(
            bounds,
            px(2.),
            rgb(if dark { 0x34373c } else { 0xeef0f3 }),
            px(1.),
            rgb(if dark { 0x5a6471 } else { 0xb8c3ce }),
            BorderStyle::Solid,
        ));
        return;
    };
    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
}
