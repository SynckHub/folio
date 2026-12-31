//! What all slides of a file share: its colours and fonts, and the layouts of new slides.

use std::fmt::Write as _;

use folio_docx::Escaped;
use folio_format::{PageFont, TextColor};
use folio_print::parts::{LINK, Paragraph, ParagraphAlign, SlidePart, SlidePartKind};
use slide_format::Deck;

use crate::{DRAWING, EMU, OFFICE, SLIDES};

/// The colours of the file, by the names that they have in it.
pub struct Colors {
    pub accent: [u8; 3],
    /// That of texts on a light ground.
    pub ink: [u8; 3],
    /// The file has them in its theme.
    pub in_theme: bool,
}

pub fn emu(points: f32) -> i64 {
    (f64::from(points) * f64::from(EMU)).round() as i64
}

pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

/// Its lightness, and how much colour is in it.
fn light(color: [u8; 3]) -> (f32, f32) {
    let parts = color.map(|part| f32::from(part) / 255.);
    let high = parts.into_iter().fold(0., f32::max);
    let low = parts.into_iter().fold(1., f32::min);
    let light = (high + low) / 2.;
    let room = 1. - (2. * light - 1.).abs();
    (light, if room > 0. { (high - low) / room } else { 0. })
}

impl Colors {
    /// A colour of the theme where it is one, so that it changes with that.
    pub fn write(&self, color: [u8; 3], opacity: f32) -> String {
        let mut inside = String::new();
        let mut name = None;
        if !self.in_theme {
            // They stand for others there.
        } else if color == self.ink {
            name = Some("tx1");
        } else if color == [255; 3] {
            name = Some("bg1");
        }
        for (index, tone) in folio_format::Tone::ALL.into_iter().enumerate() {
            if !self.in_theme || name.is_some() || tone.of(self.accent) != color {
                continue;
            }
            name = Some("accent1");
            if color == self.accent {
                break;
            }
            let part = [0.65, 1., 0.6, 0.4, 0.2, 0.1][index];
            write!(inside, r#"<a:lumMod val="{:.0}"/>"#, part * 100_000.).unwrap();
            if index > 0 {
                write!(inside, r#"<a:lumOff val="{:.0}"/>"#, (1. - part) * 100_000.).unwrap();
            }
            let ((_, was), (_, is)) = (light(self.accent), light(color));
            if was > 0. && (is / was - 1.).abs() > 0.01 {
                write!(inside, r#"<a:satMod val="{:.0}"/>"#, is / was * 100_000.).unwrap();
            }
        }
        if opacity < 1. {
            write!(inside, r#"<a:alpha val="{:.0}"/>"#, opacity * 100_000.).unwrap();
        }
        match name {
            Some(name) => format!(r#"<a:schemeClr val="{name}">{inside}</a:schemeClr>"#),
            None => format!(r#"<a:srgbClr val="{}">{inside}</a:srgbClr>"#, hex(color)),
        }
    }

    pub fn fill(&self, color: [u8; 3], opacity: f32) -> String {
        format!("<a:solidFill>{}</a:solidFill>", self.write(color, opacity))
    }
}

/// How far apart its lines are by themselves, as a multiple of the size. It is the same for all
/// fonts, as measured in its PDF files.
pub const NATURAL_LINE: f32 = 1.2;

/// How a text looks that says nothing else.
#[derive(Clone, Copy, PartialEq)]
pub struct Base {
    pub size: f32,
    pub is_bold: bool,
    /// None if it does not say one.
    pub ink: Option<[u8; 3]>,
    pub align: ParagraphAlign,
    pub line_spacing: f32,
    pub space_below: f32,
}

impl Base {
    pub fn of(paragraph: &Paragraph) -> Self {
        Self {
            size: paragraph.size,
            is_bold: paragraph.bold,
            ink: Some(paragraph.ink),
            align: paragraph.align,
            line_spacing: paragraph.line_spacing,
            space_below: 0.,
        }
    }

    /// One level of a list of styles.
    pub fn level(&self, level: usize, colors: &Colors, is_list: bool) -> String {
        let left = emu((level - 1) as f32 * 24.);
        let (left, indent, bullet) = match is_list {
            true => {
                let hang = emu(self.size * 0.9);
                let bullet = r#"<a:buFont typeface="Arial"/><a:buChar char="&#8226;"/>"#;
                (left + hang, -hang, bullet)
            }
            false => (left, 0, "<a:buNone/>"),
        };
        format!(
            r#"<a:lvl{level}pPr marL="{left}" indent="{indent}" algn="{}" defTabSz="457200" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1">{}<a:spcBef><a:spcPts val="0"/></a:spcBef><a:spcAft><a:spcPts val="{}"/></a:spcAft>{bullet}<a:defRPr sz="{}" b="{}" kern="1200">{}<a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/><a:cs typeface="+mn-cs"/></a:defRPr></a:lvl{level}pPr>"#,
            align(self.align),
            line_spacing(self.line_spacing),
            hundredths(self.space_below),
            hundredths(self.size),
            u8::from(self.is_bold),
            colors.fill(self.ink.unwrap_or(colors.ink), 1.),
        )
    }

    fn levels(&self, count: usize, colors: &Colors, is_list: bool) -> String {
        let levels = (1..=count).map(|level| self.level(level, colors, is_list));
        levels.collect()
    }
}

pub fn hundredths(points: f32) -> i64 {
    (points * 100.).round() as i64
}

pub fn align(align: ParagraphAlign) -> &'static str {
    match align {
        ParagraphAlign::Left => "l",
        ParagraphAlign::Center => "ctr",
        ParagraphAlign::Right => "r",
        ParagraphAlign::Justify => "just",
    }
}

pub fn line_spacing(spacing: f32) -> String {
    let part = (spacing / NATURAL_LINE * 1000.).round() * 100.;
    format!(r#"<a:lnSpc><a:spcPct val="{part}"/></a:lnSpc>"#)
}

/// A presentation that has one slide of each kind, in the look of this one.
pub fn sample(deck: &Deck) -> Deck {
    let mut sample = Deck::parse(
        "::: slide {cover}\n# Title\n## Subtitle\n:::\n\n\
         ::: slide\n# Title\n## Subtitle\n[text]\n  Text\n:::\n\n\
         ::: slide {section}\n# Title\n## Subtitle\n:::\n",
    );
    for (name, value) in deck.look().into_iter().flat_map(|look| look.iter()) {
        sample.set_look(name, value);
    }
    sample
}

/// The texts of a slide of the sample, in order.
pub fn texts(parts: &[SlidePart]) -> Vec<(&SlidePart, &Paragraph)> {
    let texts = parts.iter().filter(|part| part.id.is_some());
    let texts = texts.filter_map(|part| match &part.kind {
        SlidePartKind::Text(text) => Some((part, text.paragraphs.first()?)),
        _ => None,
    });
    texts.collect()
}

pub fn theme(colors: &Colors, font: PageFont, name: &str) -> String {
    let accent = hex(colors.accent);
    let named = |color: TextColor| hex(color.rgb());
    let mut others = String::new();
    let all = [
        TextColor::Blue,
        TextColor::Green,
        TextColor::Orange,
        TextColor::Red,
        TextColor::Purple,
    ];
    for (index, color) in all.into_iter().enumerate() {
        let (index, color) = (index + 2, named(color));
        write!(
            others,
            r#"<a:accent{index}><a:srgbClr val="{color}"/></a:accent{index}>"#
        )
        .unwrap();
    }
    let dark = hex(folio_format::Tone::ALL[0].of(colors.accent));
    let light = hex(folio_format::Tone::ALL[5].of(colors.accent));
    let (ink, link) = (hex(colors.ink), hex(LINK));
    let font = font.name();
    let fonts = format!(r#"<a:latin typeface="{font}"/><a:ea typeface=""/><a:cs typeface=""/>"#);
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let line = |width: u32| {
        format!(
            r#"<a:ln w="{width}" cap="flat" cmpd="sng" algn="ctr">{fill}<a:prstDash val="solid"/></a:ln>"#
        )
    };
    format!(
        r#"{XML}<a:theme xmlns:a="{DRAWING}" name="{name}"><a:themeElements><a:clrScheme name="{name}"><a:dk1><a:srgbClr val="{ink}"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="{dark}"/></a:dk2><a:lt2><a:srgbClr val="{light}"/></a:lt2><a:accent1><a:srgbClr val="{accent}"/></a:accent1>{others}<a:hlink><a:srgbClr val="{link}"/></a:hlink><a:folHlink><a:srgbClr val="{link}"/></a:folHlink></a:clrScheme><a:fontScheme name="{name}"><a:majorFont>{fonts}</a:majorFont><a:minorFont>{fonts}</a:minorFont></a:fontScheme><a:fmtScheme name="{name}"><a:fillStyleLst>{fill}{fill}{fill}</a:fillStyleLst><a:lnStyleLst>{}{}{}</a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst>{fill}{fill}{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#,
        line(9525),
        line(19050),
        line(28575),
        name = Escaped(name),
    )
}

pub const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
"#;

const COLOR_MAP: &str = r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;

pub const ROOM: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;

/// The styles that every text starts from.
pub fn default_text(base: &Base, colors: &Colors) -> String {
    base.levels(9, colors, false)
}

pub fn list_style(base: &Base, colors: &Colors, is_list: bool) -> String {
    let count = if is_list { 5 } else { 1 };
    format!(
        "<a:lstStyle>{}</a:lstStyle>",
        base.levels(count, colors, is_list)
    )
}

pub struct Master<'a> {
    pub things: String,
    pub title: Base,
    pub text: Base,
    pub colors: &'a Colors,
    pub layouts: usize,
}

impl Master<'_> {
    pub fn write(&self) -> String {
        let mut layouts = String::new();
        for index in 1..=self.layouts {
            let id = 2_147_483_648_u32 + index as u32;
            write!(layouts, r#"<p:sldLayoutId id="{id}" r:id="rId{index}"/>"#).unwrap();
        }
        let titles = self.title.levels(1, self.colors, false);
        let lists = self.text.levels(9, self.colors, true);
        let others = default_text(&self.text, self.colors);
        format!(
            r#"{XML}<p:sldMaster xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}"><p:cSld><p:bg><p:bgPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree>{ROOM}{}</p:spTree></p:cSld>{COLOR_MAP}<p:sldLayoutIdLst>{layouts}</p:sldLayoutIdLst><p:hf hdr="0" dt="0"/><p:txStyles><p:titleStyle>{titles}</p:titleStyle><p:bodyStyle>{lists}</p:bodyStyle><p:otherStyle>{others}</p:otherStyle></p:txStyles></p:sldMaster>"#,
            self.things
        )
    }
}

pub fn layout(kind: &str, name: &str, own_master: bool, background: &str, things: &str) -> String {
    let shows = if own_master {
        r#" showMasterSp="0""#
    } else {
        ""
    };
    format!(
        r#"{XML}<p:sldLayout xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}"{shows} type="{kind}" preserve="1"><p:cSld name="{name}">{background}<p:spTree>{ROOM}{things}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#
    )
}

/// The page on which the words of the one who presents are printed.
pub fn notes_master() -> String {
    let holder = |id: u8, name: &str, kind: &str, place: &str, text: &str| {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr><a:spLocks noGrp="1"{}/></p:cNvSpPr><p:nvPr>{kind}</p:nvPr></p:nvSpPr><p:spPr>{place}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>{text}</p:sp>"#,
            if id == 2 {
                r#" noRot="1" noChangeAspect="1""#
            } else {
                ""
            }
        )
    };
    let slide = holder(
        2,
        "Slide Image Placeholder 1",
        r#"<p:ph type="sldImg" idx="2"/>"#,
        r#"<a:xfrm><a:off x="685800" y="1143000"/><a:ext cx="5486400" cy="3086100"/></a:xfrm>"#,
        "",
    );
    let words = holder(
        3,
        "Notes Placeholder 2",
        r#"<p:ph type="body" sz="quarter" idx="3"/>"#,
        r#"<a:xfrm><a:off x="685800" y="4400550"/><a:ext cx="5486400" cy="3600450"/></a:xfrm>"#,
        r#"<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl="0"/><a:r><a:rPr lang="en-US"/><a:t>Notes</a:t></a:r></a:p></p:txBody>"#,
    );
    let mut levels = String::new();
    for level in 1..=9 {
        write!(
            levels,
            r#"<a:lvl{level}pPr marL="{}" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1"><a:defRPr sz="1200" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/><a:cs typeface="+mn-cs"/></a:defRPr></a:lvl{level}pPr>"#,
            (level - 1) * 304_800
        )
        .unwrap();
    }
    format!(
        r#"{XML}<p:notesMaster xmlns:a="{DRAWING}" xmlns:r="{OFFICE}" xmlns:p="{SLIDES}"><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>{ROOM}{slide}{words}</p:spTree></p:cSld>{COLOR_MAP}<p:notesStyle>{levels}</p:notesStyle></p:notesMaster>"#
    )
}
