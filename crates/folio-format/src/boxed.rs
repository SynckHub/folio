//! `::: box`: lines of the text in a box, up to the `:::` below them.

use crate::{CellLine, Kind, Measure, Node, TextColor};
use std::ops::Range;

/// How a box looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxLook {
    pub fill: Option<TextColor>,
    pub border: Option<CellLine>,
    /// How round its corners are, in points.
    pub corner: f32,
    /// The room above and below its lines, and at their sides, in points.
    pub padding: [f32; 2],
}

/// What is behind the lines of code.
const CODE: TextColor = TextColor::Rgb([0xf3, 0xf5, 0xf7]);

/// The room in a box that says nothing about it.
const PADDING: f32 = 8.;
/// The line around one that has no colour of its own either.
const BORDER: &str = "thin grey";

impl BoxLook {
    /// That of code, whose first and last line are its edges as those of a box are.
    pub const CODE: Self = Self {
        fill: Some(CODE),
        border: None,
        corner: 0.,
        padding: [PADDING; 2],
    };

    /// `node` is the line that starts the box.
    pub fn of(node: Node<'_>) -> Self {
        let words = node.apart();
        let value = |name: &str| {
            let word = words.iter().find(|word| word.name == name)?;
            word.value.as_deref()
        };
        let fill = value("fill").and_then(TextColor::read);
        let border = match value("border") {
            Some(border) => CellLine::read(border).flatten(),
            // Something has to show that it is a box.
            None if fill.is_none() => CellLine::read(BORDER).flatten(),
            None => None,
        };
        let padding = value("padding").and_then(read_padding);
        Self {
            fill,
            border,
            corner: value("corner")
                .and_then(|corner| corner.parse().ok())
                .unwrap_or_default(),
            padding: padding.map_or([PADDING; 2], |padding| padding.map(Measure::value)),
        }
    }

    /// The line that starts a box with this look.
    pub fn head(&self) -> String {
        let mut words = Vec::new();
        if let Some(fill) = self.fill {
            words.push(crate::write_word("fill", &fill.to_string()));
        }
        let border = CellLine::write(self.border);
        let usual = if self.fill.is_none() { BORDER } else { "none" };
        if border != usual {
            words.push(crate::write_word("border", &border));
        }
        if self.corner > 0. {
            words.push(format!("corner={}", Measure::of_tenths(self.corner)));
        }
        let [up, side] = self.padding.map(Measure::of_tenths);
        if [up, side] != [Measure::of_tenths(PADDING); 2] {
            words.push(match up == side {
                true => format!("padding={up}"),
                false => format!("padding={up},{side}"),
            });
        }
        match words.is_empty() {
            true => "::: box".into(),
            false => format!("::: box {{{}}}", words.join(" ")),
        }
    }
}

/// Points above and below, and at the sides if there is a second number.
pub(crate) fn read_padding(value: &str) -> Option<[Measure; 2]> {
    let (up, side) = value.split_once(',').unwrap_or((value, value));
    let read = |text| Measure::read_points(text, &crate::line::PADDING);
    Some([read(up)?, read(side)?])
}

/// The lines that a box holds, with the two around them.
#[derive(Clone, Copy, Debug)]
pub struct Boxed<'a> {
    pub start: Node<'a>,
    pub end: Node<'a>,
}

impl Boxed<'_> {
    /// With the two lines that say so.
    pub fn span(&self) -> Range<usize> {
        self.start.span().start..self.end.span().end
    }

    pub fn look(&self) -> BoxLook {
        BoxLook::of(self.start)
    }
}

/// The word after `:::` of a line that starts a box, with where what follows it starts.
pub(crate) fn read(rest: &str) -> Option<usize> {
    let word = rest.trim_start_matches([' ', '\t']);
    let after = word.strip_prefix("box")?;
    let is_word = word.len() < rest.len() && (after.is_empty() || after.starts_with([' ', '\t']));
    is_word.then(|| rest.len() - after.len())
}

/// Whether a line of a document starts or ends lines that belong together.
pub fn is_fence(kind: Kind) -> bool {
    matches!(kind, Kind::Repeat | Kind::Box | Kind::BlockEnd)
}

/// The first line of code, and the last one if there is one that ends it.
pub fn code_edges(code: Node<'_>) -> (Range<usize>, Option<Range<usize>>) {
    let span = code.span();
    let first = code
        .text()
        .find('\n')
        .map_or(span.end, |at| span.start + at + 1);
    let last = code.children().last();
    let last = last.filter(|node| node.kind() == Kind::Markup && node.span().start >= first);
    (span.start..first, last.map(|node| node.span()))
}

/// A line of code without the room that its first line has before it, as in an item.
pub fn code_in_item<'a>(code: Node<'_>, line: &'a str) -> &'a str {
    let step = |column: usize, byte| match byte {
        b' ' => Some(column + 1),
        b'\t' => Some(column + 4 - column % 4),
        _ => None,
    };
    let mut width = 0;
    for byte in code.text().bytes() {
        let Some(next) = step(width, byte) else { break };
        width = next;
    }
    let mut column = 0;
    for (at, byte) in line.bytes().enumerate() {
        match step(column, byte) {
            Some(next) if column < width => column = next,
            _ => return &line[at..],
        }
    }
    ""
}
