//! Slides of a folio from a PowerPoint file. Everything keeps the place and the look that it has
//! there, and what already stands where Folio would put it goes back into the layout.

mod draw;
mod moves;
mod place;
mod recolor;
mod spacing;
mod table;
mod words;

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
};

use folio_docx::Languages;
use folio_format::{
    CellLine, Fade, Fields, Fill, HouseStyle, LineStyle, PageFont, Pattern, Resources, TextColor,
    Tone, Weight, is_dark,
};
use folio_package::{Comment, CommentAnchor, CommentThread, Container, Entries, comment_id};
use folio_print::{Rect, layout_slide, layout_slides, parts, picture_alt, picture_path};
use ooxml_drawingml::{
    ColorValue, ShapeFill, ShapeOutline, StyleReference, Theme, ThemeFormatScheme,
    resolve_color_value_alpha as alpha_of, resolve_color_value_to_hex_with_theme as hex_of,
    style_fill, style_outline, style_reference_color,
};
use pptx_parse::{
    BlipEffect, GraphicFrame, GraphicFrameData, MediaKind, ParagraphProperties, Picture,
    PictureCrop, PictureFill, Placeholder, PptxPackage, Shape, ShapeNode, Slide, SlideLayout,
    SlideMaster, SourceShape, TargetMode, TextBody, relationship_types,
};
use slide_format::{Attributes, Deck, Guides, Kind, Shape as Form, Thing};

use crate::{BAR, EMU, LOGO, STAMP, shapes};
use draw::{Ink, Pen};
use moves::Move;
use place::{Placed, Space};
use recolor::Changes;
use spacing::Spacing;
use table::Cells;
use words::{Align, Line, Source, Whole, half, most};

/// A presentation as Folio has it, with the pictures that it shows.
#[derive(Debug)]
pub struct Import {
    pub source: String,
    /// That of the presentation, if the file says one that its words have.
    pub language: Option<String>,
    pub assets: Vec<(String, Vec<u8>)>,
    pub comments: Vec<CommentThread>,
    pub losses: Vec<ImportLoss>,
}

/// What is not as it was, and on which slides, from one.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportLoss {
    pub kind: ImportLossKind,
    pub slides: Vec<usize>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ImportLossKind {
    /// Charts are tables of their numbers.
    Charts,
    /// Pictures of a kind that cannot be shown.
    Pictures,
    /// Of videos and sounds only their pictures are there.
    Media,
    /// Things of other programs.
    Objects,
    /// What moves in a way that is another one here, or none.
    Movement,
    /// Comments that could not be read.
    Comments,
    /// The slides have another form than the paper.
    Paper,
    /// A font that Folio does not have, and the one that its words are in.
    Font(String, &'static str),
}

impl Import {
    /// Puts it into the entries of a folio, or into none, which become one, and gives its file.
    pub fn put_in(&self, entries: &mut Entries, name: &str) -> io::Result<String> {
        let is_new = entries.is_empty();
        let file = Container::add_slides(entries, name, self.source.as_bytes())?;
        if let Some(language) = self.language.as_ref().filter(|_| is_new) {
            let mut fields = Fields::default();
            fields.set("language", language).map_err(io::Error::other)?;
            Container::put_fields(entries, &fields)?;
        }
        for (path, bytes) in &self.assets {
            Container::insert(entries, path, bytes)?;
        }
        let parts = Container::parts(entries)?;
        let part = parts.iter().find(|part| part.file() == file);
        Container::put_comments(entries, part.expect("it was added"), &self.comments)?;
        Ok(file)
    }
}

pub use pptx_parse::PptxError;

/// What says that Folio wrote the file, and nobody else since.
const OWN: &[u8] = b"<Application>Folio</Application>";

/// A shape without its own numbers for these leaves this much free around its words.
const INSETS: (i64, i64) = (91_440, 45_720);
/// How far something can be from where Folio would put it, and still be there.
const NEAR: f32 = 3.;
/// The usual distance between lines there, as a part of that of Folio.
const LINE: f32 = 0.96;
/// The least part of its size that a text gets so that it fits.
const LEAST: f32 = 0.7;
/// How many forms one after the other make one picture.
const MANY: usize = 40;

/// Its pictures take none of the names that the folio has already.
pub fn import(bytes: &[u8], is_taken: &dyn Fn(&str) -> bool) -> Result<Import, PptxError> {
    let package = pptx_parse::parse_pptx(bytes)?;
    let mut reader = Reader::new(&package, is_taken);
    let mut slides: Vec<_> = package
        .slides
        .iter()
        .enumerate()
        .map(|(index, slide)| reader.slide(slide, index + 1))
        .collect();
    let language = reader.languages.settle();
    for item in slides.iter_mut().flat_map(|slide| &mut slide.items) {
        words::correct(&mut item.lines, &reader.languages);
        if let Some(cells) = &mut item.cells {
            cells.correct(&reader.languages);
        }
    }
    reader.look_of_all(&mut slides);
    reader.fit(&mut slides);
    for slide in &mut slides {
        reader.tidy(slide);
    }
    let mut deck = reader.build(&slides);
    for (index, slide) in slides.iter().enumerate() {
        if let Some(own) = deck.slide_mut(index).filter(|_| slide.is_hidden) {
            own.hide(true);
        }
    }
    moves::finish(&mut deck);
    let source = deck.text();
    let comments = reader.comments(&source).unwrap_or_else(|_| {
        let slides = BTreeSet::new();
        reader.losses.insert(ImportLossKind::Comments, slides);
        Vec::new()
    });
    let losses = reader.losses.into_iter().map(|(kind, slides)| ImportLoss {
        kind,
        slides: slides.into_iter().collect(),
    });
    let losses = losses.collect();
    Ok(Import {
        source,
        language,
        assets: reader.assets,
        comments,
        losses,
    })
}

/// A slide while it is read.
struct Draft {
    is_cover: bool,
    is_section: bool,
    is_hidden: bool,
    background: Option<Fill>,
    items: Vec<Item>,
    notes: Vec<String>,
    /// What its footer says, and that it has a number.
    footer: Option<Item>,
    has_number: bool,
    moves: Vec<Move>,
    transition: Option<String>,
    next: Option<String>,
}

/// Something on a slide, with a place of its own until the layout has the same one for it.
struct Item {
    thing: Thing,
    rect: Rect,
    lines: Vec<Line>,
    cells: Option<Cells>,
    /// How large its text is, as a part of what it was.
    scale: f32,
    vertical: Side,
    /// It goes on in one line, however long that is.
    is_wide: bool,
    /// What its words leave free in a frame: above, on the right, below and on the left.
    sides: Option<[f32; 4]>,
    spacing: Spacing,
    /// It goes on where the one before it ends, with this much between them.
    below: Option<f32>,
    on_dark: bool,
    in_layout: bool,
    /// Which one it is there, and what its two ends hold on to.
    id: Option<u32>,
    ties: [Option<u32>; 2],
    /// The groups that it is in.
    groups: Vec<u32>,
    /// It is a picture that is made here of a form.
    is_drawn: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Side {
    #[default]
    Top,
    Middle,
    Bottom,
}

impl Item {
    fn new(thing: Thing, rect: Rect) -> Self {
        Self {
            thing,
            rect,
            lines: Vec::new(),
            cells: None,
            scale: 1.,
            vertical: Side::Top,
            is_wide: false,
            sides: None,
            spacing: Spacing::of(&[]),
            below: None,
            on_dark: false,
            in_layout: false,
            id: None,
            ties: [None; 2],
            groups: Vec::new(),
            is_drawn: false,
        }
    }

    fn is_line(&self) -> bool {
        self.thing.kind == Kind::Line
    }

    /// The word of the format for what is free around its words, if there is one to say.
    fn margin(&self) -> Option<String> {
        let own = self
            .sides?
            .map(|side| (side.clamp(0., 200.) * 10.).round() / 10.);
        let around = |pad: f32| match self.thing.shape() {
            Some(shape) => {
                let sides = shape.margins(self.rect.width, self.rect.height, pad);
                [sides.top, sides.side, sides.bottom, sides.side]
            }
            None => [pad; 4],
        };
        let is_like = |other: [f32; 4]| own.iter().zip(other).all(|(a, b)| (a - b).abs() <= 1.);
        let usual = match self.thing.shape() {
            Some(_) => slide_format::PAD,
            None => 8.,
        };
        if is_like(around(usual)) {
            return None;
        }
        match is_like(around(own[0])) {
            true => Some(short(own[0])),
            false => Some(own.map(short).join(",")),
        }
    }

    fn has_text(&self) -> bool {
        !self.lines.is_empty() || self.cells.is_some()
    }
}

/// What a slide takes from its layout and its template.
#[derive(Clone, Copy)]
struct Here<'a, 't> {
    number: usize,
    /// The part that the links and pictures are of.
    part: &'a str,
    layout: Option<&'a SlideLayout>,
    master: Option<&'a SlideMaster>,
    theme: &'t Theme,
    scheme: &'t ThemeFormatScheme,
    is_dark: bool,
    background: [u8; 3],
    /// What is not of the slide itself is behind the rest.
    layer: Option<i32>,
}

pub(crate) struct Reader<'a> {
    package: &'a PptxPackage,
    root: Space,
    scale: f32,
    size: (f32, f32),
    paper: Option<&'static str>,
    accent: [u8; 3],
    font: PageFont,
    text: f32,
    footer: Option<String>,
    stamp: Option<String>,
    logo: Option<String>,
    has_numbers: bool,
    has_bold_titles: bool,
    ink: [u8; 3],
    /// What most lines have, unless it is what they have in Folio anyway.
    line_spacing: Option<f32>,
    between: Option<f32>,
    pub assets: Vec<(String, Vec<u8>)>,
    is_taken: &'a dyn Fn(&str) -> bool,
    /// Where each picture of the file is now, if it can be shown.
    paths: HashMap<String, Option<String>>,
    groups: usize,
    fonts: Vec<String>,
    languages: Languages,
    pub losses: BTreeMap<ImportLossKind, BTreeSet<usize>>,
}

/// While the slides are measured, a picture only needs to be there.
struct NoPictures;

impl Resources for NoPictures {
    fn asset(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }
}

impl<'a> Reader<'a> {
    pub fn new(package: &'a PptxPackage, is_taken: &'a dyn Fn(&str) -> bool) -> Self {
        let page = &package.presentation;
        let points = |emu: i64| (emu.max(1) as f32 / EMU).max(1.);
        let (width, height) = (points(page.width_emu), points(page.height_emu));
        let papers = [
            (None, (960., 540.)),
            (Some("4:3"), (720., 540.)),
            (Some("A4"), (841.89, 595.276)),
            (Some("Letter"), (792., 612.)),
        ];
        let off = |(_, (w, h)): &(_, (f32, f32))| ((w / h) / (width / height)).ln().abs();
        let nearest = papers.into_iter().min_by(|a, b| off(a).total_cmp(&off(b)));
        let (paper, size) = nearest.expect("there are four");
        let scale = (size.0 / width).min(size.1 / height);
        let corner = (
            f64::from(size.0 - width * scale) / 2.,
            f64::from(size.1 - height * scale) / 2.,
        );
        let theme = pptx_parse::slide_theme(
            package,
            package.slides.first().map(|slide| slide.part_path.as_str()),
            package
                .layouts
                .first()
                .map(|layout| layout.part_path.as_str()),
        );
        let accent = ColorValue {
            theme_color: Some("accent1".into()),
            ..ColorValue::default()
        };
        let font = &theme.font_scheme.minor_font.latin;
        let mut losses = BTreeMap::new();
        if off(&(paper, size)) > 0.02 {
            losses.insert(ImportLossKind::Paper, BTreeSet::new());
        }
        Self {
            package,
            root: Space::slide(f64::from(scale / EMU), corner),
            scale,
            size,
            paper,
            accent: rgb(&accent, &theme).unwrap_or(folio_format::ACCENT),
            font: folio_docx::page_font(font).unwrap_or_default(),
            text: 14.,
            footer: None,
            stamp: None,
            logo: None,
            has_numbers: true,
            has_bold_titles: true,
            ink: parts::INK,
            line_spacing: None,
            between: None,
            assets: Vec::new(),
            is_taken,
            paths: HashMap::new(),
            groups: 0,
            fonts: Vec::new(),
            languages: Languages::new(
                package
                    .part_bytes("docProps/app.xml")
                    .is_some_and(|xml| xml.windows(OWN.len()).any(|part| part == OWN)),
            ),
            losses,
        }
    }

    /// Reads what lies on the cells of a sheet, where nothing has a look of its own, with the
    /// pictures that are there already.
    pub fn on_cells(&mut self, assets: Vec<(String, Vec<u8>)>) {
        self.accent = folio_format::ACCENT;
        self.text = 11.;
        self.line_spacing = Some(LINE);
        self.assets = assets;
    }

    /// What is on the first slide, each with its number and its place in points.
    pub fn on_first(&mut self, package: &'a PptxPackage) -> Vec<(u32, Thing, Rect)> {
        let Some(slide) = package.slides.first() else {
            return Vec::new();
        };
        let mut draft = self.slide(slide, 1);
        // Only the program knows where a line would end that is not broken.
        for item in &mut draft.items {
            item.in_layout = true;
        }
        let all = draft.items.iter();
        all.filter_map(|item| Some((item.id?, self.write_look(item, &draft), item.rect)))
            .collect()
    }

    fn lose(&mut self, kind: ImportLossKind, slide: usize) {
        self.losses.entry(kind).or_default().insert(slide);
    }

    // ---- A slide ----

    fn slide(&mut self, slide: &'a Slide, number: usize) -> Draft {
        let package = self.package;
        let layouts = &package.layouts;
        let layout = slide.layout_part_path.as_ref();
        let layout = layout.and_then(|path| layouts.iter().find(|own| own.part_path == *path));
        let master = pptx_parse::master_for_layout(package, layout);
        let theme = pptx_parse::slide_theme(package, Some(&slide.part_path), None);
        let part = master.and_then(|master| master.theme_part_path.as_ref());
        let part = part.and_then(|path| package.themes.iter().find(|own| own.part_path == *path));
        let none = ThemeFormatScheme::default();
        let scheme = part.map_or(&none, |part| &part.format_scheme);
        let mut here = Here {
            number,
            part: &slide.part_path,
            layout,
            master,
            theme: &theme,
            scheme,
            is_dark: false,
            background: [255; 3],
            layer: Some(-1),
        };
        let (color, ground) = self.background(slide, &here);
        here.background = color.map_or([255; 3], |fill| fill.mean());
        here.is_dark = is_dark(here.background);
        let kind = layout.and_then(|layout| layout.layout_type.as_deref());
        let decorations: Vec<_> = {
            let layout_shows = layout.is_none_or(|layout| layout.show_master_shapes);
            let master = master.filter(|_| slide.show_master_shapes && layout_shows);
            let layout = layout.filter(|_| slide.show_master_shapes);
            let master = master.map(|master| (master.part_path.as_str(), &master.shapes));
            let layout = layout.map(|layout| (layout.part_path.as_str(), &layout.shapes));
            master.into_iter().chain(layout).collect()
        };
        let is_cover = decorations
            .iter()
            .any(|(_, shapes)| shapes.iter().any(|node| base(node).name == BAR));
        let mut draft = Draft {
            is_cover,
            is_section: kind == Some("secHead") && color == Some(Fill::plain(self.accent, 1.)),
            is_hidden: slide.hidden == Some(true),
            background: color.filter(|fill| *fill != Fill::plain([255; 3], 1.)),
            items: Vec::new(),
            notes: self.notes(slide),
            footer: None,
            has_number: false,
            moves: Vec::new(),
            transition: None,
            next: None,
        };
        if let Some(path) = ground {
            let mut item = Item::new(figure("", &path), self.page());
            item.thing.attributes.set("layer", Some("-2"));
            item.thing.attributes.set("fit", Some("cover"));
            draft.items.push(item);
        }
        for (part, shapes) in decorations {
            let here = Here { part, ..here };
            for node in shapes
                .iter()
                .filter(|node| base(node).placeholder.is_none())
            {
                self.node(node, &here, &self.root.clone(), None, &mut draft);
            }
        }
        here.layer = None;
        for node in &slide.shapes {
            self.node(node, &here, &self.root.clone(), None, &mut draft);
        }
        let xml = package.part_bytes(&slide.part_path).unwrap_or_default();
        let xml = String::from_utf8_lossy(xml);
        self.tie(&xml, &mut draft);
        if xml.contains(":transition") || xml.contains(":timing") {
            let color =
                |node: roxmltree::Node<'_, '_>| Some(self.color(moves::color(node, &theme)?));
            let height = self.size.1 / (self.size.0 / 16.);
            let reading = moves::Reading {
                color: &color,
                height,
            };
            let moves = reading.read(&xml);
            draft.moves = moves.all;
            draft.transition = moves.transition.map(|transition| transition.to_string());
            draft.next = moves.next.map(|next| format!("{next}s"));
            if moves.is_other {
                self.lose(ImportLossKind::Movement, number);
            }
        }
        if let Some(source) = package.slide_source(&slide.part_path)
            && source.shapes.iter().any(has_media)
        {
            self.lose(ImportLossKind::Media, number);
        }
        draft
    }

    fn page(&self) -> Rect {
        Rect {
            left: 0.,
            top: 0.,
            width: self.size.0,
            height: self.size.1,
        }
    }

    /// What is behind a slide, and the picture there. More than two colours are a picture.
    fn background(
        &mut self,
        slide: &'a Slide,
        here: &Here<'a, '_>,
    ) -> (Option<Fill>, Option<String>) {
        macro_rules! of {
            ($own:expr) => {
                (
                    $own.part_path.as_str(),
                    &$own.background,
                    &$own.background_picture,
                    &$own.background_reference,
                )
            };
        }
        let layout = here.layout.map(|layout| of!(layout));
        let master = here.master.map(|master| of!(master));
        for (_, fill, picture, reference) in
            [Some(of!(slide)), layout, master].into_iter().flatten()
        {
            let fill = match (picture, fill, reference) {
                (Some(picture), ..) => return self.ground(picture, None, here),
                (None, _, Some(reference)) => {
                    let at = (reference.index as usize).checked_sub(1_001);
                    let theme = here.master.and_then(|master| {
                        let mut themes = self.package.themes.iter();
                        themes.find(|own| Some(&own.part_path) == master.theme_part_path.as_ref())
                    });
                    let picture = theme.zip(at).and_then(|(theme, at)| {
                        theme.background_pictures.get(at).and_then(Option::as_ref)
                    });
                    if let Some(picture) = picture {
                        return self.ground(picture, Some(reference), here);
                    }
                    style_fill(here.scheme, reference, here.theme)
                }
                (None, Some(fill), None) => fill.clone(),
                (None, None, None) => continue,
            };
            let Some(ink) = ink_of(&fill, here.theme) else {
                return (None, None);
            };
            let ink = ink.on_paper();
            let fill = ink.fill();
            let path = match &ink {
                Ink::Blend { .. } if fill.fade.is_none() => {
                    let layers = draw::layers("rect", &[], &HashMap::new(), self.size);
                    let drawn = draw::draw(&layers, self.size, (false, false), Some(&ink), None);
                    drawn.map(|(picture, _)| self.keep_once("png", picture))
                }
                _ => None,
            };
            return (Some(fill), path);
        }
        (None, None)
    }

    fn ground(
        &mut self,
        picture: &PictureFill,
        reference: Option<&StyleReference>,
        here: &Here,
    ) -> (Option<Fill>, Option<String>) {
        let color = |color: &ColorValue| match reference {
            Some(reference) => {
                let color = style_reference_color(color, reference, here.theme)?;
                rgb(&color, here.theme)
            }
            None => rgb(color, here.theme),
        };
        let part = picture.media_part_path.as_deref();
        let path = part.and_then(|part| {
            let changes = Changes {
                flips: (false, false),
                effects: &picture.effects,
                rgb: &color,
            };
            let part = self.changed(part, changes);
            self.path(&part)
        });
        let Some(path) = path else {
            self.lose(ImportLossKind::Pictures, here.number);
            return (None, None);
        };
        let bytes = self.assets.iter().find(|(own, _)| *own == path);
        (
            bytes
                .and_then(|(_, bytes)| recolor::mean(bytes))
                .map(|color| Fill::plain(color, 1.)),
            Some(path),
        )
    }

    fn node(
        &mut self,
        node: &'a ShapeNode,
        here: &Here<'a, '_>,
        space: &Space,
        group: Option<&str>,
        draft: &mut Draft,
    ) {
        let base = base(node);
        if base.hidden {
            return;
        }
        let first = draft.items.len();
        let first_asset = self.assets.len();
        match node {
            ShapeNode::Shape(shape) => self.shape(shape, here, space, draft),
            ShapeNode::Picture(picture) => self.picture_shape(picture, here, space, draft),
            ShapeNode::GraphicFrame(frame) => self.frame(frame, here, space, draft),
            ShapeNode::Group(own) => {
                let space = space.group(&own.base.transform);
                let name = match group {
                    Some(group) => group.to_owned(),
                    None => {
                        self.groups += 1;
                        format!("g{}", self.groups)
                    }
                };
                for child in &own.children {
                    self.node(child, here, &space, Some(&name), draft);
                }
                if group.is_none() {
                    self.join_drawings(&mut draft.items, first, first_asset);
                }
                let new = &mut draft.items[first..];
                for item in new.iter_mut().filter(|_| here.layer.is_none()) {
                    item.groups.push(own.base.id);
                }
                if group.is_none() && new.len() > 1 {
                    for item in new {
                        item.thing.attributes.set("group", Some(&name));
                    }
                }
                return;
            }
        }
        for item in &mut draft.items[first..] {
            item.id = here.layer.is_none().then_some(base.id);
            if let Some(layer) = here.layer {
                let layer = layer.to_string();
                item.thing.attributes.set("layer", Some(&layer));
            }
        }
    }

    // ---- Forms and texts ----

    fn shape(&mut self, shape: &'a Shape, here: &Here<'a, '_>, space: &Space, draft: &mut Draft) {
        let own = &shape.base;
        let kind = own.placeholder.as_ref();
        let above = kind.map(|kind| Above::find(kind, here)).unwrap_or_default();
        let kind = kind.map(|own| above.kind(own));
        let placed = space.place(above.transform(shape));
        let first = draft.items.len();
        let body = shape.text.as_ref();
        let read = body.map(|body| self.lines(body, shape, kind, &above, here));
        let (mut lines, rest) = read.unwrap_or_default();
        match own.name.as_str() {
            BAR => return,
            STAMP => {
                self.stamp.get_or_insert_with(|| plain(&lines));
                return;
            }
            _ => {}
        }
        if kind == Some("sldNum") || body.is_some_and(is_number) {
            draft.has_number |= !lines.is_empty();
            return;
        }
        // The day that a slide is shown is not a part of it.
        let is_today = |body: &TextBody| {
            let mut runs = body.paragraphs.iter().flat_map(|paragraph| &paragraph.runs);
            runs.any(|run| run.field_type.is_some())
        };
        if kind == Some("hdr") || kind == Some("dt") && body.is_some_and(is_today) {
            return;
        }

        let is_first = |kind: &Kind| !draft.items.iter().any(|item| item.thing.kind == *kind);
        let what = match kind {
            Some("title" | "ctrTitle") if is_first(&Kind::Title) => Kind::Title,
            Some("subTitle") if is_first(&Kind::Subtitle) => Kind::Subtitle,
            Some(_) if own.name.starts_with("Subtitle ") && is_first(&Kind::Subtitle) => {
                Kind::Subtitle
            }
            _ if own.name.starts_with("Source ") => Kind::Source,
            _ => Kind::Text,
        };

        let ink = match shape.use_bg_fill {
            true => Some(Ink::Plain(here.background, 1.)),
            false => self.fill(shape, &above, here),
        };
        let fill = ink.as_ref().map(Ink::fill);
        // More than two colours are one here. Where that is not what one sees, behind the slide
        // or over a picture, they stay what they are.
        let is_seen = match &ink {
            Some(Ink::Blend { stops, .. }) if lines.is_empty() => {
                let parts = || stops.iter().map(|stop| stop.2);
                let (least, most) = (parts().fold(1., f32::min), parts().fold(0., f32::max));
                let is_one = fill.is_some_and(|fill| fill.fade.is_none());
                here.layer.is_some() && is_one || most - least > 0.2
            }
            _ => false,
        };
        let pen = self.pen(shape.outline.as_ref().or(above.outline()), shape, here);
        if let Some(picture) = &shape.picture_fill
            && let Some(path) = &picture.media_part_path
            && let Some(mut item) =
                self.picture(path, &alt_of(own), &picture.crop, placed.rect, here)
        {
            if let Some(form) = form(shape, &placed).filter(|own| own.shape != Form::Rectangle) {
                item.thing.attributes.set("shape", Some(form.shape.name()));
            }
            item.thing.attributes.set("fit", Some("cover"));
            self.outline(&mut item, pen.as_ref());
            turn(&mut item, placed.turn);
            draft.items.push(item);
        } else if !is_seen
            && self.is_way(shape, &placed, fill, pen.as_ref(), !lines.is_empty(), draft)
        {
            return;
        } else if fill.is_some() || pen.is_some() {
            if let Some(form) = form(shape, &placed).filter(|_| !is_seen) {
                let mut item =
                    self.form(shape, &form, placed, fill, pen.as_ref(), !lines.is_empty());
                if form.shape == Form::Rectangle && !lines.is_empty() {
                    item.thing.kind = what;
                }
                self.say(&mut item, &mut lines, rest, body, kind, &above, here);
                self.put(item, own.id, here, draft);
                return;
            }
            self.drawing(shape, &placed, ink.as_ref(), pen.as_ref(), draft);
        }
        if lines.is_empty() {
            return;
        }
        let mut rect = placed.rect;
        if what == Kind::Text
            && let Some(form) = form(shape, &placed)
            && form.shape != Form::Rectangle
        {
            // Its words stand inside a form that nobody sees.
            let room = shapes::text_room(form.shape, rect.width, rect.height, form.corner);
            rect = Rect {
                left: rect.left + room.left,
                top: rect.top + room.top,
                ..room
            };
        }
        if what == Kind::Text && form(shape, &placed).is_none() {
            let room = (rect.width.max(0.1), rect.height.max(0.1));
            let [left, top, right, bottom] =
                draw::words_room(&shape.geometry, &numbers(shape), room);
            rect = Rect {
                left: rect.left + left * rect.width,
                top: rect.top + top * rect.height,
                width: (right - left) * rect.width,
                height: (bottom - top) * rect.height,
            };
        }
        let mut item = Item::new(Thing::new(what), rect);
        turn(&mut item, placed.turn);
        self.say(&mut item, &mut lines, rest, body, kind, &above, here);
        if draft.items.len() > first {
            // The form is a picture, and goes with its words.
            let name = format!("form{}-{}", first + 1, own.id);
            draft.items.push(item);
            for item in &mut draft.items[first..] {
                item.thing.attributes.set("group", Some(&name));
            }
            return;
        }
        match kind {
            Some("ftr") => draft.footer = Some(item),
            _ => self.put(item, own.id, here, draft),
        }
    }

    /// Texts whose lines are very different there are several here, and stay together.
    fn put(&self, item: Item, id: u32, here: &Here, draft: &mut Draft) {
        let can_part = item.vertical == Side::Top
            && item.thing.kind == Kind::Text
            && item.thing.attributes.turn().is_none();
        let cuts = match can_part {
            true => spacing::cuts(&item.lines),
            false => Vec::new(),
        };
        let first = draft.items.len();
        draft.items.push(item);
        for at in cuts.into_iter().rev() {
            let item = &mut draft.items[first];
            let mut lines = item.lines.split_off(at);
            let mut gap = lines[0].gap;
            while let Some(line) = item.lines.pop_if(|line| line.is_blank()) {
                gap += line.gap + line.size * 1.2 * line.spacing;
            }
            lines[0].gap = 0.;
            let mut rest = Item::new(Thing::new(Kind::Text), inside(item));
            rest.lines = lines;
            rest.on_dark = here.is_dark;
            rest.below = Some(gap);
            draft.items.insert(first + 1, rest);
        }
        let is_one = draft.items.len() == first + 1;
        for item in &mut draft.items[first..] {
            item.spacing = Spacing::of(&item.lines);
            let left = spacing::indent(&item.lines).unwrap_or(0.);
            match &mut item.sides {
                Some(sides) => sides[3] += left,
                None => {
                    item.rect.left += left;
                    item.rect.width = (item.rect.width - left).max(1.);
                }
            }
            if !is_one {
                let name = format!("text{}-{id}", first + 1);
                item.thing.attributes.set("group", Some(&name));
            }
        }
    }

    fn lines(
        &mut self,
        body: &TextBody,
        shape: &Shape,
        kind: Option<&str>,
        above: &Above,
        here: &Here,
    ) -> (Vec<Line>, f32) {
        let mut levels: Vec<&[ParagraphProperties]> = Vec::new();
        if let Some(kind) = kind {
            if let Some(master) = here.master {
                let styles = &master.text_styles;
                levels.push(match kind {
                    "title" | "ctrTitle" => &styles.title,
                    "dt" | "ftr" | "sldNum" | "hdr" => &styles.other,
                    _ => &styles.body,
                });
            }
            let bodies = [above.master, above.layout].into_iter().flatten();
            let bodies = bodies.filter_map(|shape| shape.text.as_ref());
            levels.extend(bodies.map(|body| body.list_style.as_slice()));
        }
        levels.push(&body.list_style);
        let color = shape.style.as_ref();
        let color = color.and_then(|style| rgb(style.font_color.as_ref()?, here.theme));
        self.read(body, levels, color, None, here)
    }

    fn read(
        &mut self,
        body: &TextBody,
        levels: Vec<&[ParagraphProperties]>,
        color: Option<[u8; 3]>,
        is_bold: Option<bool>,
        here: &Here,
    ) -> (Vec<Line>, f32) {
        let package = self.package;
        let link = |id: &str| link_of(package, here.part, id);
        let source = Source {
            levels,
            base: &self.package.presentation.default_text_style,
            color,
            is_bold,
            theme: here.theme,
            scale: self.scale,
            link: &link,
            rgb: &|color| rgb(color, here.theme),
        };
        let read = source.lines(body, &mut self.fonts);
        for words in read.0.iter().flat_map(|line| &line.words) {
            let language = words.language.map(|language| language.to_string());
            self.languages.count(language.as_deref(), &words.text);
        }
        read
    }

    fn notes(&self, slide: &Slide) -> Vec<String> {
        let read = || {
            let mut relations = self.package.relationships.get(&slide.part_path)?.iter();
            let page = relations.find(|own| own.is_type(relationship_types::NOTES_SLIDE))?;
            let part = page.resolved_target.as_deref()?;
            let xml = std::str::from_utf8(self.package.part_bytes(part)?).ok()?;
            words::notes(xml, &|id| link_of(self.package, part, id))
        };
        read().unwrap_or_default()
    }

    /// Gives the words to a thing, with their place in it.
    fn say(
        &self,
        item: &mut Item,
        lines: &mut Vec<Line>,
        rest: f32,
        body: Option<&TextBody>,
        kind: Option<&str>,
        above: &Above,
        here: &Here,
    ) {
        if lines.is_empty() {
            return;
        }
        let bodies = [Some(above.master), Some(above.layout)]
            .into_iter()
            .flatten();
        let bodies = bodies.flatten().filter_map(|shape| shape.text.as_ref());
        let bodies: Vec<_> = bodies.chain(body).collect();
        let last = |of: fn(&TextBody) -> Option<i64>| bodies.iter().rev().find_map(|body| of(body));
        let points = |own: Option<i64>, usual: i64| own.unwrap_or(usual) as f32 / EMU * self.scale;
        let mut left = points(last(|body| body.inset_left), INSETS.0);
        let mut right = points(last(|body| body.inset_right), INSETS.0);
        let mut top = points(last(|body| body.inset_top), INSETS.1);
        let mut bottom = points(last(|body| body.inset_bottom), INSETS.1);
        let mut names = bodies
            .iter()
            .rev()
            .filter_map(|body| body.anchor.as_deref());
        item.vertical = match names.next() {
            Some("ctr") => Side::Middle,
            Some("b") => Side::Bottom,
            _ => Side::Top,
        };
        let mut ways = bodies
            .iter()
            .rev()
            .filter_map(|body| body.vertical.as_deref());
        let quarter = match ways.next() {
            Some("vert" | "eaVert" | "wordArtVert") => 90.,
            Some("vert270") => -90.,
            _ => 0.,
        };
        let is_framed = item.thing.is_framed();
        let is_box = item
            .thing
            .shape()
            .is_none_or(|shape| shape == Form::Rectangle);
        if quarter != 0. && is_box {
            // The room is turned the other way before it turns with its words.
            let rect = item.rect;
            item.rect = Rect {
                left: rect.left + (rect.width - rect.height) / 2.,
                top: rect.top + (rect.height - rect.width) / 2.,
                width: rect.height,
                height: rect.width,
            };
            let was = item.thing.attributes.turn().unwrap_or(0.);
            turn(item, was + quarter);
            (left, top, right, bottom) = match quarter > 0. {
                true => (top, right, bottom, left),
                false => (bottom, left, top, right),
            };
        }
        let mut wraps = bodies.iter().rev().filter_map(|body| body.wrap);
        item.is_wide = wraps.next() == Some(false);
        // The empty lines at the end only move the others.
        if item.vertical != Side::Top {
            bottom += rest;
        }
        let first = lines.iter().find(|line| !line.words.is_empty());
        let drop = first.map_or(0., |line| line.size * item.scale * crate::DROP);
        match is_framed {
            true => {
                let (width, height) = (item.rect.width, item.rect.height);
                let room = match item.thing.shape() {
                    Some(form) => {
                        let corner = item.thing.attributes.corner();
                        shapes::text_room(form, width, height, corner)
                    }
                    None => Rect {
                        left: 0.,
                        top: 0.,
                        width,
                        height,
                    },
                };
                let mut sides = [
                    room.top + top + drop,
                    width - room.left - room.width + right,
                    (height - room.top - room.height + bottom - drop).max(0.),
                    room.left + left,
                ];
                if item.is_wide {
                    // Its lines are not broken there, so they get all the room that there is.
                    match lines[0].align {
                        Align::Center => (sides[1], sides[3]) = (0., 0.),
                        Align::Right => sides[3] = 0.,
                        _ => sides[1] = 0.,
                    }
                }
                item.sides = Some(sides);
            }
            false => {
                item.rect.left += left;
                item.rect.top += top + drop;
                item.rect.width = (item.rect.width - left - right).max(1.);
                item.rect.height = (item.rect.height - top - bottom).max(1.);
            }
        }
        item.on_dark = match item.thing.attributes.color("fill", self.accent) {
            Some(fill) => {
                let part = item.thing.attributes.opacity();
                let paper = if here.is_dark { 60. } else { 255. };
                is_dark(fill.map(|own| (f32::from(own) * part + paper * (1. - part)) as u8))
            }
            None => here.is_dark,
        };
        // A title is what the slide says, whatever its paragraphs look like.
        if matches!(kind, Some("title" | "ctrTitle")) {
            lines.retain(|line| !line.words.is_empty());
        }
        item.lines = std::mem::take(lines);
    }

    fn fill(&self, shape: &Shape, above: &Above, here: &Here) -> Option<Ink> {
        if let Some(fill) = shape.fill.as_ref().or(above.fill()) {
            return ink_of(fill, here.theme);
        }
        let style = shape.style.as_ref().filter(|style| !style.fill_disabled)?;
        ink_of(
            &style_fill(here.scheme, style.fill.as_ref()?, here.theme),
            here.theme,
        )
    }

    fn set_fill(&self, attributes: &mut Attributes, fill: Fill) {
        let fade = fill.fade.and_then(|(color, way)| {
            let color = TextColor::read(&self.color(color))?;
            Some(Fade { color, way })
        });
        attributes.set_fill(&self.color(fill.color), fade);
    }

    fn pen(&self, own: Option<&ShapeOutline>, shape: &Shape, here: &Here) -> Option<Pen> {
        let style = shape.style.as_ref();
        let style = style
            .filter(|style| !style.line_disabled)
            .and_then(|style| style_outline(here.scheme, style.line.as_ref()?, here.theme));
        self.pen_of(own, style.as_ref(), here)
    }

    /// A line that says nothing at all is one that is not there.
    fn pen_of(
        &self,
        own: Option<&ShapeOutline>,
        style: Option<&ShapeOutline>,
        here: &Here,
    ) -> Option<Pen> {
        if own.is_some_and(|own| *own == ShapeOutline::default()) {
            return None;
        }
        let of = |line: &ShapeOutline| {
            let gradient = line.gradient.as_ref();
            let first =
                || gradient.and_then(|gradient| rgb(&gradient.stops.first()?.color, here.theme));
            let color = line.color.as_ref();
            color
                .filter(|color| alpha_of(color) > 0.02)
                .and_then(|color| rgb(color, here.theme))
                .or_else(first)
        };
        let color = own.and_then(of).or_else(|| style.and_then(of))?;
        let width = |line: &ShapeOutline| line.width;
        let width = own.and_then(width).or(style.and_then(width));
        let name = |line: &ShapeOutline| line.style.clone();
        let name = own.and_then(name).or(style.and_then(name));
        Some(Pen {
            color,
            width: width.unwrap_or(9_525.) as f32 / EMU * self.scale,
            pattern: match name.as_deref() {
                None | Some("solid") => Pattern::Solid,
                Some(name)
                    if name.to_ascii_lowercase().ends_with("dot") && !name.contains("ash") =>
                {
                    Pattern::Dotted
                }
                Some(_) => Pattern::Dashed,
            },
        })
    }

    /// A box or a form that Folio has too.
    fn form(
        &self,
        shape: &Shape,
        form: &FormOf,
        placed: Placed,
        fill: Option<Fill>,
        pen: Option<&Pen>,
        has_words: bool,
    ) -> Item {
        let mut rect = placed.rect;
        if form.shape == Form::Callout {
            rect.height /= shapes::CALLOUT;
        }
        let mut item = Item::new(Thing::new(Kind::Text), rect);
        let attributes = &mut item.thing.attributes;
        // Words in a box need no form. Without words it is one.
        if form.shape != Form::Rectangle || !has_words {
            attributes.set("shape", Some(form.shape.name()));
        }
        if let Some(corner) = form.corner {
            let usual = rect.width.min(rect.height) * 0.2;
            if (corner - usual).abs() > 0.5 {
                attributes.set("corner", Some(&short(corner)));
            }
        }
        if let Some(fill) = fill {
            let opacity = fill.opacity;
            self.set_fill(attributes, fill);
            if opacity < 0.995 {
                let rest = ((1. - opacity) * 100.).round().max(1.);
                attributes.set("transparency", Some(&format!("{rest}%")));
            }
        }
        attributes.set_flips(form.flips);
        if has_shadow(shape.effects.as_ref()) {
            attributes.set("shadow", None);
        }
        self.outline(&mut item, pen);
        turn(&mut item, placed.turn + form.turn);
        if shape.geometry == "rect" && !has_words {
            item.sides = None;
        }
        item
    }

    fn outline(&self, item: &mut Item, pen: Option<&Pen>) {
        if let Some(pen) = pen {
            let border = self.line(pen);
            item.thing.attributes.set("border", Some(&border));
            // What it has anyway is not said.
            let said = item.thing.border();
            let mut bare = item.thing.clone();
            bare.attributes.remove("border");
            let is_same = |usual: CellLine| {
                said.is_some_and(|said| {
                    let color = |line: CellLine| line.color.map(|color| color.with(self.accent));
                    said.style == usual.style && color(said) == color(usual)
                })
            };
            if bare.border().is_some_and(is_same) {
                item.thing = bare;
            }
        }
    }

    /// `medium accent`, `2 dotted red`.
    fn line(&self, pen: &Pen) -> String {
        let points = (pen.width * 4.).round() / 4.;
        let points = points.clamp(*Weight::POINTS.start(), *Weight::POINTS.end());
        let style = LineStyle {
            weight: Weight::new(points).expect("it is in the range"),
            pattern: pen.pattern,
        };
        let color = self.color(pen.color);
        match style {
            LineStyle::THIN => color,
            _ => format!("{style} {color}"),
        }
    }

    /// Lines, and what is so thin that it is one. Says whether it was.
    fn is_way(
        &self,
        shape: &Shape,
        placed: &Placed,
        fill: Option<Fill>,
        pen: Option<&Pen>,
        has_words: bool,
        draft: &mut Draft,
    ) -> bool {
        let rect = placed.rect;
        let geometry = shape.geometry.as_str();
        let mut heads = (false, false);
        let own;
        let (corners, pen) = match (pen, fill) {
            // A bar that is as thin as a line.
            (None, Some(Fill { color, opacity, .. }))
                if geometry == "rect"
                    && !has_words
                    && opacity > 0.9
                    && rect.width.min(rect.height) <= 3. =>
            {
                own = Pen {
                    color,
                    width: rect.width.min(rect.height),
                    pattern: Pattern::Solid,
                };
                let corners = match rect.width > rect.height {
                    true => vec![(0., 0.5), (1., 0.5)],
                    false => vec![(0.5, 0.), (0.5, 1.)],
                };
                (corners, &own)
            }
            _ => {
                let is_line = matches!(geometry, "line" | "straightConnector1");
                // One that bends softly has corners here.
                let name = geometry.replace("curvedConnector", "bentConnector");
                let is_bent = name.starts_with("bentConnector");
                let corners = if is_line {
                    vec![(0., 0.), (1., 1.)]
                } else if is_bent || !shape.paths.is_empty() && fill.is_none() {
                    let room = (rect.width, rect.height);
                    let adjust = numbers(shape);
                    match draw::corners(&draw::layers(&name, &shape.paths, &adjust, room)) {
                        Some(corners) => corners,
                        None if is_bent => vec![(0., 0.), (1., 1.)],
                        None => return false,
                    }
                } else {
                    return false;
                };
                let Some(pen) = pen else { return true };
                if let Some(line) = &shape.outline {
                    let has = |end: &Option<ooxml_drawingml::LineEnd>| {
                        end.as_ref().is_some_and(|end| end.end_type != "none")
                    };
                    heads = (has(&line.head_end), has(&line.tail_end));
                }
                (corners, pen)
            }
        };
        let points: Vec<_> = corners
            .into_iter()
            .map(|corner| placed.at(corner))
            .collect();
        let count = points.len() - 1;
        let first = draft.items.len();
        for (index, ends) in points.windows(2).enumerate() {
            let (from, to) = (ends[0], ends[1]);
            if (from.0 - to.0).abs() < 0.3 && (from.1 - to.1).abs() < 0.3 {
                continue;
            }
            // The two ends, whichever is higher.
            let rect = Rect {
                left: from.0,
                top: from.1,
                width: to.0 - from.0,
                height: to.1 - from.1,
            };
            let mut item = Item::new(Thing::new(Kind::Line), rect);
            self.outline(&mut item, Some(pen));
            match (heads.0 && index == 0, heads.1 && index + 1 == count) {
                (true, true) => item.thing.attributes.set("arrow", Some("both")),
                (true, false) => item.thing.attributes.set("arrow", Some("start")),
                (false, true) => item.thing.attributes.set("arrow", None),
                (false, false) => {}
            }
            draft.items.push(item);
        }
        if draft.items.len() > first + 1 {
            let name = format!("line{}-{}", draft.items.len(), shape.base.id);
            for item in &mut draft.items[first..] {
                item.thing.attributes.set("group", Some(&name));
            }
        }
        true
    }

    /// A form that Folio does not have, as a picture of it.
    fn drawing(
        &mut self,
        shape: &Shape,
        placed: &Placed,
        fill: Option<&Ink>,
        pen: Option<&Pen>,
        draft: &mut Draft,
    ) {
        let rect = placed.rect;
        let room = (rect.width.max(0.5), rect.height.max(0.5));
        let paths = match shape.geometry.as_str() {
            "custom" => &shape.paths[..],
            _ => &[],
        };
        let layers = draw::layers(&shape.geometry, paths, &numbers(shape), room);
        let Some((picture, pad)) = draw::draw(&layers, room, placed.flips, fill, pen) else {
            return;
        };
        let path = self.keep_once("png", picture);
        let rect = Rect {
            left: rect.left - pad,
            top: rect.top - pad,
            width: room.0 + 2. * pad,
            height: room.1 + 2. * pad,
        };
        let mut item = Item::new(figure(&alt_of(&shape.base), &path), rect);
        item.is_drawn = true;
        turn(&mut item, placed.turn);
        draft.items.push(item);
    }

    /// A drawing of very many forms, such as a map, is one picture: nobody moves each of its
    /// pieces, and a slide does not hold thousands of things.
    fn join_drawings(&mut self, items: &mut Vec<Item>, first: usize, first_asset: usize) {
        let mut from = first;
        while from < items.len() {
            let is_piece = |item: &&Item| {
                let says = picture_alt(&item.thing).is_some_and(|alt| !alt.is_empty());
                item.is_drawn && !says && item.thing.attributes.get("turn").is_none()
            };
            let count = items[from..].iter().take_while(is_piece).count();
            if count < MANY {
                from += count + 1;
                continue;
            }
            let pieces = items[from..from + count].iter().filter_map(|item| {
                let path = picture_path(&item.thing)?;
                let (_, bytes) = self.assets.iter().find(|(own, _)| *own == path)?;
                Some((item.rect, bytes.as_slice()))
            });
            if let Some((picture, rect)) = draw::join(&pieces.collect::<Vec<_>>()) {
                let path = self.keep_once("png", picture);
                items.drain(from + 1..from + count);
                items[from] = Item::new(figure("", &path), rect);
            }
            from += 1;
        }
        let used: HashSet<_> = items[first..]
            .iter()
            .filter_map(|item| picture_path(&item.thing))
            .collect();
        let mut index = 0;
        self.assets.retain(|(path, _)| {
            index += 1;
            index <= first_asset || used.contains(path)
        });
    }

    // ---- Pictures ----

    /// Puts a file into the folio.
    fn keep(&mut self, extension: &str, bytes: Vec<u8>) -> String {
        let is_alike = |(path, _): &&(String, Vec<u8>)| path.ends_with(&format!(".{extension}"));
        // Those before it are taken.
        let first = self.assets.iter().filter(is_alike).count() + 1;
        let mut paths = (first..).map(|number| format!("assets/image{number}.{extension}"));
        let is_free = |path: &String| {
            !(self.is_taken)(path) && self.assets.iter().all(|(own, _)| own != path)
        };
        let path = paths.find(is_free).expect("numbers do not end");
        self.assets.push((path.clone(), bytes));
        path
    }

    /// The same for a picture that may be there already.
    fn keep_once(&mut self, extension: &str, bytes: Vec<u8>) -> String {
        let known = self.assets.iter().find(|(_, own)| *own == bytes);
        match known {
            Some((path, _)) => path.clone(),
            None => self.keep(extension, bytes),
        }
    }

    /// The bytes of a picture of the file. A drawing is a picture of it.
    fn media(&self, part: &str) -> Option<Cow<'a, [u8]>> {
        let mut media = self.package.media.iter();
        let media = media.find(|media| media.part_path == part)?;
        let part = part.to_ascii_lowercase();
        match part.rsplit('.').next() {
            Some("svg") => draw::read_svg(&media.bytes).map(Cow::Owned),
            Some("emf" | "wmf") => folio_docx::picture_to_png(&media.bytes).map(Cow::Owned),
            _ => Some(Cow::Borrowed(&media.bytes)),
        }
    }

    /// Where a picture of the file is now. None if it cannot be shown.
    fn path(&mut self, part: &str) -> Option<String> {
        if let Some(known) = self.paths.get(part) {
            return known.clone();
        }
        let path = self.media(part).and_then(|bytes| {
            let kind = image::guess_format(&bytes).ok()?;
            let extension = match kind {
                image::ImageFormat::Jpeg => "jpg",
                kind => kind.extensions_str().first()?,
            };
            image::load_from_memory(&bytes).ok()?;
            Some(self.keep_once(extension, bytes.into_owned()))
        });
        self.paths.insert(part.to_owned(), path.clone());
        path
    }

    fn picture(
        &mut self,
        part: &str,
        alt: &str,
        crop: &PictureCrop,
        rect: Rect,
        here: &Here,
    ) -> Option<Item> {
        let Some(path) = self.path(part) else {
            self.lose(ImportLossKind::Pictures, here.number);
            return None;
        };
        let mut item = Item::new(figure(alt, &path), rect);
        let sides = [crop.top, crop.right, crop.bottom, crop.left];
        let sides = sides.map(|side| (side.max(0) as f32 / 100.).round() / 10.);
        let is_left = |a: f32, b: f32| a + b < 99.;
        if sides.iter().any(|side| *side > 0.)
            && is_left(sides[0], sides[2])
            && is_left(sides[1], sides[3])
        {
            let sides = sides.map(|side| short(side.min(99.)));
            item.thing.attributes.set("crop", Some(&sides.join(",")));
        }
        // A picture keeps its own form here, so one that is stretched fills its room.
        let (_, bytes) = self.assets.iter().find(|(own, _)| *own == path)?;
        let reader = image::ImageReader::new(io::Cursor::new(bytes)).with_guessed_format();
        if let Ok((width, height)) = reader.ok()?.into_dimensions() {
            let width = width as f32 * (100. - sides[1] - sides[3]);
            let height = height as f32 * (100. - sides[0] - sides[2]);
            let off = (width / height.max(1.)) / (rect.width / rect.height.max(0.1));
            if off.ln().abs() > 0.01 {
                item.thing.attributes.set("fit", Some("cover"));
            }
        }
        Some(item)
    }

    fn picture_shape(
        &mut self,
        picture: &'a Picture,
        here: &Here<'a, '_>,
        space: &Space,
        draft: &mut Draft,
    ) {
        let own = &picture.base;
        let above = own.placeholder.as_ref();
        let above = above
            .map(|kind| Above::find(kind, here))
            .unwrap_or_default();
        let transform = match own.transform.width == 0 && own.transform.height == 0 {
            true => above.any_transform().unwrap_or(&own.transform),
            false => &own.transform,
        };
        let placed = space.place(transform);
        let Some(part) = picture.media_part_path.as_deref() else {
            self.lose(ImportLossKind::Pictures, here.number);
            return;
        };
        if own.name == LOGO {
            if let Some(path) = self.path(part) {
                self.logo.get_or_insert(path);
            }
            return;
        }
        let changes = Changes {
            flips: (false, false),
            effects: &picture.effects,
            rgb: &|color| rgb(color, here.theme),
        };
        let part = self.changed(part, changes);
        let Some(mut item) = self.picture(&part, &alt_of(own), &picture.crop, placed.rect, here)
        else {
            return;
        };
        item.thing.attributes.set_flips(placed.flips);
        let known = shapes::known(&picture.geometry, (false, false));
        if let Some((shape, _)) = known.filter(|(shape, _)| *shape != Form::Rectangle) {
            item.thing.attributes.set("shape", Some(shape.name()));
        }
        for effect in &picture.effects {
            if let BlipEffect::Alpha { amount } = effect
                && *amount < 0.995
            {
                let rest = ((1. - amount) * 100.).round().clamp(1., 100.);
                let rest = format!("{rest}%");
                item.thing.attributes.set("transparency", Some(&rest));
            }
        }
        if let Some((color, opacity)) = picture
            .fill
            .as_ref()
            .and_then(|fill| color_of(fill, here.theme))
            && opacity > 0.5
        {
            let color = self.color(color);
            item.thing.attributes.set("fill", Some(&color));
        }
        let pen = self.pen_of(picture.outline.as_ref(), None, here);
        self.outline(&mut item, pen.as_ref());
        turn(&mut item, placed.turn);
        draft.items.push(item);
    }

    /// A picture that is seen in a mirror or in other colours is another one.
    fn changed(&mut self, part: &str, changes: Changes) -> String {
        let Some(name) = changes.name() else {
            return part.to_owned();
        };
        let name = format!("{part}{name}");
        if !self.paths.contains_key(&name) {
            let bytes = self.media(part);
            let bytes = bytes.and_then(|bytes| changes.apply(&bytes));
            let path = bytes.map(|bytes| {
                let kind = image::guess_format(&bytes);
                let is_photo = kind.is_ok_and(|kind| kind == image::ImageFormat::Jpeg);
                self.keep(if is_photo { "jpg" } else { "png" }, bytes)
            });
            self.paths.insert(name.clone(), path);
        }
        name
    }

    // ---- Tables, charts and drawings of other programs ----

    fn frame(
        &mut self,
        frame: &'a GraphicFrame,
        here: &Here<'a, '_>,
        space: &Space,
        draft: &mut Draft,
    ) {
        let mut placed = space.place(&frame.base.transform);
        match &frame.data {
            GraphicFrameData::Table(table) => {
                let room = frame.laid_out_width() as f32 / EMU * self.scale;
                if room > 1. && frame.base.transform.width > 0 {
                    placed.rect.width *=
                        room * EMU / self.scale / frame.base.transform.width as f32;
                }
                if let Some(cells) = self.table(table, here) {
                    let mut item = Item::new(Thing::new(Kind::Table), placed.rect);
                    item.cells = Some(cells);
                    item.on_dark = here.is_dark;
                    draft.items.push(item);
                }
            }
            GraphicFrameData::Chart { part_path, .. } => {
                self.lose(ImportLossKind::Charts, here.number);
                let mut charts = self.package.charts.iter();
                let path = part_path.as_deref();
                let chart = charts.find(|chart| Some(chart.part_path.as_str()) == path);
                if let Some(cells) = chart.and_then(|chart| table::of_chart(&chart.chart)) {
                    let mut item = Item::new(Thing::new(Kind::Table), placed.rect);
                    item.cells = Some(cells);
                    item.on_dark = here.is_dark;
                    draft.items.push(item);
                }
            }
            GraphicFrameData::Diagram {
                drawing_part_path, ..
            } => {
                let path = drawing_part_path.as_deref();
                let mut drawings = self.package.diagram_drawings.iter();
                let drawing = drawings.find(|own| Some(own.part_path.as_str()) == path);
                let Some(drawing) = drawing.filter(|drawing| !drawing.shapes.is_empty()) else {
                    self.lose(ImportLossKind::Objects, here.number);
                    return;
                };
                let own = &frame.base.transform;
                let [width, height] = drawing.synthesis_extent.unwrap_or([own.width, own.height]);
                let inside = pptx_parse::ShapeTransform {
                    child_x: Some(0),
                    child_y: Some(0),
                    child_width: Some(width),
                    child_height: Some(height),
                    ..own.clone()
                };
                let space = space.group(&inside);
                self.groups += 1;
                let name = format!("g{}", self.groups);
                let first = draft.items.len();
                let here = Here {
                    part: &drawing.part_path,
                    ..*here
                };
                for node in &drawing.shapes {
                    self.node(node, &here, &space, Some(&name), draft);
                }
                for item in &mut draft.items[first..] {
                    item.thing.attributes.set("group", Some(&name));
                }
            }
            GraphicFrameData::Unknown { picture, .. } => {
                self.lose(ImportLossKind::Objects, here.number);
                let part = picture.as_ref();
                let part = part.and_then(|picture| picture.media_part_path.as_deref());
                if let Some(part) = part
                    && let Some(item) = self.picture(
                        part,
                        &alt_of(&frame.base),
                        &PictureCrop::default(),
                        placed.rect,
                        here,
                    )
                {
                    draft.items.push(item);
                }
            }
        }
    }

    // ---- What a line holds on to ----

    fn tie(&self, xml: &str, draft: &mut Draft) {
        for own in xml.split("<p:cxnSp>").skip(1) {
            let own = own.split("</p:cxnSp>").next().unwrap_or_default();
            let id = |after: &str| {
                let rest = &own[own.find(after)? + after.len()..];
                let rest = &rest[rest.find(r#" id=""#)? + 5..];
                rest[..rest.find('"')?].parse::<u32>().ok()
            };
            let Some(line) = id("<p:cNvPr") else { continue };
            let ends = [id("<a:stCxn"), id("<a:endCxn")];
            // One of several lines holds on only where it starts or ends.
            let mut lines: Vec<_> = draft
                .items
                .iter_mut()
                .filter(|item| item.is_line() && item.id == Some(line))
                .collect();
            if let Some(first) = lines.first_mut() {
                first.ties[0] = ends[0];
            }
            if let Some(last) = lines.last_mut() {
                last.ties[1] = ends[1];
            }
        }
    }

    // ---- What all slides have ----

    fn look_of_all(&mut self, slides: &mut [Draft]) {
        let items = slides.iter().flat_map(|slide| &slide.items);
        let texts = items.filter(|item| item.thing.kind == Kind::Text);
        let mut all: Vec<Line> = Vec::new();
        all.extend(texts.flat_map(|item| item.lines.iter().cloned()));
        if let Some(size) = most(&all, |_, words| (words.size * 100.).round() as i32) {
            self.text = (size as f32 / 100.).clamp(6., 72.);
        }
        let dark = all.iter().flat_map(|line| &line.words);
        let dark = dark.filter_map(|words| Some((words.color?, words.text.trim().len())));
        self.ink = most_of(dark.filter(|(color, _)| color.iter().all(|part| *part <= 60)))
            .unwrap_or(parts::INK);
        let letters = |line: &Line| line.words.iter().map(|words| words.text.len()).sum();
        let part = |own: f32| (own * 100.).round() as i32;
        let spacings = all
            .iter()
            .map(|line| (part(line.spacing * LINE), letters(line)));
        self.line_spacing = most_of(spacings)
            .filter(|own| (own - 100).abs() > 1)
            .map(|own| own as f32 / 100.);
        let items = slides.iter().flat_map(|slide| &slide.items);
        let texts = items.filter(|item| item.thing.kind == Kind::Text && item.lines.len() > 1);
        let betweens = texts.map(|item| {
            let letters = item.lines.iter().map(letters).sum();
            (part(item.spacing.between), letters)
        });
        self.between = most_of(betweens)
            .map(|own| own as f32 / 100.)
            .filter(|own| (own - self.text * 0.35).abs() > 0.3);
        let titles = slides.iter().flat_map(|slide| &slide.items);
        let titles = titles.filter(|item| item.thing.kind == Kind::Title);
        let titles: Vec<_> = titles.flat_map(|item| item.lines.iter().cloned()).collect();
        self.has_bold_titles = most(&titles, |_, words| words.style.bold).unwrap_or(true);
        let count = slides
            .iter()
            .filter(|slide| !slide.is_cover && !slide.is_section)
            .count();
        let with_number = slides.iter().filter(|slide| slide.has_number).count();
        self.has_numbers = with_number * 2 >= count.max(1);
        let mut footers: BTreeMap<String, usize> = BTreeMap::new();
        for slide in slides.iter() {
            if let Some(footer) = &slide.footer {
                *footers.entry(plain(&footer.lines)).or_default() += 1;
            }
        }
        let common = footers.into_iter().max_by_key(|(_, count)| *count);
        self.footer = common
            .filter(|(_, times)| times * 2 >= count)
            .map(|(text, _)| text);
        for slide in slides {
            let own = slide.footer.take();
            slide
                .items
                .extend(own.filter(|own| Some(plain(&own.lines)) != self.footer));
        }
        for font in std::mem::take(&mut self.fonts) {
            let own = folio_docx::page_font(&font).unwrap_or(self.font);
            // The light one of a pair is close enough to say nothing.
            if !font.starts_with(own.name()) {
                let kind = ImportLossKind::Font(font, own.name());
                self.losses.insert(kind, BTreeSet::new());
            }
        }
    }

    // ---- Folio Text ----

    /// The words of a colour: a tone of the accent, a name or its number.
    fn text_color(&self, color: [u8; 3]) -> TextColor {
        let is_near = |other: [u8; 3]| {
            let mut pairs = other.iter().zip(color);
            pairs.all(|(a, b)| a.abs_diff(b) <= 2)
        };
        let mut tones = Tone::ALL.into_iter();
        match tones.find(|tone| is_near(tone.of(self.accent))) {
            Some(tone) => TextColor::Accent(tone),
            None => TextColor::from_rgb(color),
        }
    }

    fn color(&self, color: [u8; 3]) -> String {
        match color {
            [255, 255, 255] => "white".into(),
            _ => self.text_color(color).to_string(),
        }
    }

    /// The colour that words have when nothing is said, on a ground like this.
    fn ink(&self, kind: &Kind, slide: &Draft, on_dark: bool) -> [u8; 3] {
        let is_special = slide.is_cover || slide.is_section;
        match kind {
            _ if on_dark => [255; 3],
            Kind::Title => self.accent,
            Kind::Subtitle | Kind::Source => parts::MUTED,
            Kind::Text if is_special => parts::MUTED,
            _ => self.ink,
        }
    }

    /// The thing as it is written on its slide.
    fn write(&self, item: &Item, slide: &Draft) -> Thing {
        let mut thing = self.write_look(item, slide);
        let own = |own: &&Move| item.id == Some(own.id) || item.groups.contains(&own.id);
        moves::write(
            &mut thing,
            &item.lines,
            slide.moves.iter().filter(own),
            &slide.moves,
        );
        thing
    }

    fn write_look(&self, item: &Item, slide: &Draft) -> Thing {
        let mut thing = item.thing.clone();
        let is_special = slide.is_cover || slide.is_section;
        let color = |color: [u8; 3]| self.text_color(color);
        if !item.lines.is_empty() {
            let ink = self.ink(&thing.kind, slide, item.on_dark);
            let mut lines = item.lines.clone();
            for words in lines.iter_mut().flat_map(|line| &mut line.words) {
                words.color = words.color.filter(|own| !is_like(*own, ink));
            }
            let part = match (&thing.kind, is_special) {
                (Kind::Title, true) => 2.6,
                (Kind::Title, false) => 1.7,
                (Kind::Subtitle, true) => 1.4,
                (Kind::Subtitle, false) => 1.14,
                (Kind::Source, _) => 0.64,
                (_, true) => 1.14,
                (_, false) => 1.,
            };
            let usual = self.text * part;
            let own = most(&lines, |_, words| {
                (words.size * item.scale * 100.).round() as i32
            });
            let own = own.map_or(usual, |own| own as f32 / 100.).clamp(4., 200.);
            let own = item.spacing.blank.map_or(own, |own| own * item.scale);
            let size = if (own - usual).abs() > 0.05 {
                own
            } else {
                usual
            };
            let whole = Whole {
                size,
                color: most(&lines, |_, words| words.color).flatten(),
                font: self.font,
                align: most(&lines, |line, _| line.align).unwrap_or_default(),
                is_bold: thing.kind == Kind::Title && self.has_bold_titles,
                ink,
            };
            thing.lines = words::write(&lines, &whole, item.scale, &color);
            let attributes = &mut thing.attributes;
            if let Some(color) = whole.color {
                attributes.set("color", Some(&self.color(color)));
            }
            if whole.align != Align::Left {
                attributes.set("align", Some(whole.align.name()));
            }
            match item.vertical {
                Side::Top => {}
                Side::Middle => attributes.set("vertical", Some("middle")),
                Side::Bottom => attributes.set("vertical", Some("bottom")),
            }
            if size != usual {
                attributes.set("size", Some(&short(size)));
            }
            let spacing = most(&lines, |line, _| (line.spacing * LINE * 100.).round());
            let spacing = spacing.map_or(1., |own| own / 100.);
            let (usual, between) = match thing.kind {
                Kind::Title => (0.92, 0.),
                Kind::Text => (1., self.between.unwrap_or(size * 0.35)),
                _ => (1., 0.),
            };
            if (spacing - self.line_spacing.unwrap_or(usual)).abs() > 0.011 {
                attributes.set("line-spacing", Some(&short(spacing)));
            }
            let own = (item.spacing.between * item.scale * 10.).round() / 10.;
            if lines.len() > 1 && (own - between).abs() > 0.3 {
                attributes.set("paragraph-spacing", Some(&short(own)));
            }
        }
        if let Some(cells) = &item.cells {
            let usual = self.text * 0.86;
            let size = half(cells.size * item.scale).clamp(4., 72.);
            let size = match cells.size == 0. || (size - usual).abs() <= 0.3 {
                true => half(usual * if cells.size == 0. { item.scale } else { 1. }),
                false => size,
            };
            if (size - usual).abs() > 0.3 {
                thing.attributes.set("size", Some(&short(size)));
            }
            thing.lines = cells.write(self.font, size, item.scale, item.on_dark, &color);
        }
        if let Some(margin) = item.margin() {
            thing.attributes.set("margin", Some(&margin));
        }
        if !item.in_layout {
            let square = self.size.0 / 16.;
            let part = |length: f32| short(length / square);
            let rect = item.rect;
            let at = format!("{},{}", part(rect.left), part(rect.top));
            thing.attributes.set("at", Some(&at));
            if item.is_line() {
                let (x, y) = (rect.left + rect.width, rect.top + rect.height);
                let to = format!("{},{}", part(x), part(y));
                thing.attributes.set("to", Some(&to));
            } else {
                let least = |length: f32| part(length.max(square * 0.01));
                let size = format!("{}x{}", least(rect.width), least(rect.height));
                thing.attributes.set("box", Some(&size));
            }
        }
        thing
    }

    /// The guides, unless they are the two in the middle that are there anyway.
    fn guides(&self) -> Option<String> {
        let xml = self.package.part_bytes("ppt/presentation.xml")?;
        let xml = String::from_utf8_lossy(xml);
        let file = roxmltree::Document::parse(&xml).ok()?;
        let page = &self.package.presentation;
        let (width, height) = (page.width_emu as f32 / EMU, page.height_emu as f32 / EMU);
        let scale = (self.size.0 / width).min(self.size.1 / height);
        let square = self.size.0 / 16.;
        let mut guides = Guides::default();
        let is_guide = |node: &roxmltree::Node<'_, '_>| node.tag_name().name() == "guide";
        for guide in file.descendants().filter(is_guide) {
            let is_level = guide.attribute("orient") == Some("horz");
            let (lines, own, length) = match is_level {
                true => (&mut guides.level, height, self.size.1),
                false => (&mut guides.upright, width, self.size.0),
            };
            let Some(Ok(pos)) = guide.attribute("pos").map(str::parse::<f32>) else {
                continue;
            };
            let at = (length - own * scale) / 2. + pos / 8. * scale;
            if (0. ..=length).contains(&at) {
                lines.push(f64::from(at / square));
            }
        }
        let usual = Guides::usual(f64::from(self.size.1 / square)).to_string();
        let own = guides.to_string();
        (guides != Guides::default() && own != usual).then_some(own)
    }

    fn set_look(&self, deck: &mut Deck) {
        deck.set_look("paper", self.paper);
        deck.set_look("font", Some(self.font.name()));
        if (self.text - 14.).abs() > 0.1 {
            deck.set_look("size", Some(&short(self.text)));
        }
        let points = |own: Option<f32>| own.map(short);
        deck.set_look("line-spacing", points(self.line_spacing).as_deref());
        deck.set_look("paragraph-spacing", points(self.between).as_deref());
        if self.ink != parts::INK {
            let ink = TextColor::Rgb(self.ink).to_string();
            deck.set_look("color", Some(&ink));
        }
        let accent = TextColor::Rgb(self.accent).to_string();
        deck.set_look("accent", Some(&accent));
        deck.set_look("footer", self.footer.as_deref());
        deck.set_look("stamp", self.stamp.as_deref());
        deck.set_look("logo", self.logo.as_deref());
        deck.set_look("guides", self.guides().as_deref());
        if !self.has_numbers {
            deck.set_look("numbers", Some("no"));
        }
        if !self.has_bold_titles {
            deck.set_look("titles", Some("regular"));
        }
    }

    fn add(&self, deck: &mut Deck, slide: &Draft) {
        let index = deck.slides().count();
        deck.insert_slides(index, "::: slide\n:::\n");
        let own = deck.slide_mut(index).expect("it was put there");
        if slide.is_cover {
            own.root.attributes.set("cover", None);
        } else if slide.is_section {
            own.root.attributes.set("section", None);
        } else if let Some(fill) = slide.background {
            self.set_fill(&mut own.root.attributes, fill);
        }
        let root = &mut own.root.attributes;
        for (name, value) in [("transition", &slide.transition), ("next", &slide.next)] {
            if let Some(value) = value {
                root.set(name, Some(value));
            }
        }
        let mut things: Vec<_> = slide
            .items
            .iter()
            .map(|item| self.write(item, slide))
            .collect();
        self.hold(slide, &mut things);
        for thing in things {
            own.add(thing);
        }
        own.write_notes(slide.notes.join("\n").trim());
    }

    /// Lines that held on to something there do so here, where they come to the same place.
    fn hold(&self, slide: &Draft, things: &mut [Thing]) {
        for (index, item) in slide.items.iter().enumerate() {
            for (end, tie) in item.ties.iter().enumerate() {
                let Some(on) = tie else { continue };
                let mut items = slide.items.iter();
                let Some(on) = items.position(|own| own.id == Some(*on) && !own.is_line()) else {
                    continue;
                };
                let rect = item.rect;
                let point = match end {
                    0 => (rect.left, rect.top),
                    _ => (rect.left + rect.width, rect.top + rect.height),
                };
                let far = |(x, y): (f32, f32)| (x - point.0).hypot(y - point.1);
                let dots = folio_print::dots(&things[on], slide.items[on].rect);
                let dot = dots
                    .into_iter()
                    .min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
                let Some((dot, _)) = dot.filter(|(_, at)| far(*at) < 4.) else {
                    continue;
                };
                let name = match things[on].attributes.get("name") {
                    Some(name) => name.to_owned(),
                    None => {
                        let name = format!("box{}", on + 1);
                        things[on].attributes.set("name", Some(&name));
                        name
                    }
                };
                let word = ["at", "to"][end];
                let end = format!("{name}.{}", dot.name());
                things[index].attributes.set(word, Some(&end));
            }
        }
    }

    fn build<'s>(&self, slides: impl IntoIterator<Item = &'s Draft>) -> Deck {
        let mut deck = Deck::parse("");
        for slide in slides {
            self.add(&mut deck, slide);
        }
        self.set_look(&mut deck);
        deck
    }

    // ---- What fits ----

    /// Folio's lines stand a little further apart. A text that needs more room than it has gets
    /// it, or smaller letters where there is none.
    fn fit(&self, slides: &mut [Draft]) {
        let mut open: Vec<_> = (0..slides.len()).collect();
        for pass in 0..5 {
            let deck = self.build(open.iter().map(|index| &slides[*index]));
            let Ok(out) = layout_slides(&deck, &NoPictures) else {
                return;
            };
            let mut next = Vec::new();
            for ((index, layout), own) in open.iter().zip(&out.slides).zip(deck.slides()) {
                let slide = &mut slides[*index];
                let needs: Vec<_> = own
                    .root
                    .things
                    .iter()
                    .filter(|thing| thing.kind != Kind::Speaker)
                    .map(|thing| layout.get(thing.id).map(|placed| placed.needs))
                    .collect();
                let mut is_done = true;
                let mut above = 0.;
                for (at, own) in needs.into_iter().enumerate() {
                    let above = std::mem::replace(&mut above, own.unwrap_or(0.));
                    let Some(needs) = own.filter(|_| slide.items[at].has_text()) else {
                        continue;
                    };
                    if let Some(gap) = slide.items[at].below {
                        let before = &mut slide.items[at - 1];
                        let free = before.sides.map_or(0., |sides| sides[2]);
                        if before.sides.is_none() {
                            before.rect.height = above;
                        }
                        let top = before.rect.top + above - free + gap;
                        slide.items[at].rect.top = top;
                        slide.items[at].rect.height = needs;
                    }
                    is_done &= !self.give_room(slide, at, needs, pass);
                }
                if !is_done {
                    next.push(*index);
                }
            }
            if next.is_empty() {
                return;
            }
            open = next;
        }
    }

    /// Whether something changed.
    fn give_room(&self, slide: &mut Draft, at: usize, needs: f32, pass: usize) -> bool {
        let item = &slide.items[at];
        let more = needs - item.rect.height;
        if more <= 0.6 {
            return false;
        }
        if item.is_wide && pass == 0 {
            // Its lines are not broken there, however little room they have.
            let widest = item.lines.iter().map(|line| {
                let of = |text: &str| text.split('\n').map(|own| own.chars().count()).max();
                let words = line.words.iter();
                words
                    .map(|words| of(&words.text).unwrap_or(0) as f32 * words.size * 0.62)
                    .sum::<f32>()
            });
            let width = widest.fold(0., f32::max);
            let align = item.lines.first().map(|line| line.align);
            let item = &mut slide.items[at];
            let wider = width - item.rect.width;
            if wider > 0. {
                item.rect.width = width;
                item.rect.left -= match align {
                    Some(Align::Center) => wider / 2.,
                    Some(Align::Right) => wider,
                    _ => 0.,
                };
                return true;
            }
        }
        let item = &mut slide.items[at];
        if let Some([top, _, bottom, _]) = &mut item.sides {
            // Its words go on over the room around them there, and stay where they are.
            let (above, below) = match item.vertical {
                Side::Top => (0., more.min(*bottom)),
                Side::Bottom => (more.min(*top), 0.),
                Side::Middle => {
                    let each = (more / 2.).min(*top).min(*bottom);
                    (each, each)
                }
            };
            if above + below > 0.3 {
                *top -= above;
                *bottom -= below;
                return true;
            }
        } else {
            let grown = grow(item.rect, item.vertical, more);
            let own = item.rect;
            let is_little = more <= (own.height * 0.3).max(8.);
            let is_on = grown.top >= own.top.min(0.)
                && grown.top + grown.height <= (own.top + own.height).max(self.size.1);
            let is_turned = item.thing.attributes.turn().is_some();
            let is_free = || {
                let mut others = slide.items.iter().enumerate();
                others.all(|(other, item)| {
                    let is_ground = item.is_line() || covers(item.rect, own, 0.);
                    other == at || is_ground || !covers(grown, item.rect, 1.)
                })
            };
            if is_little && is_on && !is_turned && is_free() {
                slide.items[at].rect = grown;
                return true;
            }
        }
        let item = &mut slide.items[at];
        if item.scale > LEAST {
            let part = (item.rect.height / needs).sqrt().clamp(0.88, 0.97);
            item.scale = (item.scale * part).max(LEAST);
            return true;
        }
        let vertical = item.vertical;
        item.rect = grow(item.rect, vertical, more);
        true
    }

    /// What stands where the layout has it is in the layout.
    fn tidy(&self, slide: &mut Draft) {
        let side = self.size.0 / 960.
            * if slide.is_cover || slide.is_section {
                66.
            } else {
                42.
            };
        let width = self.size.0 * (1. - 84. / 960.);
        let is_near = |a: f32, b: f32| (a - b).abs() < NEAR;
        let mut candidates: Vec<_> = (0..slide.items.len())
            .filter(|at| {
                let item = &slide.items[*at];
                let kind = &item.thing.kind;
                let can = matches!(
                    kind,
                    Kind::Title | Kind::Subtitle | Kind::Source | Kind::Table | Kind::Text
                ) && !item.thing.is_framed();
                let attributes = &item.thing.attributes;
                let is_free = ["turn", "layer", "group"]
                    .iter()
                    .all(|name| !attributes.has(name));
                can && is_free
                    && (is_near(item.rect.left, side) || *kind == Kind::Source)
                    && is_near(item.rect.width, width)
            })
            .collect();
        candidates.sort_by(|a, b| {
            let of = |at: &usize| {
                let item = &slide.items[*at];
                (item.thing.kind == Kind::Source, item.rect.top)
            };
            of(a).0.cmp(&of(b).0).then(of(a).1.total_cmp(&of(b).1))
        });
        // Together they can stand where none does alone.
        let mut is_over = false;
        for at in &candidates {
            slide.items[*at].in_layout = true;
        }
        if candidates.is_empty() || self.is_same(slide) {
            candidates.clear();
        }
        for at in &candidates {
            slide.items[*at].in_layout = false;
        }
        for at in candidates {
            let is_source = slide.items[at].thing.kind == Kind::Source;
            if is_over && !is_source {
                continue;
            }
            slide.items[at].in_layout = true;
            if !self.is_same(slide) {
                slide.items[at].in_layout = false;
                is_over = true;
            }
        }
        // What the layout holds is written first.
        slide.items.sort_by_key(|item| match item.thing.kind {
            Kind::Title if item.in_layout => 0,
            Kind::Subtitle if item.in_layout => 1,
            _ if item.in_layout => 2,
            _ => 3,
        });
    }

    /// Whether everything in the layout is where it was.
    fn is_same(&self, slide: &Draft) -> bool {
        let deck = self.build([slide]);
        let Ok(out) = layout_slide(&deck, 0, &NoPictures, &[], None) else {
            return false;
        };
        let Some(own) = deck.slide(0) else {
            return false;
        };
        let things = own.root.things.iter();
        let mut pairs = things
            .filter(|thing| thing.kind != Kind::Speaker)
            .zip(&slide.items);
        pairs.all(|(thing, item)| {
            if !item.in_layout {
                return true;
            }
            let Some(placed) = out.slides[0].get(thing.id) else {
                return false;
            };
            let is_near = |a: f32, b: f32| (a - b).abs() < NEAR;
            is_near(placed.rect.left, item.rect.left)
                && is_near(placed.rect.top, item.rect.top)
                && (item.cells.is_none() || is_near(placed.rect.height, item.rect.height))
        })
    }

    // ---- Comments ----

    fn comments(&self, source: &str) -> io::Result<Vec<CommentThread>> {
        let all = &self.package.comments;
        if all.is_empty() {
            return Ok(Vec::new());
        }
        let spans = Deck::parse(source).slide_spans();
        let read = |comment: &pptx_parse::Comment| {
            let mut authors = self.package.comment_authors.iter();
            let author = authors.find(|author| author.id == comment.author_id);
            let author = author.map_or_else(String::new, |author| author.name.clone());
            // PowerPoint often leaves out where on earth it was that late.
            let created = comment.created.clone().unwrap_or_default();
            let created = [created.clone(), format!("{created}Z")];
            let mut created = created.into_iter();
            match created.find(|time| folio_package::is_time(time)) {
                Some(created) => Comment::at(author, created, comment.text.clone()),
                None => Comment::new(author, comment.text.clone()),
            }
        };
        let mut threads = Vec::new();
        for first in all.iter().filter(|comment| comment.parent_id.is_none()) {
            let mut slides = self.package.slides.iter();
            let slide = slides.position(|slide| slide.part_path == first.slide_part_path);
            let Some(span) = slide.and_then(|slide| spans.get(slide)) else {
                continue;
            };
            let head = source[span.clone()].lines().next().unwrap_or_default();
            let anchor = CommentAnchor::at(source, span.start..span.start + head.len());
            let answers = all
                .iter()
                .filter(|other| other.parent_id.as_ref() == Some(&first.id));
            let comments = [first].into_iter().chain(answers).map(read);
            threads.push(CommentThread {
                id: comment_id()?,
                anchor: anchor.expect("it is the head of a slide"),
                shared: true,
                resolved: first.status.as_deref() == Some("resolved"),
                comments: comments.collect::<io::Result<_>>()?,
            });
        }
        Ok(threads)
    }
}

/// What a placeholder takes from: the one of the layout, and the one of the template.
#[derive(Clone, Copy, Default)]
struct Above<'a> {
    layout: Option<&'a Shape>,
    master: Option<&'a Shape>,
}

impl<'a> Above<'a> {
    fn find(own: &'a Placeholder, here: &Here<'a, '_>) -> Self {
        let find = |nodes: &'a [ShapeNode], wanted: &dyn Fn(&Placeholder) -> bool| {
            nodes.iter().find_map(|node| match node {
                ShapeNode::Shape(shape) => {
                    let kind = shape.base.placeholder.as_ref()?;
                    wanted(kind).then_some(shape)
                }
                _ => None,
            })
        };
        let layout = here
            .layout
            .and_then(|layout| find(&layout.shapes, &|kind| own.matches(kind)));
        let kind = layout.and_then(|shape| shape.base.placeholder.as_ref());
        let kind = kind.unwrap_or(own).placeholder_type.as_deref();
        let kind = match kind {
            Some("title" | "ctrTitle") => "title",
            Some(kind @ ("dt" | "ftr" | "sldNum")) => kind,
            _ => "body",
        };
        let master = here.master.and_then(|master| {
            find(&master.shapes, &|other| {
                other.placeholder_type.as_deref().unwrap_or("body") == kind
            })
        });
        Self { layout, master }
    }

    fn kind(&self, own: &'a Placeholder) -> &'a str {
        let layout = self
            .layout
            .and_then(|shape| shape.base.placeholder.as_ref());
        let layout = layout.and_then(|kind| kind.placeholder_type.as_deref());
        own.placeholder_type.as_deref().or(layout).unwrap_or("body")
    }

    fn any_transform(&self) -> Option<&'a pptx_parse::ShapeTransform> {
        let shapes = [self.layout, self.master].into_iter().flatten();
        let mut transforms = shapes.map(|shape| &shape.base.transform);
        transforms.find(|own| own.width != 0 || own.height != 0)
    }

    fn transform(&self, shape: &'a Shape) -> &'a pptx_parse::ShapeTransform {
        let own = &shape.base.transform;
        match own.width == 0 && own.height == 0 {
            true => self.any_transform().unwrap_or(own),
            false => own,
        }
    }

    fn fill(&self) -> Option<&'a ShapeFill> {
        let shapes = [self.layout, self.master].into_iter().flatten();
        shapes.into_iter().find_map(|shape| shape.fill.as_ref())
    }

    fn outline(&self) -> Option<&'a ShapeOutline> {
        let shapes = [self.layout, self.master].into_iter().flatten();
        shapes.into_iter().find_map(|shape| shape.outline.as_ref())
    }
}

/// A form of Folio, with what makes it the same.
struct FormOf {
    shape: Form,
    corner: Option<f32>,
    turn: f32,
    flips: (bool, bool),
}

/// Where a link of this part of the file goes, if that is a place outside.
fn link_of(package: &PptxPackage, part: &str, id: &str) -> Option<String> {
    let mut relations = package.relationships.get(part)?.iter();
    let relation = relations.find(|own| own.id == id)?;
    let is_outside = relation.target_mode == TargetMode::External;
    (is_outside && folio_docx::external_link(&relation.target)).then(|| relation.target.clone())
}

/// Whether it has a shadow that can be seen. Every one is the one of Folio here.
fn has_shadow(effects: Option<&ooxml_drawingml::ShapeEffects>) -> bool {
    effects.is_some_and(|effects| effects.outer_shadow.is_some())
}

fn form(shape: &Shape, placed: &Placed) -> Option<FormOf> {
    let geometry = shape.geometry.as_str();
    let (own, turn, flips) = match shapes::known(geometry, placed.flips) {
        Some((own, turn)) => (own, turn, (false, false)),
        None => {
            let (own, turn) = shapes::known(geometry, (false, false))?;
            // There the words of one that is mirrored down stand on their head.
            let has_words = shape.text.as_ref().is_some_and(|body| {
                let mut runs = body.paragraphs.iter().flat_map(|paragraph| &paragraph.runs);
                runs.any(|run| !run.text.trim().is_empty())
            });
            if placed.flips.1 && has_words {
                return None;
            }
            (own, turn, placed.flips)
        }
    };
    let (width, height) = (placed.rect.width, placed.rect.height);
    let least = width.min(height);
    let corner = match (own, geometry) {
        (Form::Rounded, "flowChartTerminator") => Some(least / 2.),
        (Form::Rounded, _) => {
            let part = shape.adjust_values.get("adj").copied();
            Some(least * part.unwrap_or(0.166_67).clamp(0., 0.5) as f32)
        }
        // The point of ours is in the middle.
        (Form::Triangle, _) => {
            let point = shape.adjust_values.get("adj").copied();
            if point.is_some_and(|point| (point - 0.5).abs() > 0.03) {
                return None;
            }
            None
        }
        // Its point is where somebody put it.
        (Form::Callout, _) => {
            let of = |name: &str| shape.adjust_values.get(name).copied();
            let is_ours =
                |own: Option<f64>, ours: f64| own.is_some_and(|own| (own - ours).abs() < 0.03);
            let down = f64::from(1. / shapes::CALLOUT - 0.5);
            if !is_ours(of("adj1"), -0.32) || !is_ours(of("adj2"), down) {
                return None;
            }
            None
        }
        _ => None,
    };
    Some(FormOf {
        shape: own,
        corner,
        turn,
        flips,
    })
}

fn numbers(shape: &Shape) -> HashMap<String, f64> {
    let numbers = shape.adjust_values.iter();
    numbers
        .map(|(name, value)| (name.clone(), *value))
        .collect()
}

fn base(node: &ShapeNode) -> &pptx_parse::ShapeBase {
    match node {
        ShapeNode::Shape(own) => &own.base,
        ShapeNode::Picture(own) => &own.base,
        ShapeNode::GraphicFrame(own) => &own.base,
        ShapeNode::Group(own) => &own.base,
    }
}

fn has_media(shape: &SourceShape) -> bool {
    matches!(shape.media, Some(MediaKind::Video | MediaKind::Audio))
        || shape.children.iter().any(has_media)
}

fn alt_of(base: &pptx_parse::ShapeBase) -> String {
    let words = base.description.as_deref().unwrap_or_default();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn figure(alt: &str, path: &str) -> Thing {
    let mut own = String::new();
    for sign in alt.chars() {
        if matches!(sign, '\\' | '[' | ']') {
            own.push('\\');
        }
        own.push(sign);
    }
    Thing::new(Kind::Picture(format!("![{own}]({path})")))
}

/// The room of its words.
fn inside(item: &Item) -> Rect {
    let [top, right, bottom, left] = item.sides.unwrap_or_default();
    let rect = item.rect;
    Rect {
        left: rect.left + left,
        top: rect.top + top,
        width: (rect.width - left - right).max(1.),
        height: (rect.height - top - bottom).max(1.),
    }
}

/// Whether a text says only which slide it is on.
fn is_number(body: &TextBody) -> bool {
    let runs = body.paragraphs.iter().flat_map(|paragraph| &paragraph.runs);
    let mut runs = runs.filter(|run| !run.text.trim().is_empty()).peekable();
    let is_field = |run: &pptx_parse::TextRun| run.field_type.as_deref() == Some("slidenum");
    runs.peek().is_some() && runs.all(is_field)
}

/// What there is the most of.
fn most_of<T: PartialEq>(all: impl Iterator<Item = (T, usize)>) -> Option<T> {
    let mut counts: Vec<(T, usize)> = Vec::new();
    for (own, count) in all {
        match counts.iter_mut().find(|(other, _)| *other == own) {
            Some((_, counted)) => *counted += count,
            None => counts.push((own, count)),
        }
    }
    let mut most: Option<(T, usize)> = None;
    for (own, count) in counts {
        if most.as_ref().is_none_or(|(_, most)| count > *most) {
            most = Some((own, count));
        }
    }
    most.map(|(own, _)| own)
}

fn turn(item: &mut Item, degrees: f32) {
    let degrees = (degrees + 180.).rem_euclid(360.) - 180.;
    let value = (degrees.abs() > 0.05).then(|| short((degrees * 10.).round() / 10.));
    match value {
        Some(value) => item.thing.attributes.set("turn", Some(&value)),
        None => item.thing.attributes.remove("turn"),
    }
}

/// A number with two decimals at most.
fn short(value: f32) -> String {
    let value = (f64::from(value) * 100.).round() / 100.;
    // Nothing is never less than nothing.
    format!("{}", value + 0.)
}

fn plain(lines: &[Line]) -> String {
    let lines = lines.iter().map(|line| {
        let words = line.words.iter().map(|words| words.text.as_str());
        words.collect::<String>()
    });
    lines.collect::<Vec<_>>().join(" ").trim().to_owned()
}

fn rgb(color: &ColorValue, theme: &Theme) -> Option<[u8; 3]> {
    let hex = hex_of(Some(color), Some(theme))?;
    let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()?;
    let [_, red, green, blue] = value.to_be_bytes();
    Some([red, green, blue])
}

/// What a fill looks like. None if there is nothing to see.
fn ink_of(fill: &ShapeFill, theme: &Theme) -> Option<Ink> {
    let own = |color: &ColorValue| Some((rgb(color, theme)?, alpha_of(color) as f32));
    let plain = |color: &ColorValue| own(color).map(|(color, opacity)| Ink::Plain(color, opacity));
    let ink = match (&fill.gradient, &fill.pattern) {
        _ if matches!(fill.fill_type.as_str(), "none" | "picture") => None,
        (Some(gradient), _) => {
            let stops = gradient.stops.iter().filter_map(|stop| {
                let (color, opacity) = own(&stop.color)?;
                Some((stop.position as f32 / 100_000., color, opacity))
            });
            let mut stops: Vec<_> = stops.collect();
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            let is_way = gradient.gradient_type == "linear";
            let angle = is_way.then(|| gradient.angle.unwrap_or(0.) as f32);
            (!stops.is_empty()).then_some(Ink::Blend { stops, angle })
        }
        (None, Some(pattern)) => plain(&pattern.bg).or_else(|| plain(&pattern.fg)),
        (None, None) => fill.color.as_ref().and_then(plain),
    };
    ink.filter(|ink| match ink {
        Ink::Plain(_, opacity) => *opacity > 0.02,
        Ink::Blend { stops, .. } => stops.iter().any(|stop| stop.2 > 0.02),
    })
}

/// The one colour that a fill is most like, and how much of it is there.
fn color_of(fill: &ShapeFill, theme: &Theme) -> Option<([u8; 3], f32)> {
    ink_of(fill, theme).map(|ink| ink.plain())
}

/// Black words are as black as those of Folio.
fn is_like(color: [u8; 3], ink: [u8; 3]) -> bool {
    let is_black = |color: [u8; 3]| color.iter().all(|own| *own <= 60);
    color == ink
        || ink == parts::INK && is_black(color)
        || ink == [255; 3] && color.iter().all(|own| *own >= 250)
}

/// A room that is this much higher, with its words where they were.
fn grow(rect: Rect, vertical: Side, more: f32) -> Rect {
    let up = match vertical {
        Side::Top => 0.,
        Side::Middle => more / 2.,
        Side::Bottom => more,
    };
    Rect {
        top: rect.top - up,
        height: rect.height + more,
        ..rect
    }
}

/// Whether they lie on one another by more than this.
fn covers(a: Rect, b: Rect, by: f32) -> bool {
    a.left + a.width > b.left + by
        && b.left + b.width > a.left + by
        && a.top + a.height > b.top + by
        && b.top + b.height > a.top + by
}

/// The sizes that the words of a page can have.
fn page_size(size: f32) -> f32 {
    size.clamp(*HouseStyle::SIZES.start(), *HouseStyle::SIZES.end())
}
