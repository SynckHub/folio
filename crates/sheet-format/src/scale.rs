//! What numbers show from the lowest to the highest: a colour, a bar or a sign.
use crate::look::color;

#[derive(Clone, Debug, PartialEq)]
pub enum Scale {
    Colors(ColorScale),
    Bar(Bar),
    Icons(Icons),
}

/// Two or three colours from the lowest to the highest.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorScale {
    /// Each with its place, if it has one of its own.
    pub colors: Vec<(String, Option<ScalePlace>)>,
}

/// A bar behind a number, as long as the number is high.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub color: String,
    /// Where it is empty and where it is full. Without them it starts at zero and
    /// the highest number fills it.
    pub ends: [Option<ScalePlace>; 2],
}

/// A sign before a number.
#[derive(Clone, Debug, PartialEq)]
pub struct Icons {
    pub set: IconSet,
    /// Where each sign after the first one starts.
    pub from: Vec<ScalePlace>,
    /// The highest number is the worst one.
    pub is_reversed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSet {
    Arrows,
    Lights,
    Marks,
    Triangles,
    Flags,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Up,
    AngleUp,
    Right,
    AngleDown,
    Down,
    TriangleUp,
    Flat,
    TriangleDown,
    Circle,
    Check,
    Exclamation,
    Cross,
    Flag,
}

impl Icon {
    /// The forms of an icon in a square of 1 by 1.
    pub fn forms(self) -> Vec<Vec<(f32, f32)>> {
        let turned = |turn: f32| {
            let (sin, cos) = turn.to_radians().sin_cos();
            let up = [
                (0.5, 0.04),
                (0.94, 0.5),
                (0.65, 0.5),
                (0.65, 0.96),
                (0.35, 0.96),
                (0.35, 0.5),
                (0.06, 0.5),
            ];
            let points = up.map(|(x, y)| {
                let (x, y) = (x - 0.5, y - 0.5);
                (0.5 + x * cos - y * sin, 0.5 + x * sin + y * cos)
            });
            vec![points.to_vec()]
        };
        let rect = |left: f32, top: f32, right: f32, bottom: f32| {
            vec![(left, top), (right, top), (right, bottom), (left, bottom)]
        };
        match self {
            Icon::Up => turned(0.),
            Icon::AngleUp => turned(45.),
            Icon::Right => turned(90.),
            Icon::AngleDown => turned(135.),
            Icon::Down => turned(180.),
            Icon::TriangleUp => vec![vec![(0.5, 0.12), (0.96, 0.88), (0.04, 0.88)]],
            Icon::TriangleDown => vec![vec![(0.04, 0.12), (0.96, 0.12), (0.5, 0.88)]],
            Icon::Flat => vec![rect(0.08, 0.38, 0.92, 0.62)],
            Icon::Circle => {
                let points = (0..32).map(|step| {
                    let (sin, cos) = (step as f32 / 32. * std::f32::consts::TAU).sin_cos();
                    (0.5 + 0.44 * cos, 0.5 + 0.44 * sin)
                });
                vec![points.collect()]
            }
            Icon::Check => vec![vec![
                (0.06, 0.55),
                (0.2, 0.41),
                (0.39, 0.6),
                (0.8, 0.16),
                (0.94, 0.3),
                (0.4, 0.88),
            ]],
            Icon::Exclamation => vec![rect(0.4, 0.06, 0.6, 0.64), rect(0.4, 0.76, 0.6, 0.95)],
            Icon::Cross => vec![vec![
                (0.26, 0.12),
                (0.5, 0.36),
                (0.74, 0.12),
                (0.88, 0.26),
                (0.64, 0.5),
                (0.88, 0.74),
                (0.74, 0.88),
                (0.5, 0.64),
                (0.26, 0.88),
                (0.12, 0.74),
                (0.36, 0.5),
                (0.12, 0.26),
            ]],
            Icon::Flag => vec![
                rect(0.16, 0.05, 0.27, 0.96),
                vec![(0.27, 0.08), (0.92, 0.33), (0.27, 0.6)],
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScalePlace {
    Value(f64),
    /// Of the way from the lowest to the highest, where 1 is all of it.
    Part(f64),
}

impl ScalePlace {
    fn parse(word: &str) -> Option<Self> {
        let number = |text: &str| text.parse::<f64>().ok().filter(|n| n.is_finite());
        Some(match word.strip_suffix('%') {
            Some(part) => Self::Part(number(part)? / 100.),
            None => Self::Value(number(word)?),
        })
    }

    fn write(self) -> String {
        match self {
            Self::Value(value) => value.to_string(),
            // `7%` is not a whole number of hundredths for a computer.
            Self::Part(part) => format!("{}%", (part * 1e12).round() / 1e10),
        }
    }

    /// Its number among others.
    pub fn number(self, lowest: f64, highest: f64) -> f64 {
        match self {
            Self::Value(value) => value,
            Self::Part(part) => lowest + (highest - lowest) * part,
        }
    }
}

impl Scale {
    pub fn parse(text: &str) -> Option<Self> {
        let mut words = text.split_whitespace();
        let first = words.next()?;
        if first == "bar" {
            let color = color(words.next()?)?;
            let end = |word: &str| match word {
                "auto" => Some(None),
                word => ScalePlace::parse(word).map(Some),
            };
            let ends = match (words.next(), words.next(), words.next()) {
                (None, ..) => [None; 2],
                (Some(from), Some(to), None) => [end(from)?, end(to)?],
                _ => return None,
            };
            return Some(Self::Bar(Bar { color, ends }));
        }
        if let Some(set) = IconSet::ALL.iter().find(|set| set.name() == first) {
            let mut words: Vec<&str> = words.collect();
            let is_reversed = words.last() == Some(&"reversed");
            words.truncate(words.len() - usize::from(is_reversed));
            let from = words.into_iter().map(ScalePlace::parse);
            let icons = Icons {
                set: *set,
                from: from.collect::<Option<_>>()?,
                is_reversed,
            };
            return icons.icons().map(|_| Self::Icons(icons));
        }
        ColorScale::parse(text).map(Self::Colors)
    }

    pub fn write(&self) -> String {
        match self {
            Self::Colors(scale) => scale.write(),
            Self::Bar(Bar { color, ends }) => match ends {
                [None, None] => format!("bar {color}"),
                ends => {
                    let end = |end: ScalePlace| end.write();
                    let [from, to] = ends.map(|place| place.map_or("auto".into(), end));
                    format!("bar {color} {from} {to}")
                }
            },
            Self::Icons(icons) => {
                let mut words = vec![icons.set.name().to_owned()];
                words.extend(icons.from.iter().map(|place| place.write()));
                if icons.is_reversed {
                    words.push("reversed".into());
                }
                words.join(" ")
            }
        }
    }
}

impl IconSet {
    pub const ALL: [Self; 5] = [
        Self::Arrows,
        Self::Lights,
        Self::Marks,
        Self::Triangles,
        Self::Flags,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Arrows => "arrows",
            Self::Lights => "lights",
            Self::Marks => "marks",
            Self::Triangles => "triangles",
            Self::Flags => "flags",
        }
    }
}

impl Icons {
    /// Its signs from the lowest to the highest, with their colours, if there is
    /// such a set with that many.
    pub fn icons(&self) -> Option<Vec<(Icon, &'static str)>> {
        const RED: &str = "#dd4b39";
        const YELLOW: &str = "#f2b01e";
        const GREEN: &str = "#3da35d";
        const BLACK: &str = "#4a4a4a";
        let count = match self.from.len() {
            0 => 3,
            places => places + 1,
        };
        let mut icons = match (self.set, count) {
            (IconSet::Arrows, 3) => {
                vec![(Icon::Down, RED), (Icon::Right, YELLOW), (Icon::Up, GREEN)]
            }
            (IconSet::Arrows, 4) => vec![
                (Icon::Down, RED),
                (Icon::AngleDown, YELLOW),
                (Icon::AngleUp, YELLOW),
                (Icon::Up, GREEN),
            ],
            (IconSet::Arrows, 5) => vec![
                (Icon::Down, RED),
                (Icon::AngleDown, YELLOW),
                (Icon::Right, YELLOW),
                (Icon::AngleUp, YELLOW),
                (Icon::Up, GREEN),
            ],
            (IconSet::Lights, 3) => [RED, YELLOW, GREEN].map(|c| (Icon::Circle, c)).into(),
            (IconSet::Lights, 4) => [BLACK, RED, YELLOW, GREEN]
                .map(|color| (Icon::Circle, color))
                .into(),
            (IconSet::Flags, 3) => [RED, YELLOW, GREEN].map(|c| (Icon::Flag, c)).into(),
            (IconSet::Marks, 3) => vec![
                (Icon::Cross, RED),
                (Icon::Exclamation, YELLOW),
                (Icon::Check, GREEN),
            ],
            (IconSet::Triangles, 3) => vec![
                (Icon::TriangleDown, RED),
                (Icon::Flat, YELLOW),
                (Icon::TriangleUp, GREEN),
            ],
            _ => return None,
        };
        if self.is_reversed {
            icons.reverse();
        }
        Some(icons)
    }

    /// Where the signs after the first one start, also if nothing says it.
    pub fn places(&self) -> Vec<ScalePlace> {
        match &self.from[..] {
            [] => vec![ScalePlace::Part(0.33), ScalePlace::Part(0.67)],
            from => from.to_vec(),
        }
    }
}

impl ColorScale {
    fn parse(text: &str) -> Option<Self> {
        let mut colors: Vec<(String, Option<ScalePlace>)> = Vec::new();
        for word in text.split_whitespace() {
            if let Some(color) = color(word) {
                colors.push((color, None));
                continue;
            }
            let place = ScalePlace::parse(word)?;
            let (_, there) = colors.last_mut()?;
            if there.replace(place).is_some() {
                return None;
            }
        }
        (2..=3).contains(&colors.len()).then_some(Self { colors })
    }

    fn write(&self) -> String {
        let colors = self.colors.iter().map(|(color, place)| match place {
            None => color.clone(),
            Some(place) => format!("{color} {}", place.write()),
        });
        colors.collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::Scale;

    #[test]
    fn bars_and_signs_are_read_and_written() {
        for (text, written) in [
            ("bar  #5B9", "bar #55bb99"),
            ("bar red 0 100%", "bar #c62828 0 100%"),
            ("bar red auto 1.5", "bar #c62828 auto 1.5"),
            ("arrows", "arrows"),
            (
                "arrows 20% 40% 60% 80% reversed",
                "arrows 20% 40% 60% 80% reversed",
            ),
            ("lights 10 20 30", "lights 10 20 30"),
        ] {
            let scale = Scale::parse(text).expect(text);
            assert_eq!(scale.write(), written);
            assert_eq!(Scale::parse(written), Some(scale));
        }
        for wrong in [
            "bar",
            "bar red 1",
            "flags 1",
            "flags 1 2 3",
            "arrows red",
            "stars",
            "bar red 0 1 2",
        ] {
            assert_eq!(Scale::parse(wrong), None, "{wrong}");
        }
    }
}
