use std::{collections::HashMap, ops::Range, sync::Arc};

use folio_format::{
    BlockAlignment, BoxLook, CellLine, ColumnAlignment, ContentsEntry, ContentsPart, Cover, Crop,
    Document, Evaluation, Fade, Fields, Fill, FormulaResult, HouseStyle, Kind, Measure, Node,
    NotePlace, PageFont, Placed, Resources, Run, RunKind, Script, TableLines, TextColor, TextSize,
    TextStyle, Word, document_clause_numbers, is_dark,
    table::{
        CELL_PAD_Y, ColumnMeasure, column_widths, columns, grid, look as table_look, row_height,
        row_lines,
    },
};
use parley::Alignment;
use slide_format::Shape;

use crate::{
    AssetError, Diagnostic, DiagnosticKind, FormulaHint, SourceRange,
    pagination::{
        Apart, Block, BoxGround, Content, Flow, Frame, INK, Item, MUTED, NOTE_GAP, Pen,
        RunningBlock, TABLE_STROKE, TableCell, TableRow, Unit, frame,
    },
    pictures::{self, Picture},
    shape::{
        BODY_SIZE, Brush, INDENT, Indent, LinePicture, NOTE_SIZE, PICTURE, Shaper, Text,
        Typography, Zone,
    },
};

const CELL_RULE: f32 = 0.5;
const CAPTION_GAP: f32 = 4.;
const INK_RULE: [u8; 3] = [177, 181, 187];

type PartPath = Arc<str>;

/// The words that say where something stands and how it looks.
struct Words<'a>(Vec<Word<'a>>);

impl Words<'_> {
    fn get(&self, name: &str) -> Option<&str> {
        let word = self.0.iter().find(|word| word.name == name)?;
        word.value.as_deref()
    }

    /// Two lengths in centimetres, in points.
    fn pair(&self, name: &str, between: char) -> Option<(f32, f32)> {
        let (one, other) = self.get(name)?.split_once(between)?;
        let points = |text: &str| Some(Measure::new(text.parse().ok()?).points());
        Some((points(one)?, points(other)?))
    }

    fn numbers(&self, name: &str) -> Vec<f32> {
        let parts = self.get(name).into_iter().flat_map(|text| text.split(','));
        parts.filter_map(|part| part.parse().ok()).collect()
    }

    fn number(&self, name: &str) -> Option<f32> {
        self.numbers(name).first().copied()
    }

    /// `None` where nothing is said, and `Some(None)` for no line.
    fn line(&self, name: &str) -> Option<Option<CellLine>> {
        CellLine::read(self.get(name)?)
    }

    fn shape(&self) -> Option<Shape> {
        Shape::from_name(self.get("shape")?)
    }

    /// How much of it is there, of one.
    fn opacity(&self) -> f32 {
        let part = self
            .get("transparency")
            .and_then(|part| part.strip_suffix('%'));
        1. - part.and_then(|part| part.parse::<f32>().ok()).unwrap_or(0.) / 100.
    }
}

fn pen(line: CellLine, accent: [u8; 3]) -> Pen {
    Pen {
        color: line.color.map_or([0; 3], |color| color.with(accent)),
        thickness: line.style.width(),
        dash: line.style.pattern,
    }
}

/// What is behind a text or a picture, and around it.
struct Ground {
    shape: Shape,
    corner: Option<f32>,
    fill: Option<Fill>,
    border: Option<Pen>,
    opacity: f32,
    turn: f32,
}

impl Ground {
    /// A picture in its shape, with the line around it over it.
    fn draw_picture(&self, unit: &mut Unit, room: (f32, f32), image: Picture) {
        let outline = || self.shape.outline(room.0, room.1, self.corner);
        let at = |content| Item {
            x: 0.,
            y: 0.,
            scale: 1.,
            content,
        };
        let border = Content::Shape {
            outline: outline(),
            fill: None,
            border: self.border,
        };
        let is_cut = self.shape != Shape::Rectangle;
        let bare = Self {
            border: None,
            ..*self
        };
        bare.draw(unit, room, |unit| {
            if self.opacity < 1. {
                unit.push(at(Content::Faded(self.opacity)));
            }
            if is_cut {
                unit.push(at(Content::Cut(outline())));
            }
            unit.image(image, 0., room.0, room.1);
            for _ in 0..usize::from(self.opacity < 1.) + usize::from(is_cut) {
                unit.push(at(Content::End));
            }
            if self.border.is_some() {
                unit.push(at(border));
            }
        });
    }

    /// Draws it in a room of this size, with what is on it.
    fn draw(&self, unit: &mut Unit, (width, height): (f32, f32), on: impl FnOnce(&mut Unit)) {
        let at = |content, x, y| Item {
            x,
            y,
            scale: 1.,
            content,
        };
        if self.turn != 0. {
            unit.push(at(Content::Turned(self.turn), width / 2., height / 2.));
        }
        if self.fill.is_some() || self.border.is_some() {
            let shape = Content::Shape {
                outline: self.shape.outline(width, height, self.corner),
                fill: self.fill,
                border: self.border,
            };
            unit.push(at(shape, 0., 0.));
        }
        on(unit);
        if self.turn != 0. {
            unit.push(at(Content::End, 0., 0.));
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SourceBlock<'a> {
    path: Option<&'a PartPath>,
    document: &'a Document,
    document_index: usize,
    node: Node<'a>,
    depth: usize,
    quoted: bool,
    /// Code is three blocks: its first line, its text and its last line.
    edge: Option<CodeEdge>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CodeEdge {
    First,
    Last,
}

impl SourceBlock<'_> {
    fn source(self, bytes: Range<usize>) -> SourceRange {
        SourceRange {
            part: self.path.cloned(),
            bytes,
        }
    }
}

fn source_blocks<'a>(
    document: &'a Document,
    path: Option<&'a PartPath>,
    document_index: usize,
) -> Vec<SourceBlock<'a>> {
    let blocks = document.blocks().map(|node| SourceBlock {
        path,
        document,
        document_index,
        node,
        depth: 0,
        quoted: false,
        edge: None,
    });
    each_line(blocks.collect())
}

/// What a header, a footer or a text that stands apart holds.
fn held(block: SourceBlock<'_>) -> Vec<SourceBlock<'_>> {
    let lines = block.node.children().map(|node| SourceBlock {
        node,
        depth: 0,
        quoted: false,
        ..block
    });
    each_line(lines.collect())
}

/// These blocks and those of their items, each before what is in it.
fn each_line(mut pending: Vec<SourceBlock<'_>>) -> Vec<SourceBlock<'_>> {
    let mut blocks = Vec::new();
    pending.reverse();
    while let Some(block) = pending.pop() {
        let kind = block.node.kind();
        if kind != Kind::Blank && !is_block(kind) {
            continue;
        }
        if matches!(kind, Kind::Bullet | Kind::Clause | Kind::Quote) {
            let start = pending.len();
            pending.extend(
                block
                    .node
                    .children()
                    .filter(|node| is_block(node.kind()))
                    .map(|node| SourceBlock {
                        node,
                        depth: block.depth + 1,
                        quoted: kind == Kind::Quote,
                        ..block
                    }),
            );
            pending[start..].reverse();
        }
        let edge = |edge| SourceBlock {
            edge: Some(edge),
            ..block
        };
        match kind {
            Kind::Quote => {}
            Kind::CodeFence => {
                blocks.push(edge(CodeEdge::First));
                if child(block.node, Kind::CodeText).is_some() {
                    blocks.push(block);
                }
                blocks.push(edge(CodeEdge::Last));
            }
            _ => blocks.push(block),
        }
    }
    blocks
}

fn child(node: Node<'_>, kind: Kind) -> Option<Node<'_>> {
    node.children().find(|child| child.kind() == kind)
}

fn is_block(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Paragraph
            | Kind::Heading(_)
            | Kind::Clause
            | Kind::Bullet
            | Kind::Quote
            | Kind::CodeFence
            | Kind::Table
            | Kind::Figure
            | Kind::PageBreak
            | Kind::HorizontalLine
            | Kind::Contents
            | Kind::Repeat
            | Kind::Box
            | Kind::BlockEnd
            | Kind::Header
            | Kind::Footer
            | Kind::TextBox
    )
}

#[derive(Clone, Debug)]
pub(crate) enum Link {
    Block(usize),
    Uri(String),
}

/// A document, the room for its text, and how that looks.
pub(crate) struct Piece<'a> {
    pub path: Option<Arc<str>>,
    pub document: &'a Document,
    pub page: folio_format::Page,
    pub cover: Option<Cover>,
    /// What is not printed counts all the same: its clauses, its notes and its headers.
    pub is_printed: bool,
    pub notes: NotePlace,
    pub look: Look,
}

/// Where the documents stand among the parts of a folio.
#[derive(Default)]
pub(crate) struct Around<'a> {
    /// Every part, as the table of contents sees it.
    pub parts: Vec<ContentsPart<'a>>,
    /// The piece that a part is, or what its first page is called where it is no document.
    pub places: Vec<usize>,
    /// What the first block of the documents is called, after the pages of the other parts.
    pub first_block: usize,
}

/// How a text looks where it says nothing else.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub style: HouseStyle,
    pub bold: bool,
    pub alignment: Alignment,
    pub ink: [u8; 3],
    /// The first line is this much bigger, and has a colour of its own.
    pub lead: Option<(f32, [u8; 3])>,
    /// The colour that cells of a table can name.
    pub accent: [u8; 3],
    /// The room at the sides of the cells of a table.
    pub cell_pad: f32,
    /// The width of its footnotes.
    pub note_width: f32,
    /// What stands before an item of a list.
    pub bullet: &'static str,
}

/// What one document prints, and on what pages.
pub(crate) struct Section {
    pub page: folio_format::Page,
    pub cover: Option<Cover>,
    pub is_printed: bool,
    pub blocks: Vec<Block>,
}

pub(crate) struct Projection<'a> {
    pub title: Option<String>,
    pub sections: Vec<Section>,
    pub notes: Vec<Unit>,
    pub links: Vec<Link>,
    /// The table of contents, with the block each entry points at.
    pub contents: Vec<(ContentsEntry, usize)>,
    /// What the next block would be called.
    pub next_block: usize,
    pub formula_hints: HashMap<SourceRange, FormulaHint>,
    /// How high each header and footer is at a width of the text.
    pub heights: HashMap<(usize, u32), f32>,
    running: Vec<SourceBlock<'a>>,
    names: Names<'a>,
}

/// What the lines of the documents are called.
#[derive(Default)]
struct Names<'a> {
    /// The number of each clause, by its document and its place there.
    numbers: HashMap<(usize, usize), String>,
    /// The block with a label, and its place.
    labels: HashMap<&'a str, (usize, (usize, usize))>,
    /// The lines that start and end the boxes, by their place. Only a start has a look.
    boxes: HashMap<(usize, usize), Option<BoxLook>>,
    assets: HashMap<(&'a str, Crop), Result<Picture, AssetError>>,
}

struct Projector<'a, 'b> {
    fields: &'a Fields,
    evaluation: Evaluation<'a>,
    formula_hints: HashMap<SourceRange, FormulaHint>,
    resources: &'b dyn Resources,
    shaper: &'b mut Shaper,
    diagnostics: &'b mut Vec<Diagnostic>,
    look: Look,
    measure: f32,
    height: f32,
    names: Names<'a>,
    /// The headers and the footers met so far.
    running: Vec<SourceBlock<'a>>,
    /// The number of the page and how many there are, in what stands around the text.
    page: Option<(usize, usize)>,
    /// What the text goes around, from the top of the next line, and whether that is new.
    zones: Vec<(Zone, bool)>,
    setup: folio_format::Page,
    /// How far down the first page the next line is, while that is known.
    down: Option<f32>,
    /// The room below the line before.
    below: f32,
    /// How far the box that the line is in moves it to the right.
    inset: f32,
    /// The room in that box and in those around it, above and below the lines and at their sides.
    boxed: Vec<[f32; 2]>,
    /// The footnotes met so far, each numbered by its place.
    notes: Vec<(SourceBlock<'a>, Node<'a>)>,
    notes_at: NotePlace,
    links: Vec<Link>,
    /// The table of contents, with the block each entry points at. The folio's
    /// first contents line takes it, so a repeated line prints nothing.
    contents: Vec<(ContentsEntry, usize)>,
}

/// Room beside something that the text goes around.
const AROUND: f32 = 9.;
/// The least room that words have beside it.
const LEAST_BESIDE: f32 = 72.;

/// A header or a footer on one page: what stands in its place, and what stands by the corner of
/// the paper.
pub(crate) struct OnPage {
    pub unit: Unit,
    pub apart: Vec<Arc<Apart>>,
    /// It has the number of the page in it.
    pub is_numbered: bool,
}

impl<'a> Projection<'a> {
    /// Lays out one of the headers and the footers for a page with this number.
    pub fn running(
        &mut self,
        index: usize,
        pieces: &[Piece<'a>],
        width: f32,
        page: (usize, usize),
        fields: &'a Fields,
        resources: &dyn Resources,
        shaper: &mut Shaper,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> OnPage {
        let block = self.running[index];
        let look = pieces[block.document_index].look;
        let mut projector = Projector {
            fields,
            evaluation: Evaluation::new(fields),
            formula_hints: std::mem::take(&mut self.formula_hints),
            resources,
            shaper,
            diagnostics,
            look,
            measure: width,
            height: f32::MAX,
            names: std::mem::take(&mut self.names),
            running: Vec::new(),
            page: Some(page),
            zones: Vec::new(),
            setup: Default::default(),
            down: None,
            below: 0.,
            inset: 0.,
            boxed: Vec::new(),
            notes: Vec::new(),
            notes_at: NotePlace::Page,
            links: std::mem::take(&mut self.links),
            contents: Vec::new(),
        };
        let (unit, apart) = projector.stack(block, width);
        self.formula_hints = projector.formula_hints;
        self.names = projector.names;
        self.links = projector.links;
        let has = |node: Node<'_>| {
            let name = child(node, Kind::FieldName).map(Node::text);
            node.kind() == Kind::Field && matches!(name, Some("page" | "pages"))
        };
        OnPage {
            unit,
            apart,
            is_numbered: block.node.descendants().any(has),
        }
    }
}

pub(crate) fn project<'a>(
    pieces: &'a [Piece<'a>],
    fields: &'a Fields,
    resources: &dyn Resources,
    shaper: &mut Shaper,
    diagnostics: &mut Vec<Diagnostic>,
    links: Vec<Link>,
    around: Around<'_>,
) -> Projection<'a> {
    let documents = || pieces.iter().map(|piece| piece.document);
    let blocks: Vec<_> = pieces
        .iter()
        .enumerate()
        .map(|(index, piece)| source_blocks(piece.document, piece.path.as_ref(), index))
        .collect();
    let style = fields.numbering_style();
    let numbers: HashMap<_, _> = document_clause_numbers(documents(), &style)
        .map(|(index, number)| {
            (
                (index, number.clause.node.span().start),
                number.display.into_owned(),
            )
        })
        .collect();
    let first_block = around.first_block;
    let entries = folio_format::contents(&around.parts, fields).unwrap_or_default();
    let contents: Vec<_> = if entries.is_empty() {
        Vec::new()
    } else {
        let places: HashMap<_, _> = blocks
            .iter()
            .flatten()
            .zip(first_block..)
            .map(|(block, index)| ((block.document_index, block.node.span().start), index))
            .collect();
        entries
            .into_iter()
            .map(|entry| {
                let place = around.places[entry.part];
                let target = match around.parts[entry.part] {
                    ContentsPart::Named(..) => place + entry.start,
                    _ => places[&(place, entry.start)],
                };
                (entry, target)
            })
            .collect()
    };
    let targets = contents.clone();
    let mut boxes = HashMap::new();
    for (index, document) in documents().enumerate() {
        for one in document.boxes() {
            boxes.insert((index, one.start.span().start), Some(one.look()));
            boxes.insert((index, one.end.span().start), None);
        }
    }
    let mut projector = Projector {
        fields,
        evaluation: Evaluation::new(fields),
        formula_hints: HashMap::new(),
        resources,
        shaper,
        diagnostics,
        look: pieces[0].look,
        measure: 0.,
        height: 0.,
        names: Names {
            numbers,
            boxes,
            ..Names::default()
        },
        running: Vec::new(),
        page: None,
        zones: Vec::new(),
        setup: pieces[0].page,
        down: Some(0.),
        below: 0.,
        inset: 0.,
        boxed: Vec::new(),
        notes: Vec::new(),
        notes_at: NotePlace::Page,
        links,
        contents,
    };
    for (&block, index) in blocks.iter().flatten().zip(first_block..) {
        if let Some(label) = block.node.label() {
            let place = (block.document_index, block.node.span().start);
            projector
                .names
                .labels
                .entry(label)
                .or_insert((index, place));
        }
    }
    let style = *projector.shaper.style();
    let mut index = first_block..;
    let mut heights = HashMap::new();
    let mut sections = blocks
        .into_iter()
        .zip(pieces)
        .map(|(blocks, piece)| {
            let page = piece.page;
            projector.look = piece.look;
            projector.shaper.set_style(piece.look.style);
            projector.measure = page.column_width();
            projector.height = page.text_height();
            projector.zones.clear();
            projector.down = Some(0.);
            projector.below = 0.;
            projector.inset = 0.;
            projector.setup = page;
            projector.notes_at = piece.notes;
            let first = projector.running.len();
            let own = blocks.iter().zip(&mut index).enumerate();
            let mut own: Vec<_> = own
                .map(|(place, (block, index))| {
                    let next = blocks.get(place + 1).copied();
                    projector.block(index, *block, next, place == 0)
                })
                .collect();
            frame(&mut own, piece.look.accent);
            // Those of the documents before hold here too.
            let width = page.text_width();
            for index in 0..projector.running.len() {
                let key = (index, width.to_bits());
                if index >= first || !heights.contains_key(&key) {
                    let height = projector.running_height(index, width);
                    heights.insert(key, height);
                }
            }
            Section {
                page,
                cover: piece.cover,
                is_printed: piece.is_printed,
                blocks: own,
            }
        })
        .collect::<Vec<_>>();
    projector.shaper.set_style(style);
    let mut notes = Vec::new();
    let mut has_notes = vec![false; pieces.len()];
    for (id, (block, note)) in std::mem::take(&mut projector.notes).into_iter().enumerate() {
        let mut unit = Unit::new(0., block.source(note.span())).of_note();
        let text = projector.inline(block, note, Prefix::Note(id + 1));
        let shaped = Arc::new(projector.shaper.shape(
            text,
            pieces[block.document_index].look.note_width,
            Typography {
                size: NOTE_SIZE,
                single: true,
                ..Typography::default()
            },
            projector.diagnostics,
        ));
        let ink = pieces[block.document_index].look.ink;
        if pieces[block.document_index].notes == NotePlace::End {
            let section = &mut sections[block.document_index];
            let mut units: Vec<_> = (0..shaped.lines.len())
                .map(|line| {
                    let source = shaped.lines[line].source.clone();
                    let mut unit = Unit::new(0., source).of_note();
                    unit.line(shaped.clone(), line, 0., 0., ink);
                    unit
                })
                .collect();
            if let Some(last) = units.last_mut() {
                last.space_below = NOTE_GAP;
            }
            if !std::mem::replace(&mut has_notes[block.document_index], true) {
                let first = units.remove(0);
                units.insert(0, first.first_of_notes(section.page.column_width()));
            }
            section.blocks.push(Block {
                index: usize::MAX,
                flow: Flow::Text {
                    heading: false,
                    leads: false,
                },
                units,
                frame: None,
            });
        } else {
            unit.paragraph(shaped, 0., 0., ink);
        }
        notes.push(unit);
    }
    Projection {
        title: fields.value("title").map(str::to_owned),
        sections,
        notes,
        links: projector.links,
        contents: targets,
        next_block: index.start,
        formula_hints: projector.formula_hints,
        heights,
        running: projector.running,
        names: projector.names,
    }
}

enum Prefix<'a> {
    None,
    List {
        bullet: bool,
        number: Option<&'a str>,
    },
    Note(usize),
}

struct Substitution {
    span: Range<usize>,
    text: String,
    highlight: bool,
    error: bool,
    link: Option<usize>,
    note: Option<usize>,
    /// The number of a footnote.
    raised: bool,
    picture: Option<usize>,
}

impl<'a> Projector<'a, '_> {
    fn diagnose(&mut self, kind: DiagnosticKind, source: SourceRange) {
        self.diagnostics.push(Diagnostic { kind, source });
    }

    /// Only a link that leaves the document looks like one on paper. A
    /// reference to a clause reads as the words around it.
    fn on_paper(&self, style: TextStyle, link: Option<usize>) -> TextStyle {
        TextStyle {
            link: link.is_some_and(|link| matches!(self.links[link], Link::Uri(_))),
            ..style
        }
    }

    fn link(&mut self, link: Link) -> usize {
        let index = self.links.len();
        self.links.push(link);
        index
    }

    fn inline(&mut self, block: SourceBlock<'a>, node: Node<'a>, prefix: Prefix<'_>) -> Text {
        let code = child(node, Kind::CodeText).filter(|_| node.kind() == Kind::CodeFence);
        let mut text = Text::new(block.source(code.unwrap_or(node).span()));
        // The number of a line looks like the line.
        let look = self.shaper.style().look(node, block.depth);
        let own = Brush {
            style: TextStyle {
                look,
                ..TextStyle::default()
            },
            ..Brush::default()
        };
        if matches!(node.kind(), Kind::Repeat | Kind::Box | Kind::BlockEnd) {
            // The records are not known, or it has no end, so the line is there as it is written.
            let written = node.text().trim();
            self.diagnose(
                DiagnosticKind::NotRepeated(written.into()),
                block.source(node.span()),
            );
            let mut highlighted = own;
            highlighted.style.highlight = true;
            text.push(written, node.span(), false, highlighted);
            return text;
        }
        let mut sources = Vec::new();
        for child in node.children().take_while(|child| !is_block(child.kind())) {
            sources.push(child);
        }
        let mut prefix_skip = 0;
        match prefix {
            Prefix::None => {}
            Prefix::List { bullet, number } => {
                if bullet {
                    let start = node.span().start + node.text().len()
                        - node.text().trim_start_matches([' ', '\t']).len();
                    text.push(self.look.bullet, start..start + 2, false, own);
                }
                if let Some(number) = number {
                    let token = sources
                        .iter()
                        .find(|child| {
                            matches!(child.kind(), Kind::LiteralNumber | Kind::AutomaticNumber)
                        })
                        .unwrap();
                    let span = token.span();
                    text.push(
                        number,
                        span.clone(),
                        token.kind() == Kind::LiteralNumber,
                        own,
                    );
                    // Both number spellings have a single structural separator.
                    prefix_skip = span.end + 1;
                    text.push(" ", span.end..prefix_skip, true, own);
                }
                text.prefix_end = text.text.len();
            }
            Prefix::Note(number) => {
                let mark = node.children().next().unwrap().span();
                text.push(&format!("{number}. "), mark, false, own);
                text.prefix_end = text.text.len();
            }
        }

        let mut runs: Vec<Run> = if node.kind() == Kind::CodeFence || sources.is_empty() {
            node.visible_runs()
        } else {
            sources
                .iter()
                .flat_map(|child| child.visible_runs())
                .collect()
        };
        let accent = self.look.accent;
        for run in &mut runs {
            if let RunKind::Visible(style) = &mut run.kind {
                style.look = look.with(style.look);
                for color in [&mut style.look.color, &mut style.look.fill] {
                    *color = color.map(|color| TextColor::Rgb(color.with(accent)));
                }
            }
        }
        let mut links = Vec::new();
        let mut substitutions = Vec::new();
        let mut note_end = 0;
        for item in sources
            .into_iter()
            .flat_map(|node| std::iter::once(node).chain(node.descendants()))
        {
            let span = item.span();
            // What a footnote holds is its own text.
            if span.start < note_end {
                continue;
            }
            match item.kind() {
                Kind::Link | Kind::Autolink => {
                    let raw = child(item, Kind::Target).unwrap().text();
                    let uri = if item.kind() == Kind::Autolink {
                        folio_format::autolink_href(raw).into_owned()
                    } else {
                        unescape(raw)
                    };
                    let link = self.link(Link::Uri(uri));
                    links.push((span, link));
                }
                Kind::CrossReference => {
                    let target = &child(item, Kind::Target).unwrap().text()[1..];
                    let destination = self.names.labels.get(target).copied();
                    let link = destination.map(|(index, _)| self.link(Link::Block(index)));
                    let implicit = child(item, Kind::LinkText).is_none();
                    let number = destination
                        .and_then(|(_, place)| self.names.numbers.get(&place))
                        .map(|number| folio_format::reference_text(number).to_owned());
                    if destination.is_none() || implicit && number.is_none() {
                        self.diagnose(
                            DiagnosticKind::UnresolvedCrossReference(target.into()),
                            block.source(span.clone()),
                        );
                    }
                    if implicit {
                        substitutions.push(Substitution {
                            span,
                            text: number.unwrap_or_else(|| format!("[{target}]")),
                            highlight: false,
                            error: false,
                            link,
                            note: None,
                            raised: false,
                            picture: None,
                        });
                    } else if let Some(link) = link {
                        links.push((span, link));
                    }
                }
                Kind::Picture => {
                    let picture = self.line_picture(block, item);
                    let alt = child(item, Kind::Alt).map_or("", Node::text);
                    substitutions.push(Substitution {
                        span,
                        text: match picture {
                            Some(_) => PICTURE.into(),
                            None => unescape(alt),
                        },
                        highlight: false,
                        error: false,
                        link: None,
                        note: None,
                        raised: false,
                        picture: picture.map(|picture| {
                            text.pictures.push(picture);
                            text.pictures.len() - 1
                        }),
                    });
                }
                Kind::Field | Kind::Formula => {
                    let name = child(item, Kind::FieldName).map(Node::text);
                    let expression = item.formula().map(|formula| formula.body).or_else(|| {
                        self.fields
                            .get(name?)
                            .and_then(folio_format::FieldValue::formula)
                    });
                    let result =
                        if let (Some(name @ ("page" | "pages")), Some(page)) = (name, self.page) {
                            let number = if name == "page" { page.0 } else { page.1 };
                            FormulaResult::Filled(number.to_string())
                        } else if let Some(name) = name {
                            self.evaluation.field(name)
                        } else {
                            self.evaluation.inline(expression.unwrap())
                        };
                    if let Some(expression) = expression {
                        self.formula_hints.insert(
                            block.source(span.clone()),
                            FormulaHint {
                                expression: expression.trim().into(),
                                error: match &result {
                                    FormulaResult::Error(error) => Some(error.clone()),
                                    _ => None,
                                },
                            },
                        );
                    }
                    let (text, highlight, error) = match result {
                        FormulaResult::Filled(text) => (text, false, false),
                        FormulaResult::Unfilled if expression.is_some() => {
                            self.diagnose(
                                DiagnosticKind::UnfilledFormula(expression.unwrap().trim().into()),
                                block.source(span.clone()),
                            );
                            (FormulaResult::unfilled_label(), true, false)
                        }
                        FormulaResult::Unfilled => {
                            let name = name.unwrap();
                            self.diagnose(
                                DiagnosticKind::UnfilledField(name.into()),
                                block.source(span.clone()),
                            );
                            (format!("[{name}]"), true, false)
                        }
                        FormulaResult::Error(error) => {
                            self.diagnose(
                                DiagnosticKind::FormulaError(error),
                                block.source(span.clone()),
                            );
                            (FormulaResult::error_label(), false, true)
                        }
                    };
                    substitutions.push(Substitution {
                        span,
                        text,
                        highlight,
                        error,
                        link: None,
                        note: None,
                        raised: false,
                        picture: None,
                    });
                }
                // What the document became has none of those whose records are known.
                Kind::RecordValue => {
                    let written = item.text().trim();
                    self.diagnose(
                        DiagnosticKind::NotRepeated(written.into()),
                        block.source(span.clone()),
                    );
                    substitutions.push(Substitution {
                        span,
                        text: written.into(),
                        highlight: true,
                        error: false,
                        link: None,
                        note: None,
                        raised: false,
                        picture: None,
                    });
                }
                // What stands around the text has none.
                Kind::Footnote if self.page.is_some() => {
                    note_end = span.end;
                    substitutions.push(Substitution {
                        span,
                        text: String::new(),
                        highlight: false,
                        error: false,
                        link: None,
                        note: None,
                        raised: false,
                        picture: None,
                    });
                }
                Kind::Footnote => {
                    let id = self.notes.len();
                    self.notes.push((block, item));
                    note_end = span.end;
                    substitutions.push(Substitution {
                        span,
                        text: (id + 1).to_string(),
                        highlight: false,
                        error: false,
                        link: None,
                        // One at the end takes no room on the page of its sentence.
                        note: (self.notes_at == NotePlace::Page).then_some(id),
                        raised: true,
                        picture: None,
                    });
                }
                _ => {}
            }
        }

        let mut replacements = substitutions.into_iter().peekable();
        let mut links = links.into_iter().peekable();
        let mut skip = prefix_skip;
        for run in &runs {
            while links
                .peek()
                .is_some_and(|(span, _)| span.end <= run.source.start)
            {
                links.next();
            }
            let enclosing = links
                .peek()
                .filter(|(span, _)| span.start <= run.source.start)
                .map(|(_, link)| *link);
            if replacements
                .peek()
                .is_some_and(|replacement| replacement.span.start <= run.source.start)
            {
                let replacement = replacements.next().unwrap();
                let index = runs.partition_point(|run| run.source.end <= replacement.span.start);
                let mut style = runs[index..]
                    .iter()
                    .take_while(|run| run.source.start < replacement.span.end)
                    .find_map(|run| match run.kind {
                        RunKind::Visible(style) => Some(style),
                        RunKind::Break | RunKind::Hidden => None,
                    })
                    .unwrap_or(TextStyle {
                        look,
                        ..TextStyle::default()
                    });
                style.highlight |= replacement.highlight;
                if replacement.raised {
                    style.script = Script::Super;
                }
                let link = replacement.link.or(enclosing);
                text.push_words(
                    &replacement.text,
                    replacement.span.clone(),
                    false,
                    Brush {
                        style: self.on_paper(style, link),
                        link,
                        note: replacement.note,
                        error: replacement.error,
                        picture: replacement.picture,
                        ..Brush::default()
                    },
                );
                skip = replacement.span.end;
            }
            if run.source.start < skip {
                continue;
            }
            if run.kind == RunKind::Break {
                text.push("\n", run.source.clone(), false, Brush::default());
            }
            if let RunKind::Visible(style) = run.kind {
                let source = run.source.clone();
                let original = &block.document.source()[source.clone()];
                if let Some(code) = code {
                    let brush = Brush {
                        style,
                        ..Brush::default()
                    };
                    let mut start = source.start;
                    for line in original.split_inclusive('\n') {
                        let words = line.trim_end_matches(['\r', '\n']);
                        let words = folio_format::code_in_item(node, words);
                        let end = start + line.trim_end_matches(['\r', '\n']).len();
                        text.push(words, end - words.len()..end, true, brush);
                        start += line.len();
                        // What ends the last line starts no other one.
                        if start < code.span().end {
                            text.push("\n", end..start, false, brush);
                        }
                    }
                    continue;
                }
                text.push_words(
                    original,
                    source,
                    true,
                    Brush {
                        style: self.on_paper(style, enclosing),
                        link: enclosing,
                        ..Brush::default()
                    },
                );
            }
        }
        text
    }

    fn block(
        &mut self,
        index: usize,
        block: SourceBlock<'a>,
        next: Option<SourceBlock<'a>>,
        is_first: bool,
    ) -> Block {
        let node = block.node;
        let quote = block.quoted;
        let depth = block.depth;
        let style = *self.shaper.style();
        let [indent, right, first] = match quote {
            true => [depth as f32 * INDENT, 0., 0.],
            false => style.stand(node, depth),
        };
        let left = indent.min(self.measure * 0.75);
        let width = (self.measure - left - right).max(self.measure * 0.1);
        let source = block.source(node.span());
        let line = style.line_look(node, depth);
        // Between two lines is the larger of their two rooms, as in Word.
        let above = (line.above.map_or(0., Measure::value) - self.below).max(0.);
        let alignment = match style.alignment(node, depth) {
            Some(BlockAlignment::Center) => Alignment::Center,
            Some(BlockAlignment::Right) => Alignment::Right,
            Some(BlockAlignment::Justify) => Alignment::Justify,
            None if node.has_alignment() => Alignment::Left,
            None => self.look.alignment,
        };
        for (zone, is_new) in &mut self.zones {
            if !std::mem::take(is_new) {
                zone.top -= above;
                zone.bottom -= above;
            }
        }
        // What leaves no room for words beside it has them below.
        let measure = self.measure;
        let is_narrow =
            move |zone: &Zone| measure - zone.left.max(left) - zone.right.max(right) < LEAST_BESIDE;
        let is_apart = node.kind() == Kind::TextBox || node.placed().is_some();
        let edge = match block.edge {
            Some(CodeEdge::First) => Some(Some(BoxLook::CODE)),
            Some(CodeEdge::Last) => Some(None),
            None => {
                let place = (block.document_index, node.span().start);
                self.names.boxes.get(&place).copied()
            }
        };
        let was_inset = self.inset;
        let mut blocked = 0_f32;
        if !is_apart {
            let mut narrow: Vec<_> = self.zones.iter().map(|(zone, _)| *zone).collect();
            // Nothing stands beside a box.
            narrow.retain(|zone| edge.is_some() || is_narrow(zone));
            narrow.sort_by(|a, b| a.top.total_cmp(&b.top));
            for zone in narrow {
                if zone.top < blocked + style.size {
                    blocked = blocked.max(zone.bottom);
                }
            }
            for (zone, _) in &mut self.zones {
                zone.top -= blocked;
                zone.bottom -= blocked;
            }
            self.zones.retain(|(zone, _)| zone.bottom > 0.);
        }
        let mut frame = None;
        let (mut flow, mut units) = match node.kind() {
            Kind::Blank => {
                let mut start = node.span().start;
                let units = node
                    .text()
                    .split_inclusive('\n')
                    .map(|line| {
                        let end = start + line.len();
                        let text = Text::new(block.source(start..end));
                        start = end;
                        let shaped = Arc::new(self.shaper.shape(
                            text,
                            width,
                            Typography::default(),
                            self.diagnostics,
                        ));
                        let mut unit = Unit::new(left, shaped.lines[0].source.clone());
                        unit.line(shaped, 0, 0., 0., INK);
                        unit.space_below = style.paragraph_spacing;
                        unit
                    })
                    .collect();
                (Flow::Blank, units)
            }
            _ if let Some(look) = edge => {
                let bytes = match block.edge {
                    None => node.span(),
                    Some(CodeEdge::First) => folio_format::code_edges(node).0,
                    Some(CodeEdge::Last) => {
                        let end = node.span().end;
                        folio_format::code_edges(node).1.unwrap_or(end..end)
                    }
                };
                // Code that nothing ends has no line there.
                let is_line = !bytes.is_empty();
                let source = block.source(bytes);
                let empty = Arc::new(self.shaper.shape(
                    Text::new(source.clone()),
                    width,
                    Typography::default(),
                    self.diagnostics,
                ));
                // The edge is in the middle of its line, so half of that is outside the box.
                let half = empty.lines[0].bounds.height / 2.;
                let mut unit = Unit::new(left, source);
                let flow = match look {
                    Some(look) => {
                        let [up, side] = look.padding;
                        let pad = [up.max(half), side.min(self.measure * 0.2)];
                        let accent = self.look.accent;
                        let ground = BoxGround {
                            left: left + self.inset,
                            width: (self.measure - left).max(self.measure * 0.1),
                            fill: look.fill.map(|fill| fill.with(accent)),
                            border: look.border.map(|line| pen(line, accent)),
                            corner: look.corner,
                            pad: pad[0],
                        };
                        self.measure -= pad[1] * 2.;
                        self.inset += pad[1];
                        self.boxed.push(pad);
                        unit.line(empty, 0, 0., 0., INK);
                        unit.height = half + pad[0];
                        Flow::BoxStart(Arc::new(ground))
                    }
                    None => {
                        let [up, side] = self.boxed.pop().unwrap_or_default();
                        self.measure += side * 2.;
                        self.inset -= side;
                        // The room in the box is all there is below its last line.
                        self.pass(-self.below);
                        if is_line {
                            unit.line(empty, 0, 0., up - half, INK);
                        }
                        unit.height = up + if is_line { half } else { 0. };
                        unit.space_below = style.paragraph_spacing;
                        Flow::BoxEnd
                    }
                };
                (flow, vec![unit])
            }
            Kind::PageBreak => (Flow::Break, vec![Unit::new(left, source)]),
            Kind::Header | Kind::Footer => {
                let index = self.running.len();
                self.running.push(block);
                let block = RunningBlock {
                    index,
                    is_footer: node.kind() == Kind::Footer,
                    pages: node.running_pages(),
                };
                (Flow::Running(block), Vec::new())
            }
            Kind::HorizontalLine => self.apart_or(block, |own| own.rule(block, left, width)),
            Kind::TextBox => self.apart_or(block, |own| own.text_box(block, left, width)),
            Kind::Figure => self.apart_or(block, |own| own.figure(block, left, alignment)),
            Kind::Contents => (Flow::Contents, self.contents(source)),
            Kind::Table => {
                let headers = node
                    .children()
                    .take_while(|row| row.kind() == Kind::HeaderRow)
                    .count();
                let rows = self.table(block, left, width);
                self.pass(rows.iter().map(TableRow::height).sum());
                (Flow::Table { headers, rows }, Vec::new())
            }
            _ => {
                let look = style.look(node, depth);
                let size = look
                    .size
                    .map_or(style.line_size(node.kind()), TextSize::points);
                // The shaper takes sizes beside text of 12 points.
                let lead = self.look.lead.filter(|_| is_first);
                let size = size * BODY_SIZE / style.size * lead.map_or(1., |(scale, _)| scale);
                let ink = match lead {
                    Some((_, ink)) => ink,
                    None if quote => MUTED,
                    None => self.look.ink,
                };
                let bullet = node.kind() == Kind::Bullet;
                let place = (block.document_index, node.span().start);
                let number = self.names.numbers.get(&place).cloned();
                let text = self.inline(
                    block,
                    node,
                    Prefix::List {
                        bullet,
                        number: number.as_deref(),
                    },
                );
                let hanging = (-first).max(0.);
                // A line read from right to left stands from the right.
                let (left, right, before) = match folio_format::is_right_to_left(&text.text) {
                    true => (right, left, 0.),
                    false => (left, right, hanging),
                };
                let is_heading = matches!(node.kind(), Kind::Heading(_));
                let zones = self.zones.iter().map(|(zone, _)| *zone);
                let zones = zones.filter(|zone| !is_narrow(zone)).map(|zone| Zone {
                    left: (zone.left - left + before).max(0.),
                    right: (zone.right - right + hanging - before).max(0.),
                    ..zone
                });
                let zones: Vec<_> = zones.collect();
                let shaped = Arc::new(
                    self.shaper.shape(
                        text,
                        width + hanging,
                        Typography {
                            single: false,
                            size,
                            bold: look
                                .bold
                                .unwrap_or(self.look.bold || lead.is_some() || is_heading),
                            alignment,
                            indent: match line.first_line {
                                None => Indent::Prefix,
                                Some(_) if first < 0. => Indent::Others(hanging),
                                Some(_) => Indent::First(first),
                            },
                            line_spacing: line.line_spacing.map(Measure::value),
                            tabs: &node.tabs(),
                            zones: &zones,
                        },
                        self.diagnostics,
                    ),
                );
                let mut units: Vec<_> = shaped
                    .lines
                    .iter()
                    .enumerate()
                    .map(|(line, geometry)| {
                        let mut unit = Unit::new(left - before, geometry.source.clone());
                        unit.line(shaped.clone(), line, 0., 0., ink);
                        unit
                    })
                    .collect();
                if let Some(last) = units.last_mut() {
                    let is_before_item = next.is_some_and(|next| {
                        let is_item = matches!(next.node.kind(), Kind::Bullet | Kind::Clause);
                        is_item || next.depth > depth && next.node.kind() != Kind::Blank
                    });
                    last.space_below = match quote {
                        true => style.paragraph_spacing,
                        false => style.below(node, depth, is_before_item),
                    };
                }
                if line.has_box() {
                    frame = Some(Frame {
                        look: line,
                        left: left - before,
                        width: width + hanging,
                    });
                }
                (
                    Flow::Text {
                        heading: is_heading,
                        leads: node.leads(),
                    },
                    units,
                )
            }
        };
        self.below = match flow {
            Flow::Apart(_) | Flow::Running(_) => self.below,
            _ => units.last().map_or(0., |last| last.space_below),
        };
        if let Some(first) = units.first_mut() {
            first.space_above = above + blocked;
            let height = units
                .iter()
                .map(|unit| unit.placed_height() + unit.space_below)
                .sum();
            self.pass(height);
            self.down = self.down.map(|down| down + above + blocked);
        }
        if matches!(flow, Flow::Break) {
            self.zones.clear();
            self.down = Some(0.);
        }
        if was_inset != 0. && edge.is_none() {
            for unit in &mut units {
                unit.set_left(unit.left() + was_inset);
            }
            if let Flow::Table { rows, .. } = &mut flow {
                rows.iter_mut().for_each(|row| row.left += was_inset);
            }
            if let Some(frame) = &mut frame {
                frame.left += was_inset;
            }
        }
        Block {
            index,
            flow,
            units,
            frame,
        }
    }

    /// Goes on below something this high.
    fn pass(&mut self, height: f32) {
        self.down = self.down.map(|down| down + height);
        for (zone, _) in &mut self.zones {
            zone.top -= height;
            zone.bottom -= height;
        }
        self.zones.retain(|(zone, _)| zone.bottom > 0.);
    }

    /// Something that stands in the text or apart from it, with how wide it is.
    fn apart_or(
        &mut self,
        block: SourceBlock<'a>,
        draw: impl FnOnce(&mut Self) -> (Unit, f32),
    ) -> (Flow, Vec<Unit>) {
        let node = block.node;
        let wraps = node.apart().iter().any(|word| word.name == "wrap");
        let placed = node.placed();
        // A picture at one side with the text beside it.
        let at_side =
            wraps && node.has_alignment() && node.alignment() != Some(BlockAlignment::Center);
        if placed.is_none() && !(node.kind() == Kind::Figure && at_side) {
            return (Flow::Atom, vec![draw(self).0]);
        }
        let zones = std::mem::take(&mut self.zones);
        let (mut unit, width) = draw(self);
        self.zones = zones;
        unit.set_left(0.);
        let placed = placed.unwrap_or(Placed {
            at: [
                match node.alignment() {
                    Some(_) => Measure::of_points(self.inset + self.measure - width),
                    None => Measure::of_points(self.inset),
                },
                Measure::ZERO,
            ],
            on_page: false,
            size: None,
            around: true,
            layer: 0,
        });
        let at = placed.at.map(Measure::points);
        let setup = self.setup;
        // From the margin, and from the top of the next line if that is known.
        let from = match placed.on_page {
            true => self
                .down
                .map(|down| (at[0] - setup.left - self.inset, at[1] - setup.top - down)),
            false => Some((at[0] - self.inset, at[1])),
        };
        if let Some((x, y)) = from.filter(|_| placed.around) {
            let is_left = x + width / 2. < self.measure / 2.;
            let zone = Zone {
                top: y - 1.,
                bottom: y + unit.height + AROUND / 2.,
                left: if is_left { x + width + AROUND } else { 0. },
                right: if is_left {
                    0.
                } else {
                    self.measure - x + AROUND
                },
            };
            if zone.bottom > 0. && zone.left.max(zone.right) > 0. {
                self.zones.push((zone, true));
            }
        }
        let apart = Apart {
            unit,
            at: (at[0], at[1]),
            on_page: placed.on_page,
            layer: placed.layer,
        };
        (Flow::Apart(Arc::new(apart)), Vec::new())
    }

    /// All that a header, a footer or a text that stands apart holds, one below the other, and
    /// what stands by the corner of the paper.
    fn stack(&mut self, block: SourceBlock<'a>, width: f32) -> (Unit, Vec<Arc<Apart>>) {
        let before = (self.measure, self.height, self.down, self.below);
        let boxed = (
            std::mem::take(&mut self.inset),
            std::mem::take(&mut self.boxed),
        );
        let zones = std::mem::take(&mut self.zones);
        (self.measure, self.height, self.down, self.below) = (width, f32::MAX, None, 0.);
        let lines = held(block);
        let own = lines.iter().enumerate();
        let own = own.map(|(place, line)| {
            self.block(usize::MAX, *line, lines.get(place + 1).copied(), false)
        });
        let mut blocks: Vec<_> = own.collect();
        (self.measure, self.height, self.down, self.below) = before;
        (self.inset, self.boxed) = boxed;
        self.zones = zones;
        frame(&mut blocks, self.look.accent);
        let new = || Unit::new(0., block.source(block.node.span()));
        let (mut behind, mut text, mut over) = (new(), new(), new());
        let (mut on_page, mut waiting) = (Vec::new(), Vec::new());
        // The boxes that the lines are in, with what was there before each and its top.
        let mut open: Vec<(Arc<BoxGround>, usize, f32)> = Vec::new();
        let (mut y, mut below) = (0., 0.);
        let mut place = |waiting: &mut Vec<Arc<Apart>>, y: f32| {
            for apart in waiting.drain(..) {
                let layer = if apart.layer < 0 {
                    &mut behind
                } else {
                    &mut over
                };
                layer.absorb(&apart.unit, apart.at.0, y + apart.at.1);
            }
        };
        for block in blocks {
            let units = match block.flow {
                Flow::Apart(apart) if apart.on_page => {
                    on_page.push(apart);
                    continue;
                }
                Flow::Apart(apart) => {
                    waiting.push(apart);
                    continue;
                }
                Flow::Break | Flow::Running(_) | Flow::Contents => continue,
                Flow::BoxStart(ground) => {
                    y += below + block.units[0].space_above;
                    place(&mut waiting, y);
                    below = 0.;
                    let unit = &block.units[0];
                    let top = y + unit.height - ground.pad;
                    open.push((ground, text.items().len(), top));
                    text.absorb(unit, 0., y);
                    y += unit.height;
                    continue;
                }
                Flow::BoxEnd => {
                    let unit = &block.units[0];
                    y += unit.space_above;
                    if let Some((ground, at, top)) = open.pop() {
                        let bottom = y + ground.pad;
                        text.put_behind(at, ground.item(0., top, bottom - top));
                    }
                    text.absorb(unit, 0., y);
                    y += unit.height;
                    below = unit.space_below;
                    continue;
                }
                Flow::Table { rows, .. } => {
                    let rows = rows.iter().enumerate();
                    rows.map(|(at, row)| row.whole(at == 0)).collect()
                }
                _ => block.units,
            };
            for unit in &units {
                y += below + unit.space_above;
                place(&mut waiting, y);
                text.absorb(unit, 0., y);
                y += unit.placed_height();
                below = unit.space_below;
            }
        }
        place(&mut waiting, y);
        let mut all = new();
        for part in [&behind, &text, &over] {
            all.absorb(part, 0., 0.);
        }
        all.height = y;
        all.space_below = below;
        (all, on_page)
    }

    fn running_height(&mut self, index: usize, width: f32) -> f32 {
        let block = self.running[index];
        let count = self.diagnostics.len();
        self.page = Some((88, 88));
        let (unit, _) = self.stack(block, width);
        self.page = None;
        // They are said when it is on its page.
        self.diagnostics.truncate(count);
        unit.height + unit.space_below
    }

    /// `[line]`, with how it looks and where it goes.
    fn rule(&mut self, block: SourceBlock<'a>, left: f32, width: f32) -> (Unit, f32) {
        let words = Words(block.node.apart());
        let mut unit = Unit::new(left, block.source(block.node.span()));
        let line = words.line("border");
        let pen = match line {
            Some(None) => return (unit, 0.),
            Some(Some(line)) => pen(line, self.look.accent),
            None => Pen {
                color: INK_RULE,
                thickness: CELL_RULE,
                dash: Default::default(),
            },
        };
        let arrow = words.get("arrow");
        let heads = (
            matches!(arrow, Some("start" | "both")),
            matches!(arrow, Some("end" | "both")),
        );
        let to = words.pair("to", ',');
        if let (Some(at), Some(to)) = (words.pair("at", ','), to) {
            let by = (to.0 - at.0, to.1 - at.1);
            unit.add(Content::Line { pen, to: by, heads }, 0., 0., 0.);
            unit.height = by.1.max(0.);
            return (unit, by.0.abs());
        }
        let height = pen.thickness.max(1.) + 6.;
        let y = height / 2. - 0.25;
        match line.flatten() {
            Some(line) if heads == (false, false) => {
                for [x, y, width, height] in line.parts((0., y), width, false) {
                    unit.fill(pen.color, x, y, width, height);
                }
            }
            None if heads == (false, false) => unit.fill(pen.color, 0., 3., width, pen.thickness),
            _ => {
                let to = (width, 0.);
                unit.add(Content::Line { pen, to, heads }, 0., y, 0.);
            }
        }
        unit.height = height;
        (unit, width)
    }

    /// `[text]`: its lines in a box or a shape.
    fn text_box(&mut self, block: SourceBlock<'a>, left: f32, width: f32) -> (Unit, f32) {
        let words = Words(block.node.apart());
        let accent = self.look.accent;
        let size = words.pair("box", 'x');
        let at = words.pair("at", ',').map_or(0., |at| at.0);
        let width = size.map_or((width - at).max(width * 0.1), |(width, _)| width.max(1.));
        let color = |name| Some(TextColor::read(words.get(name)?)?.with(accent));
        let border = words.line("border").flatten().map(|line| pen(line, accent));
        let fade = words.get("fade").and_then(Fade::read);
        let ground = Ground {
            shape: words.shape().unwrap_or(Shape::Rectangle),
            corner: words.number("corner"),
            fill: color("fill").map(|color| Fill {
                color,
                opacity: words.opacity(),
                fade: fade.map(|fade| (fade.color.with(accent), fade.way)),
            }),
            border,
            opacity: words.opacity(),
            turn: words.number("turn").unwrap_or(0.),
        };
        let is_framed = ground.fill.is_some() || border.is_some();
        let margins = words.numbers("margin");
        let pad = match margins[..] {
            [pad] => pad,
            _ if is_framed => slide_format::PAD,
            _ => 0.,
        };
        let height = size.map_or(0., |(_, height)| height);
        let [top, right, bottom, side] = match margins[..] {
            [top, right, bottom, left] => [top, right, bottom, left],
            _ if pad == 0. && ground.shape == Shape::Rectangle => [0.; 4],
            _ => {
                let margins = ground.shape.margins(width, height, pad);
                [margins.top, margins.side, margins.bottom, margins.side]
            }
        };
        let (style, look) = (*self.shaper.style(), self.look);
        let mut own = style;
        own.font = words
            .get("font")
            .and_then(PageFont::from_name)
            .unwrap_or(own.font);
        own.size = words
            .get("size")
            .and_then(TextSize::read)
            .map_or(own.size, TextSize::points);
        self.shaper.set_style(own);
        self.look.ink = color("color").unwrap_or(look.ink);
        self.look.alignment = match words.get("align") {
            Some("center") => Alignment::Center,
            Some("right") => Alignment::Right,
            Some("justify") => Alignment::Justify,
            _ => look.alignment,
        };
        let (text, _) = self.stack(block, (width - side - right).max(1.));
        self.shaper.set_style(style);
        self.look = look;
        let needs = text.height + top + bottom;
        let height = height.max(needs);
        let free = height - needs;
        let down = match words.get("vertical") {
            Some("middle") => free / 2.,
            Some("bottom") => free,
            _ => 0.,
        };
        let mut unit = Unit::new(left, block.source(block.node.span()));
        ground.draw(&mut unit, (width, height), |unit| {
            unit.absorb(&text, side, top + down);
        });
        unit.height = height;
        (unit, width)
    }

    /// One unit for each entry. Pagination adds the page numbers.
    fn contents(&mut self, source: SourceRange) -> Vec<Unit> {
        std::mem::take(&mut self.contents)
            .iter()
            .map(|(entry, target)| {
                let left = entry.level as f32 * INDENT;
                let brush = Brush {
                    link: Some(self.link(Link::Block(*target))),
                    ..Brush::default()
                };
                let mut text = Text::new(source.clone());
                if let Some(number) = &entry.number {
                    text.push(&format!("{number} "), source.bytes.clone(), false, brush);
                    text.prefix_end = text.text.len();
                }
                text.push(&entry.title, source.bytes.clone(), false, brush);
                let shaped = Arc::new(self.shaper.shape(
                    text,
                    self.measure - left - self.shaper.page_number_room(),
                    Typography::default(),
                    self.diagnostics,
                ));
                let mut unit = Unit::new(left, source.clone());
                unit.paragraph(shaped, 0., 0., self.look.ink);
                unit.contents_target = Some(*target);
                unit
            })
            .collect()
    }

    fn table(&mut self, block: SourceBlock<'a>, left: f32, width: f32) -> Vec<TableRow> {
        let node = block.node;
        let own = table_look(node);
        let [pad_y, pad_x] = match own.padding {
            Some(padding) => padding.map(Measure::value),
            None => [CELL_PAD_Y, self.look.cell_pad],
        };
        let grid = grid(node);
        let columns = columns(&grid);
        let mut lines = row_lines(&grid);
        own.draw(&mut lines);
        let mut lines = lines.into_iter();
        let style = *self.shaper.style();
        self.shaper.set_style(HouseStyle {
            font: own.font.unwrap_or(style.font),
            size: own.size.map_or(style.size, TextSize::points),
            ..style
        });
        let (accent, ink) = (self.look.accent, self.look.ink);
        let dark = if is_dark(ink) { ink } else { INK };
        let count = columns.len();
        let pad_x = pad_x.min(width / count as f32 * 0.2);
        let mut preferred: Vec<_> = columns
            .iter()
            .map(|column| ColumnMeasure::new(column.width))
            .collect();
        let rows: Vec<_> = node
            .children()
            .zip(grid)
            .map(|(row, own)| {
                let own: Vec<_> = own
                    .into_iter()
                    .map(|cell| (cell, self.inline(block, cell.node, Prefix::None)))
                    .collect();
                for (cell, text) in own.iter().filter(|(cell, _)| cell.columns == 1) {
                    let header = cell.node.kind() == Kind::HeaderCell;
                    let measure = self.shaper.measure(
                        text,
                        Typography {
                            bold: cell.look.bold.unwrap_or(header),
                            ..Typography::default()
                        },
                    );
                    let padding = 2. * pad_x + TABLE_STROKE;
                    preferred[cell.column].measure(&text.text, measure, padding, header);
                }
                (row, own)
            })
            .collect();
        let mut edges = vec![0.];
        for width in column_widths(&preferred, width, false) {
            edges.push(edges.last().unwrap() + width);
        }
        let free = width - edges[count];
        let left = left
            + match own.place {
                Some(BlockAlignment::Center) => free / 2.,
                Some(BlockAlignment::Right) => free,
                _ => 0.,
            };
        let last = rows.len().saturating_sub(1);
        let rows: Vec<_> = rows.into_iter().enumerate().collect();
        // Each cell that covers rows below: its columns, its rows left and
        // whether it is a header and its colour.
        let mut open: Vec<(std::ops::Range<usize>, usize, bool, _)> = Vec::new();
        let rows = rows
            .into_iter()
            .map(|(place, (row, cells))| {
                let part = |columns: &std::ops::Range<usize>, header, fill, continues| TableCell {
                    columns: columns.clone(),
                    left: edges[columns.start],
                    width: edges[columns.end] - edges[columns.start],
                    text: None,
                    header,
                    joined: false,
                    continues,
                    rows: 1,
                    fill,
                    ink: None,
                    vertical: Default::default(),
                };
                let mut parts = Vec::new();
                for (columns, left, header, fill) in &mut open {
                    *left -= 1;
                    parts.push(TableCell {
                        joined: true,
                        ..part(columns, *header, *fill, *left > 1)
                    });
                }
                open.retain(|(_, left, ..)| *left > 1);
                for (cell, text) in cells {
                    let places = cell.column..cell.column + cell.columns;
                    let header = cell.node.kind() == Kind::HeaderCell;
                    let look = cell.look;
                    let header = header && own.tints_header() && look.fill.is_none();
                    let fill = look.fill.flatten().map(|fill| fill.with(accent));
                    let mut part = part(&places, header, fill, cell.rows > 1);
                    part.ink = look.ink(accent, dark);
                    part.vertical = look.vertical.unwrap_or_default();
                    part.rows = cell.rows;
                    if cell.rows > 1 {
                        open.push((places, cell.rows, header, fill));
                    }
                    part.text = Some(Arc::new(self.shaper.shape(
                        text,
                        (part.width - 2. * pad_x - TABLE_STROKE).max(0.1),
                        Typography {
                            alignment: match cell.alignment(&columns) {
                                ColumnAlignment::Left if !cell.has_alignment(&columns) => {
                                    Alignment::Start
                                }
                                ColumnAlignment::Left => Alignment::Left,
                                ColumnAlignment::Center => Alignment::Center,
                                ColumnAlignment::Right => Alignment::Right,
                            },
                            bold: look.bold.unwrap_or(cell.node.kind() == Kind::HeaderCell),
                            ..Typography::default()
                        },
                        self.diagnostics,
                    )));
                    parts.push(part);
                }
                parts.sort_by(|a, b| a.left.total_cmp(&b.left));
                TableRow {
                    line_height: self.shaper.line_height(),
                    left,
                    source: block.source(row.span()),
                    pad_x,
                    pad_y,
                    least: row_height(row).unwrap_or(0.),
                    usual: (own.lines != TableLines::None, own.lines == TableLines::All),
                    is_last: place == last,
                    cells: parts,
                    edges: edges.clone(),
                    lines: lines.next().unwrap_or_default(),
                    accent,
                    ink,
                }
            })
            .collect();
        self.shaper.set_style(style);
        rows
    }

    fn picture(&mut self, block: SourceBlock<'a>, node: Node<'a>) -> Result<Picture, AssetError> {
        let target = child(node, Kind::Target).unwrap().text();
        let image = self
            .names
            .assets
            .entry((target, node.crop()))
            .or_insert_with(|| pictures::load(self.resources, target, node.crop()))
            .clone();
        if let Err(error) = &image {
            self.diagnose(
                DiagnosticKind::MissingAsset {
                    path: target.into(),
                    error: error.clone(),
                },
                block.source(node.span()),
            );
        }
        image
    }

    /// One among the words of a line.
    fn line_picture(&mut self, block: SourceBlock<'a>, node: Node<'a>) -> Option<LinePicture> {
        let image = self.picture(block, node).ok()?;
        let size = Words(node.apart()).pair("box", 'x');
        let size = size.map(<[f32; 2]>::from);
        let [width, height] = folio_format::picture_size(size, image.size().into());
        Some(LinePicture {
            image,
            width,
            height,
        })
    }

    fn figure(&mut self, block: SourceBlock<'a>, left: f32, alignment: Alignment) -> (Unit, f32) {
        let node = block.node;
        let words = Words(node.apart());
        let size = words.pair("box", 'x');
        let is_apart = size.is_some() || node.placed().is_some();
        let requested_width = node
            .width()
            .map(|percent| self.measure * f32::from(percent) / 100.);
        // A wide figure may use the space occupied by its list indentation.
        let requested_width = size.map(|(width, _)| width).or(requested_width);
        let left = requested_width.map_or(left, |width| left.min(self.measure - width));
        let mut width = self.measure - left;
        // The words under one that stands apart are as wide as it is.
        if let Some(own) = requested_width.filter(|_| is_apart || words.get("wrap").is_some()) {
            width = own;
        }
        let image = self.picture(block, node);
        let mut unit = Unit::new(left, block.source(node.span()));
        let caption = child(node, Kind::Caption)
            .map(|caption| self.figure_text(block, caption, width, alignment));
        match image {
            Ok(image) => {
                let (w, h) = image.size();
                let size = size.map(|size| {
                    <(f32, f32)>::from(folio_format::picture_size(Some(size.into()), (w, h).into()))
                });
                let requested_width = size.map(|(width, _)| width).or(requested_width);
                let available = self.height
                    - caption
                        .as_ref()
                        .map_or(0., |text| text.layout.height() + CAPTION_GAP);
                // An explicit width still shrinks to fit the page height, so a
                // tall image at a large width prints instead of failing.
                let image_width =
                    requested_width
                        .unwrap_or_else(|| w.min(width))
                        .min(if size.is_some() {
                            f32::MAX
                        } else {
                            w * available.max(1.) / h
                        });
                let image_height = size.map_or(h * image_width / w, |(_, height)| height);
                let space = width - image_width;
                let x = match alignment {
                    Alignment::Center => space / 2.,
                    Alignment::Right => space,
                    _ => 0.,
                };
                if is_apart && node.width().is_none() {
                    width = image_width;
                }
                let border = words.line("border").flatten();
                let ground = Ground {
                    shape: words.shape().unwrap_or(Shape::Rectangle),
                    corner: words.number("corner"),
                    fill: None,
                    border: border.map(|line| pen(line, self.look.accent)),
                    opacity: words.opacity(),
                    turn: words.number("turn").unwrap_or(0.),
                };
                let room = (image_width, image_height);
                let mut own = Unit::new(0., unit.source.clone());
                ground.draw_picture(&mut own, room, image);
                unit.absorb(&own, x, 0.);
                unit.height = image_height;
            }
            Err(_) => {
                if let Some(alt) = child(node, Kind::Alt) {
                    let text = self.figure_text(block, alt, width, alignment);
                    unit.paragraph(text, 0., 0., self.look.ink);
                }
            }
        }
        if let Some(caption) = caption {
            let top = if unit.height > 0. {
                unit.height + CAPTION_GAP
            } else {
                0.
            };
            unit.paragraph(caption, 0., top, self.look.ink);
        }
        (unit, width)
    }

    fn figure_text(
        &mut self,
        block: SourceBlock<'a>,
        node: Node<'a>,
        width: f32,
        alignment: Alignment,
    ) -> Arc<crate::shape::Shaped> {
        let text = self.inline(block, node, Prefix::None);
        Arc::new(self.shaper.shape(
            text,
            width,
            Typography {
                alignment,
                ..Typography::default()
            },
            self.diagnostics,
        ))
    }
}

pub(crate) fn unescape(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            result.push(chars.next().unwrap());
        } else {
            result.push(ch);
        }
    }
    result
}
