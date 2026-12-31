//! A sheet on pages: its texts, its grids and its charts, one after another.
//!
//! What is wider than a page is made smaller, as long as it can be read. Then the page is
//! turned, and after that the columns go on the next page, with the first ones again.
//! Everything is measured as on the screen, where a point is [`POINTS`] of a pixel.

use std::{borrow::Cow, collections::HashMap, ops::Range, sync::Arc};

use folio_format::{
    CellLine, Chart, Document, Fill, LineStyle, Page, Pattern, Resources, TextStyle,
};
use parley::Alignment;
use slide_format::{Outline, Shape};

use crate::{
    Diagnostic, PrintError, PrintLayout, Rect, SourceRange, chart, finish,
    pagination::{self, Block, Content, Flow, INK, Item, Pen, Unit},
    pdf, piece,
    projection::{self, Link},
    shape::{CellText, Shaped, Shaper},
    shaper,
    slides::over::{self, Over, OverPlace},
    turned_room,
};

const POINTS: f32 = 0.75;
/// A page is turned before its text is smaller than this part of the usual size.
const UPRIGHT: f32 = 0.75;
/// Smaller than this it cannot be read any more.
const LEAST: f32 = 0.66;
/// The size when the columns do not fit in any case.
const PARTED: f32 = 0.8;
/// Cells no higher than this part of a page are not divided between two.
const SHORT: f32 = 0.6;
/// White space at the sides of a cell, and over and under its text.
const PAD: f32 = 6.;
const PAD_Y: f32 = 4.;
const LINE_HEIGHT: f32 = 1.32;
/// Between two parts of a sheet, and between the name of one and its cells.
const GAP: f32 = 20.;
const NAME_GAP: f32 = 5.;
const NAME_SIZE: f32 = 13.;
/// What the name of a grid takes of a page, with some to spare.
const NAME_ROOM: f32 = 24.;
pub(crate) const HAIRLINE: [u8; 3] = [214, 219, 224];
const NAMES: [u8; 3] = [243, 245, 247];
const NO_SOURCE: SourceRange = SourceRange {
    part: None,
    bytes: 0..0,
};
/// No link leads to a grid.
const NOWHERE: usize = usize::MAX;

/// What stands in a sheet, from top to bottom.
pub enum SheetPart {
    Text(Document),
    Grid(SheetGrid),
    /// Charts side by side, in rows, with their name.
    Charts(Option<String>, Vec<Over>),
}

/// Cells in rows and columns.
#[derive(Debug, Default)]
pub struct SheetGrid {
    pub name: Option<String>,
    /// How wide the columns and how high the rows are. Hidden ones have no size.
    pub columns: Vec<f32>,
    pub rows: Vec<f32>,
    /// How many of the first ones are repeated on the other pages.
    pub first_rows: usize,
    pub first_columns: usize,
    /// Whether the first row has the names of the columns.
    pub has_names: bool,
    /// Whether there are thin lines between the cells.
    pub has_lines: bool,
    /// Those that show something, row after row.
    pub cells: Vec<SheetCell>,
    /// What lies on them, from the corner of the first one.
    pub things: Vec<Over>,
    pub fit: Option<SheetFit>,
    /// Whether the page lies on its long side, if someone says so.
    pub is_landscape: Option<bool>,
    /// The rows and the columns that start a page.
    pub starts: (Vec<usize>, Vec<usize>),
}

/// What gets as small as one page needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SheetFit {
    Width,
    Page,
}

/// A cell, or several joined ones. The first row and the first column are 0.
#[derive(Clone, Debug)]
pub struct SheetCell {
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
    pub text: String,
    /// In order, which of its words stand out.
    pub words: Vec<(Range<usize>, TextStyle)>,
    pub look: SheetLook,
    pub link: Option<String>,
    pub sign: Option<SheetSign>,
}

/// What a cell shows because of its number.
#[derive(Clone, Debug)]
pub enum SheetSign {
    /// A small chart in place of a text: each part with its points in a room of
    /// 1 by 1, whether it is a line, and its color.
    Chart {
        edge: f32,
        thickness: f32,
        parts: Vec<(Vec<(f32, f32)>, bool, [u8; 3])>,
    },
    /// From where to where it goes, of the width of the cell.
    Bar { color: [u8; 3], from: f32, to: f32 },
    /// Forms in a square of 1 by 1 with their colors, beside a text or in its place.
    Icon {
        align: SheetAlign,
        forms: Vec<(Vec<(f32, f32)>, [u8; 3])>,
    },
}

#[derive(Clone, Debug)]
pub struct SheetLook {
    pub family: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<[u8; 3]>,
    pub fill: Option<[u8; 3]>,
    pub align: SheetAlign,
    /// Whether a text that is too long goes over the empty cells beside it.
    pub flows: bool,
    /// 0 at the top, 1 at the bottom.
    pub vertical: f32,
    /// In degrees, with the hands of a clock.
    pub turn: f32,
    pub indent: f32,
    pub wrap: bool,
    /// Top, right, bottom and left.
    pub borders: [Option<SheetBorder>; 4],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SheetAlign {
    #[default]
    Left,
    Center,
    Right,
    /// Its lines reach both sides, except the last one.
    Justify,
    /// In the middle of this cell and the empty ones after it.
    Across,
}

#[derive(Clone, Copy, Debug)]
pub struct SheetBorder {
    pub style: LineStyle,
    pub color: [u8; 3],
}

#[derive(Debug)]
pub enum SheetMark {
    /// A form with how much of its colour is there.
    Fill {
        at: (f32, f32),
        outline: Outline,
        color: [u8; 3],
        opacity: f32,
    },
    /// A line through all of these places.
    Line {
        points: Vec<(f32, f32)>,
        color: [u8; 3],
        thickness: f32,
    },
    /// A text whose top is here, and its left side, its middle or its right side.
    Text {
        text: String,
        at: (f32, f32),
        size: f32,
        bold: bool,
        color: [u8; 3],
        align: SheetAlign,
    },
}

/// Lays out one sheet, on the paper of the folio.
pub fn layout_sheet(
    parts: &[SheetPart],
    resources: &dyn Resources,
) -> Result<PrintLayout, PrintError> {
    layout_among(parts, resources, None, Vec::new())
}

/// The same among other pages: how many come before it, and how many there are in all.
pub(crate) fn layout_among(
    parts: &[SheetPart],
    resources: &dyn Resources,
    numbering: Option<(usize, usize)>,
    links: Vec<projection::Link>,
) -> Result<PrintLayout, PrintError> {
    let none = folio_format::Fields::default();
    let fields = resources.fields().unwrap_or(&none);
    let mut shaper = shaper(fields);
    let mut diagnostics = Vec::new();
    let grids = parts.iter().filter_map(|part| match part {
        SheetPart::Grid(grid) => Some(grid),
        _ => None,
    });
    let grids: Vec<_> = grids.collect();
    let (page, scale) = fitting(&grids, [fields.page(false), fields.page(true)]);

    let empty = folio_format::parse("");
    let texts = parts.iter().filter_map(|part| match part {
        SheetPart::Text(document) => Some(document),
        _ => None,
    });
    let mut documents: Vec<_> = texts.map(|document| (None, document)).collect();
    if documents.is_empty() {
        documents.push((None, &empty));
    }
    let pieces: Vec<_> = documents
        .iter()
        .map(|(_, document)| piece(None, document, page, None, &shaper))
        .collect();
    let mut projection = projection::project(
        &pieces,
        fields,
        resources,
        &mut shaper,
        &mut diagnostics,
        links,
        Default::default(),
    );
    let mut texts = std::mem::take(&mut projection.sections).into_iter();
    let mut drawer = Drawer {
        shaper: &mut shaper,
        diagnostics: &mut diagnostics,
        links: &mut projection.links,
        resources,
        page,
        scale,
        blocks: Vec::new(),
    };
    for part in parts {
        drawer.gap();
        match part {
            SheetPart::Text(_) => {
                let text = texts.next().expect("each text was projected");
                drawer.blocks.extend(text.blocks);
            }
            SheetPart::Grid(grid) => drawer.grid(grid),
            SheetPart::Charts(name, charts) => drawer.charts(name.as_deref(), charts),
        }
    }
    projection.sections = vec![projection::Section {
        page,
        cover: None,
        is_printed: true,
        blocks: drawer.blocks,
    }];
    finish(
        projection,
        &pieces,
        (&documents, &crate::numbers::Written::new()),
        fields,
        resources,
        shaper,
        diagnostics,
        &[],
        numbering,
    )
}

/// The page, upright or turned, on which these fit best, and how much smaller they are.
fn fitting(grids: &[&SheetGrid], [upright, turned]: [Page; 2]) -> (Page, f32) {
    let said = grids.iter().find_map(|grid| grid.is_landscape);
    let wide = |grid: &SheetGrid| grid.columns.iter().sum::<f32>() * POINTS;
    let part = |page: Page, grid: &SheetGrid| {
        let across = page.text_width() / wide(grid).max(1.);
        if grid.fit != Some(SheetFit::Page) {
            return across.min(1.);
        }
        let name = grid.name.as_ref().map_or(0., |_| NAME_ROOM);
        let high = grid.rows.iter().sum::<f32>() * POINTS;
        let down = (page.text_height() - name - 2.) / high.max(1.);
        across.min(down).min(1.)
    };
    // Those that someone wants on one page decide, however small they get.
    let fitted: Vec<_> = grids.iter().filter(|grid| grid.fit.is_some()).collect();
    let part = |page: Page| match fitted.is_empty() {
        true => grids.iter().map(|grid| part(page, grid)).fold(1., f32::min),
        false => fitted
            .iter()
            .map(|grid| part(page, grid))
            .fold(1., f32::min),
    };
    let is_turned = said.unwrap_or_else(|| {
        let upright = part(upright);
        upright < UPRIGHT && (fitted.is_empty() || upright < part(turned))
    });
    let page = if is_turned { turned } else { upright };
    let part = part(page);
    let is_readable = part >= LEAST || !fitted.is_empty();
    (page, if is_readable { part } else { PARTED })
}

struct Drawer<'a> {
    shaper: &'a mut Shaper,
    diagnostics: &'a mut Vec<Diagnostic>,
    links: &'a mut Vec<Link>,
    resources: &'a dyn Resources,
    page: Page,
    scale: f32,
    blocks: Vec<Block>,
}

impl Drawer<'_> {
    /// Some room after what is there, which the end of a page needs not have.
    fn gap(&mut self) {
        let last = self.blocks.last_mut();
        if let Some(unit) = last.and_then(|block| block.units.last_mut()) {
            unit.space_below += GAP * POINTS;
        }
    }

    fn push(&mut self, flow: Flow, units: Vec<Unit>) {
        self.blocks.push(Block {
            index: NOWHERE,
            flow,
            units,
            frame: None,
        });
    }

    fn unit(&self, scale: f32) -> Unit {
        let mut unit = Unit::new(0., NO_SOURCE);
        unit.scale = scale;
        unit
    }

    fn name(&mut self, name: &str) {
        let look = CellText {
            family: "Inter",
            size: NAME_SIZE,
            line_height: NAME_SIZE * LINE_HEIGHT,
            alignment: Alignment::Start,
            style: TextStyle {
                bold: true,
                ..TextStyle::default()
            },
            link: None,
        };
        let width = self.page.text_width() / POINTS;
        let text = Arc::new(self.shaper.cell(name, look, Some(width), self.diagnostics));
        let mut unit = self.unit(POINTS);
        unit.paragraph(text, 0., 0., INK);
        unit.space_below = NAME_GAP * POINTS;
        let flow = Flow::Text {
            heading: true,
            leads: false,
        };
        self.push(flow, vec![unit]);
    }

    /// Each row of them is on one page.
    fn charts(&mut self, name: Option<&str>, charts: &[Over]) {
        if let Some(name) = name {
            self.name(name);
        }
        let place = |chart: &Over| chart.place.rect();
        let ends = charts.iter().map(place);
        let width = ends.fold(1., |width: f32, at| width.max(at.left + at.width));
        let scale = (self.page.text_width() / width).min(1.) * POINTS;
        for (index, row) in charts
            .chunk_by(|a, b| place(a).top == place(b).top)
            .enumerate()
        {
            if index > 0 {
                self.gap();
            }
            let heights = row.iter().map(|chart| place(chart).height);
            let height = heights.fold(1., f32::max) / POINTS;
            let mut unit = self.unit(scale.min(self.page.text_height() * 0.9 / height));
            unit.height = height;
            let top = place(&row[0]).top / POINTS;
            for item in self.things(row).into_iter().flat_map(|thing| thing.items) {
                unit.push(Item {
                    y: item.y - top,
                    ..item
                });
            }
            self.push(Flow::Atom, vec![unit]);
        }
    }

    fn grid(&mut self, grid: &SheetGrid) {
        if let Some(name) = &grid.name {
            self.name(name);
        }
        let first_rows = grid.first_rows.min(grid.rows.len());
        let things = self.things(&grid.things);
        let groups = groups(
            grid,
            &things,
            self.page.text_height() / (self.scale * POINTS),
        );
        let by_row = by_row(grid);
        for (index, columns) in self.strips(grid).into_iter().enumerate() {
            if index > 0 {
                self.push(Flow::Break, Vec::new());
            }
            let edges = edges(columns.iter().map(|column| grid.columns[*column]));
            let width = edges.last().copied().unwrap_or_default();
            // One column can be wider than the page by itself.
            let scale = (self.scale * POINTS).min(self.page.text_width() / width.max(1.));
            let height = |rows: &Range<usize>| grid.rows[rows.clone()].iter().sum::<f32>() * scale;
            // Names that take most of the page are not repeated.
            let headers = groups.iter().take_while(|rows| rows.end <= first_rows);
            let mut headers = headers.count();
            let mut taken: f32 = groups[..headers].iter().map(&height).sum();
            if taken > self.page.text_height() / 3. {
                (headers, taken) = (0, 0.);
            }
            let room = self.page.text_height() - taken - 1.;
            // Where someone starts a page, after the names.
            let starts = grid.starts.0.iter();
            let starts = starts.map(|row| groups.partition_point(|rows| rows.end <= *row));
            let starts = starts.filter(|at| *at > headers && grid.fit != Some(SheetFit::Page));
            let ends: Vec<_> = starts.chain([groups.len()]).collect();
            let mut from = 0;
            for end in ends {
                let again = if from > 0 { 0..headers } else { 0..0 };
                if from >= end {
                    continue;
                }
                if from > 0 {
                    self.push(Flow::Break, Vec::new());
                }
                let mut units = Vec::new();
                for rows in groups[again].iter().chain(&groups[from..end]) {
                    let mut unit = self.unit(scale.min(scale * room / height(rows).max(1.)));
                    let strip = Strip {
                        grid,
                        columns: &columns,
                        edges: &edges,
                        by_row: &by_row,
                        rows: rows.clone(),
                        is_first: units.is_empty(),
                    };
                    self.rows(&strip, &mut unit);
                    strip.put(&things, &mut unit);
                    units.push(unit);
                }
                from = end;
                // One that is not long stays on one page.
                let height: f32 = units.iter().map(|unit| unit.height * unit.scale).sum();
                let is_short = height <= self.page.text_height() * SHORT;
                let is_whole = is_short || grid.fit == Some(SheetFit::Page);
                let together = if is_whole { units.len() } else { headers + 1 };
                self.push(Flow::Grid { headers, together }, units);
            }
        }
    }

    /// What lies on the cells, measured as they are.
    fn things(&mut self, things: &[Over]) -> Vec<Lying> {
        if things.is_empty() {
            return Vec::new();
        }
        let links = std::mem::take(self.links);
        let count = links.len();
        let drawn = match over::draw(things, self.resources, links) {
            Ok(drawn) => drawn,
            Err(_) => {
                self.links.truncate(count);
                return Vec::new();
            }
        };
        *self.links = drawn.links;
        self.diagnostics.extend(drawn.diagnostics);
        let things = things.iter().zip(drawn.items);
        things
            .map(|(over, mut items)| {
                for item in &mut items {
                    item.x /= POINTS;
                    item.y /= POINTS;
                    item.scale /= POINTS;
                }
                let rect = turned_room(over.place.rect(), Over::turn_of(&over.thing));
                // With half of a thick line.
                let more = match over.place {
                    OverPlace::Room(_) => 4.,
                    OverPlace::Line(_) => 12.,
                };
                Lying {
                    items,
                    rect: Rect {
                        left: rect.left / POINTS - more,
                        top: rect.top / POINTS - more,
                        width: rect.width / POINTS + 2. * more,
                        height: rect.height / POINTS + 2. * more,
                    },
                }
            })
            .collect()
    }

    /// The columns that go on one page, and on the next ones.
    fn strips(&self, grid: &SheetGrid) -> Vec<Vec<usize>> {
        let room = self.page.text_width() / (self.scale * POINTS) + 0.5;
        let shown: Vec<_> = (0..grid.columns.len())
            .filter(|column| grid.columns[*column] > 0.)
            .collect();
        let width = |columns: &[usize]| -> f32 { columns.iter().map(|at| grid.columns[*at]).sum() };
        let starts = |column: usize| grid.starts.1.contains(&column);
        if grid.fit.is_some() || width(&shown) <= room && !shown.iter().any(|at| starts(*at)) {
            return vec![shown];
        }
        // With nothing fixed the first column says what a row is.
        let fixed = shown.partition_point(|column| *column < grid.first_columns.max(1));
        let (fixed, rest) = shown.split_at(fixed);
        let fixed = if width(fixed) > room / 2. { &[] } else { fixed };
        let rest = if fixed.is_empty() { &shown[..] } else { rest };
        // Joined cells stay on one page, if they fit in one.
        let is_cut = |column: usize| {
            grid.cells.iter().any(|cell| {
                cell.columns > 1 && cell.column < column && column < cell.column + cell.columns
            })
        };
        let mut strips = Vec::new();
        let mut from = 0;
        while from < rest.len() {
            let mut to = from + 1;
            while to < rest.len()
                && !starts(rest[to])
                && width(fixed) + width(&rest[from..=to]) <= room
            {
                to += 1;
            }
            let whole = (from + 1..=to).rev().find(|to| {
                rest.get(*to)
                    .is_none_or(|column| starts(*column) || !is_cut(*column))
            });
            let to = whole.unwrap_or(to);
            strips.push([fixed, &rest[from..to]].concat());
            from = to;
        }
        strips
    }

    fn text(&mut self, cell: &SheetCell, size: f32, width: Option<f32>) -> Shaped {
        let link = cell.link.as_ref().map(|uri| {
            self.links.push(Link::Uri(uri.clone()));
            self.links.len() - 1
        });
        text(cell, size, width, link, self.shaper, self.diagnostics)
    }

    /// Draws some rows that stay together.
    fn rows(&mut self, strip: &Strip<'_>, unit: &mut Unit) {
        let grid = strip.grid;
        let heights = edges(grid.rows[strip.rows.clone()].iter().copied());
        unit.height = heights.last().copied().unwrap_or_default();
        let top = |row: usize| heights[row - strip.rows.start];
        let cells = || strip.rows.clone().flat_map(|row| strip.cells(row));
        let room = |cell: &SheetCell| {
            let (left, right) = strip.span(cell.column..cell.column + cell.columns)?;
            let last = (cell.row + cell.rows).min(strip.rows.end);
            Some([left, top(cell.row), right - left, top(last) - top(cell.row)])
        };
        if grid.has_names && strip.rows.start == 0 {
            let width = strip.edges.last().copied().unwrap_or_default();
            unit.fill(NAMES, 0., 0., width, heights[1]);
        }
        for cell in cells() {
            if let (Some(color), Some([x, y, width, height])) = (cell.look.fill, room(cell)) {
                unit.fill(color, x, y, width, height);
            }
        }
        if grid.has_lines {
            self.hairlines(strip, &heights, unit);
        }
        for cell in cells() {
            if let (Some(sign), Some(room)) = (&cell.sign, room(cell)) {
                put_sign(sign, &cell.look, room, unit);
            }
        }
        for cell in cells() {
            let Some([x, y, width, height]) = room(cell) else {
                continue;
            };
            let [first, right, last, left] = cell.look.borders;
            for (border, at, length, down) in [
                (first, (x, y), width, false),
                (right, (x + width, y), height, true),
                (last, (x, y + height), width, false),
                (left, (x, y), height, true),
            ] {
                let Some(border) = border else { continue };
                let line = CellLine {
                    style: border.style,
                    color: None,
                };
                for [x, y, width, height] in line.parts(at, length, down) {
                    let height_now = unit.height;
                    unit.fill(border.color, x, y, width, height);
                    unit.height = height_now;
                }
            }
        }
        for cell in cells().filter(|cell| !cell.text.is_empty()) {
            if let Some(room) = room(cell) {
                self.words(strip, cell, room, unit);
            }
        }
        unit.height = heights.last().copied().unwrap_or_default();
    }

    /// The thin lines where a cell has no colour, and around the grid.
    fn hairlines(&self, strip: &Strip<'_>, heights: &[f32], unit: &mut Unit) {
        let thin = 1.;
        let height = unit.height;
        let columns = strip.columns.len();
        for (at, row) in strip.rows.clone().enumerate() {
            let (y, bottom) = (heights[at], heights[at + 1]);
            if bottom <= y {
                continue;
            }
            for (place, column) in strip.columns.iter().enumerate() {
                let cell = strip.over(row, *column);
                let is_filled = cell.is_some_and(|cell| cell.look.fill.is_some());
                if is_filled && place + 1 < columns {
                    continue;
                }
                let (left, right) = (strip.edges[place], strip.edges[place + 1]);
                let ends_right = cell.is_none_or(|cell| cell.column + cell.columns == column + 1);
                let ends_below = cell.is_none_or(|cell| cell.row + cell.rows == row + 1);
                if ends_right {
                    unit.fill(HAIRLINE, right - thin / 2., y, thin, bottom - y);
                }
                if ends_below && !is_filled {
                    unit.fill(HAIRLINE, left, bottom - thin / 2., right - left, thin);
                }
            }
            unit.fill(HAIRLINE, -thin / 2., y, thin, bottom - y);
        }
        if strip.is_first {
            let width = strip.edges.last().copied().unwrap_or_default();
            unit.fill(HAIRLINE, 0., -thin / 2., width, thin);
        }
        unit.height = height;
    }

    /// A text that goes up or down. A slanted one goes over the cells beside it, as those are
    /// slanted too.
    fn turned(&mut self, cell: &SheetCell, [x, y, width, height]: [f32; 4], unit: &mut Unit) {
        let look = &cell.look;
        let text = self.text(cell, look.size, Some(height - 2. * PAD_Y));
        let (wide, tall) = turned_size(&text, look);
        let left = match turned_align(look, width - 2. * PAD, wide) {
            SheetAlign::Left | SheetAlign::Justify => x + PAD + look.indent,
            SheetAlign::Right => x + width - PAD - look.indent - wide,
            SheetAlign::Center | SheetAlign::Across => x + (width - wide) / 2.,
        };
        let top = y + turned_top(look, height, tall, PAD_Y);
        let (mut from, mut to) = (x, x + width);
        if !is_upright(look.turn) {
            (from, to) = (from.min(left), to.max(left + wide));
        }
        let is_cut = left < from - 0.5 || left + wide > to + 0.5 || tall > height + 0.5;
        if is_cut {
            let outline = Shape::Rectangle.outline(to - from, height, None);
            unit.add(Content::Cut(outline), from, y, 0.);
        }
        put_turned(text, look, (left + wide / 2., top + tall / 2.), unit);
        if is_cut {
            unit.add(Content::End, 0., 0., 0.);
        }
    }

    /// The text of a cell, which can go over the empty ones beside it.
    fn words(
        &mut self,
        strip: &Strip<'_>,
        cell: &SheetCell,
        [x, y, width, height]: [f32; 4],
        unit: &mut Unit,
    ) {
        let look = &cell.look;
        if look.turn != 0. {
            self.turned(cell, [x, y, width, height], unit);
            return;
        }
        let inside = (width - 2. * PAD - look.indent).max(1.);
        let mut text = self.text(cell, look.size, look.wrap.then_some(inside));
        let mut needed = width_of(&text);
        if !look.flows && !look.wrap && needed > inside + PAD {
            // A number is never cut.
            let size = look.size * (inside + PAD) / needed;
            text = self.text(cell, size, None);
            needed = width_of(&text);
        }
        let (mut left, mut right) = (x, x + width);
        let mut align = look.align;
        if align == SheetAlign::Across {
            right = strip.free(cell, true, f32::INFINITY, |next| {
                next.look.align == SheetAlign::Across
            });
            align = SheetAlign::Center;
        } else if look.flows && needed + 2. * PAD > width {
            let extra = needed + 2. * PAD + look.indent - width;
            let (before, after) = match align {
                SheetAlign::Left | SheetAlign::Justify => (0., extra),
                SheetAlign::Right => (extra, 0.),
                SheetAlign::Center | SheetAlign::Across => (extra / 2., extra / 2.),
            };
            if after > 0. {
                right = strip.free(cell, true, x + width + after, |_| true);
            }
            if before > 0. {
                left = strip.free(cell, false, x - before, |_| true);
            }
        }
        // It stands in its own cell, and only goes over the others.
        let (from, to) = match look.align {
            SheetAlign::Across => (left, right),
            _ => (x, x + width),
        };
        let words = match align {
            _ if look.wrap => from + PAD + look.indent,
            SheetAlign::Right => to - PAD - look.indent - needed,
            SheetAlign::Center | SheetAlign::Across => (from + to - needed) / 2.,
            SheetAlign::Left | SheetAlign::Justify => from + PAD + look.indent,
        };
        let tall: f32 = text.lines.iter().map(|line| line.bounds.height).sum();
        let free = (height - tall).max(0.);
        let edge = (free / 2.).min(PAD_Y);
        let mut down = y + edge + (free - edge * 2.) * look.vertical;
        let is_cut = words < left - 0.5 || words + needed > right + 0.5 || tall > height + 0.5;
        if is_cut {
            let outline = Shape::Rectangle.outline(right - left, height, None);
            unit.add(Content::Cut(outline), left, y, 0.);
        }
        let text = Arc::new(text);
        let own = text.lines.first().map_or(0., |line| line.bounds.left);
        for (index, line) in text.lines.iter().enumerate() {
            // One line has its place already.
            let x = if look.wrap { words } else { words - own };
            unit.line(Arc::clone(&text), index, x, down, look.color.unwrap_or(INK));
            down += line.bounds.height;
        }
        if is_cut {
            unit.add(Content::End, 0., 0., 0.);
        }
    }
}

fn text(
    cell: &SheetCell,
    size: f32,
    width: Option<f32>,
    link: Option<usize>,
    shaper: &mut Shaper,
    diagnostics: &mut Vec<Diagnostic>,
) -> Shaped {
    let look = &cell.look;
    let own = TextStyle {
        bold: look.bold,
        italic: look.italic,
        underline: look.underline,
        strike: look.strike,
        ..TextStyle::default()
    };
    let mut words = Vec::new();
    let mut at = 0;
    for (range, style) in &cell.words {
        words.push((Cow::from(&cell.text[at..range.start]), own));
        let style = TextStyle {
            bold: own.bold || style.bold,
            italic: own.italic || style.italic,
            underline: own.underline || style.underline,
            strike: own.strike || style.strike,
            ..*style
        };
        words.push((Cow::from(&cell.text[range.clone()]), style));
        at = range.end;
    }
    words.push((Cow::from(&cell.text[at..]), own));
    let mut width = width;
    let mut alignment = match look.align {
        SheetAlign::Left => Alignment::Left,
        SheetAlign::Justify => Alignment::Justify,
        SheetAlign::Right => Alignment::Right,
        SheetAlign::Center | SheetAlign::Across => Alignment::Center,
    };
    if look.turn != 0. {
        if !look.wrap || !is_upright(look.turn) {
            for (words, _) in &mut words {
                *words = words.replace("\r\n", " ").replace(['\n', '\r'], " ").into();
            }
            width = None;
        }
        // Its lines start above or below.
        let from_start = match look.turn > 0. {
            true => look.vertical,
            false => 1. - look.vertical,
        };
        alignment = match from_start {
            0. => Alignment::Left,
            1. => Alignment::Right,
            _ => Alignment::Center,
        };
    }
    let look = CellText {
        family: &look.family,
        size,
        line_height: (size * LINE_HEIGHT).round(),
        alignment,
        style: own,
        link,
    };
    let words: Vec<_> = words
        .iter()
        .map(|(text, style)| (&**text, *style))
        .collect();
    shaper.cell_of(&words, look, width, diagnostics)
}

/// Whether it stands in its own cell only.
pub fn is_upright(turn: f32) -> bool {
    turn.abs() == 90.
}

fn width_and_height(text: &Shaped, look: &SheetLook) -> (f32, f32) {
    let widths = text.lines.iter().map(|line| line.bounds.width);
    let width = match look.wrap {
        true => widths.fold(0., f32::max),
        false => width_of(text),
    };
    (
        width,
        text.lines.iter().map(|line| line.bounds.height).sum(),
    )
}

/// The side of its cell where a turned text stands. Of too many lines the first ones are seen.
pub fn turned_align(look: &SheetLook, room: f32, wide: f32) -> SheetAlign {
    match is_upright(look.turn) && wide > room {
        true if look.turn < 0. => SheetAlign::Left,
        true => SheetAlign::Right,
        false => look.align,
    }
}

/// Where a turned text starts in the height of its cell. Of a long one the beginning is seen.
pub fn turned_top(look: &SheetLook, height: f32, tall: f32, pad: f32) -> f32 {
    let free = height - tall;
    if free < 0. {
        return if look.turn < 0. { free - pad } else { pad };
    }
    let pad = (free / 2.).min(pad);
    pad + (free - pad * 2.) * look.vertical
}

/// The room that a turned text takes.
fn turned_size(text: &Shaped, look: &SheetLook) -> (f32, f32) {
    let (width, height) = width_and_height(text, look);
    let room = turned_room(
        Rect {
            left: 0.,
            top: 0.,
            width,
            height,
        },
        look.turn,
    );
    (room.width, room.height)
}

/// Draws it around its middle.
fn put_turned(text: Shaped, look: &SheetLook, middle: (f32, f32), unit: &mut Unit) {
    let (width, height) = width_and_height(&text, look);
    let first = text.lines.iter().map(|line| line.bounds.left);
    let first = first.fold(f32::INFINITY, f32::min);
    unit.add(Content::Turned(look.turn), middle.0, middle.1, 0.);
    let mut down = middle.1 - height / 2.;
    let left = middle.0 - width / 2. - first;
    let text = Arc::new(text);
    for (index, line) in text.lines.iter().enumerate() {
        unit.line(
            Arc::clone(&text),
            index,
            left,
            down,
            look.color.unwrap_or(INK),
        );
        down += line.bounds.height;
    }
    unit.add(Content::End, 0., 0., 0.);
}

/// A picture of the turned text of a cell, clear where nothing is, and the size of that in the
/// measures of the cell. In one that wraps, the lines are at most `along`.
pub fn paint_turned(
    cell: &SheetCell,
    along: f32,
    scale: f32,
) -> Result<(image::RgbaImage, (f32, f32)), PrintError> {
    let fields = folio_format::Fields::default();
    let mut shaper = shaper(&fields);
    let size = cell.look.size;
    let width = cell.look.wrap.then_some(along);
    let text = text(cell, size, width, None, &mut shaper, &mut Vec::new());
    let (wide, tall) = turned_size(&text, &cell.look);
    // Whole, as its dots are those of the screen.
    let whole = |side: f32| ((side * scale).ceil() / scale).max(1.);
    let size = (whole(wide), whole(tall));
    let mut unit = Unit::new(0., NO_SOURCE);
    put_turned(text, &cell.look, (size.0 / 2., size.1 / 2.), &mut unit);
    let mut page = pagination::Page::default();
    (page.setup.width, page.setup.height) = size;
    page.items = unit.items().to_vec();
    let mut print = PrintLayout::new(None, Vec::new());
    print.pages.push(page);
    print.running.push(Default::default());
    Ok((pdf::rasterize_clear(&print, 0, scale)?, size))
}

fn put_sign(sign: &SheetSign, look: &SheetLook, [x, y, width, height]: [f32; 4], unit: &mut Unit) {
    match sign {
        SheetSign::Chart {
            edge,
            thickness,
            parts,
        } => {
            let (wide, high) = (width - edge * 2., height - edge * 2.);
            for (points, is_line, color) in parts {
                let mut points = points.iter().map(|(x, y)| (x * wide, y * high));
                let Some(start) = points.next() else { continue };
                let shape = Content::Shape {
                    outline: Outline {
                        start,
                        steps: points.map(slide_format::Step::Line).collect(),
                        is_open: *is_line,
                    },
                    fill: (!is_line).then_some(Fill::plain(*color, 1.)),
                    border: is_line.then_some(Pen {
                        color: *color,
                        thickness: *thickness,
                        dash: Pattern::Solid,
                    }),
                };
                unit.add(shape, x + edge, y + edge, 0.);
            }
        }
        SheetSign::Bar { color, from, to } => {
            let room = width - 4.;
            let (left, long) = (x + 2. + room * from, room * (to - from));
            unit.fill(*color, left, y + 2., long, height - 4.);
        }
        SheetSign::Icon { align, forms } => {
            let side = look.size * 0.95;
            let free = (height - side).max(0.);
            let edge = (free / 2.).min(PAD_Y + 1.);
            let down = y + edge + (free - edge * 2.) * look.vertical;
            let across = match align {
                SheetAlign::Right => width - PAD - side,
                SheetAlign::Center | SheetAlign::Across => (width - side) / 2.,
                _ => PAD,
            };
            for (form, color) in forms {
                let mut points = form.iter().map(|(x, y)| (x * side, y * side));
                let Some(start) = points.next() else { continue };
                let outline = Outline {
                    start,
                    steps: points.map(slide_format::Step::Line).collect(),
                    is_open: false,
                };
                let shape = Content::Shape {
                    outline,
                    fill: Some(Fill::plain(*color, 1.)),
                    border: None,
                };
                unit.add(shape, x + across, down, 0.);
            }
        }
    }
}

/// Some rows of the columns that are on one page.
struct Strip<'a> {
    grid: &'a SheetGrid,
    columns: &'a [usize],
    edges: &'a [f32],
    by_row: &'a [Range<usize>],
    rows: Range<usize>,
    is_first: bool,
}

impl<'a> Strip<'a> {
    fn cells(&self, row: usize) -> &'a [SheetCell] {
        &self.grid.cells[self.by_row[row].clone()]
    }

    /// Draws what lies on these rows, as far as it does.
    fn put(&self, things: &[Lying], unit: &mut Unit) {
        let height = unit.height;
        let top: f32 = self.grid.rows[..self.rows.start].iter().sum();
        // The columns that are on every page, and the others.
        let gap = |pair: &[usize]| {
            let between = &self.grid.columns[pair[0] + 1..pair[1]];
            between.iter().any(|width| *width > 0.)
        };
        let second = self.columns.windows(2).position(gap).map(|at| at + 1);
        let parts = match second {
            Some(second) => vec![0..second, second..self.columns.len()],
            None => vec![0..self.columns.len()],
        };
        for part in parts.into_iter().filter(|part| !part.is_empty()) {
            let left: f32 = self.grid.columns[..self.columns[part.start]].iter().sum();
            let (from, to) = (self.edges[part.start], self.edges[part.end]);
            let room = Rect {
                left,
                top,
                width: to - from,
                height,
            };
            for thing in things.iter().filter(|thing| meet(thing.rect, room)) {
                // Past the last column and the last row nothing is in the way.
                let is_last =
                    |line: usize, sizes: &[f32]| sizes[line..].iter().all(|size| *size <= 0.);
                let is_inside = thing.rect.left >= room.left
                    && thing.rect.top >= room.top
                    && (thing.rect.left + thing.rect.width <= room.left + room.width
                        || is_last(self.columns[part.end - 1] + 1, &self.grid.columns))
                    && (thing.rect.top + thing.rect.height <= room.top + room.height
                        || is_last(self.rows.end, &self.grid.rows));
                if !is_inside {
                    let outline = Shape::Rectangle.outline(room.width, room.height, None);
                    unit.add(Content::Cut(outline), from, 0., 0.);
                }
                for item in &thing.items {
                    unit.push(Item {
                        x: item.x - left + from,
                        y: item.y - top,
                        ..item.clone()
                    });
                }
                if !is_inside {
                    unit.add(Content::End, 0., 0., 0.);
                }
            }
        }
        unit.height = height;
    }

    /// Where some columns are, as far as they are on this page.
    fn span(&self, columns: Range<usize>) -> Option<(f32, f32)> {
        let from = self.columns.partition_point(|at| *at < columns.start);
        let to = self.columns.partition_point(|at| *at < columns.end);
        (from < to).then(|| (self.edges[from], self.edges[to]))
    }

    /// The cell that covers this place.
    fn over(&self, row: usize, column: usize) -> Option<&'a SheetCell> {
        self.rows.clone().find_map(|first| {
            let mut cells = self.cells(first).iter();
            cells.find(|cell| {
                (cell.row..cell.row + cell.rows).contains(&row)
                    && (cell.column..cell.column + cell.columns).contains(&column)
            })
        })
    }

    /// How far the empty cells beside this one go, up to a place.
    fn free(
        &self,
        cell: &SheetCell,
        forward: bool,
        until: f32,
        counts: impl Fn(&SheetCell) -> bool,
    ) -> f32 {
        let first = self.columns.partition_point(|at| *at < cell.column);
        let last = self
            .columns
            .partition_point(|at| *at < cell.column + cell.columns);
        let is_free = |place: usize| match self.over(cell.row, self.columns[place]) {
            Some(next) => {
                next.text.is_empty() && next.rows == 1 && next.columns == 1 && counts(next)
            }
            None => cell.look.align != SheetAlign::Across,
        };
        if forward {
            let mut place = last;
            while place < self.columns.len() && self.edges[place] < until && is_free(place) {
                place += 1;
            }
            // Past the last column nothing is in the way.
            return self.edges[place];
        }
        let mut place = first;
        while place > 0 && self.edges[place] > until && is_free(place - 1) {
            place -= 1;
        }
        self.edges[place]
    }
}

/// Something on the cells of a grid, measured as they are.
struct Lying {
    items: Vec<Item>,
    /// All that it can take.
    rect: Rect,
}

fn meet(a: Rect, b: Rect) -> bool {
    a.left < b.left + b.width
        && b.left < a.left + a.width
        && a.top < b.top + b.height
        && b.top < a.top + a.height
}

fn width_of(text: &Shaped) -> f32 {
    let widths = text.lines.iter().map(|line| line.bounds.width);
    widths.fold(0., f32::max)
}

/// Where each one starts, and where the last one ends.
fn edges(sizes: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut at = 0.;
    let ends = sizes.map(|size| {
        at += size;
        at
    });
    std::iter::once(0.).chain(ends).collect()
}

/// Which cells each row has.
fn by_row(grid: &SheetGrid) -> Vec<Range<usize>> {
    let mut end = 0;
    (0..grid.rows.len())
        .map(|row| {
            let start = end;
            end += grid.cells[start..].partition_point(|cell| cell.row <= row);
            start..end
        })
        .collect()
}

/// The rows that joined cells keep together, and what lies on them if a page has room for it,
/// without those that are hidden.
fn groups(grid: &SheetGrid, things: &[Lying], page: f32) -> Vec<Range<usize>> {
    let mut ends: HashMap<usize, usize> = HashMap::new();
    let tops = edges(grid.rows.iter().copied());
    let row_at = |y: f32| tops.partition_point(|top| *top <= y).saturating_sub(1);
    let lying = things.iter().map(|thing| {
        let last = row_at(thing.rect.top + thing.rect.height) + 1;
        (row_at(thing.rect.top.max(0.)), last.min(grid.rows.len()))
    });
    let lying: Vec<_> = lying.collect();
    for cell in grid.cells.iter().filter(|cell| cell.rows > 1) {
        let end = ends.entry(cell.row).or_default();
        *end = (*end).max((cell.row + cell.rows).min(grid.rows.len()));
    }
    let mut groups = Vec::new();
    let mut row = 0;
    while row < grid.rows.len() {
        let (start, mut end) = (row, row + 1);
        while row < end {
            end = end.max(ends.get(&row).copied().unwrap_or(0));
            for (_, last) in lying.iter().filter(|(first, _)| *first == row) {
                if tops[*last] - tops[start] < page * 0.9 {
                    end = end.max(*last);
                }
            }
            row += 1;
        }
        if grid.rows[start..end].iter().any(|height| *height > 0.) {
            groups.push(start..end);
        }
    }
    groups
}

fn chart_text<'a>(family: &'a str, size: f32, bold: bool) -> CellText<'a> {
    CellText {
        family,
        size,
        line_height: size,
        alignment: Alignment::Start,
        style: TextStyle {
            bold,
            ..TextStyle::default()
        },
        link: None,
    }
}

/// The marks of a chart, measured in the font that it gets on paper.
pub(crate) fn marks_of(
    chart: &Chart,
    family: &str,
    size: (f32, f32),
    zoom: f32,
    colors: chart::Colors,
    shaper: &mut Shaper,
    diagnostics: &mut Vec<Diagnostic>,
) -> chart::Marks {
    chart::marks(chart, size, zoom, colors, &mut |text, size| {
        width_of(&shaper.cell(text, chart_text(family, size, false), None, diagnostics))
    })
}

/// What a page has for each mark, and its place.
pub(crate) fn items(
    marks: &[SheetMark],
    family: &str,
    shaper: &mut Shaper,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<(Content, f32, f32)> {
    let mut items = Vec::new();
    for mark in marks {
        match mark {
            SheetMark::Fill {
                at,
                outline,
                color,
                opacity,
            } => {
                let shape = Content::Shape {
                    outline: outline.clone(),
                    fill: Some(Fill::plain(*color, *opacity)),
                    border: None,
                };
                items.push((shape, at.0, at.1));
            }
            SheetMark::Line {
                points,
                color,
                thickness,
            } => {
                let Some((first, rest)) = points.split_first() else {
                    continue;
                };
                let shape = Content::Shape {
                    outline: Outline {
                        start: *first,
                        steps: rest
                            .iter()
                            .map(|at| slide_format::Step::Line(*at))
                            .collect(),
                        is_open: true,
                    },
                    fill: None,
                    border: Some(Pen {
                        color: *color,
                        thickness: *thickness,
                        dash: Pattern::Solid,
                    }),
                };
                items.push((shape, 0., 0.));
            }
            SheetMark::Text {
                text,
                at,
                size,
                bold,
                color,
                align,
            } => {
                let look = chart_text(family, *size, *bold);
                let text = shaper.cell(text, look, None, diagnostics);
                let width = width_of(&text);
                let x = match align {
                    SheetAlign::Left | SheetAlign::Justify => at.0,
                    SheetAlign::Right => at.0 - width,
                    SheetAlign::Center | SheetAlign::Across => at.0 - width / 2.,
                };
                let text = Content::Text {
                    paragraph: Arc::new(text),
                    line: 0,
                    color: *color,
                };
                items.push((text, x, at.1));
            }
        }
    }
    items
}
