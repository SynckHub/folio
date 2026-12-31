//! The colours of a chart. Their order was computed, not chosen by eye: any two
//! that follow each other, and the last and the first, are told apart by those
//! who do not see red or green, on both papers.
use super::geometry::{COLORS, Change};

type Color = [u8; 3];

const LIGHT: [u32; COLORS] = [
    0x0f7d53, 0x257de0, 0xf47230, 0x00b0c4, 0xd93a4a, 0xf2a600, 0xee7fac, 0x6a4ce2,
];
const DARK: [u32; COLORS] = [
    0x1fa971, 0x338ced, 0xe76624, 0x0fa3b8, 0xe0525f, 0xd28e05, 0xe24d8b, 0x9887ef,
];

/// The paper of a chart and what is written on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub ink: Color,
    pub muted: Color,
    pub border: Color,
    pub paper: Color,
    pub is_dark: bool,
    /// The one of the presentation, which comes first there.
    pub accent: Option<Color>,
}

fn of(color: u32) -> Color {
    let [_, red, green, blue] = color.to_be_bytes();
    [red, green, blue]
}

/// How far one is from the other.
fn apart(a: Color, b: Color) -> u32 {
    let parts = a.iter().zip(b);
    parts.map(|(a, b)| u32::from(a.abs_diff(b)).pow(2)).sum()
}

impl Colors {
    /// Those of a sheet on white paper.
    pub const PAPER: Self = Self {
        ink: crate::pagination::INK,
        muted: crate::pagination::MUTED,
        border: crate::sheets::HAIRLINE,
        paper: [255; 3],
        is_dark: false,
        accent: None,
    };

    fn either(&self, on_light: u32, on_dark: u32) -> Color {
        of(if self.is_dark { on_dark } else { on_light })
    }

    pub fn series(&self, at: usize) -> Color {
        let all = if self.is_dark { DARK } else { LIGHT }.map(of);
        let Some(accent) = self.accent else {
            return all[at];
        };
        if at == 0 {
            return accent;
        }
        // The one that is most like it would be taken for it.
        let like = (0..COLORS).min_by_key(|index| apart(all[*index], accent));
        let mut others = (0..COLORS).filter(|index| Some(*index) != like);
        others.nth(at - 1).map_or(accent, |index| all[index])
    }

    /// What is left when the colours are used up.
    pub fn other(&self) -> Color {
        self.either(0xb4bac2, 0x6b7280)
    }

    pub fn change(&self, change: Change) -> Color {
        match change {
            Change::Up => self.series(0),
            // Up and down are never of one colour.
            Change::Down => self.either(LIGHT[2], DARK[2]),
            Change::Total => self.either(0x3f4a5a, 0xb4bcc6),
        }
    }

    /// A colour with so much of it on the paper.
    pub(super) fn on_paper(&self, color: Color, part: f32) -> Color {
        std::array::from_fn(|at| {
            let (own, paper) = (f32::from(color[at]), f32::from(self.paper[at]));
            (own * part + paper * (1. - part)).round() as u8
        })
    }
}

/// White or black, whichever is read on this colour.
pub fn text_on(color: Color) -> Color {
    let [red, green, blue] = color.map(|part| (f32::from(part) / 255.).powf(2.2));
    let light = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    if light > 0.3 { [0x11; 3] } else { [0xff; 3] }
}
