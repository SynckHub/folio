mod drawing;
mod numbering;
mod pages;
mod stand;
mod styles;
mod table;

use crate::comments::{EXTENDED_REL, ExportComments};
use crate::package::{self, CORE_REL, DC, Escaped, OFFICE_REL, PACKAGE_REL, WORD};
use crate::{
    DocxError, Export, LossKind, LossLocation, Losses, PackageError, Resources, external_link,
    redline, running, twips,
};
use folio_format::{
    AllExpanded, BlockAlignment, BoxLook, ContentsEntry, ContentsPart, Document, Evaluation,
    Fields, FormulaResult, HouseStyle, Kind, Language, LineCount, Node, NotePlace, Script,
    TextColor, TextStyle, compare::split_words, document_clause_numbers,
};
use folio_package::{Author, AuthorSpan, CommentAnchor, CommentThread};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{self, Cursor};
use std::ops::Range;
use std::sync::LazyLock;
use unicode_bidi::{BidiInfo, Level};

pub(crate) use drawing::NAMESPACES;
use numbering::Lists;
use pages::{Edge, Section, Standing, Start};
pub(crate) use pages::{SECTION_LINE, SECTION_SPACING};
pub(crate) use stand::{HANGING, INDENT, QUOTE};
use stand::{Properties, Stand, for_every_script};
pub(crate) use styles::TEXT;
pub(crate) use table::HEADER_TINT;

pub(crate) const TABLE_HEADER_CELL: &str = "FolioTableHeaderCell";
/// A clause whose text is a title, which Word lists in a table of contents.
pub(crate) const CLAUSE_TITLE: &str = "FolioClauseTitle";
/// A clause number that Folio counted, so that it counts again on the way back.
/// The numbers of clauses that are text in Word: those that Folio counts, and those that
/// someone typed.
pub(crate) const AUTOMATIC_NUMBER: &str = "FolioNumber";
pub(crate) const TYPED_NUMBER: &str = "FolioTypedNumber";
/// The style of the table that a box is.
pub(crate) const BOX: &str = "FolioBox";
/// The half of a line that is outside a box, above it or below it.
pub(crate) const BOX_EDGE: &str = "FolioBoxEdge";
pub(crate) const CODE_CONTINUATION: &str = "FolioCodeContinuation";
const CONTENTS_RANGE: &str = "folio_contents";
const CT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";
/// How far from its number an item of Folio can stand in Word, in twips.
const LONGEST: i64 = 600;
/// The first relationship that is not of a part every file has.
pub(crate) const FIRST_DYNAMIC_REL: usize = 6;
pub(crate) const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

pub fn export(document: &Document, resources: &dyn Resources) -> Result<Export, DocxError> {
    export_documents(&[(None, document)], resources)
}

/// Export the supplied documents in order, starting each on a new page. Those that
/// [`Resources::is_printed`] leaves out count for the numbers of the others and nothing else.
pub fn export_documents(
    documents: &[(Option<&str>, &Document)],
    resources: &dyn Resources,
) -> Result<Export, DocxError> {
    export_with_comments(documents, resources, &[])
}

/// Each comments slice corresponds to the source document at the same index.
pub fn export_with_comments(
    documents: &[(Option<&str>, &Document)],
    resources: &dyn Resources,
    comments: &[Vec<CommentThread>],
) -> Result<Export, DocxError> {
    let made = made(documents, resources);
    if made.is_same() {
        return write(documents, resources, comments, None);
    }
    let comments = moved(documents, &made, comments);
    write(&whole(documents, &made), resources, &comments, None)
}

/// The documents with a copy of the text that repeats for each record.
fn made(documents: &[(Option<&str>, &Document)], resources: &dyn Resources) -> AllExpanded {
    let documents = documents.iter().map(|(_, document)| *document);
    AllExpanded::of(documents, &|from| resources.records(from))
}

fn whole<'a>(
    documents: &[(Option<&'a str>, &'a Document)],
    made: &'a AllExpanded,
) -> Vec<(Option<&'a str>, &'a Document)> {
    let documents = documents.iter().enumerate();
    documents
        .map(|(index, (file, document))| (*file, made.document(index, document)))
        .collect()
}

/// The comments on the same words, in the first copy of those that repeat.
fn moved(
    documents: &[(Option<&str>, &Document)],
    made: &AllExpanded,
    comments: &[Vec<CommentThread>],
) -> Vec<Vec<CommentThread>> {
    let threads = comments.iter().zip(documents).enumerate();
    let threads = threads.map(|(index, (threads, (_, written)))| {
        let mut threads = threads.clone();
        if let Some(made) = made.get(index) {
            for thread in &mut threads {
                let range = thread.anchor.resolve(written.source());
                let range = range.map(|range| made.new_range(range));
                let range = range.filter(|range| !range.is_empty());
                let text = made.document.source();
                if let Some(anchor) = range.and_then(|range| CommentAnchor::at(text, range)) {
                    thread.anchor = anchor;
                }
            }
        }
        threads
    });
    threads.collect()
}

/// Who changed what, in every copy of it.
fn spread(spans: &[Vec<AuthorSpan>], made: &AllExpanded) -> Vec<Vec<AuthorSpan>> {
    let spans = spans.iter().enumerate();
    let spans = spans.map(|(index, spans)| {
        let Some(made) = made.get(index) else {
            return spans.clone();
        };
        let spans = spans.iter().flat_map(|span| {
            let ranges = made.new_ranges(span.range.clone()).into_iter();
            ranges.map(|range| AuthorSpan {
                range,
                author: span.author.clone(),
            })
        });
        let mut spans: Vec<_> = spans.collect();
        spans.sort_by_key(|span| span.range.start);
        spans
    });
    spans.collect()
}

/// The earlier version that a redline starts from.
pub struct Original<'a> {
    pub documents: &'a [(Option<&'a str>, &'a Document)],
    pub resources: &'a dyn Resources,
    /// What somebody added to each of the current documents, and what somebody took out of
    /// each of the earlier ones.
    pub added: &'a [Vec<AuthorSpan>],
    pub removed: &'a [Vec<AuthorSpan>],
    /// Shown by Word as the author of every other change.
    pub author: &'a str,
    /// When the changes were made, as an RFC 3339 date and time.
    pub date: &'a str,
}

/// Export with every difference from `original` as a Word tracked change.
/// Accepting them all gives the same document as [`export_with_comments`];
/// rejecting them all gives the original.
pub fn export_redline(
    documents: &[(Option<&str>, &Document)],
    resources: &dyn Resources,
    comments: &[Vec<CommentThread>],
    original: &Original<'_>,
) -> Result<Export, DocxError> {
    let now = made(documents, resources);
    // Both have the records that the sheets have now, as they have its fields.
    let was = made(original.documents, original.resources);
    if now.is_same() && was.is_same() {
        return write(documents, resources, comments, Some(original));
    }
    let comments = moved(documents, &now, comments);
    let original = Original {
        documents: &whole(original.documents, &was),
        added: &spread(original.added, &now),
        removed: &spread(original.removed, &was),
        ..*original
    };
    write(
        &whole(documents, &now),
        resources,
        &comments,
        Some(&original),
    )
}

fn write(
    documents: &[(Option<&str>, &Document)],
    resources: &dyn Resources,
    comments: &[Vec<CommentThread>],
    original: Option<&Original<'_>>,
) -> Result<Export, DocxError> {
    if documents.is_empty() {
        return Err(DocxError::Package(PackageError::NoDocuments));
    }
    let mut left_out: HashSet<_> = documents
        .iter()
        .filter(|(file, _)| !resources.is_printed(*file))
        .map(|(file, _)| *file)
        .collect();
    if documents.iter().all(|(file, _)| left_out.contains(file)) {
        return Err(DocxError::Package(PackageError::NoDocuments));
    }
    // What is left out now is no change, and what is gone was there if it was printed then.
    if let Some(original) = original {
        let is_gone = |file| !documents.iter().any(|(now, _)| *now == file);
        let gone = original.documents.iter().map(|(file, _)| *file);
        let gone = gone.filter(|file| is_gone(*file) && !original.resources.is_printed(*file));
        left_out.extend(gone);
    }
    let none = Fields::default();
    let fields = resources.fields().unwrap_or(&none);
    let mut parts = Parts::new(documents, fields);
    parts.number_contents(fields, resources, &left_out);
    let parts = parts;
    let old_parts = original.map_or_else(
        || Parts::new(&[], &none),
        |original| {
            let fields = original.resources.fields().unwrap_or(&none);
            Parts::new(original.documents, fields)
        },
    );
    let mut losses = Losses::default();
    for (known, kind) in [
        (fields.paper().is_some(), LossKind::UnsupportedPaper),
        (fields.margins().is_some(), LossKind::UnsupportedMargins),
    ] {
        if !known {
            losses.add(&LossLocation::PageSetup, kind);
        }
    }
    let house = fields.house_style();
    let mut writer = Writer {
        parts: &parts,
        left_out: &left_out,
        resources,
        fields,
        usual: &house,
        is_right_to_left: false,
        house,
        ink: None,
        alignment: None,
        holding: None,
        boxed: None,
        width: 0.,
        evaluation: Evaluation::new(fields),
        contents_width: 0,
        section: Section::default(),
        standing: Default::default(),
        kept: None,
        has_edge: Default::default(),
        // Word asks for all of a file whether the even pages have their own, so those before the
        // first such one need theirs too.
        has_even: documents.iter().any(|(file, document)| {
            if left_out.contains(file) {
                return false;
            }
            let mut own = document.blocks();
            own.any(|node| {
                matches!(node.kind(), Kind::Header | Kind::Footer)
                    && node.running_pages() == folio_format::RunningPages::Even
            })
        }),
        edges: Vec::new(),
        in_edges: false,
        waiting: String::new(),
        body: String::new(),
        notes: Vec::new(),
        end_notes: HashSet::new(),
        has_both_notes: false,
        comments: ExportComments::default(),
        links: Vec::new(),
        images: Vec::new(),
        image_paths: HashMap::new(),
        bullets: false,
        // The numbers of a redline are text, as Word would count those of both versions.
        lists: match original {
            Some(_) => Lists::default(),
            None => Lists::new(documents, fields, &left_out),
        },
        keep_next: false,
        is_original: false,
        tracked: original.is_some(),
        changes: original.map_or(&[], |original| original.added),
        spans: &[],
        authors: Vec::new(),
        by: None,
        drawing_id: 0,
        losses,
        location: LossLocation::Document,
        numbered: 0,
        covers: false,
        contents_range: None,
    };
    writer.documents(comments)?;
    let last = (writer.section, writer.standing);
    let contents_range = writer.contents_range;
    if let Some(original) = original {
        writer.redline(&old_parts, original)?;
    }
    if let Some(id) = contents_range {
        write!(writer.body, r#"<w:bookmarkEnd w:id="{id}"/>"#).unwrap();
    }
    (writer.section, writer.standing) = last;
    // Word has a line after a last table, which would be as high as one of the text.
    if writer.body.ends_with("</w:tbl>") {
        writer
            .waiting
            .push_str(r#"<w:r><w:rPr><w:sz w:val="2"/></w:rPr></w:r>"#);
        writer.flush_waiting();
    }
    writer.write_section();
    writer.line_number_losses();
    let title = fields.value("title");
    if title.is_some_and(|title| title.chars().any(|ch| !package::xml_char(ch))) {
        writer
            .losses
            .add(&LossLocation::Document, LossKind::TitleCharactersReplaced);
    }
    writer.finish(title)
}

struct PartIndex<'a> {
    labels: HashMap<&'a str, usize>,
}

struct Parts<'a> {
    documents: &'a [(Option<&'a str>, &'a Document)],
    numbers: HashMap<(usize, usize), String>,
    items: Vec<PartIndex<'a>>,
    // The exported document has one bookmark namespace.
    bookmarks: HashMap<(usize, usize), Bookmark>,
    labels: HashMap<&'a str, (usize, usize)>,
    /// The outline level of every heading and clause title.
    titles: HashMap<(usize, usize), usize>,
    /// The table of contents, with the page Folio prints each entry on.
    contents: Option<Contents>,
    /// The lines that start and end the boxes. Only a start has a look.
    boxes: HashMap<(usize, usize), Option<BoxLook>>,
}

struct Contents {
    entries: Vec<(ContentsEntry, Option<usize>)>,
    levels: u8,
    /// Word would list again what the folio leaves out, so the titles stay as they are.
    is_fixed: bool,
}

struct Bookmark {
    id: usize,
    name: String,
    renamed: bool,
}

impl<'a> Parts<'a> {
    fn new(documents: &'a [(Option<&'a str>, &'a Document)], fields: &Fields) -> Self {
        let numbering = &fields.numbering_style();
        let mut parts = Self {
            documents,
            numbers: document_clause_numbers(
                documents.iter().map(|(_, document)| *document),
                numbering,
            )
            .map(|(index, number)| {
                (
                    (index, number.clause.node.span().start),
                    number.display.into_owned(),
                )
            })
            .collect(),
            items: Vec::new(),
            bookmarks: HashMap::new(),
            labels: HashMap::new(),
            titles: folio_format::titles(documents.iter().map(|(_, document)| *document), fields)
                .into_iter()
                .map(|title| ((title.part, title.start), title.level))
                .collect(),
            contents: None,
            boxes: HashMap::new(),
        };
        let mut names = HashSet::new();
        for (index, (_, document)) in documents.iter().enumerate() {
            for one in document.boxes() {
                let ends = [(one.start, Some(one.look())), (one.end, None)];
                let ends = ends.map(|(node, look)| ((index, node.span().start), look));
                parts.boxes.extend(ends);
            }
            let mut item = PartIndex {
                labels: HashMap::new(),
            };
            for (label, node) in document.labels() {
                let key = (index, node.span().start);
                let id = parts.bookmarks.len() + 1;
                // Import maps the underscores back to hyphens.
                let mut name = label.replace('-', "_");
                if name.starts_with(|ch: char| ch.is_ascii_digit()) {
                    // Word allows a leading underscore for hidden bookmarks.
                    name.insert(0, '_');
                }
                let renamed = name.len() > 40
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !names.insert(name.clone());
                if renamed {
                    let mut suffix = id;
                    loop {
                        name = format!("folio_bookmark_{suffix}");
                        if names.insert(name.clone()) {
                            break;
                        }
                        suffix += 1;
                    }
                }
                parts.bookmarks.insert(key, Bookmark { id, name, renamed });
                parts.labels.entry(label).or_insert(key);
                item.labels.entry(label).or_insert(key.1);
            }
            parts.items.push(item);
        }
        parts
    }

    /// Find the folio's table of contents and what its entries link to.
    fn number_contents(
        &mut self,
        fields: &Fields,
        resources: &dyn Resources,
        left_out: &HashSet<Option<&str>>,
    ) {
        let parts = self.documents.iter();
        let is_there = |file: &Option<&str>| !left_out.contains(file);
        let is_listed = |file: &Option<&str>| is_there(file) && resources.is_listed(*file);
        let parts: Vec<_> = parts
            .map(|(file, document)| match is_listed(file) {
                true => ContentsPart::Document(document),
                false => ContentsPart::Unlisted(Some(document)),
            })
            .collect();
        let Some(entries) = folio_format::contents(&parts, fields) else {
            return;
        };
        let mut lines = self.documents.iter().enumerate();
        let line =
            lines.find_map(|(index, (_, document))| Some((index, document.contents_line()?)));
        let (home, (_, look)) = line.expect("it has entries");
        // Word replaces these page numbers with its own when it opens the file.
        let layout = folio_print::layout_documents(self.documents, resources).ok();
        let pages = layout.as_ref().map_or(&[][..], |layout| layout.contents());
        for entry in &entries {
            let id = self.bookmarks.len() + 1;
            self.bookmarks
                .entry((entry.part, entry.start))
                .or_insert_with(|| Bookmark {
                    id,
                    name: format!("_Toc{id:08}"),
                    renamed: false,
                });
        }
        let entries = entries.into_iter().map(|entry| {
            let mut pages = pages.iter();
            let same = |(own, _): &&(ContentsEntry, usize)| {
                (own.part, own.start) == (entry.part, entry.start)
            };
            let page = pages.find(same).map(|(_, page)| *page);
            (entry, page)
        });
        self.contents = Some(Contents {
            entries: entries.collect(),
            levels: look.levels,
            is_fixed: self.documents[home..]
                .iter()
                .any(|(file, _)| is_there(file) && !is_listed(file)),
        });
    }

    fn blocks(&self, part: usize) -> Vec<(Node<'a>, usize, bool)> {
        flat(self.documents[part].1.blocks().collect())
    }
}

/// These blocks and what is in their items, in order, with how deep they are and whether they
/// are lines of a quote.
fn flat(blocks: Vec<Node<'_>>) -> Vec<(Node<'_>, usize, bool)> {
    let mut stack: Vec<_> = blocks.into_iter().map(|node| (node, 0, false)).collect();
    stack.reverse();
    let mut blocks = Vec::new();
    while let Some((node, depth, quoted)) = stack.pop() {
        if node.kind() == Kind::Quote {
            let start = stack.len();
            stack.extend(node.children().map(|line| (line, depth, true)));
            stack[start..].reverse();
        } else if node.kind() == Kind::Blank || block_kind(node.kind()) {
            blocks.push((node, depth, quoted));
            if matches!(node.kind(), Kind::Bullet | Kind::Clause) {
                let start = stack.len();
                stack.extend(
                    node.children()
                        .filter(|child| block_kind(child.kind()))
                        .map(|child| (child, depth + 1, false)),
                );
                stack[start..].reverse();
            }
        }
    }
    blocks
}

/// Whether an item has another one below it, or a line of its own.
fn is_before_item(depth: usize, next: Option<&(Node<'_>, usize, bool)>) -> bool {
    next.is_some_and(|&(node, below, _)| {
        matches!(node.kind(), Kind::Bullet | Kind::Clause)
            || below > depth && node.kind() != Kind::Blank
    })
}

/// What the lines of a header or of a text in a box have where they say nothing.
#[derive(Clone, Copy)]
struct Holding {
    house: HouseStyle,
    ink: Option<TextColor>,
    alignment: Option<BlockAlignment>,
    is_box: bool,
}

/// What is there again after a box.
#[derive(Clone, Copy)]
struct OpenBox {
    depth: usize,
    width: f32,
    /// Where its lines start.
    start: usize,
}

struct Writer<'a> {
    parts: &'a Parts<'a>,
    /// The documents that are not printed.
    left_out: &'a HashSet<Option<&'a str>>,
    resources: &'a dyn Resources,
    fields: &'a Fields,
    /// What the styles of the file say.
    usual: &'a HouseStyle,
    /// Whether the line that is being written is read from right to left.
    is_right_to_left: bool,
    /// How the lines look that are being written, if they say nothing.
    house: HouseStyle,
    ink: Option<TextColor>,
    alignment: Option<BlockAlignment>,
    /// The header, footer or box whose lines are being written.
    holding: Option<Holding>,
    /// The room for the text across the page, in points.
    width: f32,
    /// The box that the lines are in.
    boxed: Option<OpenBox>,
    evaluation: Evaluation<'a>,
    section: Section,
    /// The headers and the footers that stand there now.
    standing: [Standing; 2],
    /// What stood there before a cover.
    kept: Option<[Standing; 2]>,
    /// Whether a section has had one: for all pages, for even ones and for the first.
    has_edge: [[bool; 3]; 2],
    has_even: bool,
    edges: Vec<Edge>,
    in_edges: bool,
    /// What stands apart, until the line that it stands by.
    waiting: String,
    body: String,
    notes: Vec<String>,
    /// Which of them stand at the end of their document.
    end_notes: HashSet<usize>,
    /// Whether some do and others do not.
    has_both_notes: bool,
    comments: ExportComments<'a>,
    links: Vec<(bool, &'static str, String)>,
    images: Vec<Image>,
    image_paths: HashMap<String, usize>,
    bullets: bool,
    lists: Lists,
    keep_next: bool,
    /// Whether this is the earlier version of a redline.
    is_original: bool,
    tracked: bool,
    /// What somebody changed in each document, and in the one that is written now.
    changes: &'a [Vec<AuthorSpan>],
    spans: &'a [AuthorSpan],
    /// Those who changed something, by whose place here a run or a paragraph names them until
    /// the two versions are merged.
    authors: Vec<&'a Author>,
    /// Who made what is written now, if that is not a word of the source.
    by: Option<usize>,
    drawing_id: usize,
    losses: Losses,
    location: LossLocation,
    /// How many sections have pages with a number, and whether there are covers.
    numbered: usize,
    covers: bool,
    /// The open bookmark around what the table of contents lists.
    contents_range: Option<usize>,
    /// The room for its lines, in twips.
    contents_width: u64,
}

struct Image {
    extension: String,
    content_type: &'static str,
    bytes: Vec<u8>,
    relationship: usize,
    dimensions: Option<(u32, u32)>,
}

impl<'a> Writer<'a> {
    fn documents(&mut self, comments: &'a [Vec<CommentThread>]) -> Result<(), DocxError> {
        let parts = self.parts;
        let mut index = 0;
        let left_out = self.left_out;
        let places = parts.documents.iter();
        let places = places.filter(|(file, _)| !left_out.contains(file));
        let places: Vec<_> = places
            .map(|(file, _)| self.resources.pages(*file).notes)
            .collect();
        self.has_both_notes = places.iter().any(|place| *place != places[0]);
        let written = parts.documents.iter().enumerate();
        let written = written.filter(|(_, (file, _))| !left_out.contains(file));
        for (at, ((part, (file, document)), notes)) in written.zip(places).enumerate() {
            let is_first = at == 0;
            let cover = self.resources.cover(*file);
            let is_edge = |block: &(Node<'a>, usize, bool)| {
                block.1 == 0 && matches!(block.0.kind(), Kind::Header | Kind::Footer)
            };
            let (edges, blocks): (Vec<_>, Vec<_>) =
                parts.blocks(part).into_iter().partition(is_edge);
            if !is_first {
                self.end_section();
            }
            let is_apart = !is_first && (self.section.cover.is_some() || cover.is_some());
            self.section = Section {
                setup: self.fields.page_setup(self.resources.pages(*file)),
                cover,
                notes,
                first_note: self.notes.len() + 1,
                start: match is_apart && self.fields.two_sided() {
                    true => Start::Sheet,
                    false => Start::Page,
                },
                restarts: cover.is_none() && self.numbered == 0 && !is_first,
            };
            self.numbered += usize::from(cover.is_none());
            self.covers |= cover.is_some();
            self.stand(part, &edges, cover.is_some())?;
            self.width = self.section.page().column_width();
            self.keep_next = false;
            let start = self.body.len();
            self.spans = self.changes.get(part).map_or(&[], Vec::as_slice);
            if let Some(threads) = comments.get(part) {
                let notes: Vec<_> = document.footnotes().map(note_text).collect();
                self.comments.begin(document.source(), threads, &notes);
            }
            for (at, &(block, depth, quoted)) in blocks.iter().enumerate() {
                index += 1;
                self.location = LossLocation::Block(index);
                let is_before_item = is_before_item(depth, blocks.get(at + 1));
                self.block(part, block, depth, quoted, is_before_item)?;
            }
            self.flush_waiting();
            self.comments.finish_part(&mut self.body, start);
        }
        Ok(())
    }

    /// The lines that a header, a footer or a box holds.
    fn held(
        &mut self,
        part: usize,
        node: Node<'a>,
        width: f32,
        holding: Option<Holding>,
    ) -> Result<String, DocxError> {
        let holding = holding.unwrap_or(Holding {
            house: self.house,
            ink: self.ink,
            alignment: self.alignment,
            is_box: self.holding.is_some_and(|holding| holding.is_box),
        });
        let body = std::mem::take(&mut self.body);
        // Word has no comments there: they are at the line that comes next.
        let comments = self.comments.set_aside();
        // A redline does not look into them.
        let (spans, by) = (std::mem::take(&mut self.spans), self.by.take());
        let saved = (
            self.house,
            self.ink,
            self.alignment,
            self.holding,
            self.width,
            self.keep_next,
            self.boxed.take(),
        );
        let waiting = match self.in_edges && self.holding.is_none() {
            // The first line of a header has the watermark.
            true => String::new(),
            false => std::mem::take(&mut self.waiting),
        };
        (self.house, self.ink, self.alignment) = (holding.house, holding.ink, holding.alignment);
        self.holding = Some(holding);
        self.width = width;
        self.keep_next = false;
        let blocks = flat(node.children().collect());
        let mut result = Ok(());
        for (at, &(block, depth, quoted)) in blocks.iter().enumerate() {
            let is_before_item = is_before_item(depth, blocks.get(at + 1));
            result = self.block(part, block, depth, quoted, is_before_item);
            if result.is_err() {
                break;
            }
        }
        self.flush_waiting();
        self.waiting = waiting;
        (
            self.house,
            self.ink,
            self.alignment,
            self.holding,
            self.width,
            self.keep_next,
            self.boxed,
        ) = saved;
        self.comments.put_back(comments);
        (self.spans, self.by) = (spans, by);
        let mut held = std::mem::replace(&mut self.body, body);
        result?;
        // There is always a line, and one after a table.
        if !held.ends_with("</w:p>") {
            held.push_str("<w:p/>");
        }
        Ok(held)
    }

    /// A line of next to no height for what stands apart where no line of text comes next.
    fn flush_waiting(&mut self) {
        if !self.waiting.is_empty() {
            let waiting = std::mem::take(&mut self.waiting);
            write!(
                self.body,
                "<w:p><w:pPr>{SECTION_SPACING}</w:pPr>{waiting}</w:p>"
            )
            .unwrap();
        }
    }

    /// Keeps the space between paragraphs out of what is not one.
    fn no_space(&self) -> &'static str {
        if self.usual.paragraph_spacing == 0. {
            ""
        } else {
            r#"<w:spacing w:after="0"/>"#
        }
    }

    /// Write the original after the current version, then merge the two.
    fn redline(
        &mut self,
        parts: &'a Parts<'a>,
        original: &'a Original<'a>,
    ) -> Result<(), DocxError> {
        static NO_FIELDS: LazyLock<Fields> = LazyLock::new(Fields::default);
        let current = std::mem::take(&mut self.body);
        let first_old_note = self.notes.len() + 1;
        let comments = std::mem::take(&mut self.comments);
        let losses = std::mem::take(&mut self.losses);
        let house = self.house;
        let (fields, evaluation) = (
            self.fields,
            std::mem::replace(&mut self.evaluation, {
                let fields = original.resources.fields().unwrap_or(&NO_FIELDS);
                Evaluation::new(fields)
            }),
        );
        self.parts = parts;
        self.resources = original.resources;
        self.fields = original.resources.fields().unwrap_or(&NO_FIELDS);
        // The same path may hold another picture in the original.
        self.image_paths.clear();
        // The styles are those of the current version.
        self.house = self.fields.house_style();
        self.is_original = true;
        self.changes = original.removed;
        self.standing = Default::default();
        self.kept = None;
        self.has_edge = Default::default();
        let counts = (self.numbered, self.covers);
        self.numbered = 0;
        self.documents(&[])?;
        self.is_original = false;
        (self.numbered, self.covers) = counts;
        let old = std::mem::take(&mut self.body);
        (self.fields, self.evaluation, self.house) = (fields, evaluation, house);
        self.comments = comments;
        self.losses = losses;
        self.body = redline::merge(
            &old,
            &current,
            &mut self.notes,
            first_old_note,
            &self.links,
            original,
            &self.authors,
        );
        Ok(())
    }

    /// Who changed something in this place, last if several did.
    fn author_of(&mut self, range: &Range<usize>) -> Option<usize> {
        let count = self
            .spans
            .partition_point(|span| span.range.start < range.end);
        let last = self.spans[..count].last()?;
        if last.range.end <= range.start {
            return None;
        }
        let author = &last.author;
        let known = self.authors.iter().position(|one| *one == author);
        Some(known.unwrap_or_else(|| {
            self.authors.push(author);
            self.authors.len() - 1
        }))
    }

    /// Who changed what a node does to the words in it, or a node without words.
    fn author_of_node(&mut self, node: Node<'_>) -> Option<usize> {
        match node.kind() {
            Kind::Text | Kind::CodeText => None,
            Kind::Field | Kind::Formula | Kind::RecordValue | Kind::Picture | Kind::LineBreak => {
                self.author_of(&node.span())
            }
            _ => {
                let mut children = node.children();
                children.find_map(|child| {
                    let is_format = matches!(child.kind(), Kind::Markup | Kind::Attributes);
                    is_format.then(|| self.author_of(&child.span()))?
                })
            }
        }
    }

    /// The opening tag of a paragraph, or of a run without a range.
    fn open(&mut self, name: &str, range: Option<&Range<usize>>) -> String {
        let by = range.map_or(self.by, |range| self.author_of(range));
        Self::open_by(name, by)
    }

    fn open_by(name: &str, by: Option<usize>) -> String {
        by.map_or(format!("<w:{name}>"), |by| {
            format!(r#"<w:{name} w:by="{by}">"#)
        })
    }

    fn warn(&mut self, kind: LossKind) {
        self.losses.add(&self.location, kind);
    }

    fn block(
        &mut self,
        part: usize,
        node: Node<'a>,
        depth: usize,
        quoted: bool,
        is_before_item: bool,
    ) -> Result<(), DocxError> {
        if let Some(look) = self.parts.boxes.get(&(part, node.span().start)) {
            self.keep_next = false;
            self.comments.place(&mut self.waiting, node.span().start);
            match look {
                Some(look) => self.open_box(look, depth),
                None => self.close_box(),
            }
            return Ok(());
        }
        // The items in a box are as far in as the box lets them.
        let depth = depth - self.boxed.map_or(0, |boxed| boxed.depth);
        let keep_blank = self.keep_next && node.kind() == Kind::Blank;
        self.keep_next = keep_blank || matches!(node.kind(), Kind::Heading(_)) || node.leads();
        match node.kind() {
            Kind::Blank => self.blank(node, keep_blank),
            // A page of its own means nothing in a header or a box.
            Kind::PageBreak | Kind::Contents | Kind::Header | Kind::Footer
                if self.holding.is_some() => {}
            Kind::PageBreak => {
                let mut content = std::mem::take(&mut self.waiting);
                self.comments.place(&mut content, node.span().start);
                let by = self.author_of(&node.span());
                let open = Self::open_by("r", by);
                write!(content, r#"{open}<w:br w:type="page"/></w:r>"#).unwrap();
                self.comments.place(&mut content, block_end(node));
                write!(
                    self.body,
                    "<w:p><w:pPr>{}</w:pPr>{content}</w:p>",
                    self.no_space()
                )
                .unwrap();
            }
            Kind::HorizontalLine => self.rule(node, depth),
            Kind::Contents => self.contents(node),
            // A repeat whose records nobody knows, or something without an end, stands as it is written.
            Kind::Repeat | Kind::Box | Kind::BlockEnd => self.as_written(node),
            Kind::Table => self.table(part, node, depth)?,
            Kind::Figure => self.figure(part, node, depth)?,
            Kind::TextBox => self.text_box(part, node)?,
            Kind::CodeFence => self.code_fence(node, depth),
            Kind::Heading(_) | Kind::Paragraph | Kind::Bullet | Kind::Clause => {
                self.paragraph(part, node, depth, quoted, is_before_item)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn as_written(&mut self, node: Node<'_>) {
        let open = self.open("p", Some(&node.span()));
        let mut content = std::mem::take(&mut self.waiting);
        self.comments.place(&mut content, node.span().start);
        let style = TextStyle {
            highlight: true,
            ..TextStyle::default()
        };
        self.text(&mut content, node.text().trim(), style);
        self.comments.place(&mut content, block_end(node));
        write!(self.body, "{open}{content}</w:p>").unwrap();
    }

    fn blank(&mut self, node: Node<'_>, is_kept: bool) {
        let keep = if is_kept { "<w:keepNext/>" } else { "" };
        let mut props = keep.to_owned();
        // An empty line is as high as the text around it.
        let (own, usual) = (Stand::plain(&self.house), Stand::plain(self.usual));
        props.push_str(&own.properties(&usual, ""));
        if self.house.size != self.usual.size {
            let size = (self.house.size * 2.).round();
            write!(props, r#"<w:rPr><w:sz w:val="{size}"/></w:rPr>"#).unwrap();
        }
        if !props.is_empty() {
            props = format!("<w:pPr>{props}</w:pPr>");
        }
        let mut end = node.span().start;
        for line in node.text().split_inclusive('\n') {
            let open = self.open("p", Some(&(end..end + line.len())));
            end += line.trim_end_matches(['\r', '\n']).len();
            let mut content = std::mem::take(&mut self.waiting);
            self.comments.place(&mut content, end);
            if props.is_empty() && content.is_empty() && open == "<w:p>" {
                self.body.push_str("<w:p/>");
            } else {
                write!(self.body, "{open}{props}{content}</w:p>").unwrap();
            }
            end += line.len() - line.trim_end_matches(['\r', '\n']).len();
        }
    }

    fn paragraph(
        &mut self,
        part: usize,
        node: Node<'a>,
        depth: usize,
        quoted: bool,
        is_before_item: bool,
    ) -> Result<(), DocxError> {
        let id = (part, node.span().start);
        let kind = node.kind();
        let title = (kind == Kind::Clause && !quoted && self.holding.is_none())
            .then(|| self.parts.titles.get(&id))
            .flatten();
        // The kind of line that the style is for.
        let of_style = match quoted {
            true => Kind::Quote,
            false if title.is_some() => Kind::Blank,
            false => kind,
        };
        let style = match kind {
            _ if title.is_some() => CLAUSE_TITLE.into(),
            _ if quoted => "Quote".into(),
            _ => styles::of(self.usual, kind, depth),
        };
        let usual = styles::stand(self.usual, of_style, depth);
        let mut stand = match quoted {
            true => Stand {
                left: depth as i64 * INDENT,
                ..Stand::plain(&self.house)
            },
            false => Stand::of_line(&self.house, node, depth, is_before_item),
        };
        if !quoted && !node.has_alignment() {
            stand.alignment = stand.alignment.or(self.alignment);
        }
        self.is_right_to_left = folio_format::is_right_to_left(node.text());
        stand.is_right_to_left = self.is_right_to_left;
        stand.is_left = node.has_alignment() && stand.alignment.is_none();
        let number = self
            .parts
            .numbers
            .get(&id)
            .filter(|_| self.holding.is_none() || !quoted);
        let bullet = kind == Kind::Bullet;
        let mut props = format!("<w:pPr><w:pStyle w:val=\"{style}\"/>");
        if node.leads() && !matches!(kind, Kind::Heading(_)) {
            props.push_str("<w:keepNext/>");
        }
        let mut usual = usual;
        if bullet {
            self.bullets = true;
            let level = depth.min(8);
            write!(
                props,
                "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"1\"/></w:numPr>",
            )
            .unwrap();
            // The list says where its levels stand.
            (usual.left, usual.first) = (level as i64 * INDENT + HANGING, -HANGING);
        }
        let listed = self.lists.of(id);
        if let Some((list, level)) = listed {
            write!(
                props,
                "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{list}\"/></w:numPr>",
            )
            .unwrap();
        }
        let own_look = match quoted {
            true => stand::text(&self.house, Kind::Quote, 0, None),
            false => stand::text(&self.house, kind, depth, self.ink).with(node.look()),
        };
        let own = TextStyle {
            look: own_look.beyond(stand::text(self.usual, of_style, depth, None)),
            ..TextStyle::default()
        };
        let tabs = match number {
            Some(number) => {
                let size = own_look.size.map_or(self.house.size, |size| size.points());
                let font = own_look.font.unwrap_or(self.house.font);
                let is_bold = own_look.bold == Some(true);
                let wide = folio_print::text_width(&format!("{number} "), font, size, is_bold);
                // The words stand under one another unless the number needs more room.
                let start = stand.left + stand.first;
                let end = start + stand::signed(wide);
                let place = if stand.first < 0 {
                    stand.left.max(end)
                } else {
                    end
                };
                // Where nothing is said of where it stands, there is room for a longer number.
                let look = self.house.line_look(node, depth);
                if look.indent.is_none() && look.first_line.is_none() && place > stand.left {
                    stand.left = place.min(start + LONGEST);
                    stand.first = start - stand.left;
                }
                stand::tabs(stand.left, &node.tabs(), &[place])
            }
            None => stand::tabs(stand.left, &node.tabs(), &[]),
        };
        if let Some((_, level)) = listed {
            let place = self.lists.places[level].get_or_insert((stand.left, stand.first));
            (usual.left, usual.first) = *place;
        }
        props.push_str(&stand.properties(&usual, &tabs));
        if let Some(level) = title {
            write!(props, "<w:outlineLvl w:val=\"{level}\"/>").unwrap();
        }
        if listed.is_some() {
            // The number looks as the mark at the end of the line does.
            run_properties(&mut props, own, None, self.is_right_to_left);
        }
        props.push_str("</w:pPr>");
        let mut contents = std::mem::take(&mut self.waiting);
        let bookmark = self.bookmark_start(&mut contents, id);
        if let Some(number) = number.filter(|_| listed.is_none()) {
            let mut label = number.clone();
            label.push('\t');
            let counted = if node
                .children()
                .any(|child| child.kind() == Kind::AutomaticNumber)
            {
                AUTOMATIC_NUMBER
            } else {
                TYPED_NUMBER
            };
            let first = node.children().next().map(|first| first.span());
            self.by = first.and_then(|first| self.author_of(&first));
            self.styled_text(&mut contents, &label, own, Some(counted));
            self.by = None;
        }
        let room = self.width;
        self.width = (room - (stand.left + stand.right) as f32 / 20.).max(1.);
        let mut number_separator = false;
        for inline in node.children() {
            if matches!(inline.kind(), Kind::LiteralNumber) {
                number_separator = true;
                continue;
            }
            if number_separator && inline.kind() == Kind::Text && inline.text() == " " {
                number_separator = false;
                continue;
            }
            number_separator = false;
            if !block_kind(inline.kind()) {
                self.inline(&mut contents, part, inline, own)?;
            }
        }
        self.width = room;
        self.comments.place(&mut contents, block_end(node));
        if let Some(id) = bookmark {
            write!(contents, "<w:bookmarkEnd w:id=\"{id}\"/>").unwrap();
        }
        let open = self.open("p", Some(&node.span()));
        write!(self.body, "{open}{props}{contents}</w:p>").unwrap();
        Ok(())
    }

    /// Word's own table of contents, filled in and ready to be updated. It
    /// lists what the bookmark that starts here contains.
    fn contents(&mut self, node: Node<'_>) {
        self.flush_waiting();
        let parts = self.parts;
        let mut comments = String::new();
        self.comments.place(&mut comments, node.span().start);
        self.comments.place(&mut comments, block_end(node));
        // The folio's first contents line has the list.
        if self.contents_range.is_some() {
            if !comments.is_empty() {
                write!(self.body, "<w:p>{comments}</w:p>").unwrap();
            }
            return;
        }
        let Some(contents) = &parts.contents else {
            return;
        };
        let entries = &contents.entries;
        self.body.push_str(r#"<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent>"#);
        let mut text = match contents.is_fixed {
            true => String::new(),
            false => format!(
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-{}" \h \z \u \b {CONTENTS_RANGE} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                contents.levels
            ),
        };
        for (index, (entry, page)) in entries.iter().enumerate() {
            if index != 0 {
                self.body.push_str("</w:p>");
            }
            let name = &parts.bookmarks[&(entry.part, entry.start)].name;
            write!(
                text,
                r#"<w:hyperlink w:anchor="{name}" w:history="1"><w:r>"#
            )
            .unwrap();
            if let Some(number) = &entry.number {
                write!(text, "<w:t>{}</w:t><w:tab/>", Escaped(number)).unwrap();
            }
            write!(
                text,
                r#"<w:t xml:space="preserve">{}</w:t><w:tab/>"#,
                Escaped(&entry.title)
            )
            .unwrap();
            let page = page.map_or_else(String::new, |page| format!("<w:t>{page}</w:t>"));
            if contents.is_fixed {
                write!(
                    text,
                    r#"</w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF {name} \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r>{page}</w:r>{FIELD_END}<w:r>"#
                )
                .unwrap();
            } else {
                text.push_str(&page);
            }
            text.push_str("</w:r></w:hyperlink>");
            write!(
                self.body,
                r#"<w:p><w:pPr><w:pStyle w:val="TOC{}"/></w:pPr>{text}"#,
                entry.level + 1
            )
            .unwrap();
            text.clear();
        }
        if entries.is_empty() {
            write!(self.body, "<w:p>{text}").unwrap();
        }
        if !contents.is_fixed {
            self.body.push_str(FIELD_END);
        }
        self.body.push_str(&comments);
        let id = parts.bookmarks.len() + 1;
        self.contents_range = Some(id);
        self.contents_width = twips(self.section.page().column_width());
        write!(
            self.body,
            r#"<w:bookmarkStart w:id="{id}" w:name="{CONTENTS_RANGE}"/>"#
        )
        .unwrap();
        self.body.push_str("</w:p></w:sdtContent></w:sdt>");
    }

    fn code_fence(&mut self, node: Node<'_>, depth: usize) {
        if child(node, Kind::CodeInfo).is_some() {
            self.warn(LossKind::CodeLanguageOmitted);
        }
        let indent = depth as i64 * INDENT;
        let (code, mut at) = child(node, Kind::CodeText).map_or(("", node.span().start), |node| {
            (node.text(), node.span().start)
        });
        let empty_fence = code.is_empty().then_some("");
        let half = styles::half_line(self.usual);
        let side = twips(BoxLook::CODE.padding[1]);
        let mut lines = code.split_inclusive('\n').chain(empty_fence).peekable();
        let mut index = 0;
        while let Some(line) = lines.next() {
            let style = if index == 0 {
                "Code"
            } else {
                CODE_CONTINUATION
            };
            let mut contents = std::mem::take(&mut self.waiting);
            let body = line
                .strip_suffix("\r\n")
                .or_else(|| line.strip_suffix('\n'))
                .unwrap_or(line);
            let text = folio_format::code_in_item(node, body);
            self.source_text(
                &mut contents,
                at + body.len() - text.len()..at + body.len(),
                text,
                TextStyle::default(),
            );
            let open = self.open("p", Some(&(at..at + line.len())));
            at += line.len();
            index += 1;
            // The lines of code stay together, with the half of a line around them.
            let mut space = String::new();
            if index == 1 {
                write!(space, r#" w:before="{half}""#).unwrap();
            }
            if lines.peek().is_none() {
                let after = half + twips(self.usual.paragraph_spacing);
                write!(space, r#" w:after="{after}""#).unwrap();
            }
            if !space.is_empty() {
                space = format!("<w:spacing{space}/>");
            }
            write!(
                self.body,
                r#"{open}<w:pPr><w:pStyle w:val="{style}"/>{space}<w:ind w:left="{}" w:right="{side}"/></w:pPr>{contents}</w:p>"#,
                indent + side as i64,
            ).unwrap();
        }
    }

    fn inline(
        &mut self,
        out: &mut String,
        part: usize,
        node: Node<'a>,
        style: TextStyle,
    ) -> Result<(), DocxError> {
        let around = self.by;
        self.by = self.author_of_node(node).or(around);
        let result = self.inline_content(out, part, node, style);
        self.by = around;
        result
    }

    fn inline_content(
        &mut self,
        out: &mut String,
        part: usize,
        node: Node<'a>,
        mut style: TextStyle,
    ) -> Result<(), DocxError> {
        match node.kind() {
            Kind::Text | Kind::CodeText => {
                self.source_text(out, node.span(), node.text(), style);
                return Ok(());
            }
            Kind::Bold => style.bold = true,
            Kind::Italic => style.italic = true,
            Kind::Underline => style.underline = true,
            Kind::Strike => style.strike = true,
            Kind::Superscript => style.script = Script::Super,
            Kind::Subscript => style.script = Script::Sub,
            Kind::Highlight => style.highlight = true,
            Kind::Code => style.code = true,
            Kind::Styled => style.look = style.look.with(node.look()),
            Kind::Picture => {
                self.comments.place(out, node.span().start);
                self.line_picture(out, node)?;
                self.comments.place(out, node.span().end);
                return Ok(());
            }
            Kind::Link | Kind::CrossReference | Kind::Autolink => {
                return self.link(out, part, node, style);
            }
            Kind::Footnote => {
                self.comments.place(out, node.span().start);
                self.footnote(out, part, node, style)?;
                self.comments.place(out, node.span().end);
                return Ok(());
            }
            Kind::RecordValue => {
                self.comments.place(out, node.span().start);
                self.text(
                    out,
                    node.text(),
                    TextStyle {
                        highlight: true,
                        ..style
                    },
                );
                self.comments.place(out, node.span().end);
                return Ok(());
            }
            Kind::Field | Kind::Formula => {
                self.comments.place(out, node.span().start);
                let key = child(node, Kind::FieldName).map(Node::text);
                if self.in_edges
                    && let Some(key @ ("page" | "pages")) = key
                {
                    let instruction = if key == "page" {
                        "PAGE"
                    } else {
                        running::PAGES
                    };
                    start_field(out, instruction, style);
                    self.text(out, "1", style);
                    out.push_str(FIELD_END);
                    self.comments.place(out, node.span().end);
                    return Ok(());
                }
                let result = match key {
                    Some(key) => self.evaluation.field(key),
                    None => self.evaluation.inline(node.formula().unwrap().body),
                };
                match result {
                    FormulaResult::Filled(value) => self.text(out, &value, style),
                    FormulaResult::Unfilled => {
                        style.highlight = true;
                        let marker = match key {
                            Some(key)
                                if self
                                    .fields
                                    .get(key)
                                    .and_then(folio_format::FieldValue::formula)
                                    .is_none() =>
                            {
                                format!("[{key}]")
                            }
                            _ => FormulaResult::unfilled_label(),
                        };
                        self.text(out, &marker, style);
                    }
                    FormulaResult::Error(error) => {
                        self.losses.add(&self.location, LossKind::Formula(error));
                        self.styled_text(
                            out,
                            &FormulaResult::error_label(),
                            style,
                            Some("FormulaError"),
                        );
                    }
                }
                self.comments.place(out, node.span().end);
                return Ok(());
            }
            Kind::LineBreak => {
                self.comments.place(out, node.span().start);
                let open = self.open("r", None);
                write!(out, "{open}<w:br/></w:r>").unwrap();
                return Ok(());
            }
            Kind::Markup
            | Kind::ClauseEscape
            | Kind::Attributes
            | Kind::AutomaticNumber
            | Kind::LiteralNumber => return Ok(()),
            _ => {}
        }
        for child in node.children() {
            self.inline(out, part, child, style)?;
        }
        Ok(())
    }

    fn link(
        &mut self,
        out: &mut String,
        part: usize,
        node: Node<'a>,
        style: TextStyle,
    ) -> Result<(), DocxError> {
        let target = child(node, Kind::Target).unwrap().text();
        let label_text = child(node, Kind::LinkText);
        let mut anchored = false;
        let mut number = None;
        let mut end = "</w:hyperlink>";
        if child(node, Kind::Title).is_some() {
            self.warn(LossKind::LinkTitleOmitted);
        }
        if let Some(label) = target.strip_prefix('#') {
            let local = self.parts.items[part]
                .labels
                .get(label)
                .map(|&position| (part, position));
            if let Some(key) = local.or_else(|| self.parts.labels.get(label).copied()) {
                let name = &self.parts.bookmarks[&key].name;
                let is_there = !self.left_out.contains(&self.parts.documents[key.0].0);
                if !is_there {
                    // Only the number is left to say.
                } else if label_text.is_none() && self.lists.of(key).is_some() {
                    start_field(out, &format!(r"REF {name} \n \h"), style);
                    end = FIELD_END;
                } else {
                    write!(out, "<w:hyperlink w:anchor=\"{name}\">").unwrap();
                }
                anchored = is_there;
                number = self
                    .parts
                    .numbers
                    .get(&key)
                    .map(|number| folio_format::reference_text(number));
            } else {
                self.warn(LossKind::UnresolvedReference);
            }
        } else {
            let target = if node.kind() == Kind::Autolink {
                folio_format::autolink_href(target).into_owned()
            } else {
                unescape_target(target)
            };
            if external_link(&target) && !target.contains(['\n', '\r']) {
                let id = self.relationship("hyperlink", target, true);
                write!(out, "<w:hyperlink r:id=\"rId{id}\">").unwrap();
                anchored = true;
            } else {
                self.warn(LossKind::UnsupportedLink);
            }
        }
        let mut linked_style = style;
        // A reference to a clause reads as the words around it.
        linked_style.link = anchored && !target.starts_with('#');
        if let Some(label) = label_text {
            self.inline(out, part, label, linked_style)?;
        } else if node.kind() == Kind::Autolink {
            self.source_text(out, node.span(), target, linked_style);
        } else if let Some(number) = number {
            self.comments.place(out, node.span().start);
            self.text(out, number, linked_style);
            self.comments.place(out, node.span().end);
        }
        if anchored {
            out.push_str(end);
        }
        Ok(())
    }

    fn footnote(
        &mut self,
        out: &mut String,
        part: usize,
        node: Node<'a>,
        style: TextStyle,
    ) -> Result<(), DocxError> {
        if self.holding.is_some() {
            // Word has no footnotes in a header or a box.
            self.text(out, " (", style);
            for child in node
                .children()
                .filter(|child| child.kind() != Kind::LineBreak)
            {
                self.inline(out, part, child, style)?;
            }
            self.text(out, ")", style);
            return Ok(());
        }
        const PARAGRAPH: &str = r#"<w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr>"#;
        let id = self.notes.len() + 1;
        self.notes.push(String::new());
        if self.section.notes == NotePlace::End {
            self.end_notes.insert(id);
        }
        self.footnote_reference(out, id, style);
        let mut note = format!(
            r#"<w:footnote w:id="{id}">{PARAGRAPH}<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r>"#
        );
        let body_boundaries = self.comments.enter_note(note_text(node).start);
        for child in node.children() {
            if child.kind() == Kind::LineBreak {
                self.comments.place(&mut note, child.span().start);
                write!(note, "</w:p>{PARAGRAPH}").unwrap();
            } else {
                self.inline(&mut note, part, child, TextStyle::default())?;
            }
        }
        self.comments.leave_note(&mut note, body_boundaries);
        note.push_str("</w:p></w:footnote>");
        self.notes[id - 1] = note;
        Ok(())
    }

    /// The parts with the footnotes and with the endnotes. All were written as footnotes, so that
    /// two versions could be merged, and those at the end become endnotes here.
    fn note_parts(&mut self) -> (Option<String>, Option<String>) {
        let (mut foot, mut end) = (String::new(), String::new());
        for (at, note) in self.notes.iter().enumerate() {
            let id = at + 1;
            if !self.end_notes.contains(&id) {
                foot.push_str(note);
                continue;
            }
            end.push_str(
                &note
                    .replace("<w:footnote w:id=", "<w:endnote w:id=")
                    .replace("<w:footnoteRef/>", "<w:endnoteRef/>")
                    .replace("</w:footnote>", "</w:endnote>"),
            );
            self.body = self.body.replace(
                &format!(r#"<w:footnoteReference w:id="{id}"/>"#),
                &format!(r#"<w:endnoteReference w:id="{id}"/>"#),
            );
        }
        let part = |kind, notes: String| (!notes.is_empty()).then(|| note_part(kind, &notes));
        (part("footnote", foot), part("endnote", end))
    }

    fn footnote_reference(&mut self, out: &mut String, id: usize, style: TextStyle) {
        out.push_str(&self.open("r", None));
        run_properties(out, style, Some("FootnoteReference"), false);
        write!(out, "<w:footnoteReference w:id=\"{id}\"/></w:r>").unwrap();
    }

    fn source_text(&mut self, out: &mut String, span: Range<usize>, text: &str, style: TextStyle) {
        self.comments.place(out, span.start);
        let mut start = 0;
        while let Some(at) = self.comments.next().filter(|&at| at <= span.end) {
            let end = text.floor_char_boundary(at.saturating_sub(span.start).min(text.len()));
            self.words(out, span.start + start, &text[start..end], style);
            self.comments.place(out, at);
            start = end;
        }
        self.words(out, span.start + start, &text[start..], style);
    }

    /// The words of the source from a place on, in one run for each who changed them.
    fn words(&mut self, out: &mut String, at: usize, text: &str, style: TextStyle) {
        if self.spans.is_empty() {
            return self.text(out, text, style);
        }
        let around = self.by;
        let (mut start, mut end, mut by) = (0, 0, around);
        for word in split_words(text) {
            let own = self.author_of(&(at + end..at + end + word.len()));
            let own = own.or(around);
            if own != by {
                self.by = by;
                self.text(out, &text[start..end], style);
                (start, by) = (end, own);
            }
            end += word.len();
        }
        self.by = by;
        self.text(out, &text[start..], style);
        self.by = around;
    }

    fn text(&mut self, out: &mut String, text: &str, style: TextStyle) {
        self.styled_text(out, text, style, None);
    }

    fn styled_text(
        &mut self,
        out: &mut String,
        text: &str,
        style: TextStyle,
        character_style: Option<&str>,
    ) {
        if text.is_empty() {
            return;
        }
        if text.chars().any(|ch| !package::xml_char(ch)) {
            self.warn(LossKind::CharactersReplaced);
        }
        if text.is_ascii() && !self.is_right_to_left {
            return self.run(out, text, style, character_style, false);
        }
        // Word wants to know which letters are read from right to left.
        let level = match self.is_right_to_left {
            true => Level::rtl(),
            false => Level::ltr(),
        };
        let bidi = BidiInfo::new(text, Some(level));
        let mut start = 0;
        for levels in bidi.levels.chunk_by(|a, b| a.is_rtl() == b.is_rtl()) {
            let end = start + levels.len();
            self.run(
                out,
                &text[start..end],
                style,
                character_style,
                levels[0].is_rtl(),
            );
            start = end;
        }
    }

    fn run(
        &mut self,
        out: &mut String,
        text: &str,
        style: TextStyle,
        character_style: Option<&str>,
        is_right_to_left: bool,
    ) {
        out.push_str(&self.open("r", None));
        run_properties(out, style, character_style, is_right_to_left);
        let mut start = 0;
        for (at, ch) in text
            .char_indices()
            .filter(|&(_, ch)| matches!(ch, '\t' | '\n'))
        {
            if start != at {
                write!(
                    out,
                    "<w:t xml:space=\"preserve\">{}</w:t>",
                    Escaped(&text[start..at])
                )
                .unwrap();
            }
            out.push_str(if ch == '\t' {
                "<w:tab/>"
            } else {
                "<w:br w:type=\"textWrapping\"/>"
            });
            start = at + 1;
        }
        if start != text.len() {
            write!(
                out,
                "<w:t xml:space=\"preserve\">{}</w:t>",
                Escaped(&text[start..])
            )
            .unwrap();
        }
        out.push_str("</w:r>");
    }

    fn relationship(&mut self, kind: &'static str, target: String, external: bool) -> usize {
        self.links.push((external, kind, target));
        self.links.len() + FIRST_DYNAMIC_REL - 1
    }

    fn bookmark_start(&mut self, out: &mut String, key: (usize, usize)) -> Option<usize> {
        let Bookmark { id, name, renamed } = self.parts.bookmarks.get(&key)?;
        write!(out, r#"<w:bookmarkStart w:id="{id}" w:name="{name}"/>"#).unwrap();
        let id = *id;
        if *renamed {
            self.warn(LossKind::BookmarkRenamed);
        }
        Some(id)
    }

    fn figure_image(&mut self, path: String) -> Result<Option<&Image>, DocxError> {
        if let Some(&index) = self.image_paths.get(&path) {
            return Ok(Some(&self.images[index]));
        }
        let extension = path
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        let webp = extension == "webp";
        let extension = if webp { "png".to_owned() } else { extension };
        let Some(content_type) = package::image_type(&extension) else {
            return Ok(None);
        };
        let resource_error = |error| DocxError::Resource {
            path: path.clone(),
            error,
        };
        let mut bytes = self.resources.asset(&path).map_err(resource_error)?;
        if webp {
            bytes = webp_to_png(&bytes).map_err(|error| {
                resource_error(io::Error::new(io::ErrorKind::InvalidData, error))
            })?;
        }
        if let Some(index) = self.images.iter().position(|image| image.bytes == bytes) {
            self.image_paths.insert(path, index);
            return Ok(Some(&self.images[index]));
        }
        let dimensions = image_dimensions(&bytes).filter(|&(w, h)| w != 0 && h != 0);
        let index = self.images.len();
        let relationship = self.relationship(
            "image",
            format!("media/image{}.{extension}", index + 1),
            false,
        );
        self.images.push(Image {
            extension,
            content_type,
            bytes,
            relationship,
            dimensions,
        });
        self.image_paths.insert(path, index);
        Ok(Some(&self.images[index]))
    }

    fn caption(&mut self, caption: &str, end: usize, indent: i64, justification: &str) {
        let mut text = String::new();
        self.text(&mut text, caption, TextStyle::default());
        self.comments.place(&mut text, end);
        write!(
            self.body,
            r#"<w:p><w:pPr><w:pStyle w:val="Caption"/><w:ind w:left="{indent}"/>{justification}</w:pPr>{text}</w:p>"#,
        )
        .unwrap();
    }

    /// What Word's own line numbers cannot say.
    fn line_number_losses(&mut self) {
        let Some(lines) = self.fields.line_numbers() else {
            return;
        };
        if lines.count == LineCount::Written {
            self.losses.add(
                &LossLocation::PageSetup,
                LossKind::LineNumbersCountPrintedLines,
            );
        }
        let mut blocks = self
            .parts
            .documents
            .iter()
            .filter(|(file, _)| !self.left_out.contains(file))
            .flat_map(|(_, document)| document.blocks());
        if blocks.any(|block| block.kind() == Kind::Table) {
            self.losses
                .add(&LossLocation::PageSetup, LossKind::TableLinesNotNumbered);
        }
    }

    fn finish(mut self, title: Option<&str>) -> Result<Export, DocxError> {
        let mut parts = BTreeMap::new();
        let mut types = BTreeMap::new();
        let mut document_rels = format!("<Relationships xmlns=\"{PACKAGE_REL}\">");
        let mut root_rels = format!("<Relationships xmlns=\"{PACKAGE_REL}\">");
        relationship(
            &mut root_rels,
            1,
            &format!("{OFFICE_REL}/officeDocument"),
            "word/document.xml",
            false,
        );
        if let Some(title) = title {
            relationship(&mut root_rels, 2, CORE_REL, "docProps/core.xml", false);
            types.insert(
                "docProps/core.xml",
                "application/vnd.openxmlformats-package.core-properties+xml".to_owned(),
            );
            let xml = format!(
                "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"{DC}\"><dc:title>{}</dc:title></cp:coreProperties>",
                Escaped(title)
            );
            parts.insert("docProps/core.xml".into(), xml.into_bytes());
        }
        root_rels.push_str("</Relationships>");
        parts.insert("_rels/.rels".into(), root_rels.into_bytes());

        let (footnotes, endnotes) = self.note_parts();
        let doc = format!(
            "<w:document xmlns:w=\"{WORD}\" xmlns:r=\"{OFFICE_REL}\"{NAMESPACES}><w:body>{}</w:body></w:document>",
            self.body
        );
        types.insert("word/document.xml", format!("{CT}document.main+xml"));
        parts.insert("word/document.xml".into(), doc.into_bytes());
        relationship(
            &mut document_rels,
            1,
            &format!("{OFFICE_REL}/styles"),
            "styles.xml",
            false,
        );
        types.insert("word/styles.xml", format!("{CT}styles+xml"));
        parts.insert(
            "word/styles.xml".into(),
            styles::styles(
                self.fields.language(),
                self.usual,
                self.contents_width,
                self.fields.line_numbers(),
            )
            .into_bytes(),
        );
        relationship(
            &mut document_rels,
            4,
            &format!("{OFFICE_REL}/settings"),
            "settings.xml",
            false,
        );
        types.insert("word/settings.xml", format!("{CT}settings+xml"));
        // Changes made to a redline in Word are tracked too.
        let track = if self.tracked {
            "<w:trackRevisions/>"
        } else {
            ""
        };
        let mirror = if self.fields.two_sided() {
            "<w:mirrorMargins/>"
        } else {
            ""
        };
        let even = if self.fields.two_sided() || self.has_even {
            "<w:evenAndOddHeaders/>"
        } else {
            ""
        };
        let hyphenates = if self.fields.hyphenates() {
            "<w:autoHyphenation/>"
        } else {
            ""
        };
        let ends = match endnotes {
            Some(_) => {
                r#"<w:endnotePr><w:pos w:val="sectEnd"/><w:numFmt w:val="decimal"/></w:endnotePr>"#
            }
            None => "",
        };
        // Without a compatibility mode, Word opens the file as an older version's.
        parts.insert(
            "word/settings.xml".into(),
            format!(
                r#"<w:settings xmlns:w="{WORD}">{mirror}{track}{hyphenates}{even}{ends}<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
            )
            .into_bytes(),
        );
        if self.bullets || !self.lists.is_empty() {
            relationship(
                &mut document_rels,
                2,
                &format!("{OFFICE_REL}/numbering"),
                "numbering.xml",
                false,
            );
            types.insert("word/numbering.xml", format!("{CT}numbering+xml"));
            parts.insert("word/numbering.xml".into(), self.lists.write().into_bytes());
        }
        let notes = [(3, "footnotes", &footnotes), (5, "endnotes", &endnotes)];
        for (id, name, xml) in notes {
            let Some(xml) = xml else { continue };
            let file = format!("{name}.xml");
            relationship(
                &mut document_rels,
                id,
                &format!("{OFFICE_REL}/{name}"),
                &file,
                false,
            );
            let path = format!("word/{file}");
            parts.insert(path, xml.clone().into_bytes());
        }
        if footnotes.is_some() {
            types.insert("word/footnotes.xml", format!("{CT}footnotes+xml"));
        }
        if endnotes.is_some() {
            types.insert("word/endnotes.xml", format!("{CT}endnotes+xml"));
        }
        for (index, (external, kind, target)) in self.links.iter().enumerate() {
            relationship(
                &mut document_rels,
                index + FIRST_DYNAMIC_REL,
                &format!("{OFFICE_REL}/{kind}"),
                target,
                *external,
            );
        }
        if let Some((comments, extended)) = self.comments.parts() {
            let id = self.links.len() + FIRST_DYNAMIC_REL;
            relationship(
                &mut document_rels,
                id,
                &format!("{OFFICE_REL}/comments"),
                "comments.xml",
                false,
            );
            types.insert("word/comments.xml", format!("{CT}comments+xml"));
            parts.insert("word/comments.xml".into(), comments.into_bytes());
            if let Some(extended) = extended {
                relationship(
                    &mut document_rels,
                    id + 1,
                    EXTENDED_REL,
                    "commentsExtended.xml",
                    false,
                );
                types.insert(
                    "word/commentsExtended.xml",
                    "application/vnd.ms-word.commentsExtended+xml".into(),
                );
                parts.insert("word/commentsExtended.xml".into(), extended.into_bytes());
            }
        }
        // Covers do not count. Word can leave them out where the rest is one section.
        let total = if self.covers && self.numbered == 1 {
            "SECTIONPAGES"
        } else {
            "NUMPAGES"
        };
        let edges: Vec<_> = self
            .edges
            .iter()
            .map(|edge| {
                (
                    edge.name(),
                    &self.links[edge.id - FIRST_DYNAMIC_REL].2,
                    edge.xml(total),
                )
            })
            .collect();
        for (name, file, _) in &edges {
            types.insert(file, format!("{CT}{name}+xml"));
        }
        document_rels.push_str("</Relationships>");
        // What is in a part of its own has the relationships of that part.
        let notes = [("footnotes.xml", &footnotes), ("endnotes.xml", &endnotes)];
        let notes = notes.into_iter();
        let mut related: Vec<_> = notes
            .filter_map(|(file, xml)| Some((file, xml.as_deref()?)))
            .collect();
        related.extend(
            edges
                .iter()
                .map(|(_, file, xml)| (file.as_str(), xml.as_str())),
        );
        for (file, xml) in related {
            let mut rels = format!("<Relationships xmlns=\"{PACKAGE_REL}\">");
            let mut has_any = false;
            for (index, (external, kind, target)) in self.links.iter().enumerate() {
                let id = index + FIRST_DYNAMIC_REL;
                if xml.contains(&format!("\"rId{id}\"")) {
                    let kind = format!("{OFFICE_REL}/{kind}");
                    relationship(&mut rels, id, &kind, target, *external);
                    has_any = true;
                }
            }
            if has_any {
                rels.push_str("</Relationships>");
                parts.insert(format!("word/_rels/{file}.rels"), rels.into_bytes());
            }
        }
        for (_, file, xml) in &edges {
            parts.insert(format!("word/{file}"), xml.clone().into_bytes());
        }
        parts.insert(
            "word/_rels/document.xml.rels".into(),
            document_rels.into_bytes(),
        );
        let mut image_types = BTreeMap::new();
        for (index, image) in self.images.into_iter().enumerate() {
            image_types.insert(image.extension.clone(), image.content_type);
            parts.insert(
                format!("word/media/image{}.{}", index + 1, image.extension),
                image.bytes,
            );
        }
        let mut content_types = String::from(
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#,
        );
        for (extension, kind) in image_types {
            write!(
                content_types,
                r#"<Default Extension="{extension}" ContentType="{kind}"/>"#
            )
            .unwrap();
        }
        for (part, kind) in types {
            let part = if part.contains('/') {
                part.to_owned()
            } else {
                format!("word/{part}")
            };
            write!(
                content_types,
                r#"<Override PartName="/{part}" ContentType="{kind}"/>"#
            )
            .unwrap();
        }
        content_types.push_str("</Types>");
        parts.insert("[Content_Types].xml".into(), content_types.into_bytes());
        Ok(Export {
            bytes: package::write_zip(parts)?,
            losses: self.losses.finish(),
        })
    }
}

fn block_end(node: Node<'_>) -> usize {
    node.span().start + node.text().trim_end_matches(['\r', '\n']).len()
}

fn child(node: Node<'_>, kind: Kind) -> Option<Node<'_>> {
    node.children().find(|child| child.kind() == kind)
}

pub(crate) fn block_kind(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Heading(_)
            | Kind::Paragraph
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

/// The source of a footnote's text.
fn note_text(note: Node<'_>) -> Range<usize> {
    let mut children = note.children();
    children.next().unwrap().span().end..children.last().unwrap().span().start
}

fn visible(node: Node<'_>) -> String {
    let start = node.span().start;
    node.visible_runs()
        .iter()
        .filter(|run| run.kind != folio_format::RunKind::Hidden)
        .map(|run| &node.text()[run.source.start - start..run.source.end - start])
        .collect()
}

fn unescape_target(target: &str) -> String {
    let mut text = String::new();
    let mut chars = target.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            text.push(chars.next().unwrap());
        } else {
            text.push(ch);
        }
    }
    text
}

fn relationship(out: &mut String, id: usize, kind: &str, target: &str, external: bool) {
    let mode = if external {
        r#" TargetMode="External""#
    } else {
        ""
    };
    write!(
        out,
        r#"<Relationship Id="rId{id}" Type="{kind}" Target="{}"{mode}/>"#,
        Escaped(target)
    )
    .unwrap();
}

/// A field up to what it shows. Word gives a new result the look of the instruction.
fn start_field(out: &mut String, instruction: &str, style: TextStyle) {
    out.push_str(r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r>"#);
    run_properties(out, style, None, false);
    write!(
        out,
        r#"<w:instrText xml:space="preserve"> {instruction} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
    )
    .unwrap();
}

const FIELD_END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

fn run_properties(
    output: &mut String,
    style: TextStyle,
    override_style: Option<&str>,
    is_right_to_left: bool,
) {
    let character_style = override_style.or({
        if style.code {
            Some("CodeChar")
        } else if style.link {
            Some("Hyperlink")
        } else {
            None
        }
    });
    let look = Properties::of(style.look);
    let mark = |is_on: bool, property: &'static str| if is_on { property } else { "" };
    let scripts = |property: &str| match is_right_to_left {
        true => for_every_script(property),
        false => property.to_owned(),
    };
    let bold = scripts(if style.bold { "<w:b/>" } else { look.bold });
    let italic = scripts(mark(style.italic, "<w:i/>"));
    let size = scripts(&look.size);
    let props = [
        look.font.as_str(),
        &bold,
        &italic,
        look.small_caps,
        mark(style.strike, "<w:strike/>"),
        mark(style.look.language == Some(Language::NONE), "<w:noProof/>"),
        &look.color,
        &size,
        mark(style.highlight, r#"<w:highlight w:val="yellow"/>"#),
        mark(style.underline, r#"<w:u w:val="single"/>"#),
        &look.fill,
        match style.script {
            Script::Super => r#"<w:vertAlign w:val="superscript"/>"#,
            Script::Sub => r#"<w:vertAlign w:val="subscript"/>"#,
            _ => "",
        },
        mark(is_right_to_left, "<w:rtl/>"),
        &look.language,
    ];
    if character_style.is_none() && props.iter().all(|property| property.is_empty()) {
        return;
    }
    output.push_str("<w:rPr>");
    if let Some(character_style) = character_style {
        write!(output, r#"<w:rStyle w:val="{character_style}"/>"#).unwrap();
    }
    for property in props {
        output.push_str(property);
    }
    output.push_str("</w:rPr>");
}

/// The part of a file with these notes. A `kind` is `footnote` or `endnote`.
fn note_part(kind: &str, notes: &str) -> String {
    format!(
        r#"<w:{kind}s xmlns:w="{WORD}" xmlns:r="{OFFICE_REL}"{NAMESPACES}><w:{kind} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}><w:{kind} w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{kind}>{notes}</w:{kind}s>"#
    )
}

pub fn webp_to_png(bytes: &[u8]) -> image::ImageResult<Vec<u8>> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(png.into_inner())
}

fn image_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.starts_with(&[1, 0, 0, 0]) && data.get(40..44) == Some(b" EMF") {
        // ENHMETAHEADER.rclBounds gives the inclusive bounds in device units.
        let bound = |at| Some(i32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
        let length = |first, last| {
            let length = i64::from(bound(last)?) - i64::from(bound(first)?) + 1;
            u32::try_from(length).ok().filter(|length| *length > 0)
        };
        return Some((length(8, 16)?, length(12, 20)?));
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") && data.get(12..16)? == b"IHDR" {
        return Some((
            u32::from_be_bytes(data.get(16..20)?.try_into().ok()?),
            u32::from_be_bytes(data.get(20..24)?.try_into().ok()?),
        ));
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some((
            u16::from_le_bytes(data.get(6..8)?.try_into().ok()?).into(),
            u16::from_le_bytes(data.get(8..10)?.try_into().ok()?).into(),
        ));
    }
    if data.starts_with(b"BM") && u32::from_le_bytes(data.get(14..18)?.try_into().ok()?) >= 40 {
        return Some((
            i32::from_le_bytes(data.get(18..22)?.try_into().ok()?).unsigned_abs(),
            i32::from_le_bytes(data.get(22..26)?.try_into().ok()?).unsigned_abs(),
        ));
    }
    if let Some(mut data) = data.strip_prefix(&[0xff, 0xd8]) {
        while let Some(marker) = data.strip_prefix(&[0xff]) {
            let code = *marker.first()?;
            if code == 0xff {
                data = marker;
                continue;
            }
            if matches!(code, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                let height = u16::from_be_bytes(marker.get(4..6)?.try_into().ok()?);
                let width = u16::from_be_bytes(marker.get(6..8)?.try_into().ok()?);
                return Some((width.into(), height.into()));
            }
            let size = usize::from(u16::from_be_bytes(marker.get(1..3)?.try_into().ok()?));
            if size < 2 || matches!(code, 0xd9 | 0xda) {
                break;
            }
            data = marker.get(size + 1..)?;
        }
    }
    None
}
