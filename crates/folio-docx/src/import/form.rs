//! How a paragraph stands in Word: what it says itself, what its list and its styles say.

use folio_format::{
    BlockAlignment, CellLine, CellSide, LineStyle, Measure, PageFont, Pattern, TabAlignment,
    TabFill, TabStop, TextColor, Weight,
};

use super::{XmlNode, attr, child, children, enabled};

/// The line spacing of a paragraph.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Leading {
    /// Nothing says it.
    #[default]
    Unsaid,
    /// A multiple of what the font asks for.
    Times(f32),
    AtLeast(f32),
    Exactly(f32),
}

/// Everything about the place and the box of a paragraph. Lengths are points.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Form {
    /// None at the left.
    pub alignment: Option<BlockAlignment>,
    pub fill: Option<TextColor>,
    /// For each side of [`CellSide::EACH`].
    pub lines: [Option<CellLine>; 4],
    pub above: f32,
    pub below: f32,
    /// No space to a paragraph of the same style.
    pub is_contextual: bool,
    pub leading: Leading,
    pub left: f32,
    pub right: f32,
    pub first: f32,
    /// From the margin.
    pub tabs: Vec<(f32, TabStop)>,
}

/// What Word leaves where a paragraph has an "automatic" space.
const AUTOMATIC: f32 = 14.;

impl Form {
    /// From the properties that say something of it, what goes first before the others.
    pub fn of(sources: &[XmlNode<'_>]) -> Self {
        let find = |name| sources.iter().find_map(|&node| child(node, name));
        let each = |name| sources.iter().filter_map(move |&node| child(node, name));
        let length = |name, attributes: &[&str]| {
            let mut found = each(name).filter_map(|node| {
                attributes
                    .iter()
                    .find_map(|attribute| attr(node, attribute))
            });
            found.find_map(points)
        };
        let is_automatic = |name| {
            let mut said = each("spacing").filter_map(|node| attr(node, name));
            said.next()
                .is_some_and(|value| matches!(value, "1" | "true" | "on"))
        };
        let space = |name, automatic| match is_automatic(automatic) {
            true => AUTOMATIC,
            false => length("spacing", &[name]).unwrap_or(0.).max(0.),
        };
        let leading = each("spacing").find_map(|node| {
            let line: f32 = attr(node, "line")?.parse().ok()?;
            let rule = each("spacing").find_map(|node| attr(node, "lineRule"));
            (line > 0.).then_some(match rule {
                Some("exact") => Leading::Exactly(line / 20.),
                Some("atLeast") => Leading::AtLeast(line / 20.),
                _ => Leading::Times(line / 240.),
            })
        });
        // Either of the two takes the place of the other.
        let first = each("ind").find_map(|node| {
            let hanging = attr(node, "hanging").and_then(points).map(|by| -by);
            hanging.or_else(|| attr(node, "firstLine").and_then(points))
        });
        let mut lines = [None; 4];
        if let Some(borders) = find("pBdr") {
            for (line, side) in lines.iter_mut().zip(CellSide::EACH) {
                *line = child(borders, side.name()).and_then(line_of).flatten();
            }
        }
        let mut tabs: Vec<(f32, TabStop)> = Vec::new();
        for source in sources.iter().rev().filter_map(|&node| child(node, "tabs")) {
            for tab in children(source, "tab") {
                let Some(at) = attr(tab, "pos").and_then(points) else {
                    continue;
                };
                tabs.retain(|(other, _)| (other - at).abs() > 0.5);
                let alignment = match attr(tab, "val") {
                    Some("clear" | "bar") => continue,
                    Some("center") => TabAlignment::Center,
                    Some("right" | "end") => TabAlignment::Right,
                    Some("decimal") => TabAlignment::Decimal,
                    _ => TabAlignment::Left,
                };
                let fill = match attr(tab, "leader") {
                    Some("dot" | "middleDot") => Some(TabFill::Dots),
                    Some("hyphen") => Some(TabFill::Dashes),
                    Some("underscore" | "heavy") => Some(TabFill::Underline),
                    _ => None,
                };
                let stop = TabStop {
                    at: Measure::ZERO,
                    alignment,
                    fill,
                };
                tabs.push((at, stop));
            }
        }
        tabs.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self {
            alignment: match find("jc").and_then(|node| attr(node, "val")) {
                Some("center") => Some(BlockAlignment::Center),
                // The side where a line starts that is read from right to left is its left for Word.
                Some("right" | "end") if find("bidi").is_some_and(enabled) => None,
                Some("right" | "end") => Some(BlockAlignment::Right),
                Some("both" | "distribute" | "lowKashida" | "mediumKashida" | "highKashida") => {
                    Some(BlockAlignment::Justify)
                }
                _ => None,
            },
            fill: find("shd").and_then(shade),
            lines,
            above: space("before", "beforeAutospacing"),
            below: space("after", "afterAutospacing"),
            is_contextual: find("contextualSpacing").is_some_and(enabled),
            leading: leading.unwrap_or_default(),
            left: length("ind", &["left", "start"]).unwrap_or(0.),
            right: length("ind", &["right", "end"]).unwrap_or(0.),
            first: first.unwrap_or(0.),
            tabs,
        }
    }

    pub fn has_box(&self) -> bool {
        self.fill.is_some() || self.lines.iter().any(Option::is_some)
    }

    /// The multiple of Folio's own line spacing that is as much. None if nothing says it.
    pub fn line_spacing(&self, font: PageFont, size: f32) -> Option<f32> {
        // What Folio's line of this size is.
        let one = natural(font) * size * single(font) / 240.;
        let own = natural(font) * size;
        Some(match self.leading {
            Leading::Unsaid => return None,
            Leading::Times(times) => times * own / one,
            Leading::AtLeast(points) => points.max(own) / one,
            Leading::Exactly(points) => points / one,
        })
    }
}

/// Of twentieths, which some programs write with a unit.
fn points(twips: &str) -> Option<f32> {
    match twips.strip_suffix("pt") {
        Some(points) => points.parse().ok(),
        None => twips.parse::<f32>().ok().map(|twips| twips / 20.),
    }
    .filter(|points: &f32| points.is_finite() && points.abs() < 2000.)
}

/// Folio's lines are as high in every font. Word's single spacing is the font's own, so this is
/// what makes it the same, in 240ths.
pub(crate) fn single(font: PageFont) -> f32 {
    LINE / natural(font) * 240.
}

/// The height of a line of Folio, beside the size of its text.
const LINE: f32 = 1.25;

/// The height of a line that a font asks for, beside its size.
fn natural(font: PageFont) -> f32 {
    const OTHERS: [(&str, f32); 24] = [
        ("aptos", 1.277),
        ("verdana", 1.215),
        ("tahoma", 1.207),
        ("trebuchet", 1.161),
        ("century gothic", 1.227),
        ("segoe ui", 1.33),
        ("palatino linotype", 1.349),
        ("book antiqua", 1.239),
        ("bookman", 1.172),
        ("century schoolbook", 1.2),
        ("franklin gothic", 1.133),
        ("gill sans mt", 1.158),
        ("open sans", 1.362),
        ("roboto", 1.172),
        ("lato", 1.2),
        ("montserrat", 1.219),
        ("candara", 1.221),
        ("corbel", 1.221),
        ("constantia", 1.221),
        ("consolas", 1.171),
        ("poppins", 1.5),
        ("noto sans", 1.362),
        ("source sans", 1.257),
        ("cambria math", 1.172),
    ];
    if let PageFont::Named(name) = font {
        let name = name.to_ascii_lowercase();
        if let Some((_, own)) = OTHERS.iter().find(|(start, _)| name.starts_with(start)) {
            return *own;
        }
    }
    match font.stand_in() {
        PageFont::TimesNewRoman | PageFont::Arial | PageFont::Named(_) => 1.149,
        PageFont::Garamond => 1.125,
        PageFont::Calibri => 1.221,
        PageFont::Cambria => 1.172,
        PageFont::CourierNew => 1.133,
        PageFont::Georgia => 1.136,
        PageFont::SourceSerif => 1.374,
        PageFont::Inter => 1.21,
    }
}

/// The colour that `shd` puts behind something.
pub(super) fn shade(node: XmlNode<'_>) -> Option<TextColor> {
    let color = |name| attr(node, name).and_then(color);
    let part = match attr(node, "val")? {
        "nil" => return None,
        "clear" => 0.,
        "solid" => 1.,
        pattern => {
            let digits = pattern.trim_start_matches(|c: char| !c.is_ascii_digit());
            digits.parse::<f32>().unwrap_or(30.) / 100.
        }
    };
    let paper = color("fill");
    if part == 0. {
        return paper;
    }
    let (paper, ink) = (
        paper.map_or([255; 3], TextColor::rgb),
        color("color").map_or([0; 3], TextColor::rgb),
    );
    let mix = |at: usize| (f32::from(ink[at]) * part + f32::from(paper[at]) * (1. - part)) as u8;
    Some(color_of([mix(0), mix(1), mix(2)]))
}

/// Six digits. None for `auto`.
pub(super) fn color(value: &str) -> Option<TextColor> {
    let color = TextColor::read(&format!("#{}", value.trim_start_matches('#')))?;
    Some(color_of(color.rgb()))
}

/// A border of a paragraph, a table or a cell. `Some(None)` where it says that there is none.
pub(super) fn line_of(node: XmlNode<'_>) -> Option<Option<CellLine>> {
    let pattern = match attr(node, "val")? {
        "nil" | "none" => return Some(None),
        "double" | "triple" | "thinThickSmallGap" | "thickThinSmallGap" => Pattern::Double,
        "dotted" => Pattern::Dotted,
        "dashed" | "dashSmallGap" | "dotDash" | "dotDotDash" => Pattern::Dashed,
        _ => Pattern::Solid,
    };
    let eighths = attr(node, "sz").and_then(|size| size.parse::<f32>().ok());
    let mut width = eighths.unwrap_or(4.) / 8.;
    if pattern == Pattern::Double {
        // Word says how thick each of the two is.
        width *= 3.;
    }
    let width = width.clamp(*Weight::POINTS.start(), *Weight::POINTS.end());
    Some(Some(CellLine {
        style: LineStyle {
            weight: Weight::new((width * 100.).round() / 100.)?,
            pattern,
        },
        color: attr(node, "color")
            .and_then(color)
            .filter(|color| *color != TextColor::Black),
    }))
}

/// The heavier of two lines that meet, which Word shows.
pub(super) fn heavier(a: Option<CellLine>, b: Option<CellLine>) -> Option<CellLine> {
    match (a, b) {
        (Some(one), Some(other)) if other.style.width() > one.style.width() => b,
        (None, _) => b,
        _ => a,
    }
}

/// The height of a paragraph with no text, in points.
pub(super) fn empty_height(form: &Form, font: PageFont, size: f32) -> f32 {
    let times = form.line_spacing(font, size).unwrap_or(1.);
    times * size * LINE
}

/// The colour with this value, by its name if it has one.
pub(super) fn color_of(rgb: [u8; 3]) -> TextColor {
    let accent = TextColor::read("accent").filter(|accent| accent.rgb() == rgb);
    accent.unwrap_or(TextColor::from_rgb(rgb))
}
