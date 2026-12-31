//! How a line stands and looks in Word: what its style says, and what it says beside that.

use std::fmt::Write as _;

use folio_format::{
    BlockAlignment, CellLine, CellSide, HouseStyle, Kind, Language, LineLook, Measure, Node,
    PageFont, Pattern, TabAlignment, TabFill, TabStop, TextColor, TextLook, TextSize,
};

use crate::{import::single, twips};

/// The step of a level, and how far the words of an item start after its number, in twips.
pub(crate) const INDENT: i64 = 480;
pub(crate) const HANGING: i64 = 360;

/// Where a line stands and the box around it, with everything said. Lengths are twips.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stand {
    pub fill: Option<TextColor>,
    /// For each side of [`CellSide::EACH`].
    pub lines: [Option<CellLine>; 4],
    pub above: u64,
    pub below: u64,
    /// From one line to the next, in 240ths of what the font asks for.
    pub leading: u32,
    pub left: i64,
    pub right: i64,
    pub first: i64,
    pub alignment: Option<BlockAlignment>,
    /// Whether it says that it stands on the left.
    pub is_left: bool,
    /// Whether it is read from right to left. Its left is then the side where it starts, for Word.
    pub is_right_to_left: bool,
}

/// Lengths that can be below nothing.
pub(super) fn signed(points: f32) -> i64 {
    (points * 20.).round() as i64
}

/// Folio's lines are as high in every font, and Word's are not.
pub(super) fn leading(font: PageFont, times: f32) -> u32 {
    (single(font) * times).round() as u32
}

impl Stand {
    /// That of a line about which nothing is said.
    pub fn plain(house: &HouseStyle) -> Self {
        Self {
            fill: None,
            lines: [None; 4],
            above: 0,
            below: twips(house.paragraph_spacing),
            leading: leading(house.font, house.line_spacing),
            left: 0,
            right: 0,
            first: 0,
            alignment: None,
            is_left: false,
            is_right_to_left: false,
        }
    }

    /// What the style of a kind of line says.
    pub fn of_level(house: &HouseStyle, kind: Kind, level: usize) -> Self {
        let own = house.level(kind, level);
        let font = own.text.font.unwrap_or(house.font);
        let mut stand = Self::plain(house).with(house, own.line, font);
        if matches!(kind, Kind::Bullet | Kind::Clause) && own.line.below.is_none() {
            stand.below = twips(house.list_spacing.unwrap_or(house.paragraph_spacing));
        }
        let is_item = matches!(kind, Kind::Bullet | Kind::Clause);
        if let Some([left, right]) = own.line.indent {
            (stand.left, stand.right) = (signed(left.points()), signed(right.points()));
        } else if is_item {
            stand.left = level as i64 * INDENT;
        }
        match own.line.first_line {
            Some(by) => stand.first = signed(by.points()),
            // Folio puts the words of an item right after its number.
            None if is_item => (stand.left, stand.first) = (stand.left + HANGING, -HANGING),
            None => {}
        }
        stand.alignment = own.alignment;
        stand
    }

    pub fn of_line(house: &HouseStyle, node: Node<'_>, depth: usize, is_before_item: bool) -> Self {
        let font = house.look(node, depth).font.unwrap_or(house.font);
        let mut stand = Self::plain(house).with(house, house.line_look(node, depth), font);
        stand.below = twips(house.below(node, depth, is_before_item));
        let [left, right, first] = house.stand(node, depth).map(signed);
        (stand.left, stand.right, stand.first) = (left, right, first);
        let look = house.line_look(node, depth);
        if matches!(node.kind(), Kind::Bullet | Kind::Clause) && look.first_line.is_none() {
            (stand.left, stand.first) = (left + HANGING, -HANGING);
        }
        stand.alignment = house.alignment(node, depth);
        stand
    }

    fn with(mut self, house: &HouseStyle, look: LineLook, font: PageFont) -> Self {
        let times = look.line_spacing.map_or(house.line_spacing, Measure::value);
        self.fill = look.fill;
        self.lines = look.lines;
        self.above = look.above.map_or(0, |above| twips(above.value()));
        self.below = look.below.map_or(self.below, |below| twips(below.value()));
        self.leading = leading(font, times);
        self
    }

    /// The properties of a paragraph that are not those of its style, in the order Word wants.
    pub fn properties(&self, usual: &Self, tabs: &str) -> String {
        let mut out = String::new();
        if self.lines != usual.lines {
            out.push_str("<w:pBdr>");
            // Top, left, bottom and right.
            for side in [0, 3, 2, 1] {
                let name = CellSide::EACH[side].name();
                let space = if side % 2 == 0 { 1 } else { 4 };
                line(&mut out, name, self.lines[side], space);
            }
            out.push_str("</w:pBdr>");
        }
        if self.fill != usual.fill {
            out.push_str(&shade(self.fill));
        }
        out.push_str(tabs);
        let is_justified = self.alignment == Some(BlockAlignment::Justify);
        if is_justified && usual.alignment != self.alignment {
            out.push_str(r#"<w:suppressAutoHyphens w:val="0"/>"#);
        }
        if self.is_right_to_left {
            out.push_str("<w:bidi/>");
        }
        let mut spacing = String::new();
        let mut say = |name: &str, own: u64, usual: u64| {
            if own != usual {
                write!(spacing, r#" w:{name}="{own}""#).unwrap();
            }
        };
        say("before", self.above, usual.above);
        say("after", self.below, usual.below);
        say("line", self.leading.into(), usual.leading.into());
        if self.leading != usual.leading {
            spacing.push_str(r#" w:lineRule="auto""#);
        }
        if !spacing.is_empty() {
            write!(out, "<w:spacing{spacing}/>").unwrap();
        }
        let mut indent = String::new();
        let mut say = |name: &str, own: i64, usual: i64| {
            if own != usual {
                write!(indent, r#" w:{name}="{own}""#).unwrap();
            }
        };
        say("left", self.left, usual.left);
        say("right", self.right, usual.right);
        if self.first < 0 {
            say("hanging", -self.first, -usual.first);
        } else {
            say("firstLine", self.first, usual.first);
        }
        if !indent.is_empty() {
            write!(out, "<w:ind{indent}/>").unwrap();
        }
        let turns = self.is_right_to_left;
        if self.alignment != usual.alignment || turns && self.is_left {
            let name = match self.alignment {
                None if turns && self.is_left => "right",
                None => "left",
                Some(BlockAlignment::Center) => "center",
                Some(BlockAlignment::Right) if turns => "left",
                Some(BlockAlignment::Right) => "right",
                Some(BlockAlignment::Justify) => "both",
            };
            write!(out, r#"<w:jc w:val="{name}"/>"#).unwrap();
        }
        out
    }
}

/// The places of the tabs of a line that starts at `left`, and those that come with it.
pub(super) fn tabs(left: i64, own: &[TabStop], more: &[i64]) -> String {
    let mut stops: Vec<(i64, &str, &str)> = own
        .iter()
        .map(|stop| {
            let alignment = match stop.alignment {
                TabAlignment::Left => "left",
                TabAlignment::Center => "center",
                TabAlignment::Right => "right",
                TabAlignment::Decimal => "decimal",
            };
            let fill = match stop.fill {
                None => "",
                Some(TabFill::Dots) => r#" w:leader="dot""#,
                Some(TabFill::Dashes) => r#" w:leader="hyphen""#,
                Some(TabFill::Underline) => r#" w:leader="underscore""#,
            };
            (left + signed(stop.at.points()), alignment, fill)
        })
        .collect();
    stops.extend(more.iter().map(|at| (*at, "left", "")));
    stops.sort_by_key(|(at, ..)| *at);
    stops.dedup_by_key(|(at, ..)| *at);
    if stops.is_empty() {
        return String::new();
    }
    let mut out = String::from("<w:tabs>");
    for (at, alignment, fill) in stops {
        write!(out, r#"<w:tab w:val="{alignment}"{fill} w:pos="{at}"/>"#).unwrap();
    }
    out.push_str("</w:tabs>");
    out
}

/// A line at one side of a cell or a paragraph.
pub(super) fn line(out: &mut String, side: &str, line: Option<CellLine>, space: u8) {
    let Some(line) = line else {
        write!(out, r#"<w:{side} w:val="nil"/>"#).unwrap();
        return;
    };
    // In eighths of a point, and of a double line each of the two.
    let whole = line.style.width() * 8.;
    let (style, size) = match line.style.pattern {
        Pattern::Solid => ("single", whole),
        Pattern::Double => ("double", whole / 3.),
        Pattern::Dotted => ("dotted", whole),
        Pattern::Dashed => ("dashed", whole),
    };
    // What Word can have.
    let size = size.round().clamp(2., 96.);
    let color = hex(line.color.unwrap_or(TextColor::Black));
    write!(
        out,
        r#"<w:{side} w:val="{style}" w:sz="{size}" w:space="{space}" w:color="{color}"/>"#
    )
    .unwrap();
}

pub(super) fn hex(color: TextColor) -> String {
    let [red, green, blue] = color.rgb();
    format!("{red:02X}{green:02X}{blue:02X}")
}

pub(super) fn shade(fill: Option<TextColor>) -> String {
    let fill = fill.map_or("auto".into(), hex);
    format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#)
}

/// The colour of quoted text, as in print.
pub(crate) const QUOTE: TextColor = TextColor::Rgb([0x5b, 0x62, 0x6d]);

/// How the text of a line looks, with everything said that can be.
pub(super) fn text(
    house: &HouseStyle,
    kind: Kind,
    level: usize,
    ink: Option<TextColor>,
) -> TextLook {
    let usual = TextLook {
        color: ink.or(Some(if kind == Kind::Quote {
            QUOTE
        } else {
            house.color
        })),
        font: Some(house.font),
        size: TextSize::new(house.line_size(kind)),
        bold: Some(matches!(kind, Kind::Heading(_))),
        ..TextLook::default()
    };
    usual.with(house.level(kind, level).text)
}

/// The same property for Arabic and Hebrew letters too, for which Word has one of its own.
pub(super) fn for_every_script(property: &str) -> String {
    let own = property
        .replace("<w:b", "<w:bCs")
        .replace("<w:i", "<w:iCs")
        .replace("<w:sz", "<w:szCs");
    format!("{property}{own}")
}

/// The font, colour, size and the rest of a look, which Word wants in separate places.
pub(super) struct Properties {
    pub font: String,
    pub bold: &'static str,
    pub small_caps: &'static str,
    pub color: String,
    pub size: String,
    pub fill: String,
    pub language: String,
}

impl Properties {
    pub fn of(look: TextLook) -> Self {
        let font = look.font.map(|font| {
            let font = crate::Escaped(font.name());
            format!(r#"<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:cs="{font}"/>"#)
        });
        let color = look
            .color
            .map(|color| format!(r#"<w:color w:val="{}"/>"#, hex(color)));
        let size = look.size.map(|size| {
            let size = (size.points() * 2.).round();
            format!(r#"<w:sz w:val="{size}"/>"#)
        });
        Self {
            font: font.unwrap_or_default(),
            bold: match look.bold {
                None => "",
                Some(true) => "<w:b/>",
                Some(false) => r#"<w:b w:val="0"/>"#,
            },
            small_caps: if look.small_caps {
                "<w:smallCaps/>"
            } else {
                ""
            },
            color: color.unwrap_or_default(),
            size: size.unwrap_or_default(),
            fill: look.fill.map(|fill| shade(Some(fill))).unwrap_or_default(),
            language: match look.language.as_ref().and_then(Language::tag) {
                Some(tag) => format!(r#"<w:lang w:val="{tag}"/>"#),
                None => String::new(),
            },
        }
    }
}
