//! What is on a slide, for a program that writes it in another format: every word as it is
//! shown, with its look, and every form and line with its place.

use std::sync::Arc;

use folio_format::{Chart, ChartKind, Crop, Fill, PageFont, Pattern, TextStyle};
use slide_format::{Id, Kind, Thing};

use super::{
    CELL_PAD_X, CELL_PAD_Y, Layout, Of, STRIP, WHITE, is_special, paint::HAIRLINE, section_height,
    windows::ChartLook,
};
use crate::{
    Rect, chart,
    pagination::{Content, Flow, Pen, Unit},
    pictures,
    projection::{Link, Section},
    shape::{SMALL_CAPITAL, Shaped},
};

/// The colours of a text that says nothing, and of what is less important.
pub const INK: [u8; 3] = crate::pagination::INK;
pub const MUTED: [u8; 3] = crate::pagination::MUTED;
pub const LINK: [u8; 3] = crate::pdf::LINK;

/// The parts of a slide from the back to the front.
pub struct SlideParts {
    /// The colour of the whole slide.
    pub background: Option<Fill>,
    pub parts: Vec<SlidePart>,
}

pub struct SlidePart {
    /// The thing that it is of, and none for what all slides have.
    pub id: Option<Id>,
    pub rect: Rect,
    /// How far it is turned to the right around its middle, in degrees.
    pub turn: f32,
    /// Whether its form is mirrored, from left to right and from top to bottom.
    pub flips: (bool, bool),
    pub has_shadow: bool,
    pub kind: SlidePartKind,
}

pub enum SlidePartKind {
    /// A box or another form, with the words in it.
    Text(TextPart),
    Table(TablePart),
    Picture(PicturePart),
    Line(LinePart),
    Chart(Box<ChartPart>),
}

/// What a text is on the slide.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextOf {
    Thing,
    /// The words above a thing that has a `title`.
    Strip,
    /// A big number, which is a chart everywhere else.
    Figure,
    Footer,
    Number,
    Stamp,
    /// The bar beside the words of a cover.
    Bar,
    Footnotes,
}

pub struct TextPart {
    pub of: TextOf,
    pub fill: Option<Fill>,
    pub border: Option<LineLook>,
    /// The room of its words.
    pub inner: Rect,
    pub vertical: Vertical,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Vertical {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineLook {
    pub color: [u8; 3],
    pub width: f32,
    pub pattern: Pattern,
}

pub struct LinePart {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub look: LineLook,
    pub heads: (bool, bool),
}

pub struct PicturePart {
    pub path: String,
    /// What is not shown of it, with what is too much for its room.
    pub crop: Crop,
    pub opacity: f32,
    pub border: Option<LineLook>,
    pub fill: Option<Fill>,
    /// Where the picture itself is in the room of the part.
    pub image: Rect,
}

pub struct TablePart {
    /// The corner of its first cell.
    pub corner: (f32, f32),
    /// The widths of the columns and the heights of the rows.
    pub columns: Vec<f32>,
    pub rows: Vec<f32>,
    pub headers: usize,
    /// The room at the sides of the words, and above and below them.
    pub pad: (f32, f32),
    /// Those that are not joined to another one.
    pub cells: Vec<CellPart>,
    pub fill: Option<Fill>,
    pub border: Option<LineLook>,
}

/// What a window shows as a chart.
pub struct ChartPart {
    pub chart: folio_format::Chart,
    /// The room of the chart itself.
    pub inner: Rect,
    pub colors: chart::Colors,
    /// The size of its words.
    pub text: f32,
    pub fill: Option<Fill>,
    pub border: Option<LineLook>,
}

pub struct CellPart {
    pub row: usize,
    pub column: usize,
    /// How many rows and columns it covers.
    pub covers: (usize, usize),
    pub fill: Option<[u8; 3]>,
    /// Above, on the right, below and on the left.
    pub lines: [Option<LineLook>; 4],
    pub paragraph: Paragraph,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ParagraphAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

pub struct Paragraph {
    /// How far it stands to the right, and how much further its lines after the first do.
    pub left: f32,
    pub hanging: f32,
    pub align: ParagraphAlign,
    pub size: f32,
    /// From one line to the next, as a multiple of the size.
    pub line_spacing: f32,
    pub space_below: f32,
    pub bold: bool,
    pub ink: [u8; 3],
    /// The bullet or the number before it, with the space after it.
    pub prefix: String,
    pub runs: Vec<PartRun>,
}

pub struct PartRun {
    pub text: String,
    pub style: TextStyle,
    pub color: [u8; 3],
    pub size: f32,
    pub font: PageFont,
    pub is_bold: bool,
    /// Where a click on it goes.
    pub link: Option<String>,
}

impl From<Pen> for LineLook {
    fn from(pen: Pen) -> Self {
        Self {
            color: pen.color,
            width: pen.thickness,
            pattern: pen.dash,
        }
    }
}

impl Layout<'_> {
    /// As [`Layout::paint`] draws it. It has to come before that, which uses the texts up.
    pub(super) fn parts(&self, links: &[Link]) -> SlideParts {
        let style = self.style;
        let area = style.area();
        let mut parts = Vec::new();
        let has_bar = is_special(self.slide) && self.background().is_none();
        if let Some(bar) = self.bar().filter(|_| has_bar) {
            parts.push(SlidePart {
                id: None,
                rect: bar,
                turn: 0.,
                flips: (false, false),
                has_shadow: false,
                kind: SlidePartKind::Text(TextPart {
                    of: TextOf::Bar,
                    fill: Some(Fill::plain(style.accent, 1.)),
                    ..TextPart::new(Rect::default(), Vec::new())
                }),
            });
        }
        for (of, what) in [
            (Of::Footer, TextOf::Footer),
            (Of::Number, TextOf::Number),
            (Of::Stamp, TextOf::Stamp),
        ] {
            let Some(section) = self.texts.get(&of) else {
                continue;
            };
            let (left, top) = self.fixed_place(of);
            let rect = Rect {
                left,
                top,
                width: match of {
                    Of::Footer => area.width * 0.7,
                    Of::Number => area.width * 0.2,
                    _ => area.width,
                },
                height: section_height(section),
            };
            parts.push(SlidePart {
                id: None,
                rect,
                turn: 0.,
                flips: (false, false),
                has_shadow: false,
                kind: SlidePartKind::Text(TextPart {
                    of: what,
                    ..TextPart::new(rect, self.paragraphs(section, style.font, links))
                }),
            });
        }
        if let Some(path) = self.look.get("logo")
            && let Ok(logo) = pictures::load(self.resources, path, Crop::default())
        {
            let room = self.style.logo_room();
            let (image, _) = fitted(logo.size(), room, Some("right"), None);
            let picture = PicturePart {
                path: path.to_owned(),
                crop: Crop::default(),
                opacity: 1.,
                border: None,
                fill: None,
                image,
            };
            parts.push(SlidePart {
                id: None,
                rect: image,
                turn: 0.,
                flips: (false, false),
                has_shadow: false,
                kind: SlidePartKind::Picture(picture),
            });
        }
        let notes: Vec<_> = self
            .notes
            .iter()
            .filter_map(|note| self.paragraph(note, style.font, links))
            .collect();
        if !notes.is_empty() {
            let rect = Rect {
                left: area.left,
                top: self.top_of_notes(),
                width: area.width,
                height: self.notes.iter().map(|note| note.height).sum(),
            };
            parts.push(SlidePart {
                id: None,
                rect,
                turn: 0.,
                flips: (false, false),
                has_shadow: false,
                kind: SlidePartKind::Text(TextPart {
                    of: TextOf::Footnotes,
                    ..TextPart::new(rect, notes)
                }),
            });
        }
        let root = &self.slide.root;
        for thing in root.painted() {
            let ground = root.parent_of(thing.id).map(|(of, _)| of);
            if let Some(ground) = ground.filter(|of| of.kind.is_ground())
                && thing.kind == Kind::Note
                && let Some((from, to, pen)) = self.arrow_of(ground, thing)
            {
                parts.push(line_part(None, from, to, pen, (false, true)));
            }
            if thing.id != root.id {
                self.parts_of(thing, links, &mut parts);
            }
        }
        SlideParts {
            background: self.background(),
            parts,
        }
    }

    fn parts_of(&self, thing: &Thing, links: &[Link], parts: &mut Vec<SlidePart>) {
        let Some(placed) = self.things.iter().find(|placed| placed.id == thing.id) else {
            return;
        };
        let style = self.style;
        let rect = placed.rect;
        let attributes = &thing.attributes;
        let inner = self.inner(thing, rect);
        let fill = attributes.fill(style.accent);
        let fill = fill.or((thing.kind == Kind::Note).then_some(Fill::plain(WHITE, 1.)));
        let border = self.pen(thing).map(LineLook::from);
        let part = |rect, kind| SlidePart {
            id: Some(thing.id),
            rect,
            turn: thing.turn(),
            flips: match thing.outline(1., 1.).is_some() || matches!(thing.kind, Kind::Picture(_)) {
                true => attributes.flips(),
                false => (false, false),
            },
            has_shadow: thing.has_shadow(),
            kind,
        };
        let frame = || TextPart {
            fill,
            border,
            ..TextPart::new(rect, Vec::new())
        };
        match &thing.kind {
            Kind::Line => {
                let Some(pen) = self.pen(thing) else {
                    return;
                };
                let (from, to) = match placed.ends {
                    Some([from, to]) => (from, to),
                    None if rect.height > rect.width => {
                        let x = rect.left + rect.width / 2.;
                        ((x, rect.top), (x, rect.top + rect.height))
                    }
                    None => {
                        let y = rect.top + rect.height / 2.;
                        ((rect.left, y), (rect.left + rect.width, y))
                    }
                };
                let heads = match placed.ends {
                    Some(_) => thing.heads(),
                    None => (false, false),
                };
                parts.push(line_part(Some(thing.id), from, to, pen, heads));
            }
            Kind::Row | Kind::Column | Kind::Circle | Kind::Frame => {
                if fill.is_some() || border.is_some() {
                    parts.push(part(rect, SlidePartKind::Text(frame())));
                }
            }
            Kind::Picture(_) => {
                let Some(Ok(own)) = self.pictures.get(&thing.id) else {
                    return;
                };
                let covers = thing.outline(1., 1.).is_some() || attributes.covers();
                let (image, crop) = fitted(
                    own.size(),
                    inner,
                    attributes.get("align"),
                    covers.then_some(attributes.crop()),
                );
                let picture = PicturePart {
                    path: super::picture_path(thing).unwrap_or_default(),
                    crop: crop.unwrap_or(attributes.crop()),
                    opacity: attributes.opacity(),
                    border,
                    fill,
                    image,
                };
                parts.push(part(rect, SlidePartKind::Picture(picture)));
            }
            Kind::Table => {
                if let Some(table) = self.table_part(thing, links) {
                    let table = TablePart {
                        fill,
                        border,
                        ..table
                    };
                    parts.push(part(rect, SlidePartKind::Table(table)));
                }
            }
            Kind::Window(_) if self.chart(thing.id).is_some() => {
                let Some(chart) = self.chart_to_draw(thing) else {
                    return;
                };
                let ChartLook { colors, text } = self.chart_looks[&thing.id];
                let (kept, _) = chart::series(&chart);
                let size = (inner.width, inner.height);
                // What cannot be drawn says why.
                if let Some(problem) = chart::problem(&chart, &kept, size, text / 11.) {
                    let words = (chart.writer.word)(problem);
                    let part_of = TextPart {
                        inner,
                        vertical: Vertical::Middle,
                        paragraphs: vec![self.one_line(words, text, colors.muted)],
                        ..frame()
                    };
                    parts.push(part(rect, SlidePartKind::Text(part_of)));
                } else if chart.kind == ChartKind::Number {
                    let part_of = TextPart {
                        of: TextOf::Figure,
                        inner,
                        paragraphs: self.big_number(&chart, size, text, &colors),
                        ..frame()
                    };
                    parts.push(part(rect, SlidePartKind::Text(part_of)));
                } else {
                    let chart = ChartPart {
                        chart,
                        inner,
                        colors,
                        text,
                        fill,
                        border,
                    };
                    parts.push(part(rect, SlidePartKind::Chart(Box::new(chart))));
                }
            }
            _ => {
                let section = self.texts.get(&Of::Thing(thing.id));
                let mut paragraphs = section.map_or_else(Vec::new, |section| {
                    // What a window says of itself has no look of its own.
                    let look = self.looks.get(&thing.id);
                    let font = look.map_or(self.style.font, |look| look.style.font);
                    self.paragraphs(section, font, links)
                });
                if !thing.has_words() && !matches!(thing.kind, Kind::Window(_)) {
                    paragraphs.clear();
                }
                let vertical = match attributes.get("vertical") {
                    Some("middle") => Vertical::Middle,
                    Some("bottom") => Vertical::Bottom,
                    Some(_) => Vertical::Top,
                    None if matches!(thing.kind, Kind::Note | Kind::Window(_)) => Vertical::Middle,
                    None => Vertical::Top,
                };
                let text = TextPart {
                    inner,
                    vertical,
                    paragraphs,
                    ..frame()
                };
                parts.push(part(rect, SlidePartKind::Text(text)));
            }
        }
        if let Some(title) = self.texts.get(&Of::Strip(thing.id)) {
            let strip = Rect {
                height: STRIP,
                ..rect
            };
            let room = Rect {
                left: strip.left + super::PAD,
                width: (strip.width - 2. * super::PAD).max(1.),
                ..strip
            };
            let text = TextPart {
                of: TextOf::Strip,
                fill: Some(Fill::plain(style.accent, 1.)),
                vertical: Vertical::Middle,
                ..TextPart::new(room, self.paragraphs(title, style.font, links))
            };
            parts.push(part(strip, SlidePartKind::Text(text)));
        }
    }

    /// A big number as words, for what has no such chart.
    fn big_number(
        &self,
        chart: &Chart,
        (width, height): (f32, f32),
        text: f32,
        colors: &chart::Colors,
    ) -> Vec<Paragraph> {
        let line = |words: String, size: f32, is_bold: bool, ink: [u8; 3]| {
            let mut line = self.one_line(words, size, ink);
            (line.align, line.bold) = (ParagraphAlign::Left, is_bold);
            line.runs[0].is_bold = is_bold;
            line
        };
        let own = chart.title.clone();
        let own = own.map(|title| line(title, text * 13. / 11., true, colors.ink));
        let above = own.as_ref().map_or(0., |own| own.size * own.line_spacing);
        let room = (width, (height - above).max(1.));
        // The font of the slide is nearly as wide as this.
        let mut measure = |text: &str, size: f32| text.chars().count() as f32 * size * 0.55;
        let big = chart::big(chart, room, text / 11., colors, &mut measure);
        let line = |text: chart::Text| line(text.text, text.size, text.bold, text.color);
        let mut below = big.compared.map(line);
        if let (Some(below), Some(change)) = (&mut below, big.change) {
            below.runs[0].text.push_str("  ");
            below.runs.extend(line(change).runs);
        }
        own.into_iter()
            .chain([line(big.number)])
            .chain(below)
            .collect()
    }

    /// One line of words in the middle.
    fn one_line(&self, text: String, size: f32, ink: [u8; 3]) -> Paragraph {
        Paragraph {
            left: 0.,
            hanging: 0.,
            align: ParagraphAlign::Center,
            size,
            line_spacing: 1.2,
            space_below: 0.,
            bold: false,
            ink,
            prefix: String::new(),
            runs: vec![PartRun {
                text,
                style: TextStyle::default(),
                color: ink,
                size,
                font: self.style.font,
                is_bold: false,
                link: None,
            }],
        }
    }

    fn paragraphs(&self, section: &Section, font: PageFont, links: &[Link]) -> Vec<Paragraph> {
        let mut paragraphs = Vec::new();
        for block in &section.blocks {
            match block.flow {
                Flow::Text { .. } => {
                    let own = block.units.first();
                    let own = own.and_then(|unit| self.paragraph(unit, font, links));
                    let space = block.units.last().map_or(0., |unit| unit.space_below);
                    paragraphs.extend(own.map(|own| Paragraph {
                        space_below: space,
                        ..own
                    }));
                }
                Flow::Table { .. } => {}
                _ => {
                    let lines = block.units.iter();
                    paragraphs.extend(lines.filter_map(|unit| self.paragraph(unit, font, links)));
                }
            }
        }
        paragraphs
    }

    /// The whole paragraph that a unit starts.
    fn paragraph(&self, unit: &Unit, font: PageFont, links: &[Link]) -> Option<Paragraph> {
        let (shaped, ink) = unit.items().iter().find_map(|item| match &item.content {
            Content::Text {
                paragraph, color, ..
            } => Some((paragraph, *color)),
            _ => None,
        })?;
        Some(Paragraph {
            left: unit.left(),
            ..self.said(shaped, ink, font, links)
        })
    }

    fn said(
        &self,
        shaped: &Arc<Shaped>,
        ink: [u8; 3],
        font: PageFont,
        links: &[Link],
    ) -> Paragraph {
        let mut prefix = String::new();
        let mut runs: Vec<PartRun> = Vec::new();
        for (range, brush) in shaped.brushes() {
            let text = &shaped.text[range.clone()];
            if range.end <= shaped.prefix_end {
                prefix.push_str(text);
                continue;
            }
            let look = brush.style.look;
            let link = brush.link.and_then(|link| match &links[link] {
                Link::Uri(uri) => Some(uri.clone()),
                Link::Block(_) => None,
            });
            runs.push(PartRun {
                text: text.to_owned(),
                style: brush.style,
                color: match look.color {
                    Some(color) => color.with(self.style.accent),
                    // As it is drawn: on a dark ground a link is white too.
                    None if brush.style.link && ink.iter().any(|part| *part < 200) => LINK,
                    None => ink,
                },
                size: look.size.map_or(shaped.size, |size| size.points())
                    * if brush.is_small { SMALL_CAPITAL } else { 1. },
                font: look.font.unwrap_or(font),
                is_bold: shaped.bold || brush.style.bold,
                link,
            });
        }
        Paragraph {
            left: 0.,
            hanging: match prefix.is_empty() {
                true => 0.,
                false => shaped.hanging(),
            },
            align: match shaped.alignment {
                parley::Alignment::Center => ParagraphAlign::Center,
                parley::Alignment::Right | parley::Alignment::End => ParagraphAlign::Right,
                parley::Alignment::Justify => ParagraphAlign::Justify,
                _ => ParagraphAlign::Left,
            },
            size: shaped.size,
            line_spacing: shaped.line_spacing,
            space_below: 0.,
            bold: shaped.bold,
            ink,
            prefix,
            runs,
        }
    }

    fn table_part(&self, thing: &Thing, links: &[Link]) -> Option<TablePart> {
        let section = self.texts.get(&Of::Thing(thing.id))?;
        let grid = self.tables.get(&thing.id)?;
        let accent = self.style.accent;
        let mut headers = 0;
        let mut rows = Vec::new();
        for block in &section.blocks {
            if let Flow::Table {
                headers: own,
                rows: of,
            } = &block.flow
            {
                if rows.is_empty() {
                    headers = *own;
                }
                rows.extend(of.iter().enumerate().map(|(at, row)| (row, at + 1 == *own)));
            }
        }
        // Tables that follow one another can have other columns. The first one says them.
        let edges = &rows.first()?.0.edges;
        let columns: Vec<_> = edges.windows(2).map(|edge| edge[1] - edge[0]).collect();
        let look = &self.looks[&thing.id];
        let (ink, font) = (look.ink, look.style.font);
        let mut cells = Vec::new();
        for (index, (row, _)) in rows.iter().enumerate() {
            for cell in &row.cells {
                let Some(text) = &cell.text else { continue };
                let end = (index + cell.rows).min(rows.len()) - 1;
                let own = |line: Option<Option<folio_format::CellLine>>| {
                    line.map(|line| {
                        line.map(|line| LineLook {
                            color: line.color.map_or([0; 3], |color| color.with(accent)),
                            width: line.style.width(),
                            pattern: line.style.pattern,
                        })
                    })
                };
                let below = &rows[end];
                let default = match below.1 {
                    true => (accent, 1.25),
                    false => (HAIRLINE, 0.6),
                };
                let default = LineLook {
                    color: default.0,
                    width: default.1,
                    pattern: Pattern::Solid,
                };
                let lines = [
                    own(row.lines.top[cell.columns.start]).flatten(),
                    own(row.lines.sides[cell.columns.end]).flatten(),
                    own(below.0.lines.bottom[cell.columns.start]).unwrap_or(Some(default)),
                    own(row.lines.sides[cell.columns.start]).flatten(),
                ];
                cells.push(CellPart {
                    row: index,
                    column: cell.columns.start,
                    covers: (cell.rows, cell.columns.len()),
                    fill: cell.fill,
                    lines,
                    paragraph: self.said(text, cell.ink.unwrap_or(ink), font, links),
                });
            }
        }
        let heights = grid.rows.windows(2).map(|edge| edge[1] - edge[0]).collect();
        Some(TablePart {
            corner: (*grid.columns.first()?, *grid.rows.first()?),
            columns,
            rows: heights,
            headers,
            pad: (CELL_PAD_X, CELL_PAD_Y),
            cells,
            fill: None,
            border: None,
        })
    }
}

impl TextPart {
    fn new(inner: Rect, paragraphs: Vec<Paragraph>) -> Self {
        Self {
            of: TextOf::Thing,
            fill: None,
            border: None,
            inner,
            vertical: Vertical::Top,
            paragraphs,
        }
    }
}

fn line_part(
    id: Option<Id>,
    from: (f32, f32),
    to: (f32, f32),
    pen: Pen,
    heads: (bool, bool),
) -> SlidePart {
    SlidePart {
        id,
        rect: Rect {
            left: from.0.min(to.0),
            top: from.1.min(to.1),
            width: (to.0 - from.0).abs(),
            height: (to.1 - from.1).abs(),
        },
        turn: 0.,
        flips: (false, false),
        has_shadow: false,
        kind: SlidePartKind::Line(LinePart {
            from,
            to,
            look: pen.into(),
            heads,
        }),
    }
}

/// Where a picture of a slide is in the room inside its frame, and what is cut away of it, also
/// because it fills that room. `size` is that of the whole picture.
pub fn picture_room(thing: &Thing, inner: Rect, (width, height): (f32, f32)) -> (Rect, Crop) {
    let attributes = &thing.attributes;
    let crop = attributes.crop();
    let (across, down) = crop.left_over();
    let covers = thing.outline(1., 1.).is_some() || attributes.covers();
    let size = (width * across, height * down);
    let align = attributes.get("align");
    let (rect, seen) = fitted(size, inner, align, covers.then_some(crop));
    (rect, seen.unwrap_or(crop))
}

/// Where a picture of this size stands in a room. One that covers it fills it, and what is too
/// much is cut away beyond what is cut already.
fn fitted(
    (w, h): (f32, f32),
    room: Rect,
    align: Option<&str>,
    covers: Option<Crop>,
) -> (Rect, Option<Crop>) {
    let (across, down) = (room.width / w, room.height / h);
    if let Some(crop) = covers {
        let scale = across.max(down);
        let whole = f32::from(Crop::WHOLE);
        // The parts of what is left that are too much.
        let more = |shown: f32, all: f32| (1. - shown / (all * scale)).max(0.) / 2.;
        let (more_x, more_y) = (more(room.width, w), more(room.height, h));
        let (left_x, left_y) = crop.left_over();
        let x = (more_x * left_x * whole).round() as u16;
        let y = (more_y * left_y * whole).round() as u16;
        let crop = Crop {
            top: crop.top + y,
            right: crop.right + x,
            bottom: crop.bottom + y,
            left: crop.left + x,
        };
        return (room, Some(crop));
    }
    let scale = across.min(down);
    let (width, height) = (w * scale, h * scale);
    let x = match align {
        Some("left") => 0.,
        Some("right") => room.width - width,
        _ => (room.width - width) / 2.,
    };
    let image = Rect {
        left: room.left + x,
        top: room.top + (room.height - height) / 2.,
        width,
        height,
    };
    (image, None)
}
