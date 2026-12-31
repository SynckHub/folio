use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
    sync::Arc,
};

use folio_format::{
    CellLine, ContentsEntry, Cover, LineLook, Page as Setup, RunningPages, TabFill,
    VerticalAlignment,
    table::{RowLines, alike},
};
use parley::PositionedLayoutItem;

use crate::{
    Diagnostic, DiagnosticKind, PageOverflow, PrintError, Rect, SourceRange, TextLine,
    numbers::Row,
    pictures::Picture,
    projection::{Projection, Section},
    shape::{Shaped, Shaper},
};

const NOTE_RULE_GAP: f32 = 8.;
pub(crate) const NOTE_GAP: f32 = 3.;
/// The room between a text and the notes that come after it.
const NOTES_ABOVE: f32 = 18.;

/// The short line above the footnotes of a column this wide.
fn note_rule(x: f32, y: f32, width: f32) -> Item {
    Item {
        x,
        y,
        scale: 1.,
        content: Content::Fill {
            color: RULE,
            width: width / 4.,
            height: 0.5,
        },
    }
}
const EPSILON: f32 = 0.001;
pub(crate) const INK: [u8; 3] = [32, 34, 37];
pub(crate) const MUTED: [u8; 3] = [91, 98, 109];
const RULE: [u8; 3] = [117, 121, 127];
/// How far the lines at the sides of a text stand from it, and those above and below it.
const FRAME_SIDE: f32 = 4.;
const FRAME_ROOM: f32 = 1.;
const TABLE_TINT: [u8; 3] = [243, 245, 247];
const TABLE_RULE: [u8; 3] = [214, 219, 224];
pub(crate) const TABLE_STROKE: f32 = 0.75;

pub(crate) struct Block {
    pub index: usize,
    pub flow: Flow,
    pub units: Vec<Unit>,
    /// The box around its lines.
    pub frame: Option<Frame>,
}

/// What a line of the document says about its box, and where that is.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub look: LineLook,
    pub left: f32,
    pub width: f32,
}

/// What is behind the lines in a box, from the left of the column.
pub(crate) struct BoxGround {
    pub left: f32,
    pub width: f32,
    pub fill: Option<[u8; 3]>,
    pub border: Option<Pen>,
    pub corner: f32,
    /// The room above the lines and below them.
    pub pad: f32,
}

impl BoxGround {
    pub fn item(&self, x: f32, y: f32, height: f32) -> Item {
        let shape = match self.corner > 0. {
            true => slide_format::Shape::Rounded,
            false => slide_format::Shape::Rectangle,
        };
        let fill = self.fill.map(|color| folio_format::Fill {
            color,
            opacity: 1.,
            fade: None,
        });
        Item {
            x: x + self.left,
            y,
            scale: 1.,
            content: Content::Shape {
                outline: shape.outline(self.width, height, Some(self.corner)),
                fill,
                border: self.border,
            },
        }
    }
}

/// Something that stands apart from the text, with its place in points.
pub(crate) struct Apart {
    pub unit: Unit,
    /// From the corner of the paper, or from the margin and the next line.
    pub at: (f32, f32),
    pub on_page: bool,
    /// Below zero it is behind the text.
    pub layer: i32,
}

/// A header or a footer, by its place in the projection.
#[derive(Clone, Copy)]
pub(crate) struct RunningBlock {
    pub index: usize,
    pub is_footer: bool,
    pub pages: RunningPages,
}

pub(crate) enum Flow {
    /// The end of a page.
    Break,
    Running(RunningBlock),
    Apart(Arc<Apart>),
    /// The lines up to its end are in a box. Its unit is the line that is the upper edge, with the
    /// room in the box above the others, and that of the end is the lower one.
    BoxStart(Arc<BoxGround>),
    BoxEnd,
    Blank,
    Contents,
    Text {
        heading: bool,
        leads: bool,
    },
    Table {
        headers: usize,
        rows: Vec<TableRow>,
    },
    /// Rows that are drawn already, of which the first are repeated on each page. Some of them
    /// do not start at the end of a page without the others.
    Grid {
        headers: usize,
        together: usize,
    },
    Atom,
}

pub(crate) struct TableRow {
    /// The least height a cell's text takes.
    pub line_height: f32,
    pub left: f32,
    pub source: SourceRange,
    pub pad_x: f32,
    pub pad_y: f32,
    /// How high it is at least.
    pub least: f32,
    /// Whether it has the usual lines above and below it, and at the sides of its cells.
    pub usual: (bool, bool),
    pub is_last: bool,
    pub cells: Vec<TableCell>,
    /// Where the columns start, and where the last one ends.
    pub edges: Vec<f32>,
    /// What the cells say about the lines beside them.
    pub lines: RowLines,
    /// The colour that some of them name.
    pub accent: [u8; 3],
    /// That of the words of a cell that has none.
    pub ink: [u8; 3],
}

pub(crate) struct TableCell {
    pub columns: Range<usize>,
    pub left: f32,
    pub width: f32,
    /// `None` for the part of a cell from a row above.
    pub text: Option<Arc<Shaped>>,
    pub header: bool,
    pub joined: bool,
    /// Whether the cell also covers the next row.
    pub continues: bool,
    /// How many rows it covers from this one on.
    pub rows: usize,
    pub fill: Option<[u8; 3]>,
    /// The colour of its words, when that is its own.
    pub ink: Option<[u8; 3]>,
    pub vertical: VerticalAlignment,
}

impl TableCell {
    fn lines(&self) -> &[TextLine] {
        self.text.as_ref().map_or(&[], |text| &text.lines)
    }
}

/// The smallest vertical piece pagination can move: a line, table row, or figure.
#[derive(Clone)]
pub(crate) struct Unit {
    pub source: SourceRange,
    left: f32,
    pub height: f32,
    /// Room above it, but not at the top of a page that the text ran on to.
    pub space_above: f32,
    /// Room to the next one, which the end of a page needs not have.
    pub space_below: f32,
    pub scale: f32,
    items: Vec<Item>,
    pub notes: Vec<usize>,
    row_continuation: bool,
    /// Where a table row has no rule below, because its cell goes on.
    open: Vec<(f32, f32)>,
    /// The block a line of the table of contents points at.
    pub contents_target: Option<usize>,
    /// Of the text of a footnote, which no line number counts.
    is_note: bool,
}

#[derive(Clone)]
pub(crate) struct Item {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub content: Content,
}

impl Item {
    /// The linked parts of a line, with their links.
    pub fn links(&self) -> Vec<(Rect, usize)> {
        let Content::Text {
            paragraph, line, ..
        } = &self.content
        else {
            return Vec::new();
        };
        let line = paragraph.layout.get(*line).unwrap();
        line.items()
            .filter_map(|item| {
                let PositionedLayoutItem::GlyphRun(run) = item else {
                    return None;
                };
                let bounds = Rect {
                    left: self.x + run.offset() * self.scale,
                    top: self.y,
                    width: run.advance() * self.scale,
                    height: line.metrics().line_height * self.scale,
                };
                Some((bounds, run.style().brush.link?))
            })
            .collect()
    }
}

#[derive(Clone)]
pub(crate) enum Content {
    Text {
        paragraph: Arc<Shaped>,
        line: usize,
        color: [u8; 3],
    },
    Image {
        image: Picture,
        width: f32,
        height: f32,
    },
    Fill {
        color: [u8; 3],
        width: f32,
        height: f32,
    },
    /// A form that is not only a box, with how much of its colour is there.
    Shape {
        outline: slide_format::Outline,
        fill: Option<folio_format::Fill>,
        border: Option<Pen>,
    },
    /// From its place to this far away, with a head at the start and at the end.
    Line {
        pen: Pen,
        to: (f32, f32),
        heads: (bool, bool),
    },
    /// What comes next, up to its [`Content::End`], is turned around this place.
    Turned(f32),
    /// The same, in a mirror through this place: from left to right, and from top to bottom.
    Mirrored(bool, bool),
    /// It is cut to this way.
    Cut(slide_format::Outline),
    /// This much of it is there.
    Faded(f32),
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pen {
    pub color: [u8; 3],
    pub thickness: f32,
    pub dash: folio_format::Pattern,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum PageKind {
    #[default]
    Text,
    Cover,
    /// The back of a sheet that has nothing on it.
    Empty,
    /// The page of a sheet or a presentation, which is laid out by itself.
    Inserted,
}

/// The pages of a sheet or a presentation among the documents.
pub(crate) struct Inserted {
    /// The document that comes after it.
    pub before: usize,
    /// What its first page is called.
    pub first: usize,
    pub setups: Vec<Setup>,
}

#[derive(Default)]
pub(crate) struct Page {
    /// Its paper, and the margins of this side of the sheet.
    pub setup: Setup,
    /// The number it shows, and that of the page before for a cover.
    pub number: usize,
    pub kind: PageKind,
    pub source: Option<SourceRange>,
    pub items: Vec<Item>,
    pub lines: Vec<TextLine>,
    pub anchors: Vec<(usize, f32, f32)>,
    /// What a line number can stand beside.
    pub rows: Vec<Row>,
    pub contents: Vec<ContentsLine>,
    /// The header and the footer that the document gives it.
    pub running: [Option<usize>; 2],
}

impl Page {
    /// Puts all of it in the middle of a paper of this size, as large as it fits.
    pub fn put_on(&mut self, (width, height): (f32, f32)) {
        let setup = &mut self.setup;
        let scale = (width / setup.width).min(height / setup.height);
        let left = (width - setup.width * scale) / 2.;
        let top = (height - setup.height * scale) / 2.;
        (setup.width, setup.height) = (width, height);
        let across = |x: &mut f32| *x = left + *x * scale;
        let down = |y: &mut f32| *y = top + *y * scale;
        for item in &mut self.items {
            across(&mut item.x);
            down(&mut item.y);
            item.scale *= scale;
        }
        for (_, x, y) in &mut self.anchors {
            across(x);
            down(y);
        }
        for line in &mut self.lines {
            across(&mut line.bounds.left);
            down(&mut line.bounds.top);
            line.bounds.width *= scale;
            line.bounds.height *= scale;
            for cluster in &mut line.clusters {
                across(&mut cluster.left);
                across(&mut cluster.right);
            }
        }
    }
}

/// The last line of a placed contents entry, waiting for its page number.
pub(crate) struct ContentsLine {
    target: usize,
    source: SourceRange,
    right: f32,
    top: f32,
}

impl Unit {
    pub fn new(left: f32, source: SourceRange) -> Self {
        Self {
            source,
            left,
            height: 0.,
            space_above: 0.,
            space_below: 0.,
            scale: 1.,
            items: Vec::new(),
            notes: Vec::new(),
            row_continuation: false,
            open: Vec::new(),
            contents_target: None,
            is_note: false,
        }
    }

    pub fn left(&self) -> f32 {
        self.left
    }

    pub fn of_note(mut self) -> Self {
        self.is_note = true;
        self
    }

    /// The first line of the notes after a text, with the rule above them.
    pub fn first_of_notes(mut self, width: f32) -> Self {
        for item in &mut self.items {
            item.y += NOTE_RULE_GAP;
        }
        self.height += NOTE_RULE_GAP;
        self.space_above = NOTES_ABOVE;
        self.items.push(note_rule(0., 0., width));
        self
    }

    pub fn set_left(&mut self, left: f32) {
        self.left = left;
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn add(&mut self, content: Content, x: f32, y: f32, height: f32) {
        self.items.push(Item {
            x,
            y,
            scale: 1.,
            content,
        });
        self.height = self.height.max(y + height);
    }

    /// Puts something behind all that came after so many items.
    pub fn put_behind(&mut self, at: usize, item: Item) {
        self.items.insert(at, item);
    }

    /// Something that has a size of its own beside that of the unit.
    pub fn push(&mut self, item: Item) {
        self.items.push(item);
    }

    pub fn line(&mut self, paragraph: Arc<Shaped>, line: usize, x: f32, y: f32, color: [u8; 3]) {
        self.notes.extend_from_slice(&paragraph.notes[line]);
        let height = paragraph.lines[line].bounds.height;
        let baseline = y + paragraph.baseline(line);
        for &(from, to, fill) in &paragraph.leaders[line] {
            let (thickness, dash, down) = match fill {
                TabFill::Dots => (1., folio_format::Pattern::Dotted, 0.5),
                TabFill::Dashes => (0.75, folio_format::Pattern::Dashed, 2.5),
                TabFill::Underline => (0.5, folio_format::Pattern::Solid, -1.),
            };
            let gap = if fill == TabFill::Underline { 0. } else { 2. };
            if to - from > 2. * gap {
                let pen = Pen {
                    color,
                    thickness,
                    dash,
                };
                let content = Content::Line {
                    pen,
                    to: (to - from - 2. * gap, 0.),
                    heads: (false, false),
                };
                self.add(content, x + from + gap, baseline - down, 0.);
            }
        }
        for (picture, left, top) in paragraph.pictures(line) {
            let content = Content::Image {
                image: picture.image.clone(),
                width: picture.width,
                height: picture.height,
            };
            self.add(content, x + left, y + top, picture.height);
        }
        self.add(
            Content::Text {
                paragraph,
                line,
                color,
            },
            x,
            y,
            height,
        );
    }

    pub fn paragraph(&mut self, shaped: Arc<Shaped>, x: f32, mut y: f32, ink: [u8; 3]) {
        for (index, line) in shaped.lines.iter().enumerate() {
            self.line(shaped.clone(), index, x, y, ink);
            y += line.bounds.height;
        }
    }

    pub fn image(&mut self, image: Picture, x: f32, width: f32, height: f32) {
        self.add(
            Content::Image {
                image,
                width,
                height,
            },
            x,
            0.,
            height,
        );
    }

    pub fn fill(&mut self, color: [u8; 3], x: f32, y: f32, width: f32, height: f32) {
        self.add(
            Content::Fill {
                color,
                width,
                height,
            },
            x,
            y,
            height,
        );
    }

    pub fn background(&mut self, color: [u8; 3], x: f32, width: f32) {
        self.fill(color, x, 0., width, self.height);
        self.items.rotate_right(1);
    }

    /// Moves all of it down in a room that is as much higher.
    fn lower(&mut self, by: f32) {
        for item in &mut self.items {
            item.y += by;
        }
        self.height += by;
    }

    /// Puts another one in it at this place.
    pub fn absorb(&mut self, other: &Unit, x: f32, y: f32) {
        self.notes.extend_from_slice(&other.notes);
        let left = x + other.left;
        self.items.extend(other.items.iter().map(|item| Item {
            x: left + item.x * other.scale,
            y: y + item.y * other.scale,
            scale: item.scale * other.scale,
            content: item.content.clone(),
        }));
        self.height = self.height.max(y + other.placed_height());
    }

    /// The unit as a row of the page.
    fn row(&self, left: f32, top: f32) -> Row {
        let baseline = self.items.iter().find_map(|item| match &item.content {
            Content::Text {
                paragraph, line, ..
            } => Some(top + (item.y + paragraph.baseline(*line)) * self.scale),
            _ => None,
        });
        Row {
            top,
            height: self.placed_height(),
            baseline,
            source: self.source.clone(),
            left,
            note: self.is_note,
        }
    }

    pub fn placed_height(&self) -> f32 {
        self.height * self.scale
    }
}

impl TableRow {
    fn full_cells(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.cells.iter().map(|cell| 0..cell.lines().len())
    }

    pub fn height(&self) -> f32 {
        let content = self
            .cells
            .iter()
            .filter_map(|cell| Some(cell.text.as_ref()?.layout.height()))
            .fold(self.line_height, f32::max);
        (content + 2. * self.pad_y + TABLE_STROKE).max(self.least)
    }

    /// The whole row on one page.
    pub fn whole(&self, top_rule: bool) -> Unit {
        self.place_lines(self.full_cells(), top_rule)
    }

    fn place_lines(&self, ranges: impl IntoIterator<Item = Range<usize>>, top_rule: bool) -> Unit {
        let mut unit = Unit::new(self.left, self.source.clone());
        let ranges: Vec<_> = ranges.into_iter().collect();
        let room = |cell: &TableCell, range: &Range<usize>| {
            let lines = &cell.lines()[range.clone()];
            lines.iter().map(|line| line.bounds.height).sum::<f32>()
        };
        let is_whole = self.full_cells().eq(ranges.iter().cloned());
        let least = if is_whole { self.least } else { 0. };
        let content = self
            .cells
            .iter()
            .zip(&ranges)
            .map(|(cell, range)| room(cell, range))
            .fold(self.line_height, f32::max)
            .max(least - 2. * self.pad_y - TABLE_STROKE);
        unit.height = content + self.pad_y;
        for (cell, range) in self.cells.iter().zip(ranges) {
            let Some(text) = &cell.text else { continue };
            let free = match cell.rows {
                1 => (content - room(cell, &range)).max(0.),
                _ => 0.,
            };
            let mut y = self.pad_y
                + match cell.vertical {
                    VerticalAlignment::Top => 0.,
                    VerticalAlignment::Middle => free / 2.,
                    VerticalAlignment::Bottom => free,
                };
            for line in range {
                unit.line(
                    text.clone(),
                    line,
                    cell.left + self.pad_x,
                    y,
                    cell.ink.unwrap_or(self.ink),
                );
                y += text.lines[line].bounds.height;
            }
        }
        unit.height += self.pad_y + TABLE_STROKE;
        for cell in &self.cells {
            let tint = cell.header.then_some(TABLE_TINT);
            if let Some(color) = cell.fill.or(tint) {
                unit.background(color, cell.left, cell.width);
            }
        }
        // Where the cells say nothing there is the usual line.
        let free = |unit: &mut Unit, lines: &[Option<Option<CellLine>>], first: usize, y| {
            for (_, at) in alike(lines).into_iter().filter(|(line, _)| line.is_none()) {
                let left = self.edges[first + at.start];
                let width = self.edges[first + at.end] - left;
                unit.fill(TABLE_RULE, left, y, width, TABLE_STROKE);
            }
        };
        let (has_rows, has_sides) = self.usual;
        if top_rule && has_rows && has_sides {
            let own = self.cells.last().map_or(0, |cell| cell.columns.end);
            free(&mut unit, &self.lines.top[..own], 0, 0.);
        }
        let bottom = unit.height - TABLE_STROKE;
        for cell in &self.cells {
            if cell.continues {
                unit.open.push((cell.left, cell.width));
            } else {
                let lines = &self.lines.bottom[cell.columns.clone()];
                if has_rows && (has_sides || !self.is_last) {
                    free(&mut unit, lines, cell.columns.start, bottom);
                }
            }
        }
        let (height, half) = (unit.height, TABLE_STROKE / 2.);
        let edges = self.cells.iter().map(|cell| cell.columns.end);
        let edges = std::iter::once(0).chain(edges);
        let middle = |edge: usize| (self.edges[edge] - half).max(half);
        let edges = edges.filter(|edge| has_sides && self.lines.sides[*edge].is_none());
        for edge in edges {
            let left = middle(edge) - half;
            unit.fill(TABLE_RULE, left, 0., TABLE_STROKE, height);
        }
        let mut draw = |line: CellLine, at: (f32, f32), length: f32, down: bool| {
            let color = line.color.map_or([0; 3], |color| color.with(self.accent));
            for [x, y, width, height] in line.parts(at, length, down) {
                unit.fill(color, x, y, width, height);
            }
        };
        for (edge, line) in self.lines.sides.iter().enumerate() {
            if let Some(Some(line)) = line {
                draw(*line, (middle(edge), 0.), height, true);
            }
        }
        // The row above is drawn before what is behind this one.
        let rows = [(&self.lines.top, half), (&self.lines.bottom, height - half)];
        for (at, (lines, y)) in rows.into_iter().enumerate() {
            let y = if at == 0 && !top_rule { -half } else { y };
            for (line, columns) in alike(lines) {
                if let Some(Some(line)) = line {
                    let left = middle(columns.start);
                    draw(line, (left, y), middle(columns.end) - left, false);
                }
            }
        }
        // A thick line needs no more room than another one.
        unit.height = height;
        unit
    }

    fn split(&self, opening: &Probe, height: f32, notes: &[Unit]) -> Result<Vec<Unit>, PrintError> {
        let mut ranges: Vec<_> = self.full_cells().map(|_| 0..0).collect();
        let mut fragments = Vec::new();
        while self
            .cells
            .iter()
            .zip(&ranges)
            .any(|(cell, range)| range.end < cell.lines().len())
        {
            let mut probe = opening.clone();
            for (cell, range) in self.cells.iter().zip(&mut ranges) {
                range.start = range.end;
                let mut y = 0.;
                for (line, geometry) in cell.lines().iter().enumerate().skip(range.end) {
                    y += geometry.bounds.height;
                    let mut next = probe.clone();
                    next.reserve(&cell.text.as_ref().unwrap().notes[line], notes);
                    let body = y.max(self.line_height) + 2. * self.pad_y + TABLE_STROKE;
                    next.body = next.body.max(opening.body + body);
                    if !next.fits(height) {
                        break;
                    }
                    probe = next;
                    range.end += 1;
                }
            }
            if ranges.iter().all(Range::is_empty) {
                return Err(PrintError::PageOverflow {
                    kind: PageOverflow::RowFootnotes,
                    part: self.source.part.clone(),
                    offset: self.source.bytes.start,
                });
            }
            let joined = self.cells.iter().any(|cell| cell.joined);
            let continuation = !fragments.is_empty();
            let mut unit = self.place_lines(ranges.iter().cloned(), continuation || !joined);
            unit.row_continuation = continuation;
            fragments.push(unit);
        }
        Ok(fragments)
    }
}

impl Page {
    /// Move all that stands on the page down.
    fn lower(&mut self, by: f32) {
        if by <= 0. {
            return;
        }
        for item in &mut self.items {
            item.y += by;
        }
        for line in &mut self.lines {
            line.bounds.top += by;
        }
        for (_, _, top) in &mut self.anchors {
            *top += by;
        }
        for row in &mut self.rows {
            row.lower(by);
        }
        for line in &mut self.contents {
            line.top += by;
        }
    }

    pub fn place(&mut self, unit: &Unit, margin: f32, top: f32, anchor: Option<usize>) {
        self.source.get_or_insert_with(|| unit.source.clone());
        let start = self.lines.len();
        let left = margin + unit.left;
        for item in &unit.items {
            let item = Item {
                x: left + item.x * unit.scale,
                y: top + item.y * unit.scale,
                scale: item.scale * unit.scale,
                content: item.content.clone(),
            };
            if let Content::Text {
                paragraph, line, ..
            } = &item.content
            {
                let mut geometry = paragraph.lines[*line].clone();
                geometry.bounds.left = item.x + geometry.bounds.left * item.scale;
                geometry.bounds.top = item.y;
                geometry.bounds.width *= item.scale;
                geometry.bounds.height *= item.scale;
                for cluster in &mut geometry.clusters {
                    cluster.left = item.x + cluster.left * item.scale;
                    cluster.right = item.x + cluster.right * item.scale;
                }
                self.lines.push(geometry);
            }
            self.items.push(item);
        }
        if let Some(target) = unit.contents_target
            && let Some(line) = self.lines.last()
        {
            self.contents.push(ContentsLine {
                target,
                source: unit.source.clone(),
                right: line.bounds.left + line.bounds.width,
                top: line.bounds.top,
            });
        }
        if let Some(index) = anchor {
            let x = self.lines.get(start).map_or(left, |line| line.bounds.left);
            self.anchors.push((index, x, top));
        }
    }
}

#[derive(Clone, Default)]
struct Probe {
    /// The height of the text, and of the room under the last of it.
    body: f32,
    space_below: f32,
    footnote_height: f32,
    notes: BTreeSet<usize>,
    /// The page starts where the document or a page break says so, and not because the text ran
    /// on to it.
    is_fresh: bool,
}

impl Probe {
    fn reserve(&mut self, references: &[usize], notes: &[Unit]) {
        for &index in references {
            if self.notes.insert(index) {
                self.footnote_height += if self.notes.len() == 1 {
                    NOTE_RULE_GAP
                } else {
                    NOTE_GAP
                };
                self.footnote_height += notes[index].height;
            }
        }
    }

    fn add(&mut self, unit: &Unit, notes: &[Unit]) {
        self.reserve(&unit.notes, notes);
        self.body += self.space_above(unit) + unit.placed_height();
        self.space_below = unit.space_below;
    }

    /// The room between what is there and this one.
    fn space_above(&self, unit: &Unit) -> f32 {
        let own = match self.body > 0. || self.is_fresh {
            true => unit.space_above,
            false => 0.,
        };
        self.space_below + own
    }

    fn fits(&self, height: f32) -> bool {
        self.body + self.footnote_height <= height + EPSILON
    }
}

/// The page with a header and a footer this high, which the text keeps clear of.
fn with_running(mut page: Setup, [header, footer]: [Option<f32>; 2]) -> Setup {
    // Something of the text is on every page.
    let most = page.height * 0.4;
    if let Some(height) = header {
        page.top = page.top.max((page.header + height).min(most));
    }
    if let Some(height) = footer {
        page.bottom = page.bottom.max((page.footer + height).min(most));
    }
    page
}

/// Draws the boxes around the lines. Those that follow one another and look alike are in one.
pub(crate) fn frame(blocks: &mut [Block], accent: [u8; 3]) {
    let frames: Vec<_> = blocks.iter().map(|block| block.frame).collect();
    let joins = |above: usize| {
        let pair = frames.get(above).zip(frames.get(above + 1));
        pair.is_some_and(|(above, below)| match (above, below) {
            (Some(above), Some(below)) => above.look.joins(below.look),
            _ => false,
        })
    };
    for (index, block) in blocks.iter_mut().enumerate() {
        let Some(Frame { look, left, width }) = block.frame.filter(|frame| frame.look.has_box())
        else {
            continue;
        };
        let (from_above, goes_on) = (index > 0 && joins(index - 1), joins(index));
        let [top, right, bottom, side] = look.lines;
        let room = |line: Option<CellLine>| line.map_or(0., |line| line.style.width() + FRAME_ROOM);
        let count = block.units.len();
        for (at, unit) in block.units.iter_mut().enumerate() {
            let (is_first, is_last) = (at == 0, at + 1 == count);
            if is_first {
                let more = match from_above {
                    true => std::mem::take(&mut unit.space_above),
                    false => room(top),
                };
                unit.lower(more);
            }
            if is_last {
                unit.height += match goes_on {
                    true => std::mem::take(&mut unit.space_below),
                    false => room(bottom),
                };
            }
            let height = unit.height;
            let edge = |line: Option<CellLine>| {
                line.map_or(0., |line| FRAME_SIDE + line.style.width() / 2.)
            };
            let from = left - unit.left - edge(side);
            let to = left - unit.left + width + edge(right);
            if let Some(fill) = look.fill {
                unit.fill(fill.with(accent), from, 0., to - from, height);
                unit.items.rotate_right(1);
            }
            let mut draw = |line: Option<CellLine>, at: (f32, f32), length: f32, down: bool| {
                let Some(line) = line else { return };
                let color = line.color.map_or([0; 3], |color| color.with(accent));
                for [x, y, width, height] in line.parts(at, length, down) {
                    unit.fill(color, x, y, width, height);
                }
            };
            draw(side, (from, 0.), height, true);
            draw(right, (to, 0.), height, true);
            let half = |line: Option<CellLine>| line.map_or(0., |line| line.style.width() / 2.);
            if is_first && !from_above {
                draw(top, (from, half(top)), to - from, false);
            }
            if is_last && !goes_on {
                draw(bottom, (from, height - half(bottom)), to - from, false);
            }
            // The corners of the lines need no more room.
            unit.height = height;
        }
    }
}

struct Paginator<'a> {
    pages: Vec<Page>,
    page: Page,
    used: Probe,
    has_body: bool,
    setup: Setup,
    cover: Option<Cover>,
    /// Printed on both sides of the sheets.
    two_sided: bool,
    /// The number of the last page that has one.
    number: usize,
    /// The page being laid out, with the room that its header and its footer leave.
    side: Setup,
    /// The column of it.
    column: usize,
    /// The room for text down the page.
    height: f32,
    notes: &'a [Unit],
    /// How high each header and footer is at a width of the text.
    heights: &'a HashMap<(usize, u32), f32>,
    /// What stands there.
    standing: [Standing; 2],
    /// What stood there before a cover.
    kept: Option<[Standing; 2]>,
    /// What waits for the line that it stands by.
    waiting: Vec<Arc<Apart>>,
    behind: Vec<(i32, Vec<Item>)>,
    before: Vec<(i32, Vec<Item>)>,
    /// The boxes that the text is in, each in the one before it.
    boxes: Vec<BoxPiece>,
}

/// The part of a box in one column.
struct BoxPiece {
    ground: Arc<BoxGround>,
    /// How many items were there before it.
    items: usize,
    top: f32,
    /// How much lower the text starts for the room in a box that goes on from another column.
    lowered: f32,
}

/// The headers or the footers that hold on a page.
#[derive(Clone, Copy, Default)]
struct Standing {
    all: Option<usize>,
    first: Option<usize>,
    even: Option<usize>,
}

impl Standing {
    /// With those of a document that starts, which are for all of it. The ones that it does not
    /// have go on from the documents before.
    fn with(self, own: &[RunningBlock]) -> Self {
        let of = |pages| own.iter().find(|block| block.pages == pages);
        let index = |pages| of(pages).map(|block| block.index);
        let (all, even) = (index(RunningPages::All), index(RunningPages::Even));
        let goes_on = all.or(even).is_none();
        Self {
            all: all.or(self.all.filter(|_| goes_on)),
            first: index(RunningPages::First),
            even: even.or(self.even.filter(|_| goes_on)),
        }
    }

    fn of(self, number: usize) -> Option<usize> {
        let even = self.even.filter(|_| number.is_multiple_of(2));
        self.first.or(even).or(self.all)
    }
}

pub(crate) fn paginate(
    projection: &mut Projection,
    two_sided: bool,
    inserted: &[Inserted],
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<Page>, PrintError> {
    let Projection {
        sections,
        notes,
        heights,
        ..
    } = projection;
    let mut paginator = Paginator {
        pages: Vec::new(),
        page: Page::default(),
        used: Probe::default(),
        has_body: false,
        setup: Setup::default(),
        cover: None,
        two_sided,
        number: 0,
        side: Setup::default(),
        column: 0,
        height: 0.,
        notes,
        heights,
        standing: Default::default(),
        kept: None,
        waiting: Vec::new(),
        behind: Vec::new(),
        before: Vec::new(),
        boxes: Vec::new(),
    };
    let count = sections.len();
    for (index, section) in sections.iter_mut().enumerate() {
        paginator.insert(inserted.iter().filter(|inserted| inserted.before == index));
        paginator.section(section, diagnostics)?;
    }
    paginator.insert(inserted.iter().filter(|inserted| inserted.before == count));
    Ok(paginator.pages)
}

/// Write each contents entry's page number at the right margin, after a row of
/// dots. Returns each entry with its page, from one.
pub(crate) fn number_contents(
    pages: &mut [Page],
    targets: &[(ContentsEntry, usize)],
    ink: [u8; 3],
    shaper: &mut Shaper,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<(ContentsEntry, usize)> {
    if targets.is_empty() {
        return Vec::new();
    }
    let places: HashMap<_, _> = pages
        .iter()
        .flat_map(|page| page.anchors.iter().map(|&(block, ..)| (block, page.number)))
        .collect();
    for page in pages {
        for line in std::mem::take(&mut page.contents) {
            let number = Arc::new(shaper.contents_number(
                places[&line.target],
                column_end(&page.setup, line.right) - line.right,
                &line.source,
                diagnostics,
            ));
            let mut unit = Unit::new(0., line.source);
            unit.line(number, 0, 0., 0., ink);
            page.place(&unit, line.right, line.top, None);
        }
    }
    let paged = targets.iter();
    paged
        .map(|(entry, target)| (entry.clone(), places[target]))
        .collect()
}

/// Where the column with this place in it ends.
fn column_end(page: &Setup, x: f32) -> f32 {
    let ends = (0..page.columns.count()).map(|at| page.column_left(at) + page.column_width());
    let last = page.width - page.right;
    ends.into_iter().find(|end| x <= *end).unwrap_or(last)
}

fn fit_table(
    rows: Vec<TableRow>,
    header_count: usize,
    height: f32,
    notes: &[Unit],
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<Unit>, PrintError> {
    let mut units = Vec::with_capacity(rows.len());
    let row_count = rows.len();
    let line_height = rows.first().map_or(0., |row| row.line_height);
    let mut rows = rows.into_iter().enumerate();
    for (index, row) in rows.by_ref().take(header_count) {
        units.push(row.whole(index == 0));
    }
    let headers = &mut units[..];
    let mut opening = Probe::default();
    if !headers.is_empty() {
        for header in headers.iter() {
            opening.reserve(&header.notes, notes);
        }
        let room_for_row = if header_count == row_count {
            0.
        } else {
            line_height
        };
        let available = height - opening.footnote_height - room_for_row;
        let natural: f32 = headers.iter().map(|header| header.height).sum();
        let scale = (available / natural).min(1.);
        for header in headers {
            fit_row(header, header.height * scale, diagnostics)?;
            opening.body += header.placed_height();
        }
    }
    for (index, row) in rows {
        if row.height() > height + EPSILON {
            units.extend(row.split(&opening, height, notes)?);
        } else {
            let mut whole = row.whole(index == 0);
            let mut probe = opening.clone();
            probe.reserve(&whole.notes, notes);
            fit_row(
                &mut whole,
                height - probe.body - probe.footnote_height,
                diagnostics,
            )?;
            units.push(whole);
        }
    }
    Ok(units)
}

fn fit_row(
    row: &mut Unit,
    available: f32,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), PrintError> {
    if available <= EPSILON {
        return Err(too_tall(row, PageOverflow::RowFootnotes));
    }
    if row.height > available + EPSILON {
        row.scale = available / row.height;
        diagnostics.push(Diagnostic {
            kind: DiagnosticKind::TallTableRow,
            source: row.source.clone(),
        });
    }
    Ok(())
}

fn too_tall(unit: &Unit, kind: PageOverflow) -> PrintError {
    PrintError::PageOverflow {
        kind,
        part: unit.source.part.clone(),
        offset: unit.source.bytes.start,
    }
}

impl Paginator<'_> {
    /// Keeps the place of pages that are laid out by themselves, and counts them.
    fn insert<'a>(&mut self, inserted: impl Iterator<Item = &'a Inserted>) {
        for part in inserted {
            if self.cover.take().is_some() {
                self.start_sheet();
            }
            for (index, setup) in part.setups.iter().enumerate() {
                self.number += 1;
                self.pages.push(Page {
                    setup: *setup,
                    number: self.number,
                    kind: PageKind::Inserted,
                    anchors: vec![(part.first + index, 0., 0.)],
                    ..Page::default()
                });
            }
        }
    }

    /// Lay out one document, which starts and ends its own pages.
    fn section(
        &mut self,
        section: &mut Section,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<(), PrintError> {
        if section.is_printed {
            // A cover has a sheet of its own.
            if section.cover.is_some() || self.cover.is_some() {
                self.start_sheet();
            }
            self.setup = section.page;
            self.cover = section.cover;
        }
        let own = |is_footer: bool| {
            let blocks = section.blocks.iter().filter_map(|block| match block.flow {
                Flow::Running(block) => Some(block),
                _ => None,
            });
            blocks
                .filter(|block| block.is_footer == is_footer)
                .collect::<Vec<_>>()
        };
        let own = [own(false), own(true)];
        // On a cover only its own ones stand, and those before it go on after it.
        let before = match section.cover {
            Some(_) => {
                self.kept = self.kept.or(Some(self.standing));
                Default::default()
            }
            None => self.kept.take().unwrap_or(self.standing),
        };
        self.standing = std::array::from_fn(|at| before[at].with(&own[at]));
        if !section.is_printed {
            return Ok(());
        }
        self.used.is_fresh = true;
        self.start_page();
        let height = with_running(self.setup, self.most_running()).text_height();
        let mut around = Vec::new();
        for block in &mut section.blocks {
            match &block.flow {
                Flow::BoxStart(ground) => around.push(ground.pad * 2.),
                Flow::BoxEnd => _ = around.pop(),
                _ => {}
            }
            if let Flow::Table { headers, rows } = &mut block.flow {
                block.units = fit_table(
                    std::mem::take(rows),
                    *headers,
                    height - around.iter().sum::<f32>(),
                    self.notes,
                    diagnostics,
                )?;
            }
        }
        for (index, block) in section.blocks.iter().enumerate() {
            match block.flow {
                Flow::Break => {
                    if let Some(unit) = block.units.first() {
                        self.page.source.get_or_insert_with(|| unit.source.clone());
                    }
                    self.end_page();
                    self.used.is_fresh = true;
                    self.go_on_in_box();
                }
                Flow::Running(_) => {}
                Flow::BoxStart(ref ground) => {
                    if self.has_body {
                        self.keep_with_next(&section.blocks[index..]);
                    }
                    let unit = &block.units[0];
                    let top = self.edge(unit);
                    self.boxes.push(BoxPiece {
                        ground: ground.clone(),
                        items: self.page.items.len(),
                        top: top + unit.height - ground.pad,
                        lowered: 0.,
                    });
                    self.used.add(unit, self.notes);
                    self.height -= ground.pad;
                }
                Flow::BoxEnd => {
                    let unit = &block.units[0];
                    // The room in the box is all there is below its last line.
                    self.used.space_below = 0.;
                    self.edge(unit);
                    self.used.body += unit.space_above;
                    if let Some(piece) = self.boxes.pop() {
                        self.close_piece(&piece);
                        self.used.body += unit.height - piece.ground.pad;
                    }
                    self.used.space_below = unit.space_below;
                    self.has_body = true;
                }
                Flow::Apart(ref apart) => self.waiting.push(apart.clone()),
                Flow::Blank | Flow::Contents => {
                    let mut after = section.blocks[index..].iter().map(|block| &block.flow);
                    let is_at_end = matches!(
                        after.find(|flow| !matches!(flow, Flow::Blank)),
                        None | Some(Flow::Break)
                    );
                    for unit in &block.units {
                        // An empty line at the end does not need a page of its own.
                        let mut probe = self.used.clone();
                        probe.add(unit, self.notes);
                        if !(is_at_end && self.has_body && !probe.fits(self.height)) {
                            self.atomic(unit, None)?;
                        }
                    }
                }
                Flow::Text { heading, leads } => {
                    if (heading || leads) && self.has_body {
                        self.keep_with_next(&section.blocks[index..]);
                    }
                    if heading {
                        self.keep_lines(&block.units);
                    }
                    self.text(block)?;
                }
                Flow::Table { headers, .. } => self.table(block, headers, headers + 1)?,
                Flow::Grid { headers, together } => self.table(block, headers, together)?,
                Flow::Atom => self.atomic(&block.units[0], Some(block.index))?,
            }
        }
        // Nothing follows it.
        self.place_waiting(self.side.top + self.used.body);
        self.end_page();
        Ok(())
    }

    /// How high the highest of its headers and of its footers are.
    fn most_running(&self) -> [Option<f32>; 2] {
        self.standing.map(|own| {
            let all = [own.all, own.first, own.even];
            let heights = all
                .into_iter()
                .flatten()
                .map(|index| self.running_height(index));
            Some(heights.fold(0., f32::max))
        })
    }

    fn running_height(&self, index: usize) -> f32 {
        let width = self.setup.text_width().to_bits();
        self.heights.get(&(index, width)).copied().unwrap_or(0.)
    }

    /// The page being laid out, on the front or the back of its sheet.
    fn side(&self) -> Setup {
        if self.two_sided && self.pages.len() % 2 == 1 {
            self.setup.back()
        } else {
            self.setup
        }
    }

    /// Finds the header and the footer of the page being laid out, and the room they leave.
    fn start_page(&mut self) {
        let running = self.standing.map(|standing| standing.of(self.number + 1));
        self.page.running = running;
        let heights = running.map(|index| index.map(|index| self.running_height(index)));
        self.side = with_running(self.side(), heights);
        self.height = self.side.text_height();
    }

    /// Puts what waited beside a line whose top is here.
    fn place_waiting(&mut self, top: f32) {
        for apart in std::mem::take(&mut self.waiting) {
            let origin = match apart.on_page {
                true => (0., 0.),
                false => (self.left(), top),
            };
            let mut page = Page::default();
            let at = (origin.0 + apart.at.0, origin.1 + apart.at.1);
            page.place(&apart.unit, at.0, at.1, None);
            self.page.lines.append(&mut page.lines);
            let source = &apart.unit.source;
            self.page.source.get_or_insert_with(|| source.clone());
            let layers = match apart.layer < 0 {
                true => &mut self.behind,
                false => &mut self.before,
            };
            layers.push((apart.layer, page.items));
        }
    }

    /// Where the text of the column starts.
    fn left(&self) -> f32 {
        self.side.column_left(self.column)
    }

    /// Goes on beside what is there, or on the next page.
    fn next_column(&mut self) {
        if self.column + 1 == self.side.columns.count() {
            self.end_page();
        } else {
            self.close_pieces();
            self.end_column();
            self.column += 1;
        }
        self.go_on_in_box();
    }

    /// Puts the line that is an edge of a box where the next one goes, and says where that is.
    fn edge(&mut self, unit: &Unit) -> f32 {
        let top = self.side.top + self.used.body + self.used.space_above(unit);
        self.place_waiting(top);
        let left = self.left();
        // Code that nothing ends has no line there.
        if !unit.source.bytes.is_empty() {
            self.page.rows.push(unit.row(left, top));
        }
        self.page.place(unit, left, top, None);
        top
    }

    /// Starts the next part of each box at the top of a column.
    fn go_on_in_box(&mut self) {
        for piece in &mut self.boxes {
            let pad = piece.ground.pad;
            piece.items = self.page.items.len();
            piece.top = self.side.top;
            piece.lowered = pad;
            self.side.top += pad;
            self.height -= pad * 2.;
        }
    }

    /// Draws the part of a box in this column, which ends below the last line there.
    fn close_piece(&mut self, piece: &BoxPiece) {
        let pad = piece.ground.pad;
        self.side.top -= piece.lowered;
        self.used.body += piece.lowered + pad;
        self.height += piece.lowered + pad;
        let bottom = self.side.top + self.used.body;
        let item = piece
            .ground
            .item(self.left(), piece.top, bottom - piece.top);
        self.page.items.insert(piece.items, item);
    }

    /// Closes the boxes at the foot of a column. They go on in the next one.
    fn close_pieces(&mut self) {
        let boxes = std::mem::take(&mut self.boxes);
        for piece in boxes.iter().rev() {
            self.close_piece(piece);
        }
        self.boxes = boxes;
    }

    /// Puts the footnotes under the column.
    fn end_column(&mut self) {
        let left = self.left();
        if !self.used.notes.is_empty() {
            let mut y = self.side.top + self.height - self.used.footnote_height;
            let rule = note_rule(left, y, self.side.column_width());
            self.page.items.push(rule);
            y += NOTE_RULE_GAP;
            for &index in &self.used.notes {
                let note = &self.notes[index];
                self.page.rows.push(note.row(left, y));
                self.page.place(note, left, y, None);
                y += note.height + NOTE_GAP;
            }
        }
        self.used = Probe::default();
        self.has_body = false;
    }

    /// Leave the back of the last sheet empty when it has none.
    fn start_sheet(&mut self) {
        if self.two_sided && self.pages.len() % 2 == 1 {
            self.pages.push(Page {
                setup: self.side(),
                number: self.number,
                kind: PageKind::Empty,
                ..Page::default()
            });
        }
    }

    fn end_page(&mut self) {
        self.close_pieces();
        let setup = self.side;
        let free = self.height - self.used.body - self.used.footnote_height;
        self.page.lower(match self.cover {
            None | Some(Cover::Top) => 0.,
            Some(Cover::Middle) => free / 2.,
            Some(Cover::Bottom) => free,
        });
        self.end_column();
        self.behind.sort_by_key(|(layer, _)| *layer);
        self.before.sort_by_key(|(layer, _)| *layer);
        let behind = self.behind.drain(..).flat_map(|(_, items)| items);
        self.page.items.splice(..0, behind);
        let before = self.before.drain(..).flat_map(|(_, items)| items);
        self.page.items.extend(before);
        self.page.setup = setup;
        if self.cover.is_some() {
            self.page.kind = PageKind::Cover;
        } else {
            self.number += 1;
        }
        self.page.number = self.number;
        self.pages.push(std::mem::take(&mut self.page));
        self.column = 0;
        for standing in &mut self.standing {
            standing.first = None;
        }
        self.start_page();
    }

    fn place(&mut self, unit: &Unit, anchor: Option<usize>) {
        let setup = self.side;
        let top = setup.top + self.used.body + self.used.space_above(unit);
        self.place_waiting(top);
        let left = self.left();
        self.page.rows.push(unit.row(left, top));
        self.page.place(unit, left, top, anchor);
        self.used.add(unit, self.notes);
        self.has_body = true;
    }

    fn keep_with_next(&mut self, blocks: &[Block]) {
        let mut opening = Probe::default();
        let mut combined = self.used.clone();
        for block in blocks {
            let (count, keeps_next) = match block.flow {
                Flow::Break => break,
                Flow::Running(_) | Flow::Apart(_) | Flow::BoxEnd => continue,
                Flow::BoxStart(_) => (1, true),
                Flow::Blank | Flow::Text { heading: true, .. } | Flow::Text { leads: true, .. } => {
                    (block.units.len(), true)
                }
                // A three-line paragraph must move intact to avoid a widow.
                Flow::Text { .. } => (if block.units.len() == 3 { 3 } else { 2 }, false),
                Flow::Table { headers, .. } => (headers + 1, false),
                Flow::Grid { together, .. } => (together, false),
                Flow::Atom | Flow::Contents => (1, false),
            };
            for unit in block.units.iter().take(count) {
                opening.add(unit, self.notes);
                combined.add(unit, self.notes);
            }
            if !keeps_next || !opening.fits(self.height) {
                break;
            }
        }
        if opening.fits(self.height) && !combined.fits(self.height) {
            self.next_column();
        }
    }

    fn keep_lines(&mut self, units: &[Unit]) {
        if !self.has_body || units.len() <= 2 {
            return;
        }
        let mut combined = self.used.clone();
        let mut opening = Probe::default();
        for unit in units {
            opening.add(unit, self.notes);
            combined.add(unit, self.notes);
        }
        if opening.fits(self.height) && !combined.fits(self.height) {
            self.next_column();
        }
    }

    fn atomic(&mut self, unit: &Unit, anchor: Option<usize>) -> Result<(), PrintError> {
        let mut probe = self.used.clone();
        probe.add(unit, self.notes);
        if self.has_body && !probe.fits(self.height) {
            self.next_column();
            probe = Probe::default();
            probe.add(unit, self.notes);
        }
        if probe.fits(self.height) {
            self.place(unit, anchor);
        } else {
            self.place(&self.squeezed(unit)?, anchor);
        }
        Ok(())
    }

    /// What is too tall for a page of its own, as large as one has room for.
    fn squeezed(&self, unit: &Unit) -> Result<Unit, PrintError> {
        let mut unit = unit.clone();
        unit.space_above = 0.;
        let mut probe = Probe::default();
        probe.reserve(&unit.notes, self.notes);
        let room = self.height - probe.footnote_height;
        if room <= EPSILON {
            return Err(too_tall(&unit, PageOverflow::LineFootnotes));
        }
        unit.scale = (room / unit.height).min(1.);
        Ok(unit)
    }

    fn table(
        &mut self,
        block: &Block,
        header_count: usize,
        together: usize,
    ) -> Result<(), PrintError> {
        let headers = &block.units[..header_count];
        let mut opening = self.used.clone();
        for row in block.units.iter().take(together) {
            opening.add(row, self.notes);
        }
        if self.has_body && !opening.fits(self.height) {
            self.next_column();
        }
        for (index, row) in block.units.iter().enumerate() {
            if index >= header_count {
                let mut probe = self.used.clone();
                probe.add(row, self.notes);
                if row.row_continuation || !probe.fits(self.height) {
                    let mut opening = Probe::default();
                    for row in headers.iter().chain([row]) {
                        opening.add(row, self.notes);
                    }
                    if !opening.fits(self.height) {
                        return Err(too_tall(row, PageOverflow::RowHeaders));
                    }
                    self.close_table(&block.units[..index]);
                    self.next_column();
                    for header in headers {
                        self.place(header, None);
                    }
                }
            }
            self.place(row, (index == 0).then_some(block.index));
        }
        Ok(())
    }

    /// Draw the rule under the last row where a cell goes on in the next page.
    fn close_table(&mut self, rows: &[Unit]) {
        let Some(row) = rows.last() else { return };
        let setup = self.side;
        for &(x, width) in &row.open {
            self.page.items.push(Item {
                x: self.left() + row.left + x * row.scale,
                y: setup.top + self.used.body - TABLE_STROKE * row.scale,
                scale: row.scale,
                content: Content::Fill {
                    color: TABLE_RULE,
                    width,
                    height: TABLE_STROKE,
                },
            });
        }
    }

    fn text(&mut self, block: &Block) -> Result<(), PrintError> {
        let mut index = 0;
        while index < block.units.len() {
            let remaining = &block.units[index..];
            let mut probe = self.used.clone();
            let mut fit = 0;
            for line in remaining {
                probe.add(line, self.notes);
                if !probe.fits(self.height) {
                    break;
                }
                fit += 1;
            }
            if self.has_body && fit < remaining.len().min(2) {
                self.next_column();
                continue;
            }
            if fit == 0 {
                let line = self.squeezed(&remaining[0])?;
                self.place(&line, (index == 0).then_some(block.index));
                index += 1;
                continue;
            }
            if remaining.len() - fit == 1 {
                if fit >= 3 {
                    fit -= 1;
                } else if self.has_body {
                    // A three-line paragraph that can fit intact starts on the next page.
                    let mut probe = Probe::default();
                    for line in remaining {
                        probe.add(line, self.notes);
                    }
                    if probe.fits(self.height) {
                        self.next_column();
                        continue;
                    }
                }
            }
            for (offset, line) in remaining[..fit].iter().enumerate() {
                let anchor = (index + offset == 0).then_some(block.index);
                self.place(line, anchor);
            }
            index += fit;
            if index < block.units.len() {
                self.next_column();
            }
        }
        Ok(())
    }
}
