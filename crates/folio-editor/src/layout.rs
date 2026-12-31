use shell::palette::Palette;
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::{Arc, LazyLock},
};

use crate::buffer::{Anchor, Buffer, BufferSnapshot};
use folio_format::commands::ticked;
use folio_format::{
    BlockAlignment, CellLine, HouseStyle, Kind, LineLook, PageFont, Pattern, Script, TabAlignment,
    TabStop, TextColor, TextSize, is_right_to_left,
};
use gpui_kit::*;
use unicode_bidi::{BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

mod results;
mod script;
mod table;
use results::ResultRows;
pub(crate) use results::{paint_figure, paint_picture};
pub(crate) use table::SharedGridState;

use script::{Gap, RunSize, ScriptLine, Tabs};

pub fn unfilled_field_background(dark: bool) -> Hsla {
    rgb(if dark { 0x53451b } else { 0xffedac }).into()
}

use crate::{
    EditorAppearance, FormattedOptions, ReviewMark, SourceStyle, SourceStyles,
    document::Affinity,
    figures::Figures,
    folding::{Fold, FoldControls, hidden_at},
    input::PreeditView,
    occurrences::{VisibleText, Word},
    projection::{
        BODY_SIZE, Block, BlockId, ContentsLine, Figure, Held, PICTURE, Projection, Redline,
        ReviewPreview, Segment, Treatment,
    },
    scrollbar::{HeightEstimate, Measure, Metrics},
    table_heads::TableRow,
};

pub(crate) const ROW_HEIGHT: Pixels = px(22.);
const FONT_SIZE: Pixels = px(15.);
pub const PAGE_INSET: Pixels = px(12.);
/// White space between the text and the page's edges (or the line numbers).
pub const PAGE_TEXT_INSET: Pixels = px(32.);

fn figure_size(natural: Size<DevicePixels>, column: Pixels, width: Option<u8>) -> Size<Pixels> {
    let natural_width = natural.width.0 as f32;
    let width = width.map_or_else(
        || px(natural_width).min(column),
        |percent| column * (f32::from(percent) / 100.),
    );
    size(width, width * (natural.height.0 as f32 / natural_width))
}

#[derive(Clone, Copy)]
pub(crate) struct Caret {
    pub offset: usize,
    pub affinity: Affinity,
}

/// A line of the text on screen, for another view of the document to follow.
/// It is the top line at the start of the text and the bottom line at its end.
#[derive(Clone, Debug)]
pub struct ReadingPlace {
    /// From the start of the row to the start of the next one.
    pub row: Range<usize>,
    /// How far down the row the place is, from 0 to 1.
    pub within: f32,
    /// How far down the text the reader has scrolled, from 0 to 1.
    pub down: f32,
    scroll: Scroll,
}

impl ReadingPlace {
    /// Whether the text has not been scrolled between the two.
    pub fn same_scroll(&self, other: &Self) -> bool {
        self.scroll == other.scroll
    }

    /// Whether this place is further in the text than the other.
    pub fn is_after(&self, other: &Self) -> bool {
        (self.row.start, self.within) > (other.row.start, other.within)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Scroll {
    pub anchor: Anchor,
    pub inset: Pixels,
    pub row_delta: isize,
    pub preedit_byte: Option<usize>,
}

impl Scroll {
    pub fn at(buffer: &Buffer, offset: usize, inset: Pixels) -> Self {
        // What is written at the start of the first row on the screen stays on the screen.
        let anchor = buffer.anchor_before(offset);
        Self {
            anchor,
            inset,
            row_delta: 0,
            preedit_byte: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Layout {
    pub bounds: Bounds<Pixels>,
    pub text_left: Pixels,
    pub gutter_right: Pixels,
    pub number_right: Pixels,
    pub row_height: Pixels,
    font_size: Pixels,
    color: Hsla,
    styles: SourceStyles,
    font: Font,
    appearance: EditorAppearance,
    formatted: Option<FormattedLayout>,
    dark: bool,
    review: Rc<[ReviewMark]>,
    folds: Rc<[Fold]>,
    fold_controls: Option<Rc<FoldControls>>,
    preedit: Option<PreeditView>,
}

#[derive(Clone)]
pub(crate) struct FormattedLayout {
    pub projection: Rc<RefCell<Projection>>,
    pub options: FormattedOptions,
    pub figures: Rc<Figures>,
    pub figure_preview: Option<(usize, u8)>,
    /// The picture among words that is being resized, and how much larger it shows.
    pub picture_preview: Option<(usize, f32)>,
    /// The picture that is cropped shows all of itself, with this size.
    pub figure_whole: Option<(usize, Size<Pixels>)>,
    /// The widths of a table's columns while one is dragged.
    pub column_preview: Option<(usize, Vec<Option<u8>>)>,
    /// The widths of the table that the results of a repeat go on with.
    widths: Option<Rc<[Pixels]>>,
    lines: Rc<RefCell<HashMap<usize, Vec<Rc<DisplayLine>>>>>,
    pub grid_state: SharedGridState,
    pub active_table: Option<usize>,
}

impl FormattedLayout {
    pub fn new(
        projection: Rc<RefCell<Projection>>,
        options: FormattedOptions,
        figures: Rc<Figures>,
    ) -> Self {
        Self {
            projection,
            options,
            figures,
            figure_preview: None,
            picture_preview: None,
            figure_whole: None,
            column_preview: None,
            widths: None,
            lines: Default::default(),
            grid_state: Default::default(),
            active_table: None,
        }
    }
}

/// Where a line broken at `offset` goes on: spaces stay on the line they end.
fn after_spaces(text: &str, offset: usize) -> usize {
    let rest = &text[offset..];
    offset + rest.len() - rest.trim_start_matches(' ').len()
}

impl Layout {
    pub fn figure_column(&self) -> Pixels {
        (self.bounds.right() - self.text_left - self.text_inset()).max(px(1.))
    }

    pub fn measure(&self) -> Measure {
        Measure {
            width: self.bounds.right() - self.text_left,
            font: self.font.clone(),
            font_size: self.font_size,
            row_height: self.row_height,
        }
    }

    pub fn seek_scroll(&self, buffer: &Buffer, row: u32, inset: Pixels, window: &Window) -> Scroll {
        let snapshot = self.snapshot(buffer);
        let at = snapshot.point_to_offset(crate::buffer::Point::new(
            row.min(snapshot.max_point().row),
            0,
        ));
        let margin = if row == 0 { self.page_margin() } else { px(0.) };
        self.shift(
            buffer,
            Scroll::at(buffer, self.source_offset(at), margin),
            inset,
            window,
        )
    }

    pub fn horizontal_padding(
        buffer: &Buffer,
        projection: Option<&Projection>,
        appearance: &EditorAppearance,
        window: &Window,
    ) -> (Pixels, Pixels, Pixels) {
        if !appearance.line_numbers {
            return (px(0.), px(0.), Self::inset(appearance));
        }
        // Room for three digits from the start, so the text does not shift
        // when a document reaches line 100.
        let digits = |count: u32| (count.max(1).ilog10() + 1) as usize;
        let results = projection.map_or(0, Projection::most_results) as u32;
        // A label such as `13-1` fits in the room of three digits and the space beside it.
        let of_results = if results > 0 { digits(results) } else { 0 };
        let digits = (digits(buffer.row_count()) + of_results).max(3);
        let system = window.text_system();
        let font = Self::gutter_font(&appearance.gutter_font);
        let digit = system.layout_width(system.resolve_font(&font), appearance.gutter_size, '0');
        let number_right = digit * digits + PAGE_INSET;
        let gutter_right = number_right + PAGE_INSET;
        let text_left = gutter_right + Self::inset(appearance);
        (number_right, gutter_right, text_left)
    }

    fn gutter_font(font: &Font) -> Font {
        // OpenType tabular numerals keep right-aligned gutter labels steady.
        static TABULAR_DIGITS: LazyLock<FontFeatures> =
            LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
        Font {
            features: TABULAR_DIGITS.clone(),
            ..font.clone()
        }
    }

    /// The white space between the text and the page's edges.
    pub fn inset(appearance: &EditorAppearance) -> Pixels {
        appearance
            .page
            .map_or(PAGE_TEXT_INSET, |page| page.text_inset)
    }

    pub(crate) fn text_inset(&self) -> Pixels {
        Self::inset(&self.appearance)
    }

    pub fn width_with_padding(
        measure: Pixels,
        text_left: Pixels,
        appearance: &EditorAppearance,
    ) -> Pixels {
        measure + text_left + Self::inset(appearance)
    }

    pub fn new(
        bounds: Bounds<Pixels>,
        buffer: &Buffer,
        styles: SourceStyles,
        formatted: Option<FormattedLayout>,
        appearance: &EditorAppearance,
        review: Rc<[ReviewMark]>,
        window: &Window,
    ) -> Self {
        let text_style = window.text_style();
        let font = text_style.font();
        let (font_size, row_height) = Self::font_metrics(&text_style, window);
        let dark = formatted
            .as_ref()
            .map_or_else(|| text_style.color.l > 0.5, |view| view.options.dark);
        let (number_right, gutter_right, text_left) = Self::horizontal_padding(
            buffer,
            formatted
                .as_ref()
                .map(|view| view.projection.borrow())
                .as_deref(),
            appearance,
            window,
        );
        Self {
            bounds,
            text_left: bounds.left() + text_left,
            gutter_right: bounds.left() + gutter_right,
            number_right: bounds.left() + number_right,
            row_height,
            font_size,
            color: text_style.color,
            styles,
            font,
            appearance: appearance.clone(),
            formatted,
            dark,
            review,
            folds: Rc::default(),
            fold_controls: None,
            preedit: None,
        }
    }

    fn font_metrics(text_style: &TextStyle, window: &Window) -> (Pixels, Pixels) {
        match text_style.font_size {
            AbsoluteLength::Pixels(size) => (
                size,
                text_style
                    .line_height
                    .to_pixels(size.into(), window.rem_size()),
            ),
            AbsoluteLength::Rems(_) => (FONT_SIZE, ROW_HEIGHT),
        }
    }

    pub fn matches_text_style(&self, window: &Window) -> bool {
        let style = window.text_style();
        self.font == style.font()
            && self.color == style.color
            && (self.font_size, self.row_height) == Self::font_metrics(&style, window)
    }

    fn line(&self, buffer: &Buffer, number: u32, window: &Window) -> Rc<DisplayLine> {
        let buffer = self.snapshot(buffer);
        let start = buffer.point_to_offset(crate::buffer::Point::new(number, 0));
        let end = start + buffer.line_len(number) as usize;
        let source: String = buffer.text_for_range(start..end).collect();
        let width = self.width_for_line(start, px(0.), window);
        let marks = self.marks(&(start..end));
        if !marks.is_empty() {
            let mut block = Block::new(start..end, Kind::Paragraph);
            block.push(
                &source,
                start..end,
                Default::default(),
                Treatment::Text,
                false,
            );
            block.review(marks, true, None);
            let rows = self.projected_rows(&block, [width; 2], self.font_size, true, window);
            return Rc::new(DisplayLine {
                number,
                start,
                source: String::new(),
                rows,
                source_projection: Some(block),
                formatted: None,
                grid: None,
            });
        }
        let mut breaks = vec![0];
        let styles = self.styles.borrow();
        let first = styles.partition_point(|(range, _)| range.end <= start);
        let styled = styles
            .get(first)
            .is_some_and(|(range, _)| range.start < end);
        if styled && !has_right_to_left(&source) {
            let runs = self.runs(&styles, start..end);
            let lines = window
                .text_system()
                .shape_text(
                    SharedString::new(&source),
                    self.font_size,
                    &runs,
                    Some(width),
                    None,
                )
                .expect("shape styled source line");
            if let Some(line) = lines.first() {
                breaks.extend(
                    line.wrap_boundaries
                        .iter()
                        .map(|boundary| {
                            line.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix]
                                .index
                        })
                        .map(|offset| after_spaces(&source, offset))
                        .filter(|&offset| offset > 0 && offset < source.len()),
                );
                breaks.dedup();
            }
        } else {
            let mut wrapper = window
                .text_system()
                .line_wrapper(self.font.clone(), self.font_size);
            breaks.extend(
                wrapper
                    .wrap_line(
                        &[LineFragment::text(&source)],
                        width,
                        IndentAdjustment::NoIndent,
                    )
                    .map(|boundary| boundary.ix),
            );
        }
        breaks.push(source.len());
        let rows = breaks.windows(2).map(|pair| pair[0]..pair[1]).collect();
        Rc::new(DisplayLine {
            number,
            start,
            source,
            rows,
            source_projection: None,
            formatted: None,
            grid: None,
        })
    }

    pub fn with_folds(mut self, folds: Rc<[Fold]>, controls: Option<Rc<FoldControls>>) -> Self {
        self.folds = folds;
        if !self.shows_numbers()
            && let Some(controls) = &controls
        {
            self.text_left += controls.icon_size;
        }
        self.fold_controls = controls;
        self
    }

    pub fn with_preedit(mut self, preedit: Option<PreeditView>) -> Self {
        if let Some(view) = &preedit {
            let map = |range: &Range<usize>| {
                view.to_view(range.start, false)..view.to_view(range.end, false)
            };
            let styles = self
                .styles
                .borrow()
                .iter()
                .filter_map(|(range, style)| {
                    let range = map(range);
                    (!range.is_empty()).then_some((range, *style))
                })
                .collect();
            self.styles = Rc::new(RefCell::new(styles));
            self.review = self
                .review
                .iter()
                .cloned()
                .map(|mut mark| {
                    mark.range = map(&mark.range);
                    mark
                })
                .collect();
            self.folds = self
                .folds
                .iter()
                .filter(|fold| fold.body.end <= view.source.start || fold.start > view.source.end)
                .cloned()
                .map(|mut fold| {
                    fold.start = view.to_view(fold.start, false);
                    fold.body =
                        view.to_view(fold.body.start, false)..view.to_view(fold.body.end, false);
                    fold
                })
                .collect();
        }
        self.preedit = preedit;
        self
    }

    pub fn snapshot<'a>(&'a self, buffer: &'a Buffer) -> &'a BufferSnapshot {
        self.preedit.as_ref().map_or(buffer, |view| &view.snapshot)
    }

    fn source_offset(&self, at: usize) -> usize {
        self.preedit
            .as_ref()
            .map_or(at, |view| view.to_source(at, false))
    }

    fn width_for_line(&self, start: usize, indent: Pixels, window: &Window) -> Pixels {
        let available =
            (self.bounds.right() - self.text_left - self.text_inset() - indent).max(px(1.));
        if let Some(controls) = &self.fold_controls
            && let Some(fold) = self.fold_at(start)
        {
            let label = self.fold_label(controls, fold, window);
            (available - label.width - controls.gap * 3.).max(available / 2.)
        } else {
            available
        }
    }

    fn fold_label(&self, controls: &FoldControls, fold: &Fold, window: &Window) -> ShapedLine {
        let label = (controls.hidden_lines)(fold.lines);
        let run = TextRun {
            len: label.len(),
            font: Self::gutter_font(&self.appearance.gutter_font),
            color: self.fold_ink(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(label, self.appearance.gutter_size, &[run], None)
    }

    fn fold_ink(&self) -> Hsla {
        rgb(if self.dark { 0xadadad } else { 0x627085 }).into()
    }

    pub fn fold_at(&self, start: usize) -> Option<&Fold> {
        self.folds
            .binary_search_by_key(&start, |fold| fold.start)
            .ok()
            .map(|index| &self.folds[index])
    }

    pub fn is_formatted(&self) -> bool {
        self.formatted.is_some()
    }

    pub fn handle_right(&self) -> Pixels {
        if self.shows_numbers() {
            self.gutter_right
        } else {
            self.text_left
                - self
                    .fold_controls
                    .as_ref()
                    .map_or(px(0.), |controls| controls.icon_size)
        }
    }

    pub fn in_gutter(&self, x: Pixels) -> bool {
        (self.bounds.left()..self.handle_right()).contains(&x)
    }

    pub fn shows_numbers(&self) -> bool {
        self.appearance.line_numbers
    }

    pub fn page_margin(&self) -> Pixels {
        self.appearance
            .page
            .map_or(px(0.), |page| page.text_inset + page.desk)
    }

    fn formatted_lines(
        &self,
        root: usize,
        buffer: &Buffer,
        window: &Window,
    ) -> Vec<Rc<DisplayLine>> {
        let view = self.formatted.as_ref().unwrap();
        view.lines
            .borrow_mut()
            .entry(root)
            .or_insert_with(|| {
                let blocks = view
                    .projection
                    .borrow()
                    .blocks(root, view.options.show_markup);
                let mut widths = HashMap::new();
                for rows in blocks.chunk_by(|a, b| {
                    a.table.as_ref().map(|row| row.start) == b.table.as_ref().map(|row| row.start)
                }) {
                    if let Some(first) = &rows[0].table {
                        let own = view.widths.clone();
                        let own = own.filter(|widths| widths.len() == first.columns.len());
                        let own = own.unwrap_or_else(|| self.table_widths(root, rows, window));
                        widths.insert(first.start, own);
                    }
                }
                let count = blocks.len();
                blocks
                    .into_iter()
                    .enumerate()
                    .map(|(part, block)| {
                        let id = BlockId { root, part };
                        let last = part + 1 == count;
                        if let Some(row) = &block.table {
                            let widths = &widths[&row.start];
                            self.grid_line(id, block, widths, buffer, window)
                        } else {
                            self.formatted_line(id, last, block, buffer, window)
                        }
                    })
                    .collect()
            })
            .clone()
    }

    /// The widths of a table, with all that is one with it on paper.
    fn table_widths(&self, root: usize, rows: &[Block], window: &Window) -> Rc<[Pixels]> {
        let view = self.formatted.as_ref().unwrap();
        let projection = view.projection.borrow();
        let show_markup = view.options.show_markup;
        let mut beside: Vec<Block> = Vec::new();
        for other in projection.printed_together(root) {
            if other != root {
                beside.extend(projection.blocks(other, show_markup));
            }
        }
        if !beside.is_empty()
            && let Some(results) = projection.results()
        {
            let table = &rows[0].table.as_ref().unwrap();
            let made = results.projection.borrow();
            let root = made.root_at(results.made.new_place(table.start));
            beside.extend(made.blocks(root, show_markup));
        }
        self.grid_widths(rows[0].table.as_ref().unwrap().start, rows, &beside, window)
    }

    /// A size the document gives, at the scale of the text on the screen.
    fn document_size(&self, size: TextSize) -> Pixels {
        self.page_length(|_| size.points())
    }

    /// A length on the page, in points, at that scale.
    fn page_length(&self, points: impl FnOnce(&HouseStyle) -> f32) -> Pixels {
        let view = self.formatted.as_ref().unwrap();
        let style = view.projection.borrow().fields().house_style();
        self.font_size * (points(&style) / style.size)
    }

    /// The height of each row, which larger pieces of text make higher.
    fn row_heights(
        &self,
        block: &Block,
        rows: &[Range<usize>],
        font_size: Pixels,
        height: Pixels,
    ) -> Vec<Pixels> {
        rows.iter()
            .map(|row| {
                let segments = block.segments_at(row.clone());
                let sizes = segments
                    .iter()
                    .filter_map(|segment| segment.style.look.size);
                let height = sizes
                    .map(|size| height * (self.document_size(size) / font_size))
                    .fold(height, Pixels::max);
                self.pictures_in(block, segments)
                    .map(|(_, _, size)| size.height + height * PICTURE_FOOT)
                    .fold(height, Pixels::max)
            })
            .collect()
    }

    /// The pictures among some words, with where they are written and how large they are.
    fn pictures_in<'a>(
        &'a self,
        block: &'a Block,
        segments: &'a [Segment],
    ) -> impl Iterator<Item = (usize, Option<Arc<RenderImage>>, Size<Pixels>)> + 'a {
        let is_picture = |segment: &&Segment| segment.treatment == Treatment::Picture;
        segments.iter().filter(is_picture).filter_map(|segment| {
            let at = segment.source.start;
            let (_, picture) = block.pictures.iter().find(|(start, _)| *start == at)?;
            let view = self.formatted.as_ref().unwrap();
            if let Some((_, size)) = view.figure_whole.filter(|(start, _)| *start == at) {
                let image = view.figures.image(&picture.path, Default::default());
                return Some((at, image, size));
            }
            let (image, size) = self.picture(picture);
            let preview = view.picture_preview.filter(|(start, _)| *start == at);
            let size = size.map(|side| side * preview.map_or(1., |(_, scale)| scale));
            Some((at, image, size))
        })
    }

    /// A picture that stands in a line, as large as on the page.
    fn picture(&self, figure: &Figure) -> (Option<Arc<RenderImage>>, Size<Pixels>) {
        let view = self.formatted.as_ref().unwrap();
        let image = view.figures.image(&figure.path, figure.crop);
        let natural = image.as_ref().map(|image| image.size(0));
        let natural = natural.map_or((96., 96.), |size| {
            (size.width.0 as f32, size.height.0 as f32)
        });
        let own = self.own_size(figure, natural);
        let points = own.unwrap_or((natural.0 * 0.75, natural.1 * 0.75));
        let shown = size(
            self.page_length(|_| points.0),
            self.page_length(|_| points.1),
        );
        let part = (self.figure_column() / shown.width).min(1.);
        (image, size(shown.width * part, shown.height * part))
    }

    /// The size that a picture gives itself, in points. One of nothing goes with the other.
    fn own_size(&self, figure: &Figure, natural: (f32, f32)) -> Option<(f32, f32)> {
        let size = figure
            .size
            .filter(|size| size.iter().any(|side| *side > 0.))?;
        Some(folio_format::picture_size(Some(size), natural.into()).into())
    }

    /// Where a header, a footer or a text box stands: from the left of the text, and its width.
    fn held_frame(&self, held: &Held) -> (Pixels, Pixels) {
        let (left, width) = held.outer.as_deref().map_or_else(
            || (px(0.), self.figure_column()),
            |outer| self.held_room(outer),
        );
        let indent = self.font_size * (held.indent as f32 * INDENT);
        let width = (width - indent).max(px(1.));
        let own = held.width.map(|own| self.page_length(|_| own));
        let least = self.font_size * 8.;
        (
            left + indent,
            own.map_or(width, |own| own.max(least).min(width)),
        )
    }

    /// The room for what it holds.
    fn held_room(&self, held: &Held) -> (Pixels, Pixels) {
        let (left, width) = self.held_frame(held);
        let pad = match held.padding {
            Some([_, side]) => self.page_length(|_| side).min(width * 0.2),
            None => self.font_size * HELD_PAD,
        };
        (left + pad, (width - pad * 2.).max(px(1.)))
    }

    /// The room for the lines around a block.
    fn room(&self, block: &Block) -> (Pixels, Pixels) {
        block.held.as_deref().map_or_else(
            || (px(0.), self.figure_column()),
            |held| self.held_room(held),
        )
    }

    /// How the first line of a box looks, if it is not like the others.
    fn lead(&self, block: &Block) -> Option<(f32, Hsla)> {
        let lead = self.appearance.boxed.as_ref()?.lead;
        lead.filter(|_| block.source.start == 0)
    }

    fn formatted_line(
        &self,
        id: BlockId,
        last: bool,
        mut block: Block,
        buffer: &Buffer,
        window: &Window,
    ) -> Rc<DisplayLine> {
        let buffer = self.snapshot(buffer);
        let include_end = block.source.end == buffer.len()
            && (block.source.is_empty() || buffer.max_point().column > 0);
        self.review_formatted_block(&mut block, include_end);
        let boxed = self.appearance.boxed.as_ref();
        block.alignment = block
            .alignment
            .or_else(|| boxed.and_then(|boxed| boxed.alignment));
        let row = buffer.offset_to_point(block.source.start).row;
        let point_size = match block.kind {
            Kind::Heading(level) => HouseStyle::HEADINGS[usize::from(level - 1)],
            _ => BODY_SIZE * self.lead(&block).map_or(1., |(scale, _)| scale),
        };
        let font_size = block
            .look
            .size
            .map_or(self.font_size * (point_size / BODY_SIZE), |size| {
                self.document_size(size)
            });
        let (inset, column) = self.room(&block);
        // A blank line keeps a full row: a shorter one jumps when the user types
        // into it and breaks the rhythm of the line numbers.
        let line = block.stand.line;
        let spacing = line.line_spacing.map_or(1., |own| {
            let view = self.formatted.as_ref().unwrap();
            own.value() / view.projection.borrow().fields().house_style().line_spacing
        });
        let height = self.row_height * (font_size / self.font_size) * spacing;
        let [left, right, first] = block.stand.sides.map_or_else(
            || {
                let levels = block.indent as f32 * INDENT;
                let quote = if block.kind == Kind::Quote { 1. } else { 0. };
                [self.font_size * (levels + quote), px(0.), px(0.)]
            },
            |sides| sides.map(|side| self.page_length(|_| side)),
        );
        let start = (left + first.min(px(0.))).max(px(0.)).min(column * 0.6);
        let right = right.max(px(0.)).min(column * 0.3);
        let width = self.width_for_line(block.source.start, inset + start, window);
        let width = width.min((column - start - right).max(px(1.)));
        let indent = if is_right_to_left(&block.text) {
            // Its indent is on the right.
            let end = column.min(self.figure_column() - inset) - start;
            inset + (end - width).max(px(0.))
        } else {
            inset + start
        };
        let number = if block.hanging_end > 0 {
            self.shape_formatted(&block, 0..block.hanging_end, font_size, window)
                .width()
        } else {
            px(0.)
        };
        let hanging = match line.first_line {
            None => number.min(width / 2.),
            Some(_) => (-first).max(px(0.)).min(width / 2.),
        };
        let first = first.max(px(0.)).min(width / 2.);
        let rows = self.projected_rows(
            &block,
            [
                (width - first - number).max(width / 4.),
                (width - hanging).max(px(1.)),
            ],
            font_size,
            false,
            window,
        );
        let view = self.formatted.as_ref().unwrap();
        let contents = (block.kind == Kind::Contents)
            .then(|| view.projection.borrow().contents_at(block.source.start))
            .flatten();
        // The first and the last line of a box are its edges, each in the middle of its line.
        let edge = block.held.as_ref().filter(|_| !view.options.show_markup);
        let edge = edge.and_then(|held| {
            let [first, last] = held.edges;
            let at = Some(block.source.start);
            let is_first = at == first;
            let [up, _] = held.padding?;
            (is_first || at == last).then(|| (is_first, self.page_length(|_| up)))
        });
        let label = match block.kind {
            Kind::PageBreak => Some(view.options.page_break.clone()),
            Kind::Repeat => block.repeat.as_ref().map(view.options.repeat.0),
            Kind::BlockEnd if edge.is_none() => Some(view.options.repeat_end.clone()),
            Kind::Header if !view.options.show_markup => Some(view.options.header.clone()),
            Kind::Footer if !view.options.show_markup => Some(view.options.footer.clone()),
            Kind::TextBox if !view.options.show_markup => Some(view.options.text_box.clone()),
            Kind::HorizontalLine if !block.words.is_empty() => Some(view.options.line.clone()),
            Kind::Contents if contents.is_none() => Some(view.options.repeated_contents.clone()),
            Kind::Contents => Some(view.options.contents.clone()),
            _ => None,
        };
        let results = (block.kind == Kind::BlockEnd)
            .then(|| self.results(id, block.source.start, window))
            .flatten();
        let shows_results = (block.kind == Kind::Repeat && !view.options.show_markup)
            .then(|| view.projection.borrow().shows_results(block.source.start))
            .flatten();
        let label = label.map(|label| match block.words.is_empty() {
            true => label,
            false => format!("{label} \u{b7} {}", block.words).into(),
        });
        let contents = contents.unwrap_or_default();
        let image = block.figure.as_ref().and_then(|figure| {
            let whole = view.figure_whole;
            let whole = whole.filter(|(at, _)| *at == block.source.start);
            let crop = whole.map_or(figure.crop, |_| Default::default());
            let image = view.figures.image(&figure.path, crop)?;
            let requested = view
                .figure_preview
                .filter(|(at, _)| *at == block.source.start)
                .map(|(_, width)| width)
                .or(figure.width);
            let available = if requested.is_some() { column } else { width };
            let natural = image.size(0);
            let own = self
                .own_size(figure, (natural.width.0 as f32, natural.height.0 as f32))
                .filter(|_| requested.is_none())
                .map(|(width, height)| {
                    let width = self.page_length(|_| width);
                    let part = (column / width).min(1.);
                    size(width * part, self.page_length(|_| height) * part)
                });
            let size = whole.map_or_else(
                || own.unwrap_or_else(|| figure_size(natural, available, requested)),
                |(_, size)| size,
            );
            let indent = start.min(column - size.width);
            let slack = column - indent - size.width;
            let left = self.text_left
                + inset
                + indent
                + match block.alignment {
                    Some(BlockAlignment::Center) => slack / 2.,
                    Some(BlockAlignment::Right) => slack,
                    None | Some(BlockAlignment::Justify) => px(0.),
                };
            Some((image, left, size))
        });
        // A picture alone fills its row. Captions and tags need a text row.
        let picture_only = image.is_some() && block.text.trim().is_empty();
        let height = if picture_only { px(0.) } else { height };
        let heights = self.row_heights(&block, &rows, font_size, height);
        let above = block.stand.above.map(|above| self.page_length(|_| above));
        // The room in a box that is more than the half of a line.
        let more = edge.map_or(px(0.), |(_, up)| (up - height / 2.).max(px(0.)));
        let spacing = self.page_length(|style| style.paragraph_spacing);
        let before = match block.kind {
            // Its last line has the room below a line under it.
            _ if edge.is_some_and(|(is_first, _)| !is_first) => (more - spacing).max(px(0.)),
            _ if let Some(above) = above => above,
            Kind::Heading(_) if self.appearance.page.is_none() || id.root != 0 || id.part != 0 => {
                height * 0.32
            }
            _ => px(0.),
        } + image.as_ref().map_or(px(0.), |(_, _, size)| {
            size.height + if picture_only { px(0.) } else { px(6.) }
        }) + results.as_ref().map_or(px(0.), |results| results.height);
        let after = match block.kind {
            Kind::Contents => height * contents.len(),
            // Paragraphs take their spacing from the blank line between them, so
            // body rows keep one rhythm with the line numbers.
            Kind::Figure if !picture_only => px(4.),
            Kind::Heading(_) if line.below.is_none() => px(4.),
            _ => px(0.),
        } + match block.kind {
            _ if let Some((is_first, _)) = edge => {
                if is_first {
                    more
                } else {
                    spacing
                }
            }
            Kind::PageBreak
            | Kind::Repeat
            | Kind::Box
            | Kind::BlockEnd
            | Kind::HorizontalLine
            | Kind::Contents
            | Kind::Header
            | Kind::Footer
            | Kind::TextBox
            | Kind::Figure => px(0.),
            // The lines of code stay together.
            Kind::CodeFence if !last => px(0.),
            _ => match (block.stand.below, boxed) {
                (Some(below), _) => self.page_length(|_| below),
                (None, Some(boxed)) => boxed.paragraph_spacing,
                (None, None) => self.page_length(|style| style.paragraph_spacing),
            },
        };
        Rc::new(DisplayLine {
            number: row,
            start: block.source.start,
            source: String::new(),
            rows,
            source_projection: None,
            formatted: Some(FormattedLine {
                id,
                block,
                indent,
                first,
                hanging,
                width,
                font_size,
                heights,
                before,
                after,
                is_edge: edge.is_some(),
                label,
                contents,
                image,
                results,
                shows_results,
            }),
            grid: None,
        })
    }

    fn marks(&self, range: &Range<usize>) -> &[ReviewMark] {
        let start = self
            .review
            .partition_point(|mark| mark.range.end < range.start);
        let end = self
            .review
            .partition_point(|mark| mark.range.start <= range.end);
        &self.review[start..end]
    }

    fn review_formatted_block(&self, block: &mut Block, include_end: bool) {
        let marks = self.marks(&block.source);
        let view = self.formatted.as_ref().unwrap();
        let proposed = (!view.options.show_markup
            && marks
                .iter()
                .any(|mark| mark.agent_proposal.is_some() && mark.proposed.is_some()))
        .then(|| {
            view.projection
                .borrow()
                .cached_proposed_inlays(&self.review)
        });
        block.review(marks, include_end, proposed.as_deref());
    }

    pub fn review_changed(&self, row: &VisualRow) -> bool {
        if row.source.line.projection().is_some_and(|block| {
            block
                .segments_at(row.source.display())
                .iter()
                .any(Segment::is_review_inlay)
        }) {
            return true;
        }
        let range = row.range();
        // With its line break, a line ends where the next one starts.
        let broken = self.formatted.as_ref().is_some_and(|view| {
            let projection = view.projection.borrow();
            projection.source()[range.clone()].ends_with('\n')
        });
        let at_end = row.source.is_last() && !broken;
        self.marks(&range).iter().any(|mark| {
            let start = mark.range.start;
            (start < range.end || at_end && start == range.end)
                && if mark.range.is_empty() {
                    range.start <= start
                } else {
                    range.start < mark.range.end
                }
        })
    }

    fn projected_rows(
        &self,
        block: &Block,
        // For the first row, without its number, and for the others.
        [first, others]: [Pixels; 2],
        font_size: Pixels,
        source: bool,
        window: &Window,
    ) -> Vec<Range<usize>> {
        prepare_fonts(block, window);
        let mut rows = Vec::new();
        let mut start = 0;
        for physical in block.text.split('\n') {
            let end = start + physical.len();
            let mut body_start = if start == 0 { block.hanging_end } else { start };
            let mut last = start;
            'wrap: while body_start < end {
                let range = body_start..end;
                let is_first = rows.is_empty();
                let width = if is_first { first } else { others };
                let (runs, scripts) = self.projected_runs(block, range.clone(), source, font_size);
                let text = shown_text(block, range.clone());
                let boundaries = if scripts.is_empty() && !has_right_to_left(&text) {
                    let lines = window
                        .text_system()
                        .shape_text(text, font_size, &runs, Some(width), None)
                        .expect("wrap formatted block");
                    lines
                        .first()
                        .into_iter()
                        .flat_map(|line| {
                            line.wrap_boundaries.iter().map(|boundary| {
                                line.unwrapped_layout.runs[boundary.run_ix].glyphs
                                    [boundary.glyph_ix]
                                    .index
                            })
                        })
                        .collect()
                } else {
                    let tabs = self.tabs(block, range, others);
                    let rtl = is_right_to_left(&block.text);
                    let line =
                        ScriptLine::shape(text, font_size, runs, &scripts, &tabs, rtl, window);
                    line.wrap(width)
                };
                for boundary in boundaries {
                    let candidate = body_start + boundary;
                    let offset = if let Some(segment) =
                        block.segments_at(candidate..candidate + 1).first()
                        && segment.atomic
                        && !matches!(block.kind, Kind::Cell | Kind::HeaderCell)
                        && !segment.source.is_empty()
                        && segment.display.start > last.max(body_start)
                        && candidate > segment.display.start
                    {
                        // Move the entire value to the next row first. A value
                        // wider than the row wraps like other text.
                        segment.display.start
                    } else {
                        candidate
                    };
                    let offset = after_spaces(&block.text, offset);
                    if offset > last && offset < end {
                        rows.push(last..offset);
                        last = offset;
                        // The first row can have other room than those after it.
                        if offset != candidate || is_first && first != others {
                            // The remaining wrap boundaries were measured
                            // from the original split inside the value.
                            body_start = offset;
                            continue 'wrap;
                        }
                    }
                }
                break;
            }
            rows.push(last..end);
            start = end + 1;
        }
        rows
    }

    fn projected_runs(
        &self,
        block: &Block,
        range: Range<usize>,
        source: bool,
        font_size: Pixels,
    ) -> (Vec<TextRun>, Vec<(usize, RunSize)>) {
        let boxed = self.appearance.boxed.as_ref();
        let bold = block.bold || boxed.is_some_and(|boxed| boxed.bold);
        // A slide has its own colours, and quoted text that of the page.
        let house = self.formatted.as_ref().filter(|_| boxed.is_none());
        let house = house
            .filter(|_| block.kind != Kind::Quote)
            .and_then(|view| {
                let color = view.projection.borrow().fields().house_style().color;
                ink(color, self.dark)
            });
        let lead = self.lead(block).map(|(_, color)| color);
        let usual = lead.or(house).unwrap_or(self.color);
        let source_styles = self.styles.borrow();
        let mut runs = Vec::new();
        let mut sizes = Vec::new();
        for segment in block.segments_at(range.clone()) {
            let display =
                segment.display.start.max(range.start)..segment.display.end.min(range.end);
            let start = runs.len();
            let color = match segment.style.look.color {
                Some(TextColor::Black) => self.color,
                _ => usual,
            };
            if source && !segment.source.is_empty() {
                self.source_runs(&source_styles, block.source_span(display), &mut runs);
            } else {
                let font = if segment.treatment == Treatment::Tag {
                    &self.appearance.gutter_font
                } else {
                    &self.font
                };
                let style = formatted_style(segment, bold, self.dark);
                if source {
                    runs.push(text_run(font, color, display.len(), style));
                } else {
                    let base = self.run_size(segment, font_size);
                    let mut at = display.start;
                    for (length, own) in self.pieces(block, segment, display) {
                        let text = &block.text[at..at + length];
                        at += length;
                        let size = RunSize {
                            scale: base.scale * own.scale,
                            shift: base.shift,
                            gap: own.gap,
                        };
                        for part in checkbox_parts(text) {
                            if size != RunSize::default() {
                                sizes.push((runs.len(), size));
                            }
                            let mut run = text_run(font, color, part.len(), style);
                            if part.starts_with(is_checkbox) {
                                run.font.family = CHECKBOX_FONT.into();
                            }
                            runs.push(run);
                        }
                    }
                }
            }
            if let Some(redline) = segment.redline {
                for run in &mut runs[start..] {
                    self.style_redline(run, segment, redline);
                }
            }
        }
        (runs, sizes)
    }

    /// How large a piece of the text is, beside its line.
    fn run_size(&self, segment: &Segment, font_size: Pixels) -> RunSize {
        let own = match segment.style.look.size {
            Some(size) => self.document_size(size) / font_size,
            None => 1.,
        };
        let (scale, shift) = match (segment.treatment, segment.style.script) {
            (Treatment::Tag, _) => (TAG_SCALE * (self.font_size / font_size), 0.),
            (_, Script::Super) => (0.7 * own, -0.33 * own),
            (_, Script::Sub) => (0.7 * own, 0.2 * own),
            _ => (own, 0.),
        };
        RunSize {
            scale,
            shift,
            gap: None,
        }
    }

    /// The parts of a segment that take their own room: tabs, small capitals and pictures.
    fn pieces(
        &self,
        block: &Block,
        segment: &Segment,
        display: Range<usize>,
    ) -> Vec<(usize, RunSize)> {
        let gap = |gap| RunSize {
            gap: Some(gap),
            ..RunSize::default()
        };
        if segment.treatment == Treatment::Picture {
            let segment = std::slice::from_ref(segment);
            let width = self.pictures_in(block, segment).next();
            let width = width.map_or(px(0.), |(_, _, size)| size.width);
            return vec![(display.len(), gap(Gap::Picture(width)))];
        }
        let hangs = |at: usize| {
            at + 1 == block.hanging_end && block.stand.sides.is_some_and(|[_, _, first]| first < 0.)
        };
        let has_small = segment.style.look.small_caps;
        let mut pieces: Vec<(usize, RunSize)> = Vec::new();
        for (at, letter) in block.text[display.clone()].char_indices() {
            let size = match letter {
                '\t' => gap(Gap::Tab),
                ' ' if hangs(display.start + at) => gap(Gap::Number),
                _ if has_small && letter.is_lowercase() => RunSize {
                    scale: SMALL_CAPS,
                    ..RunSize::default()
                },
                _ => RunSize::default(),
            };
            match pieces.last_mut() {
                Some((length, last)) if *last == size && size.gap.is_none() => {
                    *length += letter.len_utf8();
                }
                _ => pieces.push((letter.len_utf8(), size)),
            }
        }
        pieces
    }

    /// Where the tabs of a row go.
    fn tabs(&self, block: &Block, range: Range<usize>, measure: Pixels) -> Tabs {
        if self.formatted.is_none() || !block.text[range.clone()].contains([' ', '\t']) {
            return Tabs {
                stops: Vec::new(),
                every: px(48.),
                origin: px(0.),
                measure,
            };
        }
        let length = |points: f32| self.page_length(|_| points);
        let first = block
            .stand
            .sides
            .map_or(px(0.), |[_, _, first]| length(first));
        let mut stops: Vec<_> = block
            .stand
            .tabs
            .iter()
            .map(|stop: &TabStop| (length(stop.at.points()), stop.alignment, stop.fill))
            .collect();
        if first < px(0.) {
            // Where its text starts is a stop too.
            stops.push((px(0.), TabAlignment::Left, None));
            stops.sort_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
        }
        Tabs {
            stops,
            every: length(folio_format::TAB_STOP),
            origin: if range.start == 0 { first } else { px(0.) },
            measure,
        }
    }

    fn style_redline(&self, run: &mut TextRun, segment: &Segment, redline: Redline) {
        let color = review_color(self.dark);
        match redline {
            Redline::Insert => {
                if segment.source.is_empty()
                    && !matches!(
                        segment.treatment,
                        Treatment::Tag | Treatment::ReferenceError
                    )
                {
                    run.color = color;
                }
                run.underline = Some(UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.),
                    ..Default::default()
                });
            }
            Redline::Delete => {
                run.color = rgb(if self.dark { 0xf3a5a9 } else { 0xa82d3b }).into();
                run.strikethrough = Some(StrikethroughStyle {
                    color: Some(run.color),
                    thickness: px(1.),
                });
            }
            Redline::Format => {}
            Redline::Renumber => {
                run.color = rgb(if self.dark { 0xa2a9b5 } else { 0x697786 }).into();
            }
        }
    }

    fn shape_formatted(
        &self,
        block: &Block,
        range: Range<usize>,
        size: Pixels,
        window: &Window,
    ) -> RowText {
        prepare_fonts(block, window);
        let (runs, scripts) = self.projected_runs(block, range.clone(), false, size);
        let rtl = is_right_to_left(&block.text);
        let (text, runs, lead) = directed(shown_text(block, range.clone()), runs, rtl);
        if scripts.is_empty() {
            RowText::uniform(text, size, &runs, lead, rtl, window)
        } else {
            let (_, column) = self.room(block);
            let right = block.stand.sides.map_or(px(0.), |[left, right, _]| {
                self.page_length(|_| left.max(0.) + right)
            });
            let tabs = self.tabs(block, range.clone(), (column - right).max(px(1.)));
            let mut line = ScriptLine::shape(text, size, runs, &scripts, &tabs, rtl, window);
            let pictures = self.pictures_in(block, block.segments_at(range));
            let tallest = pictures
                .map(|(_, _, size)| size.height)
                .fold(px(0.), Pixels::max);
            if tallest > px(0.) {
                // The words stand on the line that the picture stands on.
                let height = self.row_height * (size / self.font_size);
                line.drop = (tallest + height * PICTURE_FOOT - height).max(px(0.)) / 2.;
            }
            RowText {
                line: RowLine::Script(Rc::new(line)),
                lead,
                rtl,
            }
        }
    }

    fn row_at(&self, buffer: &Buffer, caret: Caret, window: &Window) -> Row {
        let line = if let Some(view) = &self.formatted {
            let projection = view.projection.borrow();
            let root = projection.root_at(caret.offset);
            drop(projection);
            let lines = self.formatted_lines(root, buffer, window);
            let part = lines
                .partition_point(|line| {
                    line.formatted.as_ref().unwrap().block.source.end <= caret.offset
                })
                .min(lines.len() - 1);
            lines[part].clone()
        } else {
            self.line(
                buffer,
                self.snapshot(buffer).offset_to_point(caret.offset).row,
                window,
            )
        };
        let relative = line.display_at(caret.offset);
        let index = line
            .rows
            .partition_point(|range| {
                range.start < relative
                    || (range.start == relative && caret.affinity == Affinity::After)
            })
            .saturating_sub(1);
        Row { line, index }
    }

    fn adjacent(&self, row: &Row, buffer: &Buffer, forward: bool, window: &Window) -> Option<Row> {
        let next = self.adjacent_source(row, buffer, forward, window)?;
        let Some(fold) = hidden_at(&self.folds, self.snapshot(buffer), next.line.start) else {
            return Some(next);
        };
        let offset = if forward {
            if fold.body.end == self.snapshot(buffer).len()
                && self.snapshot(buffer).max_point().column > 0
            {
                return None;
            }
            fold.body.end
        } else {
            fold.body.start - 1
        };
        Some(self.row_at(
            buffer,
            Caret {
                offset,
                affinity: Affinity::After,
            },
            window,
        ))
    }

    fn adjacent_source(
        &self,
        row: &Row,
        buffer: &Buffer,
        forward: bool,
        window: &Window,
    ) -> Option<Row> {
        if forward && !row.is_last() {
            return Some(Row {
                line: row.line.clone(),
                index: row.index + 1,
            });
        }
        if !forward && row.index > 0 {
            return Some(Row {
                line: row.line.clone(),
                index: row.index - 1,
            });
        }
        let line = if let Some(formatted) = &row.line.formatted {
            let view = self.formatted.as_ref().unwrap();
            let id = formatted.id;
            let count = self.formatted_lines(id.root, buffer, window).len();
            let root = view.projection.borrow().adjacent_root(id, count, forward)?;
            let mut lines = self.formatted_lines(root, buffer, window);
            let next = view
                .projection
                .borrow()
                .next_id(id, count, forward, lines.len());
            lines.swap_remove(next.part)
        } else {
            let number = if forward {
                (row.line.number < self.snapshot(buffer).max_point().row)
                    .then_some(row.line.number + 1)?
            } else {
                row.line.number.checked_sub(1)?
            };
            self.line(buffer, number, window)
        };
        Some(Row {
            index: if forward { 0 } else { line.rows.len() - 1 },
            line,
        })
    }

    /// Whether the line there is read from right to left.
    pub fn is_right_to_left(&self, buffer: &Buffer, caret: Caret, window: &Window) -> bool {
        let row = self.row_at(buffer, caret, window);
        let cell = row.line.grid.as_ref();
        match cell.and_then(|grid| grid.text_for_caret(caret)) {
            Some((_, _, line)) => line.shaped.rtl,
            None => row.line.projection().map_or_else(
                || is_right_to_left(&row.line.source),
                |block| is_right_to_left(&block.text),
            ),
        }
    }

    pub fn line_end(&self, buffer: &Buffer, caret: Caret, forward: bool, window: &Window) -> Caret {
        let row = self.row_at(buffer, caret, window);
        if let Some((_, _, line)) = row
            .line
            .grid
            .as_ref()
            .and_then(|grid| grid.text_for_caret(caret))
        {
            let range = line.source.range();
            return Caret {
                offset: if forward { range.end } else { range.start },
                affinity: if forward {
                    Affinity::Before
                } else {
                    Affinity::After
                },
            };
        }
        let range = row.range();
        Caret {
            offset: if forward { range.end } else { range.start },
            affinity: if forward && !row.is_last() {
                Affinity::Before
            } else {
                Affinity::After
            },
        }
    }

    pub fn vertical(
        &self,
        buffer: &Buffer,
        caret: Caret,
        goal: Option<Pixels>,
        forward: bool,
        window: &Window,
    ) -> (Caret, Pixels) {
        let row = self.row_at(buffer, caret, window);
        if let Some(grid) = &row.line.grid
            && let Some((column, wrap, line)) = grid.text_for_caret(caret)
        {
            let x = goal.unwrap_or_else(|| line.x(caret));
            if let Some(next) = grid.move_wrap(column, wrap, forward, x, caret) {
                return (next, x);
            }
            let mut adjacent = self.adjacent_source(&row, buffer, forward, window);
            while let Some(next) = adjacent {
                if let Some(next_grid) = &next.line.grid {
                    let target = if next_grid.table == grid.table {
                        let Some(target) = next_grid.column_edge(grid, column, forward, x) else {
                            adjacent = self.adjacent_source(&next, buffer, forward, window);
                            continue;
                        };
                        target
                    } else {
                        next_grid
                            .text_at(x, if forward { px(0.) } else { next_grid.height() })
                            .hit(x)
                    };
                    return (target, x);
                }
                return (next.shape(self, buffer, window).hit(x), x);
            }
            return (caret, x);
        }
        let mut adjacent = self.adjacent_source(&row, buffer, forward, window);
        while let Some(next) = &adjacent
            && next.range().is_empty()
            && next
                .line
                .projection()
                .is_some_and(|block| block.is_inlay(next.display()))
            && !next.is_document_line()
        {
            adjacent = self.adjacent_source(next, buffer, forward, window);
        }
        let boundary = if forward {
            Caret {
                offset: self.snapshot(buffer).len(),
                affinity: Affinity::After,
            }
        } else {
            Caret {
                offset: 0,
                affinity: Affinity::After,
            }
        };
        let x = goal.unwrap_or_else(|| row.shape(self, buffer, window).x(caret));
        while let Some(row) = adjacent {
            let target = if let Some(grid) = &row.line.grid {
                grid.text_at(x, if forward { px(0.) } else { grid.height() })
                    .hit(x)
            } else {
                row.clone().shape(self, buffer, window).hit(x)
            };
            // A row inside a value has no place for the caret of its own.
            if target.offset != caret.offset || target.affinity != caret.affinity {
                return (target, x);
            }
            adjacent = self.adjacent_source(&row, buffer, forward, window);
        }
        (boundary, x)
    }

    fn top_row(&self, buffer: &Buffer, scroll: Scroll, window: &Window) -> Row {
        let offset = scroll.anchor.to_offset(buffer);
        let offset = self.preedit.as_ref().map_or(offset, |view| {
            scroll.preedit_byte.map_or_else(
                || view.to_view(offset, false),
                |byte| {
                    view.snapshot.clip_offset(
                        view.inserted.start + byte.min(view.inserted.len()),
                        crate::buffer::Bias::Left,
                    )
                },
            )
        });
        let offset =
            hidden_at(&self.folds, self.snapshot(buffer), offset).map_or(offset, |fold| fold.start);
        let mut row = self.row_at(
            buffer,
            Caret {
                offset,
                affinity: Affinity::After,
            },
            window,
        );
        row.index = row
            .index
            .saturating_add_signed(scroll.row_delta)
            .min(row.line.rows.len() - 1);
        row
    }

    pub fn shift(&self, buffer: &Buffer, scroll: Scroll, delta: Pixels, window: &Window) -> Scroll {
        if delta == px(0.) {
            return scroll;
        }
        let mut row = self.top_row(buffer, scroll, window);
        let mut inset = scroll.inset + delta;
        while inset < px(0.) {
            let Some(previous) = self.adjacent(&row, buffer, false, window) else {
                inset = px(0.);
                break;
            };
            inset += previous.height(self) + previous.top_margin(self);
            row = previous;
        }
        loop {
            let height = row.height(self) + row.top_margin(self);
            if inset < height {
                break;
            }
            let Some(next) = self.adjacent(&row, buffer, true, window) else {
                inset = inset.min(height + self.page_margin());
                break;
            };
            inset -= height;
            row = next;
        }
        self.scroll_at_row(buffer, &row, inset, window)
    }

    /// How far down its row, which `scroll` names, the text at `offset` is.
    /// How high the row at the top is, with what is above it.
    pub fn row_height_at(&self, buffer: &Buffer, scroll: Scroll, window: &Window) -> Pixels {
        let row = self.top_row(buffer, scroll, window);
        row.top_margin(self) + row.height(self)
    }

    pub fn place_in_row(
        &self,
        buffer: &Buffer,
        scroll: Scroll,
        offset: usize,
        window: &Window,
    ) -> Pixels {
        let row = self.top_row(buffer, scroll, window);
        let range = row.range();
        let end = self
            .adjacent(&row, buffer, true, window)
            .map_or(range.end, |next| next.range().start);
        let length = end.saturating_sub(range.start).max(1);
        let within = offset.saturating_sub(range.start) as f32 / length as f32;
        (row.top_margin(self) + row.height(self)) * within.min(1.)
    }

    fn scroll_at_row(&self, buffer: &Buffer, row: &Row, inset: Pixels, window: &Window) -> Scroll {
        // A first row anchors at its block's start: a collapsed row such as the
        // metadata summary displays nothing that maps inside its source range.
        let start = if row.index == 0 {
            row.coverage().start
        } else {
            row.range().start
        };
        let mut scroll = Scroll::at(buffer, self.source_offset(start), inset);
        // Wrapped inlays can put several visual rows at the same source byte.
        if let Some(view) = &self.preedit
            && (view.inserted.start..=view.inserted.end).contains(&start)
        {
            scroll.preedit_byte = Some(start - view.inserted.start);
        }
        if !self.review.is_empty() {
            let base = self.top_row(buffer, scroll, window);
            scroll.row_delta = row.index as isize - base.index as isize;
        }
        scroll
    }

    pub fn viewport(&self, buffer: &Buffer, scroll: Scroll, window: &Window) -> Viewport {
        self.viewport_with_overscan(buffer, scroll, px(0.), window)
    }

    pub fn viewport_with_overscan(
        &self,
        buffer: &Buffer,
        scroll: Scroll,
        overscan: Pixels,
        window: &Window,
    ) -> Viewport {
        let mut current = self.top_row(buffer, scroll, window);
        let mut top = self.bounds.top() + current.top_margin(self) - scroll.inset;
        while overscan > px(0.) && top > self.bounds.top() - overscan {
            let Some(previous) = self.adjacent(&current, buffer, false, window) else {
                break;
            };
            top -= previous.height(self);
            current = previous;
        }
        let mut rows = Vec::new();
        loop {
            let next_top = top + current.height(self);
            let next = if next_top < self.bounds.bottom() + overscan {
                self.adjacent(&current, buffer, true, window)
            } else {
                None
            };
            let mut visual = current.shape(self, buffer, window);
            visual.top = top;
            rows.push(visual);
            top = next_top;
            let Some(next) = next else { break };
            current = next;
        }
        Viewport {
            layout: self.clone(),
            rows,
            bottom: top + self.page_margin(),
        }
    }

    pub fn reveal_grid(&self, buffer: &Buffer, caret: Caret, window: &Window) -> bool {
        let Some(view) = &self.formatted else {
            return false;
        };
        let row = self
            .row_at(buffer, caret, window)
            .shape(self, buffer, window);
        let Some((table, delta, limit)) = row.grid_reveal(caret) else {
            return false;
        };
        if view.grid_state.borrow_mut().scroll(table, delta, limit) {
            view.lines.borrow_mut().clear();
            true
        } else {
            false
        }
    }

    pub fn drag_rows(
        &self,
        buffer: &Buffer,
        unit: &Range<usize>,
        window: &Window,
    ) -> (Vec<VisualRow>, usize, Pixels) {
        let mut current = Some(self.row_at(
            buffer,
            Caret {
                offset: unit.start,
                affinity: Affinity::After,
            },
            window,
        ));
        let mut first = Vec::new();
        let mut count = 0;
        let mut height = px(0.);
        while let Some(row) = current.filter(|row| unit.contains(&row.line.start)) {
            current = self.adjacent(&row, buffer, true, window);
            height += row.height(self);
            count += 1;
            if first.len() < 4 {
                first.push(row.shape(self, buffer, window));
            }
        }
        (first, count, height)
    }

    pub fn shape_number(
        &self,
        label: String,
        active: bool,
        dark: bool,
        window: &Window,
    ) -> ShapedLine {
        let color = match (dark, active) {
            // Neutral greys, like the interface's secondary text.
            (false, true) => 0x242424,
            (false, false) => 0x767676,
            (true, true) => 0xeeeeee,
            (true, false) => 0xadadad,
        };
        let run = TextRun {
            len: label.len(),
            font: Self::gutter_font(&self.appearance.gutter_font),
            color: rgb(color).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(label.into(), self.appearance.gutter_size, &[run], None)
    }

    fn runs(&self, styles: &[(Range<usize>, SourceStyle)], range: Range<usize>) -> Vec<TextRun> {
        let mut runs = Vec::new();
        self.source_runs(styles, range, &mut runs);
        runs
    }

    fn source_runs(
        &self,
        styles: &[(Range<usize>, SourceStyle)],
        range: Range<usize>,
        runs: &mut Vec<TextRun>,
    ) {
        let mut offset = range.start;
        let first = styles.partition_point(|(style, _)| style.end <= range.start);
        for (span, style) in &styles[first..] {
            if span.start >= range.end {
                break;
            }
            if offset < span.start {
                runs.push(self.run(span.start - offset, SourceStyle::default()));
                offset = span.start;
            }
            let end = span.end.min(range.end);
            runs.push(self.run(end - offset, *style));
            offset = end;
        }
        if offset < range.end {
            runs.push(self.run(range.end - offset, SourceStyle::default()));
        }
    }

    fn run(&self, len: usize, style: SourceStyle) -> TextRun {
        text_run(&self.font, self.color, len, style)
    }

    pub fn backgrounds(&self, range: Range<usize>) -> Vec<(Range<usize>, Hsla)> {
        let styles = self.styles.borrow();
        let first = styles.partition_point(|(style, _)| style.end <= range.start);
        styles[first..]
            .iter()
            .take_while(|(span, _)| span.start < range.end)
            .filter_map(|(span, style)| Some((span.clone(), style.background?)))
            .collect()
    }
}

const TAG_SCALE: f32 = 0.75;
const SMALL_CAPS: f32 = 0.8;
/// How far a level of a list stands from the one above, beside the size of the text.
const INDENT: f32 = 1.5;
/// The room around what a header, a footer or a text box holds.
const HELD_PAD: f32 = 0.8;
/// The room beside the text in the box of a line, in points.
const FRAME_PAD: f32 = 4.;
/// The part of a row below the picture that stands in it.
const PICTURE_FOOT: f32 = 0.28;

/// The fonts of the computer, once a document asks for one by its name.
static FONT_NAMES: std::sync::OnceLock<std::collections::HashSet<String>> =
    std::sync::OnceLock::new();

fn prepare_fonts(block: &Block, window: &Window) {
    let fonts = block.segments.iter();
    fonts
        .filter_map(|part| part.style.look.font)
        .for_each(|font| prepare_font(font, window));
}

/// Has [`font_family`] know whether the computer has a font.
pub fn prepare_font(font: PageFont, window: &Window) {
    if matches!(font, PageFont::Named(_)) {
        FONT_NAMES.get_or_init(|| window.text_system().all_font_names().into_iter().collect());
    }
}

/// The font of the computer with that name, or the one of ours that looks most like it.
pub fn font_family(font: PageFont) -> &'static str {
    match font {
        PageFont::Named(name) if FONT_NAMES.get().is_some_and(|names| names.contains(name)) => name,
        font => font.family(),
    }
}

/// The text to shape, where each letter takes as many bytes as the one it stands for.
fn shown_text(block: &Block, range: Range<usize>) -> SharedString {
    let segments = block.segments_at(range.clone());
    let is_other =
        |part: &Segment| part.treatment == Treatment::Picture || part.style.look.small_caps;
    let text = &block.text[range.clone()];
    if !text.contains('\t') && !segments.iter().any(is_other) {
        return SharedString::new(text);
    }
    let mut shown = String::with_capacity(text.len());
    for segment in segments {
        let display = segment.display.start.max(range.start)..segment.display.end.min(range.end);
        let text = &block.text[display];
        if segment.treatment == Treatment::Picture {
            // Lines can break beside it, as beside a dash.
            shown.push_str(&text.replace(PICTURE, "\u{2014}"));
            continue;
        }
        shown.extend(text.chars().map(|letter| match letter {
            '\t' => ' ',
            _ if segment.style.look.small_caps => {
                let mut capital = letter.to_uppercase();
                let first = capital.next().unwrap_or(letter);
                let fits = capital.next().is_none() && first.len_utf8() == letter.len_utf8();
                if fits { first } else { letter }
            }
            _ => letter,
        }));
    }
    shown.into()
}

fn formatted_style(segment: &Segment, bold: bool, dark: bool) -> SourceStyle {
    let shade = |light, night| Some(rgb(if dark { night } else { light }).into());
    let style = segment.style;
    SourceStyle {
        color: match segment.treatment {
            Treatment::Markup => shade(0x697786, 0xa2a9b5),
            Treatment::Tag => shade(0x5d6875, 0xa2a9b5),
            Treatment::ReferenceError => shade(0x9d3542, 0xf3a5a9),
            Treatment::Number if style.look.color.is_none() => shade(0x254872, 0xc5e0ff),
            _ if style.look.color.is_some() => style.look.color.and_then(|color| ink(color, dark)),
            Treatment::Field if segment.atomic => None,
            _ if style.link => Some(link_ink(dark)),
            _ => None,
        },
        bold: (style.bold || bold) && segment.treatment != Treatment::Tag,
        italic: style.italic,
        underline: style.underline || style.link,
        strike: style.strike,
        monospace: style.code,
        font: style
            .look
            .font
            .filter(|_| segment.treatment != Treatment::Tag),
        ..Default::default()
    }
}

/// The colour of what leads somewhere.
pub fn link_ink(dark: bool) -> Hsla {
    rgb(if dark { 0x9cccff } else { 0x2257a0 }).into()
}

/// A colour of the document, light enough to read on a dark page. Black is the
/// colour of the text.
pub fn ink(color: TextColor, dark: bool) -> Option<Hsla> {
    let [red, green, blue] = color.rgb().map(u32::from);
    let mut ink: Hsla = rgb(red << 16 | green << 8 | blue).into();
    if dark {
        ink.l = ink.l.max(0.7);
    }
    (color != TextColor::Black).then_some(ink)
}

/// A colour behind text of the document, which stays behind light text on a dark page.
pub(crate) fn behind(color: TextColor, dark: bool) -> Hsla {
    let [red, green, blue] = color.rgb().map(u32::from);
    let mut fill: Hsla = rgb(red << 16 | green << 8 | blue).into();
    if dark {
        fill.l = fill.l.min(1. - fill.l).max(0.16);
    }
    fill
}

fn formatted_background(segment: &Segment, dark: bool) -> Option<Hsla> {
    let shade = |light, night| Some(rgb(if dark { night } else { light }).into());
    match segment.treatment {
        _ if let Some(fill) = segment.style.look.fill
            && !matches!(segment.treatment, Treatment::Tag | Treatment::Picture) =>
        {
            Some(behind(fill, dark))
        }
        Treatment::Field if segment.atomic => None,
        Treatment::Field | Treatment::Number => shade(0xe2edf9, 0x30455e),
        Treatment::UnfilledField | Treatment::UnfilledFormula => {
            Some(unfilled_field_background(dark))
        }
        Treatment::FormulaError => shade(0xffdbd9, 0x602d2f),
        Treatment::Tag => shade(0xeef0f3, 0x34373c),
        Treatment::ReferenceError => shade(0xf8e5e6, 0x462e32),
        _ if segment.style.highlight => shade(0xffedac, 0x53451b),
        _ if segment.style.code => shade(0xeceff3, 0x34363a),
        _ => None,
    }
}

/// Has the checkboxes of a document alike. Windows would take ☑ from its font
/// of coloured signs, where it is wider than ☐.
const CHECKBOX_FONT: &str = "Segoe UI Symbol";

fn is_checkbox(letter: char) -> bool {
    cfg!(target_os = "windows") && ticked(letter).is_some()
}

/// The text in parts, which are checkboxes or have none.
fn checkbox_parts(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let first = is_checkbox(rest.chars().next()?);
        let end = rest.find(|letter| is_checkbox(letter) != first);
        let (part, after) = rest.split_at(end.unwrap_or(rest.len()));
        rest = after;
        Some(part)
    })
}

fn text_run(base: &Font, color: Hsla, len: usize, style: SourceStyle) -> TextRun {
    let mut font = base.clone();
    if style.bold {
        font.weight = FontWeight::BOLD;
    }
    if style.italic {
        font.style = FontStyle::Italic;
    }
    if let Some(own) = style.font {
        font.family = font_family(own).into();
    }
    if style.monospace {
        font.family = "IBM Plex Mono".into();
    }
    TextRun {
        len,
        font,
        color: style.color.unwrap_or(color),
        background_color: None,
        underline: style.underline.then(|| UnderlineStyle {
            thickness: px(1.),
            ..Default::default()
        }),
        strikethrough: style.strike.then(|| StrikethroughStyle {
            thickness: px(1.),
            ..Default::default()
        }),
    }
}

impl ReviewPreview {
    pub fn into_text(self, font: &Font, color: Hsla, dark: bool) -> Option<StyledText> {
        let block = &self.0;
        let text = block.text.trim();
        if text.is_empty() {
            return None;
        }
        let start = block.text.len() - block.text.trim_start().len();
        let end = start + text.len();
        let runs = block
            .segments_at(start..end)
            .iter()
            .map(|segment| {
                let len = segment.display.end.min(end) - segment.display.start.max(start);
                let mut run = text_run(font, color, len, formatted_style(segment, false, dark));
                run.background_color = formatted_background(segment, dark);
                run
            })
            .collect();
        Some(StyledText::new(text.to_owned()).with_runs(runs))
    }
}

struct DisplayLine {
    number: u32,
    start: usize,
    source: String,
    rows: Vec<Range<usize>>,
    source_projection: Option<Block>,
    formatted: Option<FormattedLine>,
    grid: Option<table::Grid>,
}

impl DisplayLine {
    fn occurrence_text(&self) -> VisibleText<'_> {
        let block = self.projection();
        let text = block.map_or(self.source.as_str(), |block| block.text.as_str());
        let hidden = block.into_iter().flat_map(|block| {
            block
                .segments
                .iter()
                .filter(|segment| segment.treatment == Treatment::Markup || segment.is_inlay())
                .map(|segment| segment.display.clone())
        });
        VisibleText::new(text, hidden)
    }

    fn projection(&self) -> Option<&Block> {
        self.formatted
            .as_ref()
            .map(|line| &line.block)
            .or(self.source_projection.as_ref())
    }

    fn source_at(&self, display: usize) -> usize {
        self.projection()
            .map_or_else(|| self.start + display, |block| block.source_at(display))
    }

    fn end(&self) -> usize {
        self.projection()
            .map_or(self.start + self.source.len(), |block| block.source.end)
    }

    fn display_at(&self, source: usize) -> usize {
        self.projection().map_or_else(
            || source.saturating_sub(self.start),
            |block| block.display_at(source),
        )
    }

    fn source_span(&self, display: Range<usize>) -> Range<usize> {
        self.projection().map_or_else(
            || self.start + display.start..self.start + display.end,
            |block| block.source_span(display.clone()),
        )
    }
}

struct FormattedLine {
    id: BlockId,
    block: Block,
    indent: Pixels,
    /// How much further its first row starts, and how much further the others.
    first: Pixels,
    hanging: Pixels,
    width: Pixels,
    font_size: Pixels,
    /// Of each row.
    heights: Vec<Pixels>,
    before: Pixels,
    after: Pixels,
    /// Whether an edge of the box around it is in the middle of it.
    is_edge: bool,
    label: Option<SharedString>,
    /// Generated lines below the row.
    contents: Rc<[ContentsLine]>,
    image: Option<(Arc<RenderImage>, Pixels, Size<Pixels>)>,
    /// What the repeat that ends here makes, above the row.
    results: Option<ResultRows>,
    /// Whether the results of the repeat that starts here show, if it has some.
    shows_results: Option<bool>,
}

impl FormattedLine {
    fn rows_above(&self, row: usize) -> Pixels {
        self.heights[..row]
            .iter()
            .fold(px(0.), |sum, &height| sum + height)
    }
}

#[derive(Clone)]
struct Row {
    line: Rc<DisplayLine>,
    index: usize,
}

impl Row {
    fn top_margin(&self, layout: &Layout) -> Pixels {
        let first = self.index == 0
            && self
                .line
                .formatted
                .as_ref()
                .map_or(self.line.number == 0, |line| {
                    line.id.root == 0 && line.id.part == 0
                });
        if first { layout.page_margin() } else { px(0.) }
    }

    fn is_last(&self) -> bool {
        self.index + 1 == self.line.rows.len()
    }

    fn display(&self) -> Range<usize> {
        self.line.rows[self.index].clone()
    }

    /// Whether the document has no such line, because Review shows it as deleted
    /// or an assistant suggests it.
    fn only_in_review(&self) -> bool {
        self.line.projection().is_some_and(|block| {
            let range = self.display();
            // With its line break, so that an empty line counts as well.
            let segments = block.segments_at(range.start..range.end + 1);
            !segments.is_empty() && segments.iter().all(Segment::is_review_inlay)
        })
    }

    /// Whether this row stands for a line of the document. An empty line has no
    /// row of its own next to text that only Review has, so its last row does.
    fn is_document_line(&self) -> bool {
        !self.only_in_review()
            || self.is_last()
                && (0..self.index).all(|index| {
                    let row = Row {
                        line: self.line.clone(),
                        index,
                    };
                    row.only_in_review()
                })
    }

    fn range(&self) -> Range<usize> {
        let range = self.display();
        self.line.source_at(range.start)..self.line.source_at(range.end)
    }

    fn coverage(&self) -> Range<usize> {
        if let Some(line) = &self.line.formatted {
            let range = self.range();
            let start = if self.index == 0 {
                line.block.source.start
            } else {
                range.start
            };
            let end = if self.is_last() {
                line.block.source.end
            } else {
                range.end
            };
            start..end
        } else {
            self.range()
        }
    }

    fn height(&self, layout: &Layout) -> Pixels {
        self.line
            .formatted
            .as_ref()
            .map_or(layout.row_height, |line| {
                line.heights[self.index]
                    + if self.index == 0 { line.before } else { px(0.) }
                    + if self.is_last() { line.after } else { px(0.) }
            })
    }

    fn shape(self, layout: &Layout, buffer: &Buffer, window: &Window) -> VisualRow {
        let display = self.display();
        let mut left = layout.text_left;
        let mut height = layout.row_height;
        let mut inset = px(0.);
        let numbered = self.is_document_line();
        let first = || {
            let mut above = (0..self.index).map(|index| Row {
                line: self.line.clone(),
                index,
            });
            above.all(|row| row.only_in_review())
        };
        let mut number = (numbered && first()).then_some(self.line.number);
        let shaped = if let Some(line) = &self.line.formatted {
            // The cells of a table row have their own text.
            let text = if self.line.grid.is_some() {
                0..0
            } else {
                display.clone()
            };
            let shaped = layout.shape_formatted(&line.block, text, line.font_size, window);
            let begins_proposed_line = display.start.checked_sub(1).is_some_and(|before| {
                line.block.text.as_bytes()[before] == b'\n'
                    && line
                        .block
                        .segments_at(before..display.start)
                        .iter()
                        .any(Segment::is_review_inlay)
            });
            let hanging = if self.index == 0 {
                line.first
            } else if begins_proposed_line {
                px(0.)
            } else {
                line.hanging
            };
            let slack = (line.width - hanging - shaped.width()).max(px(0.));
            left += line.indent
                + if shaped.rtl { px(0.) } else { hanging }
                + match line.block.alignment {
                    Some(BlockAlignment::Center) => slack / 2.,
                    Some(BlockAlignment::Right) => slack,
                    None | Some(BlockAlignment::Justify) if shaped.rtl && !line.block.is_left => {
                        slack
                    }
                    None | Some(BlockAlignment::Justify) => px(0.),
                };
            height = self
                .line
                .grid
                .as_ref()
                .map_or(line.heights[self.index], |grid| {
                    grid.lines().next().unwrap().height
                });
            if self.index == 0 {
                inset = line.before;
            }
            let start = if self.index == 0 {
                line.block.source.start
            } else {
                line.block.source_at(display.start)
            };
            let end = line.block.source_span(display.clone()).end.max(start);
            let buffer = layout.snapshot(buffer);
            let point = buffer.offset_to_point(start);
            let row = point.row + u32::from(point.column > 0);
            number = (numbered
                && row <= buffer.max_point().row
                && (point.column == 0
                    || buffer.point_to_offset(crate::buffer::Point::new(row, 0)) < end))
                .then_some(row);
            shaped
        } else if let Some(block) = &self.line.source_projection {
            let (runs, _) = layout.projected_runs(block, display.clone(), true, layout.font_size);
            let rtl = is_right_to_left(&block.text);
            let text = SharedString::new(&block.text[display]);
            let (text, runs, lead) = directed(text, runs, rtl);
            RowText::uniform(text, layout.font_size, &runs, lead, rtl, window)
        } else {
            let runs = layout.runs(&layout.styles.borrow(), self.range());
            let rtl = is_right_to_left(&self.line.source);
            let text = SharedString::new(&self.line.source[display]);
            let (text, runs, lead) = directed(text, runs, rtl);
            RowText::uniform(text, layout.font_size, &runs, lead, rtl, window)
        };
        let cells = shaped.cells();
        let total_height = self.height(layout);
        VisualRow {
            source: self,
            shaped,
            cells,
            number,
            left,
            height,
            inset,
            total_height,
            top: px(0.),
        }
    }
}

/// A grapheme's source range and visual interval. Runs are painted in GPUI's
/// visual order while caret movement and line breaks stay in source order.
#[derive(Clone)]
struct Cell {
    range: Range<usize>,
    leading: Pixels,
    trailing: Pixels,
}

#[derive(Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "Keep GPUI's inline decorations in place on ordinary rows"
)]
enum RowLine {
    Uniform(ShapedLine),
    Script(Rc<ScriptLine>),
}

#[derive(Clone)]
pub(crate) struct RowText {
    line: RowLine,
    /// The length of the mark before its text that gives it the direction of its line.
    lead: usize,
    /// Whether its line is read from right to left.
    rtl: bool,
}

/// The text of a row with the direction of its whole line, which a row that starts with a word of
/// the other direction does not have by itself.
fn directed(
    text: SharedString,
    mut runs: Vec<TextRun>,
    rtl: bool,
) -> (SharedString, Vec<TextRun>, usize) {
    let Some(first) = runs
        .first_mut()
        .filter(|_| is_right_to_left(&text) != rtl && !text.is_empty())
    else {
        return (text, runs, 0);
    };
    let mark = if rtl { "\u{200f}" } else { "\u{200e}" };
    first.len += mark.len();
    (format!("{mark}{text}").into(), runs, mark.len())
}

/// How far a line reaches to the left of its start. macOS puts the last space of a line that is read
/// from right to left there, and counts it in the width.
fn room_before(line: &LineLayout) -> Pixels {
    let first = line.runs.iter().find_map(|run| run.glyphs.first());
    first.map_or(px(0.), |glyph| (-glyph.position.x).max(px(0.)))
}

/// Whether some of it is read from right to left.
fn has_right_to_left(text: &str) -> bool {
    !text.is_ascii() && BidiInfo::new(text, None).has_rtl()
}

impl RowText {
    fn uniform(
        text: SharedString,
        size: Pixels,
        runs: &[TextRun],
        lead: usize,
        rtl: bool,
        window: &Window,
    ) -> Self {
        Self {
            line: RowLine::Uniform(window.text_system().shape_line(text, size, runs, None)),
            lead,
            rtl,
        }
    }

    pub fn width(&self) -> Pixels {
        match &self.line {
            RowLine::Uniform(line) => line.width,
            RowLine::Script(line) => line.width,
        }
    }

    pub fn text(&self) -> &str {
        match &self.line {
            RowLine::Uniform(line) => &line.text[self.lead..],
            RowLine::Script(line) => &line.text[self.lead..],
        }
    }

    fn cells(&self) -> Vec<Cell> {
        // The mark before the text is no part of it.
        let own = |(index, x): (usize, Pixels)| Some((index.checked_sub(self.lead)?, x));
        let (text, width) = (self.text(), self.width());
        match &self.line {
            RowLine::Uniform(line) => {
                let glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter());
                let before = room_before(line);
                let glyphs = glyphs.map(|glyph| (glyph.index, before + glyph.position.x));
                cells(text, width, glyphs.filter_map(own), self.rtl)
            }
            RowLine::Script(line) => cells(text, width, line.glyphs().filter_map(own), self.rtl),
        }
    }

    pub fn paint(&self, origin: Point<Pixels>, height: Pixels, window: &mut Window, cx: &mut App) {
        match &self.line {
            RowLine::Uniform(line) => line
                .paint(
                    origin + point(room_before(line), px(0.)),
                    height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .expect("paint editor text"),
            RowLine::Script(line) => line.paint(origin, height, window, cx),
        }
    }
}

fn cells(
    source: &str,
    width: Pixels,
    glyphs: impl Iterator<Item = (usize, Pixels)>,
    rtl: bool,
) -> Vec<Cell> {
    let mut breaks: Vec<_> = source
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .collect();
    breaks.push(source.len());
    let mut visual = Vec::<(usize, Pixels, Pixels)>::new();
    for (index, x) in glyphs {
        let cluster = breaks
            .partition_point(|&offset| offset <= index)
            .saturating_sub(1);
        if visual
            .last()
            .is_none_or(|(previous, _, _)| *previous != cluster)
        {
            if let Some((_, _, right)) = visual.last_mut() {
                *right = x;
            }
            visual.push((cluster, x, width));
        }
    }
    visual.sort_unstable_by_key(|&(cluster, _, _)| cluster);
    visual.dedup_by_key(|(cluster, _, _)| *cluster);
    let level = if rtl { Level::rtl() } else { Level::ltr() };
    let bidi = (rtl || !source.is_ascii()).then(|| BidiInfo::new(source, Some(level)));
    let mut cells = Vec::with_capacity(breaks.len() - 1);
    let mut clusters = visual.iter().peekable();
    let mut edge = px(0.);
    for index in 0..breaks.len() - 1 {
        if let Some(&(cluster, left, right)) = clusters.peek().copied()
            && cluster == index
        {
            clusters.next();
            let next = clusters
                .peek()
                .map_or(breaks.len() - 1, |&&(next, _, _)| next);
            let rtl = bidi
                .as_ref()
                .is_some_and(|bidi| bidi.levels[breaks[index]].is_rtl());
            let (leading, trailing) = if rtl { (right, left) } else { (left, right) };
            for i in index..next {
                // A ligature can span independently editable graphemes.
                let at = |i| {
                    leading + (trailing - leading) * ((i - index) as f32 / (next - index) as f32)
                };
                cells.push(Cell {
                    range: breaks[i]..breaks[i + 1],
                    leading: at(i),
                    trailing: at(i + 1),
                });
            }
            edge = trailing;
        } else if cells.len() == index {
            cells.push(Cell {
                range: breaks[index]..breaks[index + 1],
                leading: edge,
                trailing: edge,
            });
        }
    }
    cells
}

#[derive(Clone)]
pub(crate) struct VisualRow {
    source: Row,
    pub shaped: RowText,
    cells: Vec<Cell>,
    number: Option<u32>,
    pub left: Pixels,
    pub height: Pixels,
    inset: Pixels,
    total_height: Pixels,
    top: Pixels,
}

impl VisualRow {
    /// Where its text starts, and which part of the way down it a height is.
    pub fn place_at(&self, y: Pixels) -> (usize, f32) {
        let within = (y - self.top) / self.total_height.max(px(1.));
        (self.range().start, within.clamp(0., 1.))
    }

    /// What it shows, and the words that Folio puts there.
    #[cfg(test)]
    pub fn shown(&self) -> Option<(&str, Option<&str>)> {
        let line = self.source.line.formatted.as_ref()?;
        Some((&line.block.text, line.label.as_deref()))
    }

    pub fn table_kind(&self) -> Option<Kind> {
        self.source.line.grid.as_ref()?;
        Some(self.source.line.formatted.as_ref()?.block.kind)
    }

    pub fn first_table_row(&self) -> Option<bool> {
        self.source.line.grid.as_ref().map(|grid| grid.first)
    }

    pub fn horizontal_grid(&self, x: Pixels) -> Option<(usize, Pixels)> {
        let grid = self.source.line.grid.as_ref()?;
        (x >= grid.view_left && x < grid.view_left + grid.view_width)
            .then_some((grid.table, (grid.full_width - grid.view_width).max(px(0.))))
    }

    pub fn grid_reveal(&self, caret: Caret) -> Option<(usize, Pixels, Pixels)> {
        let grid = self.source.line.grid.as_ref()?;
        let (_, _, row) = grid.text_for_caret(caret)?;
        let x = row.x(caret);
        let left = grid.view_left + table::GRID_RULE;
        let right = grid.view_left + grid.view_width - table::GRID_RULE * 2.;
        let delta = if x < left {
            x - left
        } else if x > right {
            x - right
        } else {
            px(0.)
        };
        Some((
            grid.table,
            delta,
            (grid.full_width - grid.view_width).max(px(0.)),
        ))
    }

    pub fn paint_grid(
        &self,
        selected: bool,
        column: Option<crate::table::ColumnSelection>,
        active: Option<(usize, Option<usize>)>,
        palette: Palette,
        window: &mut Window,
    ) {
        if let Some(grid) = &self.source.line.grid {
            grid.paint(self.top, selected, column, active, palette, window);
        }
    }

    pub fn paint_text(&self, window: &mut Window, cx: &mut App) {
        if let Some(grid) = &self.source.line.grid {
            window.with_content_mask(
                Some(ContentMask {
                    bounds: grid.clip(self.top),
                }),
                |window| {
                    for row in grid.lines() {
                        row.shaped.paint(
                            point(row.left, self.top + row.text_y()),
                            row.height,
                            window,
                            cx,
                        );
                    }
                },
            );
        } else {
            self.shaped
                .paint(point(self.left, self.text_y()), self.height, window, cx);
        }
    }

    /// The room its text takes.
    pub fn content_size(&self) -> Size<Pixels> {
        let grid = self.source.line.grid.as_ref();
        grid.map_or_else(
            || size(self.shaped.width(), self.height),
            |grid| size(grid.width(), grid.height()),
        )
    }

    /// Paint its text somewhere else.
    pub fn paint_text_at(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let Some(grid) = &self.source.line.grid else {
            self.shaped.paint(origin, self.height, window, cx);
            return;
        };
        for row in grid.lines() {
            let at = origin + point(row.left - grid.left(), row.text_y());
            row.shaped.paint(at, row.height, window, cx);
        }
    }

    /// Paint the table of contents below its source line, one row an entry.
    pub fn paint_contents(&self, layout: &Layout, color: Hsla, window: &mut Window, cx: &mut App) {
        let Some(line) = self.source.line.formatted.as_ref() else {
            return;
        };
        let top = self.text_y() + self.height;
        let view = layout.bounds;
        let right = layout.text_left + layout.figure_column();
        for (index, entry) in line.contents.iter().enumerate() {
            let y = top + self.height * index;
            if y > view.bottom() {
                break;
            }
            if y + self.height < view.top() {
                continue;
            }
            let x = layout.text_left + line.font_size * (entry.level as f32 * INDENT);
            let run = text_run(
                &layout.font,
                color,
                entry.text.len(),
                SourceStyle::default(),
            );
            let text =
                window
                    .text_system()
                    .shape_line(entry.text.clone(), line.font_size, &[run], None);
            window.with_content_mask(
                Some(ContentMask {
                    bounds: Bounds::new(point(x, y), size((right - x).max(px(0.)), self.height)),
                }),
                |window| {
                    let _ = text.paint(point(x, y), self.height, TextAlign::Left, None, window, cx);
                },
            );
            let Some(page) = entry.page else {
                continue;
            };
            let shape = |text: String, window: &Window| {
                let run = text_run(&layout.font, color, text.len(), SourceStyle::default());
                window
                    .text_system()
                    .shape_line(text.into(), line.font_size, &[run], None)
            };
            let number = shape(page.to_string(), window);
            let left = right - number.width;
            let _ = number.paint(
                point(left, y),
                self.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            // Count the dots from the right, so they line up from row to row.
            let dot = shape(". ".into(), window).width;
            let gap = line.font_size / 2.;
            let skip = ((number.width + gap) / dot).ceil();
            let count = ((right - x - text.width - gap) / dot).floor() - skip;
            if count >= 1. {
                let dots = shape(". ".repeat(count as usize), window);
                let start = right - dot * (count + skip);
                let _ = dots.paint(
                    point(start, y),
                    self.height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    /// The entry of the table of contents at a height in the window.
    fn contents_entry_at(&self, y: Pixels) -> Option<usize> {
        let line = self.source.line.formatted.as_ref()?;
        let offset = y - self.text_y() - self.height;
        let index = (offset / self.height).floor();
        (index >= 0. && (index as usize) < line.contents.len()).then_some(index as usize)
    }

    fn text_at(&self, position: Point<Pixels>) -> (&Self, Pixels) {
        self.source
            .line
            .grid
            .as_ref()
            .map_or((self, px(0.)), |grid| {
                (grid.text_at(position.x, position.y - self.top), self.top)
            })
    }

    fn text_rows(&self) -> impl Iterator<Item = (&Self, Pixels)> {
        std::iter::once(self)
            .filter(|row| row.source.line.grid.is_none())
            .map(|row| (row, px(0.)))
            .chain(
                self.source
                    .line
                    .grid
                    .iter()
                    .flat_map(|grid| grid.lines().map(|row| (row, self.top))),
            )
    }

    fn place_rect(&self, mut rect: Bounds<Pixels>, dy: Pixels) -> Option<Bounds<Pixels>> {
        rect.origin.y += dy;
        if let Some(grid) = &self.source.line.grid {
            rect = rect.intersect(&grid.clip(self.top));
        }
        (rect.size.width > px(0.) && rect.size.height > px(0.)).then_some(rect)
    }

    pub fn drag_start(&self) -> usize {
        self.source.line.start
    }

    pub fn source_row(&self) -> u32 {
        self.source.line.number
    }

    pub fn is_first(&self) -> bool {
        self.source.index == 0
    }

    pub fn wrap_index(&self) -> usize {
        self.source.index
    }

    pub fn ends_line(&self) -> bool {
        self.source.is_last()
    }

    pub fn number(&self) -> Option<u32> {
        self.number
    }

    pub fn text_y(&self) -> Pixels {
        self.top
            + self.inset
            + self
                .source
                .line
                .grid
                .as_ref()
                .map_or(px(0.), |grid| grid.lines().next().unwrap().top)
    }

    pub fn range(&self) -> Range<usize> {
        self.source.coverage()
    }

    pub fn figure_span(&self) -> Option<Range<usize>> {
        let line = self.source.line.formatted.as_ref()?;
        (line.block.kind == Kind::Figure).then(|| line.block.source.clone())
    }

    pub fn figure(&self) -> Option<(&Arc<RenderImage>, Bounds<Pixels>)> {
        let line = self.source.line.formatted.as_ref()?;
        let (image, left, size) = line.image.as_ref().filter(|_| self.source.index == 0)?;
        Some((image, Bounds::new(point(*left, self.top), *size)))
    }

    pub fn decorations(&self) -> Option<(Kind, Option<&SharedString>)> {
        let line = self.source.line.formatted.as_ref()?;
        Some((
            line.block.kind,
            line.label.as_ref().filter(|_| self.source.index == 0),
        ))
    }

    /// How a line across the page looks, where it says so.
    pub fn rule(&self) -> Option<CellLine> {
        self.source.line.formatted.as_ref()?.block.stand.line.lines[0]
    }

    /// The pictures among its words, with where they are written. One that cannot be read has
    /// no image.
    pub fn pictures(
        &self,
        layout: &Layout,
    ) -> Vec<(usize, Option<Arc<RenderImage>>, Bounds<Pixels>)> {
        let of_row = |(row, dy): (&Self, Pixels)| {
            let Some(line) = row.source.line.formatted.as_ref() else {
                return Vec::new();
            };
            let block = &line.block;
            if block.pictures.is_empty() {
                return Vec::new();
            }
            let segments = block.segments_at(row.source.display());
            let bottom = row.text_y() + dy + row.height - row.foot(layout, line);
            let pictures = layout.pictures_in(block, segments);
            pictures
                .filter_map(|(at, image, size)| {
                    let segment = segments.iter().find(|part| part.source.start == at)?;
                    let left = row.display_rectangles(segment.display.clone());
                    let left = left.first()?.left();
                    let bounds = Bounds::new(point(left, bottom - size.height), size);
                    Some((at, image, bounds))
                })
                .collect()
        };
        self.text_rows().flat_map(of_row).collect()
    }

    fn foot(&self, layout: &Layout, line: &FormattedLine) -> Pixels {
        layout.row_height * (line.font_size / layout.font_size) * PICTURE_FOOT
    }

    fn contains(&self, caret: Caret) -> bool {
        if let Some(grid) = &self.source.line.grid {
            return grid.text_for_caret(caret).is_some();
        }
        if let Some(line) = &self.source.line.formatted
            && (caret.offset < line.block.source.start
                || caret.offset > line.block.source.end
                || (caret.offset == line.block.source.end
                    && self.source.range().end < caret.offset))
        {
            return false;
        }
        let offset = self.source.line.display_at(caret.offset);
        let range = self.source.display();
        if self.source.line.formatted.is_none()
            && (caret.offset < self.source.line.start || caret.offset > self.source.line.end())
        {
            return false;
        }
        if range.is_empty() {
            return offset == range.start;
        }
        if caret.affinity == Affinity::Before && offset == range.start {
            return self.source.index == 0
                || self.source.line.rows[self.source.index - 1].end < offset;
        }
        range.contains(&offset)
            || (offset == range.end
                && (self.source.is_last()
                    || self.source.line.rows[self.source.index + 1].start > offset
                    || caret.affinity == Affinity::Before))
    }

    fn x(&self, caret: Caret) -> Pixels {
        let offset = self
            .source
            .line
            .display_at(caret.offset)
            .saturating_sub(self.source.display().start);
        let index = self.cells.partition_point(|cell| cell.range.end <= offset);
        if caret.affinity == Affinity::Before
            && let Some(previous) = index.checked_sub(1).and_then(|index| self.cells.get(index))
            && previous.range.end == offset
        {
            return self.left + previous.trailing;
        }
        if let Some(cell) = self.cells.get(index) {
            return self.left + cell.leading;
        }
        self.left + self.cells.last().map_or(px(0.), |cell| cell.trailing)
    }

    fn hit(&self, x: Pixels) -> Caret {
        let start = self.source.display().start;
        let (_, offset, affinity) = self
            .cells
            .iter()
            .flat_map(|cell| {
                [
                    (cell.leading, start + cell.range.start, Affinity::After),
                    (cell.trailing, start + cell.range.end, Affinity::Before),
                ]
            })
            .filter(|&(_, offset, _)| {
                let Some(block) = self.source.line.projection() else {
                    return true;
                };
                offset >= block.prefix_end
                    && block
                        .segments_at(offset..offset.saturating_add(1))
                        .first()
                        .is_none_or(|segment| !segment.atomic || offset <= segment.display.start)
            })
            .min_by(|a, b| {
                f32::from((self.left + a.0 - x).abs())
                    .total_cmp(&f32::from((self.left + b.0 - x).abs()))
            })
            .unwrap_or((px(0.), start, Affinity::After));
        Caret {
            offset: self.source.line.source_at(offset),
            affinity,
        }
    }

    pub fn character_at(&self, x: Pixels) -> usize {
        self.cell_at(x).map_or_else(
            || self.hit(x).offset,
            |cell| self.source.line.source_span(self.cell_display(cell)).start,
        )
    }

    fn cell_at(&self, x: Pixels) -> Option<&Cell> {
        let x = x - self.left;
        self.cells.iter().find(|cell| {
            let a = cell.leading.min(cell.trailing);
            let b = cell.leading.max(cell.trailing);
            x >= a && x < b
        })
    }

    fn display_rectangles(&self, display: Range<usize>) -> Vec<Bounds<Pixels>> {
        let spans = self
            .cells
            .iter()
            .filter(|cell| {
                let at = self.cell_display(cell);
                at.end > display.start && at.start < display.end
            })
            .map(|cell| {
                (
                    cell.leading.min(cell.trailing),
                    cell.leading.max(cell.trailing),
                )
            })
            .collect();
        row_rectangles(self, spans)
    }

    fn cell_display(&self, cell: &Cell) -> Range<usize> {
        let start = self.source.display().start;
        start + cell.range.start..start + cell.range.end
    }

    pub fn review_dots(&self) -> impl Iterator<Item = Bounds<Pixels>> {
        let block = self.source.line.projection();
        self.cells.iter().filter_map(move |cell| {
            let segment = block?.segments_at(self.cell_display(cell)).first()?;
            if segment.redline != Some(Redline::Format) {
                return None;
            }
            let left = self.left + cell.leading.min(cell.trailing);
            let width = (cell.leading - cell.trailing).abs();
            Some(Bounds::new(
                point(left, self.text_y()),
                size(width, self.height),
            ))
        })
    }

    fn word_at(&self, x: Pixels) -> Option<Range<usize>> {
        let block = self.source.line.projection()?;
        if let Some(cell) = self.cell_at(x)
            && block.is_inlay(self.cell_display(cell))
        {
            let at = block.source_at(self.cell_display(cell).start);
            return Some(at..at);
        }
        self.source.line.formatted.as_ref()?;
        let position = self.cell_at(x).map_or_else(
            || block.display_at(self.hit(x).offset),
            |cell| self.cell_display(cell).start,
        );
        let offset = position.max(block.prefix_end);
        block
            .words()
            .find(|range| {
                range.contains(&offset) || (offset == block.text.len() && range.end == offset)
            })
            .map(|range| block.source_span(range))
            .or_else(|| {
                let caret = self.hit(x).offset;
                Some(caret..caret)
            })
    }

    fn selection_line(&self) -> Option<Range<usize>> {
        self.source.line.formatted.as_ref().map(|line| {
            line.block
                .source_span(line.block.prefix_end..line.block.text.len())
        })
    }
}

/// A painted visual line, or a single visual line inside a table cell.
#[derive(Clone, Copy)]
pub(crate) struct AccessibleRow<'a> {
    outer: &'a VisualRow,
    row: &'a VisualRow,
    dy: Pixels,
}

impl AccessibleRow<'_> {
    pub fn source_start(&self) -> usize {
        self.row.source.line.start
    }

    pub fn display(&self) -> Range<usize> {
        self.row.source.display()
    }

    pub fn text(&self) -> &str {
        self.row.shaped.text()
    }

    pub fn left(&self) -> Pixels {
        self.row.left
    }

    pub fn edges(&self, byte: usize, rtl: bool) -> (Pixels, Pixels) {
        let at = byte - self.display().start;
        let i = self.row.cells.partition_point(|cell| cell.range.end <= at);
        if let Some(cell) = self.row.cells.get(i) {
            (self.row.left + cell.leading, self.row.left + cell.trailing)
        } else {
            let x = self.row.cells.last().map_or(self.row.left, |cell| {
                self.row.left
                    + if rtl {
                        cell.leading.min(cell.trailing)
                    } else {
                        cell.leading.max(cell.trailing)
                    }
            });
            (x, x)
        }
    }

    pub fn bounds(&self, left: Pixels, right: Pixels) -> Bounds<Pixels> {
        Bounds::new(
            point(left, self.row.text_y() + self.dy),
            size(right - left, self.row.height),
        )
    }

    pub fn is_visible(&self, bounds: Bounds<Pixels>) -> bool {
        self.outer
            .source
            .line
            .grid
            .as_ref()
            .is_none_or(|grid| grid.clip(self.outer.top).intersects(&bounds))
    }
}

pub(crate) struct Viewport {
    pub layout: Layout,
    pub rows: Vec<VisualRow>,
    bottom: Pixels,
}

/// A box behind lines of the document.
pub(crate) struct FramePaint {
    pub bounds: Bounds<Pixels>,
    pub fill: Option<TextColor>,
    /// For each side of [`folio_format::CellSide::EACH`].
    pub lines: [Option<CellLine>; 4],
    /// Whether it is that of a header, a footer or a text box, whose edges show anyway.
    pub is_held: bool,
    /// How round the corners are of a box around lines.
    pub corner: Option<Pixels>,
}

/// The strips of a line that starts at a place, with their colour.
pub(crate) fn line_parts(
    line: Option<CellLine>,
    at: Point<Pixels>,
    length: Pixels,
    is_down: bool,
    scale: f32,
    dark: bool,
) -> Vec<(Bounds<Pixels>, Hsla)> {
    let Some(line) = line else {
        return Vec::new();
    };
    let usual = if dark { white() } else { black() };
    let color = line.color.and_then(|color| ink(color, dark));
    let parts = line.parts((0., 0.), f32::from(length) / scale, is_down);
    let strips = parts.into_iter().map(|part| {
        let [x, y, width, height] = part.map(|part| px(part * scale));
        let bounds = Bounds::new(at + point(x, y), size(width, height));
        (bounds, color.unwrap_or(usual))
    });
    strips.collect()
}

impl FramePaint {
    pub fn paint(&self, scale: f32, dark: bool, window: &mut Window) {
        let bounds = self.bounds;
        let has_look = self.fill.is_some() || self.lines.iter().any(Option::is_some);
        if let Some(corner) = self.corner.filter(|corner| *corner > px(0.)) {
            let usual = if dark { white() } else { black() };
            let [line, ..] = self.lines;
            let ink_of = |line: CellLine| line.color.and_then(|color| ink(color, dark));
            window.paint_quad(quad(
                bounds,
                corner,
                self.fill
                    .map_or(transparent_black(), |color| behind(color, dark)),
                line.map_or(px(0.), |line| px(line.style.width() * scale).max(px(1.))),
                line.map_or(usual, |line| ink_of(line).unwrap_or(usual)),
                match line.map(|line| line.style.pattern) {
                    None | Some(Pattern::Solid | Pattern::Double) => BorderStyle::Solid,
                    Some(_) => BorderStyle::Dashed,
                },
            ));
            return;
        }
        if let Some(color) = self.fill {
            window.paint_quad(fill(bounds, behind(color, dark)));
        }
        if self.is_held && !has_look {
            let edge: Hsla = rgb(if dark { 0x4a5058 } else { 0xcdd4dc }).into();
            window.paint_quad(quad(
                bounds,
                px(4.),
                transparent_black(),
                px(1.),
                edge,
                BorderStyle::Dashed,
            ));
        }
        let corners = [
            (bounds.origin, bounds.size.width, false),
            (bounds.top_right(), bounds.size.height, true),
            (bounds.bottom_left(), bounds.size.width, false),
            (bounds.origin, bounds.size.height, true),
        ];
        for (line, (at, length, is_down)) in self.lines.iter().zip(corners) {
            for (bounds, ink) in line_parts(*line, at, length, is_down, scale, dark) {
                window.paint_quad(fill(bounds, ink));
            }
        }
    }
}

impl Viewport {
    /// How many pixels a point of the page is.
    pub fn point_scale(&self) -> f32 {
        match self.layout.is_formatted() {
            true => f32::from(self.layout.page_length(|_| 1.)),
            false => 1.,
        }
    }

    /// The boxes behind the rows, those around others first.
    pub fn frames(&self) -> Vec<FramePaint> {
        if !self.layout.is_formatted() {
            return Vec::new();
        }
        let mut frames: Vec<FramePaint> = Vec::new();
        // The headers, footers and text boxes that the row above is in, with their frames.
        let mut open: Vec<(usize, usize)> = Vec::new();
        let beyond = self.layout.row_height;
        for (index, row) in self.rows.iter().enumerate() {
            let Some(line) = &row.source.line.formatted else {
                continue;
            };
            let mut held: Vec<&Held> = Vec::new();
            let mut next = line.block.held.as_deref();
            while let Some(one) = next {
                held.push(one);
                next = one.outer.as_deref();
            }
            held.reverse();
            let bottom = row.top + row.total_height;
            let middle = line.is_edge.then(|| row.text_y() + row.height / 2.);
            let after = if row.source.is_last() {
                line.after
            } else {
                px(0.)
            };
            for (depth, one) in held.iter().enumerate() {
                let is_last = index + 1 == self.rows.len() && row.range().end < one.end;
                let is_innermost = depth + 1 == held.len();
                let is_head = row.drag_start() == one.start && row.is_first();
                let bottom = match is_last {
                    true => bottom + beyond,
                    // The room below a box is not a part of it.
                    false if one.padding.is_some() && row.range().end >= one.end => middle
                        .filter(|_| is_innermost && !is_head)
                        .unwrap_or(bottom - after),
                    false => bottom,
                };
                if let Some((start, frame)) = open.get(depth)
                    && *start == one.start
                {
                    let bounds = &mut frames[*frame].bounds;
                    bounds.size.height = bottom - bounds.top();
                    continue;
                }
                open.truncate(depth);
                open.push((one.start, frames.len()));
                let top = match is_head {
                    true => middle.filter(|_| is_innermost).unwrap_or(row.top),
                    false => row.top - beyond,
                };
                let (left, width) = self.layout.held_frame(one);
                frames.push(FramePaint {
                    bounds: Bounds::new(
                        point(self.layout.text_left + left, top),
                        size(width, bottom - top),
                    ),
                    fill: one.fill,
                    lines: [one.border; 4],
                    is_held: one.padding.is_none(),
                    corner: one.padding.map(|_| self.layout.page_length(|_| one.corner)),
                });
            }
            open.truncate(held.len());
        }
        let mut last: Option<(LineLook, usize)> = None;
        for row in &self.rows {
            let formatted = row.source.line.formatted.as_ref();
            let boxed = formatted.filter(|line| {
                line.block.stand.line.has_box() && line.block.kind != Kind::HorizontalLine
            });
            let Some(formatted) = boxed else {
                last = None;
                continue;
            };
            let look = formatted.block.stand.line;
            let after = if row.source.is_last() {
                formatted.after
            } else {
                px(0.)
            };
            let bottom = row.top + row.total_height - after;
            let is_same = row.source.index > 0;
            if let Some((above, frame)) = last
                && (is_same || above.joins(look))
            {
                let bounds: &mut Bounds<Pixels> = &mut frames[frame].bounds;
                bounds.size.height = bottom - bounds.top();
                last = Some((look, frame));
                continue;
            }
            last = Some((look, frames.len()));
            let pad = self.layout.page_length(|_| FRAME_PAD);
            let top = row.top + if is_same { px(0.) } else { formatted.before };
            frames.push(FramePaint {
                bounds: Bounds::new(
                    point(self.layout.text_left + formatted.indent - pad, top),
                    size(formatted.width + pad * 2., bottom - top),
                ),
                fill: look.fill,
                lines: look.lines,
                is_held: false,
                corner: None,
            });
        }
        frames
    }

    pub(crate) fn accessibility_rows(&self) -> impl Iterator<Item = AccessibleRow<'_>> {
        self.rows.iter().flat_map(|outer| {
            outer
                .text_rows()
                .map(move |(row, dy)| AccessibleRow { outer, row, dy })
        })
    }

    pub fn lifted_rows(&self, unit: &Range<usize>) -> Option<Range<Pixels>> {
        let mut rows = self
            .rows
            .iter()
            .filter(|row| unit.contains(&row.drag_start()));
        let first = rows.next()?;
        let last = rows.next_back().unwrap_or(first);
        Some(self.drag_row_bounds(first).start..self.drag_row_bounds(last).end)
    }

    pub fn with_row_offsets(&self, offsets: &[Pixels]) -> Self {
        let mut rows = self.rows.clone();
        for (row, offset) in rows.iter_mut().zip(offsets) {
            row.top += *offset;
        }
        Self {
            layout: self.layout.clone(),
            rows,
            bottom: self.bottom,
        }
    }

    pub fn reading_place(
        &self,
        scroll: Scroll,
        offset: Pixels,
        height: Pixels,
    ) -> Option<ReadingPlace> {
        let bounds = self.layout.bounds;
        let length = height - bounds.size.height;
        let down = if length > px(0.) {
            (offset / length).clamp(0., 1.)
        } else {
            0.
        };
        let at = bounds.top() + bounds.size.height * down;
        let index = self.rows.iter().rposition(|row| row.top <= at).unwrap_or(0);
        let row = self.rows.get(index)?;
        let (range, next) = (row.range(), self.rows.get(index + 1));
        let end = next.map_or(range.end, |next| next.range().start);
        let bottom = next.map_or(row.top + row.total_height, |next| next.top);
        Some(ReadingPlace {
            row: range.start..end.max(range.start),
            within: ((at - row.top) / (bottom - row.top).max(px(1.))).clamp(0., 1.),
            down,
            scroll,
        })
    }

    pub fn scroll_metrics(&self, buffer: &Buffer, heights: &mut HeightEstimate) -> Metrics {
        let buffer = self.layout.snapshot(buffer);
        let layout = &self.layout;
        heights.set_measure(layout.measure());
        for fold in &*layout.folds {
            let first = buffer.offset_to_point(fold.body.start).row;
            heights.record(first, fold.lines as u32, px(0.));
        }
        for rows in self
            .rows
            .chunk_by(|a, b| Rc::ptr_eq(&a.source.line, &b.source.line))
        {
            let line = &rows[0].source.line;
            let count = line.formatted.as_ref().map_or(1, |formatted| {
                let end = buffer.offset_to_point(formatted.block.source.end);
                (end.row + u32::from(end.column > 0) - line.number).max(1)
            });
            let height =
                line.formatted
                    .as_ref()
                    .map_or(layout.row_height * line.rows.len(), |formatted| {
                        formatted.rows_above(line.rows.len()) + formatted.before + formatted.after
                    });
            heights.record(line.number, count, height);
        }
        let first = &self.rows[0];
        let before = first.source.line.formatted.as_ref().map_or(
            layout.row_height * first.source.index,
            |line| {
                line.rows_above(first.source.index)
                    + if first.source.index == 0 {
                        px(0.)
                    } else {
                        line.before
                    }
            },
        );
        let margin = layout.page_margin();
        let height = heights.height(buffer.row_count()) + margin * 2.;
        let end = (height - layout.bounds.size.height).max(px(0.));
        let offset =
            margin + heights.offset(first.source.line.number) + before + layout.bounds.top()
                - first.top;
        Metrics {
            bounds: layout.bounds,
            height,
            offset: offset.clamp(px(0.), end),
        }
    }

    pub fn fold_button(&self, row: &VisualRow, controls: &FoldControls) -> Bounds<Pixels> {
        let layout = &self.layout;
        let x = if layout.shows_numbers() {
            // In the white margin, centred between the line numbers and the text.
            layout.gutter_right
                + ((layout.text_left - layout.gutter_right - controls.icon_size) / 2.)
        } else {
            layout.handle_right()
        };
        Bounds::new(
            point(x, row.text_y() + (row.height - controls.icon_size) / 2.),
            size(controls.icon_size, controls.icon_size),
        )
    }

    pub fn paint_folds(
        &self,
        controls: &FoldControls,
        open: &[usize],
        lifted: Option<&Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let ink = self.layout.fold_ink();
        for row in &self.rows {
            let start = row.drag_start();
            if lifted.is_some_and(|unit| unit.contains(&start)) {
                continue;
            }
            let closed = self.layout.fold_at(start);
            if row.is_first() && (closed.is_some() || open.binary_search(&start).is_ok()) {
                let path = if closed.is_some() {
                    "icons/chevron-right.svg"
                } else {
                    "icons/chevron-down.svg"
                };
                let _ = window.paint_svg(
                    self.fold_button(row, controls),
                    path.into(),
                    None,
                    TransformationMatrix::unit(),
                    ink,
                    cx,
                );
            }
            if let Some(fold) = closed.filter(|_| row.ends_line()) {
                let label = self.layout.fold_label(controls, fold, window);
                let font_size = self.layout.appearance.gutter_size;
                let height = (font_size + controls.gap).min(row.height);
                let width = label.width + controls.gap * 2.;
                let left = match row.shaped.rtl {
                    true => row.left - controls.gap - width,
                    false => row.left + row.shaped.width() + controls.gap,
                };
                let left = left
                    .min(self.layout.bounds.right() - self.layout.text_inset() - width)
                    .max(self.layout.text_left);
                let top = row.text_y() + (row.height - height) / 2.;
                let bounds = Bounds::new(point(left, top), size(width, height));
                window.paint_quad(fill(bounds, ink.opacity(0.12)).corner_radii(controls.radius));
                let _ = label.paint(
                    point(left + controls.gap, top),
                    height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    pub fn inline_tooltip_at(&self, position: Point<Pixels>) -> Option<Range<usize>> {
        if !self.layout.bounds.contains(&position) {
            return None;
        }
        let row = self.row_at_y(position.y);
        if let Some((_, bounds)) = row.figure()
            && bounds.contains(&position)
        {
            let line = row.source.line.formatted.as_ref()?;
            return line
                .block
                .figure
                .as_ref()
                .map(|figure| figure.alt.clone())
                .filter(|alt| !alt.is_empty());
        }
        let segment = self.segment_at(position)?;
        let has_tooltip = match segment.treatment {
            Treatment::Footnote | Treatment::ReferenceError | Treatment::Picture => true,
            Treatment::Field | Treatment::UnfilledFormula | Treatment::FormulaError => {
                segment.atomic
            }
            // A cross-reference names its target on hover.
            Treatment::Text => segment.atomic && segment.style.link && !segment.source.is_empty(),
            _ => false,
        };
        (has_tooltip && !segment.is_review_inlay()).then(|| segment.source.clone())
    }

    /// The piece of formatted text under a position.
    fn segment_at(&self, position: Point<Pixels>) -> Option<&Segment> {
        let (row, inset) = self.row_at_y(position.y).text_at(position);
        if !(row.text_y() + inset..row.text_y() + inset + row.height).contains(&position.y) {
            return None;
        }
        let cell = row.cell_at(position.x)?;
        let line = row.source.line.formatted.as_ref()?;
        line.block.segments_at(row.cell_display(cell)).first()
    }

    /// The footnote whose number is under a position.
    pub fn footnote_at(&self, position: Point<Pixels>) -> Option<Range<usize>> {
        let segment = self
            .layout
            .bounds
            .contains(&position)
            .then(|| self.segment_at(position))??;
        (segment.treatment == Treatment::Footnote).then(|| segment.source.clone())
    }

    /// Where the first visible part of a source range shows.
    #[cfg(debug_assertions)]
    pub fn text_bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        self.rows.iter().find_map(|row| {
            row.text_rows().find_map(|(text, inset)| {
                Self::text_highlights(text, range.clone(), false)
                    .into_iter()
                    .find_map(|rect| row.place_rect(rect, inset))
            })
        })
    }

    pub fn filled_field_bounds(
        &self,
        index: usize,
    ) -> impl Iterator<Item = (usize, Bounds<Pixels>)> + '_ {
        let row = &self.rows[index];
        row.text_rows().flat_map(move |(text, inset)| {
            text.source
                .line
                .formatted
                .as_ref()
                .into_iter()
                .flat_map(move |line| line.block.segments_at(text.source.display()))
                .filter(|segment| {
                    segment.atomic
                        && matches!(
                            segment.treatment,
                            Treatment::Field | Treatment::UnfilledFormula | Treatment::FormulaError
                        )
                        && !segment.is_review_inlay()
                })
                .flat_map(move |segment| {
                    Self::text_highlights(text, segment.source.clone(), false)
                        .into_iter()
                        .filter_map(move |rect| {
                            row.place_rect(rect, inset)
                                .map(|rect| (segment.source.start, rect))
                        })
                })
        })
    }

    pub fn occurrence_word(
        &self,
        buffer: &Buffer,
        selection: crate::Selection,
        caret: Caret,
        window: &Window,
    ) -> Option<Word> {
        let row = self.layout.row_at(buffer, caret, window);
        let line = row
            .line
            .grid
            .as_ref()
            .and_then(|grid| grid.text_for_caret(caret))
            .map_or(&row.line, |(_, _, line)| &line.source.line);
        let range = selection.range();
        let line_end = if let Some(block) = line.projection() {
            block.source.end
        } else {
            line.start + line.source.len()
        };
        if range.start < line.start || range.end > line_end {
            return None;
        }
        line.occurrence_text().word(
            line.start,
            line.display_at(range.start)..line.display_at(range.end),
        )
    }

    pub fn occurrence_highlights(&self, word: &Word) -> Vec<Bounds<Pixels>> {
        let mut rectangles = Vec::new();
        for rows in self
            .rows
            .chunk_by(|a, b| Rc::ptr_eq(&a.source.line, &b.source.line))
        {
            let first = rows.first().unwrap();
            let last = rows.last().unwrap();
            if first.source.line.grid.is_some() {
                for (line, dy) in first.text_rows() {
                    let text = line.source.line.occurrence_text();
                    let display = line.source.display();
                    let visible = text.visible_at(display.start)..text.visible_at(display.end);
                    for pieces in text.matches(word, line.source.line.start, visible) {
                        let spans = line
                            .cells
                            .iter()
                            .filter_map(|cell| {
                                let display = line.cell_display(cell);
                                pieces
                                    .iter()
                                    .any(|piece| {
                                        piece.start < display.end && piece.end > display.start
                                    })
                                    .then_some((
                                        cell.leading.min(cell.trailing),
                                        cell.leading.max(cell.trailing),
                                    ))
                            })
                            .collect();
                        rectangles.extend(
                            row_rectangles(line, spans)
                                .into_iter()
                                .filter_map(|rect| first.place_rect(rect, dy)),
                        );
                    }
                }
                continue;
            }
            let line = &first.source.line;
            let text = line.occurrence_text();
            let visible = text.visible_at(first.source.display().start)
                ..text.visible_at(last.source.display().end);
            for pieces in text.matches(word, line.start, visible) {
                for row in rows.iter().filter(|row| {
                    let display = row.source.display();
                    pieces[0].start < display.end && pieces.last().unwrap().end > display.start
                }) {
                    let spans = row
                        .cells
                        .iter()
                        .filter_map(|cell| {
                            let display = row.cell_display(cell);
                            pieces
                                .iter()
                                .any(|piece| piece.start < display.end && piece.end > display.start)
                                .then(|| {
                                    (
                                        cell.leading.min(cell.trailing),
                                        cell.leading.max(cell.trailing),
                                    )
                                })
                        })
                        .collect();
                    rectangles.extend(row_rectangles(row, spans));
                }
            }
        }
        rectangles
    }

    #[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
    pub fn y(&self, row: usize) -> Pixels {
        self.rows[row].top
    }

    pub fn hit(&self, position: Point<Pixels>) -> Caret {
        self.row_at_y(position.y)
            .text_at(position)
            .0
            .hit(position.x)
    }

    pub fn character_at(&self, position: Point<Pixels>) -> usize {
        self.row_at_y(position.y)
            .text_at(position)
            .0
            .character_at(position.x)
    }

    pub fn source_character_at(&self, position: Point<Pixels>) -> Option<usize> {
        let (row, inset) = self.row_at_y(position.y).text_at(position);
        if position.y < row.text_y() + inset || position.y >= row.text_y() + inset + row.height {
            return None;
        }
        let cell = row.cell_at(position.x)?;
        let range = row.source.line.source_span(row.cell_display(cell));
        (!range.is_empty()).then_some(range.start)
    }

    /// The entry of the table of contents under `position`.
    pub fn contents_entry_at(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = &self.layout;
        (layout.text_left..layout.text_left + layout.figure_column())
            .contains(&position.x)
            .then(|| self.row_at_y(position.y).contents_entry_at(position.y))
            .flatten()
    }

    /// The source offset of a field double-clicked at `position`.
    pub fn fields_target(&self, position: Point<Pixels>, double_click: bool) -> Option<usize> {
        let (row, inset) = self.row_at_y(position.y).text_at(position);
        if position.y < row.top + inset
            || position.y >= row.top + inset + row.total_height
            || position.x < row.left
        {
            return None;
        }
        let block = row.source.line.projection()?;
        if double_click {
            let cell = row.cell_at(position.x)?;
            let segment = block.segments_at(row.cell_display(cell)).first()?;
            if segment.atomic
                && segment.style.role != folio_format::TextRole::Formula
                && matches!(
                    segment.treatment,
                    Treatment::Field
                        | Treatment::UnfilledField
                        | Treatment::UnfilledFormula
                        | Treatment::FormulaError
                )
            {
                return Some(segment.source.start);
            }
        }
        None
    }

    /// Whether the page is scrolled to its very top. Its margin is the one the
    /// layout uses, which shrinks with a page that has no room.
    pub fn shows_page_top(&self) -> bool {
        let top = self.drag_row_bounds(&self.rows[0]).start - self.layout.bounds.top();
        (top - self.layout.page_margin()).abs() < px(0.01)
    }

    /// Where the text of the automatic number at a place starts.
    pub fn number_text_at(&self, position: Point<Pixels>) -> Option<usize> {
        let (row, inset) = self.row_at_y(position.y).text_at(position);
        let top = row.text_y() + inset;
        if !(top..top + row.height).contains(&position.y) {
            return None;
        }
        let block = row.source.line.projection()?;
        let (number, text) = block.number()?;
        let shown = block.source_span(row.cell_display(row.cell_at(position.x)?));
        (number.start <= shown.start && shown.end <= number.end && !shown.is_empty())
            .then_some(text)
    }

    pub fn word_at(&self, position: Point<Pixels>) -> Option<Range<usize>> {
        self.row_at_y(position.y)
            .text_at(position)
            .0
            .word_at(position.x)
    }

    pub fn line_at(&self, position: Point<Pixels>) -> Option<Range<usize>> {
        self.row_at_y(position.y).selection_line()
    }

    /// The rows of tables on the screen.
    pub fn table_rows(&self) -> impl Iterator<Item = TableRow> + '_ {
        self.rows.iter().filter_map(|row| {
            let grid = row.source.line.grid.as_ref()?;
            let mut edges = vec![grid.origin()];
            for width in grid.widths.iter() {
                edges.push(edges[edges.len() - 1] + *width);
            }
            Some(TableRow {
                table: grid.table,
                start: row.drag_start(),
                is_first: grid.first,
                is_header: row.table_kind() == Some(Kind::HeaderRow),
                top: row.top,
                bottom: row.top + row.total_height,
                left: grid.view_left,
                right: grid.view_left + grid.width(),
                edges,
            })
        })
    }

    /// The table and column whose right edge is at a place.
    pub fn column_edge_at(&self, at: Point<Pixels>) -> Option<(&table::Grid, usize)> {
        let row = self.row_at_y(at.y);
        let grid = row.source.line.grid.as_ref()?;
        let inside = row.top <= at.y && at.y < row.top + row.total_height;
        let edge = grid.edge_at(at.x, px(4.)).filter(|_| inside)?;
        Some((grid, edge))
    }

    pub fn row_at_y(&self, y: Pixels) -> &VisualRow {
        &self.rows[self.row_index_at_y(y)]
    }

    fn row_index_at_y(&self, y: Pixels) -> usize {
        self.rows
            .partition_point(|row| row.top + row.total_height <= y)
            .min(self.rows.len() - 1)
    }

    pub(super) fn selection_at(&self, position: Point<Pixels>, range: Range<usize>) -> bool {
        self.highlights(self.row_index_at_y(position.y), range, true)
            .iter()
            .any(|rect| rect.contains(&position))
    }

    pub fn block_boundary(&self, document: &folio_format::Document, y: Pixels) -> (usize, Pixels) {
        let hit = self.row_at_y(y);
        let at = hit.range().start;
        let Some(block) = document.block_at(at) else {
            return (at, hit.top);
        };
        let span = block.span();
        let (top, bottom) = if block.kind() == Kind::Blank {
            (hit.top, hit.top + hit.total_height)
        } else {
            let mut rows = self
                .rows
                .iter()
                .filter(|row| span.contains(&row.range().start));
            let first = rows.next().unwrap();
            let last = rows.next_back().unwrap_or(first);
            (first.top, last.top + last.total_height)
        };
        let bounds = self.layout.bounds;
        let top = top.max(bounds.top());
        let bottom = bottom.min(bounds.bottom());
        if y < (top + bottom) / 2. {
            let offset = if block.kind() == Kind::Blank {
                at
            } else {
                span.start
            };
            (offset, top)
        } else {
            let offset = if block.kind() == Kind::Blank {
                let end = hit.range().end;
                end + usize::from(document.source().as_bytes().get(end) == Some(&b'\n'))
            } else {
                span.end
            };
            (offset, bottom)
        }
    }

    pub fn drag_row_bounds(&self, row: &VisualRow) -> Range<Pixels> {
        row.top..row.top + row.total_height
    }

    pub fn bottom(&self) -> Pixels {
        self.bottom
    }

    pub fn caret_bounds(&self, caret: Caret) -> Option<Bounds<Pixels>> {
        let row = self.rows.iter().find(|row| row.contains(caret))?;
        if let Some(grid) = &row.source.line.grid {
            let (_, _, text) = grid.text_for_caret(caret)?;
            return row.place_rect(
                Bounds::new(
                    point(grid.caret_x(text, caret), text.text_y()),
                    size(px(1.5), text.height),
                ),
                row.top,
            );
        }
        // Beside a picture the caret stands at its left or right edge, as tall
        // as the picture, as in Word, not on the text line under it.
        if let (Some((_, figure)), Some(span)) = (row.figure(), row.figure_span()) {
            let x = if caret.offset <= span.start {
                figure.left() - px(3.)
            } else {
                figure.right() + px(2.)
            };
            return Some(Bounds::new(
                point(x, figure.top()),
                size(px(1.5), figure.size.height),
            ));
        }
        Some(Bounds::new(
            point(row.x(caret), row.text_y()),
            size(px(1.5), row.height),
        ))
    }

    /// Something floats over the last `foot` of the view, which the caret stays above.
    pub fn reveal(
        &self,
        buffer: &Buffer,
        caret: Caret,
        foot: Pixels,
        window: &Window,
    ) -> Option<Scroll> {
        let mut bounds = self.layout.bounds;
        bounds.size.height = (bounds.size.height - foot).max(bounds.size.height / 2.);
        let caret_bounds = self.caret_bounds(caret);
        if caret_bounds
            .is_some_and(|caret| caret.top() >= bounds.top() && caret.bottom() <= bounds.bottom())
        {
            return None;
        }
        let above = self.rows[0].range().start >= caret.offset
            || caret_bounds.is_some_and(|caret| caret.top() < bounds.top());
        let target = self.layout.row_at(buffer, caret, window);
        let target = target.shape(&self.layout, buffer, window);
        if target.figure().is_some() && (above || target.inset + target.height > bounds.size.height)
        {
            // Reveal the image from the top when arriving from below or when
            // its caption and image cannot fit in the viewport together.
            return Some(
                self.layout
                    .scroll_at_row(buffer, &target.source, px(0.), window),
            );
        }
        let scroll = self
            .layout
            .scroll_at_row(buffer, &target.source, target.inset, window);
        Some(if above {
            scroll
        } else {
            self.layout.shift(
                buffer,
                scroll,
                -(bounds.size.height - target.height).max(px(0.)),
                window,
            )
        })
    }

    pub fn style_backgrounds(&self, index: usize) -> Vec<(Bounds<Pixels>, Hsla)> {
        let row = &self.rows[index];
        row.text_rows()
            .flat_map(|(text, inset)| {
                let mut displays: Vec<(Range<usize>, Hsla)> = Vec::new();
                let styles = if let Some(line) = &text.source.line.formatted {
                    line.block
                        .segments_at(text.source.display())
                        .iter()
                        .filter_map(|segment| {
                            // A block of code has one ground behind all its lines.
                            if segment.style.code && line.block.kind == Kind::CodeFence {
                                return None;
                            }
                            let color = formatted_background(segment, self.layout.dark)?;
                            if segment.treatment == Treatment::Tag
                                || segment.treatment == Treatment::ReferenceError
                                || segment.is_review_inlay()
                            {
                                let mut display = segment.display.clone();
                                if segment.treatment == Treatment::Tag {
                                    display.start += 1; // Skip the space before the pill.
                                }
                                if let Some((previous, ink)) = displays.last_mut()
                                    && *ink == color
                                    && previous.end == display.start
                                {
                                    previous.end = display.end;
                                } else {
                                    displays.push((display, color));
                                }
                                return None;
                            }
                            Some((segment.source.clone(), color))
                        })
                        .collect()
                } else {
                    self.layout.backgrounds(text.range())
                };
                styles
                    .into_iter()
                    .map(move |(range, color)| (Self::text_highlights(text, range, false), color))
                    .chain(
                        displays
                            .into_iter()
                            .map(|(range, color)| (text.display_rectangles(range), color)),
                    )
                    .flat_map(move |(rects, color)| {
                        rects.into_iter().filter_map(move |rect| {
                            row.place_rect(rect, inset).map(|rect| (rect, color))
                        })
                    })
            })
            .collect()
    }

    pub fn highlights(
        &self,
        index: usize,
        range: Range<usize>,
        include_newline: bool,
    ) -> Vec<Bounds<Pixels>> {
        let row = &self.rows[index];
        row.text_rows()
            .flat_map(|(text, inset)| {
                Self::text_highlights(
                    text,
                    range.clone(),
                    include_newline && row.source.line.grid.is_none(),
                )
                .into_iter()
                .filter_map(move |rect| row.place_rect(rect, inset))
            })
            .collect()
    }

    fn text_highlights(
        row: &VisualRow,
        range: Range<usize>,
        include_newline: bool,
    ) -> Vec<Bounds<Pixels>> {
        let row_range = row.source.range();
        let mut spans: Vec<(Pixels, Pixels)> = Vec::new();
        for cell in &row.cells {
            let source = row.source.line.source_span(row.cell_display(cell));
            if !source.is_empty() && source.start < range.end && source.end > range.start {
                spans.push((
                    cell.leading.min(cell.trailing),
                    cell.leading.max(cell.trailing),
                ));
            }
        }
        if include_newline
            && row.source.is_last()
            && range.contains(
                &row.source
                    .line
                    .formatted
                    .as_ref()
                    .map_or(row_range.end, |line| {
                        line.block.source.end.saturating_sub(1)
                    }),
            )
        {
            let x = row.x(Caret {
                offset: row_range.end,
                affinity: Affinity::Before,
            });
            let x = x - row.left;
            spans.push(match row.shaped.rtl {
                true => (x - px(6.), x),
                false => (x, x + px(6.)),
            });
        }
        row_rectangles(row, spans)
    }
}

fn row_rectangles(row: &VisualRow, mut spans: Vec<(Pixels, Pixels)>) -> Vec<Bounds<Pixels>> {
    spans.sort_unstable_by(|a, b| f32::from(a.0).total_cmp(&f32::from(b.0)));
    let mut rectangles: Vec<Bounds<Pixels>> = Vec::new();
    for (left, right) in spans {
        let x = row.left + left;
        let width = (right - left).max(px(1.));
        if let Some(last) = rectangles.last_mut()
            && x <= last.right() + px(0.01)
        {
            last.size.width = last.size.width.max(x + width - last.left());
        } else {
            rectangles.push(Bounds::new(point(x, row.text_y()), size(width, row.height)));
        }
    }
    rectangles
}

pub(crate) fn review_color(dark: bool) -> Hsla {
    rgb(if dark { 0x86c8ff } else { 0x2359a6 }).into()
}

#[cfg(test)]
mod tests {
    use super::{
        EditorAppearance, Layout, Projection, Treatment, figure_size, formatted_background,
    };
    use gpui_kit::{
        AppContext as _, Bounds, DevicePixels, EmptyView, TestAppContext, font, px, rgb, size,
    };

    #[gpui_kit::test]
    fn label_and_start_pills_use_smaller_interface_text(cx: &mut TestAppContext) {
        let window = cx.add_window(|_, _| EmptyView);
        cx.update_window(window.into(), |_, window, cx| {
            let editor =
                cx.new(|cx| crate::Editor::from_bytes(b"# #. Payment {#pay start=5}", cx).unwrap());
            let editor = editor.read(cx);
            let interface_font = font("Inter");
            let appearance = EditorAppearance {
                gutter_font: interface_font.clone(),
                ..Default::default()
            };
            let layout = Layout::new(
                Bounds::default(),
                &editor.document.buffer,
                Default::default(),
                None,
                &appearance,
                Default::default(),
                window,
            );
            let mut projection = Projection::new("# #. Payment {#pay start=5}");
            projection.start_tag = "Start".into();
            let block = &projection.blocks(0, false)[0];
            let heading = layout.font_size * 1.5;
            let (runs, sizes) = layout.projected_runs(block, 0..block.text.len(), false, heading);
            let tags = block
                .segments
                .iter()
                .enumerate()
                .filter(|(_, segment)| segment.treatment == Treatment::Tag)
                .collect::<Vec<_>>();
            assert_eq!(tags.len(), 2);
            for (index, tag) in tags {
                assert_eq!(runs[index].font, interface_font);
                assert_eq!(
                    sizes.iter().find(|(run, _)| *run == index).unwrap().1.scale,
                    0.5
                );
                assert_eq!(formatted_background(tag, false), Some(rgb(0xeef0f3).into()));
                assert_eq!(formatted_background(tag, true), Some(rgb(0x34373c).into()));
            }
        })
        .unwrap();
    }

    #[test]
    fn figure_width_fits_the_column_and_preserves_aspect_ratio() {
        let column = px(600.);
        let screenshot = size(DevicePixels(2400), DevicePixels(1080));
        let thumbnail = size(DevicePixels(200), DevicePixels(100));
        assert_eq!(
            figure_size(screenshot, column, None),
            size(px(600.), px(270.))
        );
        assert_eq!(
            figure_size(thumbnail, column, None),
            size(px(200.), px(100.))
        );
        assert_eq!(
            figure_size(screenshot, column, Some(60)),
            size(px(360.), px(162.))
        );
        assert_eq!(
            figure_size(thumbnail, column, Some(100)),
            size(px(600.), px(300.))
        );
    }
}
