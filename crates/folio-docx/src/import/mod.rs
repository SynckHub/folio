mod authors;
mod comments;
mod documents;
mod drawing;
mod edges;
mod equations;
mod form;
mod house;
pub mod languages;
mod look;
mod numbering;
mod symbols;
mod table;
mod text;

use crate::comments::EXTENDED_REL;
use crate::export::SECTION_LINE;
use crate::package::{
    self, Archive, CORE_REL, ContentTypes, DC, DRAWING, OFFICE_REL, Relationships, STRICT_REL,
    STRICT_WORD, WORD, WP, Xml,
};
use crate::picture::picture_to_png;
use crate::{
    DocxError, Earlier, Import, ImportedDocument, Loss, LossKind, LossLocation, Losses,
    NORMAL_MARGIN, PackageError, external_link,
};
use comments::{Capture, Edge, Marker as CommentMarker, Positions};
use documents::{Starts, usual_pages};
use drawing::Palette;
use edges::{Edges, Running};
use folio_format::{
    BlockAlignment, CellLine, Crop, Fields, LengthUnit, Margins, PageFont, PageSetup, Paper, Side,
    TextColor, TextLook, TextSize, commands, write_word,
};
pub(crate) use form::single;
use form::{Form, Leading};
use house::{Entry, House, Line, Role};
use languages::Languages;
use look::Theme;
pub use look::page_font;
use numbering::{Marker, Numbering};
use roxmltree::{Document, Node};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use symbols::{is_symbol_font, symbol};
use text::{Changes, Context, Inline, push_text};
pub use text::{TextPlace, literal_number, write_text};

type XmlNode<'a> = Node<'a, 'a>;

const MAX_SOURCE_BYTES: usize = 128 * 1024 * 1024;
const MAX_REPEATED_BYTES: usize = 32 * 1024 * 1024;
const MAX_INDENT_BYTES: usize = 8192;
const SOURCE_LIMIT: DocxError = DocxError::Package(PackageError::SourceTooLarge);

pub fn import(bytes: &[u8]) -> Result<Import, DocxError> {
    let (mut import, changes, known) = read(Archive::new(bytes)?, Known::default())?;
    if changes.count != 0 {
        let mut archive = Archive::new(bytes)?;
        archive.original = true;
        // The current document is usable even when the earlier one is not.
        import.earlier = read(archive, known)
            .ok()
            .map(|(earlier, ..)| earlier)
            .filter(|earlier| earlier.texts().ne(import.texts()) || earlier.fields != import.fields)
            .map(|earlier| Earlier {
                documents: earlier.documents,
                fields: earlier.fields,
                assets: earlier.assets,
                authors: changes.authors,
            });
        if import.earlier.is_none() {
            import.losses.insert(
                0,
                Loss {
                    location: LossLocation::Document,
                    other_places: 0,
                    kind: LossKind::AcceptedChanges(changes.count),
                },
            );
        }
    }
    Ok(import)
}

/// The tracked changes in a document.
#[derive(Default)]
struct TrackedChanges {
    count: usize,
    authors: Vec<String>,
}

/// The package path of each picture, by its path in the Word file.
type ImagePaths = HashMap<String, (String, Option<LossKind>)>;

/// What the earlier version of a document has from the reading of the current one.
#[derive(Default)]
struct Known {
    images: ImagePaths,
    /// What its page setup says of the look, which is the same for both: the lines say what is
    /// different.
    look: Option<(Fields, House)>,
}

fn read(
    mut archive: Archive<'_>,
    known: Known,
) -> Result<(Import, TrackedChanges, Known), DocxError> {
    let package = Xml::required(&mut archive, "_rels/.rels")?;
    let package = package.parse()?;
    let root = Relationships::parse(Some(&package))?;
    let path = root
        .part("", "officeDocument")?
        .ok_or(DocxError::Package(PackageError::MissingMainRelationship))?;
    let types_xml = Xml::required(&mut archive, "[Content_Types].xml")?;
    let types_xml = types_xml.parse()?;
    let content_types = ContentTypes::parse(&types_xml)?;
    content_types.require_main(&path)?;
    let main = Xml::required(&mut archive, &path)?;
    let main = main.parse()?;
    let body = child(main.root_element(), "body")
        .filter(|_| named(main.root_element(), "document"))
        .ok_or(DocxError::Package(PackageError::MissingBody))?;
    let sections: Vec<_> = body
        .descendants()
        .filter(|&node| {
            named(node, "sectPr")
                && accepted(node)
                && !node.ancestors().any(|parent| named(parent, "sectPrChange"))
        })
        .collect();
    let rel_xml = Xml::read(&mut archive, &package::relationship_path(&path))?;
    let rel_xml = rel_xml.as_ref().map(Xml::parse).transpose()?;
    let rels = Relationships::parse(rel_xml.as_ref())?;

    let styles = rels.xml(&mut archive, &path, "styles")?;
    let styles = styles.as_ref().map(Xml::parse).transpose()?;
    let theme = rels.xml(&mut archive, &path, "theme").ok().flatten();
    let theme = theme.as_ref().and_then(|xml| xml.parse().ok());
    let nums = rels.xml(&mut archive, &path, "numbering")?;
    let nums = nums.as_ref().map(Xml::parse).transpose()?;
    let mut notes = Vec::new();
    for (kind, name) in [
        (NoteKind::Footnote, "footnotes"),
        (NoteKind::Endnote, "endnotes"),
    ] {
        if let Some(path) = rels.part(&path, name)? {
            notes.push((kind, RelatedXml::read(&mut archive, &path)?));
        }
    }
    let notes: Vec<_> = notes
        .iter()
        .map(|(kind, xml)| Ok((*kind, xml.parse()?)))
        .collect::<Result<_, DocxError>>()?;
    // The body is usable even when its comments part is malformed.
    let comments_part = rels.xml(&mut archive, &path, "comments");
    let comments_xml = comments_part
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map(Xml::parse);
    let comments = comments_xml
        .as_ref()
        .and_then(|xml| xml.as_ref().ok())
        .filter(|xml| named(xml.root_element(), "comments"));
    let comments_unreadable =
        comments_part.is_err() || (comments.is_none() && comments_xml.is_some());
    let extended = rels.xml(&mut archive, &path, EXTENDED_REL);
    let extended_xml = extended
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map(Xml::parse);
    let extended_unreadable =
        extended.is_err() || extended_xml.as_ref().is_some_and(Result::is_err);
    let extended = extended_xml.as_ref().and_then(|xml| xml.as_ref().ok());
    let core = root.xml(&mut archive, "", CORE_REL)?;
    let core = core.as_ref().map(Xml::parse).transpose()?;
    let settings = rels.xml(&mut archive, &path, "settings")?;
    let settings = settings.as_ref().map(Xml::parse).transpose()?;
    let setting = |name| {
        settings
            .as_ref()
            .is_some_and(|settings| child(settings.root_element(), name).is_some_and(enabled))
    };
    let even = setting("evenAndOddHeaders");
    let hyphenates = setting("autoHyphenation");
    let two_sided = setting("mirrorMargins");
    let adds_spaces = settings.as_ref().is_some_and(|settings| {
        child(settings.root_element(), "compat")
            .and_then(|compat| child(compat, "doNotUseHTMLParagraphAutoSpacing"))
            .is_some_and(enabled)
    });
    let edges = Edges::read(&mut archive, &rels, &path, &sections, even)?;
    let edge_parts: Vec<_> = edges
        .parts
        .iter()
        .map(RelatedXml::parse)
        .collect::<Result<_, DocxError>>()?;
    let mut page = Fields::default();
    if two_sided {
        page.set("sides", "two").unwrap();
    }
    let roots: Vec<_> = std::iter::once(body)
        .chain(notes.iter().map(|(_, part)| part.document.root_element()))
        .chain(edge_parts.iter().map(|part| part.document.root_element()))
        .collect();
    let contents_line = match contents_levels(body) {
        Some(levels) => format!("[contents] {{levels={levels}}}"),
        None => "[contents]".into(),
    };
    let contents = contents(body);
    let fonts = theme.as_ref().map(Theme::read).unwrap_or_default();
    let palette = theme.as_ref().map(Palette::read).unwrap_or_default();
    let mut defaults = Look::default();
    if let Some(properties) = styles
        .as_ref()
        .and_then(|xml| child(xml.root_element(), "docDefaults"))
        .and_then(|defaults| child(child(defaults, "rPrDefault")?, "rPr"))
    {
        run_look(properties, fonts, &mut defaults);
    }
    // Folio says the look of the document in the styles, and that of a text
    // beside the text: nothing is left to find out.
    let own = styles.as_ref().is_some_and(|xml| {
        children(xml.root_element(), "style")
            .any(|node| attr(node, "styleId") == Some(crate::export::AUTOMATIC_NUMBER))
    });
    let mut importer = Importer {
        archive,
        content_types,
        part: path,
        rels,
        numbering: Numbering::new(nums.as_ref().map(Document::root_element)),
        styles: styles
            .as_ref()
            .map(Document::root_element)
            .into_iter()
            .flat_map(|root| children(root, "style"))
            .filter_map(|node| Some((attr(node, "styleId")?, node)))
            .collect(),
        bookmarks: bookmarks(&roots, &contents),
        contents,
        contents_line,
        default_style: styles
            .as_ref()
            .and_then(|xml| default_style(xml.root_element()))
            .and_then(|style| attr(style, "styleId")),
        default_spacing: styles
            .as_ref()
            .and_then(|xml| child(xml.root_element(), "docDefaults"))
            .and_then(|defaults| child(defaults, "pPrDefault"))
            .and_then(|defaults| child(defaults, "pPr")),
        defaults,
        theme: fonts,
        palette,
        base: defaults,
        own,
        adds_spaces,
        has_styles: styles.is_some(),
        house: House::default(),
        entries: Vec::new(),
        at: 0,
        is_gathering: true,
        extra: 0.,
        sections,
        sheet: Sheet::default(),
        room: 0.,
        running: Running {
            parts: &edge_parts,
            sections: edges.sections,
            before: std::array::from_fn(|_| Some(Default::default())),
            ..Running::default()
        },
        starts: Starts::default(),
        languages: Languages::new(own),
        in_edges: false,
        holding: 0,
        in_cell: false,
        boxes: 0,
        ink: None,
        ground: None,
        behind: None,
        in_box: false,
        table_forms: Vec::new(),
        table_looks: Vec::new(),
        clause_lists: HashSet::new(),
        automatic: HashMap::new(),
        notes: notes
            .iter()
            .flat_map(|(kind, part)| {
                let name = match kind {
                    NoteKind::Footnote => "footnote",
                    NoteKind::Endnote => "endnote",
                };
                children(part.document.root_element(), name)
                    .filter(|node| attr(*node, "type").is_none_or(|ty| ty == "normal"))
                    .filter_map(move |node| Some(((*kind, attr(node, "id")?), node)))
            })
            .collect(),
        note_parts: notes
            .iter()
            .map(|(kind, part)| {
                let rels = Relationships::parse(part.relationships.as_ref())?;
                Ok((*kind, (part.path.to_owned(), rels)))
            })
            .collect::<Result<_, DocxError>>()?,
        read_notes: HashMap::new(),
        assets: Vec::new(),
        image_paths: known.images,
        losses: Losses::default(),
        blocks: Blocks::default(),
        paragraph_count: 0,
        table_count: 0,
        title: None,
        repeated_bytes: 0,
        collect_comments: comments.is_some(),
        comment_positions: Positions::new(),
    };
    // The document is read twice: to find what most of its lines have, and then to write what the
    // others have beside that.
    importer.body(body)?;
    let look = match known.look {
        Some((fields, house)) => (fields, house.over(&importer.entries)),
        None => importer.settle()?,
    };
    let mut house = look.0.clone();
    if let Some(language) = importer.languages.settle() {
        house.set("language", &language).unwrap();
    }
    importer.house = look.1.clone();
    let entries = std::mem::take(&mut importer.entries);
    importer.start_again(entries);
    let mut numbering = Numbering::new(nums.as_ref().map(Document::root_element));
    std::mem::swap(&mut importer.numbering, &mut numbering);
    importer.running_fields(&mut page)?;
    let changes = importer.review_losses(&roots, comments.is_some());
    if comments_unreadable {
        importer
            .losses
            .add(&LossLocation::Document, LossKind::UnreadableComments);
    }
    if extended_unreadable {
        importer
            .losses
            .add(&LossLocation::Document, LossKind::UnreadableCommentThreads);
    }
    importer.body(body)?;

    if importer.title.is_none() {
        importer.title = core
            .as_ref()
            .and_then(|xml| {
                xml.root_element()
                    .children()
                    .find(|node| node.has_tag_name((DC, "title")))
            })
            .and_then(|node| node.text())
            .map(str::to_owned);
    }
    let mut fields = house;
    let is_justified = importer.entries.iter().any(|entry| match entry {
        Entry::Line(line) => line.form.alignment == Some(BlockAlignment::Justify),
        _ => false,
    });
    if is_justified && !hyphenates {
        fields.set("hyphenation", "none").unwrap();
    }
    if let Some(title) = importer.title {
        fields
            .set("title", &title.replace(['\n', '\r'], " "))
            .unwrap();
    }
    let end = importer.blocks.lines.len();
    importer.starts.set_columns(end);
    if importer.starts.is_lost {
        importer
            .losses
            .add(&LossLocation::PageSetup, LossKind::PageSetupVaries);
    }
    // Export always writes page setup, so import makes the Folio defaults explicit.
    let starts = importer.starts.all;
    let usual = usual_pages(&starts);
    fields.set("paper", &usual.paper.to_string()).unwrap();
    fields.set("margins", &usual.margins.to_string()).unwrap();
    if let Some(&last) = importer.sections.last() {
        let styles = styles.as_ref().map(Document::root_element);
        line_numbers(last, styles, &mut fields, &mut importer.losses);
    }
    for name in ["sides", "header", "footer", "watermark"] {
        if let Some(text) = page.value(name) {
            fields.set(name, text).unwrap();
        }
    }
    let mut source = importer.blocks.lines;
    if source.len() + 1 > MAX_SOURCE_BYTES {
        return Err(SOURCE_LIMIT);
    }
    // A leading U+FEFF in the text would read back as a byte order mark.
    let leading = usize::from(source.starts_with('\u{feff}'));
    if leading != 0 {
        source.insert(0, '\n');
    }
    let mut positions = importer.comment_positions;
    let mut places: Vec<_> = starts.iter().skip(1).map(|start| start.at).collect();
    source = number_automatically(
        source,
        leading,
        &importer.automatic,
        &mut fields,
        &mut positions,
        &mut places,
    );
    places.insert(0, 0);
    let ends = places[1..].iter().copied().chain([source.len()]);
    let ranges: Vec<_> = places
        .iter()
        .zip(ends)
        .map(|(&from, to)| from..to)
        .collect();
    let note = |key| importer.notes.get(&key).copied();
    let added = authors::added(body, note, &source, &ranges);
    let comments = comments::import(comments, extended, &source, &ranges, positions, leading)?;
    let documents = starts
        .iter()
        .zip(&ranges)
        .zip(comments)
        .zip(added)
        .map(|(((start, range), comments), added)| {
            let source = source[range.clone()].to_owned();
            let own = |is_own: bool| is_own.then_some(());
            ImportedDocument {
                title: documents::title(&source, start.cover),
                source,
                pages: folio_format::OwnPages {
                    paper: own(start.setup.paper != usual.paper).map(|()| start.setup.paper),
                    margins: own(start.setup.margins != usual.margins)
                        .map(|()| start.setup.margins),
                    landscape: start.setup.landscape,
                    columns: start.setup.columns,
                    notes: start.notes(),
                },
                cover: start.cover,
                comments,
                added,
            }
        })
        .collect();
    let import = Import {
        documents,
        fields,
        assets: importer.assets,
        earlier: None,
        losses: importer.losses.finish(),
    };
    let known = Known {
        images: importer.image_paths,
        look: Some(look),
    };
    Ok((import, changes, known))
}

/// Let Folio count the clauses that Word counted, where it shows the same
/// numbers, and let the references to them follow. Each document counts what
/// is under its own headings, so they are looked at apart.
fn number_automatically(
    source: String,
    leading: usize,
    automatic: &HashMap<usize, Option<&str>>,
    fields: &mut Fields,
    positions: &mut Positions,
    starts: &mut [usize],
) -> String {
    use folio_format::{Document, Kind, NumberingStyle, document_clause_numbers, parse};

    if automatic.is_empty() {
        return source;
    }
    let apart = |source: &str, starts: &[usize]| -> (Vec<usize>, Vec<Document>) {
        let mut starts: Vec<_> = starts.iter().map(|start| start + leading).collect();
        starts.insert(0, 0);
        let ends = starts[1..].iter().copied().chain([source.len()]);
        let documents = starts
            .iter()
            .zip(ends)
            .map(|(&at, end)| parse(&source[at..end]));
        let documents = documents.collect();
        (starts, documents)
    };
    let (from, documents) = apart(&source, starts);
    let change = |style: &NumberingStyle| {
        let changes = commands::make_automatic_where(&documents, style, |index, clause| {
            let mut parts = clause.node.children();
            let number = parts.find(|node| node.kind() == Kind::LiteralNumber);
            let format = number.and_then(|number| {
                let at = (from[index] + number.span().start).checked_sub(leading)?;
                Some((number.text(), *automatic.get(&at)?))
            });
            // `(i)` is a letter to one level and a Roman number to another.
            format.is_some_and(|(text, format)| {
                !text.starts_with('(')
                    || format.is_none_or(|format| match clause.level {
                        3 => format == "lowerLetter",
                        _ => format == "lowerRoman",
                    })
            })
        });
        let mut whole = commands::Change::default();
        for (from, change) in from.iter().zip(changes) {
            let edits = change.edits.into_iter();
            let edits = edits.map(|(at, text)| (from + at.start..from + at.end, text));
            whole.edits.extend(edits);
        }
        whole
    };
    let legal = fields.numbering_style();
    let mut decimal = fields.clone();
    decimal.set("numbering", "decimal").unwrap();
    let mut chosen = change(&legal);
    let other = change(&decimal.numbering_style());
    if other.edits.len() > chosen.edits.len() {
        chosen = other;
        *fields = decimal;
    }
    tidy_indentation(&parse(&source), &mut chosen);
    let source = chosen.apply(&source);
    let follow = |change: &commands::Change, positions: &mut Positions, starts: &mut [usize]| {
        comments::relocate(positions, leading, change);
        for start in starts {
            // From the end of the line before, which stays one.
            *start = change.relocate(*start + leading - 1) + 1 - leading;
        }
    };
    follow(&chosen, positions, starts);
    let (_, documents) = apart(&source, starts);
    let document = parse(&source);
    let style = fields.numbering_style();
    let mut numbers = document.clause_numbers(&style);
    let shown = document_clause_numbers(&documents, &style);
    for (number, (_, shown)) in numbers.iter_mut().zip(shown) {
        number.display = shown.display;
    }
    let references = commands::follow_references(&document, &numbers);
    follow(&references, positions, starts);
    references.apply(&source)
}

/// Numbers that became `#.` are shorter. Move what stands under them along.
fn tidy_indentation(document: &folio_format::Document, change: &mut commands::Change) {
    let source = document.source();
    let shorter: HashMap<_, _> = change
        .edits
        .iter()
        .filter(|(range, text)| text == "#." && range.len() > text.len())
        .map(|(range, text)| (range.start, range.len() - text.len()))
        .collect();
    let mut spare = std::collections::BTreeMap::<usize, usize>::new();
    for clause in document.clauses() {
        let mut parts = clause.node.children();
        let Some(&width) = parts
            .find(|node| node.kind() == folio_format::Kind::LiteralNumber)
            .and_then(|number| shorter.get(&number.span().start))
        else {
            continue;
        };
        let span = clause.node.span();
        for (at, _) in source[span.clone()].match_indices('\n') {
            let line = span.start + at + 1;
            if line < span.end {
                *spare.entry(line).or_default() += width;
            }
        }
    }
    for (line, width) in spare {
        let spaces = source[line..].len() - source[line..].trim_start_matches(' ').len();
        let end = line + width.min(spaces);
        change.edits.push((line..end, String::new()));
    }
    change.edits.sort_by_key(|(range, _)| range.start);
}

struct RelatedXml {
    content: Xml,
    relationships: Option<Xml>,
}

struct Related<'a> {
    path: &'a str,
    document: Document<'a>,
    relationships: Option<Document<'a>>,
}

impl RelatedXml {
    fn read(archive: &mut Archive<'_>, path: &str) -> Result<Self, DocxError> {
        Ok(Self {
            content: Xml::required(archive, path)?,
            relationships: Xml::read(archive, &package::relationship_path(path))?,
        })
    }

    fn parse(&self) -> Result<Related<'_>, DocxError> {
        let relationships = self.relationships.as_ref().map(Xml::parse).transpose()?;
        Ok(Related {
            path: self.content.path(),
            document: self.content.parse()?,
            relationships,
        })
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum NoteKind {
    Footnote,
    Endnote,
}

/// Which of the notes, and its identifier among them.
type NoteKey<'a> = (NoteKind, &'a str);

/// How a run looks, before its own properties say otherwise.
#[derive(Clone, Copy, Default)]
struct Look<'a> {
    style: folio_format::TextStyle,
    caps: bool,
    small_caps: bool,
    hidden: bool,
    symbols: Option<&'a str>,
    /// In half points; zero until something says it.
    size: u32,
    font: Option<&'a str>,
    /// None is the colour of text that says no colour.
    color: Option<TextColor>,
    /// Behind it: highlighting, or else shading.
    fill: Option<TextColor>,
    shade: Option<TextColor>,
    language: Option<&'a str>,
    /// Its spelling is not checked.
    unchecked: bool,
}

impl Look<'_> {
    /// Word writes text of 10 points where a file gives no size.
    fn shown_size(&self) -> u32 {
        if self.size == 0 { 20 } else { self.size }
    }

    fn font_of(&self) -> Option<PageFont> {
        self.font.and_then(page_font)
    }
}

/// One paragraph, as its styles describe it.
struct Paragraph<'a> {
    style: ParagraphStyle,
    style_id: Option<&'a str>,
    properties: Vec<XmlNode<'a>>,
    look: Look<'a>,
    form: Form,
    /// The list it is an item of, and how deep.
    list: Option<(&'a str, usize)>,
    /// Nothing in it shows.
    empty: bool,
}

enum Block<'a> {
    Paragraph(Vec<XmlNode<'a>>, Box<Paragraph<'a>>),
    Table(XmlNode<'a>),
    Contents,
    /// Where a section starts, by its number, and whether that is on a new page.
    Section(usize, bool),
}

/// The paper of a section and its margins, in points.
#[derive(Clone, Copy, Default)]
struct Sheet {
    width: f32,
    height: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

/// What a paragraph is made of.
enum Part {
    Line(Vec<Inline>),
    /// A picture, a page break or what else has lines of its own, with the comments on it.
    Object(Inline, Vec<Inline>, Vec<Inline>),
}

/// A line of a paragraph that is about to be written.
struct Written<'a, 'l> {
    style: ParagraphStyle,
    heading: Option<usize>,
    level: usize,
    /// The bullet or the number before it.
    marker: &'l str,
    /// Where Word counted that number, in which format.
    automatic: Option<Option<&'a str>>,
    label: Option<&'l str>,
    form: &'l Form,
    /// Which of the entries it is.
    at: Option<usize>,
    /// Whether the paragraph starts and ends with it.
    ends: (bool, bool),
}

struct Importer<'a, 'archive> {
    archive: Archive<'archive>,
    content_types: ContentTypes<'a>,
    part: String,
    rels: Relationships<'a>,
    numbering: Numbering<'a>,
    styles: HashMap<&'a str, XmlNode<'a>>,
    bookmarks: Bookmarks<'a>,
    /// The paragraphs of tables of contents, and which of them start one.
    contents: HashMap<XmlNode<'a>, bool>,
    contents_line: String,
    notes: HashMap<NoteKey<'a>, XmlNode<'a>>,
    note_parts: HashMap<NoteKind, (String, Relationships<'a>)>,
    /// The notes read so far. An empty one is none.
    read_notes: HashMap<NoteKey<'a>, Option<Inline>>,
    default_style: Option<&'a str>,
    default_spacing: Option<XmlNode<'a>>,
    /// The look of text before any style.
    defaults: Look<'a>,
    theme: Theme<'a>,
    palette: Palette,
    /// The look the paragraph gives its runs.
    base: Look<'a>,
    /// Folio wrote the file.
    own: bool,
    /// The file wants the space below a paragraph and that above the next one, not the larger.
    adds_spaces: bool,
    languages: Languages,
    /// The file says how its text looks where nothing beside it does.
    has_styles: bool,
    /// How most of the document looks, once that is known.
    house: House,
    /// What the document has, from the top.
    entries: Vec<Entry>,
    /// How many of them were read.
    at: usize,
    is_gathering: bool,
    /// The room above the next line that no empty line of Folio takes, in points.
    extra: f32,
    sections: Vec<XmlNode<'a>>,
    sheet: Sheet,
    /// How wide the text is, in points.
    room: f32,
    running: Running<'a>,
    starts: Starts,
    /// A header or a footer is being read.
    in_edges: bool,
    /// In how many headers and texts in boxes this is.
    holding: usize,
    /// Whether a cell of a table is being read.
    in_cell: bool,
    boxes: usize,
    /// The colour of text that says none, in a shape.
    ink: Option<TextColor>,
    /// The colour behind the text.
    ground: Option<TextColor>,
    /// The colour behind the lines of the box that is being read.
    behind: Option<TextColor>,
    in_box: bool,
    /// What the style of a table says of the paragraphs in a cell, and of their text.
    table_forms: Vec<XmlNode<'a>>,
    table_looks: Vec<XmlNode<'a>>,
    /// Numbered lists that are clauses, although Word styles some as headings.
    clause_lists: HashSet<usize>,
    /// Where Word counted a number, and in which format.
    automatic: HashMap<usize, Option<&'a str>>,
    assets: Vec<(String, Vec<u8>)>,
    image_paths: ImagePaths,
    losses: Losses,
    blocks: Blocks,
    paragraph_count: usize,
    table_count: usize,
    title: Option<String>,
    repeated_bytes: usize,
    collect_comments: bool,
    comment_positions: Positions,
}

#[derive(Default)]
struct Blocks {
    lines: String,
    /// The items that are open, outermost first.
    columns: Vec<Column>,
}

struct Column {
    /// Where the text of the item starts, and how far in Word it does.
    at: usize,
    indentation: usize,
    /// The list it belongs to, and how deep in it.
    list: Option<(usize, usize)>,
}

impl Blocks {
    fn column(&self, level: usize) -> usize {
        level
            .checked_sub(1)
            .and_then(|level| self.columns.get(level))
            .map_or(0, |column| column.at)
    }

    /// How many open items hold text that starts `indentation` twips in.
    fn enclosing(&self, indentation: usize) -> usize {
        const TOLERANCE: usize = 60;
        self.columns
            .iter()
            .take_while(|column| indentation > 0 && column.indentation <= indentation + TOLERANCE)
            .count()
    }

    /// Where an item of `list` stands at `level`, while the list is open.
    fn place(&self, list: usize, level: usize) -> Option<usize> {
        self.columns.iter().enumerate().find_map(|(at, column)| {
            let (other, first) = column.list?;
            (other == list).then(|| (at + level).saturating_sub(first))
        })
    }

    /// How deep a block must stand so that its open lists can go on after it.
    fn required(&self, upcoming: &[(usize, usize)], own: Option<usize>) -> usize {
        upcoming
            .iter()
            .filter(|(list, _)| Some(*list) != own)
            .filter_map(|&(list, level)| self.place(list, level))
            .max()
            .unwrap_or(0)
    }

    fn push(&mut self, level: usize, marker: &str, body: &str) -> Result<(), DocxError> {
        let level = level.min(self.columns.len());
        let column = self.column(level);
        if column + marker.len() > MAX_INDENT_BYTES
            || self.lines.len() + column + marker.len() + body.len() + 2 > MAX_SOURCE_BYTES
        {
            return Err(SOURCE_LIMIT);
        }
        self.columns.truncate(level);
        self.lines.push_str(&" ".repeat(column));
        self.lines.push_str(marker);
        self.lines.push_str(body);
        self.lines.push('\n');
        let ends_item = !body.starts_with("```")
            && body.split('\n').enumerate().any(|(index, line)| {
                (index != 0 || marker.is_empty()) && line.trim_matches([' ', '\t']).is_empty()
            });
        if ends_item {
            self.columns.clear();
        } else if !marker.is_empty() {
            self.columns.push(Column {
                at: column + marker.len(),
                indentation: 0,
                list: None,
            });
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ParagraphStyle {
    Normal,
    Title,
    Heading(usize),
    Quote,
    Code,
    Other,
}

impl<'a> Importer<'a, '_> {
    fn charge_repeated_text(&mut self, bytes: usize) -> Result<(), DocxError> {
        self.repeated_bytes += bytes;
        if self.repeated_bytes > MAX_REPEATED_BYTES {
            return Err(SOURCE_LIMIT);
        }
        Ok(())
    }

    fn review_losses(&mut self, roots: &[XmlNode<'a>], has_comments: bool) -> TrackedChanges {
        let mut changes = TrackedChanges::default();
        let mut moved_from = 0;
        let mut moved_to = 0;
        let mut references = HashSet::new();
        for node in roots
            .iter()
            .flat_map(|root| root.descendants())
            .filter(|&node| word(node))
        {
            let before = changes.count + moved_from + moved_to;
            match node.tag_name().name() {
                "ins" | "del" | "rPrChange" | "pPrChange" | "tblPrChange" | "trPrChange"
                | "tcPrChange" | "sectPrChange" | "tblGridChange" | "cellIns" | "cellDel"
                | "cellMerge" | "numberingChange" | "tblPrExChange" => changes.count += 1,
                "moveFrom" => moved_from += 1,
                "moveTo" => moved_to += 1,
                "commentRangeStart" | "commentRangeEnd" | "commentReference" if !has_comments => {
                    if let Some(id) = attr(node, "id") {
                        references.insert(id);
                    }
                }
                _ => {}
            }
            if changes.count + moved_from + moved_to != before
                && let Some(author) = attr(node, "author").map(str::trim)
                && !author.is_empty()
                && !changes.authors.iter().any(|other| other == author)
            {
                changes.authors.push(author.to_owned());
            }
        }
        changes.count += moved_from.max(moved_to);
        if !references.is_empty() {
            let count = references.len();
            self.losses
                .add(&LossLocation::Document, LossKind::DroppedComments(count));
        }
        changes
    }

    /// What the page setup says of the look of the document.
    fn settle(&self) -> Result<(Fields, House), DocxError> {
        match self.own {
            true => House::of_styles(&self.entries, |style, role, depth| {
                let style = self
                    .styles
                    .iter()
                    .find_map(|(&id, _)| (id == style).then_some(id));
                let Some(style) = style else { return Ok(None) };
                let described = self.describe_as(None, Some(style))?;
                Ok::<_, DocxError>(Some(Line {
                    role,
                    depth,
                    text: self.text_look(&described.look),
                    is_bold: described.look.style.bold,
                    form: described.form,
                    length: 1,
                }))
            }),
            false => Ok(House::of(&self.entries)),
        }
    }

    /// Makes ready for the second reading.
    fn start_again(&mut self, entries: Vec<Entry>) {
        self.entries = entries;
        self.is_gathering = false;
        self.at = 0;
        self.extra = 0.;
        self.losses = Losses::default();
        self.blocks = Blocks::default();
        self.starts = Starts::default();
        self.automatic.clear();
        self.read_notes.clear();
        self.clause_lists.clear();
        self.comment_positions = Positions::new();
        self.title = None;
        self.repeated_bytes = 0;
        (self.paragraph_count, self.table_count) = (0, 0);
    }

    /// Counts what comes next in the document, and says which of the entries it is. What a header
    /// or a box holds is none of them.
    fn enter(&mut self, entry: Entry) -> Option<usize> {
        if self.holding > 0 {
            return None;
        }
        let at = self.at;
        self.at += 1;
        if self.is_gathering {
            self.entries.push(entry);
        }
        (at < self.entries.len()).then_some(at)
    }

    /// The lines of what stands apart from the text, in this room.
    fn held(
        &mut self,
        root: XmlNode<'a>,
        room: f32,
        behind: Option<TextColor>,
    ) -> Result<String, DocxError> {
        if self.holding == 8 {
            self.losses
                .add(&LossLocation::Document, LossKind::NestingLimit);
            return Ok(String::new());
        }
        let blocks = std::mem::take(&mut self.blocks);
        let saved = (
            self.base,
            self.ground.take(),
            std::mem::take(&mut self.extra),
            std::mem::replace(&mut self.room, room),
            std::mem::replace(&mut self.collect_comments, false),
            std::mem::take(&mut self.table_forms),
            std::mem::take(&mut self.table_looks),
            std::mem::replace(&mut self.behind, behind),
        );
        self.holding += 1;
        let result = self.body(root);
        self.holding -= 1;
        (
            self.base,
            self.ground,
            self.extra,
            self.room,
            self.collect_comments,
            self.table_forms,
            self.table_looks,
            self.behind,
        ) = saved;
        let lines = std::mem::replace(&mut self.blocks, blocks).lines;
        result?;
        Ok(lines.trim_end_matches('\n').to_owned())
    }

    fn body(&mut self, root: XmlNode<'a>) -> Result<(), DocxError> {
        let mut blocks = self.blocks_of(root)?;
        if named(root, "body") {
            // Folio's own files say what is a title.
            if !self.own {
                self.titles(&mut blocks)?;
            }
            self.survey(&blocks);
        }
        // Word has a line after a table that ends a cell.
        if named(root, "tc")
            && let [.., Block::Table(_), Block::Paragraph(nodes, _)] = blocks.as_slice()
            && !nodes.iter().any(|&node| shows(node))
        {
            blocks.pop();
        }
        close_up(&mut blocks, self.adds_spaces);
        // For each block, the open lists that go on after it, and how deep.
        let mut upcoming = Vec::<(usize, usize)>::new();
        let mut plan = Vec::with_capacity(blocks.len());
        for block in blocks.into_iter().rev() {
            let lists = upcoming.clone();
            match &block {
                Block::Paragraph(_, paragraph) => {
                    if self.is_heading(paragraph) {
                        upcoming.clear();
                    } else if let Some((id, level)) = paragraph.list
                        && let Some(list) = self.numbering.counter(id)
                    {
                        upcoming.retain(|(other, _)| *other != list);
                        if level > 0 {
                            upcoming.push((list, level));
                            // The nearest few are enough, and bound the work.
                            if upcoming.len() > 4 {
                                upcoming.remove(0);
                            }
                        }
                    }
                }
                Block::Table(_) | Block::Section(_, false) => {}
                Block::Contents | Block::Section(_, true) => upcoming.clear(),
            }
            plan.push((block, lists));
        }
        for (block, upcoming) in plan.into_iter().rev() {
            match block {
                Block::Paragraph(nodes, paragraph) => {
                    self.paragraph(&nodes, *paragraph, &upcoming)?;
                }
                Block::Table(node) => {
                    self.table_count += 1;
                    self.enter(Entry::Other);
                    self.extra = 0.;
                    match self.box_of_table(node)? {
                        Some(content) => self.boxed(node, content, &upcoming)?,
                        None => self.table(node, &upcoming)?,
                    }
                }
                Block::Contents => {
                    self.paragraph_count += 1;
                    self.enter(Entry::Other);
                    self.blocks.push(0, "", &self.contents_line)?;
                }
                Block::Section(index, on_new_page) => {
                    if index > 0 && on_new_page {
                        self.enter(Entry::Other);
                        self.extra = 0.;
                    }
                    self.section(index, on_new_page)?;
                }
            }
        }
        Ok(())
    }

    /// The paragraphs, tables and page breaks of `root`, in order.
    fn blocks_of(&self, root: XmlNode<'a>) -> Result<Vec<Block<'a>>, DocxError> {
        let sections = &self.sections;
        let mut nodes = Vec::new();
        self.block_nodes(root, &mut nodes);
        let mut blocks = Vec::new();
        if named(root, "body") {
            blocks.push(Block::Section(0, true));
        }
        let mut pending = Vec::new();
        for node in nodes {
            if let Some(&first) = self.contents.get(&node) {
                if !pending.iter().all(|&node| deleted_paragraph(node)) {
                    self.finish_paragraph(&mut pending, &mut blocks)?;
                }
                pending.clear();
                if first {
                    blocks.push(Block::Contents);
                }
                continue;
            }
            if is_box_edge(node) && !shows(node) {
                if !pending.iter().all(|&node| deleted_paragraph(node)) {
                    self.finish_paragraph(&mut pending, &mut blocks)?;
                }
                pending.clear();
                continue;
            }
            let paragraph = named(node, "p");
            if paragraph && code_continuation(node) && deleted_paragraph(node) {
                continue;
            }
            if pending.last().is_some_and(|&last| {
                !paragraph || (!deleted_mark(last) && !code_continuation(node))
            }) {
                // Before a table there is no next paragraph to join.
                if paragraph || !pending.iter().all(|&node| deleted_paragraph(node)) {
                    self.finish_paragraph(&mut pending, &mut blocks)?;
                }
                pending.clear();
            }
            if !paragraph {
                blocks.push(Block::Table(node));
                continue;
            }
            pending.push(node);
            if let Some(section) = child(node, "pPr").and_then(|props| child(props, "sectPr"))
                && !deleted_mark(node)
            {
                let next = sections.partition_point(|p| p.range().start <= section.range().start);
                // One that only holds the section is no line of the text.
                if is_holder(node) {
                    pending.clear();
                } else {
                    self.finish_paragraph(&mut pending, &mut blocks)?;
                }
                // The following section's type controls how that section starts.
                if let Some(&following) = sections.get(next) {
                    let kind = value(following, "type").unwrap_or("nextPage");
                    let on_new_page = matches!(kind, "nextPage" | "evenPage" | "oddPage")
                        || page_size(following) != page_size(section);
                    blocks.push(Block::Section(next, on_new_page));
                }
            }
        }
        let is_last_holder = matches!(blocks.last(), Some(Block::Table(_)))
            && matches!(pending[..], [node] if is_holder(node));
        if !is_last_holder && !pending.iter().all(|&node| deleted_paragraph(node)) {
            self.finish_paragraph(&mut pending, &mut blocks)?;
        }
        Ok(blocks)
    }

    fn finish_paragraph(
        &self,
        pending: &mut Vec<XmlNode<'a>>,
        blocks: &mut Vec<Block<'a>>,
    ) -> Result<(), DocxError> {
        let nodes = std::mem::take(pending);
        let mut paragraph = self.describe(*nodes.last().unwrap())?;
        // Folio wrote what an empty heading of its own is.
        paragraph.empty = paragraph.list.is_none()
            && !(self.own && self.is_heading(&paragraph))
            && !nodes.iter().any(|&node| shows(node));
        blocks.push(Block::Paragraph(nodes, Box::new(paragraph)));
        Ok(())
    }

    /// Many people make a title by enlarging its text, and some write sentences
    /// in a heading style that looks like the rest. What it looks like decides.
    fn titles(&self, blocks: &mut [Block<'a>]) -> Result<(), DocxError> {
        const LONGEST: usize = 120;
        struct Line {
            block: usize,
            length: usize,
            size: u32,
            bold: bool,
        }
        let mut lines = Vec::new();
        let mut sizes = HashMap::<u32, usize>::new();
        for (block, content) in blocks.iter().enumerate() {
            let Block::Paragraph(nodes, paragraph) = content else {
                continue;
            };
            let mut line = Line {
                block,
                length: 0,
                size: u32::MAX,
                bold: true,
            };
            for run in nodes
                .iter()
                .flat_map(|node| node.descendants())
                .filter(|&node| named(node, "r") && accepted(node))
            {
                let length: usize = children(run, "t")
                    .filter_map(|text| text.text())
                    .map(|text| text.trim().chars().count())
                    .sum();
                if length > 0 {
                    let look = self.run_look(run, paragraph.look)?;
                    line.length += length;
                    line.size = line.size.min(look.shown_size());
                    line.bold &= look.style.bold;
                    *sizes.entry(look.shown_size()).or_default() += length;
                }
            }
            // A line set out with tabs is a row of a form.
            let row = nodes
                .iter()
                .flat_map(|node| node.descendants())
                .any(|node| named(node, "tab") && node.parent().is_some_and(|run| named(run, "r")));
            if line.length > 0 && paragraph.list.is_none() && !row {
                lines.push(line);
            }
        }
        let Some((&body, _)) = sizes.iter().max_by_key(|&(&size, &length)| (length, size)) else {
            return Ok(());
        };
        let mut titles = Vec::new();
        for line in lines {
            let Block::Paragraph(nodes, paragraph) = &mut blocks[line.block] else {
                unreachable!();
            };
            let large = line.size * 5 >= body * 6;
            let sentence = nodes.iter().any(|&node| sentence(node));
            match paragraph.style {
                ParagraphStyle::Heading(_) if sentence && !large && !line.bold => {
                    paragraph.style = ParagraphStyle::Normal;
                }
                ParagraphStyle::Normal | ParagraphStyle::Other
                    if large && !sentence && line.length <= LONGEST =>
                {
                    titles.push((line.block, line.size));
                }
                _ => {}
            }
        }
        // The largest is the title, the next its parts.
        let mut ranks: Vec<_> = titles.iter().map(|&(_, size)| size).collect();
        ranks.sort_unstable_by(|a, b| b.cmp(a));
        ranks.dedup();
        for (block, size) in titles {
            if let Block::Paragraph(_, paragraph) = &mut blocks[block] {
                let rank = ranks.iter().position(|&other| other == size).unwrap();
                paragraph.style = ParagraphStyle::Heading((rank + 1).min(3));
            }
        }
        Ok(())
    }

    /// Tell numbered clauses from numbered headings. Word's heading styles
    /// serve for both: a contract numbers its sentences with them. A file of
    /// Folio says which is which.
    fn survey(&mut self, blocks: &[Block<'a>]) {
        if self.own {
            return;
        }
        #[derive(Default)]
        struct Outline {
            headings: usize,
            deeper: usize,
            sentences: usize,
            clauses: bool,
        }
        let mut outlines = HashMap::<usize, Outline>::new();
        for block in blocks {
            let Block::Paragraph(nodes, paragraph) = block else {
                continue;
            };
            let Some((id, level)) = paragraph.list else {
                continue;
            };
            let Some(list) = self.numbering.counter(id) else {
                continue;
            };
            let outline = outlines.entry(list).or_default();
            if matches!(paragraph.style, ParagraphStyle::Heading(_)) {
                outline.headings += 1;
                if level > 0 {
                    outline.deeper += 1;
                    outline.sentences += usize::from(nodes.iter().any(|&node| sentence(node)));
                }
            } else if level > 0 && !self.numbering.is_bullet(id, level) {
                outline.clauses = true;
            }
        }
        for (list, outline) in outlines {
            if outline.headings == 0 {
                continue;
            }
            if outline.clauses || outline.sentences * 2 > outline.deeper {
                self.clause_lists.insert(list);
            }
        }
    }

    fn heading_level(&self, paragraph: &Paragraph<'a>) -> Option<usize> {
        self.is_heading(paragraph).then_some(match paragraph.style {
            ParagraphStyle::Heading(level) => level,
            _ => 1,
        })
    }

    fn is_heading(&self, paragraph: &Paragraph<'a>) -> bool {
        matches!(
            paragraph.style,
            ParagraphStyle::Heading(_) | ParagraphStyle::Title
        ) && !paragraph
            .list
            .and_then(|(id, _)| self.numbering.counter(id))
            .is_some_and(|list| self.clause_lists.contains(&list))
    }

    fn block_nodes(&self, root: XmlNode<'a>, nodes: &mut Vec<XmlNode<'a>>) {
        // Iteration avoids stack growth on arbitrarily nested Word containers.
        let mut stack: Vec<_> = root.children().rev().collect();
        while let Some(node) = stack.pop() {
            if !node.is_element() || discarded(node) || inactive_alternate(node) {
                continue;
            }
            if named(node, "p") || named(node, "tbl") {
                nodes.push(node);
            } else if named(node, "sdt") {
                if let Some(content) = child(node, "sdtContent") {
                    stack.extend(content.children().rev());
                }
            } else if !named(node, "sectPr") {
                stack.extend(node.children().rev());
            }
        }
    }

    /// Take the look of a paragraph that is written with others.
    fn start_look(&mut self, paragraph: XmlNode<'a>) -> Result<(), DocxError> {
        self.base = self.describe(paragraph)?.look;
        Ok(())
    }

    /// The look of a text, with everything said that the file says.
    fn text_look(&self, look: &Look<'_>) -> TextLook {
        if look.style.code {
            return TextLook::default();
        }
        let usual = || match look.shade.or(self.ground).is_some_and(turns_white) {
            true => TextColor::from_rgb([255; 3]),
            false => TextColor::Black,
        };
        let size = match (look.size, self.has_styles) {
            (0, false) => None,
            _ => TextSize::new((look.shown_size() as f32 / 2.).clamp(6., 72.)),
        };
        // Word has this font where a file gives none.
        let font = look.font_of();
        TextLook {
            color: Some(look.color.or(self.ink).unwrap_or_else(usual)),
            font: font.or(self.has_styles.then_some(PageFont::TimesNewRoman)),
            size,
            fill: look.fill,
            small_caps: look.small_caps,
            language: self.languages.of(look.language, look.unchecked),
            bold: None,
        }
    }

    fn describe(&self, paragraph: XmlNode<'a>) -> Result<Paragraph<'a>, DocxError> {
        let direct = child(paragraph, "pPr");
        self.describe_as(direct, direct.and_then(|own| value(own, "pStyle")))
    }

    /// How a paragraph with this style is that says this itself.
    fn describe_as(
        &self,
        direct: Option<XmlNode<'a>>,
        style_id: Option<&'a str>,
    ) -> Result<Paragraph<'a>, DocxError> {
        let mut properties: Vec<_> = direct.into_iter().collect();
        let mut style = style_id.map_or(ParagraphStyle::Normal, classify);
        let chain = self.style_chain(style_id.or(self.default_style))?;
        for &definition in &chain {
            if matches!(style, ParagraphStyle::Normal | ParagraphStyle::Other) {
                let by_id = attr(definition, "styleId").map_or(ParagraphStyle::Other, classify);
                let by_name = value(definition, "name").map_or(ParagraphStyle::Other, classify);
                style = if by_id == ParagraphStyle::Other {
                    by_name
                } else {
                    by_id
                };
            }
            properties.extend(child(definition, "pPr"));
        }
        if style != ParagraphStyle::Title
            && style_id != Some(crate::export::CLAUSE_TITLE)
            && let Some(outline) =
                property(&properties, "outlineLvl").and_then(|node| attr(node, "val"))
            && let Ok(level) = outline.parse::<usize>()
        {
            style = match level {
                0..=5 => ParagraphStyle::Heading(level + 1),
                6..=8 => ParagraphStyle::Heading(6),
                _ => ParagraphStyle::Normal,
            };
        }
        let list = properties
            .iter()
            .filter_map(|&node| child(node, "numPr"))
            .find_map(|node| value(node, "numId"))
            .filter(|id| *id != "0")
            .map(|id| {
                let level = direct
                    .and_then(|props| child(props, "numPr"))
                    .and_then(|numbering| value(numbering, "ilvl"))
                    .and_then(|index| index.parse().ok())
                    .or_else(|| {
                        chain.iter().find_map(|&definition| {
                            self.numbering
                                .style_level(id, attr(definition, "styleId")?)
                                .or_else(|| {
                                    let numbering = child(child(definition, "pPr")?, "numPr")?;
                                    value(numbering, "ilvl")?.parse().ok()
                                })
                        })
                    });
                (id, level.unwrap_or(0))
            });
        // What a list says of its items goes before what the style says that names the list.
        let mut sources = properties.clone();
        if let Some((id, level)) = list
            && let Some(own) = self.numbering.properties(id, level)
        {
            let of_list = |node: &XmlNode<'a>| {
                child(*node, "numPr").is_some_and(|node| value(node, "numId").is_some())
            };
            let place = sources.iter().position(of_list);
            sources.insert(place.map_or(0, |place| place + 1), own);
        }
        sources.extend(self.table_forms.iter().copied());
        sources.extend(self.default_spacing);
        let mut form = Form::of(&sources);
        if form.leading == Leading::Unsaid && self.has_styles {
            form.leading = Leading::Times(1.);
        }
        let mut look = self.defaults;
        for &properties in self.table_looks.iter().rev() {
            run_look(properties, self.theme, &mut look);
        }
        for definition in chain.iter().rev() {
            if let Some(properties) = child(*definition, "rPr") {
                run_look(properties, self.theme, &mut look);
            }
        }
        Ok(Paragraph {
            style,
            style_id: style_id.or(self.default_style),
            properties,
            look,
            form,
            list,
            empty: false,
        })
    }

    fn style_chain(&self, mut id: Option<&'a str>) -> Result<Vec<XmlNode<'a>>, DocxError> {
        let mut visited = HashSet::new();
        let mut styles = Vec::new();
        while let Some(next) = id.filter(|id| visited.insert(*id)) {
            let Some(&style) = self.styles.get(next) else {
                break;
            };
            if styles.len() == 128 {
                return Err(DocxError::Package(PackageError::StyleNestingLimit));
            }
            styles.push(style);
            id = value(style, "basedOn");
        }
        Ok(styles)
    }

    fn paragraph(
        &mut self,
        nodes: &[XmlNode<'a>],
        described: Paragraph<'a>,
        upcoming: &[(usize, usize)],
    ) -> Result<(), DocxError> {
        self.paragraph_count += 1;
        let location = LossLocation::Paragraph(self.paragraph_count);
        let heading_level = self.heading_level(&described);
        let heading = heading_level.is_some();
        let Paragraph {
            mut style,
            style_id,
            properties,
            look,
            mut form,
            list,
            empty,
        } = described;
        let list = list.map(|(id, level)| (id, level, self.numbering.counter(id)));
        let counter = list.and_then(|(.., counter)| counter);
        let own_depth = style_id
            .filter(|_| self.own)
            .and_then(|style| match style {
                crate::export::CLAUSE_TITLE => Some(0),
                // The last one is for those that are deeper too.
                _ => style
                    .strip_prefix("FolioItem")?
                    .parse::<usize>()
                    .ok()?
                    .checked_sub(1),
            })
            .filter(|depth| *depth < 5);
        let required = self.blocks.required(upcoming, counter);
        if empty && !property(&properties, "pageBreakBefore").is_some_and(enabled) {
            return self.blank(*nodes.last().unwrap(), look, &form, required > 0);
        }
        if matches!(style, ParagraphStyle::Heading(_)) && !heading {
            style = ParagraphStyle::Normal;
        }
        self.base = look;
        self.ground = form.fill.or(self.behind);
        if matches!(style, ParagraphStyle::Quote | ParagraphStyle::Code) {
            // Folio has its own look for these.
            self.base.style = Default::default();
        }
        let mut items = Vec::new();
        for (index, &node) in nodes.iter().enumerate() {
            if code_continuation(node)
                && !nodes[..index].iter().all(|&node| deleted_paragraph(node))
            {
                items.push(Inline::Break);
            }
            self.inline(node, &location, &mut items, 0)?;
        }
        self.ground = self.behind;
        let mut items = self.resolve_fields(items, &location)?;
        if !empty
            && list.is_none()
            && nodes.iter().any(|&node| hidden_text(node))
            && items.iter().all(|item| matches!(item, Inline::Comment(_)))
        {
            return Ok(());
        }
        let mut label = nodes
            .iter()
            .find_map(|node| self.bookmarks.targets.get(node).cloned());
        let page_before = property(&properties, "pageBreakBefore").is_some_and(enabled);
        if style == ParagraphStyle::Title && self.title.is_none() && self.holding == 0 {
            let title = text::plain(&items);
            self.title = Some(title).filter(|title| !title.trim().is_empty());
        }
        let twips = |points: f32| (points.max(0.) * 20.).round() as usize;
        // The indentation of a quote is only its look.
        let is_quote = style == ParagraphStyle::Quote;
        let has_own =
            child(*nodes.last().unwrap(), "pPr").is_some_and(|own| child(own, "ind").is_some());
        let mut left = twips(form.left);
        if is_quote && !has_own {
            left = 0;
        }
        // Where the number or bullet of an item stands.
        let marker = twips(form.left + form.first.min(0.));
        let mut bullet = false;
        let mut number = None;
        let mut automatic = None;
        let mut unrecognized_number = None;
        if let Some((id, list_level, _)) = list {
            match self.numbering.next(id, list_level) {
                Some(Marker::Bullet) => bullet = true,
                Some(Marker::Number { text, format }) if literal_number(&text) => {
                    number = Some(text);
                    automatic = Some(Some(format));
                }
                Some(Marker::Number { text, .. }) if !text.is_empty() => {
                    self.losses.add(&location, LossKind::ListNumberAsText);
                    unrecognized_number = Some(text);
                }
                Some(Marker::Number { .. }) => {}
                None => self.losses.add(&location, LossKind::ListNumberOmitted),
            }
        }
        let mut level = match list {
            Some(_) if heading => 0,
            Some((_, list_level, _)) if bullet || number.is_some() => {
                if left == 0 {
                    left = list_level * crate::export::INDENT as usize
                        + crate::export::HANGING as usize;
                }
                counter
                    .and_then(|counter| self.blocks.place(counter, list_level))
                    .unwrap_or_else(|| self.blocks.enclosing(marker).max(required))
            }
            _ => self.blocks.enclosing(left).max(required),
        };
        if number.is_none()
            && property(&properties, "tabs").is_some()
            // Folio says of its own numbers that they are ones.
            && (!self.own
                || has_style(nodes, crate::export::AUTOMATIC_NUMBER)
                || has_style(nodes, crate::export::TYPED_NUMBER))
            && let Some(label) = tab_number(&mut items, self.own)
        {
            number = Some(label);
            if has_style(nodes, crate::export::AUTOMATIC_NUMBER) {
                automatic = Some(None);
            }
            if !bullet {
                level = self.blocks.enclosing(marker).max(required);
            }
        }
        // The style of an item of Folio says how deep it is.
        if let Some(depth) = own_depth.filter(|_| bullet || number.is_some()) {
            level = depth.min(self.blocks.columns.len());
        }
        if self.own && number.is_some() {
            // The first one is where the words start after the number.
            let first = form.tabs.iter().position(|(at, _)| *at >= form.left - 0.5);
            first.map(|first| form.tabs.remove(first));
        }
        if list.is_none() && number.is_none() && !heading && typed_bullet(&mut items) {
            bullet = true;
            level = self.blocks.enclosing(marker).max(required);
        }
        if let Some(label) = unrecognized_number {
            self.charge_repeated_text(label.len())?;
            let gap = match items.first() {
                Some(Inline::Text(..) | Inline::Link(..)) => " ",
                _ => "",
            };
            let mut look = self.base;
            look.style.look = self.text_look(&look);
            items.insert(0, Inline::Text(format!("{label}{gap}"), look.style));
        }
        level = level.min(self.blocks.columns.len());
        if page_before {
            self.enter(Entry::Other);
            self.extra = 0.;
            self.page_break(level)?;
        }
        if empty {
            return self.blank(*nodes.last().unwrap(), look, &form, required > 0);
        }

        // What stands apart from the text goes before the line that it stays with.
        let mut has_apart = false;
        let mut kept = Vec::new();
        for item in items {
            match item {
                Inline::Apart(lines, false) => {
                    has_apart = true;
                    self.push_apart(level, &lines, None)?;
                }
                item => kept.push(item),
            }
        }
        let items = kept;
        let is_comment = |item: &Inline| matches!(item, Inline::Comment(_));
        let has_marker = bullet || number.is_some();
        if items.iter().all(is_comment) && !has_marker && heading_level.is_none() {
            let [top, _, bottom, _] = form.lines;
            if let Some(line) = bottom.or(top) {
                self.enter(Entry::Other);
                self.extra = 0.;
                if let Some((_, capture)) = Capture::from_items(&items) {
                    let start = self.blocks.lines.len() + self.blocks.column(level);
                    capture.object(start..start + "[line]".len(), &mut self.comment_positions);
                }
                let usual = CellLine::read("0.5").flatten();
                let line = match self.own && Some(line) == usual {
                    true => "[line]".to_owned(),
                    false => {
                        let line = write_word("border", &CellLine::write(Some(line)));
                        format!("[line] {{{line}}}")
                    }
                };
                return self.blocks.push(level, "", &line);
            }
            if has_apart {
                return self.blank(*nodes.last().unwrap(), look, &form, required > 0);
            }
        }
        let heading = match style {
            ParagraphStyle::Heading(level) => Some(level),
            ParagraphStyle::Title => Some(1),
            _ => None,
        };
        if heading.is_some() && bullet {
            self.losses.add(&location, LossKind::HeadingBulletOmitted);
            bullet = false;
        }
        let has_marker = bullet || number.is_some();
        let mut marker = String::new();
        if bullet {
            marker.push_str("- ");
        }
        if let Some(number) = &number {
            self.charge_repeated_text(number.len())?;
            write!(marker, "{number} ").unwrap();
        }
        let role = match heading {
            Some(level) => Role::Heading(level as u8),
            None if has_marker => Role::Item,
            None => Role::Text,
        };

        let parts = parts(items, has_marker, style == ParagraphStyle::Code);
        let material = |part: &Part| match part {
            Part::Line(items) => !items.iter().all(is_comment),
            Part::Object(..) => true,
        };
        let is_figure = matches!(
            parts
                .iter()
                .filter(|part| material(part))
                .collect::<Vec<_>>()[..],
            [Part::Object(Inline::Image(_), ..)]
        ) && role == Role::Text
            && style != ParagraphStyle::Code;
        let mut figure_label = if is_figure { label.take() } else { None };
        let is_line = |part: &Part| matches!(part, Part::Line(_));
        let (first, last) = (
            parts.iter().position(is_line),
            parts.iter().rposition(is_line),
        );
        let entry = match (first, style) {
            (None, _) | (_, ParagraphStyle::Quote | ParagraphStyle::Code) => {
                let is_text = first.is_some();
                self.enter(if is_text { Entry::Plain } else { Entry::Other })
            }
            _ => {
                let all: Vec<_> = parts
                    .iter()
                    .filter_map(|part| match part {
                        Part::Line(items) => Some(items),
                        Part::Object(..) => None,
                    })
                    .flatten()
                    .cloned()
                    .collect();
                let (text, is_bold, length) = text::whole_look(&all);
                self.enter(Entry::Line(Line {
                    role,
                    depth: level,
                    text,
                    is_bold,
                    form: form.clone(),
                    length,
                }))
            }
        };
        let count = parts.len();
        for (index, part) in parts.into_iter().enumerate() {
            let is_first = first == Some(index);
            let items = match part {
                Part::Object(item, before, after) => {
                    self.object(item, before, after, level, &form, &mut figure_label)?;
                    continue;
                }
                Part::Line(items) => items,
            };
            if items.is_empty() && !is_first && index > 0 {
                // Someone left a line of the paragraph empty.
                let size = self.text_look(&look).size;
                let size = size.map_or(self.house.style.size, TextSize::points);
                let font = look.font_of().unwrap_or(self.house.style.font);
                let mut height = form::empty_height(&form, font, size);
                if index + 1 == count {
                    height += form.below;
                }
                let blank = self.house.blank();
                if level == 0 && role != Role::Item && height >= blank - 2. {
                    self.blocks.push(0, "", "")?;
                    height -= blank;
                }
                self.extra += height;
                continue;
            }
            // Below the first line of an item the others stand in it.
            let is_under = !is_first && role == Role::Item;
            self.line(
                items,
                Written {
                    style,
                    heading: heading.filter(|_| is_first),
                    level: level + usize::from(is_under),
                    marker: if is_first { &marker } else { "" },
                    automatic: automatic.filter(|_| is_first),
                    label: label.as_deref().filter(|_| is_first),
                    form: &form,
                    at: entry,
                    ends: (is_first, last == Some(index)),
                },
                &location,
            )?;
            if is_first
                && role == Role::Item
                && self.blocks.columns.len() == level + 1
                && let Some(column) = self.blocks.columns.last_mut()
            {
                column.list = list.and_then(|(_, level, counter)| Some((counter?, level)));
                // In a file of Folio what is in the item stands at its step.
                column.indentation = match self.own {
                    true => left.min((level + 1) * crate::export::INDENT as usize),
                    false => left,
                };
            }
        }
        Ok(())
    }

    /// An empty line of Word. One that would end a list, or that is lower than any text, is only
    /// room above the next line.
    fn blank(
        &mut self,
        paragraph: XmlNode<'a>,
        mut look: Look<'a>,
        form: &Form,
        in_list: bool,
    ) -> Result<(), DocxError> {
        if let Some(own) = child(paragraph, "pPr").and_then(|own| child(own, "rPr")) {
            run_look(own, self.theme, &mut look);
        }
        let shown = self.text_look(&look);
        let style = &self.house.style;
        let size = shown.size.map_or(style.size, TextSize::points);
        let font = shown.font.unwrap_or(style.font);
        let height = form.above + form::empty_height(form, font, size) + form.below;
        if in_list || height < 7. {
            // The larger of two spaces counts, so that of the line before it goes with this one.
            if self.extra == 0.
                && let Some(Entry::Line(line)) = self.at.checked_sub(1).map(|at| &self.entries[at])
            {
                self.extra = line.form.below;
            }
            self.extra += height;
            return Ok(());
        }
        if self.holding > 0 {
            let blank = self.house.blank();
            self.extra += height;
            if height >= blank - 2. {
                self.blocks.push(0, "", "")?;
                self.extra -= blank;
            }
            return Ok(());
        }
        let at = self.enter(Entry::Blank(height));
        if at.is_none_or(|at| self.house.has(at)) {
            self.blocks.push(0, "", "")?;
        }
        Ok(())
    }

    fn push_apart(
        &mut self,
        level: usize,
        lines: &str,
        align: Option<&str>,
    ) -> Result<(), DocxError> {
        self.charge_repeated_text(lines.len())?;
        let indent = " ".repeat(self.blocks.column(level));
        let mut source = String::with_capacity(lines.len());
        for line in lines.split('\n') {
            // An empty line would end the item that it stands in.
            if line.is_empty() && !indent.is_empty() {
                continue;
            }
            if !source.is_empty() {
                source.push('\n');
                if !line.is_empty() {
                    source.push_str(&indent);
                }
            }
            source.push_str(line);
        }
        if let Some(align) = align
            && source.starts_with("![")
            && source.ends_with('}')
            && !source.contains(" align=")
        {
            source.insert_str(source.len() - 1, &format!(" align={align}"));
        }
        self.blocks.push(level, "", &source)
    }

    /// Something in the text that is no line of words.
    fn object(
        &mut self,
        item: Inline,
        before: Vec<Inline>,
        after: Vec<Inline>,
        level: usize,
        form: &Form,
        label: &mut Option<String>,
    ) -> Result<(), DocxError> {
        let start = self.blocks.lines.len() + self.blocks.column(level);
        let alignment = form
            .alignment
            .filter(|alignment| *alignment != BlockAlignment::Justify)
            .map(BlockAlignment::name);
        self.extra = 0.;
        match item {
            // A header or a box is on one page.
            Inline::Page if self.holding > 0 => return Ok(()),
            Inline::Page => self.page_break(level)?,
            Inline::Apart(lines, _) => self.push_apart(level, &lines, alignment)?,
            Inline::Image(image) => {
                let text::Image {
                    path, crop, align, ..
                } = image;
                let mut figure = format!("![{}]({path})", text::literal(&image.alt));
                let attrs = [
                    image
                        .size
                        .and_then(|(width, _)| figure_percent(width, self.room))
                        .map(|width| format!("width={width}%")),
                    (!crop.is_none()).then(|| format!("crop={crop}")),
                    align
                        .or(alignment)
                        .map(|alignment| format!("align={alignment}")),
                    label.take().map(|label| format!("#{label}")),
                ];
                let attrs: Vec<_> = attrs.into_iter().flatten().collect();
                if !attrs.is_empty() {
                    write!(figure, " {{{}}}", attrs.join(" ")).unwrap();
                }
                self.blocks.push(level, "", &figure)?;
            }
            _ => unreachable!("only these are objects"),
        }
        let end = self.blocks.lines.len() - 1;
        for (items, at) in [(before, start), (after, end)] {
            if let Some((_, capture)) = Capture::from_items(&items) {
                capture.object(at..at, &mut self.comment_positions);
            }
        }
        Ok(())
    }

    fn line(
        &mut self,
        mut items: Vec<Inline>,
        own: Written<'a, '_>,
        location: &LossLocation,
    ) -> Result<(), DocxError> {
        let is_item = own.heading.is_none() && !own.marker.is_empty();
        let context = if own.heading.is_some() {
            Context::Heading
        } else if own.style == ParagraphStyle::Quote && own.marker.is_empty() {
            Context::Quote
        } else if is_item {
            Context::Item
        } else {
            Context::Prose
        };
        let is_code = own.style == ParagraphStyle::Code && own.marker.is_empty();
        let role = match own.heading {
            Some(level) => Role::Heading(level as u8),
            None if is_item => Role::Item,
            None => Role::Text,
        };
        let mut marker = String::new();
        if let Some(heading) = own.heading {
            marker.push_str(&"#".repeat(heading));
            marker.push(' ');
        }
        marker.push_str(own.marker);
        let column = self.blocks.column(own.level);
        if column + marker.len() > MAX_INDENT_BYTES {
            return Err(SOURCE_LIMIT);
        }
        if let Some(format) = own.automatic {
            let number = own.marker.trim_start_matches("- ");
            let at = column + marker.len() - number.len();
            if self.holding == 0 {
                self.automatic.insert(self.blocks.lines.len() + at, format);
            }
        }

        let mut form = own.form.clone();
        if !is_code {
            let mut house = self.house.style;
            let look = self.house.text(role, own.level);
            house.font = look.font.unwrap_or(house.font);
            house.size = look.size.map_or(house.size, TextSize::points);
            if !is_item {
                text::start_at_first_letter(&mut items, house, &mut form, self.room);
            }
            let start = if is_item {
                form.left
            } else {
                form.left + form.first
            };
            items = text::lines_to_write_on(items, house, start, &mut form);
        }

        // ---- What it says beside what the document says ----
        self.languages.correct(&mut items, text::marked);
        let (text, is_bold, length) = text::whole_look(&items);
        let expected = self.house.text(role, own.level);
        let has_group = !is_code && context != Context::Quote && length > 0;
        let extra = std::mem::take(&mut self.extra);
        let mut words = Vec::new();
        if has_group {
            let line = Line {
                role,
                depth: own.level,
                text,
                is_bold,
                form,
                length,
            };
            let has_tabs = text::plain(&items).contains('\t');
            let entries = (&self.entries[..], own.at);
            words = self.house.words(&line, entries, own.ends, extra, has_tabs);
        }
        let mut whole = match has_group {
            true => expected.with(text),
            false => expected,
        };
        if context == Context::Quote {
            whole.color = Some(crate::export::QUOTE);
        }
        text::relative(&mut items, whole);
        if expected.bold == Some(true) && is_bold {
            text::clear_bold(&mut items);
        }

        let indent = " ".repeat(column);
        let captured = Capture::from_items(&items);
        let items = captured.as_ref().map_or(&items, |(clean, _)| clean);
        let mut changes = Changes::default();
        let mut line = if is_code {
            code_block(&text::plain(items), &indent)?
        } else {
            text::source(items, context, &indent, &mut changes)?
        };
        changes.record(&mut self.losses, location);
        if own.label.is_some() && (is_code || context == Context::Quote) {
            self.losses.add(location, LossKind::BlockAttributesOmitted);
        } else if !line.is_empty() || !marker.is_empty() {
            if let Some(label) = own.label {
                words.insert(0, format!("#{label}"));
            }
            if !words.is_empty() {
                if !line.is_empty() {
                    line.push(' ');
                }
                write!(line, "{{{}}}", words.join(" ")).unwrap();
            }
        }

        if let Some((_, capture)) = captured {
            let base = self.blocks.lines.len() + column + marker.len();
            capture.positions(&line, context, base, &mut self.comment_positions);
        }
        if own.heading.is_some() {
            self.blocks
                .push(own.level, "", &format!("{marker}{line}"))?;
        } else {
            self.blocks.push(own.level, &marker, &line)?;
        }
        Ok(())
    }

    fn inline(
        &mut self,
        root: XmlNode<'a>,
        location: &LossLocation,
        out: &mut Vec<Inline>,
        depth: usize,
    ) -> Result<(), DocxError> {
        if depth == 128 {
            self.losses.add(location, LossKind::NestingLimit);
            return Ok(());
        }
        for node in root.children().filter(Node::is_element) {
            if discarded(node) || inactive_alternate(node) {
                continue;
            }
            let name = node.tag_name().name();
            if word(node) {
                match name {
                    "r" => self.run(node, location, out, depth)?,
                    "hyperlink" => {
                        let mut label = Vec::new();
                        self.inline(node, location, &mut label, depth + 1)?;
                        let label = self.resolve_fields(label, location)?;
                        let external = rel_attr(node, "id")
                            .and_then(|id| self.rels.0.get(id))
                            .filter(|rel| {
                                rel.external && rel.kind == "hyperlink" && external_link(rel.target)
                            });
                        let target = external
                            .map(|rel| FieldTarget::External(rel.target))
                            .or_else(|| attr(node, "anchor").map(FieldTarget::Bookmark));
                        let target = target
                            .map(|target| self.link_target(target))
                            .transpose()?
                            .flatten();
                        if let Some(target) = target.filter(|target| !target.contains(['\n', '\r']))
                        {
                            out.extend(self.link(label, target, location));
                        } else {
                            self.losses.add(location, LossKind::UnsupportedLink);
                            out.extend(label);
                        }
                    }
                    "fldSimple" => {
                        let mut items = Vec::new();
                        self.inline(node, location, &mut items, depth + 1)?;
                        let items = self.resolve_fields(items, location)?;
                        out.extend(self.field(
                            attr(node, "instr").unwrap_or(""),
                            items,
                            location,
                        )?);
                    }
                    "sdt" => {
                        if let Some(content) = child(node, "sdtContent") {
                            self.inline(content, location, out, depth + 1)?;
                        }
                    }
                    "txbxContent" => {}
                    "drawing" | "pict" | "object" => self.drawing(node, location, out)?,
                    "commentRangeStart" => self.comment_marker(node, Edge::Start, out),
                    "commentRangeEnd" => self.comment_marker(node, Edge::End, out),
                    "commentReference" => self.comment_marker(node, Edge::Reference, out),
                    "pPr" | "rPr" | "sdtPr" | "bookmarkStart" | "bookmarkEnd" | "proofErr" => {}
                    _ => self.inline(node, location, out, depth + 1)?,
                }
            } else if math(node) && matches!(name, "oMath" | "oMathPara") {
                self.losses.add(location, LossKind::EquationAsText);
                equations::write(node, self.base.style, out);
            } else if word_drawing(node) || chart(node) {
                self.drawing(node, location, out)?;
            } else {
                self.inline(node, location, out, depth + 1)?;
            }
        }
        Ok(())
    }

    /// How a run looks in a paragraph.
    fn run_look(&self, run: XmlNode<'a>, base: Look<'a>) -> Result<Look<'a>, DocxError> {
        let direct = child(run, "rPr");
        let character_style = direct.and_then(|pr| value(pr, "rStyle"));
        let mut look = base;
        if !matches!(
            character_style,
            Some("Hyperlink" | "CodeChar" | "FootnoteReference" | "CommentReference")
        ) {
            let mut own = Look::default();
            for definition in self.style_chain(character_style)?.into_iter().rev() {
                if let Some(properties) = child(definition, "rPr") {
                    run_look(properties, self.theme, &mut own);
                }
            }
            // A style turns off what the paragraph's style already turned on.
            look.style.bold ^= own.style.bold;
            look.style.italic ^= own.style.italic;
            look.style.strike ^= own.style.strike;
            look.caps ^= own.caps;
            look.small_caps ^= own.small_caps;
            look.hidden |= own.hidden;
            look.style.underline |= own.style.underline;
            look.style.highlight |= own.style.highlight;
            look.symbols = own.symbols.or(look.symbols);
            if own.size != 0 {
                look.size = own.size;
            }
            look.font = own.font.or(look.font);
            look.color = own.color.or(look.color);
            look.fill = own.fill.or(look.fill);
            look.shade = own.shade.or(look.shade);
            look.language = own.language.or(look.language);
            look.unchecked |= own.unchecked;
            if own.style.script != folio_format::Script::Normal {
                look.style.script = own.style.script;
            }
        }
        look.style.code = character_style == Some("CodeChar");
        if let Some(direct) = direct {
            run_look(direct, self.theme, &mut look);
        }
        look.style.look = self.text_look(&look);
        Ok(look)
    }

    fn run(
        &mut self,
        run: XmlNode<'a>,
        location: &LossLocation,
        out: &mut Vec<Inline>,
        depth: usize,
    ) -> Result<(), DocxError> {
        let look = self.run_look(run, self.base)?;
        let style = look.style;
        for node in run.children().filter(Node::is_element) {
            if word(node) {
                match node.tag_name().name() {
                    "instrText" | "fldChar" => {
                        self.field_mark(node, look, out);
                    }
                    "t" if look.hidden => {
                        if node.text().is_some_and(|text| !text.trim().is_empty()) {
                            self.losses.add(location, LossKind::HiddenTextOmitted);
                        }
                    }
                    _ if look.hidden => {}
                    "t" => {
                        let raw = node.text().unwrap_or("");
                        for (index, line) in raw.split('\n').enumerate() {
                            if index != 0 {
                                out.push(Inline::Break);
                            }
                            if self.is_gathering {
                                self.languages.count(look.language, line);
                            }
                            push_text(out, &look.text(line), style);
                        }
                    }
                    "sym" => {
                        let shown = attr(node, "char")
                            .and_then(|code| u32::from_str_radix(code, 16).ok())
                            .and_then(|code| symbol(attr(node, "font").unwrap_or("Symbol"), code));
                        if shown.is_none() {
                            self.losses.add(location, LossKind::SymbolUnknown);
                        }
                        let shown = shown.unwrap_or('\u{fffd}');
                        push_text(out, shown.encode_utf8(&mut [0; 4]), style);
                    }
                    // A reading beside its word: 東京(とうきょう).
                    "ruby" => {
                        for (part, mark) in [("rubyBase", "("), ("rt", ")")] {
                            if let Some(part) = child(node, part) {
                                self.inline(part, location, out, depth + 1)?;
                            }
                            push_text(out, mark, style);
                        }
                    }
                    "tab" | "ptab" => push_text(out, "\t", style),
                    "noBreakHyphen" => push_text(out, "\u{2011}", style),
                    "softHyphen" => push_text(out, "\u{00ad}", style),
                    "br" if attr(node, "type") == Some("page") => out.push(Inline::Page),
                    "br" | "cr" => {
                        if attr(node, "type") == Some("column") {
                            self.losses.add(location, LossKind::ColumnBreakAsLine);
                        }
                        out.push(Inline::Break);
                    }
                    name @ ("footnoteReference" | "endnoteReference") => {
                        let kind = if name == "footnoteReference" {
                            NoteKind::Footnote
                        } else {
                            NoteKind::Endnote
                        };
                        if let Some(start) = self.starts.all.last_mut() {
                            start.has_notes[usize::from(kind == NoteKind::Endnote)] = true;
                        }
                        let note = match attr(node, "id") {
                            Some(id) => self.note(node, (kind, id))?,
                            None => None,
                        };
                        match note {
                            Some(note) => out.push(note),
                            None => self
                                .losses
                                .add(location, LossKind::MissingFootnoteDefinition),
                        }
                    }
                    "commentReference" => self.comment_marker(node, Edge::Reference, out),
                    "drawing" | "pict" | "object" => self.drawing(node, location, out)?,
                    _ => {}
                }
            } else if math(node) {
                self.losses.add(location, LossKind::EquationAsText);
                equations::write(node, self.base.style, out);
            } else if node.tag_name().name() == "symEx" {
                // A sign beyond the first 65,536, which `sym` cannot hold.
                if let Some(sign) = node
                    .attributes()
                    .find(|attribute| attribute.name() == "char")
                    .and_then(|code| u32::from_str_radix(code.value(), 16).ok())
                    .and_then(char::from_u32)
                {
                    push_text(out, sign.encode_utf8(&mut [0; 4]), style);
                }
            } else if !inactive_alternate(node) {
                self.inline(node, location, out, depth + 1)?;
            }
        }
        Ok(())
    }

    fn comment_marker(&self, node: XmlNode<'a>, edge: Edge, out: &mut Vec<Inline>) {
        if self.collect_comments
            && let Some(id) = attr(node, "id")
        {
            out.push(Inline::Comment(CommentMarker {
                id: id.into(),
                edge,
            }));
        }
    }

    fn field_mark(&self, node: XmlNode<'a>, look: Look<'a>, out: &mut Vec<Inline>) {
        if named(node, "instrText") {
            out.push(Inline::Instruction(node.text().unwrap_or("").into()));
            return;
        }
        match attr(node, "fldCharType") {
            Some("begin") => {
                out.push(Inline::FieldStart);
                if let Some(check) = child(node, "ffData").and_then(|data| child(data, "checkBox"))
                {
                    let checked = child(check, "checked")
                        .or_else(|| child(check, "default"))
                        .is_some_and(enabled);
                    push_text(out, if checked { "☒" } else { "☐" }, look.style);
                }
            }
            Some("separate") => out.push(Inline::FieldSeparator),
            Some("end") => out.push(Inline::FieldEnd),
            _ => {}
        }
    }

    /// The words and the numbers of the charts in a drawing.
    fn charts(
        &mut self,
        node: XmlNode<'a>,
        location: &LossLocation,
        out: &mut Vec<Inline>,
    ) -> Result<bool, DocxError> {
        let mut has_chart = false;
        for chart_node in node
            .descendants()
            .filter(|&node| chart(node) && accepted(node))
        {
            has_chart = true;
            self.losses.add(location, LossKind::ChartFlattened);
            if let Some(path) = rel_attr(chart_node, "id")
                .and_then(|id| self.rels.0.get(id))
                .filter(|rel| rel.kind == "chart")
                .and_then(|rel| rel.path(&self.part))
                && let Some(chart_xml) = Xml::read(&mut self.archive, &path)?
            {
                let chart_xml = chart_xml.parse()?;
                for value in chart_xml
                    .descendants()
                    .filter(|&node| {
                        (chart(node) && node.tag_name().name() == "v") || drawing_tag(node, "t")
                    })
                    .filter_map(|node| node.text())
                {
                    if !out.is_empty() {
                        push_text(out, " ", Default::default());
                    }
                    push_text(out, value, Default::default());
                }
            }
        }
        Ok(has_chart)
    }

    fn image(
        &mut self,
        relationship: Option<&str>,
        location: &LossLocation,
    ) -> Result<Option<String>, DocxError> {
        let path = relationship
            .and_then(|id| self.rels.0.get(id))
            .filter(|link| link.kind == "image")
            .and_then(|link| link.path(&self.part));
        if let Some(path) = path {
            let known = self.image_paths.get(&path).cloned();
            if let Some((known, loss)) = &known
                && self.assets.iter().any(|(asset, _)| asset == known)
            {
                if let Some(loss) = loss {
                    self.losses.add(location, loss.clone());
                }
                return Ok(Some(known.clone()));
            }
            let mut extension = path
                .rsplit('/')
                .next()
                .and_then(|name| name.rsplit_once('.'))
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .filter(|ext| {
                    !ext.is_empty()
                        && ext.len() <= 32
                        && ext.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
                .unwrap_or_else(|| "bin".into());
            if let Some(mut bytes) = self.archive.asset(&path)? {
                let mut loss =
                    (!self.content_types.is_image(&path)).then_some(LossKind::OpaqueImage);
                if matches!(
                    extension.as_str(),
                    "webp" | "emf" | "wmf" | "bmp" | "tif" | "tiff"
                ) {
                    if let Some(png) = picture_to_png(&bytes) {
                        self.archive
                            .account_expansion(png.len().saturating_sub(bytes.len()))?;
                        bytes = png;
                        extension = "png".into();
                    } else if extension == "webp" {
                        self.losses.add(location, LossKind::WebpDecodeFailed);
                        return Ok(None);
                    } else {
                        loss = Some(LossKind::ImageRetainedWithoutPreview);
                    }
                }
                if let Some(loss) = &loss {
                    self.losses.add(location, loss.clone());
                }
                let target = known.map(|(known, _)| known).unwrap_or_else(|| {
                    format!("assets/image{}.{extension}", self.image_paths.len() + 1)
                });
                self.image_paths.insert(path, (target.clone(), loss));
                self.assets.push((target.clone(), bytes));
                return Ok(Some(target));
            }
        }
        self.losses.add(location, LossKind::ImageNotExtracted);
        Ok(None)
    }

    fn resolve_fields(
        &mut self,
        items: Vec<Inline>,
        location: &LossLocation,
    ) -> Result<Vec<Inline>, DocxError> {
        let mut result = Vec::new();
        let mut stack = Vec::<Field>::new();
        for item in items {
            match item {
                Inline::FieldStart => {
                    if stack.len() == 128 {
                        return Err(DocxError::Package(PackageError::FieldNestingLimit));
                    }
                    stack.push(Field::default());
                }
                Inline::Instruction(instruction) => {
                    if let Some(field) = stack.last_mut() {
                        field.instruction.push_str(&instruction);
                    }
                }
                Inline::FieldSeparator => {}
                Inline::FieldEnd => {
                    if let Some(field) = stack.pop() {
                        let items = self.field(&field.instruction, field.items, location)?;
                        stack
                            .last_mut()
                            .map_or(&mut result, |field| &mut field.items)
                            .extend(items);
                    }
                }
                item => stack
                    .last_mut()
                    .map_or(&mut result, |field| &mut field.items)
                    .push(item),
            }
        }
        while let Some(field) = stack.pop() {
            self.losses.add(location, LossKind::IncompleteField);
            stack
                .last_mut()
                .map_or(&mut result, |field| &mut field.items)
                .extend(field.items);
        }
        Ok(result)
    }

    fn field(
        &mut self,
        instruction: &str,
        items: Vec<Inline>,
        location: &LossLocation,
    ) -> Result<Vec<Inline>, DocxError> {
        if let Some(target) = hyperlink_field(instruction)
            && let Some(target) = self.link_target(target)?
        {
            return Ok(self.link(items, target, location));
        }
        let name = instruction.split_whitespace().next();
        let number = match name.map(str::to_ascii_uppercase).as_deref() {
            Some("PAGE") => Some(0),
            Some("NUMPAGES" | "SECTIONPAGES") => Some(1),
            _ => None,
        };
        if let Some(number) = number.filter(|_| self.in_edges) {
            let style = items.iter().find_map(|item| match item {
                Inline::Text(_, style) => Some(*style),
                _ => None,
            });
            let style = style.unwrap_or_else(|| folio_format::TextStyle {
                look: self.text_look(&self.base),
                ..self.base.style
            });
            return Ok(vec![Inline::Text(text::NUMBERS[number].0.into(), style)]);
        }
        // What someone typed or ticked in a form is only text.
        if !instruction
            .trim_start()
            .to_ascii_uppercase()
            .starts_with("FORM")
        {
            self.losses.add(location, LossKind::FieldAsText);
        }
        Ok(items)
    }

    fn link_target(&mut self, target: FieldTarget<'_>) -> Result<Option<String>, DocxError> {
        match target {
            FieldTarget::External(url) if external_link(url) => {
                self.charge_repeated_text(url.len())?;
                Ok(Some(text::target(url)))
            }
            FieldTarget::Bookmark(name) | FieldTarget::Reference(name) => {
                let target = self
                    .bookmarks
                    .links
                    .get(name)
                    .map(|name| format!("#{name}"));
                if let Some(target) = &target {
                    self.charge_repeated_text(target.len())?;
                }
                Ok(target)
            }
            _ => Ok(None),
        }
    }

    fn link(&mut self, text: Vec<Inline>, target: String, location: &LossLocation) -> Vec<Inline> {
        if text.iter().any(|item| matches!(item, Inline::Text(..)))
            && text
                .iter()
                .all(|item| matches!(item, Inline::Text(..) | Inline::Comment(_)))
        {
            // The colour of a link is Folio's.
            vec![Inline::Link(text::without_color(text), target)]
        } else {
            self.losses.add(location, LossKind::LinkWithoutTextSpan);
            text
        }
    }

    fn flatten_objects(&mut self, items: Vec<Inline>, location: &LossLocation) -> Vec<Inline> {
        items
            .into_iter()
            .map(|item| match item {
                Inline::Page => {
                    self.losses.add(location, LossKind::BreakInCellOrNote);
                    Inline::Text(" ".into(), Default::default())
                }
                Inline::Apart(..) => {
                    self.losses.add(location, LossKind::TextBoxFlattened);
                    Inline::Text(" ".into(), Default::default())
                }
                other => other,
            })
            .collect()
    }

    /// A footnote or an endnote, as it stands in the sentence with its mark.
    fn note(&mut self, mark: XmlNode<'a>, key: NoteKey<'a>) -> Result<Option<Inline>, DocxError> {
        if let Some(known) = self.read_notes.get(&key).cloned() {
            if let Some(Inline::Note(source, _)) = &known {
                self.charge_repeated_text(source.len())?;
            }
            return Ok(known);
        }
        let Some(&node) = self.notes.get(&key) else {
            return Ok(None);
        };
        // A note has no notes of its own.
        let mut parts = std::mem::take(&mut self.note_parts);
        let Some((path, rels)) = parts.get_mut(&key.0) else {
            return Ok(None);
        };
        std::mem::swap(path, &mut self.part);
        std::mem::swap(rels, &mut self.rels);
        let base = self.base;
        let ground = self.ground.take();
        let forms = std::mem::take(&mut self.table_forms);
        let looks = std::mem::take(&mut self.table_looks);
        let location = LossLocation::Footnote(self.read_notes.len() + 1);
        let mut nodes = Vec::new();
        self.block_nodes(node, &mut nodes);
        let mut items = Vec::new();
        for (index, block) in nodes.into_iter().enumerate() {
            if index > 0 {
                items.push(Inline::Break);
            }
            let mut own = Vec::new();
            if named(block, "p") {
                self.start_look(block)?;
                self.inline(block, &location, &mut own, 0)?;
            } else {
                self.losses.add(&location, LossKind::FootnoteTableFlattened);
                for p in block
                    .descendants()
                    .filter(|&node| named(node, "p") && accepted(node))
                {
                    if !own.is_empty() {
                        push_text(&mut own, " ", Default::default());
                    }
                    self.inline(p, &location, &mut own, 0)?;
                }
            }
            let own = self.resolve_fields(own, &location)?;
            items.extend(self.flatten_objects(own, &location));
        }
        (self.base, self.ground) = (base, ground);
        (self.table_forms, self.table_looks) = (forms, looks);
        // A note is smaller than the text, in Folio too: what most of it has says nothing.
        let (whole, ..) = text::whole_look(&items);
        text::relative(&mut items, self.house.text(Role::Text, 0).with(whole));
        let (path, rels) = parts.get_mut(&key.0).unwrap();
        std::mem::swap(path, &mut self.part);
        std::mem::swap(rels, &mut self.rels);
        self.note_parts = parts;

        let captured = Capture::from_items(&items);
        let items = captured.as_ref().map_or(&items, |(clean, _)| clean);
        let mut changes = Changes::default();
        let lines = text::source(items, Context::Note, "", &mut changes)?;
        changes.record(&mut self.losses, &location);
        let in_table = mark.ancestors().any(|node| named(node, "tc"));
        let source = commands::footnote_source(&lines, in_table);
        let note = (!source.is_empty()).then(|| {
            let markers = captured.map_or(Vec::new(), |(_, capture)| {
                capture.map(&source, Context::Note)
            });
            Inline::Note(source, markers)
        });
        self.read_notes.insert(key, note.clone());
        Ok(note)
    }
}

#[derive(Default)]
struct Field {
    instruction: String,
    items: Vec<Inline>,
}

enum FieldTarget<'a> {
    External(&'a str),
    Bookmark(&'a str),
    Reference(&'a str),
}

fn hyperlink_field(instruction: &str) -> Option<FieldTarget<'_>> {
    let (name, rest) = instruction.trim().split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let reference = name.eq_ignore_ascii_case("REF");
    let (rest, internal) = if reference {
        (rest, true)
    } else if name.eq_ignore_ascii_case("HYPERLINK") {
        rest.strip_prefix("\\l")
            .map_or((rest, false), |rest| (rest.trim_start(), true))
    } else {
        return None;
    };
    let (target, switches) = if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split_once('"')?
    } else {
        rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
    };
    if target.is_empty()
        || (reference
            && !switches
                .split_whitespace()
                .any(|switch| switch.eq_ignore_ascii_case("\\h")))
    {
        return None;
    }
    Some(if reference {
        FieldTarget::Reference(target)
    } else if internal {
        FieldTarget::Bookmark(target)
    } else {
        FieldTarget::External(target)
    })
}

fn style_of<'a>(node: XmlNode<'a>) -> Option<&'a str> {
    value(child(node, "pPr")?, "pStyle")
}

fn code_continuation(node: XmlNode<'_>) -> bool {
    style_of(node) == Some(crate::export::CODE_CONTINUATION)
}

/// Whether it is the half of a line above or below a box, which `::: box` and `:::` say.
fn is_box_edge(node: XmlNode<'_>) -> bool {
    style_of(node) == Some(crate::export::BOX_EDGE)
}

fn classify(name: &str) -> ParagraphStyle {
    let case = name.to_ascii_lowercase();
    match case.as_str() {
        "normal" | "listparagraph" | "list paragraph" | "caption" | "footnotetext" => {
            ParagraphStyle::Normal
        }
        "title" => ParagraphStyle::Title,
        "quote" => ParagraphStyle::Quote,
        "code" => ParagraphStyle::Code,
        name => {
            if let Some(level) = name
                .strip_prefix("heading")
                .and_then(|n| n.trim_start().parse::<usize>().ok())
                .filter(|n| (1..=9).contains(n))
            {
                ParagraphStyle::Heading(level.min(6))
            } else {
                ParagraphStyle::Other
            }
        }
    }
}

fn property<'a>(properties: &[XmlNode<'a>], name: &str) -> Option<XmlNode<'a>> {
    properties.iter().find_map(|&node| child(node, name))
}

fn code_block(contents: &str, indent: &str) -> Result<String, DocxError> {
    let width = contents
        .split('\n')
        .map(|line| {
            line.trim_start_matches([' ', '\t'])
                .bytes()
                .take_while(|&byte| byte == b'`')
                .count()
        })
        .max()
        .unwrap_or(0);
    let fence = "`".repeat((width + 1).max(3));
    let mut source = format!("{fence}\n");
    if !contents.is_empty() {
        for line in contents.split('\n') {
            if source.len() + indent.len() + line.len() + 1 > MAX_SOURCE_BYTES {
                return Err(SOURCE_LIMIT);
            }
            writeln!(source, "{indent}{line}").unwrap();
        }
    }
    write!(source, "{indent}{fence}").unwrap();
    Ok(source)
}

fn tab_number(items: &mut Vec<Inline>, is_own: bool) -> Option<String> {
    let Inline::Text(text, style) = items.first_mut()? else {
        return None;
    };
    // It has the look of its line.
    let plain = folio_format::TextStyle {
        look: style.look,
        ..Default::default()
    };
    if *style != plain && !is_own {
        return None;
    }
    let (label, rest) = text.split_once('\t')?;
    if !literal_number(label) {
        return None;
    }
    let label = label.to_owned();
    *text = rest.into();
    if text.is_empty() {
        items.remove(0);
    }
    Some(label)
}

/// A bullet that someone typed, before a tab.
fn typed_bullet(items: &mut [Inline]) -> bool {
    let Some(Inline::Text(text, _)) = items.first_mut() else {
        return false;
    };
    let rest = text.trim_start().strip_prefix(['•', '·', '▪', '●', '○']);
    let Some(rest) = rest.and_then(|rest| rest.strip_prefix('\t')) else {
        return false;
    };
    *text = rest.trim_start().into();
    true
}

fn page_measure(node: XmlNode<'_>, key: &str) -> Option<u64> {
    attr(node, key)?.parse::<u32>().ok().map(u64::from)
}

/// What a picture of Word cuts away. Word can also show it smaller than its frame, which
/// is left out.
fn blip_crop(blip: XmlNode<'_>) -> Crop {
    let cut = blip
        .next_siblings()
        .find(|&node| drawing_tag(node, "srcRect"));
    let side = |name| {
        let thousandths = cut?.attribute(name)?.parse::<i64>().ok()?;
        Some(((thousandths.clamp(0, 100_000) + 50) / 100) as u16)
    };
    let crop = Crop {
        top: side("t").unwrap_or(0),
        right: side("r").unwrap_or(0),
        bottom: side("b").unwrap_or(0),
        left: side("l").unwrap_or(0),
    };
    if crop.is_valid() {
        crop
    } else {
        Crop::default()
    }
}

/// How much of a text this wide a picture takes, both in points.
fn figure_percent(width: f32, room: f32) -> Option<u8> {
    let part = width / room * 100.;
    (room > 0.).then(|| part.round().clamp(1., 100.) as u8)
}

impl Look<'_> {
    /// `text` in capitals, or in the characters its symbol font shows.
    fn text(&self, text: &str) -> String {
        const PRIVATE: std::ops::RangeInclusive<char> = '\u{f000}'..='\u{f0ff}';
        if self.symbols.is_some() || text.contains(|ch| PRIVATE.contains(&ch)) {
            return text
                .chars()
                .map(|ch| match self.symbols {
                    Some(font) => symbol(font, ch.into()).unwrap_or(ch),
                    None if PRIVATE.contains(&ch) => symbol("Symbol", ch.into()).unwrap_or(ch),
                    None => ch,
                })
                .collect();
        }
        if self.caps {
            text.to_uppercase()
        } else {
            text.into()
        }
    }
}

/// Apply Word's run properties.
fn run_look<'a>(properties: XmlNode<'a>, theme: Theme<'a>, look: &mut Look<'a>) {
    use folio_format::Script;

    for node in properties.children().filter(|&node| word(node)) {
        let on = enabled(node);
        match node.tag_name().name() {
            "b" => look.style.bold = on,
            "i" => look.style.italic = on,
            "strike" | "dstrike" => look.style.strike = on,
            "caps" => look.caps = on,
            "smallCaps" => look.small_caps = on,
            "vanish" => look.hidden = on,
            "noProof" => look.unchecked = on,
            "lang" => look.language = attr(node, "val").or(look.language),
            "u" => look.style.underline = attr(node, "val") != Some("none"),
            "highlight" => {
                let color = attr(node, "val").and_then(highlight);
                look.style.highlight = color == Some([255, 255, 0]);
                look.fill = color.filter(|_| !look.style.highlight).map(form::color_of);
            }
            "shd" => {
                look.shade = form::shade(node).or(look.shade);
                look.fill = form::shade(node).or(look.fill);
            }
            "vertAlign" => {
                look.style.script = match attr(node, "val") {
                    Some("superscript") => Script::Super,
                    Some("subscript") => Script::Sub,
                    _ => Script::Normal,
                };
            }
            "rFonts" => {
                let font = match attr(node, "asciiTheme") {
                    Some(role) => theme.font(role),
                    None => attr(node, "ascii").or_else(|| attr(node, "hAnsi")),
                };
                if let Some(font) = font {
                    look.symbols = Some(font).filter(|font| is_symbol_font(font));
                    if look.symbols.is_none() {
                        look.font = Some(font);
                    }
                }
            }
            "sz" => {
                look.size = attr(node, "val")
                    .and_then(|size| size.parse().ok())
                    // The largest one that Word has stands for none.
                    .filter(|size| *size < 3276)
                    .unwrap_or(look.size);
            }
            "color" => look.color = attr(node, "val").and_then(form::color),
            _ => {}
        }
    }
}

/// Divides what a paragraph holds into its lines and what stands between them.
fn parts(items: Vec<Inline>, has_marker: bool, is_code: bool) -> Vec<Part> {
    let is_comment = |item: &Inline| matches!(item, Inline::Comment(_));
    let mut parts: Vec<Part> = Vec::new();
    let mut chunk = Vec::new();
    let mut ends_open = false;
    let mut items = items.into_iter().peekable();
    while let Some(item) = items.next() {
        match item {
            Inline::Break if !is_code => {
                // One beside a picture only puts it on a line of its own.
                let is_after = matches!(parts.last(), Some(Part::Object(..)));
                let is_before = matches!(items.peek(), Some(Inline::Page | Inline::Apart(..)));
                if !(chunk.is_empty() && (is_after || is_before)) {
                    parts.push(Part::Line(std::mem::take(&mut chunk)));
                    ends_open = true;
                }
            }
            Inline::Image(ref image) if image.align.is_none() => chunk.push(item),
            Inline::Page | Inline::Image(_) | Inline::Apart(..) => {
                let own = std::mem::take(&mut chunk);
                let before = match own.iter().all(is_comment) && !(parts.is_empty() && has_marker) {
                    true => own,
                    false => {
                        parts.push(Part::Line(own));
                        Vec::new()
                    }
                };
                let mut after = Vec::new();
                while let Some(mark) = items.next_if(|item| {
                    let is_end = |edge| matches!(edge, Edge::End | Edge::Reference);
                    matches!(item, Inline::Comment(CommentMarker { edge, .. }) if is_end(*edge))
                }) {
                    after.push(mark);
                }
                parts.push(Part::Object(item, before, after));
                ends_open = false;
            }
            item => chunk.push(item),
        }
    }
    if !chunk.is_empty() || parts.is_empty() || ends_open {
        parts.push(Part::Line(chunk));
    }
    // A picture that is alone in its line is a line of its own.
    let has_other = |item: &Inline| match item {
        Inline::Comment(_) | Inline::Image(_) => false,
        Inline::Text(text, _) => text.contains('\t') || !text.trim().is_empty(),
        _ => true,
    };
    let alone = parts
        .into_iter()
        .enumerate()
        .map(|(index, part)| match part {
            Part::Line(items) if !(index == 0 && has_marker) && !items.iter().any(has_other) => {
                let mut pictures = items.iter().enumerate();
                let is_picture = |(_, item): &(usize, &Inline)| matches!(item, Inline::Image(_));
                let (Some((at, _)), None) = (pictures.find(is_picture), pictures.find(is_picture))
                else {
                    return Part::Line(items);
                };
                let mut items = items;
                let mut after = items.split_off(at);
                let picture = after.remove(0);
                items.retain(is_comment);
                after.retain(is_comment);
                Part::Object(picture, items, after)
            }
            part => part,
        });
    alone.collect()
}

/// The colours of Word's marker pens.
/// Whether Word shows text without a colour of its own in white on this shading. It does so on
/// very dark ones only, and never on highlighting.
fn turns_white(shade: TextColor) -> bool {
    let [r, g, b] = shade.rgb().map(f32::from);
    0.299 * r + 0.587 * g + 0.114 * b < 59.
}

fn highlight(name: &str) -> Option<[u8; 3]> {
    Some(match name {
        "yellow" => [255, 255, 0],
        "green" => [0, 255, 0],
        "cyan" => [0, 255, 255],
        "magenta" => [255, 0, 255],
        "blue" => [0, 0, 255],
        "red" => [255, 0, 0],
        "darkBlue" => [0, 0, 128],
        "darkCyan" => [0, 128, 128],
        "darkGreen" => [0, 128, 0],
        "darkMagenta" => [128, 0, 128],
        "darkRed" => [128, 0, 0],
        "darkYellow" => [128, 128, 0],
        "darkGray" => [128; 3],
        "lightGray" => [192; 3],
        "black" => [0; 3],
        "white" => [255; 3],
        _ => return None,
    })
}

/// Paragraphs of one style that say so have no space between them. Between others is the larger of
/// the space below the first and above the second, as in Folio, or both in a file that says so.
fn close_up(blocks: &mut [Block<'_>], adds_spaces: bool) {
    let style = |block: Option<&Block<'_>>| match block {
        Some(Block::Paragraph(_, own)) => Some(own.style_id.map(str::to_owned)),
        _ => None,
    };
    for at in 0..blocks.len() {
        let before = at
            .checked_sub(1)
            .and_then(|before| style(blocks.get(before)));
        let after = style(blocks.get(at + 1));
        let Block::Paragraph(_, own) = &mut blocks[at] else {
            continue;
        };
        if own.form.is_contextual {
            let id = Some(own.style_id.map(str::to_owned));
            if before == id {
                own.form.above = 0.;
            }
            if after == id {
                own.form.below = 0.;
            }
        }
    }
    let is_empty = |nodes: &[XmlNode<'_>]| !nodes.iter().any(|&node| shows(node));
    for at in 1..blocks.len() {
        let [
            Block::Paragraph(first, before),
            Block::Paragraph(second, own),
        ] = &mut blocks[at - 1..=at]
        else {
            continue;
        };
        let (below, above) = (before.form.below, &mut own.form.above);
        // The height of an empty line has both its spaces in it.
        if is_empty(first) || is_empty(second) {
            if !adds_spaces {
                *above = (*above - below).max(0.);
            }
        } else if adds_spaces && *above > 0. {
            *above += below;
        }
    }
}

/// Whether the paragraph only holds the end of a section, or the end of the file after a table.
fn is_holder(paragraph: XmlNode<'_>) -> bool {
    child(paragraph, "pPr")
        .and_then(|props| child(props, "spacing"))
        .is_some_and(|spacing| attr(spacing, "line") == Some(SECTION_LINE))
        && !shows(paragraph)
}

/// Whether anything in the paragraph is there to see.
fn shows(paragraph: XmlNode<'_>) -> bool {
    child(paragraph, "pPr").is_some_and(|props| child(props, "pBdr").is_some())
        || paragraph.descendants().any(|node| {
            let name = node.tag_name().name();
            let seen = match name {
                "t" => node.text().is_some_and(|text| !text.is_empty()),
                "tab" => !node.parent().is_some_and(|parent| named(parent, "tabs")),
                _ => matches!(
                    name,
                    "br" | "cr"
                        | "sym"
                        | "symEx"
                        | "drawing"
                        | "pict"
                        | "object"
                        | "footnoteReference"
                        | "endnoteReference"
                        | "commentReference"
                        | "commentRangeStart"
                        | "commentRangeEnd"
                        | "checkBox"
                        | "noBreakHyphen"
                ),
            };
            seen && accepted(node)
        })
}

fn hidden_text(paragraph: XmlNode<'_>) -> bool {
    paragraph.descendants().any(|node| {
        named(node, "vanish") && enabled(node) || named(node, "specVanish") && enabled(node)
    })
}

/// Whether the paragraph reads as a sentence and not as a title.
fn sentence(paragraph: XmlNode<'_>) -> bool {
    let mut text = String::new();
    for node in paragraph
        .descendants()
        .filter(|&node| named(node, "t") && accepted(node))
    {
        text.push_str(node.text().unwrap_or_default());
    }
    let text = text.trim_end();
    text.ends_with(['.', ';', ':', ',']) || text.ends_with(" and") || text.ends_with(" or")
}

/// Folio exports its own numbers as text, and marks those it counted.
/// Whether a run of these paragraphs has this style.
fn has_style(nodes: &[XmlNode<'_>], style: &str) -> bool {
    nodes
        .iter()
        .flat_map(|node| node.descendants())
        .any(|node| named(node, "rStyle") && attr(node, "val") == Some(style))
}

fn default_style<'a>(styles: XmlNode<'a>) -> Option<XmlNode<'a>> {
    children(styles, "style").find(|style| {
        attr(*style, "type") == Some("paragraph")
            && attr(*style, "default").is_some_and(|value| !matches!(value, "0" | "false" | "off"))
    })
}

/// The page of a section, as it lies: Word turns it by swapping its sides.
fn page_size(section: XmlNode<'_>) -> Option<(u64, u64)> {
    let page = child(section, "pgSz")?;
    page_measure(page, "w").zip(page_measure(page, "h"))
}

fn sideways(section: XmlNode<'_>) -> bool {
    page_size(section).is_some_and(|(width, height)| width > height)
}

/// The paper of a section, its margins and which way up it is.
///
/// Where the page setup says what is in a header or a footer, it has its usual place.
fn page_setup(section: XmlNode<'_>, in_fields: [bool; 2], losses: &mut Losses) -> PageSetup {
    let mut setup = PageSetup {
        paper: Paper::read("letter", None).unwrap(),
        landscape: sideways(section),
        ..PageSetup::default()
    };
    if child(section, "pgSz").is_some() {
        let points = |twips: u64| twips as f32 / 20.;
        let paper = page_size(section).and_then(|(width, height)| {
            let (short, long) = (width.min(height), width.max(height));
            // In the unit that says it in the fewest words.
            [LengthUnit::Centimeters, LengthUnit::Inches]
                .into_iter()
                .filter_map(|unit| Paper::of_size(points(short), points(long), unit))
                .min_by_key(|paper| paper.to_string().len())
        });
        match paper {
            Some(paper) => setup.paper = paper,
            None => losses.add(&LossLocation::PageSetup, LossKind::PaperOmitted),
        }
    }
    if let Some(margins) = child(section, "pgMar") {
        let side = |name| page_measure(margins, name);
        let gutter = side("gutter").unwrap_or(0);
        let sides = [("top", 0), ("bottom", 0), ("left", gutter), ("right", 0)]
            .map(|(name, more)| (side(name).unwrap_or(NORMAL_MARGIN) + more) as f32 / 20.);
        let unit = setup.paper.unit();
        let mut running = ["header", "footer"].map(|name| side(name).unwrap_or(720) as f32 / 20.);
        for (at, usual) in Margins::default().running().into_iter().enumerate() {
            if in_fields[at] {
                running[at] = usual;
            }
        }
        setup.margins = Margins::of_sides(sides, unit).with_running(running, unit);
        let kept = |(side, points): (Side, f32)| (setup.margins.points(side) - points).abs() <= 3.2;
        if !Side::ALL.into_iter().zip(sides).all(kept) {
            losses.add(&LossLocation::PageSetup, LossKind::MarginsOmitted);
        }
    }
    setup
}

/// Word's line numbers, and how their character style looks.
fn line_numbers(
    section: XmlNode<'_>,
    styles: Option<XmlNode<'_>>,
    fields: &mut Fields,
    losses: &mut Losses,
) {
    let number = |node, name| attr(node, name).and_then(|value| value.parse::<u32>().ok());
    let Some((lines, step)) = child(section, "lnNumType")
        .and_then(|lines| Some((lines, number(lines, "countBy").filter(|&step| step > 0)?)))
    else {
        return;
    };
    let count = match attr(lines, "restart") {
        None | Some("newPage") => "page",
        _ => "document",
    };
    fields.set("line_numbers", count).unwrap();
    if step > 1 {
        fields.set("line_number_step", &step.to_string()).unwrap();
    }
    if number(lines, "start").is_some_and(|start| start > 0) {
        losses.add(&LossLocation::PageSetup, LossKind::LineNumberStartOmitted);
    }
    let look = styles
        .into_iter()
        .flat_map(|root| children(root, "style"))
        .find(|style| value(*style, "name") == Some("line number"))
        .and_then(|style| child(style, "rPr"));
    let color = look.and_then(|look| value(look, "color"));
    if color.is_none_or(|color| matches!(color, "auto" | "000000")) {
        fields.set("line_number_ink", "black").unwrap();
    }
    if let Some(size) = look
        .and_then(|look| value(look, "sz"))
        .and_then(|size| size.parse::<u32>().ok())
        .filter(|size| *size != 16 && (10..=24).contains(size))
    {
        let size = (f64::from(size) / 2.).to_string();
        fields.set("line_number_size", &size).unwrap();
    }
}

#[derive(Default)]
struct Bookmarks<'a> {
    links: HashMap<&'a str, String>,
    targets: HashMap<XmlNode<'a>, String>,
}

/// How many levels Word's first table of contents has, where Folio's would have others.
fn contents_levels(root: XmlNode<'_>) -> Option<u8> {
    let texts = root.descendants().filter(|node| named(*node, "instrText"));
    let texts: String = texts.filter_map(|node| node.text()).collect();
    let (_, after) = texts.split_once("TOC ")?;
    let (_, levels) = after.split_once("\\o \"1-")?;
    let levels = levels.split('"').next()?.parse().ok()?;
    (1..folio_format::ContentsLook::default().levels)
        .contains(&levels)
        .then_some(levels)
}

/// The paragraphs a table of contents fills. Folio makes its own from one line.
fn contents<'a>(root: XmlNode<'a>) -> HashMap<XmlNode<'a>, bool> {
    struct Open<'a> {
        instruction: String,
        contents: bool,
        paragraphs: Vec<XmlNode<'a>>,
    }
    let is_contents = |instruction: &str| {
        let mut words = instruction.split_whitespace();
        // \c, \a and \f list figures, tables or marked entries instead.
        words
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("TOC"))
            && !words.any(|word| matches!(word, "\\c" | "\\a" | "\\f"))
    };
    let mut output = HashMap::new();
    let mut fields = Vec::<Open>::new();
    for paragraph in root.descendants().filter(|&node| {
        named(node, "p")
            && accepted(node)
            && !node
                .ancestors()
                .any(|node| named(node, "tbl") || named(node, "txbxContent"))
    }) {
        for field in fields.iter_mut().filter(|field| field.contents) {
            field.paragraphs.push(paragraph);
        }
        // What stands beside the field in its first and last paragraphs.
        let mut outside = false;
        let mut closed = Vec::new();
        for node in paragraph.descendants() {
            let inside = fields.iter().any(|field| field.contents);
            if named(node, "fldSimple") && is_contents(attr(node, "instr").unwrap_or_default()) {
                closed.push(vec![paragraph]);
            } else if named(node, "fldChar") {
                match attr(node, "fldCharType") {
                    // The inline reader reports deeper nesting as an error.
                    Some("begin") if fields.len() == 128 => return HashMap::new(),
                    Some("begin") => fields.push(Open {
                        instruction: String::new(),
                        contents: false,
                        paragraphs: vec![paragraph],
                    }),
                    Some("end") => {
                        if let Some(field) = fields.pop()
                            && field.contents
                        {
                            closed.push(field.paragraphs);
                        }
                    }
                    _ => {}
                }
            } else if named(node, "instrText") {
                if let Some(field) = fields.last_mut() {
                    field.instruction.push_str(node.text().unwrap_or_default());
                    field.contents = is_contents(&field.instruction);
                }
            } else if !inside
                && ((named(node, "t") && node.text().is_some_and(|text| !text.trim().is_empty()))
                    || named(node, "br")
                    || named(node, "drawing")
                    || named(node, "sectPr"))
                && !node.ancestors().any(|node| {
                    named(node, "fldSimple") && is_contents(attr(node, "instr").unwrap_or_default())
                })
            {
                outside = true;
            }
        }
        for mut paragraphs in closed {
            if outside {
                // A page break after the field is part of the document.
                paragraphs.retain(|&node| node != paragraph);
            }
            for (index, node) in paragraphs.into_iter().enumerate() {
                output.entry(node).or_insert(index == 0);
            }
        }
    }
    output
}

fn bookmarks<'a>(roots: &[XmlNode<'a>], contents: &HashMap<XmlNode<'a>, bool>) -> Bookmarks<'a> {
    let mut output = Bookmarks::default();
    let mut used = HashSet::new();
    let mut next_suffix = HashMap::new();
    for &root in roots {
        for bookmark in root
            .descendants()
            .filter(|&node| named(node, "bookmarkStart") && accepted(node))
        {
            let Some(name) = attr(bookmark, "name").filter(|name| {
                // Only a table of contents uses the bookmarks Word makes for it.
                *name != "_GoBack" && (contents.is_empty() || !name.starts_with("_Toc"))
            }) else {
                continue;
            };
            let Some(paragraph) = bookmark.ancestors().find(|&node| named(node, "p")) else {
                continue;
            };
            if contents.contains_key(&paragraph)
                || paragraph
                    .ancestors()
                    .any(|node| named(node, "tbl") || named(node, "txbxContent"))
            {
                continue;
            }
            if let Some(label) = output.targets.get(&paragraph) {
                output.links.entry(name).or_insert_with(|| label.clone());
                continue;
            }
            let base = name
                .to_ascii_lowercase()
                .chars()
                .map(|ch| {
                    if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' {
                        ch
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
                .trim_matches('-')
                .to_owned();
            if base.is_empty() {
                continue;
            }
            let mut label = base.clone();
            if !used.insert(label.clone()) {
                let suffix = next_suffix.entry(base.clone()).or_insert(2);
                // Continue where the last collision for this base ended.
                for candidate in *suffix.. {
                    label = format!("{base}-{candidate}");
                    if used.insert(label.clone()) {
                        *suffix = candidate + 1;
                        break;
                    }
                }
            }
            output.targets.insert(paragraph, label.clone());
            output.links.entry(name).or_insert(label);
        }
    }
    output
}

fn word(node: Node<'_, '_>) -> bool {
    matches!(node.tag_name().namespace(), Some(WORD | STRICT_WORD))
}

fn named(node: Node<'_, '_>, name: &str) -> bool {
    word(node) && node.tag_name().name() == name
}

fn children<'a, 'name>(
    node: XmlNode<'a>,
    name: &'name str,
) -> impl Iterator<Item = XmlNode<'a>> + use<'a, 'name> {
    node.children().filter(move |&node| named(node, name))
}

fn child<'a>(node: XmlNode<'a>, name: &str) -> Option<XmlNode<'a>> {
    children(node, name).next()
}

fn attr<'a>(node: XmlNode<'a>, name: &str) -> Option<&'a str> {
    node.attribute((WORD, name))
        .or_else(|| node.attribute((STRICT_WORD, name)))
}

fn rel_attr<'a>(node: XmlNode<'a>, name: &str) -> Option<&'a str> {
    node.attribute((OFFICE_REL, name))
        .or_else(|| node.attribute((STRICT_REL, name)))
}

fn value<'a>(node: XmlNode<'a>, name: &str) -> Option<&'a str> {
    attr(child(node, name)?, "val")
}

fn enabled(node: XmlNode<'_>) -> bool {
    !matches!(attr(node, "val"), Some("0" | "false" | "off"))
}

fn wp_tag(node: XmlNode<'_>, name: &str) -> bool {
    node.has_tag_name((WP, name))
        || node.has_tag_name((
            "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing",
            name,
        ))
}

fn drawing_tag(node: XmlNode<'_>, name: &str) -> bool {
    node.has_tag_name((DRAWING, name))
        || node.has_tag_name(("http://purl.oclc.org/ooxml/drawingml/main", name))
}

fn math(node: XmlNode<'_>) -> bool {
    matches!(
        node.tag_name().namespace(),
        Some(
            "http://schemas.openxmlformats.org/officeDocument/2006/math"
                | "http://purl.oclc.org/ooxml/officeDocument/math"
        )
    )
}

fn chart(node: XmlNode<'_>) -> bool {
    matches!(
        node.tag_name().namespace(),
        Some(
            "http://schemas.openxmlformats.org/drawingml/2006/chart"
                | "http://purl.oclc.org/ooxml/drawingml/chart"
        )
    )
}

fn word_drawing(node: XmlNode<'_>) -> bool {
    wp_tag(node, "inline") || wp_tag(node, "anchor")
}

fn discarded(node: XmlNode<'_>) -> bool {
    named(node, "del") || named(node, "moveFrom")
}

fn inactive_alternate(node: XmlNode<'_>) -> bool {
    const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    node.has_tag_name((MC, "Fallback"))
        && node
            .parent()
            .is_some_and(|parent| parent.children().any(|n| n.has_tag_name((MC, "Choice"))))
        || node.has_tag_name((MC, "Choice"))
            // The first of these siblings is the node itself.
            && node
                .prev_siblings()
                .skip(1)
                .any(|n| n.has_tag_name((MC, "Choice")))
}

fn accepted(node: XmlNode<'_>) -> bool {
    !node
        .ancestors()
        .any(|node| discarded(node) || inactive_alternate(node))
}

/// Nothing of the paragraph is left once its changes are accepted.
fn deleted_paragraph(node: XmlNode<'_>) -> bool {
    // A deleted link is a link around deleted runs.
    deleted_mark(node)
        && node
            .descendants()
            .filter(|child| named(*child, "r"))
            .all(|run| run.ancestors().any(discarded))
}

fn deleted_mark(paragraph: XmlNode<'_>) -> bool {
    child(paragraph, "pPr")
        .and_then(|p| child(p, "rPr"))
        .is_some_and(|r| child(r, "del").is_some() || child(r, "moveFrom").is_some())
}

fn table_children<'a>(root: XmlNode<'a>, name: &'a str) -> impl Iterator<Item = XmlNode<'a>> {
    root.descendants().skip(1).filter(move |&node| {
        named(node, name)
            && accepted(node)
            && node
                .ancestors()
                .skip(1)
                .take_while(|&node| node != root)
                .all(|node| !named(node, "tbl") && !named(node, "tr") && !named(node, "tc"))
    })
}
