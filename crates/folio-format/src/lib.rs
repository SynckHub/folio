//! Lossless parsing and source projections for the Folio v0 format.

mod blocks;
mod boxed;
mod chart;
pub mod clipboard;
pub mod commands;
pub mod compare;
mod contents;
mod crop;
pub mod edits;
mod fields;
mod inline;
mod language;
mod line;
mod look;
pub mod marks;
pub mod merge;
mod projection;
mod reading;
mod repeat;
pub mod settle;
pub mod table;
mod terms;
mod visible;
mod window;
mod words;

pub use boxed::{BoxLook, Boxed, code_edges, code_in_item, is_fence};
pub use chart::{
    AxisLook, Chart, ChartKind, ChartLook, ChartSeries, ChartWord, ChartWriter, Legend, SeriesLook,
    SeriesMark, check_chart_word, check_series_word, shows_a_date,
};
pub use contents::{ContentsEntry, ContentsLook, ContentsPart, contents, titles};
pub use crop::Crop;
pub use fields::{
    Columns, Currency, DateOrder, DateWords, Evaluation, FieldType, FieldValue, Fields,
    FieldsError, FormulaError, FormulaResult, HouseStyle, InputType, InvalidFieldName,
    InvalidFieldValue, Length, LengthUnit, LineCount, LineNumbers, Margins, NotePlace,
    NumberFormat, OwnPages, Page, PageFont, PageSetup, Paper, RunningLine, RunningText, SETTINGS,
    Side, entry_of, field_of, formula_for_sheets, formula_references, read_inputs, small_number,
};
pub use inline::{autolink_href, field_name};
pub use language::{Language, guess_language, is_same_language, language_code};
pub use line::{
    LineLook, Measure, NumberedLines, Placed, RunningPages, SHAPES, TAB_STOP, TabAlignment,
    TabFill, TabStop, TableLines, TableLook, VerticalAlignment, before_point, picture_size,
};
pub use look::{
    ACCENT, CellLine, CellLook, CellSide, Fade, FadeWay, Fill, LevelLook, LineStyle, Pattern,
    TextColor, TextLook, TextSize, Tone, Weight, is_dark,
};
pub use projection::{
    BlockAlignment, Clause, ClauseCounter, ClauseNumber, CrossReference, Field, Formula, Heading,
    Number, NumberingPattern, NumberingStyle, Run, RunKind, Script, TextRole, TextStyle,
    document_clause_numbers, reference_text,
};
pub use reading::{plain_texts, running_texts, shown_fields, shown_sources, whole_clause_numbers};
pub use repeat::{
    AllExpanded, Copied, Expanded, Lists, Records, RepeatMistake, RepeatProblem, Repeated, expand,
    numbers_of_lines, record_value, repeat_head, written_numbers,
};
pub use terms::{Definition, Term, TermUse, Terms, Undefined, terms};
pub use visible::{VisibleText, lines_with};
pub use window::{Seen, Show, Shown, ShownBody, ShownLine, Window, WindowSeries, Words};
pub use words::{Word, read_words, write_word};

use blocks::{BlockParser, Lines};
use std::fmt::Write as _;
use std::ops::Range;

/// A semantic node or a source token. Children, when present, partition the parent span.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Bom,
    Blank,
    Heading(u8),
    Paragraph,
    Bullet,
    Clause,
    LiteralNumber,
    AutomaticNumber,
    ClauseEscape,
    Quote,
    CodeFence,
    CodeInfo,
    CodeText,
    Table,
    HeaderRow,
    Row,
    Cell,
    HeaderCell,
    /// `<`: its place belongs to the cell on its left.
    JoinedLeft,
    /// `^`: its place belongs to the cell above.
    JoinedAbove,
    Figure,
    /// A picture among the words of a line.
    Picture,
    Alt,
    Target,
    Caption,
    PageBreak,
    HorizontalLine,
    Contents,
    /// `[header]` and the lines below it that it holds.
    Header,
    Footer,
    /// `[text] {at=2,1 box=5x2}`, at a place of the page, and the lines that it holds.
    TextBox,
    /// `::: for each seller in Sellers`: what is below it, up to `:::`, is there once for each
    /// record. Both are lines of their own, and hold nothing.
    Repeat,
    /// `::: box {fill=accent-10}`: what is below it, up to `:::`, is in a box.
    Box,
    /// `:::`, which ends a repeat or a box.
    BlockEnd,
    /// What a repeat calls each record, such as `seller`.
    RecordName,
    /// `[[seller.Name]]`: what the record has in a column.
    RecordValue,
    ColumnName,
    /// `[footnote: text]`
    Footnote,
    Attributes,
    Label,
    /// Left is what nothing says, too.
    Alignment(Option<BlockAlignment>),
    Start(u64),
    Width(u8),
    /// What is cut away from a picture.
    Crop(Crop),
    /// Of text, or that a cell has none of its own.
    Color(Option<TextColor>),
    /// The colour behind a cell or a row, or that there is none.
    Fill(Option<TextColor>),
    /// A line beside a cell, or that there is none.
    Border(CellSide, Option<CellLine>),
    /// Its text includes the quotes around a name with spaces.
    Font(PageFont),
    Size(TextSize),
    /// Of a heading or a header cell, which are bold by themselves.
    NotBold,
    SmallCaps,
    Language(Language),
    /// The room above a line, in points.
    Above(Measure),
    Below(Measure),
    LineSpacing(Measure),
    /// From the left and from the right, in centimetres.
    Indent(Measure, Measure),
    FirstLine(Measure),
    /// Its text says where they are.
    Tabs,
    /// Those of a whole table.
    TableLines(TableLines, Option<CellLine>),
    Padding(Measure, Measure),
    TablePlace(BlockAlignment),
    /// Of a row, in centimetres.
    Height(Measure),
    Vertical(VerticalAlignment),
    /// The pages that a header or a footer is for.
    Pages(RunningPages),
    /// How many levels of headings a table of contents has.
    Levels(u8),
    /// A table of contents lists no sheets and no presentations.
    OnlyDocuments,
    /// A word of what stands apart from the lines: [`Node::apart`].
    Look,
    /// A word of a group that says nothing where it stands, with its value.
    Unknown,
    /// The place in a sheet that a table comes from. Its text includes the
    /// quotes around a name with spaces.
    Source,
    Bold,
    Italic,
    Underline,
    Strike,
    Superscript,
    Subscript,
    Highlight,
    /// `[text]{color=red}`: text with a look of its own.
    Styled,
    Code,
    Link,
    CrossReference,
    Autolink,
    LinkText,
    Title,
    Field,
    FieldName,
    Formula,
    FormulaBody,
    Escape,
    /// A `\` between spaces in a table cell or a footnote.
    LineBreak,
    Markup,
    Text,
}

/// Whether a line is read from right to left: the first of its letters that has a direction is
/// Arabic, Hebrew or of another script that is.
pub fn is_right_to_left(line: &str) -> bool {
    !line.is_ascii() && unicode_bidi::get_base_direction(line) == unicode_bidi::Direction::Rtl
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ColumnAlignment {
    #[default]
    Left,
    Center,
    Right,
}

/// Nodes are stored in preorder, with spans relative to their top-level block.
/// Reusing a block after an edit requires relocating only its starting offset.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Syntax {
    kind: Kind,
    start: usize,
    end: usize,
    next: usize,
}

type Block = Vec<Syntax>;

struct Builder {
    base: usize,
    nodes: Block,
}

impl Builder {
    fn new(base: usize) -> Self {
        Self {
            base,
            nodes: Vec::new(),
        }
    }

    fn open(&mut self, kind: Kind, start: usize) -> usize {
        let index = self.nodes.len();
        self.nodes.push(Syntax {
            kind,
            start: start - self.base,
            end: start - self.base,
            next: index + 1,
        });
        index
    }

    fn close(&mut self, index: usize, end: usize) {
        let next = self.nodes.len();
        self.nodes[index].end = end - self.base;
        self.nodes[index].next = next;
    }

    fn leaf(&mut self, kind: Kind, span: Range<usize>) {
        if span.start < span.end {
            let index = self.open(kind, span.start);
            self.close(index, span.end);
        }
    }
}

/// A node borrowed from a document. Its byte span is relative to the document.
#[derive(Clone, Copy, Debug)]
pub struct Node<'a> {
    nodes: &'a [Syntax],
    base: usize,
    source: &'a str,
}

impl<'a> Node<'a> {
    pub fn kind(self) -> Kind {
        self.nodes[0].kind
    }

    pub fn span(self) -> Range<usize> {
        let node = &self.nodes[0];
        self.base + node.start..self.base + node.end
    }

    pub fn text(self) -> &'a str {
        &self.source[self.span()]
    }

    pub fn children(self) -> impl Iterator<Item = Self> + 'a {
        let mut next = 1;
        std::iter::from_fn(move || {
            let first = self.nodes.get(next)?;
            let child = Self {
                nodes: &self.nodes[next..first.next - self.origin()],
                ..self
            };
            next += child.nodes.len();
            Some(child)
        })
    }

    fn origin(self) -> usize {
        self.nodes[0].next - self.nodes.len()
    }

    pub fn descendants(self) -> impl Iterator<Item = Self> + 'a {
        let origin = self.origin();
        self.nodes
            .iter()
            .enumerate()
            .skip(1)
            .map(move |(index, node)| Self {
                nodes: &self.nodes[index..node.next - origin],
                ..self
            })
    }

    pub fn child(self, kind: Kind) -> Option<Self> {
        self.children().find(|node| node.kind() == kind)
    }
}

/// Owns the exact source and its syntax tree. The document is the root.
#[derive(Debug, Eq, PartialEq)]
pub struct Document {
    source: String,
    starts: Vec<usize>,
    blocks: Vec<Block>,
    lines: Lines,
}

/// Top-level block ranges to invalidate before and after an edit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockChanges {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidEdit;

impl std::fmt::Display for InvalidEdit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("edit range is not a valid UTF-8 byte range")
    }
}

impl std::error::Error for InvalidEdit {}

/// Resolves assets and fields for a folio or standalone document.
pub trait Resources {
    /// The bytes of an asset, such as a figure's image.
    fn asset(&self, path: &str) -> std::io::Result<Vec<u8>>;

    /// The paths of all the assets.
    fn assets(&self) -> Vec<String> {
        Vec::new()
    }

    /// Package-wide field values. Standalone text has none.
    fn fields(&self) -> Option<&Fields> {
        None
    }

    /// What a window of a slide shows of the sheets. None where nobody can know it.
    fn window(&self, _window: &Window) -> Option<Seen> {
        None
    }

    /// The records of a table of the folio. None where nobody can know them.
    fn records(&self, _from: &str) -> Option<Records> {
        None
    }

    /// What a document of the folio says of its pages itself.
    fn pages(&self, _file: Option<&str>) -> OwnPages {
        OwnPages::default()
    }

    /// Whether a document of the folio is a cover, and where its text stands.
    fn cover(&self, _file: Option<&str>) -> Option<Cover> {
        None
    }

    /// Whether the table of contents lists a part of the folio.
    fn is_listed(&self, _file: Option<&str>) -> bool {
        true
    }

    /// Whether a part of the folio is printed with the others.
    fn is_printed(&self, _file: Option<&str>) -> bool {
        true
    }
}

/// A document with the pages before the others: they have no header, footer or
/// number, and do not count. Its value is where the text stands on the page.
#[derive(Clone, Copy, Debug, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Cover {
    Top,
    Middle,
    Bottom,
}

pub fn parse(source: &str) -> Document {
    Document::parse_owned(source.to_owned(), Lines::Folio)
}

/// Project a foreign plain-text file as literal lines, without interpreting Folio syntax.
pub fn parse_plain_text(source: &str) -> Document {
    Document::parse_owned(source.to_owned(), Lines::Literal)
}

/// The text of a footnote with a line for each paragraph, as `Node::note_lines`
/// gives it.
pub fn parse_note(lines: &str) -> Document {
    Document::parse_owned(lines.to_owned(), Lines::Note)
}

impl Document {
    fn parse_owned(source: String, lines: Lines) -> Self {
        let mut starts = Vec::new();
        let mut blocks = Vec::new();
        let mut start = 0;
        if source.starts_with('\u{feff}') {
            let mut builder = Builder::new(0);
            start = '\u{feff}'.len_utf8();
            builder.leaf(Kind::Bom, 0..start);
            starts.push(0);
            blocks.push(builder.nodes);
        }
        let mut parser = BlockParser::new(&source, start, lines);
        while let Some((start, block)) = parser.next() {
            starts.push(start);
            blocks.push(block);
        }
        Self {
            source,
            starts,
            blocks,
            lines,
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn span(&self) -> Range<usize> {
        0..self.source.len()
    }

    pub fn blocks(&self) -> impl ExactSizeIterator<Item = Node<'_>> + DoubleEndedIterator + '_ {
        self.starts
            .iter()
            .zip(&self.blocks)
            .map(|(&base, nodes)| Node {
                nodes,
                base,
                source: &self.source,
            })
    }

    pub fn block(&self, index: usize) -> Option<Node<'_>> {
        Some(Node {
            nodes: self.blocks.get(index)?,
            base: self.starts[index],
            source: &self.source,
        })
    }

    pub fn block_at(&self, offset: usize) -> Option<Node<'_>> {
        let index = self.starts.partition_point(|&start| start <= offset);
        let block = self.block(index.checked_sub(1)?)?;
        block.span().contains(&offset).then_some(block)
    }

    pub fn nodes(&self) -> impl Iterator<Item = Node<'_>> {
        self.blocks()
            .flat_map(|block| std::iter::once(block).chain(block.descendants()))
    }

    /// Reparse from the preceding top-level block until an unedited top-level
    /// boundary is reached. The returned ranges include any re-read neighbors.
    /// Invalid byte ranges leave the document untouched.
    pub fn edit(
        &mut self,
        range: Range<usize>,
        replacement: &str,
    ) -> Result<BlockChanges, InvalidEdit> {
        let original = self.source.get(range.clone()).ok_or(InvalidEdit)?;
        let first = self.starts.partition_point(|&start| start <= range.start);
        if original == replacement {
            return Ok(BlockChanges {
                old: first..first,
                new: first..first,
            });
        }

        let old_count = self.blocks.len();
        let old_end = range.end;
        let new_end = range.start + replacement.len();
        let bom = self
            .blocks
            .first()
            .is_some_and(|block| block[0].kind == Kind::Bom);
        self.source.replace_range(range.clone(), replacement);
        // An edit up to the end of the byte order mark can add or remove it,
        // or follow a document that holds nothing else.
        if range.start <= if bom { '\u{feff}'.len_utf8() } else { 0 } {
            return Ok(self.reparse(old_count));
        }

        // What `[header]` holds can go on after an empty line.
        let first = first.saturating_sub(3).max(usize::from(bom));
        let start = self.starts[first];
        let mut parser = BlockParser::new(&self.source, start, self.lines);
        let mut starts = Vec::new();
        let mut blocks = Vec::new();
        let mut last = old_count;
        while parser.position() < self.source.len() {
            let next = parser.position();
            if next >= new_end
                && let Ok(boundary) = self.starts.binary_search(&(old_end + (next - new_end)))
            {
                last = boundary;
                break;
            }
            let (start, block) = parser.next().expect("parser is before the end of source");
            starts.push(start);
            blocks.push(block);
        }
        let old_blocks = self.starts[first..last]
            .iter()
            .zip(&self.blocks[first..last]);
        if old_blocks
            .chain(starts.iter().zip(&blocks))
            .any(|(&start, block)| {
                block
                    .iter()
                    .any(|node| node.kind == Kind::CodeFence && start + node.end > range.start)
            })
        {
            return Ok(self.reparse(old_count));
        }

        let new_last = first + blocks.len();
        if old_end != new_end {
            for start in &mut self.starts[last..] {
                *start = new_end + (*start - old_end);
            }
        }
        self.starts.splice(first..last, starts);
        self.blocks.splice(first..last, blocks);
        Ok(BlockChanges {
            old: first..last,
            new: first..new_last,
        })
    }

    fn reparse(&mut self, old_count: usize) -> BlockChanges {
        *self = Self::parse_owned(std::mem::take(&mut self.source), self.lines);
        BlockChanges {
            old: 0..old_count,
            new: 0..self.blocks.len(),
        }
    }

    /// Stable conformance dump. Offsets are half-open UTF-8 byte ranges.
    pub fn dump_tree(&self) -> String {
        let mut dump = format!("Document 0..{}\n", self.source.len());
        for block in self.blocks() {
            let mut ends = Vec::new();
            for node in std::iter::once(block).chain(block.descendants()) {
                let origin = node.origin();
                while ends.last().is_some_and(|&end| origin >= end) {
                    ends.pop();
                }
                let span = node.span();
                for _ in 0..=ends.len() {
                    dump.push_str("  ");
                }
                write!(dump, "{:?} {}..{}", node.kind(), span.start, span.end).unwrap();
                if node.nodes.len() == 1 {
                    write!(dump, " {:?}", node.text()).unwrap();
                } else {
                    ends.push(node.nodes[0].next);
                }
                dump.push('\n');
            }
        }
        dump
    }
}
