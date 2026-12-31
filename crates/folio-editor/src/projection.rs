//! Maps paragraph-level display text onto the LF-normalized source buffer.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use crate::{ReviewMark, buffer::Buffer};
use folio_format::{
    BlockAlignment, BoxLook, CellLine, ClauseCounter, ColumnAlignment, Document, Evaluation,
    Expanded, Fields, FormulaResult, HouseStyle, Kind, LineLook, Lists, Measure, Node,
    NumberedLines, PageFont, Records, Run, RunKind, Script, TabStop, TableLook, TextColor,
    TextLook, TextRole, TextSize, TextStyle, VerticalAlignment, Word, code_edges, is_dark,
};
use gpui_kit::SharedString;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Redline {
    Insert,
    Delete,
    Format,
    Renumber,
}

pub(crate) const BODY_SIZE: f32 = 12.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Treatment {
    Text,
    Markup,
    Field,
    UnfilledField,
    UnfilledFormula,
    FormulaError,
    Footnote,
    ReferenceError,
    Number,
    /// Information that does not print, shown as a pill. Tags occupy
    /// no source, so they cannot be edited or deleted in place.
    Tag,
    /// A picture among the words, which [`PICTURE`] stands for.
    Picture,
}

/// The text of a picture among the words of a line.
pub(crate) const PICTURE: &str = "\u{fffc}";

pub(crate) struct Segment {
    pub display: Range<usize>,
    pub source: Range<usize>,
    pub style: TextStyle,
    pub treatment: Treatment,
    /// Synthetic text occupies one caret step, regardless of its length.
    pub atomic: bool,
    pub redline: Option<Redline>,
}

impl Segment {
    pub fn is_review_inlay(&self) -> bool {
        self.source.is_empty() && self.redline.is_some()
    }

    /// Synthetic text with no source: review inlays and tags.
    pub fn is_inlay(&self) -> bool {
        self.source.is_empty() && (self.redline.is_some() || self.treatment == Treatment::Tag)
    }

    pub fn source_at(&self, display: usize) -> usize {
        if self.atomic {
            if display == self.display.end {
                self.source.end
            } else {
                self.source.start
            }
        } else {
            self.source.start + display - self.display.start
        }
    }

    fn display_at(&self, source: usize) -> usize {
        if self.atomic {
            if !self.source.is_empty() && source == self.source.end {
                self.display.end
            } else {
                self.display.start
            }
        } else {
            self.display.start + source.saturating_sub(self.source.start)
        }
    }
}

pub(crate) struct Block {
    pub source: Range<usize>,
    pub text: String,
    pub segments: Vec<Segment>,
    pub kind: Kind,
    pub alignment: Option<BlockAlignment>,
    /// Whether it says that it stands on the left.
    pub is_left: bool,
    /// The look of the line, before what its pieces say.
    pub look: TextLook,
    /// Whether its text is bold where its pieces do not say.
    pub bold: bool,
    pub stand: Stand,
    /// The header, the footer or the text box that it is a part of.
    pub held: Option<Rc<Held>>,
    /// What its line says that Rich Text does not draw, such as where it stands on the page.
    pub words: String,
    pub indent: usize,
    pub prefix_end: usize,
    pub hanging_end: usize,
    pub figure: Option<Figure>,
    /// The pictures among its words, by where they are written.
    pub pictures: Vec<(usize, Figure)>,
    pub table: Option<TableRow>,
    pub repeat: Option<RepeatHead>,
    start_caret: usize,
}

/// How a line stands, with lengths in points.
#[derive(Default)]
pub(crate) struct Stand {
    pub line: LineLook,
    /// From the left, from the right and of the first row, where the document says it.
    pub sides: Option<[f32; 3]>,
    /// The room that it adds to the one under the line before.
    pub above: Option<f32>,
    /// The room under it, where that is not the usual one.
    pub below: Option<f32>,
    pub tabs: Vec<TabStop>,
}

/// What holds lines: a header, a footer or a text box, which stand apart from the text, or a box
/// around lines of the text.
#[derive(Clone)]
pub(crate) struct Held {
    pub start: usize,
    pub end: usize,
    /// Whether it is on every page: a header, a footer or what one of them holds.
    is_running: bool,
    /// The one that holds it.
    pub outer: Option<Rc<Held>>,
    pub indent: usize,
    pub width: Option<f32>,
    pub fill: Option<TextColor>,
    pub border: Option<CellLine>,
    /// Of a box around lines: the room above and below them and at their sides, in points, and how
    /// round its corners are.
    pub padding: Option<[f32; 2]>,
    /// Where the lines start that are its upper and its lower edge.
    pub edges: [Option<usize>; 2],
    pub corner: f32,
    look: TextLook,
    alignment: Option<BlockAlignment>,
}

impl Held {
    /// How many levels of a list the boxes around a line have taken from it.
    fn moves_in(&self) -> usize {
        let outer = self.outer.as_ref().map_or(0, |outer| outer.moves_in());
        self.padding.map_or(0, |_| self.indent + outer)
    }

    /// The box around lines of the text, or around code.
    fn around(node: Node<'_>, last: Option<Range<usize>>, look: BoxLook, indent: usize) -> Self {
        let start = node.span().start;
        Self {
            start,
            end: last.as_ref().map_or(node.span().end, |last| last.end),
            is_running: false,
            outer: None,
            indent,
            width: None,
            fill: look.fill,
            border: look.border,
            padding: Some(look.padding),
            edges: [Some(start), last.map(|last| last.start)],
            corner: look.corner,
            look: TextLook::default(),
            alignment: None,
        }
    }

    fn new(node: Node<'_>, indent: usize, outer: Option<Rc<Self>>) -> Self {
        let words = node.apart();
        let value = |name: &str| {
            let word = words.iter().find(|word| word.name == name)?;
            word.value.as_deref()
        };
        let size = node.placed().and_then(|placed| placed.size);
        let size = size.or_else(|| Measure::read_pair(value("box")?, 'x', &(0. ..=60.)));
        Self {
            start: node.span().start,
            end: node.span().end,
            is_running: matches!(node.kind(), Kind::Header | Kind::Footer)
                || outer.as_ref().is_some_and(|outer| outer.is_running),
            outer,
            indent,
            width: size
                .map(|[width, _]| width.points())
                .filter(|width| *width > 0.),
            fill: value("fill").and_then(TextColor::read),
            border: value("border").and_then(CellLine::read).flatten(),
            padding: None,
            edges: [None; 2],
            corner: 0.,
            look: TextLook {
                color: value("color").and_then(TextColor::read),
                font: value("font").and_then(PageFont::from_name),
                size: value("size").and_then(TextSize::read),
                ..TextLook::default()
            },
            alignment: match value("align") {
                Some("center") => Some(BlockAlignment::Center),
                Some("right") => Some(BlockAlignment::Right),
                Some("justify") => Some(BlockAlignment::Justify),
                _ => None,
            },
        }
    }
}

/// The words of a box that Rich Text draws.
const DRAWN: [&str; 7] = ["box", "fill", "border", "color", "font", "size", "align"];

/// What words say, to read beside the thing that has them.
fn said<'a>(words: impl IntoIterator<Item = Word<'a>>) -> String {
    let words = words.into_iter().map(|word| match word.value {
        Some(value) => format!("{} {value}", word.name),
        None => word.name.to_owned(),
    });
    words.collect::<Vec<_>>().join(" \u{b7} ")
}

#[derive(Clone)]
pub struct ReviewPreview(pub(crate) Rc<Block>);

type ProposedInlays = Rc<HashMap<usize, ReviewPreview>>;

pub(crate) struct TableRow {
    pub start: usize,
    pub last: bool,
    pub cells: Vec<TableCell>,
    /// What the table says about each of its columns.
    pub columns: Rc<[folio_format::table::Column]>,
    /// What its cells say about the lines beside them.
    pub lines: folio_format::table::RowLines,
    pub look: TableLook,
    /// In points.
    pub height: Option<f32>,
}

/// The part of a cell that one row of the grid shows.
pub(crate) struct TableCell {
    pub block: Block,
    /// Its place in the source, with the places on its right that it joins.
    pub span: Range<usize>,
    pub alignment: ColumnAlignment,
    /// Whether something says that it stands on the left.
    pub is_left: bool,
    pub columns: Range<usize>,
    /// Where the cell is written, when that is in a row above.
    pub above: Option<Range<usize>>,
    /// Whether the cell also covers the next row.
    pub continues: bool,
    /// The colour behind it.
    pub fill: Option<TextColor>,
    /// Whether it is a header cell with the usual colour behind it.
    pub is_tinted: bool,
    pub vertical: Option<VerticalAlignment>,
}

pub(crate) struct Figure {
    pub path: String,
    pub width: Option<u8>,
    /// In points, where it says its own.
    pub size: Option<[f32; 2]>,
    pub crop: folio_format::Crop,
    /// The source of the picture's alt text, shown on hover.
    pub alt: Range<usize>,
}

impl Figure {
    fn new(node: Node<'_>) -> Option<Self> {
        let child = |kind| node.children().find(move |child| child.kind() == kind);
        let words = node.apart();
        let size = words.iter().find(|word| word.name == "box");
        let size =
            size.and_then(|size| Measure::read_pair(size.value.as_deref()?, 'x', &(0. ..=60.)));
        Some(Self {
            path: unescape(child(Kind::Target)?.text()),
            width: node.width(),
            size: size.map(|size| size.map(Measure::points)),
            crop: node.crop(),
            alt: child(Kind::Alt).map_or(0..0, Node::span),
        })
    }
}

impl Block {
    pub(crate) fn new(source: Range<usize>, kind: Kind) -> Self {
        Self {
            start_caret: source.start,
            source,
            text: String::new(),
            segments: Vec::new(),
            kind,
            alignment: None,
            is_left: false,
            look: TextLook::default(),
            bold: matches!(kind, Kind::Heading(_)),
            stand: Stand::default(),
            held: None,
            words: String::new(),
            indent: 0,
            prefix_end: 0,
            hanging_end: 0,
            figure: None,
            pictures: Vec::new(),
            table: None,
            repeat: None,
        }
    }

    pub(crate) fn push(
        &mut self,
        text: &str,
        source: Range<usize>,
        style: TextStyle,
        treatment: Treatment,
        atomic: bool,
    ) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        // Joining plain runs keeps large soft-wrapped paragraphs cheap to shape.
        if !atomic
            && let Some(previous) = self.segments.last_mut()
            && !previous.atomic
            && previous.source.end == source.start
            && previous.style == style
            && previous.treatment == treatment
        {
            previous.display.end = self.text.len();
            previous.source.end = source.end;
        } else {
            self.segments.push(Segment {
                display: start..self.text.len(),
                source,
                style,
                treatment,
                atomic,
                redline: None,
            });
        }
    }

    /// Gives its text a look where it has none of its own.
    fn wear(&mut self, look: TextLook) {
        self.look = look.with(self.look);
        for segment in &mut self.segments {
            segment.style.look = look.with(segment.style.look);
        }
    }

    /// Apply review to either projection; deleted and incoming proposal text
    /// use the same zero-width source mapping as other synthetic text.
    pub fn review(
        &mut self,
        marks: &[ReviewMark],
        include_end: bool,
        proposed: Option<&HashMap<usize, ReviewPreview>>,
    ) {
        use folio_format::compare::ChangeKind;

        let mut inlays = Vec::new();
        let mut styles = Vec::new();
        for mark in marks {
            for (at, text, redline) in [
                (mark.range.start, &mark.deleted, Redline::Delete),
                (mark.range.end, &mark.proposed, Redline::Insert),
            ] {
                if let Some(text) = text
                    && (self.source.contains(&at) || (include_end && at == self.source.end))
                {
                    let projected = if redline == Redline::Insert {
                        mark.agent_proposal.and_then(|id| proposed?.get(&id))
                    } else {
                        None
                    };
                    let display = if projected.is_some() && at == self.source.start {
                        0
                    } else {
                        self.display_at(at)
                    };
                    let projected =
                        projected
                            .map(|preview| preview.0.clone())
                            .unwrap_or_else(|| {
                                let mut raw = Block::new(0..0, Kind::Paragraph);
                                raw.push(text, 0..0, TextStyle::default(), Treatment::Text, true);
                                Rc::new(raw)
                            });
                    inlays.push((display, at, projected, redline));
                }
            }
            let style = match mark.kind {
                ChangeKind::Format => Redline::Format,
                ChangeKind::Renumber => Redline::Renumber,
                _ if mark.remove_live => Redline::Delete,
                ChangeKind::Insert | ChangeKind::Replace if mark.proposed.is_none() => {
                    Redline::Insert
                }
                _ => continue,
            };
            let previous = styles.len();
            let first = self
                .segments
                .partition_point(|segment| segment.source.end <= mark.range.start);
            for segment in self.segments[first..]
                .iter()
                .take_while(|segment| segment.source.start < mark.range.end)
            {
                let display = if segment.atomic {
                    segment.display.clone()
                } else {
                    segment.display_at(mark.range.start.max(segment.source.start))
                        ..segment.display_at(mark.range.end.min(segment.source.end))
                };
                if !display.is_empty() {
                    styles.push((display, style));
                }
            }
            if style == Redline::Format
                && styles.len() == previous
                && !self.text.is_empty()
                && (self.source.contains(&mark.range.start)
                    || (include_end && mark.range.start == self.source.end))
            {
                let at = self.display_at(mark.range.start);
                let nearest = self
                    .text
                    .grapheme_indices(true)
                    .map(|(start, text)| start..start + text.len())
                    .find(|range| range.end > at)
                    .unwrap_or_else(|| {
                        let (start, _) = self.text.grapheme_indices(true).next_back().unwrap();
                        start..self.text.len()
                    });
                if let Some(segment) = self.segments_at(nearest.clone()).first() {
                    styles.push((
                        if segment.atomic {
                            segment.display.clone()
                        } else {
                            nearest
                        },
                        style,
                    ));
                }
            }
        }
        styles.sort_by_key(|(range, _)| range.start);
        if inlays.is_empty() && styles.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        let segments = std::mem::take(&mut self.segments);
        let hanging = self.hanging_end;
        let mut inlays = inlays.into_iter().peekable();
        let mut styles = styles.into_iter().peekable();
        for segment in segments {
            let mut start = segment.display.start;
            while start < segment.display.end {
                while let Some((at, source, text, style)) = inlays.next_if(|item| item.0 <= start) {
                    if at < hanging {
                        self.hanging_end += text.text.len();
                    }
                    self.push_review_inlay(&text, source, style);
                }
                while styles.next_if(|item| item.0.end <= start).is_some() {}
                let mut end = segment.display.end;
                let style = styles.peek().and_then(|(range, style)| {
                    if range.start <= start {
                        end = end.min(range.end);
                        Some(*style)
                    } else {
                        end = end.min(range.start);
                        None
                    }
                });
                if let Some((at, _, _, _)) = inlays.peek() {
                    end = end.min(*at);
                }
                self.push_redline(
                    &text[start..end],
                    segment.source_at(start)..segment.source_at(end),
                    segment.style,
                    segment.treatment,
                    segment.atomic,
                    style,
                );
                start = end;
            }
        }
        for (_, at, text, style) in inlays {
            self.push_review_inlay(&text, at, style);
        }
        if self.text[..self.hanging_end].contains('\n') {
            self.hanging_end = 0;
        }
    }

    fn push_review_inlay(&mut self, block: &Block, at: usize, style: Redline) {
        for segment in &block.segments {
            self.push_redline(
                &block.text[segment.display.clone()],
                at..at,
                segment.style,
                segment.treatment,
                true,
                Some(style),
            );
        }
    }

    fn push_redline(
        &mut self,
        text: &str,
        source: Range<usize>,
        style: TextStyle,
        treatment: Treatment,
        atomic: bool,
        redline: Option<Redline>,
    ) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        self.segments.push(Segment {
            display: start..self.text.len(),
            source,
            style,
            treatment,
            atomic,
            redline,
        });
    }

    pub fn inline_blocks(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self)
            .filter(|block| block.table.is_none())
            .chain(
                self.table
                    .iter()
                    .flat_map(|table| table.cells.iter().map(|cell| &cell.block)),
            )
    }

    pub fn segments_at(&self, range: Range<usize>) -> &[Segment] {
        let start = self
            .segments
            .partition_point(|part| part.display.end <= range.start);
        let end = self
            .segments
            .partition_point(|part| part.display.start < range.end);
        &self.segments[start..end.max(start)]
    }

    pub fn source_at(&self, position: usize) -> usize {
        if position <= self.prefix_end {
            return self.start_caret;
        }
        let index = self
            .segments
            .partition_point(|part| part.display.end < position);
        self.segments
            .get(index)
            .map_or(self.start_caret, |part| part.source_at(position))
    }

    /// The words and what is between them. The number of a footnote is not
    /// part of the word it follows.
    pub fn words(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let numbers = self
            .segments
            .iter()
            .filter(|part| part.treatment == Treatment::Footnote)
            .flat_map(|part| [part.display.start, part.display.end]);
        let ends = numbers.chain([self.text.len()]);
        ends.scan(self.prefix_end, |start, end| {
            Some(std::mem::replace(start, end)..end)
        })
        .flat_map(|part| {
            let words = self.text[part.clone()].split_word_bound_indices();
            words.map(move |(at, word)| part.start + at..part.start + at + word.len())
        })
    }

    pub fn is_inlay(&self, display: Range<usize>) -> bool {
        self.segments_at(display)
            .first()
            .is_some_and(Segment::is_inlay)
    }

    pub fn display_at(&self, source: usize) -> usize {
        let index = self
            .segments
            .partition_point(|part| part.source.end < source);
        self.segments
            .get(index)
            .map_or(self.text.len(), |part| part.display_at(source))
            .max(self.prefix_end)
    }

    pub fn carets(&self) -> impl Iterator<Item = usize> + '_ {
        let text = &self.text[self.prefix_end..];
        text.grapheme_indices(true)
            .map(|(index, _)| self.prefix_end + index)
            .chain(std::iter::once(self.text.len()))
            .filter(|&offset| {
                let index = self
                    .segments
                    .partition_point(|part| part.display.end <= offset);
                self.segments
                    .get(index)
                    .is_none_or(|part| !part.atomic || offset <= part.display.start)
                    // A caret after a tag is the caret before it.
                    && index
                        .checked_sub(1)
                        .and_then(|before| self.segments.get(before))
                        .is_none_or(|part| part.treatment != Treatment::Tag)
            })
    }

    pub fn step(&self, source: usize, forward: bool, word: bool) -> Option<usize> {
        let offset = self.display_at(source);
        if word {
            let words = self
                .words()
                .filter(|word| !self.text[word.clone()].chars().all(char::is_whitespace));
            let word_offset = if forward {
                words.map(|word| word.end).find(|&end| end > offset)
            } else {
                words
                    .map(|word| word.start)
                    .take_while(|&start| start < offset)
                    .last()
            };
            if let Some(target) = word_offset {
                return if forward {
                    self.carets()
                        .find(|&i| i >= target)
                        .map(|i| self.source_at(i))
                } else {
                    self.carets()
                        .take_while(|&i| i <= target)
                        .last()
                        .map(|i| self.source_at(i))
                };
            }
        }
        if forward {
            self.carets()
                .find(|&i| i > offset)
                .map(|i| self.source_at(i))
        } else {
            self.carets()
                .take_while(|&i| i < offset)
                .last()
                .map(|i| self.source_at(i))
        }
    }

    pub fn source_span(&self, display: Range<usize>) -> Range<usize> {
        let parts = self.segments_at(display.clone());
        if let (Some(first), Some(last)) = (parts.first(), parts.last()) {
            let start = if first.atomic {
                first.source.start
            } else {
                first.source_at(display.start)
            };
            let end = if last.atomic {
                last.source.end
            } else {
                last.source_at(display.end)
            };
            start..end
        } else {
            let caret = self.source_at(display.start);
            caret..caret
        }
    }
}

/// Synthetic display text for a source range: (range, display, treatment, link).
type Inlay = (Range<usize>, String, Treatment, bool);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BlockId {
    pub root: usize,
    pub part: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelTarget {
    pub file: Option<String>,
    pub offset: usize,
    pub number: Option<String>,
    title: String,
}

impl LabelTarget {
    pub fn new(file: Option<&str>, source: &str, node: Node<'_>, number: Option<&str>) -> Self {
        let start = node.span().start;
        let end = start + source[start..].find('\n').unwrap_or(source.len() - start);
        let mut title = String::new();
        for run in node.visible_runs() {
            if run.source.start >= end {
                break;
            }
            if let RunKind::Visible(style) = run.kind
                && !matches!(style.role, TextRole::Alt | TextRole::Footnote)
            {
                title.push_str(&source[run.source.start..run.source.end.min(end)]);
            }
        }
        Self {
            file: file.map(str::to_owned),
            offset: start,
            number: number.map(str::to_owned),
            title: title.trim().to_owned(),
        }
    }
}

/// The file of text that is in no file of its own. No document has it.
const NO_FILE: &str = "/";

#[derive(Clone, PartialEq, Eq)]
pub struct FolioReferences {
    pub file: String,
    pub before: ClauseCounter,
    pub labels: Rc<HashMap<String, LabelTarget>>,
}

/// A line of the table of contents, which shows below its source line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentsLine {
    pub level: usize,
    pub text: SharedString,
    /// The printed page, from one, once the pages are known.
    pub page: Option<usize>,
}

/// What a document's contents lines show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contents {
    /// The document's first line lists the folio's titles.
    Here(Rc<[ContentsLine]>),
    /// An earlier document of the folio has the list.
    Elsewhere,
}

impl Default for Contents {
    fn default() -> Self {
        Self::Here(Rc::default())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectMode {
    Formatted,
    Markup,
    Text,
    Clipboard,
    Spelling,
}

impl ProjectMode {
    fn text_only(self) -> bool {
        matches!(self, Self::Text | Self::Spelling)
    }

    /// Whether the text of a footnote shows in its sentence. Where it does
    /// not, the whole footnote is one piece.
    fn reads_footnotes(self) -> bool {
        !matches!(self, Self::Formatted | Self::Clipboard)
    }
}

/// What the lines of a document's repeats make, as the text that is printed.
pub(crate) struct Results {
    pub projection: Rc<RefCell<Projection>>,
    pub buffer: Buffer,
    /// How the two texts belong together. The new one is in the projection.
    pub made: Expanded,
    /// Where the lines of the written text start.
    starts: Vec<usize>,
}

impl Results {
    /// What stands beside the line at a place of this text.
    pub fn line_label(&self, at: usize, numbered: &NumberedLines) -> Option<String> {
        let written = |at| self.starts.partition_point(|&start| start <= at) - 1;
        let made = |at| self.buffer.offset_to_point(at).row as usize;
        let (_, label) = self.made.line_label(at, numbered, written, made)?;
        Some(label)
    }
}

/// Repeats with more lines than this show them when somebody asks.
const OPEN_RESULTS: usize = 12;

/// Lines of a document that are there once for each record.
struct Repeats {
    start: usize,
    /// Where the line that ends it starts.
    end: usize,
    lines: Range<usize>,
    name: String,
    from: String,
}

/// What the line says that starts them.
#[derive(Clone, Debug, PartialEq)]
pub struct RepeatHead {
    pub name: String,
    pub from: String,
    /// How many records there are, once the sheets said so.
    pub count: Option<usize>,
}

pub(crate) struct Projection {
    pub syntax: Document,
    pub package_fields: Option<Arc<Fields>>,
    /// The records that the sheets have for the text that repeats.
    pub lists: Arc<Lists>,
    /// How many footnotes the documents before this one have.
    pub footnotes_before: usize,
    pub folio_references: Option<FolioReferences>,
    numbers: std::cell::OnceCell<HashMap<usize, String>>,
    local_labels: std::cell::OnceCell<HashMap<String, LabelTarget>>,
    repeats: std::cell::OnceCell<Vec<Repeats>>,
    /// The boxes around lines.
    boxes: std::cell::OnceCell<Vec<Held>>,
    results: std::cell::OnceCell<Option<Rc<Results>>>,
    /// Whether the results of a repeat show, by where it starts, if somebody chose.
    pub shown: HashMap<usize, bool>,
    /// It is what repeats make, where nobody can pick a number.
    is_result: bool,
    /// Where the footnotes start.
    footnotes: std::cell::OnceCell<Vec<usize>>,
    /// What the folio's table of contents lists.
    pub contents: Contents,
    /// The localized word on a start-value tag, such as "Start".
    pub start_tag: SharedString,
    /// Beside text whose spelling is not checked. None shows no language of any text.
    pub unchecked_tag: Option<SharedString>,
    proposed: RefCell<Option<(Rc<[ReviewMark]>, ProposedInlays)>>,
}

impl Projection {
    /// What the contents line at `start` lists. A folio has one table of
    /// contents, so a repeated line lists nothing.
    pub fn contents_at(&self, start: usize) -> Option<Rc<[ContentsLine]>> {
        let Contents::Here(lines) = &self.contents else {
            return None;
        };
        let first = self
            .syntax
            .blocks()
            .find(|block| block.kind() == Kind::Contents)?;
        (first.span().start == start).then(|| lines.clone())
    }

    pub fn new(source: &str) -> Self {
        Self::from_document(folio_format::parse(source))
    }

    pub fn from_document(syntax: Document) -> Self {
        Self {
            syntax,
            package_fields: None,
            lists: Arc::default(),
            footnotes_before: 0,
            folio_references: None,
            numbers: Default::default(),
            local_labels: Default::default(),
            repeats: Default::default(),
            boxes: Default::default(),
            results: Default::default(),
            shown: HashMap::new(),
            is_result: false,
            footnotes: Default::default(),
            contents: Contents::default(),
            start_tag: SharedString::default(),
            unchecked_tag: None,
            proposed: Default::default(),
        }
    }

    /// Another text in the place of this one.
    pub fn of_text(&self, syntax: Document) -> Self {
        Self {
            package_fields: self.package_fields.clone(),
            lists: self.lists.clone(),
            footnotes_before: self.footnotes_before,
            folio_references: self.folio_references.clone(),
            start_tag: self.start_tag.clone(),
            unchecked_tag: self.unchecked_tag.clone(),
            shown: self.shown.clone(),
            ..Self::from_document(syntax)
        }
    }

    pub fn source(&self) -> &str {
        self.syntax.source()
    }

    /// Forgets the texts that were made of this one.
    pub fn clear_made(&mut self) {
        self.proposed.get_mut().take();
        self.results.take();
    }

    pub fn cached_proposed_inlays(&self, marks: &Rc<[ReviewMark]>) -> ProposedInlays {
        let mut cached = self.proposed.borrow_mut();
        if let Some((previous, inlays)) = cached.as_ref()
            && Rc::ptr_eq(previous, marks)
        {
            return inlays.clone();
        }
        let inlays = Rc::new(self.proposed_inlays(marks));
        *cached = Some((marks.clone(), inlays.clone()));
        inlays
    }

    /// Project the proposed text in the document it would belong to after
    /// accepting the pending edits, so nesting and numbering have context.
    pub fn proposed_inlays(&self, marks: &[ReviewMark]) -> HashMap<usize, ReviewPreview> {
        if !marks
            .iter()
            .any(|mark| mark.agent_proposal.is_some() && mark.proposed.is_some())
        {
            return HashMap::new();
        }
        let original = self.syntax.source();
        let mut source = String::with_capacity(original.len());
        let mut source_end = 0;
        let mut previews = Vec::new();
        for (id, mark) in marks
            .iter()
            .filter_map(|mark| Some((mark.agent_proposal?, mark)))
        {
            source.push_str(&original[source_end..mark.range.start]);
            if let Some(text) = &mark.proposed {
                let start = source.len();
                source.push_str(text);
                previews.push((id, start..source.len()));
            }
            source_end = mark.range.end;
        }
        source.push_str(&original[source_end..]);
        let after = self.of_text(folio_format::parse(&source));
        previews
            .into_iter()
            .map(|(at, range)| (at, after.review_preview(range)))
            .collect()
    }

    pub fn review_preview(&self, range: Range<usize>) -> ReviewPreview {
        let source = self.syntax.source();
        let mut preview = Block::new(0..0, Kind::Paragraph);
        let first = self.root_at(range.start);
        let last = self.root_at(range.end.saturating_sub(1));
        for root in first..=last {
            for block in self.blocks(root, false) {
                if block.source.end <= range.start || block.source.start >= range.end {
                    continue;
                }
                for segment in &block.segments {
                    let start = range.start.max(segment.source.start);
                    let end = range.end.min(segment.source.end);
                    if start >= end
                        && !(segment.source.is_empty() && range.contains(&segment.source.start))
                    {
                        continue;
                    }
                    let display = if segment.atomic {
                        segment.display.clone()
                    } else {
                        segment.display_at(start)..segment.display_at(end)
                    };
                    let mut style = segment.style;
                    style.bold |= block.bold;
                    preview.push(&block.text[display], 0..0, style, segment.treatment, true);
                }
                let end = block.source.end;
                if end <= range.end && source.as_bytes()[end - 1] == b'\n' {
                    preview.push("\n", 0..0, TextStyle::default(), Treatment::Text, true);
                }
            }
        }
        ReviewPreview(Rc::new(preview))
    }

    pub fn edit(&mut self, range: Range<usize>, replacement: &str) -> folio_format::BlockChanges {
        let changes = self.syntax.edit(range.clone(), replacement);
        let changes = changes.expect("buffer edit");
        let shown = std::mem::take(&mut self.shown).into_iter();
        let moved = shown.filter_map(|(start, is_shown)| match start {
            _ if range.end <= start => Some((start - range.len() + replacement.len(), is_shown)),
            _ if start < range.start => Some((start, is_shown)),
            _ => None,
        });
        self.shown = moved.collect();
        self.invalidate_references();
        self.footnotes.take();
        changes
    }

    /// The number of the footnote at a place, or the one it would have there.
    pub fn footnote_number(&self, place: Range<usize>) -> usize {
        let starts = self.footnotes.get_or_init(|| {
            let notes = self.syntax.footnotes();
            notes.map(|note| note.span().start).collect()
        });
        self.footnotes_before + starts.partition_point(|&at| at < place.start) + 1
    }

    /// The footnote that holds an offset between its brackets.
    pub fn footnote_around(&self, offset: usize) -> Option<Range<usize>> {
        self.syntax
            .block_at(offset)?
            .descendants()
            .filter(|node| node.kind() == Kind::Footnote)
            .map(Node::span)
            .find(|span| span.start < offset && offset < span.end)
    }

    /// What the text of a footnote refers to, wherever that is in the folio.
    /// A target in this document has an empty file name.
    pub fn footnote_references(&self) -> FolioReferences {
        let folio = self.folio_references.as_ref();
        let mut labels = folio.map_or_else(HashMap::new, |folio| (*folio.labels).clone());
        for (label, _) in self.syntax.labels() {
            if let Some(target) = self.label_target(label) {
                let mut target = target.clone();
                target.file.get_or_insert_default();
                labels.insert(label.to_owned(), target);
            }
        }
        FolioReferences {
            file: NO_FILE.to_owned(),
            before: self.clause_counter(),
            labels: Rc::new(labels),
        }
    }

    fn footnote_text(&self, note: Node<'_>) -> SharedString {
        let mut lines = Self::from_document(folio_format::parse_note(&note.note_lines()));
        lines.package_fields.clone_from(&self.package_fields);
        lines.folio_references = Some(self.footnote_references());
        let blocks = (0..lines.syntax.blocks().len()).flat_map(|root| lines.text_blocks(root));
        let text: Vec<_> = blocks.map(|block| block.text).collect();
        text.join("\n").into()
    }

    pub fn invalidate_references(&mut self) {
        self.numbers.take();
        self.local_labels.take();
        self.repeats.take();
        self.boxes.take();
        self.clear_made();
    }

    /// The count before this document, in the folio's numbering style.
    pub fn clause_counter(&self) -> ClauseCounter {
        self.folio_references.as_ref().map_or_else(
            || {
                ClauseCounter::new(
                    self.package_fields
                        .as_deref()
                        .map(Fields::numbering_style)
                        .unwrap_or_default(),
                )
            },
            |folio| folio.before.clone(),
        )
    }

    fn numbers(&self) -> &HashMap<usize, String> {
        self.numbers.get_or_init(|| {
            folio_format::written_numbers(&self.syntax, &self.lists, &mut self.clause_counter())
        })
    }

    /// The records of the table that a place names, if the sheets have them.
    pub fn records(&self, from: &str) -> Option<&Records> {
        self.lists.get(from)
    }

    /// The name of the records that the lines around a place repeat for, and their table.
    pub fn repeat_around(&self, at: usize) -> Option<(&str, &str)> {
        let mut repeats = self.repeats().iter();
        let around = repeats.find(|repeat| repeat.lines.contains(&at))?;
        Some((&around.name, &around.from))
    }

    fn repeats(&self) -> &[Repeats] {
        self.repeats.get_or_init(|| {
            let repeats = self.syntax.repeats().into_iter();
            repeats
                .map(|repeat| Repeats {
                    start: repeat.start.span().start,
                    end: repeat.end.span().start,
                    lines: repeat.body(),
                    name: repeat.name.to_owned(),
                    from: repeat.from.to_owned(),
                })
                .collect()
        })
    }

    /// The boxes and the code, by where they start.
    fn boxes(&self) -> &[Held] {
        self.boxes.get_or_init(|| {
            let boxes = self.syntax.boxes().into_iter();
            let boxes = boxes.map(|one| (one.start, Some(one.end.span()), one.look()));
            let code = self.syntax.nodes();
            let code = code.filter(|node| node.kind() == Kind::CodeFence);
            let code = code.map(|node| (node, code_edges(node).1, BoxLook::CODE));
            let mut all: Vec<_> = boxes.chain(code).collect();
            all.sort_by_key(|(node, ..)| node.span().start);
            all.into_iter()
                .map(|(node, last, look)| {
                    let start = node.span().start;
                    let root = self.syntax.block_at(start);
                    let around = root.into_iter().flat_map(|root| {
                        let inner = root.descendants();
                        std::iter::once(root).chain(inner)
                    });
                    let around = around.filter(|node| node.span().contains(&start));
                    let depth = around.fold(0, |depth, node| match node.kind() {
                        Kind::Bullet | Kind::Clause => depth + 1,
                        Kind::Header | Kind::Footer | Kind::TextBox => 0,
                        _ => depth,
                    });
                    Held::around(node, last, look, depth)
                })
                .collect()
        })
    }

    /// What a place is in: `held`, or the boxes there that are not around that too.
    fn held_at(&self, at: usize, held: Option<Rc<Held>>) -> Option<Rc<Held>> {
        let boxes = self.boxes().iter();
        let around = boxes.filter(|one| (one.start..one.end).contains(&at));
        around.fold(held, |held, boxed| {
            if held.as_ref().is_some_and(|held| held.start >= boxed.start) {
                return held;
            }
            let less = held.as_ref().map_or(0, |held| held.moves_in());
            Some(Rc::new(Held {
                indent: boxed.indent.saturating_sub(less),
                outer: held,
                ..boxed.clone()
            }))
        })
    }

    /// Whether the line of a repeat or a box that starts at a place has the other one.
    fn is_paired(&self, at: usize) -> bool {
        let is_repeat = |repeat: &Repeats| repeat.start == at || repeat.end == at;
        self.repeats().iter().any(is_repeat)
            || self.boxes().iter().any(|one| one.edges.contains(&Some(at)))
    }

    /// The line that goes with the one that starts or ends lines that belong together, by where
    /// that starts.
    pub fn other_fence(&self, at: usize) -> Option<usize> {
        let repeats = self.syntax.repeats().into_iter();
        let repeats = repeats.map(|one| [one.start, one.end]);
        let boxes = self.syntax.boxes().into_iter();
        let boxes = boxes.map(|one| [one.start, one.end]);
        repeats.chain(boxes).find_map(|ends| {
            let [start, end] = ends.map(|node| node.span().start);
            match at {
                _ if at == start => Some(end),
                _ if at == end => Some(start),
                _ => None,
            }
        })
    }

    /// What the repeats make, where the sheets have their records.
    pub fn results(&self) -> Option<&Rc<Results>> {
        let make = || {
            let mut made =
                folio_format::expand(&self.syntax, &|from| self.lists.get(from).cloned())?;
            let document = std::mem::replace(&mut made.document, folio_format::parse(""));
            let source = self.source();
            let breaks = source.match_indices('\n').map(|(at, _)| at + 1);
            Some(Rc::new(Results {
                buffer: Buffer::new(document.source()),
                projection: Rc::new(RefCell::new(Self {
                    is_result: true,
                    ..self.of_text(document)
                })),
                made,
                starts: std::iter::once(0).chain(breaks).collect(),
            }))
        };
        self.results.get_or_init(make).as_ref()
    }

    /// The start of the repeat that a line ends.
    pub fn repeat_ended_at(&self, end: usize) -> Option<usize> {
        let mut repeats = self.repeats().iter();
        Some(repeats.find(|repeat| repeat.end == end)?.start)
    }

    /// The start of the repeat that has a place in it, with the two lines around it.
    pub fn repeat_at(&self, at: usize) -> Option<usize> {
        let mut repeats = self.repeats().iter();
        let end = |repeat: &Repeats| {
            let line = &self.source()[repeat.end..];
            repeat.end + line.find('\n').unwrap_or(line.len())
        };
        let around = repeats.find(|repeat| (repeat.start..=end(repeat)).contains(&at));
        Some(around?.start)
    }

    /// The table of the repeat that starts at a place.
    pub fn repeat_from(&self, start: usize) -> Option<&str> {
        let mut repeats = self.repeats().iter();
        Some(&repeats.find(|repeat| repeat.start == start)?.from)
    }

    /// Whether the results of a repeat show. Nothing if it has none.
    pub fn shows_results(&self, start: usize) -> Option<bool> {
        let results = self.results()?;
        let copies = results.made.copies(start);
        let all = copies.first()?.lines.start..copies.last()?.lines.end;
        let count = || {
            let projection = results.projection.borrow();
            projection.source()[all].lines().count()
        };
        let chosen = self.shown.get(&start).copied();
        Some(chosen.unwrap_or_else(|| count() <= OPEN_RESULTS))
    }

    pub fn has_repeats(&self) -> bool {
        !self.repeats().is_empty()
    }

    /// How many lines the repeat that makes the most of them makes.
    pub fn most_results(&self) -> usize {
        let Some(results) = self.results() else {
            return 0;
        };
        let projection = results.projection.borrow();
        let count = |repeat: &Repeats| {
            let copies = results.made.copies(repeat.start).iter();
            let copies = copies.map(|copy| projection.source()[copy.lines.clone()].lines().count());
            copies.sum()
        };
        self.repeats().iter().map(count).max().unwrap_or_default()
    }

    /// The name of a column stands for its value, which the results below have.
    fn project_value(&self, node: Node<'_>, mode: ProjectMode) -> (String, Treatment) {
        if mode == ProjectMode::Spelling {
            return (" ".to_owned(), Treatment::Field);
        }
        let (record, column) = folio_format::record_value(node);
        let around = self.repeat_around(node.span().start);
        let list = around
            .filter(|(name, _)| *name == record)
            .and_then(|(_, from)| self.records(from));
        let is_there = list.is_some_and(|list| list.column(column).is_some());
        let treatment = match is_there {
            true => Treatment::Field,
            false => Treatment::UnfilledField,
        };
        (format!("[{column}]"), treatment)
    }

    fn label_target(&self, label: &str) -> Option<&LabelTarget> {
        if let Some(folio) = &self.folio_references
            && let Some(target) = folio.labels.get(label)
            && target.file.as_deref() != Some(&folio.file)
        {
            return Some(target);
        }
        self.local_labels
            .get_or_init(|| {
                let mut labels = HashMap::new();
                for (label, node) in self.syntax.labels() {
                    labels.entry(label.to_owned()).or_insert_with(|| {
                        let number = self.numbers().get(&node.span().start).map(String::as_str);
                        LabelTarget::new(None, self.syntax.source(), node, number)
                    });
                }
                labels
            })
            .get(label)
    }

    /// Standalone text has no field values.
    pub(crate) fn fields(&self) -> &Fields {
        static NONE: std::sync::LazyLock<Fields> = std::sync::LazyLock::new(Fields::default);
        self.package_fields.as_deref().unwrap_or(&NONE)
    }

    pub fn field_tooltip(&self, range: Range<usize>) -> Option<SharedString> {
        let token = self.syntax.source().get(range)?;
        let body = token.strip_prefix("{{")?.strip_suffix("}}")?;
        let mut evaluation = Evaluation::new(self.fields());
        let (expression, result) = if let Some(expression) = body.strip_prefix('=') {
            (expression, evaluation.inline(expression))
        } else if let Some(expression) = self
            .fields()
            .get(body)
            .and_then(folio_format::FieldValue::formula)
        {
            (expression, evaluation.field(body))
        } else {
            return Some(field_label(body));
        };
        let expression = expression.trim();
        Some(match result {
            FormulaResult::Error(error) => format!("{expression}\n{error}").into(),
            _ => SharedString::new(expression),
        })
    }

    pub fn inline_tooltip(
        &self,
        range: Range<usize>,
        missing_reference: Option<fn(&str) -> SharedString>,
    ) -> Option<SharedString> {
        let token = self.syntax.source().get(range.clone())?;
        if let Some(note) = self.syntax.block_at(range.start).and_then(|block| {
            block
                .descendants()
                .find(|node| node.kind() == Kind::Footnote && node.span() == range)
        }) {
            return Some(self.footnote_text(note));
        }
        if let Some(reference) = self.syntax.block_at(range.start).and_then(|block| {
            block.descendants().find(|node| {
                let span = node.span();
                node.kind() == Kind::CrossReference
                    && span.start <= range.start
                    && range.end <= span.end
            })
        }) {
            let label = &reference
                .children()
                .find(|child| child.kind() == Kind::Target)?
                .text()[1..];
            if self.label_target(label).is_none() {
                return Some(missing_reference?(label));
            }
            if reference.span() == range {
                return Some(self.reference_tooltip(label));
            }
        }
        if token.starts_with("{{") {
            return self.field_tooltip(range);
        }
        if let Some(value) = token.strip_prefix("[[") {
            return Some(
                value
                    .trim_end_matches(']')
                    .replacen('.', " \u{b7} ", 1)
                    .into(),
            );
        }
        let picture = self.syntax.block_at(range.start).and_then(|block| {
            let mut nodes = block.descendants();
            nodes.find(|node| node.kind() == Kind::Picture && node.span() == range)
        });
        if let Some(picture) = picture {
            let alt = picture.children().find(|child| child.kind() == Kind::Alt)?;
            return Some(unescape(alt.text()).into());
        }
        if self.syntax.block_at(range.start).is_some_and(|block| {
            block
                .descendants()
                .any(|node| node.kind() == Kind::Alt && node.span() == range)
        }) {
            return Some(unescape(token).into());
        }
        Some(token.into())
    }

    /// A cross-reference's label and the first line of what it refers to.
    fn reference_tooltip(&self, label: &str) -> SharedString {
        match self.label_target(label) {
            Some(target) if !target.title.is_empty() => {
                format!("#{label}\n{}", target.title).into()
            }
            _ => format!("#{label}").into(),
        }
    }

    pub fn cross_reference_target(&self, offset: usize) -> Option<(&str, &LabelTarget)> {
        let reference =
            self.syntax.block_at(offset)?.descendants().find(|node| {
                node.kind() == Kind::CrossReference && node.span().contains(&offset)
            })?;
        let label = &reference
            .children()
            .find(|node| node.kind() == Kind::Target)?
            .text()[1..];
        Some((label, self.label_target(label)?))
    }

    pub fn root_at(&self, offset: usize) -> usize {
        let count = self.syntax.blocks().len();
        if offset == self.syntax.source().len()
            && (offset == 0 || self.syntax.source().ends_with('\n'))
        {
            return count;
        }
        let mut start = 0;
        let mut end = count;
        while start < end {
            let middle = start + (end - start) / 2;
            if self.syntax.block(middle).unwrap().span().end <= offset {
                start = middle + 1;
            } else {
                end = middle;
            }
        }
        start.min(count.saturating_sub(1))
    }

    pub fn at(&self, offset: usize, show_markup: bool) -> (BlockId, Block) {
        let root = self.root_at(offset);
        let mut blocks = self.blocks(root, show_markup);
        let part = blocks
            .partition_point(|block| block.source.end <= offset)
            .min(blocks.len().saturating_sub(1));
        (BlockId { root, part }, blocks.swap_remove(part))
    }

    pub fn cell_at(&self, offset: usize, show_markup: bool) -> Option<Block> {
        let (_, block) = self.at(offset, show_markup);
        block
            .table?
            .cells
            .into_iter()
            .find(|cell| cell.span.start <= offset && offset <= cell.span.end)
            .map(|cell| cell.block)
    }

    /// The caret for a place that is joined to another cell is at that
    /// cell's end.
    pub fn home(&self, offset: usize) -> usize {
        crate::table::Table::at(&self.syntax, offset)
            .and_then(|table| table.home(offset))
            .unwrap_or(offset)
    }

    pub fn adjacent_root(&self, id: BlockId, count: usize, forward: bool) -> Option<usize> {
        if forward {
            let root = id.root + usize::from(id.part + 1 == count);
            let len = self.syntax.blocks().len();
            (root < len || (root == len && self.syntax.source().ends_with('\n'))).then_some(root)
        } else if id.part > 0 {
            Some(id.root)
        } else {
            id.root.checked_sub(1)
        }
    }

    pub fn next_id(&self, id: BlockId, count: usize, forward: bool, next_count: usize) -> BlockId {
        if forward && id.part + 1 < count {
            BlockId {
                part: id.part + 1,
                ..id
            }
        } else if !forward && id.part > 0 {
            BlockId {
                part: id.part - 1,
                ..id
            }
        } else {
            BlockId {
                root: if forward { id.root + 1 } else { id.root - 1 },
                part: if forward { 0 } else { next_count - 1 },
            }
        }
    }

    pub fn blocks(&self, root: usize, show_markup: bool) -> Vec<Block> {
        self.project_root(
            root,
            if show_markup {
                ProjectMode::Markup
            } else {
                ProjectMode::Formatted
            },
        )
    }

    pub(crate) fn text_blocks(&self, root: usize) -> Vec<Block> {
        self.project_root(root, ProjectMode::Text)
    }

    pub(crate) fn clipboard_blocks(&self, root: usize) -> Vec<Block> {
        self.project_root(root, ProjectMode::Clipboard)
    }

    pub(crate) fn spelling_blocks(&self, root: usize) -> Vec<Block> {
        self.project_root(root, ProjectMode::Spelling)
    }

    /// What holds the empty line after a header, a footer or a text box, once something is
    /// written in it. An indented line there is still part of it for the reader.
    fn held_above(&self, root: usize) -> Option<Rc<Held>> {
        let is_open = |node: &Node<'_>| node.kind() == Kind::Blank && node.text().starts_with("  ");
        self.syntax.block(root).filter(is_open)?;
        let mut above = (0..root).rev().map_while(|root| self.syntax.block(root));
        let head = above.find(|node| !is_open(node))?;
        head.is_apart().then(|| Rc::new(Held::new(head, 0, None)))
    }

    /// The room under the line of the text before a block.
    fn room_before(&self, root: usize) -> f32 {
        let is_item = |node: Node<'_>| matches!(node.kind(), Kind::Bullet | Kind::Clause);
        let mut above = (0..root).rev().filter_map(|root| self.syntax.block(root));
        let Some(mut line) = above.find(|node| !node.is_apart() && node.placed().is_none()) else {
            return 0.;
        };
        let mut depth = 0;
        while is_item(line)
            && let Some(last) = line
                .children()
                .filter(|child| is_block(child.kind()))
                .last()
        {
            depth += 1;
            line = last;
        }
        let style = self.fields().house_style();
        match line.kind() {
            Kind::Bom
            | Kind::PageBreak
            | Kind::HorizontalLine
            | Kind::Contents
            | Kind::Repeat
            | Kind::Box
            | Kind::BlockEnd
            | Kind::Figure => 0.,
            Kind::Blank | Kind::Quote | Kind::Table => style.paragraph_spacing,
            _ => style.below(line, depth, self.syntax.block(root).is_some_and(is_item)),
        }
    }

    /// The tables that are one on paper with that at a root, since only the lines of repeats
    /// stand between them.
    pub fn printed_together(&self, root: usize) -> Vec<usize> {
        let kind = |root: usize| self.syntax.block(root).map(Node::kind);
        let is_in = |root: &usize| {
            matches!(
                kind(*root),
                Some(Kind::Table | Kind::Repeat | Kind::BlockEnd)
            )
        };
        if kind(root) != Some(Kind::Table) {
            return vec![root];
        }
        let before = (0..root).rev().take_while(is_in);
        let mut all: Vec<_> = before.collect();
        all.reverse();
        all.push(root);
        all.extend((root + 1..).take_while(is_in));
        all.retain(|root| kind(*root) == Some(Kind::Table));
        all
    }

    fn project_root(&self, root: usize, mode: ProjectMode) -> Vec<Block> {
        let Some(node) = self.syntax.block(root) else {
            let len = self.syntax.source().len();
            return vec![Block::new(len..len, Kind::Blank)];
        };
        let runs = if mode.reads_footnotes() {
            node.runs_with_notes()
        } else {
            node.visible_runs()
        };
        let mut blocks = Vec::new();
        let mut pending = vec![(node, 0, node.kind(), self.held_above(root))];
        while let Some((node, depth, kind, held)) = pending.pop() {
            let made = blocks.len();
            let held = self.held_at(node.span().start, held);
            // The lines in a box are as far in as the box lets them.
            let less = held.as_ref().map_or(0, |held| held.moves_in());
            let hold = |blocks: &mut [Block]| {
                for block in blocks {
                    block.held.clone_from(&held);
                    block.indent = block.indent.saturating_sub(less);
                }
            };
            let mut span = node.span();
            match node.kind() {
                Kind::Bom => continue,
                Kind::Blank if mode.text_only() => continue,
                Kind::CodeFence if !mode.text_only() => {
                    let body = node
                        .children()
                        .find(|child| child.kind() == Kind::CodeText)
                        .map(Node::span);
                    let mut start = span.start;
                    for line in node.text().split_inclusive('\n') {
                        let end = start + line.len();
                        let content = line.strip_suffix('\n').unwrap_or(line);
                        let mut block = Block::new(start..end, Kind::CodeFence);
                        block.indent = depth;
                        let treatment = if body.as_ref().is_some_and(|body| body.contains(&start)) {
                            Treatment::Text
                        } else {
                            Treatment::Markup
                        };
                        block.push(
                            content,
                            start..start + content.len(),
                            TextStyle {
                                code: true,
                                ..Default::default()
                            },
                            treatment,
                            false,
                        );
                        blocks.push(block);
                        start = end;
                    }
                    hold(&mut blocks[made..]);
                    continue;
                }
                // It starts or ends nothing, or not yet, so it is text that somebody can go on with.
                kind if folio_format::is_fence(kind)
                    && !mode.text_only()
                    && !self.is_paired(span.start) =>
                {
                    let line = node.text().trim_end_matches(['\r', '\n']);
                    let start =
                        span.start + line.len() - line.trim_start_matches([' ', '\t']).len();
                    let end = span.start + line.len();
                    let mut block = Block::new(span, Kind::Paragraph);
                    block.indent = depth;
                    let written = &self.syntax.source()[start..end];
                    let style = TextStyle::default();
                    block.push(written, start..end, style, Treatment::Text, false);
                    blocks.push(block);
                    hold(&mut blocks[made..]);
                    continue;
                }
                Kind::Table => {
                    self.project_table(node, depth, &runs, mode, &mut blocks);
                    hold(&mut blocks[made..]);
                    continue;
                }
                Kind::Blank => {
                    let mut start = span.start;
                    for text in node.text().split_inclusive('\n') {
                        let end = start + text.len();
                        let content = text.strip_suffix('\n').unwrap_or(text);
                        let mut block = Block::new(start..end, Kind::Blank);
                        block.push(
                            content,
                            start..start + content.len(),
                            TextStyle::default(),
                            Treatment::Text,
                            false,
                        );
                        blocks.push(block);
                        start = end;
                    }
                    hold(&mut blocks[made..]);
                    continue;
                }
                Kind::Quote => {
                    let start = pending.len();
                    let lines = node.children();
                    pending.extend(lines.map(|line| (line, depth, Kind::Quote, held.clone())));
                    pending[start..].reverse();
                    continue;
                }
                Kind::Header | Kind::Footer | Kind::TextBox => {
                    let lines: Vec<_> = node
                        .children()
                        .filter(|child| is_block(child.kind()) || child.kind() == Kind::Blank)
                        .collect();
                    if let Some(first) = lines.first() {
                        span.end = first.span().start;
                    }
                    let own = Rc::new(Held::new(node, depth, held.clone()));
                    let lines = lines.into_iter().rev();
                    pending.extend(lines.map(|line| (line, 0, line.kind(), Some(own.clone()))));
                }
                Kind::Bullet | Kind::Clause => {
                    let children: Vec<_> = node
                        .children()
                        .filter(|child| is_block(child.kind()))
                        .collect();
                    if let Some(first) = children.first() {
                        span.end = first.span().start;
                    }
                    pending.extend(
                        children
                            .into_iter()
                            .rev()
                            .map(|child| (child, depth + 1, child.kind(), held.clone())),
                    );
                }
                _ => {}
            }
            let first = runs.partition_point(|run| run.source.end <= span.start);
            let end = runs.partition_point(|run| run.source.start < span.end);
            let mut block = self.project(node, span, &runs[first..end], depth, mode);
            block.kind = kind;
            block.indent = block.indent.saturating_sub(less);
            if let Some(sides) = &mut block.stand.sides {
                sides[0] -= less as f32 * HouseStyle::INDENT;
            }
            if let Some(held) = &held {
                block.alignment = match node.has_alignment() {
                    true => block.alignment,
                    false => block.alignment.or(held.alignment),
                };
                block.wear(held.look);
                if held.is_running {
                    // The page fills these in, so nothing is missing.
                    let source = self.syntax.source();
                    let numbers = block.segments.iter_mut().filter(|part| {
                        matches!(&source[part.source.clone()], "{{page}}" | "{{pages}}")
                    });
                    numbers.for_each(|part| part.treatment = Treatment::Field);
                }
            }
            let next = pending
                .last()
                .map(|(next, level, ..)| (next.kind(), *level));
            let next = next.or_else(|| Some((self.syntax.block(root + 1)?.kind(), 0)));
            let is_before_item = next.is_some_and(|(next, level)| {
                matches!(next, Kind::Bullet | Kind::Clause) || level > depth && next != Kind::Blank
            });
            let style = self.fields().house_style();
            let below = style.below(node, depth, is_before_item);
            block.stand.above = block.stand.line.above.map(|above| {
                let before = match blocks.last() {
                    Some(last)
                        if matches!(
                            last.kind,
                            Kind::Header | Kind::Footer | Kind::TextBox | Kind::Box
                        ) =>
                    {
                        0.
                    }
                    Some(last) => last.stand.below.unwrap_or(style.paragraph_spacing),
                    None => self.room_before(root),
                };
                (above.value() - before).max(0.)
            });
            let is_own = block.stand.line.below.is_some() || below != style.paragraph_spacing;
            block.stand.below = is_own.then_some(below);
            block.held = match node.is_apart() {
                true => Some(Rc::new(Held::new(node, depth, held))),
                false => held,
            };
            blocks.push(block);
        }
        if blocks.is_empty() {
            blocks.push(Block::new(node.span(), node.kind()));
        }
        blocks
    }

    fn project_field(
        &self,
        node: Node<'_>,
        evaluation: &mut Evaluation<'_>,
        mode: ProjectMode,
    ) -> (String, Treatment) {
        if mode == ProjectMode::Spelling {
            return (" ".to_owned(), Treatment::Field);
        }
        let name = node
            .children()
            .find(|child| child.kind() == Kind::FieldName)
            .map(Node::text);
        let result = if let Some(name) = name {
            evaluation.field(name)
        } else {
            evaluation.inline(node.formula().unwrap().body)
        };
        match result {
            FormulaResult::Filled(text) => (text, Treatment::Field),
            FormulaResult::Unfilled if name.is_none_or(|name| self.calculated(name)) => {
                (FormulaResult::unfilled_label(), Treatment::UnfilledFormula)
            }
            FormulaResult::Unfilled => {
                (field_display(name.unwrap(), None), Treatment::UnfilledField)
            }
            FormulaResult::Error(_) => (FormulaResult::error_label(), Treatment::FormulaError),
        }
    }

    fn calculated(&self, name: &str) -> bool {
        self.fields()
            .get(name)
            .and_then(folio_format::FieldValue::formula)
            .is_some()
    }

    fn project_table(
        &self,
        table: Node<'_>,
        depth: usize,
        runs: &[Run],
        mode: ProjectMode,
        blocks: &mut Vec<Block>,
    ) {
        let grid = matches!(mode, ProjectMode::Formatted | ProjectMode::Markup);
        let cells = folio_format::table::grid(table);
        let mut settings = folio_format::table::columns(&cells);
        // The first rows of a table say how those look that repeat after them.
        let first = self
            .syntax
            .block(self.printed_together(self.root_at(table.span().start))[0]);
        let first = first
            .filter(|first| first.kind() == Kind::Table)
            .unwrap_or(table);
        if first.span() != table.span() {
            let of_first = folio_format::table::columns(&folio_format::table::grid(first));
            if of_first.len() == settings.len() {
                settings = of_first;
            }
        }
        let settings: Rc<[_]> = settings.into();
        let table_look = folio_format::table::look(first);
        let mut lines = folio_format::table::row_lines(&cells);
        table_look.draw(&mut lines);
        let mut lines = lines.into_iter();
        let is_tinted = |cell: &folio_format::table::GridCell<'_>| {
            cell.node.kind() == Kind::HeaderCell
                && cell.look.fill.is_none()
                && table_look.tints_header()
        };
        // The cells that cover rows below, with how many are left.
        let mut open: Vec<(folio_format::table::GridCell<'_>, usize)> = Vec::new();
        let mut rows = table.children().zip(cells).peekable();
        // The first cell says where the table comes from.
        let mut source = folio_format::table::source(table);
        while let Some((row, own)) = rows.next() {
            let mut block = Block::new(row.span(), row.kind());
            block.indent = depth;
            let mut projected_cells = Vec::new();
            let places: Vec<_> = folio_format::table::cells(row).map(Node::span).collect();
            for cell in own {
                let (columns, node) = (cell.column..cell.column + cell.columns, cell.node);
                let range = folio_format::table::cell_content(node);
                let first = runs.partition_point(|run| run.source.end <= range.start);
                let end = runs.partition_point(|run| run.source.start < range.end);
                let mut projected = self.project(node, range.clone(), &runs[first..end], 0, mode);
                let look = cell.look;
                let fill = look.fill.flatten();
                let on_dark = fill.is_some_and(|fill| is_dark(fill.rgb()));
                projected.wear(TextLook {
                    color: look.color.or(on_dark.then_some(TextColor::Rgb([0xff; 3]))),
                    font: table_look.font,
                    size: table_look.size,
                    ..TextLook::default()
                });
                projected.bold = look.bold.unwrap_or(false);
                if block.segments.is_empty() && projected_cells.is_empty() {
                    block.start_caret = projected.start_caret;
                } else if !block.text.is_empty() && (!grid || !projected.text.is_empty()) {
                    let gap = if grid {
                        block.segments.last().unwrap().source.end..projected.start_caret
                    } else {
                        range.start..range.start
                    };
                    block.push(" ", gap, TextStyle::default(), Treatment::Text, true);
                }
                for segment in &projected.segments {
                    block.push(
                        &projected.text[segment.display.clone()],
                        segment.source.clone(),
                        segment.style,
                        segment.treatment,
                        segment.atomic,
                    );
                }
                if grid {
                    if mode == ProjectMode::Formatted {
                        // What the group of the row does not say is told at its end.
                        let of_row = (columns.end == places.len()).then_some(row);
                        let groups = [Some(node), of_row].into_iter().flatten();
                        let unknown = groups.flat_map(unknown_words);
                        for tag in source.take().into_iter().chain(unknown) {
                            projected.push(
                                &tag_text(tag),
                                range.end..range.end,
                                TextStyle::default(),
                                Treatment::Tag,
                                true,
                            );
                        }
                    }
                    projected_cells.push(TableCell {
                        block: projected,
                        span: node.span().start..places[columns.end - 1].end,
                        alignment: cell.alignment(&settings),
                        is_left: cell.has_alignment(&settings)
                            && cell.alignment(&settings) == ColumnAlignment::Left,
                        columns,
                        above: None,
                        continues: cell.rows > 1,
                        fill,
                        is_tinted: is_tinted(&cell),
                        vertical: look.vertical,
                    });
                }
                if cell.rows > 1 {
                    open.push((cell, cell.rows));
                }
            }
            if grid {
                for (cell, left) in &mut open {
                    *left -= 1;
                    if cell.node.span().start >= row.span().start {
                        continue;
                    }
                    let columns = cell.column..cell.column + cell.columns;
                    let span = places[columns.start].start..places[columns.end - 1].end;
                    projected_cells.push(TableCell {
                        block: Block::new(span.start..span.start, cell.node.kind()),
                        span,
                        alignment: ColumnAlignment::Left,
                        is_left: false,
                        columns,
                        above: Some(cell.node.span()),
                        continues: *left > 0,
                        fill: cell.look.fill.flatten(),
                        is_tinted: is_tinted(cell),
                        vertical: None,
                    });
                }
                open.retain(|(_, left)| *left > 0);
                projected_cells.sort_by_key(|cell| cell.columns.start);
            }
            if grid {
                block.table = Some(TableRow {
                    start: table.span().start,
                    last: rows.peek().is_none(),
                    cells: projected_cells,
                    columns: settings.clone(),
                    lines: lines.next().unwrap_or_default(),
                    look: table_look,
                    height: folio_format::table::row_height(row),
                });
            }
            blocks.push(block);
        }
    }

    fn project(
        &self,
        node: Node<'_>,
        span: Range<usize>,
        runs: &[Run],
        depth: usize,
        mode: ProjectMode,
    ) -> Block {
        let show_markup = mode == ProjectMode::Markup;
        let source = self.syntax.source();
        let end = span.end - usize::from(source[span.clone()].ends_with('\n'));
        let kind = node.kind();
        let mut block = Block::new(span.clone(), kind);
        block.start_caret = end;
        block.indent = depth;
        let style = self.fields().house_style();
        block.alignment = style.alignment(node, depth);
        block.is_left = node.has_alignment() && block.alignment.is_none();
        block.look = style.look(node, depth);
        block.bold = style.is_bold(node, depth);
        let sides = style.stand(node, depth);
        let usual = [depth as f32 * HouseStyle::INDENT, 0., 0.];
        block.stand = Stand {
            line: style.line_look(node, depth),
            sides: (sides != usual).then_some(sides),
            above: None,
            below: None,
            tabs: node.tabs(),
        };
        let own = TextStyle {
            look: block.look,
            ..TextStyle::default()
        };
        if !show_markup {
            if kind == Kind::Bullet {
                block.push("•  ", span.start..span.start, own, Treatment::Text, true);
            }
            if mode != ProjectMode::Spelling
                && let Some(number) = node
                    .children()
                    .find(|child| child.kind() == Kind::AutomaticNumber)
            {
                // Each copy of a line that repeats has a number of its own.
                let around = self.repeat_around(span.start);
                let display = match around.and_then(|(_, from)| self.records(from)) {
                    Some(_) => number.text().trim(),
                    None => &self.numbers()[&span.start],
                };
                block.push(
                    &format!("{display}  "),
                    number.span(),
                    own,
                    match self.is_result {
                        true => Treatment::Text,
                        false => Treatment::Number,
                    },
                    true,
                );
            }
            block.prefix_end = block.text.len();
        }
        match kind {
            Kind::Figure => block.figure = Figure::new(node),
            Kind::Header | Kind::Footer => {
                if node.running_pages() != folio_format::RunningPages::All {
                    let group = node.children().find(|part| part.kind() == Kind::Attributes);
                    let words = group.into_iter().flat_map(|group| group.children());
                    let pages = words.filter(|word| matches!(word.kind(), Kind::Pages(_)));
                    block.words = pages.map(|word| word.text().replace('=', " ")).collect();
                }
            }
            Kind::Contents => {
                let group = node.children().find(|part| part.kind() == Kind::Attributes);
                let words = group.into_iter().flat_map(|group| group.children());
                let words = words
                    .filter(|word| matches!(word.kind(), Kind::Levels(_) | Kind::OnlyDocuments));
                let words: Vec<_> = words.map(|word| word.text().replace('=', " ")).collect();
                block.words = words.join(" \u{b7} ");
            }
            Kind::Repeat => {
                let (name, from) = folio_format::repeat_head(node);
                block.repeat = Some(RepeatHead {
                    name: name.to_owned(),
                    from: from.to_owned(),
                    count: self.records(from).map(|list| list.rows.len()),
                });
            }
            Kind::TextBox | Kind::HorizontalLine | Kind::PageBreak => {
                let words = node.apart().into_iter();
                block.words = said(words.filter(|word| !DRAWN.contains(&word.name)));
                if kind == Kind::HorizontalLine {
                    let border = node.apart().into_iter().find(|word| word.name == "border");
                    let line = border.and_then(|word| CellLine::read(&word.value?)?);
                    block.stand.line.lines[0] = line;
                }
            }
            _ => {}
        }

        let mut inlays: Vec<Inlay> = Vec::new();
        let mut missing_refs = Vec::new();
        let mut note_end = 0;
        if !show_markup {
            let mut evaluation = Evaluation::new(self.fields());
            // Fields and references are contiguous source tokens, even though
            // visible_runs exposes their delimiters and labels separately.
            for child in node
                .descendants()
                .take_while(|child| child.span().start < span.end)
            {
                if child.span().start < note_end {
                    continue;
                }
                match child.kind() {
                    Kind::Field | Kind::Formula => {
                        let (display, treatment) = self.project_field(child, &mut evaluation, mode);
                        inlays.push((child.span(), display, treatment, false));
                    }
                    Kind::RecordValue => {
                        let (display, treatment) = self.project_value(child, mode);
                        inlays.push((child.span(), display, treatment, false));
                    }
                    Kind::CrossReference => {
                        let label = &child
                            .children()
                            .find(|child| child.kind() == Kind::Target)
                            .unwrap()
                            .text()[1..];
                        let implicit =
                            !child.children().any(|child| child.kind() == Kind::LinkText);
                        let target = (mode == ProjectMode::Formatted
                            || implicit && mode != ProjectMode::Spelling)
                            .then(|| self.label_target(label))
                            .flatten();
                        if mode == ProjectMode::Formatted && target.is_none() {
                            missing_refs.push(child.span());
                        }
                        if !implicit {
                            continue;
                        }
                        let display = if mode == ProjectMode::Spelling {
                            " ".to_owned()
                        } else {
                            target
                                .and_then(|target| target.number.as_deref())
                                .map_or_else(
                                    || format!("[{label}]"),
                                    |number| folio_format::reference_text(number).to_owned(),
                                )
                        };
                        inlays.push((child.span(), display, Treatment::Text, true));
                    }
                    Kind::Picture if mode == ProjectMode::Formatted => {
                        if let Some(picture) = Figure::new(child) {
                            block.pictures.push((child.span().start, picture));
                        }
                        let shown = (PICTURE.to_owned(), Treatment::Picture);
                        inlays.push((child.span(), shown.0, shown.1, false));
                    }
                    Kind::Footnote if !mode.reads_footnotes() => {
                        note_end = child.span().end;
                        if mode == ProjectMode::Formatted {
                            let number = self.footnote_number(child.span());
                            inlays.push((
                                child.span(),
                                number.to_string(),
                                Treatment::Footnote,
                                false,
                            ));
                        }
                    }
                    Kind::Attributes if mode == ProjectMode::Formatted => {
                        let at = child.span().start;
                        for token in child.children() {
                            let tag = match token.kind() {
                                Kind::Label => format!("#{}", token.text()),
                                Kind::Start(n) => format!("{}\u{a0}{n}", self.start_tag),
                                Kind::Language(language) => {
                                    match (&self.unchecked_tag, language.tag()) {
                                        (None, _) => continue,
                                        (Some(_), Some(tag)) => {
                                            folio_format::language_code(tag).to_uppercase()
                                        }
                                        (Some(unchecked), None) => unchecked.to_string(),
                                    }
                                }
                                Kind::Unknown => token.text().to_owned(),
                                _ => continue,
                            };
                            inlays.push((at..at, tag_text(&tag), Treatment::Tag, false));
                        }
                        let words = node.apart().into_iter();
                        let words = said(words.filter(|word| !DRAWN.contains(&word.name)));
                        if kind == Kind::Figure && !words.is_empty() {
                            inlays.push((at..at, tag_text(&words), Treatment::Tag, false));
                        }
                    }
                    _ => {}
                }
            }
        }

        let mut inlays = inlays.into_iter().peekable();
        let mut consumed = span.start;
        let push_inlay = |block: &mut Block, (range, display, treatment, link): Inlay| {
            let first = runs.partition_point(|part| part.source.end <= range.start);
            let mut style = runs[first..]
                .iter()
                .take_while(|part| part.source.start < range.end)
                .find_map(|part| match part.kind {
                    RunKind::Visible(style) => Some(style),
                    RunKind::Break | RunKind::Hidden => None,
                })
                .unwrap_or_default();
            style.look = block.look.with(style.look);
            style.link |= link;
            if source[range.clone()].starts_with("{{=") {
                style.role = TextRole::Formula;
            }
            if treatment == Treatment::Footnote {
                style.script = Script::Super;
            }
            let atomic = !matches!(treatment, Treatment::Markup);
            let end = range.end;
            block.push(&display, range, style, treatment, atomic);
            end
        };
        for run in runs {
            while let Some(inlay) = inlays.next_if(|(range, ..)| range.start <= run.source.start) {
                consumed = push_inlay(&mut block, inlay);
            }
            let start = run.source.start.max(consumed);
            let mut style = run.kind.visible_style();
            style.look = block.look.with(style.look);
            let stop = run.source.end.min(end);
            if start >= stop {
                continue;
            }
            let (display, treatment) = match run.kind {
                RunKind::Hidden if show_markup => (&source[start..stop], Treatment::Markup),
                RunKind::Hidden => continue,
                RunKind::Break if show_markup => (&source[start..stop], Treatment::Markup),
                RunKind::Break => ("\n", Treatment::Text),
                RunKind::Visible(_) => match style.role {
                    TextRole::Alt if !show_markup => continue,
                    TextRole::Field | TextRole::Formula if show_markup => {
                        (&source[start..stop], Treatment::Field)
                    }
                    _ => (&source[start..stop], Treatment::Text),
                },
            };
            block.push(
                display,
                start..stop,
                style,
                treatment,
                display.len() != stop - start,
            );
        }
        for inlay in inlays {
            push_inlay(&mut block, inlay);
        }
        for range in missing_refs {
            let first = block
                .segments
                .partition_point(|part| part.source.end <= range.start);
            for segment in block.segments[first..]
                .iter_mut()
                .take_while(|part| part.source.start < range.end)
            {
                segment.treatment = Treatment::ReferenceError;
                segment.style.link = false;
            }
        }
        if let Some(first) = block
            .segments_at(block.prefix_end..block.text.len())
            .first()
        {
            block.start_caret = first.source.start;
        }
        block.hanging_end = block.prefix_end;
        if !show_markup
            && let Some(number) = node
                .children()
                .find(|child| child.kind() == Kind::LiteralNumber)
        {
            block.hanging_end = block.display_at(number.span().end + 1);
        }
        block
    }
}

/// What the group of a cell or a row says that means nothing.
fn unknown_words<'a>(of: Node<'a>) -> impl Iterator<Item = &'a str> {
    let group = of.children().find(|child| child.kind() == Kind::Attributes);
    let words = group.into_iter().flat_map(|group| group.children());
    let unknown = words.filter(|word| word.kind() == Kind::Unknown);
    unknown.map(|word| word.text())
}

/// A space, and the pill with its own room.
fn tag_text(tag: &str) -> String {
    format!(" \u{2009}{tag}\u{2009}")
}

/// Display a filled field or its bracketed placeholder.
pub fn field_display(name: &str, value: Option<&str>) -> String {
    value
        .filter(|value| !value.is_empty())
        .map_or_else(|| format!("[{name}]"), str::to_owned)
}

/// Human-readable label for a field key.
pub fn field_label(name: &str) -> SharedString {
    let mut label = name.rsplit('.').next().unwrap_or(name).replace('_', " ");
    if let Some(first) = label.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    label.into()
}

/// A line of visible text with source coordinates in the normalized buffer.
pub struct VisibleLine<'a> {
    block: &'a Block,
    range: Range<usize>,
}

impl VisibleLine<'_> {
    pub fn text(&self) -> &str {
        &self.block.text[self.range.clone()]
    }

    pub fn source_range(&self, range: Range<usize>) -> Range<usize> {
        self.block
            .source_span(self.range.start + range.start..self.range.start + range.end)
    }
}

/// Visit projected lines until the callback breaks. Offsets refer to the document source.
pub fn visit_visible_lines<B>(
    document: Document,
    package_fields: Option<Arc<Fields>>,
    mut visit: impl FnMut(VisibleLine<'_>) -> std::ops::ControlFlow<B>,
) -> std::ops::ControlFlow<B> {
    let mut projection = Projection::from_document(document);
    projection.package_fields = package_fields;
    for root in 0..projection.syntax.blocks().len() {
        for block in projection.text_blocks(root) {
            let mut start = 0;
            for line in block.text.split_inclusive('\n') {
                let end = start + line.strip_suffix('\n').unwrap_or(line).len();
                if start < end {
                    visit(VisibleLine {
                        block: &block,
                        range: start..end,
                    })?;
                }
                start += line.len();
            }
        }
    }
    std::ops::ControlFlow::Continue(())
}

trait VisibleStyle {
    fn visible_style(self) -> TextStyle;
}

impl VisibleStyle for RunKind {
    fn visible_style(self) -> TextStyle {
        match self {
            Self::Visible(style) => style,
            Self::Break | Self::Hidden => TextStyle::default(),
        }
    }
}

pub(crate) fn is_block(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Paragraph
            | Kind::Heading(_)
            | Kind::Bullet
            | Kind::Clause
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

pub(crate) fn unescape(text: &str) -> String {
    let mut chars = text.chars().peekable();
    let mut result = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            result.push(chars.next().unwrap());
        } else {
            result.push(ch);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_footnote_is_its_number_and_says_its_text() {
        let source = "One[footnote: **First** \\ {{buyer}} of [](#sale).], two[footnote: b].\n#. Sale {#sale}\n";
        let mut projection = Projection::new(source);
        let mut fields = Fields::default();
        fields.set("buyer", "Acme").unwrap();
        projection.package_fields = Some(Arc::new(fields));
        projection.footnotes_before = 2;
        let block = &projection.blocks(0, false)[0];
        assert_eq!(block.text, "One3, two4.");
        let words: Vec<_> = block.words().map(|word| &block.text[word]).collect();
        assert_eq!(words, ["One", "3", ",", " ", "two", "4", "."]);
        let markers: Vec<_> = block
            .segments
            .iter()
            .filter(|segment| segment.treatment == Treatment::Footnote)
            .collect();
        let notes: Vec<_> = projection.syntax.footnotes().map(Node::span).collect();
        assert_eq!(markers.len(), 2);
        for (marker, note) in markers.iter().zip(&notes) {
            assert_eq!(&marker.source, note);
            assert!(marker.atomic);
            assert_eq!(marker.style.script, Script::Super);
        }
        assert_eq!(
            projection.inline_tooltip(notes[0].clone(), None).as_deref(),
            Some("First\nAcme of 1.")
        );
        assert_eq!(projection.footnote_around(notes[0].start), None);
        assert_eq!(
            projection.footnote_around(notes[0].start + 1),
            Some(notes[0].clone())
        );
        assert_eq!(projection.footnote_around(notes[0].end), None);

        let text = |blocks: Vec<Block>| blocks[0].text.clone();
        assert_eq!(
            text(projection.text_blocks(0)),
            "One\nFirst\nAcme of 1.\n, two\nb\n."
        );
        assert_eq!(
            text(projection.blocks(0, true)),
            source.lines().next().unwrap()
        );
        assert_eq!(
            text(projection.clipboard_blocks(0)),
            source.lines().next().unwrap()
        );
        assert!(
            projection.blocks(0, true)[0]
                .segments
                .iter()
                .any(|segment| segment.style.bold)
        );
    }

    #[test]
    fn a_word_that_means_nothing_is_shown() {
        for (source, shown) in [
            ("Text {colour=red align=center}\n", "colour=red"),
            ("[Some]{size=900} text\n", "size=900"),
            ("| a {glow=1} | b |\n", "glow=1"),
            ("| a | b | {top=wavy}\n", "top=wavy"),
        ] {
            let mut blocks = Projection::new(source).blocks(0, false).into_iter();
            let mut segments = blocks
                .next()
                .unwrap()
                .inline_blocks()
                .flat_map(|block| {
                    let segments = block.segments.iter();
                    let tags = segments.filter(|segment| segment.treatment == Treatment::Tag);
                    tags.map(|tag| block.text[tag.display.clone()].to_owned())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
                .into_iter();
            assert_eq!(segments.next().as_deref(), Some(&*tag_text(shown)));
            assert_eq!(segments.next(), None);
        }
    }

    #[test]
    fn separate_lines_and_generated_text_have_source_positions() {
        let source = "#. First {#first}\n   #. **Second** [ ](#first)\n\n[](#first) {{buyer}} {{seller}}\nflow\nnext\n";
        let mut projection = Projection::new(source);
        let mut fields = Fields::default();
        fields.set("buyer", "Acme").unwrap();
        projection.package_fields = Some(Arc::new(fields));
        let blocks: Vec<_> = (0..projection.syntax.blocks().len())
            .flat_map(|root| projection.blocks(root, false))
            .collect();
        let text: Vec<_> = blocks.iter().map(|block| block.text.as_str()).collect();
        assert_eq!(
            text,
            [
                "1.  First \u{2009}#first\u{2009}",
                "1.1  Second  ",
                "",
                "1 Acme [seller]",
                "flow",
                "next"
            ],
        );
        let body = &blocks[3];
        let field = body
            .segments
            .iter()
            .find(|segment| segment.treatment == Treatment::Field)
            .unwrap();
        assert_eq!(&source[field.source.clone()], "{{buyer}}");
        assert!(field.atomic);
        let bold = &blocks[1];
        let end = source.find("Second").unwrap() + "Second".len();
        assert_eq!(
            bold.source_at(bold.text.find("Second").unwrap() + "Second".len()),
            end
        );
        assert!(bold.segments.iter().any(|segment| segment.style.bold));
    }

    #[test]
    fn formulas_project_to_atomic_results_in_text_and_table_rows() {
        let source = "Value {{payment}} {{= 1 / 0}} {{= price * rate}}.\n\n|= Due |= Calculation |\n| {{payment}} | {{= 0.25 | percent}} |";
        let mut projection = Projection::new(source);
        projection.package_fields = Some(Arc::new(
            Fields::from_json(
                br#"{
            "price":{"type":"number","value":"3"},
            "rate":{"type":"number"},
            "payment":{"type":"number","formula":"price * 2"}
        }"#,
            )
            .unwrap(),
        ));

        let blocks = projection.blocks(0, false);
        assert_eq!(blocks[0].text, "Value 6 Formula error Unfilled formula.");
        let substitutions: Vec<_> = blocks[0]
            .segments
            .iter()
            .filter(|segment| segment.atomic)
            .map(|segment| (&source[segment.source.clone()], segment.treatment))
            .collect();
        assert_eq!(substitutions.len(), 3);
        assert_eq!(substitutions[0].0, "{{payment}}");
        assert!(substitutions[1].1 == Treatment::FormulaError);
        assert!(substitutions[2].1 == Treatment::UnfilledFormula);
        let range = blocks[0]
            .segments
            .iter()
            .find(|segment| segment.treatment == Treatment::FormulaError)
            .unwrap()
            .source
            .clone();
        assert_eq!(
            projection.field_tooltip(range).unwrap().as_ref(),
            "1 / 0\nDivision by zero"
        );
        let table = projection.blocks(2, false);
        assert_eq!(table.len(), 2);
        assert_eq!(table[1].text, "6 25%");
        assert_eq!(
            projection.blocks(2, true)[1].text,
            "{{payment}} {{= 0.25 | percent}}"
        );
        assert_eq!(projection.syntax.source(), source);
    }

    #[test]
    fn package_field_projection_tracks_live_values() {
        let source = "Buyer: {{buyer}}\n";
        let mut projection = Projection::new(source);
        assert_eq!(projection.blocks(0, false)[0].text, "Buyer: [buyer]");
        projection.package_fields = Some(Arc::default());
        assert_eq!(projection.blocks(0, false)[0].text, "Buyer: [buyer]");

        let mut fields = Fields::default();
        fields.set("buyer", "Rowan LLC").unwrap();
        projection.package_fields = Some(Arc::new(fields));
        let blocks = projection.blocks(0, false);
        assert_eq!(blocks[0].text, "Buyer: Rowan LLC");
        let field = blocks[0]
            .segments
            .iter()
            .find(|segment| segment.treatment == Treatment::Field)
            .unwrap();
        assert_eq!(&source[field.source.clone()], "{{buyer}}");
        assert!(field.atomic);
    }

    #[test]
    fn cross_reference_hover_names_its_target() {
        let source = "#. **Sale** and purchase {#sale}\n   #. Price\n\nSee [](#sale), [](#gone).\n";
        let projection = Projection::new(source);
        let span = |token: &str| {
            let start = source.find(token).unwrap();
            start..start + token.len()
        };
        assert_eq!(
            projection
                .inline_tooltip(span("[](#sale)"), None)
                .as_deref(),
            Some("#sale\nSale and purchase")
        );
        assert_eq!(
            projection
                .inline_tooltip(
                    span("[](#gone)"),
                    Some(|label| format!("Missing #{label}").into())
                )
                .as_deref(),
            Some("Missing #gone")
        );
    }

    #[test]
    fn corpus_and_random_combinations_round_trip_each_caret() {
        use proptest::{prelude::*, test_runner::TestRunner};

        let corpus =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/format/corpus");
        let strings: Vec<_> = std::fs::read_dir(corpus)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "fdoc")
            })
            .map(|path| std::fs::read_to_string(path).unwrap().replace("\r\n", "\n"))
            .collect();
        let verify = |source: &str| {
            let projection = Projection::new(source);
            for markup in [false, true] {
                for root in 0..projection.syntax.blocks().len() {
                    for projected in projection.blocks(root, markup) {
                        for block in projected.inline_blocks() {
                            let mut previous = block.source.start;
                            for caret in block.carets() {
                                let at = block.source_at(caret);
                                assert!(source.is_char_boundary(at), "{source:?} at {at}");
                                assert!(
                                    at >= previous && at <= block.source.end,
                                    "{source:?} at {at}"
                                );
                                assert_eq!(
                                    block.display_at(at),
                                    caret,
                                    "{source:?}, {:?}, offset {at}",
                                    block.text
                                );
                                assert!(
                                    !block.segments.iter().any(|segment| segment.atomic
                                        && segment.source.start < at
                                        && at < segment.source.end),
                                    "{source:?} at {at}"
                                );
                                previous = at;
                            }
                            let mut end = 0;
                            for segment in &block.segments {
                                assert_eq!(segment.display.start, end);
                                if !segment.atomic {
                                    assert_eq!(
                                        &block.text[segment.display.clone()],
                                        &source[segment.source.clone()]
                                    );
                                }
                                end = segment.display.end;
                            }
                            assert_eq!(end, block.text.len());
                            for at in block
                                .source
                                .clone()
                                .filter(|&at| source.is_char_boundary(at))
                            {
                                assert!(block.text.is_char_boundary(block.display_at(at)));
                            }
                        }
                    }
                }
            }
        };
        for source in &strings {
            verify(source);
        }
        let fragment = prop_oneof![
            3 => prop::sample::select(strings),
            2 => prop::collection::vec(any::<char>(), 0..16).prop_map(|chars| chars.into_iter().collect()),
        ];
        let corpus = prop::collection::vec((fragment, any::<bool>()), 1..9);
        TestRunner::new(ProptestConfig::with_cases(256))
            .run(&corpus, |fragments| {
                let mut source = String::new();
                for (text, newline) in fragments {
                    source.push_str(&text);
                    if newline {
                        source.push('\n');
                    }
                }
                let normalized = crate::normalized_source(source.as_bytes()).unwrap();
                verify(&normalized);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn proposal_cards_and_redlines_use_display_runs_in_document_context() {
        use folio_format::compare::ChangeKind;

        let source = "#. Header {start=5}\n   #. Under {{jurisdiction.law}}.";
        let mut projection = Projection::new(source);
        let mut fields = Fields::default();
        fields.set("jurisdiction.law", "English law").unwrap();
        projection.package_fields = Some(Arc::new(fields));
        let start = source.find("{{").unwrap();
        let range = start..source.len() - 1;
        let marks = [
            ReviewMark {
                range: range.clone(),
                kind: ChangeKind::Replace,
                deleted: None,
                proposed: Some("Welsh law".into()),
                remove_live: true,
                agent_proposal: Some(0),
            },
            ReviewMark {
                range: source.len()..source.len(),
                kind: ChangeKind::Insert,
                deleted: None,
                proposed: Some("\n   #. **Courts** of {{jurisdiction.courts}}.".into()),
                remove_live: false,
                agent_proposal: Some(1),
            },
            ReviewMark {
                range: source.len()..source.len(),
                kind: ChangeKind::Insert,
                deleted: None,
                proposed: Some("\n   #. Keep this line.".into()),
                remove_live: false,
                agent_proposal: Some(2),
            },
        ];
        let before = projection.review_preview(range);
        assert_eq!(before.0.text, "English law");
        assert!(before.0.segments[0].treatment == Treatment::Field);

        let previews = projection.proposed_inlays(&marks);
        assert_eq!(previews[&0].0.text, "Welsh law");
        let inserted = &previews[&1].0;
        assert_eq!(inserted.text, "\n5.2  Courts of [jurisdiction.courts].");
        assert_eq!(previews[&2].0.text, "\n5.3  Keep this line.");
        assert!(inserted.segments.iter().any(|segment| {
            segment.style.bold && &inserted.text[segment.display.clone()] == "Courts"
        }));
        assert!(inserted.segments.iter().any(|segment| {
            segment.treatment == Treatment::UnfilledField
                && &inserted.text[segment.display.clone()] == "[jurisdiction.courts]"
        }));

        let mut block = projection.blocks(0, false).pop().unwrap();
        block.review(&marks, true, Some(&previews));
        assert_eq!(
            block.text,
            "5.1  Under English lawWelsh law.\n5.2  Courts of [jurisdiction.courts].\n5.3  Keep this line."
        );
        assert!(block.segments.iter().any(|segment| {
            segment.is_review_inlay()
                && segment.source == (source.len()..source.len())
                && segment.treatment == Treatment::Number
                && &block.text[segment.display.clone()] == "5.2  "
        }));
    }

    #[test]
    fn a_proposed_line_before_a_clause_keeps_newlines_out_of_its_hanging_prefix() {
        use folio_format::compare::ChangeKind;

        let projection = Projection::new("#. Payment");
        let marks = [ReviewMark {
            range: 0..0,
            kind: ChangeKind::Insert,
            deleted: None,
            proposed: Some("#. Terms\n".into()),
            remove_live: false,
            agent_proposal: Some(0),
        }];
        let previews = projection.proposed_inlays(&marks);
        let mut block = projection.blocks(0, false).pop().unwrap();
        block.review(&marks, true, Some(&previews));
        assert_eq!(block.text, "1.  Terms\n1.  Payment");
        assert!(!block.text[..block.hanging_end].contains('\n'));
    }
}
