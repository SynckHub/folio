//! The styles of the Word file: how lines look where nothing beside them says otherwise.

use std::fmt::Write as _;

use folio_format::{BoxLook, HouseStyle, Kind, LevelLook, LineNumbers, TextColor};

use super::{
    AUTOMATIC_NUMBER, BOX, BOX_EDGE, CLAUSE_TITLE, CODE_CONTINUATION, TABLE_HEADER_CELL,
    TYPED_NUMBER,
    stand::{Properties, Stand, for_every_script, hex, leading, shade, text},
};
use crate::{
    package::{Escaped, WORD},
    twips,
};

/// The style of the lines that are no headings and no items, where they have one.
pub(crate) const TEXT: &str = "BodyText";

/// The items of a level, where they have a look of their own.
fn item(level: usize) -> String {
    format!("FolioItem{}", level.min(5) + 1)
}

fn items_have_look(house: &HouseStyle) -> bool {
    house.list_spacing.is_some()
        || house
            .item_levels
            .iter()
            .any(|own| *own != LevelLook::default())
}

/// The style of a line of this kind.
pub(super) fn of(house: &HouseStyle, kind: Kind, level: usize) -> String {
    match kind {
        Kind::Heading(level) => format!("Heading{level}"),
        Kind::Bullet | Kind::Clause if items_have_look(house) => item(level),
        Kind::Paragraph if house.paragraphs != LevelLook::default() => TEXT.into(),
        _ => "Normal".into(),
    }
}

/// How lines with that style stand.
pub(super) fn stand(house: &HouseStyle, kind: Kind, level: usize) -> Stand {
    match kind {
        Kind::Heading(_) | Kind::Paragraph => Stand::of_level(house, kind, level),
        Kind::Bullet | Kind::Clause if items_have_look(house) => {
            Stand::of_level(house, kind, level)
        }
        _ => Stand::plain(house),
    }
}

/// How high half a line of the text is, in twentieths of a point.
pub(super) fn half_line(house: &HouseStyle) -> u64 {
    twips(house.size * house.line_spacing * HouseStyle::LINE_HEIGHT / 2.)
}

/// What is behind code, which goes as far as the lines around it.
fn code_ground() -> String {
    let look = BoxLook::CODE;
    let color = look.fill.map(hex).unwrap_or_default();
    let mut ground = "<w:pBdr>".to_owned();
    for (side, room) in ["top", "left", "bottom", "right"].into_iter().zip([
        look.padding[0],
        look.padding[1],
        look.padding[0],
        look.padding[1],
    ]) {
        write!(
            ground,
            r#"<w:{side} w:val="single" w:sz="4" w:space="{room}" w:color="{color}"/>"#
        )
        .unwrap();
    }
    ground + "</w:pBdr>" + &shade(look.fill)
}

pub(super) fn styles(
    language: Option<&str>,
    house: &HouseStyle,
    width: u64,
    lines: Option<LineNumbers>,
) -> String {
    // Word finds out by itself what a file does not say.
    let language = language.map(|tag| format!(r#"<w:lang w:val="{}"/>"#, Escaped(tag)));
    let language = language.unwrap_or_default();
    let font = Escaped(house.font.name());
    // Sizes are half-points for 12-point body text, scaled with it.
    let scaled = |size: f32| (size * house.size / 12.).round() as u32;
    let (body, small) = ((house.size * 2.).round() as u32, scaled(20.));
    let running = (house.running_size() * 2.).round() as u32;
    let plain = Stand::plain(house);
    let single = leading(house.font, 1.);
    let single = &format!(r#"<w:spacing w:after="0" w:line="{single}" w:lineRule="auto"/>"#);
    // What does not leave the space there is after every paragraph.
    let (normal, tight) = match plain.below {
        0 => (String::new(), ""),
        after => (
            format!(r#"<w:pPr><w:spacing w:after="{after}"/></w:pPr>"#),
            r#"<w:spacing w:after="0"/>"#,
        ),
    };
    let line = plain.leading;
    let color = match house.color {
        TextColor::Black => String::new(),
        color => format!(r#"<w:color w:val="{}"/>"#, hex(color)),
    };
    let mut output = format!(
        r#"<w:styles xmlns:w="{WORD}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/>{color}<w:sz w:val="{body}"/><w:szCs w:val="{body}"/>{language}</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:widowControl/><w:suppressAutoHyphens/><w:spacing w:after="0" w:line="{line}" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/>{normal}</w:style>"#
    );
    let usual = text(house, Kind::Blank, 0, None);
    let mut add = |id: &str, name: &str, kind: Kind, level: usize, before: &str, after: &str| {
        let own = text(house, kind, level, None);
        let look = Properties::of(own.beyond(usual));
        let stand = Stand::of_level(house, kind, level).properties(&plain, "");
        write!(
            output,
            r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:next w:val="{}"/><w:qFormat/><w:pPr>{before}{stand}{after}</w:pPr><w:rPr>{}{}{}{}{}</w:rPr></w:style>"#,
            if matches!(kind, Kind::Heading(_)) { "Normal" } else { id },
            look.font,
            for_every_script(look.bold),
            look.small_caps,
            look.color,
            for_every_script(&look.size),
        )
        .unwrap();
    };
    for level in 1..=6 {
        add(
            &format!("Heading{level}"),
            &format!("heading {level}"),
            Kind::Heading(level),
            0,
            "<w:keepNext/><w:keepLines/>",
            &format!(r#"<w:outlineLvl w:val="{}"/>"#, level - 1),
        );
    }
    if house.paragraphs != LevelLook::default() {
        add(TEXT, "Body Text", Kind::Paragraph, 0, "", "");
    }
    if items_have_look(house) {
        for level in 0..6 {
            let name = format!("Folio item {}", level + 1);
            add(&item(level), &name, Kind::Clause, level, "", "");
        }
    }
    write!(output, r#"<w:style w:type="paragraph" w:styleId="{CODE_CONTINUATION}"><w:name w:val="Folio code continuation"/><w:basedOn w:val="Code"/></w:style>"#).unwrap();
    for level in 1..=3 {
        let left = (level - 1) * 360;
        let number = left + 360;
        write!(output, r#"<w:style w:type="paragraph" w:styleId="TOC{level}"><w:name w:val="toc {level}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:tabs><w:tab w:val="left" w:pos="{number}"/><w:tab w:val="right" w:leader="dot" w:pos="{width}"/></w:tabs>{tight}<w:ind w:left="{left}" w:right="360"/></w:pPr></w:style>"#).unwrap();
    }
    let small = format!(r#"<w:sz w:val="{small}"/>"#);
    let running = format!(r#"<w:color w:val="5B626D"/><w:sz w:val="{running}"/>"#);
    let half = half_line(house);
    write!(output, r#"<w:style w:type="paragraph" w:styleId="{BOX_EDGE}"><w:name w:val="Folio box edge"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="0" w:after="0" w:line="{half}" w:lineRule="exact"/></w:pPr></w:style>"#).unwrap();
    let code = code_ground() + tight;
    for (id, name, p, r) in [
        (
            "Quote",
            "Quote",
            r#"<w:ind w:left="480"/>"#,
            r#"<w:color w:val="5B626D"/>"#,
        ),
        (
            "Code",
            "Code",
            code.as_str(),
            r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>"#,
        ),
        (TABLE_HEADER_CELL, "Folio table header cell", tight, ""),
        (CLAUSE_TITLE, "Folio clause title", "", ""),
        ("Caption", "caption", tight, small.as_str()),
        ("FootnoteText", "footnote text", single, &small),
        ("Header", "header", single, &running),
        ("Footer", "footer", single, &running),
    ] {
        write!(output, r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:pPr>{p}</w:pPr><w:rPr>{r}</w:rPr></w:style>"#).unwrap();
    }
    for (id, name, properties) in [
        (
            "FormulaError",
            "Formula Error",
            r#"<w:color w:val="9B2423"/><w:shd w:val="clear" w:fill="FFDBD9"/>"#,
        ),
        (
            "CodeChar",
            "Code Char",
            r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>"#,
        ),
        (AUTOMATIC_NUMBER, "Folio number", ""),
        (TYPED_NUMBER, "Folio typed number", ""),
        (
            "Hyperlink",
            "Hyperlink",
            r#"<w:color w:val="0563C1"/><w:u w:val="single"/>"#,
        ),
        (
            "FootnoteReference",
            "footnote reference",
            r#"<w:vertAlign w:val="superscript"/>"#,
        ),
    ] {
        write!(output, r#"<w:style w:type="character" w:styleId="{id}"><w:name w:val="{name}"/><w:rPr>{properties}</w:rPr></w:style>"#).unwrap();
    }
    write!(
        output,
        r#"<w:style w:type="table" w:styleId="{BOX}"><w:name w:val="Folio box"/></w:style>"#
    )
    .unwrap();
    if let Some(lines) = lines {
        let color = if lines.black {
            ""
        } else {
            r#"<w:color w:val="878D96"/>"#
        };
        let size = (lines.size * 2.).round() as u32;
        write!(output, r#"<w:style w:type="character" w:styleId="LineNumber"><w:name w:val="line number"/><w:rPr>{color}<w:sz w:val="{size}"/></w:rPr></w:style>"#).unwrap();
    }
    output.push_str("</w:styles>");
    output
}
