//! Paginated output of Folio documents, in PDF points measured from the top left.

mod arrange;
pub mod chart;
mod folio;
mod numbers;
mod pagination;
mod pdf;
mod pictures;
mod projection;
mod shape;
mod sheets;
mod slides;

use std::{
    collections::HashMap,
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

use folio_format::{Document, Resources, RunningLine};

use crate::{
    pagination::{Page, PageKind},
    shape::Shaped,
};

pub use arrange::{LineUp, lined_up, spaced};
pub use folio::{FolioPart, layout_folio};
pub use pdf::pdf_page_picture;
pub use shape::CODE_FONT;
pub use slides::layers::{Layer, SlideLayers, slide_layers};
pub use slides::over::{
    Over, OverLook, OverPlace, chart_over, check_over, paint_over, parts_over, picture_over,
    words_over,
};
pub use slides::parts::picture_room;
pub use slides::{
    Hidden, HiddenPart, PlacedCell, PlacedText, PlacedThing, SlideDeck, SlideLayout, accent,
    arrow_head, bare_slides, check_slides, dots, ink, is_beside, layout_slide, layout_slides,
    parts, picture_alt, picture_path, picture_saying, print_slides, slide_parts, square, turned,
    turned_room,
};

pub use sheets::{
    SheetAlign, SheetBorder, SheetCell, SheetFit, SheetGrid, SheetLook, SheetMark, SheetPart,
    SheetSign, is_upright, layout_sheet, paint_turned, turned_align, turned_top,
};

/// The files of every font on a page.
pub const FONTS: &[&[u8]] = shape::FONTS;

/// How wide a text of this size is, in points.
pub fn text_width(text: &str, font: folio_format::PageFont, size: f32, bold: bool) -> f32 {
    let style = folio_format::HouseStyle {
        font,
        size,
        ..Default::default()
    };
    let source = SourceRange {
        part: None,
        bytes: 0..0,
    };
    let mut shown = shape::Text::new(source);
    shown.push(text, 0..0, false, shape::Brush::default());
    let typography = shape::Typography {
        bold,
        ..Default::default()
    };
    shape::Shaper::new("", style).measure(&shown, typography)
}

/// The height of one line of body text.
pub fn line_height(style: folio_format::HouseStyle) -> f32 {
    style.size * shape::LINE_HEIGHT * style.line_spacing
}

/// Body font size used to lay out print pages, in PDF points.
pub const BODY_SIZE: f32 = shape::BODY_SIZE;

/// A half-open UTF-8 byte range, relative to the original source part.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SourceRange {
    /// The folio-relative document file, or `None` for standalone text.
    pub part: Option<Arc<str>>,
    pub bytes: Range<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// The smallest one that holds both.
    pub fn union(self, other: Self) -> Self {
        let (left, top) = (self.left.min(other.left), self.top.min(other.top));
        let right = (self.left + self.width).max(other.left + other.width);
        let bottom = (self.top + self.height).max(other.top + other.height);
        Self {
            left,
            top,
            width: right - left,
            height: bottom - top,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TextLine {
    /// Logical text in display form, including substituted values.
    pub text: String,
    /// The enclosing source span. Hidden syntax can occur between its endpoints.
    pub source: SourceRange,
    pub bounds: Rect,
    /// Visual order. Generated text maps to the source token it replaces.
    pub clusters: Vec<TextCluster>,
}

#[derive(Clone, Debug)]
pub struct TextCluster {
    pub source: SourceRange,
    pub left: f32,
    pub right: f32,
    pub rtl: bool,
}

#[derive(Clone, Debug)]
pub enum DiagnosticKind {
    MissingAsset {
        path: String,
        error: AssetError,
    },
    UnresolvedCrossReference(String),
    UnfilledField(String),
    UnfilledFormula(String),
    /// What says that text repeats, or gives a value of a record, while nobody has the records.
    NotRepeated(String),
    FormulaError(folio_format::FormulaError),
    TallTableRow,
    MissingGlyph(String),
}

#[derive(Clone, Debug)]
pub enum AssetError {
    Read(Arc<std::io::Error>),
    Decode(Arc<image::ImageError>),
    Empty,
}

impl fmt::Display for AssetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(error) => error.fmt(f),
            Self::Decode(error) => error.fmt(f),
            Self::Empty => f.write_str("image has no pixels"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub source: SourceRange,
}

#[derive(Clone, Debug)]
pub struct FormulaHint {
    pub expression: String,
    pub error: Option<folio_format::FormulaError>,
}

#[derive(Debug)]
pub enum PrintError {
    NoDocuments,
    PageOverflow {
        kind: PageOverflow,
        part: Option<Arc<str>>,
        offset: usize,
    },
    PdfExport(String),
    PdfOpen(String),
    PageIndex(usize),
    MissingPage(usize),
    RasterScale(f32),
    RasterDimensions,
    EmbedFont,
    GlyphSource,
    UnpaintedCluster,
}

#[derive(Clone, Copy, Debug)]
pub enum PageOverflow {
    RowFootnotes,
    RowHeaders,
    LineFootnotes,
}

impl fmt::Display for PrintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDocuments => f.write_str("No documents to print."),
            Self::PageOverflow { kind, part, offset } => {
                let content = match kind {
                    PageOverflow::RowFootnotes => "Table row and its footnotes",
                    PageOverflow::RowHeaders => "Table row and repeated headers",
                    PageOverflow::LineFootnotes => "Line and its footnotes",
                };
                write!(f, "{content} exceeds one page at {part:?} byte {offset}")
            }
            Self::PdfExport(error) => write!(f, "PDF export failed: {error}"),
            Self::PdfOpen(error) => write!(f, "Could not open generated PDF: {error}"),
            Self::PageIndex(index) => write!(f, "Page index {index} is out of range"),
            Self::MissingPage(page) => write!(f, "Generated PDF is missing page {page}"),
            Self::RasterScale(scale) => write!(f, "Invalid raster scale {scale}"),
            Self::RasterDimensions => f.write_str("Invalid raster image dimensions"),
            Self::EmbedFont => f.write_str("Could not embed a selected font"),
            Self::GlyphSource => f.write_str("Shaped glyph has no source range"),
            Self::UnpaintedCluster => f.write_str("A shaped text cluster was not painted"),
        }
    }
}

impl std::error::Error for PrintError {}

pub struct PrintLayout {
    title: Option<String>,
    language: Option<String>,
    pages: Vec<Page>,
    /// Each page's header and footer, with their offsets in the text width.
    running: Vec<[Vec<(f32, Shaped)>; 2]>,
    watermark: Option<(f32, Shaped)>,
    /// Each page's line numbers, and whether they are black.
    numbers: Vec<Vec<numbers::LineNumber>>,
    black_numbers: bool,
    links: Vec<projection::Link>,
    contents: Vec<(folio_format::ContentsEntry, usize)>,
    diagnostics: Vec<Diagnostic>,
    formula_hints: HashMap<SourceRange, FormulaHint>,
    pdf: OnceLock<Arc<Vec<u8>>>,
}

/// The first source placed on each page, which finds a page for any source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageMap(Vec<Option<(Option<Arc<str>>, usize)>>);

impl PageMap {
    pub fn page_count(&self) -> usize {
        self.0.len()
    }

    /// The page, from zero, that prints `offset` of a document.
    pub fn page_at(&self, part: Option<&str>, offset: usize) -> Option<usize> {
        let mut found = None;
        for (page, start) in self.0.iter().enumerate() {
            let Some((file, start)) = start else { continue };
            if file.as_deref() != part {
                continue;
            }
            if found.is_some() && *start > offset {
                break;
            }
            found = Some(page);
        }
        found
    }
}

/// One PDF of several layouts, one after the other.
pub fn pdf_of(layouts: &[PrintLayout]) -> Result<Vec<u8>, PrintError> {
    pdf::write_all(layouts)
}

impl PrintLayout {
    /// Gives what came from the text of a document the places where that is written.
    pub(crate) fn as_written(&mut self, part: Option<&str>, made: &folio_format::Expanded) {
        let written = |source: &mut SourceRange| {
            if source.part.as_deref() == part {
                source.bytes = made.old_range(source.bytes.clone());
            }
        };
        for page in &mut self.pages {
            page.source.iter_mut().for_each(written);
            for line in &mut page.lines {
                written(&mut line.source);
                for cluster in &mut line.clusters {
                    written(&mut cluster.source);
                }
            }
        }
        for diagnostic in &mut self.diagnostics {
            written(&mut diagnostic.source);
        }
        let hints = std::mem::take(&mut self.formula_hints).into_iter();
        let hints = hints.map(|(mut source, hint)| {
            written(&mut source);
            (source, hint)
        });
        self.formula_hints = hints.collect();
    }

    /// One without pages.
    pub(crate) fn new(title: Option<String>, links: Vec<projection::Link>) -> Self {
        Self {
            title,
            language: None,
            pages: Vec::new(),
            running: Vec::new(),
            watermark: None,
            numbers: Vec::new(),
            black_numbers: false,
            links,
            contents: Vec::new(),
            diagnostics: Vec::new(),
            formula_hints: HashMap::new(),
            pdf: OnceLock::new(),
        }
    }

    pub fn page_map(&self) -> PageMap {
        PageMap(
            self.pages
                .iter()
                .map(|page| {
                    let source = page.source.as_ref()?;
                    Some((source.part.clone(), source.bytes.start))
                })
                .collect(),
        )
    }

    /// The page, from zero, that prints `offset` of a document, and how far
    /// down that page it is.
    pub fn place_of(&self, part: Option<&str>, offset: usize) -> Option<(usize, f32)> {
        let page = self.page_map().page_at(part, offset)?;
        let mut above: Option<&TextLine> = None;
        for line in self.body_lines(page) {
            let start = line.source.bytes.start;
            if line.source.part.as_deref() == part
                && start <= offset
                && above.is_none_or(|above| above.source.bytes.start < start)
            {
                above = Some(line);
            }
        }
        let first = self.lines(page).first().map(|line| line.bounds.top);
        let top = first.unwrap_or(self.pages[page].setup.top);
        let down = above.map_or(top, |line| {
            let bytes = &line.source.bytes;
            let within = (offset - bytes.start) as f32 / bytes.len().max(1) as f32;
            line.bounds.top + line.bounds.height * within.min(1.)
        });
        Some((page, down))
    }

    /// The lines of a page without its footnotes, which belong with the text
    /// that refers to them.
    fn body_lines(&self, page: usize) -> impl Iterator<Item = &TextLine> {
        let mut rows = self.pages[page].rows.iter();
        let notes = rows.find(|row| row.note).map_or(f32::MAX, |row| row.top);
        self.lines(page)
            .iter()
            .filter(move |line| line.bounds.top < notes)
    }

    /// The text this far down a page, the other way round from
    /// [`Self::place_of`]: its document and the offset there.
    pub fn text_at(&self, page: usize, down: f32) -> Option<(Option<&str>, usize)> {
        self.pages.get(page)?;
        let body = || self.body_lines(page);
        let above = body()
            .filter(|line| line.bounds.top <= down)
            .max_by_key(|line| line.source.bytes.start);
        let (source, within) = match above {
            Some(line) => {
                let within = (down - line.bounds.top) / line.bounds.height;
                (&line.source, within.min(1.))
            }
            None => (
                body()
                    .next()
                    .map_or(self.page_source(page)?, |line| &line.source),
                0.,
            ),
        };
        let offset = source.bytes.start + (source.bytes.len() as f32 * within) as usize;
        Some((source.part.as_deref(), offset))
    }

    /// The numbers beside a page's lines, and how far down each one is.
    pub fn line_numbers(&self, page: usize) -> impl Iterator<Item = (&str, f32)> {
        let numbers = self.numbers.get(page).into_iter().flatten();
        numbers.map(|number| (number.text.text.as_str(), number.y))
    }

    /// Links on a page to other places in the print, with the page each leads
    /// to, from zero.
    pub fn page_links(&self, page: usize) -> Vec<(Rect, usize)> {
        let items = self.pages.get(page).map_or(&[][..], |page| &page.items);
        items
            .iter()
            .flat_map(pagination::Item::links)
            .filter_map(|(bounds, link)| {
                let projection::Link::Block(block) = &self.links[link] else {
                    return None;
                };
                let target = self
                    .pages
                    .iter()
                    .position(|page| page.anchors.iter().any(|(index, ..)| index == block))?;
                Some((bounds, target))
            })
            .collect()
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The width and height of a page. A folio can mix upright and sideways ones.
    pub fn page_size(&self, page: usize) -> (f32, f32) {
        let setup = self.pages[page].setup;
        (setup.width, setup.height)
    }

    /// The space above the text of a page.
    pub fn top_margin(&self, page: usize) -> f32 {
        self.pages[page].setup.top
    }

    /// The pieces of a page's header and footer: their text, and how far from
    /// the left edge of the paper it starts.
    pub fn running(&self, page: usize) -> impl Iterator<Item = (&str, f32)> {
        let one_line = self.running[page].iter().flatten();
        let page = &self.pages[page];
        let one_line = one_line.map(|(x, text)| {
            let line = &text.lines[0];
            (line.text.as_str(), page.setup.left + x + line.bounds.left)
        });
        // Those of the documents come before all that the page has a line for.
        let texts = page.items.iter().filter_map(|item| match &item.content {
            pagination::Content::Text {
                paragraph, line, ..
            } => Some((&paragraph.lines[*line], item)),
            _ => None,
        });
        let own = texts.clone().count() - page.lines.len();
        let own = texts.take(own);
        one_line.chain(own.map(|(line, item)| {
            let left = item.x + line.bounds.left * item.scale;
            (line.text.as_str(), left)
        }))
    }

    /// Source-backed lines; page indices start at zero. Headers, footers, line numbers and the
    /// watermark are omitted.
    /// An out-of-range index returns an empty slice.
    pub fn lines(&self, page: usize) -> &[TextLine] {
        self.pages.get(page).map_or(&[], |page| &page.lines)
    }

    /// What the table of contents lists, with the number of its page.
    pub fn contents(&self) -> &[(folio_format::ContentsEntry, usize)] {
        &self.contents
    }

    /// The first source range placed on this page, including non-text content.
    pub fn page_source(&self, page: usize) -> Option<&SourceRange> {
        self.pages.get(page)?.source.as_ref()
    }

    pub fn formula_hint(&self, source: &SourceRange) -> Option<&FormulaHint> {
        self.formula_hints.get(source)
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Adds an empty page where the last one is a front, so what comes after
    /// starts on a new sheet of paper.
    pub fn end_on_back(&mut self) {
        if self.pages.len().is_multiple_of(2) {
            return;
        }
        let setup = self.pages[self.pages.len() - 1].setup;
        self.pages.push(Page {
            setup,
            kind: PageKind::Empty,
            ..Page::default()
        });
        self.running.push(Default::default());
        self.numbers.push(Vec::new());
        self.pdf = OnceLock::new();
    }

    pub fn pdf(&self) -> Result<Vec<u8>, PrintError> {
        Ok(self.pdf_bytes()?.to_vec())
    }

    /// The same PDF used by the rasterizer, without copying the bytes.
    pub fn pdf_bytes(&self) -> Result<&[u8], PrintError> {
        Ok(self.shared_pdf()?.as_slice())
    }

    pub fn rasterize(&self, page: usize, scale: f32) -> Result<image::RgbaImage, PrintError> {
        pdf::rasterize(self, page, scale)
    }

    fn shared_pdf(&self) -> Result<&Arc<Vec<u8>>, PrintError> {
        if let Some(bytes) = self.pdf.get() {
            return Ok(bytes);
        }
        let bytes = pdf::write(self)?;
        Ok(self.pdf.get_or_init(|| Arc::new(bytes)))
    }
}

/// The fonts that documents and their page ask for and this computer does not have, by name.
/// One that is like each is drawn in its place.
pub fn missing_fonts<'a>(
    documents: impl IntoIterator<Item = &'a Document>,
    fields: &folio_format::Fields,
) -> Vec<&'static str> {
    let style = fields.house_style();
    let levels = style.heading_levels.iter().chain(&style.item_levels);
    let looks = levels.map(|level| level.text.font);
    let of_page = [
        Some(style.font),
        style.headings.font,
        style.paragraphs.text.font,
    ];
    let in_text = documents.into_iter().flat_map(|document| {
        let blocks = document.blocks();
        let nodes = blocks.flat_map(|block| std::iter::once(block).chain(block.descendants()));
        nodes.filter_map(|node| match node.kind() {
            folio_format::Kind::Font(font) => Some(font),
            _ => None,
        })
    });
    let names: std::collections::BTreeSet<_> = of_page
        .into_iter()
        .chain(looks)
        .flatten()
        .chain(in_text)
        .filter_map(|font| match font {
            folio_format::PageFont::Named(name) => Some(name),
            _ => None,
        })
        .collect();
    let mut shaper = shape::Shaper::new("", style);
    names
        .into_iter()
        .filter(|name| !shaper.has_font(name))
        .collect()
}

pub fn layout(document: &Document, resources: &dyn Resources) -> Result<PrintLayout, PrintError> {
    layout_documents(&[(None, document)], resources)
}

/// Lay out the supplied documents in order, starting each on a new page.
pub fn layout_documents(
    documents: &[(Option<&str>, &Document)],
    resources: &dyn Resources,
) -> Result<PrintLayout, PrintError> {
    let parts = documents.iter();
    let parts: Vec<_> = parts
        .map(|(file, document)| FolioPart::Document(*file, document))
        .collect();
    layout_folio(&parts, resources)
}

fn shaper(fields: &folio_format::Fields) -> shape::Shaper {
    let language = fields.language().map(str::trim);
    let language = language.filter(|tag| !tag.is_empty()).unwrap_or("en-US");
    let mut shaper = shape::Shaper::new(language, fields.house_style());
    if !fields.hyphenates() {
        shaper.keep_words_whole();
    }
    shaper
}

/// A document of the folio, on the pages that it says itself.
fn document_piece<'a>(
    path: Option<&str>,
    document: &'a Document,
    fields: &folio_format::Fields,
    resources: &dyn Resources,
    shaper: &shape::Shaper,
) -> projection::Piece<'a> {
    let cover = resources.cover(path);
    let own = resources.pages(path);
    let mut page = fields.page_setup(own).page();
    if cover.is_some() {
        page.columns = Default::default();
    }
    projection::Piece {
        notes: own.notes,
        ..piece(path, document, page, cover, shaper)
    }
}

/// A document as it is printed on these pages.
fn piece<'a>(
    path: Option<&str>,
    document: &'a Document,
    page: folio_format::Page,
    cover: Option<folio_format::Cover>,
    shaper: &shape::Shaper,
) -> projection::Piece<'a> {
    projection::Piece {
        path: path.map(Arc::from),
        document,
        page,
        cover,
        is_printed: true,
        notes: Default::default(),
        look: projection::Look {
            style: *shaper.style(),
            bold: false,
            alignment: parley::Alignment::Start,
            ink: match shaper.style().color {
                folio_format::TextColor::Black => pagination::INK,
                color => color.rgb(),
            },
            lead: None,
            accent: folio_format::ACCENT,
            cell_pad: folio_format::table::CELL_PAD_X,
            note_width: page.column_width(),
            bullet: "• ",
        },
    }
}

/// Puts everything on pages, with what stands around the text. `numbering` is for one that is
/// among other pages: how many come before it, and how many there are in all.
fn finish<'a>(
    mut projection: projection::Projection<'a>,
    pieces: &[projection::Piece<'a>],
    (documents, written): (&[(Option<&str>, &Document)], &numbers::Written<'_>),
    fields: &'a folio_format::Fields,
    resources: &dyn Resources,
    mut shaper: shape::Shaper,
    mut diagnostics: Vec<Diagnostic>,
    inserted: &[pagination::Inserted],
    numbering: Option<(usize, usize)>,
) -> Result<PrintLayout, PrintError> {
    let mut pages = pagination::paginate(
        &mut projection,
        fields.two_sided(),
        inserted,
        &mut diagnostics,
    )?;
    if pages.is_empty() {
        return Err(PrintError::NoDocuments);
    }
    if let Some((before, _)) = numbering {
        for page in &mut pages {
            page.number += before;
        }
    }
    let contents = pagination::number_contents(
        &mut pages,
        &projection.contents,
        pieces[0].look.ink,
        &mut shaper,
        &mut diagnostics,
    );
    let numbers = fields.line_numbers().map(|style| {
        numbers::number(
            &pages,
            documents,
            written,
            style,
            &mut shaper,
            &mut diagnostics,
        )
    });
    // Page setup has no place in the text, so problems point at its start.
    let source = SourceRange {
        part: documents[0].0.map(Arc::from),
        bytes: 0..0,
    };
    let lines = [fields.header(), fields.footer()];
    let mirrored = |lines: &[RunningLine; 2]| lines.clone().map(RunningLine::mirrored);
    // The front of a sheet, then its back.
    let lines = [lines.clone(), mirrored(&lines)];
    let count = pages.last().map_or(0, |page| page.number);
    let count = numbering.map_or(count, |(_, count)| count);
    let mut is_said = false;
    let running = pages
        .iter()
        .enumerate()
        .map(|(index, page)| {
            if page.kind != PageKind::Text {
                return Default::default();
            }
            // What the document says itself stands there instead.
            let own = page.running;
            let back = usize::from(fields.two_sided() && index % 2 == 1);
            let mut found = Vec::new();
            let running = [0, 1].map(|place: usize| {
                if own[place].is_some() {
                    return Vec::new();
                }
                shaper.running(
                    &lines[back][place],
                    (page.number, count),
                    page.setup.text_width(),
                    &source,
                    &mut found,
                )
            });
            // Pages repeat the same text, so report its problems once.
            if !std::mem::replace(&mut is_said, true) {
                diagnostics.append(&mut found);
            }
            running
        })
        .collect();
    let mut placed: HashMap<_, Arc<projection::OnPage>> = HashMap::new();
    for page in &mut pages {
        let setup = page.setup;
        let mut around = Page::default();
        for (place, index) in page.running.into_iter().enumerate() {
            let Some(index) = index else { continue };
            let width = setup.text_width();
            let key = (index, width.to_bits());
            let kept = placed.get(&key).filter(|own| !own.is_numbered).cloned();
            let own = kept.unwrap_or_else(|| {
                let mut found = Vec::new();
                let own = Arc::new(projection.running(
                    index,
                    pieces,
                    width,
                    (page.number, count),
                    fields,
                    resources,
                    &mut shaper,
                    &mut found,
                ));
                if placed.insert(key, own.clone()).is_none() {
                    diagnostics.append(&mut found);
                }
                own
            });
            let top = match place {
                0 => setup.header,
                _ => setup.height - setup.footer - own.unit.height - own.unit.space_below,
            };
            for apart in &own.apart {
                around.place(&apart.unit, apart.at.0, apart.at.1, None);
            }
            around.place(&own.unit, setup.left, top, None);
        }
        page.items.splice(..0, around.items);
    }
    let watermark = fields.watermark().map(|text| {
        // As long on a sideways page as on an upright one.
        let (width, height) = (pages[0].setup.width, pages[0].setup.height);
        let diagonal = width.hypot(height);
        shaper.watermark(text, diagonal * 0.7, &source, &mut diagnostics)
    });
    Ok(PrintLayout {
        title: projection.title,
        language: fields.language().map(str::to_owned),
        pages,
        running,
        watermark,
        numbers: numbers.unwrap_or_default(),
        black_numbers: fields.line_numbers().is_some_and(|style| style.black),
        links: projection.links,
        contents,
        diagnostics,
        formula_hints: projection.formula_hints,
        pdf: OnceLock::new(),
    })
}
