//! Looks of the file as styles of the engine, and back.

use folio_format::{Currency, DateOrder, NumberFormat};
use ironcalc_base::types::{
    Alignment, Border as Borders, BorderItem, BorderStyle, Color as Paint, FontScheme,
    HorizontalAlignment, Style, Theme, VerticalAlignment,
};
use sheet_format::{Attribute, Emphasis, Kind, Look};

pub const GENERAL: &str = "general";

pub(crate) fn is_general(format: &str) -> bool {
    format.is_empty() || format.eq_ignore_ascii_case(GENERAL)
}

/// The engine has no other use for the family of a font: from here on it says which marks are
/// around the words of a cell, whether it is locked, what it holds, and whether its number
/// format is only the usual one of that.
const MARKS: i32 = 100;
const LOCK: i32 = 256;
const USUAL: i32 = 512;
const HOLDS: i32 = 1024;

/// How the language of a folio writes what says no format of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usual {
    is_sign_first: bool,
    order: Option<DateOrder>,
}

impl Usual {
    pub fn of(language: Option<&str>, numbers: NumberFormat) -> Self {
        Self {
            is_sign_first: numbers.is_sign_first,
            order: DateOrder::of_language(language),
        }
    }

    /// Of files and agents, which have the numbers and dates of no language.
    pub fn plain() -> Self {
        Self {
            is_sign_first: NumberFormat::ENGLISH.is_sign_first,
            order: None,
        }
    }

    pub fn format(self, kind: Kind) -> Option<String> {
        kind.format(self.is_sign_first, self.order)
    }
}

/// What a cell holds, as a number.
fn holds(look: &Look) -> i32 {
    match look.kind() {
        Kind::Text => 0,
        Kind::Number => 1,
        Kind::Percent => 2,
        Kind::Date => 3,
        Kind::Time => 4,
        Kind::YesNo if look.is_box() => 6,
        Kind::YesNo => 5,
        Kind::Money(currency) => {
            let letters = currency.code().bytes().map(|byte| i32::from(byte - b'A'));
            7 + letters.fold(0, |all, letter| all * 26 + letter)
        }
    }
}

/// What cells whose font is of this family hold, and whether as a box to tick.
pub(crate) fn kind_of(family: i32) -> (Kind, bool) {
    let kind = match (family - MARKS).max(0) / HOLDS {
        0 => Kind::Text,
        1 => Kind::Number,
        2 => Kind::Percent,
        3 => Kind::Date,
        4 => Kind::Time,
        5 => Kind::YesNo,
        6 => return (Kind::YesNo, true),
        money => {
            let letter = |place: i32| char::from(b'A' + ((money - 7) / place % 26) as u8);
            let code: String = [676, 26, 1].map(letter).iter().collect();
            Currency::new(&code).map_or(Kind::Text, Kind::Money)
        }
    };
    (kind, false)
}

/// Whether the format of these cells is only the usual one of what they hold.
pub(crate) fn is_usual(family: i32) -> bool {
    (family - MARKS).max(0) & USUAL != 0
}

/// The style that a look asks for, over the one of a plain cell.
pub fn style_of(look: &Look, plain: &Style, usual: Usual) -> Style {
    use Attribute::*;
    let mut style = plain.clone();
    // The engine has no other use for it: ours keep a `'` in the text.
    style.quote_prefix = look.has_spelled_format();
    let is_locked = look.has(Lock);
    let has_format = look.get(Format).is_some_and(|format| format != "none");
    let format = usual.format(look.kind()).filter(|_| !has_format);
    let family = i32::from(look.marks().bits())
        + if is_locked { LOCK } else { 0 }
        + if format.is_some() { USUAL } else { 0 }
        + HOLDS * holds(look);
    if family != 0 {
        style.font.family = MARKS + family;
    }
    if let Some(format) = format {
        style.num_fmt = format;
    }
    let mut alignment = Alignment::default();
    let color = |value: &str| match value {
        "none" => Paint::None,
        value => Paint::Rgb(value.to_uppercase()),
    };
    for (attribute, value) in look.iter() {
        let on = value == "yes";
        match attribute {
            Bold => style.font.b = on,
            Italic => style.font.i = on,
            Underline => style.font.u = on,
            Strike => style.font.strike = on,
            Font if value != "none" => style.font.name = value.into(),
            Size => style.font.sz = value.parse().unwrap_or(plain.font.sz),
            Color => style.font.color = color(value),
            Fill => style.fill.color = color(value),
            Format if value != "none" => style.num_fmt = value.into(),
            Align => {
                alignment.horizontal = match value {
                    "left" => HorizontalAlignment::Left,
                    "center" => HorizontalAlignment::Center,
                    "right" => HorizontalAlignment::Right,
                    "justify" => HorizontalAlignment::Justify,
                    "fill" => HorizontalAlignment::Fill,
                    "across" => HorizontalAlignment::CenterContinuous,
                    _ => HorizontalAlignment::General,
                }
            }
            Vertical => {
                alignment.vertical = match value {
                    "top" => VerticalAlignment::Top,
                    "middle" => VerticalAlignment::Center,
                    _ => VerticalAlignment::Bottom,
                }
            }
            Turn => {
                alignment.text_rotation = match value.parse::<i32>().unwrap_or(0) {
                    down @ 1.. => 90 + down as u32,
                    up => up.unsigned_abs(),
                }
            }
            Indent => alignment.indent = value.parse().unwrap_or(0),
            Wrap => alignment.wrap_text = on,
            Top => style.border.top = border(value),
            Right => style.border.right = border(value),
            Bottom => style.border.bottom = border(value),
            Left => style.border.left = border(value),
            // No cell of ours has a line across it, so its colour says the language.
            Language if value != attribute.default() => {
                style.border.diagonal = Some(BorderItem {
                    style: BorderStyle::Thin,
                    color: Paint::Rgb(value.into()),
                });
            }
            _ => {}
        }
    }
    style.alignment = (alignment != Alignment::default()).then_some(alignment);
    style
}

fn border(value: &str) -> Option<BorderItem> {
    let (style, color) = value.split_once(' ').unwrap_or((value, "#000000"));
    let style = match style {
        "thin" => BorderStyle::Thin,
        "medium" => BorderStyle::Medium,
        "thick" => BorderStyle::Thick,
        "double" => BorderStyle::Double,
        "dotted" => BorderStyle::Dotted,
        "dashed" => BorderStyle::MediumDashed,
        _ => return None,
    };
    Some(BorderItem {
        style,
        color: Paint::Rgb(color.to_uppercase()),
    })
}

/// A cell without a look: as in Excel, where files go to.
pub fn plain_style() -> Style {
    let mut style = Style::default();
    style.font.name = "Calibri".into();
    style.font.sz = 11;
    // The one of a theme would come before the name.
    style.font.scheme = FontScheme::None;
    style
}

/// The marks around the words of a cell with this style.
pub(crate) fn marks_of(style: &Style) -> Emphasis {
    let marks = style.font.family.checked_sub(MARKS);
    let marks = marks.filter(|bits| *bits >= 0).unwrap_or(0) % LOCK;
    Emphasis::from_bits(marks.try_into().unwrap_or(0))
}

/// Whether nothing can be typed in a cell whose font is of this family.
pub(crate) fn is_locked(family: i32) -> bool {
    (family - MARKS).max(0) & LOCK != 0
}

/// What a style says that a plain cell does not have.
pub fn look_of(style: &Style, plain: &Style, theme: &Theme) -> Look {
    use Attribute::*;
    let mut look = Look::default();
    let mut set = |attribute, value: &str| {
        // A name of a font from another program can be anything.
        let _ = look.try_set(attribute, value);
    };
    let flags = [
        (Bold, style.font.b, plain.font.b),
        (Italic, style.font.i, plain.font.i),
        (Underline, style.font.u, plain.font.u),
        (Strike, style.font.strike, plain.font.strike),
    ];
    for (attribute, on, plain) in flags {
        if on != plain {
            set(attribute, if on { "yes" } else { "no" });
        }
    }
    if style.font.name != plain.font.name {
        set(Font, &style.font.name);
    }
    if style.font.sz != plain.font.sz {
        set(Size, &style.font.sz.to_string());
    }
    if style.font.color != plain.font.color {
        match style.font.color.to_rgb(theme) {
            color if color.is_empty() => set(Color, "none"),
            // Black is what a text is anyway.
            color if color == "#000000" && plain.font.color.is_none() => {}
            color => set(Color, &color),
        }
    }
    if style.fill.color.is_some() {
        set(Fill, &style.fill.color.to_rgb(theme));
    }
    let (kind, is_box) = kind_of(style.font.family);
    if kind != Kind::Text {
        look.set_kind(kind);
    }
    if is_box {
        look.set_box();
    }
    let mut set = |attribute, value: &str| {
        let _ = look.try_set(attribute, value);
    };
    if !is_general(&style.num_fmt) && !is_usual(style.font.family) {
        set(Format, &style.num_fmt);
    }
    if let Some(alignment) = &style.alignment {
        let horizontal = match alignment.horizontal {
            HorizontalAlignment::General => "none",
            HorizontalAlignment::Left => "left",
            HorizontalAlignment::Center => "center",
            HorizontalAlignment::Right => "right",
            HorizontalAlignment::Justify | HorizontalAlignment::Distributed => "justify",
            HorizontalAlignment::Fill => "fill",
            HorizontalAlignment::CenterContinuous => "across",
        };
        if horizontal != "none" {
            set(Align, horizontal);
        }
        match alignment.vertical {
            VerticalAlignment::Bottom => {}
            VerticalAlignment::Top => set(Vertical, "top"),
            _ => set(Vertical, "middle"),
        }
        match alignment.text_rotation {
            0 => {}
            up @ 1..=90 => set(Turn, &format!("-{up}")),
            down @ 91..=180 => set(Turn, &(down - 90).to_string()),
            // Letters below each other.
            _ => set(Turn, "-90"),
        }
        if alignment.indent > 0 {
            set(Indent, &alignment.indent.to_string());
        }
        if alignment.wrap_text {
            set(Wrap, "yes");
        }
    }
    let Borders {
        top,
        right,
        bottom,
        left,
        diagonal,
        ..
    } = &style.border;
    if let Some(Paint::Rgb(language)) = diagonal.as_ref().map(|item| &item.color) {
        set(Language, language);
    }
    for (attribute, item) in [(Top, top), (Right, right), (Bottom, bottom), (Left, left)] {
        if let Some(item) = item {
            set(attribute, &border_text(item, theme));
        }
    }
    look
}

fn border_text(item: &BorderItem, theme: &Theme) -> String {
    let style = match item.style {
        BorderStyle::Thin => "thin",
        BorderStyle::Medium => "medium",
        BorderStyle::Thick => "thick",
        BorderStyle::Double => "double",
        BorderStyle::Dotted => "dotted",
        BorderStyle::SlantDashDot
        | BorderStyle::MediumDashed
        | BorderStyle::MediumDashDotDot
        | BorderStyle::MediumDashDot => "dashed",
    };
    match item.color.to_rgb(theme) {
        color if color.is_empty() || color == "#000000" => style.into(),
        color => format!("{style} {color}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_the_same_after_the_engine() {
        let theme = Theme::default();
        let plain = plain_style();
        let usual = Usual::of(None, NumberFormat::ENGLISH);
        for (attribute, value) in [
            (Attribute::Type, "number"),
            (Attribute::Type, "money EUR"),
            (Attribute::Type, "money ZAR"),
            (Attribute::Type, "percent"),
            (Attribute::Type, "date"),
            (Attribute::Type, "time"),
            (Attribute::Type, "yesno"),
            (Attribute::Type, "yesno box"),
            (Attribute::Bold, "yes"),
            (Attribute::Italic, "yes"),
            (Attribute::Underline, "yes"),
            (Attribute::Strike, "yes"),
            (Attribute::Font, "Georgia"),
            (Attribute::Size, "18"),
            (Attribute::Color, "#1f4e79"),
            (Attribute::Fill, "#f0f4fa"),
            (Attribute::Format, "£#,##0.00;[Red](£#,##0.00)"),
            (Attribute::Align, "across"),
            (Attribute::Vertical, "middle"),
            (Attribute::Turn, "-90"),
            (Attribute::Turn, "45"),
            (Attribute::Indent, "2"),
            (Attribute::Wrap, "yes"),
            (Attribute::Top, "thin"),
            (Attribute::Right, "dashed #ff0000"),
            (Attribute::Bottom, "double"),
            (Attribute::Left, "dotted"),
            (Attribute::Language, "zh-Hant-TW"),
            (Attribute::Language, "none"),
        ] {
            let mut look = Look::default();
            look.set(attribute, value);
            let style = style_of(&look, &plain, usual);
            assert_ne!(style, plain, "{value}");
            assert_eq!(look_of(&style, &plain, &theme), look);
        }
        assert!(look_of(&plain, &plain, &theme).is_empty());
    }
}
