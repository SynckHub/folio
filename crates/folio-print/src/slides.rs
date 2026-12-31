//! Slides: things beside one another and below, and what somebody put on top.
//!
//! The widths of a slide follow from its text alone, so they come first. Then every text
//! is shaped once, in the width that it has, and its height says where the rest goes.

pub(crate) mod layers;
mod marks;
pub(crate) mod over;
mod paint;
pub mod parts;
mod windows;

use parts::SlideParts;
use windows::{ChartLook, Drawn, Window};

use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
};

use folio_format::{
    ACCENT, BlockAlignment, CellLook, Document, Fill, HouseStyle, Kind as Block, Page as Setup,
    PageFont, Resources, is_dark,
};
use parley::Alignment;
use slide_format::{Attributes, Deck, Dot, End, Id, Kind, Margin, Problem, Slide, Thing};

use crate::{
    AssetError, Diagnostic, DiagnosticKind, PrintError, PrintLayout, Rect, SourceRange,
    pagination::{Flow, INK, MUTED, Page, TableRow},
    pictures::{self, Picture},
    projection::{Link, Look, Piece, Projection, Section, project},
    shape::Shaper,
};

const TEXT_SIZE: f32 = 14.;
const WHITE: [u8; 3] = [255; 3];
/// The least height of a picture or a window in the layout.
const LEAST: f32 = 90.;
const STRIP: f32 = 22.;
const PAD: f32 = 8.;
/// As wide as in the editor, so that nothing moves when somebody starts to write.
const BULLET: &str = "•  ";
const CELL_PAD_X: f32 = 6.;
const CELL_PAD_Y: f32 = 4.;

/// A presentation on its pages, and where everything stands on them.
pub struct SlideDeck {
    /// The pages, one for each slide.
    pub print: PrintLayout,
    pub slides: Vec<SlideLayout>,
}

pub struct SlideLayout {
    /// In the order of the text, each before what it holds.
    pub things: Vec<PlacedThing>,
    /// What does not fit, covers something else or goes over the edge. The lines are those
    /// of the file.
    pub problems: Vec<Problem>,
    /// How large the slide is.
    pub size: (f32, f32),
    /// The slide, with what lies beside it where that is shown.
    pub bounds: Rect,
    /// Whose what is painted is.
    marks: Vec<layers::Mark>,
}

impl SlideLayout {
    pub fn get(&self, id: Id) -> Option<&PlacedThing> {
        self.things.iter().find(|thing| thing.id == id)
    }
}

#[derive(Clone, Debug)]
pub struct PlacedThing {
    pub id: Id,
    /// The room it has, and what it fills of that.
    pub room: Rect,
    pub rect: Rect,
    /// Where what it holds stands, without its frame and its title.
    pub inner: Rect,
    /// The least height that it can have in this width.
    pub needs: f32,
    /// Where a line starts and ends that goes from one place to another.
    pub ends: Option<[(f32, f32); 2]>,
    /// Its own lines among those of the page. Their sources are places in its text, with
    /// a line ending between two lines.
    pub lines: Range<usize>,
    /// How its text looks, and where it stands.
    pub text: Option<PlacedText>,
    /// The cells of a table that somebody can write in.
    pub cells: Vec<PlacedCell>,
}

/// What an editor needs to show a text just as the slide does.
#[derive(Clone, Copy, Debug)]
pub struct PlacedText {
    pub rect: Rect,
    pub style: HouseStyle,
    pub bold: bool,
    pub alignment: Option<BlockAlignment>,
    pub ink: [u8; 3],
    /// The first line is this much bigger, and has a colour of its own.
    pub lead: Option<(f32, [u8; 3])>,
}

#[derive(Clone, Debug)]
pub struct PlacedCell {
    pub row: usize,
    pub column: usize,
    /// Where its words are in the text of the table.
    pub source: Range<usize>,
    pub rect: Rect,
    /// The room of its words.
    pub inner: Rect,
    pub is_header: bool,
    pub alignment: Option<BlockAlignment>,
    /// How many rows and columns it covers.
    pub covers: (usize, usize),
    /// What it says about its look, and the colour that its words have.
    pub look: CellLook,
    pub ink: [u8; 3],
}

/// What is not drawn, because somebody has it in hand or is writing it. It keeps its room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hidden {
    pub id: Id,
    pub part: HiddenPart,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HiddenPart {
    All,
    Words,
    Cell { row: usize, column: usize },
}

/// The three corners of the head of an arrow, with its tip first. `None` where the line is too
/// short for one.
pub fn arrow_head(from: (f32, f32), tip: (f32, f32), thickness: f32) -> Option<[(f32, f32); 3]> {
    let (dx, dy) = (tip.0 - from.0, tip.1 - from.1);
    // As large as in other programs, also at the end of a line that is very thin.
    let (length, head) = (dx.hypot(dy), 3. * thickness.max(2.));
    if length < head {
        return None;
    }
    let (x, y) = (dx / length, dy / length);
    let base = (tip.0 - x * head, tip.1 - y * head);
    let half = head / 2.;
    let left = (base.0 - y * half, base.1 + x * half);
    let right = (base.0 + y * half, base.1 - x * half);
    Some([tip, left, right])
}

pub(crate) fn middle(rect: Rect) -> (f32, f32) {
    (rect.left + rect.width / 2., rect.top + rect.height / 2.)
}

/// Where a point goes that is turned to the right around another one.
pub fn turned(point: (f32, f32), around: (f32, f32), degrees: f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = (point.0 - around.0, point.1 - around.1);
    (around.0 + x * cos - y * sin, around.1 + x * sin + y * cos)
}

/// The places of a thing that a line can hold on to.
pub fn dots(thing: &Thing, rect: Rect) -> [(Dot, (f32, f32)); 4] {
    let outline = thing.outline(rect.width, rect.height);
    let on = |dot: Dot| {
        let (x, y) = dot.on(outline.as_ref(), rect.width, rect.height);
        turned((rect.left + x, rect.top + y), middle(rect), thing.turn())
    };
    Dot::ALL.map(|dot| (dot, on(dot)))
}

/// The room that something needs when it is turned around its middle.
pub fn turned_room(rect: Rect, degrees: f32) -> Rect {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    let width = rect.width * cos + rect.height * sin;
    let height = rect.width * sin + rect.height * cos;
    let (x, y) = middle(rect);
    Rect {
        left: x - width / 2.,
        top: y - height / 2.,
        width,
        height,
    }
}

/// The side of one square of a slide in points.
pub fn square(look: Option<&Attributes>) -> f32 {
    paper(look).0 / 16.
}

/// The colour of titles, first bars and big numbers.
pub fn accent(look: Option<&Attributes>) -> [u8; 3] {
    let own = look.and_then(|look| look.color("accent", ACCENT));
    own.unwrap_or(ACCENT)
}

/// The colour of texts on a light ground.
pub fn ink(look: Option<&Attributes>) -> [u8; 3] {
    look.and_then(|look| look.color("color", INK))
        .unwrap_or(INK)
}

fn paper(look: Option<&Attributes>) -> (f32, f32) {
    match look.and_then(|look| look.get("paper")) {
        Some("4:3") => (720., 540.),
        Some("A4") => (841.89, 595.276),
        Some("Letter") => (792., 612.),
        _ => (960., 540.),
    }
}

/// What a text belongs to.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Of {
    Thing(Id),
    /// The words of its `title`.
    Strip(Id),
    Footer,
    Number,
    Stamp,
}

/// How the presentation looks.
struct Style {
    width: f32,
    height: f32,
    font: PageFont,
    text: f32,
    accent: [u8; 3],
    ink: [u8; 3],
    line_spacing: Option<f32>,
    paragraph_spacing: Option<f32>,
    has_bold_titles: bool,
}

/// What a thing takes from the ones it stands in.
#[derive(Clone, Copy)]
struct Inherited {
    text: Option<f32>,
    font: Option<PageFont>,
    align: Option<Alignment>,
    color: Option<[u8; 3]>,
    /// What is behind it is dark.
    on_dark: bool,
    ground: [u8; 3],
    /// How high the room is of which it says a part, and the row that it fills, where the row
    /// says how high it is.
    room: f32,
    row: Option<f32>,
}

#[derive(Clone, Copy, Default)]
struct Insets {
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
}

impl Insets {
    fn across(self) -> f32 {
        self.left + self.right
    }
}

struct Prepared {
    of: Of,
    document: Document,
    width: f32,
    look: Look,
}

/// Whether nothing of it is on a slide of this size.
pub fn is_beside(rect: Rect, (width, height): (f32, f32)) -> bool {
    rect.left >= width - 1.
        || rect.top >= height - 1.
        || rect.left + rect.width <= 1.
        || rect.top + rect.height <= 1.
}

/// Where the file of a picture is.
pub fn picture_path(thing: &Thing) -> Option<String> {
    of_picture(thing, Block::Target)
}

/// What a picture shows, for somebody who does not see it.
pub fn picture_alt(thing: &Thing) -> Option<String> {
    Some(crate::projection::unescape(&of_picture(thing, Block::Alt)?))
}

/// The text of a picture that says something else of what it shows.
pub fn picture_saying(thing: &Thing, alt: &str) -> Option<String> {
    let path = picture_path(thing)?;
    let mut escaped = String::new();
    for letter in alt.chars() {
        if matches!(letter, '\\' | '[' | ']') {
            escaped.push('\\');
        }
        escaped.push(letter);
    }
    Some(format!("![{escaped}]({path})"))
}

fn of_picture(thing: &Thing, part: Block) -> Option<String> {
    let Kind::Picture(picture) = &thing.kind else {
        return None;
    };
    let document = folio_format::parse(picture);
    let mut blocks = document.blocks();
    let figure = blocks.find(|node| node.kind() == Block::Figure)?;
    let found = figure.children().find(|node| node.kind() == part)?;
    Some(found.text().to_owned())
}

/// The slides that others see, on their pages. What lies beside a slide is not printed.
pub fn layout_slides(deck: &Deck, resources: &dyn Resources) -> Result<SlideDeck, PrintError> {
    layout(deck, resources, Which::Printed, &[], None, Vec::new()).map(|(out, _)| out)
}

/// The slides that others see, as the folio comes out: each on its paper, or on a page of its own
/// size for a screen.
pub fn print_slides(deck: &Deck, resources: &dyn Resources) -> Result<PrintLayout, PrintError> {
    layout_among(deck, resources, Vec::new())
}

/// The same among other pages, whose links these are.
pub(crate) fn layout_among(
    deck: &Deck,
    resources: &dyn Resources,
    links: Vec<Link>,
) -> Result<PrintLayout, PrintError> {
    let (out, _) = layout(deck, resources, Which::Printed, &[], None, links)?;
    let mut print = out.print;
    if let Some(fields) = resources.fields().filter(|fields| !fields.is_for_screen()) {
        for page in &mut print.pages {
            let is_wide = page.setup.width >= page.setup.height;
            let paper = fields.page(is_wide);
            page.put_on((paper.width, paper.height));
        }
    }
    Ok(print)
}

/// What is on every slide, the hidden ones too, for a program that writes them in another
/// format.
pub fn slide_parts(
    deck: &Deck,
    resources: &dyn Resources,
) -> Result<(SlideDeck, Vec<SlideParts>), PrintError> {
    layout(deck, resources, Which::Parts, &[], None, Vec::new())
}

/// Only the slide with this number, from zero, as the one page. With a colour for what is around
/// it, the page also has what lies beside the slide, and measures [`SlideLayout::bounds`].
pub fn layout_slide(
    deck: &Deck,
    index: usize,
    resources: &dyn Resources,
    hidden: &[Hidden],
    around: Option<[u8; 3]>,
) -> Result<SlideDeck, PrintError> {
    let which = Which::One(index);
    layout(deck, resources, which, hidden, around, Vec::new()).map(|(out, _)| out)
}

/// Everything to correct in a presentation: what its text says, what is empty, what does not
/// fit, and what is missing. The hidden slides are in it too.
pub fn check_slides(deck: &Deck, resources: &dyn Resources) -> Vec<Problem> {
    let mut problems = deck.check();
    problems.extend(deck.unwritten());
    let mut all = deck.clone();
    let count = all.slides().count();
    for index in 0..count {
        if let Some(slide) = all.slide_mut(index) {
            slide.root.attributes.remove("hidden");
        }
    }
    let out = match layout_slides(&all, resources) {
        Ok(out) => out,
        Err(error) => {
            problems.push(Problem::new(1, error.to_string()));
            return problems;
        }
    };
    problems.extend(out.slides.into_iter().flat_map(|slide| slide.problems));
    let text = deck.text();
    let missing = out.print.diagnostics().iter().filter_map(missing);
    for (wanted, message) in missing.collect::<BTreeSet<_>>() {
        let lines = text.lines().enumerate();
        let mut lines = lines.filter(|(_, line)| line.contains(&wanted)).peekable();
        if lines.peek().is_none() {
            problems.push(Problem::new(1, message.clone()));
        }
        problems.extend(lines.map(|(index, _)| Problem::new(index + 1, message.clone())));
    }
    problems.sort_by_key(|problem| problem.line);
    problems
}

/// The lines of the slides whose lower half is empty: no fault, but they look bare. One with a
/// picture or a part of a sheet is not among them, as how high those are is not always known.
pub fn bare_slides(deck: &Deck, resources: &dyn Resources) -> Vec<usize> {
    let Ok(out) = layout_slides(deck, resources) else {
        return Vec::new();
    };
    let shown = deck
        .slides()
        .filter(|slide| !slide.root.attributes.has("hidden"));
    let bare = shown.zip(&out.slides).filter(|(slide, layout)| {
        let things = slide.root.all();
        let is_known = |thing: &&Thing| !matches!(thing.kind, Kind::Window(_) | Kind::Picture(_));
        let ends = layout.things.iter();
        let ends = ends.map(|thing| thing.rect.top + thing.rect.height);
        !is_special(slide)
            && slide.root.things.iter().any(Thing::has_words)
            && things.iter().all(is_known)
            && ends.fold(0., f32::max) <= layout.size.1 / 2.
    });
    bare.filter_map(|(slide, _)| slide.root.line()).collect()
}

/// What a line has that shows something that is not there, and what to say of it.
fn missing(diagnostic: &Diagnostic) -> Option<(String, String)> {
    Some(match &diagnostic.kind {
        DiagnosticKind::MissingAsset { path, error } => {
            use std::io::ErrorKind::{NotFound, PermissionDenied};
            let kind = match error {
                AssetError::Read(error) => Some(error.kind()),
                _ => None,
            };
            let message = match kind {
                Some(NotFound) => format!("there is no picture `{path}` here"),
                // Whoever asks cannot see the pictures.
                Some(PermissionDenied) => return None,
                _ => format!("the picture `{path}` cannot be shown: {error}"),
            };
            (path.clone(), message)
        }
        DiagnosticKind::UnfilledField(name) => (
            format!("{{{{{name}"),
            format!("the field `{name}` has no value"),
        ),
        DiagnosticKind::UnfilledFormula(expression) => (
            expression.clone(),
            format!("the calculation `{expression}` has a field without a value"),
        ),
        DiagnosticKind::FormulaError(error) => {
            ("{{=".into(), format!("a calculation fails: {error}"))
        }
        DiagnosticKind::UnresolvedCrossReference(name) => (
            format!("(#{name})"),
            format!("nothing here has the name `#{name}`"),
        ),
        DiagnosticKind::MissingGlyph(text) => {
            (text.clone(), format!("no font has the character `{text}`"))
        }
        // The words of slides do not repeat.
        DiagnosticKind::TallTableRow | DiagnosticKind::NotRepeated(_) => return None,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    /// Those that others see.
    Printed,
    One(usize),
    /// All of them, with their parts.
    Parts,
    /// Only what lies on the first one, on a page of this size in points.
    Over((f32, f32)),
}

fn layout(
    deck: &Deck,
    resources: &dyn Resources,
    which: Which,
    hidden: &[Hidden],
    around: Option<[u8; 3]>,
    links: Vec<Link>,
) -> Result<(SlideDeck, Vec<SlideParts>), PrintError> {
    let look = deck.look();
    let (width, height) = paper(look);
    let style = Style {
        width,
        height,
        font: look
            .and_then(|look| look.get("font"))
            .and_then(PageFont::from_name)
            .unwrap_or_default(),
        text: look
            .and_then(Attributes::text_size)
            .map_or(TEXT_SIZE, |size| size as f32),
        accent: accent(look),
        ink: ink(look),
        line_spacing: look.and_then(Attributes::line_spacing),
        paragraph_spacing: look.and_then(Attributes::paragraph_spacing),
        has_bold_titles: look.and_then(|look| look.get("titles")) != Some("regular"),
    };
    let none = folio_format::Fields::default();
    let fields = resources.fields().unwrap_or(&none);
    let mut shaper = Shaper::new(
        fields.language().map(str::trim).unwrap_or("en-US"),
        style.house(style.text * 0.75),
    );
    if which == Which::Parts {
        shaper.keep_words_whole();
    }
    let mut diagnostics = Vec::new();
    let mut print = PrintLayout::new(fields.value("title").map(str::to_owned), links);
    print.language = fields.language().map(str::to_owned);
    let mut slides = Vec::new();
    let mut parts = Vec::new();
    let empty = Attributes::default();
    let slides_in_print = deck.slides().enumerate();
    let slides_in_print = slides_in_print.filter(|(index, slide)| match which {
        Which::One(only) => only == *index,
        Which::Printed => !slide.is_hidden(),
        Which::Parts | Which::Over(_) => true,
    });
    for (index, slide) in slides_in_print {
        let mut slide = slide.without_notes().into_owned();
        let windows = windows::open(&mut slide, resources);
        let mut layout = Layout {
            windows,
            chart_looks: HashMap::new(),
            charts: HashMap::new(),
            shaper: &mut shaper,
            diagnostics: Vec::new(),
            style: &style,
            slide: &slide,
            look: look.unwrap_or(&empty),
            resources,
            widths: HashMap::new(),
            insets: HashMap::new(),
            hidden,
            around,
            is_over: matches!(which, Which::Over(_)),
            looks: HashMap::new(),
            prepared: Vec::new(),
            texts: HashMap::new(),
            pictures: HashMap::new(),
            notes: Vec::new(),
            things: Vec::new(),
            tables: HashMap::new(),
            free_notes: Vec::new(),
            lines: Vec::new(),
            marks: Vec::new(),
            problems: Vec::new(),
        };
        layout.prepare(deck.number(index));
        let prepared = std::mem::take(&mut layout.prepared);
        let pieces: Vec<_> = prepared
            .iter()
            .map(|text| Piece {
                path: None,
                document: &text.document,
                page: Setup {
                    width: text.width,
                    height: style.height,
                    ..blank()
                },
                notes: Default::default(),
                cover: None,
                is_printed: true,
                look: text.look,
            })
            .collect();
        let mut page = Page {
            setup: Setup {
                width: style.width,
                height: style.height,
                ..blank()
            },
            number: match which {
                Which::One(only) => only + 1,
                _ => print.pages.len() + 1,
            },
            ..Page::default()
        };
        if !pieces.is_empty() {
            let Projection {
                sections,
                notes,
                links,
                formula_hints,
                ..
            } = project(
                &pieces,
                fields,
                resources,
                layout.shaper,
                &mut diagnostics,
                std::mem::take(&mut print.links),
                Default::default(),
            );
            layout.texts = prepared.iter().map(|text| text.of).zip(sections).collect();
            layout.notes = notes;
            print.links = links;
            print.formula_hints.extend(formula_hints);
        }
        layout.place();
        let bounds = layout.bounds();
        if which == Which::Parts {
            parts.push(layout.parts(&print.links));
        }
        layout.paint(&mut page, bounds);
        layout.report(&page);
        for item in &mut page.items {
            item.x -= bounds.left;
            item.y -= bounds.top;
        }
        (page.setup.width, page.setup.height) = match which {
            Which::Over(size) => size,
            _ => (bounds.width, bounds.height),
        };
        let marks = std::mem::take(&mut layout.marks);
        diagnostics.append(&mut layout.diagnostics);
        diagnostics.extend(layout.missing_pictures());
        slides.push(SlideLayout {
            things: layout.things,
            problems: layout.problems,
            size: (width, height),
            bounds,
            marks,
        });
        print.pages.push(page);
        print.running.push(Default::default());
    }
    print.diagnostics = diagnostics;
    Ok((SlideDeck { print, slides }, parts))
}

fn blank() -> Setup {
    Setup {
        width: 0.,
        height: 0.,
        top: 0.,
        bottom: 0.,
        left: 0.,
        right: 0.,
        header: 0.,
        footer: 0.,
        columns: Default::default(),
    }
}

fn block_alignment(alignment: Alignment) -> Option<BlockAlignment> {
    match alignment {
        Alignment::Center => Some(BlockAlignment::Center),
        Alignment::Right | Alignment::End => Some(BlockAlignment::Right),
        _ => None,
    }
}

impl Look {
    /// Of a text that stands here.
    fn at(&self, rect: Rect) -> PlacedText {
        PlacedText {
            rect,
            style: self.style,
            bold: self.bold,
            alignment: block_alignment(self.alignment),
            ink: self.ink,
            lead: self.lead,
        }
    }
}

impl Style {
    fn house(&self, size: f32) -> HouseStyle {
        HouseStyle {
            font: self.font,
            size,
            ..HouseStyle::default()
        }
    }

    /// Lengths are for a page 960 points wide.
    fn scaled(&self, length: f32) -> f32 {
        length * self.width / 960.
    }

    fn square(&self) -> f32 {
        self.width / 16.
    }

    /// The logo stands at the right of this room.
    fn logo_room(&self) -> Rect {
        let area = self.area();
        let height = self.scaled(26.);
        Rect {
            left: area.left + area.width - 4. * height,
            top: self.scaled(26.),
            width: 4. * height,
            height,
        }
    }

    /// The room for what is in the layout.
    fn area(&self) -> Rect {
        let side = self.scaled(42.);
        let top = self.scaled(30.);
        Rect {
            left: side,
            top,
            width: self.width - 2. * side,
            height: self.height - top - self.scaled(42.),
        }
    }
}

struct Layout<'a> {
    style: &'a Style,
    slide: &'a Slide,
    look: &'a Attributes,
    resources: &'a dyn Resources,
    /// How wide each thing is, with its frame.
    widths: HashMap<Id, f32>,
    insets: HashMap<Id, Insets>,
    hidden: &'a [Hidden],
    around: Option<[u8; 3]>,
    /// Its things lie on something else than a slide.
    is_over: bool,
    /// How the text of each thing looks.
    looks: HashMap<Id, Look>,
    prepared: Vec<Prepared>,
    texts: HashMap<Of, Section>,
    pictures: HashMap<Id, Result<Picture, (String, crate::AssetError)>>,
    notes: Vec<crate::pagination::Unit>,
    things: Vec<PlacedThing>,
    tables: HashMap<Id, TableGrid>,
    /// The notes that nobody gave a place, with what they point at and lie on.
    free_notes: Vec<(&'a Thing, Option<Rect>, Rect)>,
    /// Lines wait for what they hold on to, with the corner that they are measured from.
    lines: Vec<(&'a Thing, (f32, f32))>,
    marks: Vec<layers::Mark>,
    problems: Vec<Problem>,
    /// What the windows show.
    windows: HashMap<Id, Window>,
    chart_looks: HashMap<Id, ChartLook>,
    charts: HashMap<Id, Drawn>,
    shaper: &'a mut Shaper,
    diagnostics: Vec<Diagnostic>,
}

/// Where the cells of a table stand.
struct TableGrid {
    columns: Vec<f32>,
    rows: Vec<f32>,
}

fn is_special(slide: &Slide) -> bool {
    let attributes = &slide.root.attributes;
    attributes.has("cover") || attributes.has("section")
}

/// A form that has no words.
fn is_bare(thing: &Thing) -> bool {
    thing.shape().is_some() && !thing.has_words()
}

/// It takes the room that is left.
fn grows(thing: &Thing) -> bool {
    match thing.kind {
        Kind::Window(_) | Kind::Picture(_) => true,
        Kind::Row | Kind::Column => thing
            .things
            .iter()
            .any(|kid| !kid.is_placed() && grows(kid)),
        _ => false,
    }
}

impl<'a> Layout<'a> {
    // ---- What has which width, and how its text looks ----

    fn prepare(&mut self, number: Option<usize>) {
        let root = &self.slide.root;
        let accent = self.style.accent;
        let fill = self.background().map(|fill| fill.mean());
        let area = self.style.area();
        let inherited = Inherited {
            room: area.height,
            row: None,
            font: None,
            text: None,
            align: None,
            color: None,
            on_dark: fill.is_some_and(is_dark),
            ground: fill.unwrap_or(WHITE),
        };
        for thing in &root.things {
            let width = self.placed_width(thing).unwrap_or(area.width);
            self.prepare_thing(thing, width, inherited);
        }
        let small = self.style.text * 0.64;
        let ink = if inherited.on_dark { WHITE } else { MUTED };
        if let Some(stamp) = self.look.get("stamp") {
            let red = if inherited.on_dark {
                WHITE
            } else {
                [0xc6, 0x28, 0x28]
            };
            self.say(Of::Stamp, stamp, area.width, small, red, Alignment::Right);
        }
        if is_special(self.slide) {
            return;
        }
        if let Some(footer) = self.look.get("footer") {
            self.say(
                Of::Footer,
                footer,
                area.width * 0.7,
                small,
                ink,
                Alignment::Left,
            );
        }
        if let Some(number) = number.filter(|_| self.look.get("numbers") != Some("no")) {
            let ink = if inherited.on_dark { WHITE } else { accent };
            self.say(
                Of::Number,
                &number.to_string(),
                area.width * 0.2,
                small,
                ink,
                Alignment::Right,
            );
        }
    }

    /// The colour of the whole slide. One that divides a presentation has the accent.
    fn background(&self) -> Option<Fill> {
        let root = &self.slide.root;
        let accent = self.style.accent;
        // Nothing is behind it.
        let own = root
            .attributes
            .fill(accent)
            .map(|own| Fill { opacity: 1., ..own });
        let is_section = root.attributes.has("section");
        own.or(is_section.then_some(Fill::plain(accent, 1.)))
    }

    fn say(
        &mut self,
        of: Of,
        text: &str,
        width: f32,
        size: f32,
        ink: [u8; 3],
        alignment: Alignment,
    ) {
        self.prepared.push(Prepared {
            of,
            document: folio_format::parse_plain_text(text),
            width,
            look: Look {
                style: self.style.house(size),
                bold: false,
                alignment,
                ink,
                lead: None,
                accent: self.style.accent,
                cell_pad: CELL_PAD_X,
                note_width: self.style.area().width,
                bullet: BULLET,
            },
        });
    }

    /// How wide a thing is that has a place of its own.
    fn placed_width(&self, thing: &Thing) -> Option<f32> {
        if !thing.is_placed() {
            return None;
        }
        if thing.line_ends().is_some() {
            return Some(0.);
        }
        let squares = thing
            .attributes
            .box_size()
            .map_or(if thing.kind.is_mark() { 2.6 } else { 6. }, |(width, _)| {
                width as f32
            });
        // What has no words can be as small as a dot.
        let is_small = is_bare(thing) || matches!(thing.kind, Kind::Picture(_));
        let least = if is_small { 1. } else { 16. };
        Some((squares * self.style.square()).max(least))
    }

    fn prepare_thing(&mut self, thing: &Thing, width: f32, from: Inherited) {
        let style = self.style;
        let attributes = &thing.attributes;
        self.widths.insert(thing.id, width);
        let fill = attributes.fill(style.accent).map(|fill| fill.mean());
        let is_note = thing.kind == Kind::Note;
        let ground = match fill {
            Some(fill) => {
                // Much of what is behind it can be seen.
                let part = attributes.opacity();
                let mixed =
                    |own: u8, behind: u8| f32::from(own) * part + f32::from(behind) * (1. - part);
                std::array::from_fn(|at| mixed(fill[at], from.ground[at]) as u8)
            }
            None if is_note => WHITE,
            None => from.ground,
        };
        let on_dark = is_dark(ground);
        let shape = thing.shape();
        let title = attributes.get("title").filter(|_| shape.is_none());
        let has_title = title.is_some();
        let is_framed = fill.is_some() || attributes.border().flatten().is_some();
        let pad = match (&thing.kind, is_framed || has_title) {
            (Kind::Note, _) => 5.,
            (Kind::Line | Kind::Circle | Kind::Frame, _) | (_, false) => 0.,
            // What is around a picture is around all of it.
            (Kind::Picture(_), _) => 0.,
            (Kind::Window(_) | Kind::Table, true) if !is_framed => 0.,
            _ => PAD,
        };
        let margin = attributes.margin().filter(|_| thing.kind.is_text());
        let around = margin.map(|margin| match margin {
            Margin::Around(around) => around,
            Margin::Sides(_) => pad,
        });
        let pad = around.unwrap_or(pad);
        let insets = Insets {
            top: pad.max(if has_title { 4. } else { 0. }) + if has_title { STRIP } else { 0. },
            right: pad,
            bottom: pad,
            left: pad,
        };
        let share = attributes.share("height");
        let share = share.map(|share| from.room * share as f32 / 100.);
        let known = match attributes.box_size().filter(|_| thing.is_placed()) {
            Some((_, height)) => Some(height as f32 * style.square()),
            None => share.or(from.row),
        };
        let insets = shape.map_or(insets, |shape| {
            // Without one the height follows from the words.
            let height = known.unwrap_or(style.text * 3.);
            let margins = shape.margins(width, height, around.unwrap_or(slide_format::PAD));
            let (top, bottom) = match attributes.flips() {
                (_, true) => (margins.bottom, margins.top),
                _ => (margins.top, margins.bottom),
            };
            Insets {
                top,
                right: margins.side,
                bottom,
                left: margins.side,
            }
        });
        let insets = match margin {
            Some(Margin::Sides([top, right, bottom, left])) => Insets {
                top: top + if has_title { STRIP } else { 0. },
                right,
                bottom,
                left,
            },
            _ => insets,
        };
        self.insets.insert(thing.id, insets);
        let color = attributes.color("color", style.accent);
        let inherited = Inherited {
            room: known.unwrap_or(from.room),
            row: known.filter(|_| thing.kind == Kind::Row),
            text: attributes.text_size().map(|size| size as f32).or(from.text),
            font: attributes
                .get("font")
                .and_then(PageFont::from_name)
                .or(from.font),
            align: match attributes.get("align") {
                Some("left") => Some(Alignment::Left),
                Some("center") => Some(Alignment::Center),
                Some("right") => Some(Alignment::Right),
                Some("justify") => Some(Alignment::Justify),
                _ => from.align,
            },
            // A colour for text on another ground is not for this one.
            color: color.or(from.color.filter(|_| fill.is_none() && !is_note)),
            on_dark,
            ground,
        };
        let inner = (width - insets.across()).max(1.);
        if let Some(title) = title {
            let size = style.text * 0.86;
            self.say(
                Of::Strip(thing.id),
                title,
                (width - 2. * PAD).max(1.),
                size,
                WHITE,
                Alignment::Left,
            );
            self.prepared.last_mut().unwrap().look.bold = true;
        }
        let ink = inherited
            .color
            .unwrap_or(if on_dark { WHITE } else { style.ink });
        self.prepare_text(thing, inner, inherited, ink);
        if thing.kind == Kind::Row {
            for (kid, width) in thing.things.iter().zip(self.row_widths(thing, inner)) {
                let width = self.placed_width(kid).unwrap_or(width);
                self.prepare_thing(kid, width, inherited);
            }
        } else {
            for kid in &thing.things {
                let width = self.placed_width(kid).unwrap_or(if thing.kind.is_ground() {
                    2.6 * style.square()
                } else {
                    inner
                });
                self.prepare_thing(kid, width, inherited);
            }
        }
    }

    fn prepare_text(&mut self, thing: &Thing, width: f32, from: Inherited, ink: [u8; 3]) {
        let style = self.style;
        let is_cover = is_special(self.slide);
        let accent = if from.on_dark { WHITE } else { style.accent };
        let mut lead = None;
        let mut bold = false;
        let mut ink = ink;
        let mut alignment = from.align.unwrap_or(Alignment::Start);
        let quiet = if from.on_dark { WHITE } else { MUTED };
        let quiet = from.color.unwrap_or(quiet);
        // The part that its text is of the text of the presentation.
        let (scale, is_inherited) = match &thing.kind {
            Kind::Title => {
                bold = style.has_bold_titles;
                ink = from.color.unwrap_or(accent);
                (if is_cover { 2.6 } else { 1.7 }, false)
            }
            Kind::Subtitle => {
                ink = quiet;
                (if is_cover { 1.4 } else { 1.14 }, false)
            }
            Kind::Number => {
                lead = Some((3., from.color.unwrap_or(accent)));
                ink = quiet;
                (0.86, true)
            }
            Kind::Source => {
                ink = quiet;
                (0.64, false)
            }
            Kind::Note => {
                alignment = from.align.unwrap_or(Alignment::Center);
                (0.79, false)
            }
            Kind::Table => (0.86, true),
            Kind::Text if is_cover => {
                ink = quiet;
                (1.14, true)
            }
            Kind::Text => (1., true),
            Kind::Window(_) if self.chart(thing.id).is_some() => {
                self.prepare_chart(thing, from);
                return;
            }
            Kind::Window(name) => {
                self.say(
                    Of::Thing(thing.id),
                    name,
                    width,
                    style.text * 0.86,
                    MUTED,
                    Alignment::Center,
                );
                return;
            }
            Kind::Picture(_) => {
                self.load(thing);
                return;
            }
            _ => return,
        };
        let own = thing.attributes.text_size().map(|size| size as f32);
        let size = own
            .or(from.text.filter(|_| is_inherited))
            .unwrap_or(style.text * scale);
        let is_text = matches!(thing.kind, Kind::Text | Kind::Note);
        let usual = if thing.kind == Kind::Title { 0.92 } else { 1. };
        let line_spacing = thing.attributes.line_spacing().or(style.line_spacing);
        let between = style.paragraph_spacing.unwrap_or(size * 0.35);
        let paragraph_spacing = thing.attributes.paragraph_spacing();
        let look = Look {
            style: HouseStyle {
                line_spacing: line_spacing.unwrap_or(usual),
                paragraph_spacing: paragraph_spacing.unwrap_or(if is_text { between } else { 0. }),
                font: from.font.unwrap_or(style.font),
                ..style.house(size)
            },
            bold,
            alignment,
            ink,
            lead,
            accent: style.accent,
            cell_pad: CELL_PAD_X,
            note_width: style.area().width,
            bullet: BULLET,
        };
        self.looks.insert(thing.id, look);
        self.prepared.push(Prepared {
            of: Of::Thing(thing.id),
            document: folio_format::parse(&thing.lines.join("\n")),
            width,
            look,
        });
    }

    fn load(&mut self, thing: &Thing) {
        if !matches!(thing.kind, Kind::Picture(_)) {
            return;
        }
        let target = picture_path(thing).unwrap_or_default();
        let image = pictures::load(self.resources, &target, thing.attributes.crop())
            .map_err(|error| (target, error));
        self.pictures.insert(thing.id, image);
    }

    fn missing_pictures(&self) -> Vec<Diagnostic> {
        let missing = self
            .pictures
            .values()
            .filter_map(|picture| picture.as_ref().err());
        missing
            .map(|(path, error)| Diagnostic {
                kind: DiagnosticKind::MissingAsset {
                    path: path.clone(),
                    error: error.clone(),
                },
                source: SourceRange {
                    part: None,
                    bytes: 0..0,
                },
            })
            .collect()
    }

    /// The width of each thing in a row. One that somebody put elsewhere keeps its gap.
    fn row_widths(&self, row: &Thing, width: f32) -> Vec<f32> {
        let kids = &row.things;
        let is_line = |kid: &&Thing| kid.kind == Kind::Line;
        let lines = kids.iter().filter(is_line).count() as f32;
        let gaps = self.gap(row) * kids.len().saturating_sub(1) as f32;
        let room = (width - gaps - lines).max(1.);
        let shares: Vec<_> = kids
            .iter()
            .map(|kid| kid.attributes.share("width").unwrap_or(0.) as f32)
            .collect();
        let others: Vec<_> = kids
            .iter()
            .zip(&shares)
            .filter(|(kid, _)| !is_line(kid))
            .collect();
        let total: f32 = others.iter().map(|(_, share)| **share).sum();
        let free = others.iter().filter(|(_, share)| **share == 0.).count() as f32;
        // Those without a width keep a tenth at least.
        let most = 100. - free * 10.;
        let scale = if free == 0. {
            100. / total.max(1.)
        } else if total > most {
            most.max(0.) / total
        } else {
            1.
        };
        let rest = if free == 0. {
            0.
        } else {
            (100. - total * scale) / free
        };
        kids.iter()
            .zip(shares)
            .map(|(kid, share)| match (&kid.kind, share) {
                (Kind::Line, _) => 1.,
                (_, 0.) => room * rest / 100.,
                (_, share) => room * share * scale / 100.,
            })
            .collect()
    }

    // ---- Where everything goes ----

    fn gap(&self, group: &Thing) -> f32 {
        self.style.scaled(match group.kind {
            Kind::Slide => 16.,
            Kind::Row => 24.,
            _ => 12.,
        })
    }

    /// The room between two things of a group, one below the other.
    fn gap_between(&self, group: &Thing, above: &Thing) -> f32 {
        if above.kind == Kind::Title && group.things.iter().any(|kid| kid.kind == Kind::Subtitle) {
            return self
                .style
                .scaled(if is_special(self.slide) { 10. } else { 3. });
        }
        self.gap(group)
    }

    fn text_height(&self, of: Of) -> f32 {
        let height = self.texts.get(&of).map_or(0., section_height);
        // Somebody will write in an empty text, so there is room for a line.
        match of {
            Of::Thing(id) if height == 0. => self.looks.get(&id).map_or(0., |look| {
                crate::line_height(look.style) * look.lead.map_or(1., |(times, _)| times)
            }),
            _ => height,
        }
    }

    /// The least height that a thing needs, with its frame.
    fn needs(&self, thing: &Thing) -> f32 {
        if thing.is_placed() && is_bare(thing) {
            return 1.;
        }
        let insets = self.insets[&thing.id];
        let height = match &thing.kind {
            Kind::Window(_) | Kind::Picture(_) => LEAST,
            Kind::Line => 1.,
            Kind::Circle | Kind::Frame => 16.,
            Kind::Row => {
                let kids = thing.things.iter().filter(|kid| !kid.is_placed());
                kids.map(|kid| self.needs(kid)).fold(0., f32::max)
            }
            Kind::Slide | Kind::Column => {
                self.stack_needs(thing, &thing.things.iter().collect::<Vec<_>>())
            }
            _ => self.text_height(Of::Thing(thing.id)),
        };
        height + insets.top + insets.bottom
    }

    /// The most height that a thing can use.
    fn most(&self, thing: &Thing) -> f32 {
        let insets = self.insets[&thing.id];
        let needs = self.needs(thing);
        let kids = || thing.things.iter().filter(|kid| !kid.is_placed());
        match &thing.kind {
            Kind::Window(_) => f32::MAX,
            Kind::Picture(_) => match &self.pictures[&thing.id] {
                Ok(picture) => {
                    let (w, h) = picture.size();
                    let width = self.widths[&thing.id] - insets.across();
                    (width * h / w + insets.top + insets.bottom).max(needs)
                }
                Err(_) => f32::MAX,
            },
            // Its rows can stand further apart, but not so far that they fall apart.
            Kind::Table => needs * 1.6,
            Kind::Row => kids().map(|kid| self.most(kid)).fold(needs, f32::max),
            Kind::Column => {
                let more = kids()
                    .map(|kid| self.most(kid) - self.needs(kid))
                    .sum::<f32>();
                needs + more
            }
            _ => needs,
        }
    }

    fn stack_needs(&self, group: &Thing, kids: &[&Thing]) -> f32 {
        let mut height = 0.;
        for (index, kid) in kids.iter().enumerate() {
            height += self.slot(kid);
            if index + 1 < kids.len() {
                height += self.gap_between(group, kid);
            }
        }
        height
    }

    /// The height of a thing in its column. One that somebody put elsewhere keeps it.
    fn slot(&self, thing: &Thing) -> f32 {
        match thing.attributes.box_size() {
            Some((_, height)) if thing.is_placed() => height as f32 * self.style.square(),
            _ => self.needs(thing),
        }
    }

    fn place(&mut self) {
        let slide = self.slide;
        let root = &slide.root;
        let mut area = self.style.area();
        let is_placed = |thing: &&Thing| thing.is_placed();
        let (feet, kids): (Vec<_>, Vec<_>) = root
            .things
            .iter()
            .filter(|thing| !is_placed(thing))
            .partition(|thing| thing.kind == Kind::Source);
        let mut foot = area.top + area.height;
        for thing in feet.iter().rev() {
            let height = self.needs(thing);
            foot -= height;
            let rect = Rect {
                left: area.left,
                top: foot,
                width: area.width,
                height,
            };
            self.put(thing, rect);
        }
        let notes: f32 = self.notes.iter().map(|note| note.height).sum();
        foot -= notes;
        if foot < area.top + area.height {
            foot -= self.style.scaled(8.);
        }
        area.height = foot - area.top;
        if is_special(slide) {
            area.left += self.style.scaled(24.);
        }
        let needs = self.stack_needs(root, &kids);
        if needs > area.height + 1. {
            let squares = (needs - area.height) / self.style.square();
            let message = format!(
                "there is too much on this slide: it needs {squares:.1} squares more. \
                 Take something out, or give a text a smaller `size`"
            );
            self.problem(root, message);
        }
        self.stack(root, &kids, area);
        for thing in root.things.iter().filter(is_placed) {
            self.put_there(thing, (0., 0.));
        }
        for (note, target, ground) in std::mem::take(&mut self.free_notes) {
            let rect = self.beside(note, target, ground);
            self.put(note, rect);
        }
        // What lines hold on to has its place now.
        for (line, corner) in std::mem::take(&mut self.lines) {
            self.put_line(line, corner);
        }
        let order: HashMap<_, _> = root
            .all()
            .iter()
            .enumerate()
            .map(|(index, thing)| (thing.id, index))
            .collect();
        self.things.sort_by_key(|thing| order[&thing.id]);
    }

    /// One below the other. What can grow shares the room that is left.
    fn stack(&mut self, group: &Thing, kids: &[&'a Thing], room: Rect) {
        let mut heights: Vec<_> = kids
            .iter()
            .map(|kid| {
                let share = kid.attributes.share("height").unwrap_or(0.) as f32;
                self.slot(kid).max(room.height * share / 100.)
            })
            .collect();
        let gaps: Vec<_> = kids
            .iter()
            .map(|kid| self.gap_between(group, kid))
            .collect();
        let last_gap = gaps.last().copied().unwrap_or(0.);
        let used = heights.iter().sum::<f32>() + gaps.iter().sum::<f32>() - last_gap;
        let mut free = (room.height - used).max(0.);
        // Tables only get what windows and pictures leave.
        for is_growing in [true, false] {
            let mut most: Vec<_> = kids
                .iter()
                .zip(&heights)
                .map(|(kid, height)| {
                    let is_fixed = kid.is_placed() || kid.attributes.share("height").is_some();
                    let can_grow = !is_fixed && grows(kid) == is_growing;
                    if can_grow {
                        (self.most(kid) - height).max(0.)
                    } else {
                        0.
                    }
                })
                .collect();
            // Equal parts, until one has all it can use.
            loop {
                let count = most.iter().filter(|most| **most > 0.1).count();
                if count == 0 || free < 0.1 {
                    break;
                }
                let part = free / count as f32;
                for (height, most) in heights.iter_mut().zip(&mut most) {
                    if *most > 0.1 {
                        let more = part.min(*most);
                        *height += more;
                        *most -= more;
                        free -= more;
                    }
                }
            }
        }
        let mut top = room.top;
        // A cover has in the middle what it says.
        let is_cover = group.kind == Kind::Slide && is_special(self.slide);
        let vertical = group.attributes.get("vertical");
        top += match vertical.or(is_cover.then_some("middle")) {
            Some("middle") => free / 2.,
            Some("bottom") => free,
            _ => 0.,
        };
        for ((kid, height), gap) in kids.iter().zip(heights).zip(gaps) {
            if !kid.is_placed() {
                self.put(
                    kid,
                    Rect {
                        top,
                        height,
                        ..room
                    },
                );
            }
            top += height + gap;
        }
    }

    /// Put a thing where somebody wants it, from the corner of what it lies on.
    fn put_there(&mut self, thing: &'a Thing, corner: (f32, f32)) {
        if thing.line_ends().is_some() {
            self.lines.push((thing, corner));
            return;
        }
        let Some((x, y)) = thing.attributes.at() else {
            return;
        };
        let square = self.style.square();
        let least = self.needs(thing);
        let height = match (thing.attributes.box_size(), &thing.kind) {
            (Some((_, height)), _) => height as f32 * square,
            (None, Kind::Window(_) | Kind::Picture(_)) => 3. * square,
            _ => least,
        };
        let is_text = !matches!(thing.kind, Kind::Window(_) | Kind::Picture(_));
        let rect = Rect {
            left: corner.0 + x as f32 * square,
            top: corner.1 + y as f32 * square,
            width: self.widths[&thing.id],
            height: if is_text { height.max(least) } else { height },
        };
        self.put(thing, rect);
    }

    /// A line goes from one place or thing to another. It is not there if one of the things is
    /// not.
    fn put_line(&mut self, thing: &'a Thing, corner: (f32, f32)) {
        let square = self.style.square();
        let place = |end: &End| match end {
            End::At(x, y) => Some((corner.0 + *x as f32 * square, corner.1 + *y as f32 * square)),
            End::On(name, dot) => {
                let on = self.slide.named(name)?;
                let placed = self.things.iter().find(|placed| placed.id == on.id)?;
                let dots = dots(on, placed.rect).into_iter();
                dots.into_iter()
                    .find(|(own, _)| own == dot)
                    .map(|(_, at)| at)
            }
        };
        let ends = thing.line_ends();
        let Some([Some(from), Some(to)]) = ends.map(|ends| [place(&ends[0]), place(&ends[1])])
        else {
            return;
        };
        let rect = Rect {
            left: from.0.min(to.0),
            top: from.1.min(to.1),
            width: (to.0 - from.0).abs(),
            height: (to.1 - from.1).abs(),
        };
        self.put(thing, rect);
        if let Some(line) = self.things.last_mut() {
            line.ends = Some([from, to]);
        }
    }

    fn inner(&self, thing: &Thing, room: Rect) -> Rect {
        let insets = self.insets[&thing.id];
        Rect {
            left: room.left + insets.left,
            top: room.top + insets.top,
            width: (room.width - insets.across()).max(1.),
            height: (room.height - insets.top - insets.bottom).max(1.),
        }
    }

    fn put(&mut self, thing: &'a Thing, room: Rect) {
        let mut rect = room;
        let attributes = &thing.attributes;
        if (thing.kind.is_text() || thing.kind == Kind::Table)
            && !thing.is_framed()
            && !attributes.has("title")
            && !thing.is_placed()
        {
            rect.height = match thing.kind {
                Kind::Table => self.most(thing),
                _ => self.needs(thing),
            }
            .min(room.height);
            rect.top += match attributes.get("vertical") {
                Some("middle") => (room.height - rect.height) / 2.,
                Some("bottom") => room.height - rect.height,
                _ => 0.,
            };
        }
        let inner = self.inner(thing, rect);
        self.things.push(PlacedThing {
            id: thing.id,
            room,
            rect,
            inner,
            needs: self.needs(thing),
            ends: None,
            lines: 0..0,
            text: None,
            cells: Vec::new(),
        });
        match thing.kind {
            Kind::Row => {
                let widths = self.row_widths(thing, inner.width);
                let mut left = inner.left;
                for (kid, width) in thing.things.iter().zip(widths) {
                    if !kid.is_placed() {
                        // Beside something high, the rows of a table stay together.
                        let height = match kid.kind {
                            Kind::Table => self.most(kid).min(inner.height),
                            _ => inner.height,
                        };
                        let room = Rect {
                            left,
                            width,
                            height,
                            ..inner
                        };
                        self.put(kid, room);
                    }
                    left += width + self.gap(thing);
                }
            }
            Kind::Column => {
                let kids: Vec<_> = thing.things.iter().collect();
                self.stack(thing, &kids, inner);
            }
            _ => {}
        }
        if thing.kind.is_group() {
            for kid in thing.things.iter().filter(|kid| kid.is_placed()) {
                self.put_there(kid, (0., 0.));
            }
        } else if thing.kind.is_ground() {
            if thing.kind == Kind::Table {
                self.measure_table(thing, inner);
            }
            self.draw_chart(thing, inner);
            for kid in &thing.things {
                self.put_mark(thing, kid, inner);
            }
        }
    }

    fn is_beside(&self, rect: Rect) -> bool {
        is_beside(rect, (self.style.width, self.style.height))
    }

    /// The slide and what lies beside it, as far as another slide would reach.
    fn bounds(&self) -> Rect {
        let (width, height) = (self.style.width, self.style.height);
        let (mut left, mut top, mut right, mut bottom) = (0., 0., width, height);
        if self.around.is_some() {
            let is_shown = |placed: &&PlacedThing| !self.is_hidden(placed.id);
            // What goes over the edge by a hair does not need more room.
            let over = |by: f32| if by > 1. { by.ceil() + 6. } else { 0. };
            for PlacedThing { rect, id, .. } in self.things.iter().filter(is_shown) {
                let turn = self.slide.thing(*id).map_or(0., Thing::turn);
                let rect = turned_room(*rect, turn);
                left = f32::min(left, -over(-rect.left));
                top = f32::min(top, -over(-rect.top));
                right = f32::max(right, width + over(rect.left + rect.width - width));
                bottom = f32::max(bottom, height + over(rect.top + rect.height - height));
            }
        }
        let (left, top) = (left.max(-width), top.max(-height));
        Rect {
            left,
            top,
            width: right.min(2. * width) - left,
            height: bottom.min(2. * height) - top,
        }
    }

    fn is_hidden(&self, id: Id) -> bool {
        let is_all = |hidden: &&Hidden| hidden.part == HiddenPart::All;
        let hidden = self.hidden.iter().filter(is_all);
        let mut held = hidden.filter_map(|hidden| self.slide.thing(hidden.id));
        held.any(|held| held.find(id).is_some())
    }

    /// The windows that do not show all that they are asked for.
    fn windows_to_report(&self) -> Vec<(&'a Thing, String)> {
        let all = self.slide.root.all().into_iter();
        let found = all.filter_map(|thing| {
            let window = self.windows.get(&thing.id)?;
            let message = match &window.seen {
                Err(reason) => format!("{} shows nothing: {reason}", self.name(thing)),
                Ok(shown) if shown.left_out > 0 => format!(
                    "{} has no room for its last {} rows: show a part of it, or a report",
                    self.name(thing),
                    shown.left_out
                ),
                Ok(_) => return None,
            };
            Some((thing, message.trim_end_matches('.').to_owned()))
        });
        found.collect()
    }

    fn name(&self, thing: &Thing) -> String {
        match self.windows.get(&thing.id) {
            Some(window) => format!("the window `{}`", window.name),
            None => name(thing, self.resources.fields()),
        }
    }

    fn problem(&mut self, thing: &Thing, message: String) {
        // The slide itself has no line of its own: what stands first in it is right below.
        let first = || self.slide.root.things.first().and_then(Thing::line);
        let line = thing.line().or_else(first).unwrap_or(0);
        self.problems.push(Problem::new(line, message));
    }

    /// What covers something else, and what goes over the edge.
    fn report(&mut self, page: &Page) {
        let slide = self.slide;
        let root = &slide.root;
        let mut found = self.windows_to_report();
        let mut leaves = Vec::new();
        if !self.is_over {
            collect(root, None, &mut leaves);
        }
        let painted: HashMap<_, _> = root
            .painted()
            .iter()
            .map(|thing| thing.id)
            .zip(0..)
            .collect();
        let ink: Vec<_> = leaves
            .iter()
            .map(|(thing, _)| self.ink(thing, self.level_ink(thing, page)))
            .collect();
        // An icon beside the words of a card hides nothing of it.
        let words: Vec<_> = leaves
            .iter()
            .map(
                |(thing, _)| match thing.has_words() && thing.kind != Kind::Note {
                    true => self.ink(thing, self.words_of(thing, page)),
                    false => None,
                },
            )
            .collect();
        for (index, (thing, owner)) in leaves.iter().enumerate() {
            let Some(one) = ink[index].filter(|one| !self.is_beside(*one)) else {
                continue;
            };
            let is_out = one.left < -1.
                || one.top < -1.
                || one.left + one.width > self.style.width + 1.
                || one.top + one.height > self.style.height + 1.;
            // A ground is meant to reach over the edge.
            if is_out && thing.attributes.layer() >= 0 {
                found.push((
                    *thing,
                    format!("{} goes over the edge of the slide", self.name(thing)),
                ));
            }
            for (other, (under, other_owner)) in leaves.iter().enumerate().skip(index + 1) {
                let Some(two) = ink[other] else { continue };
                // What lies in the same layout never covers itself, and a mark is made to
                // lie on its ground.
                let is_on = |mark: &Thing, ground: &Thing| {
                    ground.things.iter().any(|kid| kid.id == mark.id)
                };
                // What is moved together was put together.
                let is_grouped = thing.group().is_some() && thing.group() == under.group();
                if owner == other_owner || is_grouped || is_on(thing, under) || is_on(under, thing)
                {
                    continue;
                }
                let is_first_on_top = painted.get(&thing.id) > painted.get(&under.id);
                let (top, below, is_covered) = if is_first_on_top {
                    (thing, under, overlaps(one, words[other].unwrap_or(two)))
                } else {
                    (under, thing, overlaps(two, words[index].unwrap_or(one)))
                };
                if is_covered {
                    // What stands on a form or on a picture, or was sent to the back, is there
                    // on purpose.
                    let is_picture = matches!(below.kind, Kind::Picture(_));
                    let is_ground = !below.has_words() && (below.shape().is_some() || is_picture);
                    let is_seen = top.attributes.opacity() < 1.;
                    if is_ground || is_seen || below.attributes.layer() < 0 {
                        continue;
                    }
                    found.push((
                        *top,
                        format!("{} covers {}", self.name(top), self.name(below)),
                    ));
                }
            }
        }
        for (thing, message) in found {
            self.problem(thing, message);
        }
    }

    /// What one sees of a thing: a short text does not fill its room.
    fn ink(&self, thing: &Thing, level: Option<Rect>) -> Option<Rect> {
        let ink = level?;
        let placed = self.things.iter().find(|placed| placed.id == thing.id)?;
        // Its words are turned around the middle of the thing.
        let (at, turn) = (middle(ink), thing.turn());
        let now = turned(at, middle(placed.rect), turn);
        let room = turned_room(ink, turn);
        Some(Rect {
            left: room.left + now.0 - at.0,
            top: room.top + now.1 - at.1,
            ..room
        })
    }

    fn level_ink(&self, thing: &Thing, page: &Page) -> Option<Rect> {
        if matches!(thing.kind, Kind::Line | Kind::Circle | Kind::Frame) {
            return None;
        }
        let placed = self.things.iter().find(|placed| placed.id == thing.id)?;
        let has_fill = thing.has_fill();
        let is_framed = has_fill || thing.attributes.border().flatten().is_some();
        if thing.shape().is_some() && !has_fill && !thing.has_words() {
            return None;
        }
        if !thing.kind.is_text() || thing.kind == Kind::Note || is_framed {
            return Some(placed.rect);
        }
        self.words_of(thing, page)
    }

    /// Where the words of a text are.
    fn words_of(&self, thing: &Thing, page: &Page) -> Option<Rect> {
        let placed = self.things.iter().find(|placed| placed.id == thing.id)?;
        let lines = page.lines[placed.lines.clone()]
            .iter()
            .map(|line| line.bounds)
            .filter(|line| line.width > 0.);
        lines.reduce(|a, b| {
            let left = a.left.min(b.left);
            let top = a.top.min(b.top);
            Rect {
                left,
                top,
                width: (a.left + a.width).max(b.left + b.width) - left,
                height: (a.top + a.height).max(b.top + b.height) - top,
            }
        })
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    let width = (a.left + a.width).min(b.left + b.width) - a.left.max(b.left);
    let height = (a.top + a.height).min(b.top + b.height) - a.top.max(b.top);
    width > 4. && height > 4.
}

/// What is no group, with the one in it or around it that somebody put somewhere.
fn collect<'t>(thing: &'t Thing, owner: Option<Id>, leaves: &mut Vec<(&'t Thing, Option<Id>)>) {
    for kid in &thing.things {
        let owner = if kid.is_placed() || kid.kind.is_mark() {
            Some(kid.id)
        } else {
            owner
        };
        if !kid.kind.is_group() {
            leaves.push((kid, owner));
        }
        collect(kid, owner, leaves);
    }
}

/// What a line says, without its marks.
fn words(line: &str, fields: Option<&folio_format::Fields>) -> String {
    let document = folio_format::parse(line.trim());
    let none = folio_format::Fields::default();
    let text = folio_format::plain_texts(&[document], fields.unwrap_or(&none)).concat();
    let first = text.lines().next().unwrap_or_default();
    first.trim_start_matches(['•', '-', ' ']).trim().to_owned()
}

/// What a message calls a thing.
fn name(thing: &Thing, fields: Option<&folio_format::Fields>) -> String {
    match &thing.kind {
        Kind::Window(name) => format!("the window `{name}`"),
        Kind::Picture(picture) => {
            let alt = picture.trim_start_matches("![").split(']').next();
            format!("the picture “{}”", alt.unwrap_or_default())
        }
        Kind::Table => "the table".into(),
        _ => {
            let title = thing.attributes.get("title").map(str::to_owned);
            let line = thing.lines.iter().find(|line| !line.trim().is_empty());
            match title.or_else(|| line.map(|line| words(line, fields))) {
                None if thing.shape().is_some() => "the shape".into(),
                None => "an empty text".into(),
                Some(line) => {
                    let short: String = line.chars().take(40).collect();
                    let more = if short.len() < line.len() { "…" } else { "" };
                    format!("“{short}{more}”")
                }
            }
        }
    }
}

fn row_height(row: &TableRow) -> f32 {
    let texts = row.cells.iter().filter_map(|cell| cell.text.as_ref());
    let content = texts
        .map(|text| text.layout.height())
        .fold(row.line_height, f32::max);
    content + 2. * CELL_PAD_Y
}

fn section_height(section: &Section) -> f32 {
    let mut height = 0.;
    let mut space = 0.;
    for block in &section.blocks {
        if let Flow::Table { rows, .. } = &block.flow {
            height += space + rows.iter().map(row_height).sum::<f32>();
            space = 0.;
        }
        for unit in &block.units {
            height += space + unit.placed_height();
            space = unit.space_below;
        }
    }
    height
}
