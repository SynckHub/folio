//! A presentation of ours as a PowerPoint file. Every text, table, picture and form is one that
//! somebody can edit there, at the place where our layout puts it.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
};

use folio_docx::{DocxError, Escaped, external_link, image_type, webp_to_png, write_zip};
use folio_format::{Crop, Fill, Language, PageFont, Pattern, Resources, Script, TextColor};
use folio_package::CommentThread;
use folio_print::{
    PrintError, Rect,
    parts::{
        CellPart, ChartPart, LINK, LineLook, LinePart, Paragraph, PicturePart, SlidePart,
        SlidePartKind, SlideParts, TablePart, TextOf, TextPart, Vertical,
    },
    picture_alt, slide_parts,
};
use slide_format::{Attributes, Deck, End, Guides, Id, Kind, Shape, Slide, Thing, motion::Play};

use crate::{
    BAR, DRAWING, FOOTNOTES, LOGO, OFFICE, SLIDES, STAMP, UNCHECKED, chart,
    motion::{self, Step, Target},
    shapes,
    template::{self, Base, Colors, Master, ROOM, XML, emu, hundredths},
};

pub struct Export {
    pub bytes: Vec<u8>,
    pub losses: Vec<Loss>,
}

/// What the PowerPoint file does not have, with the number of the slide from one.
#[derive(Clone, Debug, PartialEq)]
pub enum Loss {
    /// A window, which is only its name there.
    Window(usize, String),
    /// A picture that is not in the folio, or that PowerPoint cannot show.
    Picture(usize, String),
    /// Comments that are resolved, or on words that are gone.
    Comments(usize),
}

#[derive(Debug)]
pub enum Error {
    Layout(PrintError),
    File(DocxError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Layout(error) => error.fmt(f),
            Self::File(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

/// Another part of the file that a part names.
pub struct Relation {
    kind: &'static str,
    target: String,
    is_external: bool,
}

/// What a part of the file names, in the order of their numbers.
#[derive(Default)]
pub struct Relations(Vec<Relation>);

impl Relations {
    pub fn add(&mut self, kind: &'static str, target: &str, is_external: bool) -> String {
        let same = |own: &Relation| {
            own.kind == kind && own.target == target && own.is_external == is_external
        };
        let index = self.0.iter().position(same).unwrap_or_else(|| {
            self.0.push(Relation {
                kind,
                target: target.to_owned(),
                is_external,
            });
            self.0.len() - 1
        });
        format!("rId{}", index + 1)
    }

    pub fn write(&self) -> String {
        let mut out = format!(
            r#"{XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
        );
        for (index, relation) in self.0.iter().enumerate() {
            let mode = if relation.is_external {
                r#" TargetMode="External""#
            } else {
                ""
            };
            let kind = match relation.kind.contains(':') {
                true => relation.kind.to_owned(),
                false => format!("{OFFICE}/{}", relation.kind),
            };
            write!(
                out,
                r#"<Relationship Id="rId{}" Type="{kind}" Target="{}"{mode}/>"#,
                index + 1,
                Escaped(&relation.target)
            )
            .unwrap();
        }
        out + "</Relationships>"
    }
}

/// The file, part by part.
pub(crate) struct Writer<'a> {
    resources: &'a dyn Resources,
    colors: Colors,
    font: PageFont,
    /// None is that of the one who opens the file.
    language: Option<String>,
    pub parts: BTreeMap<String, Vec<u8>>,
    /// The kinds of the parts that are not pictures.
    types: Vec<(String, &'static str)>,
    /// Where each picture is in the file, if it can be there.
    pictures: HashMap<String, Option<String>>,
    charts: usize,
    /// How many squares high a slide is.
    height: f32,
    /// What a text says nothing about.
    text: Base,
    /// The slides that have comments.
    with_comments: HashSet<usize>,
    losses: Vec<Loss>,
}

/// One slide or layout while it is written.
#[derive(Default)]
pub struct Page {
    pub relations: Relations,
    last_id: u32,
}

impl Page {
    pub fn id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id + 1
    }
}

/// The place that a text takes of those that its layout has.
#[derive(Clone, Copy)]
pub(crate) struct Holder {
    kind: &'static str,
    index: Option<u8>,
    name: &'static str,
}

const TITLE: Holder = Holder {
    kind: "title",
    index: None,
    name: "Title",
};
const COVER_TITLE: Holder = Holder {
    kind: "ctrTitle",
    index: None,
    name: "Title",
};
const COVER_SUBTITLE: Holder = Holder {
    kind: "subTitle",
    index: Some(1),
    name: "Subtitle",
};
const SUBTITLE: Holder = Holder {
    kind: "body",
    index: Some(13),
    name: "Subtitle",
};
const CONTENT: Holder = Holder {
    kind: "",
    index: Some(1),
    name: "Content",
};
const FOOTER: Holder = Holder {
    kind: "ftr",
    index: Some(11),
    name: "Footer",
};
const NUMBER: Holder = Holder {
    kind: "sldNum",
    index: Some(12),
    name: "Slide Number",
};

/// The layouts, in the order of the file.
const COVER: usize = 1;
const WITH_CONTENT: usize = 2;
const TITLE_ONLY: usize = 3;
const SECTION: usize = 4;
const BLANK: usize = 5;

/// How a text of a layout looks, by the kind of its place.
type Bases = HashMap<(usize, &'static str), Base>;

/// The comments are those of the text of this deck.
pub fn export(
    deck: &Deck,
    resources: &dyn Resources,
    comments: &[CommentThread],
) -> Result<Export, Error> {
    let (_, all) = slide_parts(deck, resources).map_err(Error::Layout)?;
    let sample = template::sample(deck);
    let (_, samples) = slide_parts(&sample, resources).map_err(Error::Layout)?;
    let look = deck.look();
    let font = look
        .and_then(|look| look.get("font"))
        .and_then(PageFont::from_name)
        .unwrap_or_default();
    let texts: Vec<_> = samples
        .iter()
        .map(|slide| template::texts(&slide.parts))
        .collect();
    let text = Base::of(texts[1][2].1);
    let fields = resources.fields();
    let language = fields
        .and_then(|fields| fields.language())
        .map(str::to_owned);
    let colors = Colors {
        accent: folio_print::accent(look),
        ink: folio_print::ink(look),
        in_theme: true,
    };
    let mut writer = Writer::new(resources, colors, font, language, text);
    let size = {
        let square = folio_print::square(look);
        let height = match look.and_then(|look| look.get("paper")) {
            Some("4:3") => 540.,
            Some("A4") => 595.276,
            Some("Letter") => 612.,
            _ => 540.,
        };
        writer.height = height / square;
        (square * 16., height)
    };
    let bases = writer.master(&samples, size);
    let notes = writer.notes(deck);
    let has_comments = writer.comments(deck, comments);
    let mut presentation = Relations::default();
    presentation.add("slideMaster", "slideMasters/slideMaster1.xml", false);
    let mut list = String::new();
    for (index, (slide, parts)) in deck.slides().zip(&all).enumerate() {
        let number = index + 1;
        writer.slide(
            slide,
            number,
            parts,
            &samples,
            &bases,
            notes.get(&index),
            look,
        );
        let id = presentation.add("slide", &format!("slides/slide{number}.xml"), false);
        write!(list, r#"<p:sldId id="{}" r:id="{id}"/>"#, 255 + number).unwrap();
    }
    let mut notes_list = String::new();
    if !notes.is_empty() {
        let id = presentation.add("notesMaster", "notesMasters/notesMaster1.xml", false);
        write!(
            notes_list,
            r#"<p:notesMasterIdLst><p:notesMasterId r:id="{id}"/></p:notesMasterIdLst>"#
        )
        .unwrap();
        writer.notes_master();
    }
    for (kind, name) in [
        ("presProps", "presProps.xml"),
        ("viewProps", "viewProps.xml"),
        ("theme", "theme/theme1.xml"),
        ("tableStyles", "tableStyles.xml"),
    ] {
        presentation.add(kind, name, false);
    }
    if has_comments {
        presentation.add("commentAuthors", "commentAuthors.xml", false);
    }
    let paper = match look.and_then(|look| look.get("paper")) {
        Some("4:3") => r#" type="screen4x3""#,
        Some("A4") => r#" type="A4""#,
        Some("Letter") => r#" type="letter""#,
        _ => "",
    };
    let slides = match list.is_empty() {
        true => list,
        false => format!("<p:sldIdLst>{list}</p:sldIdLst>"),
    };
    let guides = look.and_then(|look| Guides::read(look.get("guides")?));
    let guides = guides.map_or(String::new(), |guides| guide_list(&guides, size.0 / 16.));
    writer.part(
        "ppt/presentation.xml",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        format!(
            r#"{XML}<p:presentation xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}" saveSubsetFonts="1" autoCompressPictures="0"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>{notes_list}{slides}<p:sldSz cx="{}" cy="{}"{paper}/><p:notesSz cx="6858000" cy="9144000"/><p:defaultTextStyle>{}</p:defaultTextStyle>{guides}</p:presentation>"#,
            emu(size.0),
            emu(size.1),
            template::default_text(&text, &writer.colors),
        ),
    );
    writer.relations("ppt/presentation.xml", &presentation);
    let title = fields.and_then(|fields| fields.value("title"));
    writer.others(title.unwrap_or_default());
    let losses = std::mem::take(&mut writer.losses);
    let bytes = writer.finish().map_err(Error::File)?;
    Ok(Export { bytes, losses })
}

impl<'a> Writer<'a> {
    pub fn new(
        resources: &'a dyn Resources,
        colors: Colors,
        font: PageFont,
        language: Option<String>,
        text: Base,
    ) -> Self {
        Self {
            resources,
            colors,
            font,
            language,
            parts: BTreeMap::new(),
            types: Vec::new(),
            pictures: HashMap::new(),
            charts: 0,
            height: 9.,
            text,
            with_comments: HashSet::new(),
            losses: Vec::new(),
        }
    }

    fn part(&mut self, path: &str, kind: &'static str, text: String) {
        self.types.push((path.to_owned(), kind));
        self.parts.insert(path.to_owned(), text.into_bytes());
    }

    fn relations(&mut self, path: &str, relations: &Relations) {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let path = format!("{folder}/_rels/{name}.rels");
        self.parts.insert(path, relations.write().into_bytes());
    }

    /// The open comments, on their slides. Says whether there are any.
    fn comments(&mut self, deck: &Deck, threads: &[CommentThread]) -> bool {
        let source = deck.text();
        let spans = deck.slide_spans();
        // Each author, with how many comments there are of them so far.
        let mut authors: Vec<(&str, usize)> = Vec::new();
        let mut slides: BTreeMap<usize, String> = BTreeMap::new();
        let mut left_out = 0;
        for thread in threads {
            let at = thread
                .anchor
                .resolve(&source)
                .filter(|_| !thread.resolved)
                .and_then(|at| spans.iter().position(|span| span.contains(&at.start)));
            let Some(index) = at else {
                left_out += 1;
                continue;
            };
            let out = slides.entry(index + 1).or_default();
            let place = 10 + 24 * out.matches("<p:cm ").count();
            let mut first = None;
            for comment in &thread.comments {
                let author = authors.iter().position(|(name, _)| *name == comment.author);
                let author = author.unwrap_or_else(|| {
                    authors.push((&comment.author, 0));
                    authors.len() - 1
                });
                authors[author].1 += 1;
                let number = authors[author].1;
                let answers = first.map(|(author, number)| {
                    format!(
                        r#"<p:extLst><p:ext uri="{{C676402C-5697-4E1C-873F-D02D1690AC5C}}"><p15:threadingInfo xmlns:p15="http://schemas.microsoft.com/office/powerpoint/2012/main" timeZoneBias="0"><p15:parentCm authorId="{author}" idx="{number}"/></p15:threadingInfo></p:ext></p:extLst>"#
                    )
                });
                write!(
                    out,
                    r#"<p:cm authorId="{author}" dt="{}" idx="{number}"><p:pos x="10" y="{place}"/><p:text>{}</p:text>{}</p:cm>"#,
                    Escaped(&comment.created),
                    Escaped(&comment.text),
                    answers.unwrap_or_default(),
                )
                .unwrap();
                first.get_or_insert((author, number));
            }
        }
        if left_out > 0 {
            self.losses.push(Loss::Comments(left_out));
        }
        if slides.is_empty() {
            return false;
        }
        let mut list = String::new();
        for (index, (name, count)) in authors.iter().enumerate() {
            let initials = name
                .split_whitespace()
                .filter_map(|word| word.chars().next());
            let initials: String = initials.collect();
            write!(
                list,
                r#"<p:cmAuthor id="{index}" name="{}" initials="{}" lastIdx="{count}" clrIdx="{index}"/>"#,
                Escaped(name),
                Escaped(&initials),
            )
            .unwrap();
        }
        self.part(
            "ppt/commentAuthors.xml",
            "application/vnd.openxmlformats-officedocument.presentationml.commentAuthors+xml",
            format!(r#"{XML}<p:cmAuthorLst xmlns:p="{SLIDES}">{list}</p:cmAuthorLst>"#),
        );
        for (number, list) in slides {
            self.part(
                &format!("ppt/comments/comment{number}.xml"),
                "application/vnd.openxmlformats-officedocument.presentationml.comments+xml",
                format!(r#"{XML}<p:cmLst xmlns:p="{SLIDES}">{list}</p:cmLst>"#),
            );
            self.with_comments.insert(number);
        }
        true
    }

    /// The parts that say nothing about the slides.
    fn others(&mut self, title: &str) {
        let name = if title.is_empty() { "Folio" } else { title };
        let theme = template::theme(&self.colors, self.font, name);
        self.part("ppt/theme/theme1.xml", THEME, theme);
        let empty = |what: &str| {
            format!(r#"{XML}<p:{what} xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}"/>"#)
        };
        self.part(
            "ppt/presProps.xml",
            "application/vnd.openxmlformats-officedocument.presentationml.presProps+xml",
            empty("presentationPr"),
        );
        self.part(
            "ppt/viewProps.xml",
            "application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml",
            empty("viewPr"),
        );
        self.part(
            "ppt/tableStyles.xml",
            "application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml",
            format!(
                r#"{XML}<a:tblStyleLst xmlns:a="{DRAWING}" def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"/>"#
            ),
        );
        self.part(
            "docProps/app.xml",
            "application/vnd.openxmlformats-officedocument.extended-properties+xml",
            format!(
                r#"{XML}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Folio</Application></Properties>"#
            ),
        );
        self.part(
            "docProps/core.xml",
            "application/vnd.openxmlformats-package.core-properties+xml",
            format!(
                r#"{XML}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title></cp:coreProperties>"#,
                Escaped(title)
            ),
        );
    }

    fn finish(mut self) -> Result<Vec<u8>, DocxError> {
        let mut package = Relations::default();
        package.add("officeDocument", "ppt/presentation.xml", false);
        package.add(
            "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
            "docProps/core.xml",
            false,
        );
        package.add("extended-properties", "docProps/app.xml", false);
        self.parts
            .insert("_rels/.rels".into(), package.write().into_bytes());
        let mut types = format!(
            r#"{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#
        );
        let endings = self.pictures.values().flatten();
        let endings = endings.filter_map(|path| Some(path.rsplit_once('.')?.1));
        let mut endings: Vec<_> = endings.collect();
        endings.sort();
        endings.dedup();
        for ending in endings {
            let kind = image_type(ending).unwrap_or("image/png");
            write!(
                types,
                r#"<Default Extension="{ending}" ContentType="{kind}"/>"#
            )
            .unwrap();
        }
        for (path, kind) in &self.types {
            write!(
                types,
                r#"<Override PartName="/{path}" ContentType="{kind}"/>"#
            )
            .unwrap();
        }
        types += "</Types>";
        self.parts
            .insert("[Content_Types].xml".into(), types.into_bytes());
        write_zip(self.parts)
    }

    // ---- What all slides share ----

    /// The master and its layouts, with places for new words where ours would stand.
    fn master(&mut self, samples: &[SlideParts], size: (f32, f32)) -> Bases {
        let mut bases = Bases::new();
        let mut layouts = Vec::new();
        let texts: Vec<_> = samples
            .iter()
            .map(|slide| template::texts(&slide.parts))
            .collect();
        let [cover, content, section] = &texts[..] else {
            unreachable!("the sample has three slides");
        };
        let side = content[0].0.rect.left;
        let room = Rect {
            left: side,
            top: content[2].0.rect.top,
            width: size.0 - 2. * side,
            height: size.1 - size.0 * 42. / 960. - content[2].0.rect.top,
        };
        let cover_places = [(COVER_TITLE, cover[0]), (COVER_SUBTITLE, cover[1])];
        let section_places = [(TITLE, section[0]), (SUBTITLE, section[1])];
        let title = (TITLE, content[0]);
        let subtitle = (SUBTITLE, content[1]);
        for (index, kind, name, places, has_text) in [
            (COVER, "title", "Cover", &cover_places[..], false),
            (
                WITH_CONTENT,
                "obj",
                "Title and Content",
                &[title, subtitle],
                true,
            ),
            (
                TITLE_ONLY,
                "titleOnly",
                "Title Only",
                &[title, subtitle],
                false,
            ),
            (SECTION, "secHead", "Section", &section_places, false),
            (BLANK, "blank", "Blank", &[], false),
        ] {
            let slide = match index {
                COVER => &samples[0],
                SECTION => &samples[2],
                _ => &samples[1],
            };
            let mut page = Page::default();
            page.relations
                .add("slideMaster", "../slideMasters/slideMaster1.xml", false);
            let mut things = String::new();
            for part in slide
                .parts
                .iter()
                .filter(|part| of(part) == Some(TextOf::Bar))
            {
                let id = page.id();
                things += &self.bar(part, id);
            }
            for (holder, (part, words)) in places {
                let base = Base::of(words);
                bases.insert((index, holder.kind), base);
                things += &self.place(*holder, part.rect, &base, holder.name, false, &mut page);
            }
            if has_text {
                let base = Base {
                    space_below: content[2].1.space_below,
                    ..self.text
                };
                things += &self.place(CONTENT, room, &base, "Text", true, &mut page);
            }
            let is_own = index == SECTION;
            if is_own {
                things += &self.on_all(slide, &mut page);
            }
            if !matches!(index, COVER | SECTION) {
                for part in &slide.parts {
                    let holder = match of(part) {
                        Some(TextOf::Footer) => FOOTER,
                        Some(TextOf::Number) => NUMBER,
                        _ => continue,
                    };
                    let SlidePartKind::Text(text) = &part.kind else {
                        continue;
                    };
                    let Some(words) = text.paragraphs.first() else {
                        continue;
                    };
                    let base = Base::of(words);
                    bases.insert((index, holder.kind), base);
                    let said: String = words.runs.iter().map(|run| run.text.as_str()).collect();
                    things += &self.place(holder, part.rect, &base, &said, false, &mut page);
                }
            }
            let background = slide.background.map(|fill| self.background(fill));
            layouts.push(template::layout(
                kind,
                name,
                is_own,
                &background.unwrap_or_default(),
                &things,
            ));
            let path = format!("ppt/slideLayouts/slideLayout{index}.xml");
            self.relations(&path, &page.relations);
        }
        let count = layouts.len();
        for (index, layout) in layouts.into_iter().enumerate() {
            let path = format!("ppt/slideLayouts/slideLayout{}.xml", index + 1);
            self.part(&path, LAYOUT, layout);
        }
        let mut page = Page::default();
        for index in 1..=count {
            let path = format!("../slideLayouts/slideLayout{index}.xml");
            page.relations.add("slideLayout", &path, false);
        }
        page.relations.add("theme", "../theme/theme1.xml", false);
        let (title, body) = (Base::of(content[0].1), self.text);
        let mut things = self.place(TITLE, content[0].0.rect, &title, "Title", false, &mut page);
        let list = Holder {
            kind: "body",
            ..CONTENT
        };
        things += &self.place(list, room, &body, "Text", true, &mut page);
        for part in &samples[1].parts {
            let holder = match of(part) {
                Some(TextOf::Footer) => FOOTER,
                Some(TextOf::Number) => NUMBER,
                _ => continue,
            };
            let SlidePartKind::Text(text) = &part.kind else {
                continue;
            };
            let Some(words) = text.paragraphs.first() else {
                continue;
            };
            let base = Base::of(words);
            // Its own numbers are other ones.
            let holder = Holder {
                index: Some(if holder.kind == "ftr" { 3 } else { 4 }),
                ..holder
            };
            let said: String = words.runs.iter().map(|run| run.text.as_str()).collect();
            things += &self.place(holder, part.rect, &base, &said, false, &mut page);
        }
        things += &self.on_all(&samples[1], &mut page);
        let master = Master {
            things,
            title,
            text: body,
            colors: &self.colors,
            layouts: count,
        };
        let master = master.write();
        self.part("ppt/slideMasters/slideMaster1.xml", MASTER, master);
        self.relations("ppt/slideMasters/slideMaster1.xml", &page.relations);
        bases
    }

    /// The stamp and the logo.
    fn on_all(&mut self, slide: &SlideParts, page: &mut Page) -> String {
        let mut things = String::new();
        for part in slide.parts.iter().filter(|part| part.id.is_none()) {
            let id = page.id();
            match &part.kind {
                SlidePartKind::Text(text) if text.of == TextOf::Stamp => {
                    things += &self.text_box(part, text, STAMP, None, None, id, page);
                }
                SlidePartKind::Picture(picture) => {
                    let logo = self.picture(part, picture, LOGO, "", None, id, page);
                    things += &logo.unwrap_or_default();
                }
                _ => {}
            }
        }
        things
    }

    /// A place of a layout for words that somebody writes later.
    fn place(
        &mut self,
        holder: Holder,
        rect: Rect,
        base: &Base,
        words: &str,
        is_list: bool,
        page: &mut Page,
    ) -> String {
        let id = page.id();
        let list = template::list_style(base, &self.colors, is_list);
        let words = match holder.kind {
            "sldNum" => {
                let look = self.run_look(
                    None,
                    base.size,
                    base.is_bold,
                    base.ink.unwrap_or(self.colors.ink),
                    base,
                );
                number_field(&look, "‹#›")
            }
            _ => format!(
                r#"<a:r><a:rPr{}/><a:t>{}</a:t></a:r>"#,
                self.language_of(None),
                Escaped(words)
            ),
        };
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{} {}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{}</p:nvPr></p:nvSpPr><p:spPr>{}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr vert="horz" wrap="square" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="t"><a:normAutofit/></a:bodyPr>{list}<a:p>{words}</a:p></p:txBody></p:sp>"#,
            holder.name,
            id - 1,
            holder.write(),
            transform("a", rect, 0., (false, false)),
        )
    }

    fn background(&self, fill: Fill) -> String {
        format!(
            "<p:bg><p:bgPr>{}<a:effectLst/></p:bgPr></p:bg>",
            self.fill(Some(fill))
        )
    }

    // ---- Notes ----

    /// What the one who presents says, laid out as texts, by the slides that have some.
    fn notes(&self, deck: &Deck) -> BTreeMap<usize, Vec<Paragraph>> {
        let with_notes = deck
            .slides()
            .enumerate()
            .map(|(index, slide)| (index, slide.notes()));
        let with_notes: Vec<_> = with_notes
            .filter(|(_, notes)| !notes.trim().is_empty())
            .collect();
        let mut text = String::new();
        for (_, notes) in &with_notes {
            text += "::: slide\n[text]\n";
            for line in notes.lines() {
                writeln!(text, "  {line}").unwrap();
            }
            text += ":::\n";
        }
        let Ok((_, laid)) = slide_parts(&Deck::parse(&text), self.resources) else {
            return BTreeMap::new();
        };
        let pages = with_notes.into_iter().zip(laid);
        let pages = pages.map(|((index, _), slide)| {
            let texts = slide.parts.into_iter().filter(|part| part.id.is_some());
            let texts = texts.filter_map(|part| match part.kind {
                SlidePartKind::Text(text) => Some(text.paragraphs),
                _ => None,
            });
            (index, texts.flatten().collect())
        });
        pages.collect()
    }

    fn notes_master(&mut self) {
        self.part(
            "ppt/notesMasters/notesMaster1.xml",
            "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml",
            template::notes_master(),
        );
        let mut relations = Relations::default();
        relations.add("theme", "../theme/theme2.xml", false);
        self.relations("ppt/notesMasters/notesMaster1.xml", &relations);
        let theme = template::theme(&self.colors, self.font, "Notes");
        self.part("ppt/theme/theme2.xml", THEME, theme);
    }

    fn notes_page(&mut self, number: usize, notes: &[Paragraph]) {
        let mut page = Page::default();
        page.relations
            .add("notesMaster", "../notesMasters/notesMaster1.xml", false);
        page.relations
            .add("slide", &format!("../slides/slide{number}.xml"), false);
        // The page of the notes has a size of its own, and the ink of its theme.
        let base = Base {
            size: 14.,
            line_spacing: notes.first().map_or(1.25, |notes| notes.line_spacing),
            ..self.text
        };
        let words = self.paragraphs(notes, &base, true, &mut page.relations);
        let path = format!("ppt/notesSlides/notesSlide{number}.xml");
        self.part(
            &path,
            "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml",
            format!(
                r#"{XML}<p:notes xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}"><p:cSld><p:spTree>{ROOM}<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide Image Placeholder 1"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes Placeholder 2"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{words}</p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#
            ),
        );
        self.relations(&path, &page.relations);
    }

    // ---- A slide ----

    fn slide(
        &mut self,
        slide: &Slide,
        number: usize,
        parts: &SlideParts,
        samples: &[SlideParts],
        bases: &Bases,
        notes: Option<&Vec<Paragraph>>,
        look: Option<&Attributes>,
    ) {
        let root = &slide.root;
        let is_cover = root.attributes.has("cover");
        let is_section = root.attributes.has("section") && !is_cover;
        let titles = || root.things.iter().filter(|thing| thing.kind == Kind::Title);
        let layout = match () {
            () if is_cover => COVER,
            () if is_section => SECTION,
            () if titles().next().is_some() => TITLE_ONLY,
            () => BLANK,
        };
        let mut page = Page::default();
        page.relations.add(
            "slideLayout",
            &format!("../slideLayouts/slideLayout{layout}.xml"),
            false,
        );
        if self.with_comments.contains(&number) {
            let path = format!("../comments/comment{number}.xml");
            page.relations.add("comments", &path, false);
        }
        // The layout says what stands on its ground. On another one the stamp can be white.
        let sample = match layout {
            COVER => &samples[0],
            SECTION => &samples[2],
            _ => &samples[1],
        };
        let stamp = |parts: &SlideParts| {
            let mut texts = parts.parts.iter().filter_map(|part| match &part.kind {
                SlidePartKind::Text(text) if text.of == TextOf::Stamp => text.paragraphs.first(),
                _ => None,
            });
            texts.next().map(|words| words.ink)
        };
        let is_own = stamp(parts) != stamp(sample);
        let mut things = String::new();
        if is_own {
            things += &self.on_all(parts, &mut page);
        }

        let ids: Vec<_> = parts.parts.iter().map(|_| page.id()).collect();
        let main = |id: Id| {
            let mut own = parts.parts.iter().zip(&ids);
            own.find(|(part, _)| part.id == Some(id) && of(part) != Some(TextOf::Strip))
                .map(|(_, id)| *id)
        };
        let mut taken = HashSet::new();
        let mut written: Vec<(Option<String>, Rect, String)> = Vec::new();
        let mut movers: Vec<(Id, Target)> = Vec::new();
        // One of a group that moves alone is not in a group there.
        let can_group = |group: &str| {
            let all = root.all().into_iter();
            let mut all = all.filter(|thing| thing.group() == Some(group));
            let first = all.next().map(Thing::motions);
            all.all(|thing| Some(thing.motions()) == first)
        };
        for (part, id) in parts.parts.iter().zip(&ids) {
            let thing = part.id.and_then(|id| root.find(id));
            let group = thing
                .and_then(Thing::group)
                .filter(|group| can_group(group));
            let group = group.map(str::to_owned);
            let mut say = |xml: String| written.push((group.clone(), part.rect, xml));
            let mover = thing.and_then(|thing| mover(slide, thing));
            let mut moves = |id: u32, is_form: bool, is_framed: bool, is_first: bool| {
                let Some(mover) = mover else { return };
                let target = Target {
                    id,
                    is_form,
                    is_framed,
                };
                let own = movers.iter().position(|(own, _)| *own == mover);
                let at = own.filter(|_| is_first && part.id == Some(mover));
                movers.insert(at.unwrap_or(movers.len()), (mover, target));
            };
            match &part.kind {
                SlidePartKind::Text(text) => {
                    let mut holder = None;
                    let mut name = None;
                    match text.of {
                        TextOf::Bar => {
                            say(self.bar(part, *id));
                            continue;
                        }
                        TextOf::Stamp => continue,
                        TextOf::Footer => holder = Some(FOOTER),
                        TextOf::Number => holder = Some(NUMBER),
                        TextOf::Footnotes => name = Some(FOOTNOTES),
                        TextOf::Strip | TextOf::Figure => {}
                        TextOf::Thing => {
                            if let Some(thing) = thing {
                                holder = holder_of(thing, layout);
                                if let Kind::Window(window) = &thing.kind {
                                    self.losses.push(Loss::Window(number, window.clone()));
                                }
                            }
                        }
                    }
                    let holder = holder.filter(|holder| {
                        bases.contains_key(&(layout, holder.kind)) && taken.insert(holder.kind)
                    });
                    let holder = holder.map(|holder| (holder, bases[&(layout, holder.kind)]));
                    let own = thing.and_then(|thing| thing.attributes.get("name"));
                    let kind = match (thing.map(|thing| &thing.kind), text.of) {
                        (_, TextOf::Strip) => "Heading",
                        (Some(Kind::Number), _) => "Number",
                        (Some(Kind::Source), _) => "Source",
                        (Some(Kind::Note), _) => "Note",
                        (Some(Kind::Circle), _) => "Circle",
                        (Some(Kind::Frame), _) => "Frame",
                        (Some(Kind::Window(_)), _) => "Window",
                        (Some(Kind::Row | Kind::Column), _) => "Ground",
                        (Some(thing), _) if *thing == Kind::Text && text.paragraphs.is_empty() => {
                            "Shape"
                        }
                        _ => "Text",
                    };
                    let kind = holder.map_or(kind, |(holder, _)| holder.name);
                    let name = name.or(own).map(str::to_owned);
                    let name = name.unwrap_or_else(|| format!("{kind} {}", id - 1));
                    let is_strip = text.of == TextOf::Strip;
                    let form = thing.filter(|_| !is_strip);
                    let is_framed = text.fill.is_some() || text.border.is_some();
                    moves(*id, true, is_framed, !is_strip);
                    say(self.text_box(part, text, &name, form, holder, *id, &mut page));
                }
                SlidePartKind::Table(table) => {
                    moves(*id, false, false, false);
                    if table.fill.is_some() || table.border.is_some() {
                        let ground = page.id();
                        moves(ground, true, true, false);
                        let ground = self.ground(part, table.fill, table.border, ground, "Ground");
                        say(ground);
                    }
                    let own = thing.and_then(|thing| thing.attributes.get("name"));
                    let own = own.map(str::to_owned);
                    let xml = self.table(table, own, *id, &mut page);
                    say(xml);
                }
                SlidePartKind::Chart(chart) => {
                    moves(*id, false, false, false);
                    if chart.fill.is_some() || chart.border.is_some() {
                        let ground = page.id();
                        moves(ground, true, true, false);
                        let ground = self.ground(part, chart.fill, chart.border, ground, "Ground");
                        say(ground);
                    }
                    let own = thing.and_then(|thing| thing.attributes.get("name"));
                    let name = own.map_or_else(|| format!("Chart {}", id - 1), str::to_owned);
                    let shows = thing.and_then(Thing::window).map(|window| window.from);
                    let title = chart.chart.title.clone().or(shows).unwrap_or_default();
                    if let Ok(xml) = self.chart(chart, &name, &title, *id, &mut page) {
                        say(xml);
                    }
                }
                SlidePartKind::Picture(picture) => {
                    let Some(thing) = thing else { continue };
                    let (alt, own) = (
                        picture_alt(thing).unwrap_or_default(),
                        thing.attributes.get("name"),
                    );
                    let name = own.map_or_else(|| format!("Picture {}", id - 1), str::to_owned);
                    match self.picture(part, picture, &name, &alt, Some(thing), *id, &mut page) {
                        Some(xml) => {
                            moves(*id, false, false, false);
                            say(xml);
                        }
                        None => self
                            .losses
                            .push(Loss::Picture(number, picture.path.clone())),
                    }
                }
                SlidePartKind::Line(line) => {
                    let ends = thing.and_then(Thing::line_ends).map(|ends| {
                        ends.map(|end| {
                            let End::On(name, dot) = end else { return None };
                            let all = root.all().into_iter();
                            let named =
                                |thing: &&Thing| thing.attributes.get("name") == Some(&name);
                            let target = all.into_iter().find(named)?;
                            let shape = target.shape().unwrap_or(Shape::Rectangle);
                            Some((main(target.id)?, shapes::site(shape, dot)?))
                        })
                    });
                    moves(*id, false, false, false);
                    say(self.line(line, *id, ends.unwrap_or_default()));
                }
            }
        }
        for thing in root.all() {
            if let Kind::Picture(_) = thing.kind {
                let is_there = parts.parts.iter().any(|part| part.id == Some(thing.id));
                let path = folio_print::picture_path(thing);
                if let Some(path) = path.filter(|_| !is_there) {
                    self.losses.push(Loss::Picture(number, path));
                }
            }
        }
        let groups = grouped(written, &mut page);
        things += &groups.xml;
        let timing = self.timing(slide, &movers, &groups.of);
        let transition = slide.transition(look);
        let transition = motion::transition(transition.as_ref(), slide.next());

        if let Some(notes) = notes {
            self.notes_page(number, notes);
            let path = format!("../notesSlides/notesSlide{number}.xml");
            page.relations.add("notesSlide", &path, false);
        }
        let hidden = if slide.is_hidden() {
            r#" show="0""#
        } else {
            ""
        };
        let master = if is_own { r#" showMasterSp="0""# } else { "" };
        let background = parts
            .background
            .filter(|_| parts.background != sample.background);
        let background = background.map(|fill| self.background(fill));
        let path = format!("ppt/slides/slide{number}.xml");
        self.part(
            &path,
            "application/vnd.openxmlformats-officedocument.presentationml.slide+xml",
            format!(
                r#"{XML}<p:sld xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}"{master}{hidden}><p:cSld>{}<p:spTree>{ROOM}{things}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>{transition}{timing}</p:sld>"#,
                background.unwrap_or_default()
            ),
        );
        self.relations(&path, &page.relations);
    }

    /// What happens on the slide, with the numbers that its things have there.
    fn timing(&self, slide: &Slide, movers: &[(Id, Target)], groups: &[(u32, u32)]) -> String {
        let timeline = slide.timeline();
        let step = |play| -> Option<Step> {
            let play: &Play = play;
            let (id, paragraph, look) = (play.id, play.paragraph, &play.look);
            let mut targets: Vec<Target> = Vec::new();
            for (_, target) in movers.iter().filter(|own| own.0 == id) {
                let group = groups.iter().find(|(own, _)| *own == target.id);
                let target = match group {
                    Some((_, group)) => Target {
                        id: *group,
                        is_form: false,
                        is_framed: false,
                    },
                    None => target.clone(),
                };
                if !targets.iter().any(|own| own.id == target.id) {
                    targets.push(target);
                }
            }
            let is_group = targets.first().is_none_or(|target| !target.is_form);
            let thing = slide.thing(id)?;
            let lines = paragraph.filter(|_| !is_group).map(|at| {
                let lines = thing.paragraphs().get(at).cloned().unwrap_or_default();
                let has_words = |line: &usize| !thing.lines[*line].trim().is_empty();
                lines.filter(has_words).collect()
            });
            if paragraph.is_some_and(|at| at > 0) {
                targets.truncate(usize::from(!is_group));
            }
            let color = look.color.as_ref().and_then(|own| TextColor::read(own));
            Some(Step {
                play,
                targets,
                lines,
                color: color.map(|color| color.with(self.colors.accent)),
            })
        };
        // The things of a group move as one.
        let mut clicks = Vec::new();
        for plays in &timeline {
            let mut steps: Vec<Step> = Vec::new();
            for step in plays.iter().filter_map(step) {
                let is_known = step.targets.len() == 1
                    && steps.iter().any(|own| {
                        let is_group = groups.iter().any(|(_, group)| *group == step.targets[0].id);
                        let (one, other) = (own.play, step.play);
                        is_group
                            && own.targets.iter().any(|own| own.id == step.targets[0].id)
                            && (one.act, &one.look, one.start)
                                == (other.act, &other.look, other.start)
                    });
                if !is_known && !step.targets.is_empty() {
                    steps.push(step);
                }
            }
            clicks.push(steps);
        }
        motion::timing(&clicks, self.height)
    }

    fn bar(&self, part: &SlidePart, id: u32) -> String {
        self.ground(
            part,
            Some(Fill::plain(self.colors.accent, 1.)),
            None,
            id,
            BAR,
        )
    }

    /// A box without words.
    fn ground(
        &self,
        part: &SlidePart,
        fill: Option<Fill>,
        border: Option<LineLook>,
        id: u32,
        name: &str,
    ) -> String {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{}{}</p:spPr></p:sp>"#,
            transform("a", part.rect, part.turn, (false, false)),
            self.fill(fill),
            self.outline("a:ln", border, (false, false)) + shadow(part),
        )
    }

    fn fill(&self, fill: Option<Fill>) -> String {
        match fill {
            Some(Fill {
                color,
                opacity,
                fade: Some((other, way)),
            }) => shapes::gradient(
                &self.colors.write(color, opacity),
                &self.colors.write(other, opacity),
                way,
            ),
            Some(fill) => self.colors.fill(fill.color, fill.opacity),
            None => "<a:noFill/>".into(),
        }
    }

    fn outline(&self, tag: &str, look: Option<LineLook>, heads: (bool, bool)) -> String {
        let Some(look) = look else {
            return format!("<{tag}><a:noFill/></{tag}>");
        };
        let double = if look.pattern == Pattern::Double {
            "dbl"
        } else {
            "sng"
        };
        let dash = match look.pattern {
            Pattern::Dotted => "sysDot",
            Pattern::Dashed => "dash",
            Pattern::Solid | Pattern::Double => "solid",
        };
        let head = |name: &str, is_there: bool| match is_there {
            true => format!(r#"<a:{name} type="triangle" w="lg" len="lg"/>"#),
            false => String::new(),
        };
        format!(
            r#"<{tag} w="{}" cap="flat" cmpd="{double}" algn="ctr">{}<a:prstDash val="{dash}"/>{}{}</{tag}>"#,
            emu(look.width),
            self.colors.fill(look.color, 1.),
            head("headEnd", heads.0),
            head("tailEnd", heads.1),
        )
    }

    pub fn line(&self, line: &LinePart, id: u32, ends: [Option<(u32, u8)>; 2]) -> String {
        let rect = Rect {
            left: line.from.0.min(line.to.0),
            top: line.from.1.min(line.to.1),
            width: (line.to.0 - line.from.0).abs(),
            height: (line.to.1 - line.from.1).abs(),
        };
        let flips = (line.to.0 < line.from.0, line.to.1 < line.from.1);
        let end = |name: &str, end: Option<(u32, u8)>| match end {
            Some((id, site)) => format!(r#"<a:{name} id="{id}" idx="{site}"/>"#),
            None => String::new(),
        };
        format!(
            r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="{id}" name="Line {}"/><p:cNvCxnSpPr>{}{}</p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr>{}<a:prstGeom prst="line"><a:avLst/></a:prstGeom>{}</p:spPr></p:cxnSp>"#,
            id - 1,
            end("stCxn", ends[0]),
            end("endCxn", ends[1]),
            transform("a", rect, 0., flips),
            self.outline("a:ln", Some(line.look), line.heads),
        )
    }

    /// The picture in the file, with the number under which this page names it.
    fn image(&mut self, path: &str, page: &mut Page) -> Option<String> {
        if !self.pictures.contains_key(path) {
            let ending = path
                .rsplit_once('.')
                .map(|(_, ending)| ending.to_ascii_lowercase());
            let ending = ending.unwrap_or_default();
            let bytes = self.resources.asset(path).ok();
            let found = bytes.and_then(|bytes| match ending.as_str() {
                "webp" => Some((webp_to_png(&bytes).ok()?, "png")),
                _ => Some((bytes, image_type(&ending).map(|_| ending.as_str())?)),
            });
            let place = found.map(|(bytes, ending)| {
                let number = self.pictures.values().flatten().count() + 1;
                let name = format!("media/image{number}.{ending}");
                self.parts.insert(format!("ppt/{name}"), bytes);
                name
            });
            self.pictures.insert(path.to_owned(), place);
        }
        let place = self.pictures[path].as_ref()?;
        Some(page.relations.add("image", &format!("../{place}"), false))
    }

    pub fn picture(
        &mut self,
        part: &SlidePart,
        picture: &PicturePart,
        name: &str,
        alt: &str,
        thing: Option<&Thing>,
        id: u32,
        page: &mut Page,
    ) -> Option<String> {
        let relation = self.image(&picture.path, page)?;
        // Something around it can be larger than the picture.
        let is_larger = (part.rect.width - picture.image.width).abs() > 0.5
            || (part.rect.height - picture.image.height).abs() > 0.5;
        let mut out = String::new();
        let mut border = picture.border;
        let has_ground = is_larger && (picture.fill.is_some() || border.is_some());
        if has_ground {
            let id = page.id();
            out = self.ground(part, picture.fill, border.take(), id, "Ground");
        }
        let crop = picture.crop;
        let cut = |side: u16| u32::from(side) * 100_000 / u32::from(Crop::WHOLE);
        let source = match crop.is_none() {
            true => String::new(),
            false => format!(
                r#"<a:srcRect l="{}" t="{}" r="{}" b="{}"/>"#,
                cut(crop.left),
                cut(crop.top),
                cut(crop.right),
                cut(crop.bottom)
            ),
        };
        let faded = match picture.opacity < 1. {
            true => format!(
                r#"<a:alphaModFix amt="{:.0}"/>"#,
                picture.opacity * 100_000.
            ),
            false => String::new(),
        };
        let shape = thing.and_then(|thing| {
            let shape = Shape::from_name(thing.attributes.get("shape")?)?;
            Some((shape, thing.attributes.corner()))
        });
        write!(
            out,
            r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="{}" descr="{}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{relation}">{faded}</a:blip>{source}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}{}{}</p:spPr></p:pic>"#,
            Escaped(name),
            Escaped(alt),
            transform("a", picture.image, part.turn, part.flips),
            geometry(shape, picture.image),
            match picture.fill.filter(|_| !has_ground) {
                Some(fill) => self.fill(Some(fill)),
                None => String::new(),
            } + &match border {
                Some(border) => self.outline("a:ln", Some(border), (false, false)),
                None => String::new(),
            } + if has_ground { "" } else { shadow(part) },
        )
        .unwrap();
        Some(out)
    }

    // ---- Words ----

    pub fn text_box(
        &mut self,
        part: &SlidePart,
        text: &TextPart,
        name: &str,
        thing: Option<&Thing>,
        holder: Option<(Holder, Base)>,
        id: u32,
        page: &mut Page,
    ) -> String {
        let mut rect = part.rect;
        let shape = thing.and_then(|thing| match thing.kind {
            Kind::Circle => Some((Shape::Oval, None)),
            _ => Some((thing.shape()?, thing.attributes.corner())),
        });
        let room = match shape {
            Some((shape, corner)) => {
                let mut room = shapes::text_room(shape, rect.width, rect.height, corner);
                if part.flips.1 {
                    room.top = rect.height - room.top - room.height;
                }
                room
            }
            None => Rect {
                left: 0.,
                top: 0.,
                ..rect
            },
        };
        let inner = text.inner;
        // The room of its words is measured from the one that the form gives them.
        let free = [
            inner.left - rect.left - room.left,
            inner.top - rect.top - room.top,
            room.left + room.width - (inner.left - rect.left + inner.width),
            room.top + room.height - (inner.top - rect.top + inner.height),
        ];
        let is_framed = text.fill.is_some() || text.border.is_some() || shape.is_some();
        // The program puts words lower than Folio does.
        let first = text.paragraphs.first();
        let drop = first.map_or(0., |first| first.size * crate::DROP);
        let inset = if is_framed || holder.is_some() {
            drop
        } else {
            rect.top -= drop;
            0.
        };
        let has_words = first.is_some();
        let insets = match has_words {
            true => format!(
                r#" lIns="{}" tIns="{}" rIns="{}" bIns="{}""#,
                emu(free[0]),
                emu(free[1] - inset),
                emu(free[2]),
                emu(free[3] + inset)
            ),
            false => String::new(),
        };
        let geometry = geometry(shape, rect);
        if let Some((Shape::Callout, _)) = shape {
            rect.height *= shapes::CALLOUT;
        }
        let anchor = match text.vertical {
            Vertical::Top => "t",
            Vertical::Middle => "ctr",
            Vertical::Bottom => "b",
        };
        let fit = match (is_framed, text.vertical) {
            _ if holder.is_some() => "<a:normAutofit/>",
            (false, Vertical::Top) => "<a:spAutoFit/>",
            _ => "<a:noAutofit/>",
        };
        let base = holder.map_or(self.text, |(_, base)| base);
        let words = match (&holder, text.paragraphs.first()) {
            (Some((holder, _)), Some(words)) if holder.kind == "sldNum" => {
                let said: String = words.runs.iter().map(|run| run.text.as_str()).collect();
                let look = self.run_look(None, words.size, words.bold, words.ink, &base);
                format!("<a:p>{}</a:p>", number_field(&look, &said))
            }
            (_, Some(_)) => self.paragraphs(&text.paragraphs, &base, false, &mut page.relations),
            (_, None) => format!(
                r#"<a:p><a:pPr algn="ctr"/><a:endParaRPr{}/></a:p>"#,
                self.language_of(None)
            ),
        };
        // A form of a colour would else have the outline of nothing.
        let look = match is_framed {
            true => format!(
                "{}{}{}",
                self.fill(text.fill),
                self.outline("a:ln", text.border, (false, false)),
                shadow(part)
            ),
            false if holder.is_some() => String::new(),
            false => "<a:noFill/>".into(),
        };
        // There a form that is mirrored down has its words upside down.
        let upright = if part.flips.1 {
            r#" rot="10800000""#
        } else {
            ""
        };
        let (locks, is_box) = match holder {
            Some(_) => (r#"<a:spLocks noGrp="1"/>"#, ""),
            None if is_framed => ("", ""),
            None => ("", r#" txBox="1""#),
        };
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{}"/><p:cNvSpPr{is_box}>{locks}</p:cNvSpPr><p:nvPr>{}</p:nvPr></p:nvSpPr><p:spPr>{}{geometry}{look}</p:spPr><p:txBody><a:bodyPr{upright} vert="horz" wrap="square"{insets} rtlCol="0" anchor="{anchor}">{fit}</a:bodyPr><a:lstStyle/>{words}</p:txBody></p:sp>"#,
            Escaped(name),
            holder.map(|(holder, _)| holder.write()).unwrap_or_default(),
            transform("a", rect, part.turn, part.flips),
        )
    }

    fn paragraphs(
        &self,
        paragraphs: &[Paragraph],
        base: &Base,
        is_note: bool,
        relations: &mut Relations,
    ) -> String {
        let mut lists = Lists::default();
        let paragraphs = paragraphs.iter();
        paragraphs
            .map(|paragraph| self.paragraph(paragraph, base, is_note, &mut lists, relations))
            .collect()
    }

    fn paragraph(
        &self,
        paragraph: &Paragraph,
        base: &Base,
        is_note: bool,
        lists: &mut Lists,
        relations: &mut Relations,
    ) -> String {
        let Lists {
            lefts,
            counts,
            items,
        } = lists;
        // Each one that stands further to the right than the last is one step deeper.
        while lefts
            .last()
            .is_some_and(|last| *last > paragraph.left + 0.5)
        {
            lefts.pop();
        }
        if lefts.last().is_none_or(|last| *last < paragraph.left - 0.5) {
            lefts.push(paragraph.left);
        }
        let level = (lefts.len() - 1).min(8);
        let mut attributes = String::new();
        let mut inside = String::new();
        if paragraph.align != base.align {
            write!(
                attributes,
                r#" algn="{}""#,
                template::align(paragraph.align)
            )
            .unwrap();
        }
        if !is_note && (paragraph.line_spacing - base.line_spacing).abs() > 0.001 {
            inside += &template::line_spacing(paragraph.line_spacing);
        }
        if !is_note && (paragraph.space_below - base.space_below).abs() > 0.01 {
            write!(
                inside,
                r#"<a:spcAft><a:spcPts val="{}"/></a:spcAft>"#,
                hundredths(paragraph.space_below)
            )
            .unwrap();
        }
        let sign = paragraph.prefix.trim();
        let mut before = "";
        counts.truncate(level + 1);
        counts.resize(level + 1, None);
        if sign.is_empty() {
            counts[level] = None;
            // What belongs to an item starts below its first letter.
            items.retain(|(own, _)| *own < paragraph.left - 0.5);
            let left = items
                .last()
                .map_or(emu(paragraph.left), |(_, letter)| *letter);
            if paragraph.left > 0.1 {
                write!(attributes, r#" marL="{left}" indent="0""#).unwrap();
            }
        } else {
            let hanging = emu(paragraph.hanging);
            let left = emu(paragraph.left) + hanging;
            items.retain(|(own, _)| *own < paragraph.left - 0.5);
            items.push((paragraph.left, left));
            write!(attributes, r#" marL="{left}" indent="-{hanging}""#).unwrap();
            if let Some((kind, number)) = Count::read(sign) {
                let first = match counts[level] {
                    Some(count) if count.kind == kind && count.last + 1 == number => count.first,
                    _ => number,
                };
                counts[level] = Some(Count {
                    kind,
                    first,
                    last: number,
                });
                let start = match first {
                    1 => String::new(),
                    _ => format!(r#" startAt="{first}""#),
                };
                write!(
                    inside,
                    r#"<a:buFont typeface="+mj-lt"/><a:buAutoNum type="{kind}"{start}/>"#
                )
                .unwrap();
            } else if sign.chars().count() == 1 {
                counts[level] = None;
                write!(
                    inside,
                    r#"<a:buFont typeface="Arial"/><a:buChar char="{}"/>"#,
                    Escaped(sign)
                )
                .unwrap();
            } else {
                counts[level] = None;
                write!(
                    inside,
                    r#"<a:buNone/><a:tabLst><a:tab pos="{left}" algn="l"/></a:tabLst>"#
                )
                .unwrap();
                before = sign;
            }
        }
        if level > 0 {
            write!(attributes, r#" lvl="{level}""#).unwrap();
        }
        let mut out = format!("<a:p><a:pPr{attributes}>{inside}</a:pPr>");
        if !before.is_empty() {
            let look = self.run_look(None, paragraph.size, paragraph.bold, paragraph.ink, base);
            write!(
                out,
                r#"<a:r><a:rPr{}>{}</a:rPr><a:t>{}&#9;</a:t></a:r>"#,
                look.0,
                look.1,
                Escaped(before)
            )
            .unwrap();
        }
        let mut last = (paragraph.size, paragraph.bold, paragraph.ink);
        for run in &paragraph.runs {
            let style = run.style;
            let size = if is_note { base.size } else { run.size };
            last = (size, run.is_bold, run.color);
            let (mut attributes, mut inside) =
                self.run_look(style.look.language, size, run.is_bold, run.color, base);
            if style.italic {
                attributes += r#" i="1""#;
            }
            if style.underline {
                attributes += r#" u="sng""#;
            }
            if style.strike {
                attributes += r#" strike="sngStrike""#;
            }
            match style.script {
                Script::Normal => {}
                Script::Super => attributes += r#" baseline="30000""#,
                Script::Sub => attributes += r#" baseline="-25000""#,
            }
            if style.highlight {
                inside += r#"<a:highlight><a:srgbClr val="FFEF9A"/></a:highlight>"#;
            } else if let Some(fill) = style.look.fill {
                let [red, green, blue] = fill.rgb();
                inside += &format!(
                    r#"<a:highlight><a:srgbClr val="{red:02X}{green:02X}{blue:02X}"/></a:highlight>"#
                );
            }
            let font = match style.code {
                true => Some("Courier New"),
                false => (run.font != self.font).then(|| run.font.name()),
            };
            if let Some(font) = font {
                write!(
                    inside,
                    r#"<a:latin typeface="{font}"/><a:cs typeface="{font}"/>"#
                )
                .unwrap();
            }
            if let Some(link) = run.link.as_ref().filter(|link| external_link(link)) {
                let id = relations.add("hyperlink", link, true);
                match run.color == LINK {
                    true => write!(inside, r#"<a:hlinkClick r:id="{id}"/>"#).unwrap(),
                    // It keeps the colour of its text.
                    false => write!(
                        inside,
                        r#"<a:hlinkClick r:id="{id}"><a:extLst><a:ext uri="{{A12FA001-AC4F-418D-AE19-62706E023703}}"><ahyp:hlinkClr xmlns:ahyp="http://schemas.microsoft.com/office/drawing/2018/hyperlinkcolor" val="tx"/></a:ext></a:extLst></a:hlinkClick>"#
                    )
                    .unwrap(),
                }
            }
            for (index, line) in run.text.split('\n').enumerate() {
                if index > 0 {
                    write!(out, "<a:br><a:rPr{attributes}>{inside}</a:rPr></a:br>").unwrap();
                }
                if !line.is_empty() {
                    write!(
                        out,
                        "<a:r><a:rPr{attributes}>{inside}</a:rPr><a:t>{}</a:t></a:r>",
                        Escaped(line)
                    )
                    .unwrap();
                }
            }
        }
        if paragraph.runs.is_empty() {
            let (attributes, inside) = self.run_look(None, last.0, last.1, last.2, base);
            write!(out, "<a:endParaRPr{attributes}>{inside}</a:endParaRPr>").unwrap();
        }
        out + "</a:p>"
    }

    /// The language of some words, or that of the presentation.
    fn language_of(&self, own: Option<Language>) -> String {
        match own {
            Some(own) => match own.tag() {
                Some(tag) => format!(r#" lang="{}""#, Escaped(tag)),
                None => format!(r#" lang="{UNCHECKED}" noProof="1""#),
            },
            None => match &self.language {
                Some(tag) => format!(r#" lang="{}""#, Escaped(tag)),
                None => String::new(),
            },
        }
    }

    /// What a run says beyond what its text says already.
    fn run_look(
        &self,
        language: Option<Language>,
        size: f32,
        is_bold: bool,
        ink: [u8; 3],
        base: &Base,
    ) -> (String, String) {
        let mut attributes = self.language_of(language);
        if hundredths(size) != hundredths(base.size) {
            write!(attributes, r#" sz="{}""#, hundredths(size)).unwrap();
        }
        if is_bold != base.is_bold {
            write!(attributes, r#" b="{}""#, u8::from(is_bold)).unwrap();
        }
        let inside = match Some(ink) == base.ink {
            true => String::new(),
            false => self.colors.fill(ink, 1.),
        };
        (attributes, inside)
    }

    // ---- Tables ----

    fn table(
        &mut self,
        table: &TablePart,
        name: Option<String>,
        id: u32,
        page: &mut Page,
    ) -> String {
        let name = name.unwrap_or_else(|| format!("Table {}", id - 1));
        let (rows, columns) = (table.rows.len(), table.columns.len());
        // What covers each place, and the line below it.
        let mut places: Vec<Option<&CellPart>> = vec![None; rows * columns];
        for cell in &table.cells {
            for row in cell.row..(cell.row + cell.covers.0).min(rows) {
                for column in cell.column..(cell.column + cell.covers.1).min(columns) {
                    places[row * columns + column] = Some(cell);
                }
            }
        }
        let mut grid = String::new();
        for width in &table.columns {
            write!(grid, r#"<a:gridCol w="{}"/>"#, emu(*width)).unwrap();
        }
        let mut body = String::new();
        for (row, height) in table.rows.iter().enumerate() {
            write!(body, r#"<a:tr h="{}">"#, emu(*height)).unwrap();
            for column in 0..columns {
                let Some(cell) = places[row * columns + column] else {
                    body +=
                        "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc>";
                    continue;
                };
                let is_first = (cell.row, cell.column) == (row, column);
                let mut attributes = String::new();
                for (name, count, is_later) in [
                    ("rowSpan", cell.covers.0, false),
                    ("gridSpan", cell.covers.1, false),
                    ("hMerge", 0, column > cell.column),
                    ("vMerge", 0, row > cell.row),
                ] {
                    if is_first && count > 1 {
                        write!(attributes, r#" {name}="{count}""#).unwrap();
                    } else if is_later {
                        write!(attributes, r#" {name}="1""#).unwrap();
                    }
                }
                let words = match is_first {
                    true => {
                        let own = std::slice::from_ref(&cell.paragraph);
                        self.paragraphs(own, &self.text, false, &mut page.relations)
                    }
                    false => "<a:p/>".into(),
                };
                let mut lines = cell.lines;
                // PowerPoint draws the line between two cells as the lower one says it.
                if lines[0].is_none() && cell.row > 0 {
                    let above = places[(cell.row - 1) * columns + column];
                    lines[0] = above.and_then(|above| above.lines[2]);
                }
                let mut look = String::new();
                for (tag, side) in [("a:lnL", 3), ("a:lnR", 1), ("a:lnT", 0), ("a:lnB", 2)] {
                    look += &self.outline(tag, lines[side], (false, false));
                }
                look += &self.fill(cell.fill.map(|color| Fill::plain(color, 1.)));
                write!(
                    body,
                    r#"<a:tc{attributes}><a:txBody><a:bodyPr/><a:lstStyle/>{words}</a:txBody><a:tcPr marL="{x}" marR="{x}" marT="{y}" marB="{y}" anchor="ctr">{look}</a:tcPr></a:tc>"#,
                    x = emu(table.pad.0),
                    y = emu(table.pad.1),
                )
                .unwrap();
            }
            body += "</a:tr>";
        }
        let rect = Rect {
            left: table.corner.0,
            top: table.corner.1,
            width: table.columns.iter().sum(),
            height: table.rows.iter().sum(),
        };
        let first = if table.headers > 0 {
            r#" firstRow="1""#
        } else {
            ""
        };
        format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{}"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>{}<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr{first}/><a:tblGrid>{grid}</a:tblGrid>{body}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
            Escaped(&name),
            transform("p", rect, 0., (false, false)),
        )
    }
}

impl Writer<'_> {
    fn chart(
        &mut self,
        part: &ChartPart,
        name: &str,
        alt: &str,
        id: u32,
        page: &mut Page,
    ) -> Result<String, DocxError> {
        self.charts += 1;
        let number = self.charts;
        let written = chart::write(part, &self.colors, self.font)?;
        let path = format!("ppt/charts/chart{number}.xml");
        let kind = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
        self.part(&path, kind, written.chart);
        let book = format!("embeddings/Microsoft_Excel_Sheet{number}.xlsx");
        let mut relations = Relations::default();
        relations.add("package", &format!("../{book}"), false);
        self.relations(&path, &relations);
        let kind = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
        self.types.push((format!("ppt/{book}"), kind));
        self.parts.insert(format!("ppt/{book}"), written.book);
        let target = format!("../charts/chart{number}.xml");
        let relation = page.relations.add("chart", &target, false);
        let uri = "http://schemas.openxmlformats.org/drawingml/2006/chart";
        Ok(format!(
            r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{}" descr="{}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>{}<a:graphic><a:graphicData uri="{uri}"><c:chart xmlns:c="{uri}" r:id="{relation}"/></a:graphicData></a:graphic></p:graphicFrame>"#,
            Escaped(name),
            Escaped(alt),
            transform("p", part.inner, 0., (false, false)),
        ))
    }
}

const THEME: &str = "application/vnd.openxmlformats-officedocument.theme+xml";
const LAYOUT: &str = "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml";
const MASTER: &str = "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml";

impl Holder {
    fn write(&self) -> String {
        let kind = match self.kind {
            "" => String::new(),
            kind => format!(r#" type="{kind}""#),
        };
        let size = match self.kind {
            "ftr" | "sldNum" => r#" sz="quarter""#,
            _ => "",
        };
        let index = self.index.map(|index| format!(r#" idx="{index}""#));
        format!("<p:ph{kind}{size}{}/>", index.unwrap_or_default())
    }
}

/// The lists of a text that are open.
#[derive(Default)]
struct Lists {
    /// How far each level stands to the right.
    lefts: Vec<f32>,
    counts: Vec<Option<Count>>,
    /// Where each item stands, and where its first letter does there.
    items: Vec<(f32, i64)>,
}

/// A list with numbers, as far as it was written.
#[derive(Clone, Copy)]
struct Count {
    kind: &'static str,
    first: u32,
    last: u32,
}

impl Count {
    /// What kind of number this is, and which one: `3.`, `(b)` or `iv.`.
    fn read(sign: &str) -> Option<(&'static str, u32)> {
        let (own, end) = match sign.strip_prefix('(') {
            Some(rest) => (rest.strip_suffix(')')?, "both"),
            None => match sign.strip_suffix('.') {
                Some(own) => (own, "."),
                None => (sign.strip_suffix(')')?, ")"),
            },
        };
        if let Ok(number) = own.parse::<u32>() {
            let kind = match end {
                "." => "arabicPeriod",
                ")" => "arabicParenR",
                _ => "arabicParenBoth",
            };
            return (1..=9999).contains(&number).then_some((kind, number));
        }
        let mut chars = own.chars();
        let letter = chars.next().filter(char::is_ascii_lowercase)?;
        if chars.next().is_some() {
            return None;
        }
        let kind = match end {
            "." => "alphaLcPeriod",
            ")" => "alphaLcParenR",
            _ => "alphaLcParenBoth",
        };
        Some((kind, u32::from(letter) - u32::from('a') + 1))
    }
}

fn number_field((attributes, inside): &(String, String), shown: &str) -> String {
    format!(
        r#"<a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum"><a:rPr{attributes}>{inside}</a:rPr><a:t>{}</a:t></a:fld>"#,
        Escaped(shown)
    )
}

fn of(part: &SlidePart) -> Option<TextOf> {
    match &part.kind {
        SlidePartKind::Text(text) => Some(text.of),
        _ => None,
    }
}

/// The place of the layout that a thing takes.
fn holder_of(thing: &Thing, layout: usize) -> Option<Holder> {
    match (&thing.kind, layout) {
        (Kind::Title, COVER) => Some(COVER_TITLE),
        (Kind::Title, _) => Some(TITLE),
        (Kind::Subtitle, COVER) => Some(COVER_SUBTITLE),
        (Kind::Subtitle, _) => Some(SUBTITLE),
        _ => None,
    }
}

/// The one that things have in Folio.
fn shadow(part: &SlidePart) -> &'static str {
    match part.has_shadow {
        true => {
            r#"<a:effectLst><a:outerShdw blurRad="88900" dist="38100" dir="5400000" algn="ctr" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="35000"/></a:srgbClr></a:outerShdw></a:effectLst>"#
        }
        false => "",
    }
}

fn transform(space: &str, rect: Rect, turn: f32, flips: (bool, bool)) -> String {
    let mut attributes = String::new();
    if turn != 0. {
        write!(
            attributes,
            r#" rot="{:.0}""#,
            turn.rem_euclid(360.) * 60_000.
        )
        .unwrap();
    }
    if flips.0 {
        attributes += r#" flipH="1""#;
    }
    if flips.1 {
        attributes += r#" flipV="1""#;
    }
    format!(
        r#"<{space}:xfrm{attributes}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{space}:xfrm>"#,
        emu(rect.left),
        emu(rect.top),
        emu(rect.width.max(0.)),
        emu(rect.height.max(0.)),
    )
}

fn geometry(shape: Option<(Shape, Option<f32>)>, rect: Rect) -> String {
    let Some((shape, corner)) = shape else {
        return r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#.into();
    };
    let preset = shapes::preset(shape, rect.width, rect.height, corner);
    let mut out = format!(r#"<a:prstGeom prst="{}"><a:avLst>"#, preset.name);
    for (name, value) in preset.adjust {
        write!(out, r#"<a:gd name="{name}" fmla="val {value:.0}"/>"#).unwrap();
    }
    out + "</a:avLst></a:prstGeom>"
}

/// What follows one another and belongs together becomes a group.
pub(crate) fn grouped(things: Vec<(Option<String>, Rect, String)>, page: &mut Page) -> Groups {
    let mut out = String::new();
    let mut of = Vec::new();
    let mut things = things.into_iter().peekable();
    while let Some((group, mut rect, mut xml)) = things.next() {
        let mut count = 1;
        let id_of = |xml: &str| {
            let id = xml.split_once(r#" id=""#)?.1;
            id.split_once('"')?.0.parse::<u32>().ok()
        };
        let mut ids: Vec<_> = id_of(&xml).into_iter().collect();
        while let Some((_, other, next)) =
            things.next_if(|(other, ..)| group.is_some() && *other == group)
        {
            let (right, bottom) = (
                (rect.left + rect.width).max(other.left + other.width),
                (rect.top + rect.height).max(other.top + other.height),
            );
            rect.left = rect.left.min(other.left);
            rect.top = rect.top.min(other.top);
            rect.width = right - rect.left;
            rect.height = bottom - rect.top;
            ids.extend(id_of(&next));
            xml += &next;
            count += 1;
        }
        if count == 1 {
            out += &xml;
            continue;
        }
        let id = page.id();
        of.extend(ids.into_iter().map(|own| (own, id)));
        let (x, y, cx, cy) = (
            emu(rect.left),
            emu(rect.top),
            emu(rect.width),
            emu(rect.height),
        );
        write!(
            out,
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="{}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{cx}" cy="{cy}"/></a:xfrm></p:grpSpPr>{xml}</p:grpSp>"#,
            Escaped(&group.unwrap_or_default()),
        )
        .unwrap();
    }
    Groups { xml: out, of }
}

/// What is written, and in which group each thing of one is.
pub(crate) struct Groups {
    pub xml: String,
    of: Vec<(u32, u32)>,
}

/// What a thing moves with: itself, or the one that holds it.
fn mover(slide: &Slide, thing: &Thing) -> Option<Id> {
    let mut mover = thing;
    while !mover.has_motion() {
        (mover, _) = slide.root.parent_of(mover.id)?;
    }
    Some(mover.id)
}

/// The lines to line things up with, which PowerPoint measures in eighths of a point.
fn guide_list(guides: &Guides, square: f32) -> String {
    let upright = guides.upright.iter().map(|at| ("", at));
    let level = guides.level.iter().map(|at| (r#" orient="horz""#, at));
    let mut list = String::new();
    for (id, (orient, at)) in upright.chain(level).enumerate() {
        let pos = (at * f64::from(square) * 8.).round();
        write!(
            list,
            r#"<p15:guide id="{}"{orient} pos="{pos}" userDrawn="1"><p15:clr><a:srgbClr val="A4A3A4"/></p15:clr></p15:guide>"#,
            id + 1
        )
        .unwrap();
    }
    format!(
        r#"<p:extLst><p:ext uri="{{EFAFB233-063F-42B5-8137-9DF3F51BA10A}}"><p15:sldGuideLst xmlns:p15="http://schemas.microsoft.com/office/powerpoint/2012/main">{list}</p15:sldGuideLst></p:ext></p:extLst>"#
    )
}
