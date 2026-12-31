//! The colours of a file by their names there.

use std::collections::HashMap;

use folio_print::chart::{Colors, geometry::COLORS};
use roxmltree::{Document, Node};

use crate::DRAWING;

type Color = [u8; 3];

pub struct Theme {
    colors: HashMap<String, Color>,
}

/// The first accents of the themes that Office has had by itself.
const USUAL: [Color; 4] = [
    [0x44, 0x72, 0xc4],
    [0x4f, 0x81, 0xbd],
    [0x5b, 0x9b, 0xd5],
    [0x15, 0x60, 0x82],
];

impl Default for Theme {
    fn default() -> Self {
        let colors = [
            ("dk1", [0, 0, 0]),
            ("lt1", [255, 255, 255]),
            ("dk2", [0x44, 0x54, 0x6a]),
            ("lt2", [0xe7, 0xe6, 0xe6]),
            ("accent1", USUAL[0]),
            ("accent2", [0xed, 0x7d, 0x31]),
            ("accent3", [0xa5, 0xa5, 0xa5]),
            ("accent4", [0xff, 0xc0, 0x00]),
            ("accent5", [0x5b, 0x9b, 0xd5]),
            ("accent6", [0x70, 0xad, 0x47]),
        ];
        let colors = colors.map(|(name, color)| (name.to_owned(), color));
        Self {
            colors: colors.into(),
        }
    }
}

fn hex(text: &str) -> Option<Color> {
    let number = u32::from_str_radix(text, 16).ok()?;
    let [_, red, green, blue] = number.to_be_bytes();
    (text.len() == 6).then_some([red, green, blue])
}

impl Theme {
    /// Reads the part of the file with the theme.
    pub fn read(xml: &str) -> Self {
        let mut theme = Self::default();
        let Ok(document) = Document::parse(xml) else {
            return theme;
        };
        let mut nodes = document.descendants();
        let Some(all) = nodes.find(|node| node.has_tag_name((DRAWING, "clrScheme"))) else {
            return theme;
        };
        for own in all.children().filter(Node::is_element) {
            let color = own
                .first_element_child()
                .and_then(|color| hex(color.attribute("lastClr").or(color.attribute("val"))?));
            if let Some(color) = color {
                theme.colors.insert(own.tag_name().name().into(), color);
            }
        }
        theme
    }

    /// Whether nobody chose its colours.
    pub fn is_usual(&self) -> bool {
        let first = self.colors.get("accent1");
        first.is_some_and(|first| USUAL.contains(first))
    }

    /// The accent that Office gives to a series, from 0.
    pub fn accent(&self, at: usize) -> Color {
        let name = format!("accent{}", at % 6 + 1);
        self.colors.get(&name).copied().unwrap_or(USUAL[0])
    }

    /// Whether nobody chose this colour of the series at a place: it is the one that Office or
    /// we give to it.
    pub fn is_ours(&self, fill: Node, at: usize) -> bool {
        self.is_usual() && self.is_accent(fill, at)
            || at < COLORS && self.color(fill) == Some(Colors::PAPER.series(at))
    }

    /// Whether a fill or a line is the accent that a series gets by itself.
    fn is_accent(&self, fill: Node, at: usize) -> bool {
        let color = fill.first_element_child();
        color.is_some_and(|color| {
            color.tag_name().name() == "schemeClr"
                && color.attribute("val") == Some(&format!("accent{}", at % 6 + 1))
                && !color.has_children()
        })
    }

    /// The colour of an `a:solidFill`, or of whatever else holds one.
    pub fn color(&self, fill: Node) -> Option<Color> {
        let color = fill.first_element_child()?;
        let value = color.attribute("val").unwrap_or_default();
        let base = match color.tag_name().name() {
            "srgbClr" => hex(value)?,
            "sysClr" => hex(color.attribute("lastClr").unwrap_or("000000"))?,
            "schemeClr" => {
                let name = match value {
                    "tx1" => "dk1",
                    "bg1" => "lt1",
                    "tx2" => "dk2",
                    "bg2" => "lt2",
                    name => name,
                };
                *self.colors.get(name)?
            }
            "prstClr" => match value {
                "white" => [255; 3],
                "red" => [255, 0, 0],
                "green" => [0, 128, 0],
                "blue" => [0, 0, 255],
                "yellow" => [255, 255, 0],
                _ => [0; 3],
            },
            _ => return None,
        };
        let mut light = to_light(base);
        for change in color.children().filter(Node::is_element) {
            let part = change.attribute("val").and_then(|value| value.parse().ok());
            let part: f64 = part.unwrap_or(100_000.) / 100_000.;
            match change.tag_name().name() {
                "lumMod" => light.2 *= part,
                "lumOff" => light.2 += part,
                "satMod" => light.1 *= part,
                "shade" => light.2 *= part,
                "tint" => light.2 = 1. - (1. - light.2) * part,
                _ => {}
            }
        }
        Some(from_light(light))
    }
}

/// Hue, saturation and lightness, each from 0 to 1.
fn to_light(color: Color) -> (f64, f64, f64) {
    let [red, green, blue] = color.map(|part| f64::from(part) / 255.);
    let (high, low) = (red.max(green).max(blue), red.min(green).min(blue));
    let (light, span) = ((high + low) / 2., high - low);
    if span == 0. {
        return (0., 0., light);
    }
    let full = span / (1. - (2. * light - 1.).abs());
    let hue = if high == red {
        ((green - blue) / span).rem_euclid(6.)
    } else if high == green {
        (blue - red) / span + 2.
    } else {
        (red - green) / span + 4.
    };
    (hue / 6., full, light)
}

fn from_light((hue, full, light): (f64, f64, f64)) -> Color {
    let (full, light) = (full.clamp(0., 1.), light.clamp(0., 1.));
    let span = (1. - (2. * light - 1.).abs()) * full;
    let place = hue * 6.;
    let middle = span * (1. - (place % 2. - 1.).abs());
    let parts = match place as u32 {
        0 => [span, middle, 0.],
        1 => [middle, span, 0.],
        2 => [0., span, middle],
        3 => [0., middle, span],
        4 => [middle, 0., span],
        _ => [span, 0., middle],
    };
    parts.map(|part| ((part + light - span / 2.) * 255.).round() as u8)
}
