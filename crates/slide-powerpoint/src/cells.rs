//! What lies on the cells of a sheet of Excel, whose shapes are those of PowerPoint under another
//! name.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
};

use folio_docx::{Escaped, write_zip};
use folio_format::{PageFont, Resources};
use folio_print::{
    OverLook, OverPlace, Rect,
    parts::{ParagraphAlign, SlidePart, SlidePartKind},
    picture_alt,
};
use roxmltree::Node;
use slide_format::{Kind, Thing};

pub use crate::export::{Page, Relations};
use crate::{
    DRAWING, EMU, OFFICE, SLIDES,
    export::{Writer, grouped},
    import::{ImportLossKind, PptxError, Reader},
    template::{self, Base, Colors, XML, emu},
};

const PLACES: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";

const COLORS: Colors = Colors {
    accent: OverLook::PAPER.accent,
    ink: OverLook::PAPER.ink,
    in_theme: false,
};

// ---- Out ----

/// Writes them for all the sheets of a file.
pub struct CellShapes<'a>(Writer<'a>);

impl<'a> CellShapes<'a> {
    /// The font is the one that the file has for texts that say none.
    pub fn new(resources: &'a dyn Resources, font: PageFont) -> Self {
        let language = resources.fields().and_then(|fields| fields.language());
        Self(Writer::new(
            resources,
            COLORS,
            font,
            language.map(str::to_owned),
            // Its lines are as far apart as those of a text there that says nothing.
            Base {
                size: 0.,
                is_bold: false,
                ink: None,
                align: ParagraphAlign::Left,
                line_spacing: 1.25,
                space_below: 0.,
            },
        ))
    }

    /// The shape of a thing, with the room that it takes before it is turned. There is none if
    /// it cannot be there.
    pub fn write(
        &mut self,
        thing: &Thing,
        parts: &[SlidePart],
        page: &mut Page,
    ) -> Option<(String, Rect)> {
        let mut all = Vec::new();
        for part in parts {
            let id = page.id();
            let name = |kind: &str| format!("{kind} {}", id - 1);
            let xml = match &part.kind {
                SlidePartKind::Text(text) => {
                    let kind = match text.paragraphs.is_empty() {
                        true => "Shape",
                        false => "Text",
                    };
                    self.0
                        .text_box(part, text, &name(kind), Some(thing), None, id, page)
                }
                SlidePartKind::Picture(picture) => {
                    let (name, alt) = (name("Picture"), picture_alt(thing).unwrap_or_default());
                    let thing = Some(thing);
                    self.0
                        .picture(part, picture, &name, &alt, thing, id, page)?
                }
                SlidePartKind::Line(line) => self.0.line(line, id, [None; 2]),
                SlidePartKind::Table(_) | SlidePartKind::Chart(_) => return None,
            };
            all.push((Some(String::new()), room_of(&xml)?, xml));
        }
        let xml = grouped(all, page).xml;
        let rect = room_of(&xml)?;
        let xml = xml
            .replace("<p:nvPr/>", "")
            .replace("<p:nvPr></p:nvPr>", "");
        let xml = xml.replace("<p:sp>", r#"<p:sp macro="" textlink="">"#);
        Some((xml.replace("<p:", "<xdr:").replace("</p:", "</xdr:"), rect))
    }

    /// The pictures, by their paths in the file, with their kinds.
    pub fn files(self) -> Vec<(String, &'static str, Vec<u8>)> {
        let parts = self.0.parts.into_iter();
        parts
            .filter_map(|(path, bytes)| {
                let ending = path.rsplit_once('.')?.1;
                let kind = folio_docx::image_type(ending)?;
                Some((path.replacen("ppt/", "xl/", 1), kind, bytes))
            })
            .collect()
    }
}

/// Where a shape is, or the first one of some.
fn room_of(xml: &str) -> Option<Rect> {
    let number = |after: &str, name: &str| {
        let from = xml.split_once(after)?.1;
        let value = from.split_once(&format!(r#" {name}=""#))?.1;
        let value: f32 = value.split_once('"')?.0.parse().ok()?;
        Some(value / EMU)
    };
    Some(Rect {
        left: number("<a:off", "x")?,
        top: number("<a:off", "y")?,
        width: number("<a:ext", "cx")?,
        height: number("<a:ext", "cy")?,
    })
}

// ---- In ----

/// Another file, or an address, that a drawing names.
pub struct Linked {
    pub id: String,
    /// The last word of its kind, such as `image`.
    pub kind: String,
    pub target: String,
    /// There are none for an address.
    pub bytes: Option<Vec<u8>>,
}

/// One shape of a drawing with the room that it has, before it is turned, in points.
pub struct CellShape<'a, 'd> {
    pub node: Node<'a, 'd>,
    pub rect: Rect,
}

/// The pictures of all the sheets of a file, under names that are free.
pub struct CellPictures<'a> {
    pub all: Vec<(String, Vec<u8>)>,
    pub is_taken: &'a dyn Fn(&str) -> bool,
}

/// A thing with the shape that it comes from, and its place in points.
pub struct FromShape {
    pub shape: usize,
    pub thing: Thing,
    pub place: OverPlace,
}

/// The things of some shapes from the back to the front, and which shapes have pictures that
/// cannot be shown.
pub struct FromShapes {
    pub things: Vec<FromShape>,
    pub lost: bool,
}

/// Writes one again with the names of PowerPoint, its number and its room.
fn rewrite(node: Node, number: usize, rect: Rect, is_top: bool, out: &mut String) {
    if node.is_text() {
        write!(out, "{}", Escaped(node.text().unwrap_or_default())).unwrap();
    }
    if !node.is_element() {
        return;
    }
    let name = node.tag_name().name();
    if name == "extLst" {
        return;
    }
    let space = node.tag_name().namespace().unwrap_or_default();
    let mut others = Vec::new();
    let mut prefix = |space: &str| match space {
        PLACES | SLIDES => "p:".to_owned(),
        DRAWING => "a:".to_owned(),
        OFFICE => "r:".to_owned(),
        "" => String::new(),
        "http://www.w3.org/XML/1998/namespace" => "xml:".to_owned(),
        _ => {
            others.push(space.to_owned());
            format!("n{}:", others.len())
        }
    };
    let tag = prefix(space) + name;
    let says_no_place =
        is_top && name == "spPr" && !node.children().any(|own| own.tag_name().name() == "xfrm");
    let is_number = name == "cNvPr";
    let mut attributes = String::new();
    for attribute in node.attributes() {
        if is_number && matches!(attribute.name(), "id" | "name") {
            continue;
        }
        let name = prefix(attribute.namespace().unwrap_or_default()) + attribute.name();
        write!(attributes, r#" {name}="{}""#, Escaped(attribute.value())).unwrap();
    }
    if is_number {
        write!(attributes, r#" id="{number}" name="""#).unwrap();
    }
    write!(out, "<{tag}{attributes}").unwrap();
    for (at, space) in (1..).zip(&others) {
        write!(out, r#" xmlns:n{at}="{}""#, Escaped(space)).unwrap();
    }
    out.push('>');
    let place = || {
        format!(
            r#"<a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>"#,
            emu(rect.left),
            emu(rect.top),
            emu(rect.width),
            emu(rect.height)
        )
    };
    if says_no_place {
        write!(out, "<a:xfrm>{}</a:xfrm>", place()).unwrap();
    }
    if is_top && name == "xfrm" {
        out.push_str(&place());
    } else {
        // What it is made of can have places of its own, which are of another kind.
        let is_top = is_top && name != "txBody";
        for child in node.children() {
            rewrite(child, number, rect, is_top, out);
        }
    }
    write!(out, "</{tag}>").unwrap();
}

/// A presentation with one slide that has only them.
fn package(theme: Option<&str>, shapes: &[CellShape], linked: &[Linked]) -> Option<Vec<u8>> {
    let mut parts = BTreeMap::new();
    let relation = |kind: &str, id: &str, target: &str, is_external: bool| {
        let mode = match is_external {
            true => r#" TargetMode="External""#,
            false => "",
        };
        format!(
            r#"<Relationship Id="{}" Type="{OFFICE}/{kind}" Target="{}"{mode}/>"#,
            Escaped(id),
            Escaped(target)
        )
    };
    let relations = |all: String| {
        format!(
            r#"{XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{all}</Relationships>"#
        )
    };
    let spaces = format!(r#"xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}""#);
    let none = r#"<p:nvGrpSpPr><p:cNvPr id="0" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;
    let mut add = |path: &str, text: String| parts.insert(path.to_owned(), text.into_bytes());
    add(
        "_rels/.rels",
        relations(relation(
            "officeDocument",
            "rId1",
            "ppt/presentation.xml",
            false,
        )),
    );
    add(
        "ppt/presentation.xml",
        format!(
            r#"{XML}<p:presentation {spaces}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>"#
        ),
    );
    add(
        "ppt/_rels/presentation.xml.rels",
        relations(
            relation(
                "slideMaster",
                "rId1",
                "slideMasters/slideMaster1.xml",
                false,
            ) + &relation("slide", "rId2", "slides/slide1.xml", false)
                + &relation("theme", "rId3", "theme/theme1.xml", false),
        ),
    );
    add(
        "ppt/slideMasters/slideMaster1.xml",
        format!(
            r#"{XML}<p:sldMaster {spaces}><p:cSld><p:spTree>{none}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
        ),
    );
    add(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        relations(
            relation(
                "slideLayout",
                "rId1",
                "../slideLayouts/slideLayout1.xml",
                false,
            ) + &relation("theme", "rId2", "../theme/theme1.xml", false),
        ),
    );
    add(
        "ppt/slideLayouts/slideLayout1.xml",
        format!(
            r#"{XML}<p:sldLayout {spaces} type="blank"><p:cSld><p:spTree>{none}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#
        ),
    );
    add(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        relations(relation(
            "slideMaster",
            "rId1",
            "../slideMasters/slideMaster1.xml",
            false,
        )),
    );
    // Programs other than Excel write files without one.
    let theme = theme.map_or_else(
        || template::theme(&COLORS, PageFont::Calibri, "Folio"),
        str::to_owned,
    );
    add("ppt/theme/theme1.xml", theme);
    let mut body = String::new();
    for (number, shape) in (1..).zip(shapes) {
        rewrite(shape.node, number, shape.rect, true, &mut body);
    }
    add(
        "ppt/slides/slide1.xml",
        format!(
            r#"{XML}<p:sld {spaces}><p:cSld><p:spTree>{none}{body}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
        ),
    );
    let mut all = relation(
        "slideLayout",
        "folioLayout",
        "../slideLayouts/slideLayout1.xml",
        false,
    );
    let mut media = HashMap::new();
    for (at, own) in linked.iter().enumerate() {
        let ending = own.target.rsplit_once('.').map_or("bin", |(_, end)| end);
        let target = match &own.bytes {
            Some(bytes) => {
                media.insert(format!("ppt/media/image{at}.{ending}"), bytes.clone());
                format!("../media/image{at}.{ending}")
            }
            None => own.target.clone(),
        };
        all += &relation(&own.kind, &own.id, &target, own.bytes.is_none());
    }
    add("ppt/slides/_rels/slide1.xml.rels", relations(all));
    let endings: HashSet<_> = media
        .keys()
        .filter_map(|path| path.rsplit_once('.'))
        .collect();
    let endings: HashSet<_> = endings.into_iter().map(|(_, ending)| ending).collect();
    let mut types = String::new();
    for ending in endings {
        let kind = folio_docx::image_type(&ending.to_ascii_lowercase()).unwrap_or("image/x-other");
        write!(
            types,
            r#"<Default Extension="{}" ContentType="{kind}"/>"#,
            Escaped(ending)
        )
        .unwrap();
    }
    add(
        "[Content_Types].xml",
        format!(
            r#"{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{types}</Types>"#
        ),
    );
    parts.extend(media);
    write_zip(parts).ok()
}

impl CellPictures<'_> {
    /// The things of the shapes of one drawing, whose pictures come to the others.
    pub fn read(
        &mut self,
        theme: Option<&str>,
        shapes: &[CellShape],
        linked: &[Linked],
    ) -> Result<FromShapes, PptxError> {
        let none = FromShapes {
            things: Vec::new(),
            lost: false,
        };
        if shapes.is_empty() {
            return Ok(none);
        }
        let Some(bytes) = package(theme, shapes, linked) else {
            return Ok(none);
        };
        let package = pptx_parse::parse_pptx(&bytes)?;
        let mut reader = Reader::new(&package, self.is_taken);
        reader.on_cells(std::mem::take(&mut self.all));
        let things = reader.on_first(&package);
        let things = things.into_iter().filter_map(|(id, mut thing, rect)| {
            let is_known = matches!(thing.kind, Kind::Text | Kind::Picture(_) | Kind::Line);
            for name in ["group", "name", "layer"] {
                thing.attributes.remove(name);
            }
            let shape = (id as usize).checked_sub(1)?;
            // Cells have another form here, so its room has one too. All of it is seen in it.
            if shapes.get(shape)?.node.tag_name().name() == "pic" {
                thing.attributes.remove("fit");
            }
            let place = match thing.kind {
                Kind::Line => OverPlace::Line([
                    (rect.left, rect.top),
                    (rect.left + rect.width, rect.top + rect.height),
                ]),
                _ => OverPlace::Room(rect),
            };
            is_known.then_some(FromShape {
                shape,
                thing,
                place,
            })
        });
        let things = things.collect();
        let lost = reader.losses.contains_key(&ImportLossKind::Pictures);
        self.all = reader.assets;
        Ok(FromShapes { things, lost })
    }
}
