//! The lines that somebody puts over all slides, to line things up with them.

use std::fmt;

/// Where they are, in squares.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guides {
    /// From the left side of the slide, for those that go from top to bottom.
    pub upright: Vec<f64>,
    /// From the top of the slide, for those that go from left to right.
    pub level: Vec<f64>,
}

impl Guides {
    /// Reads `x4,x8,y4.5`, or `none`.
    pub fn read(value: &str) -> Option<Self> {
        let mut guides = Self::default();
        if value == "none" {
            return Some(guides);
        }
        for part in value.split(',') {
            let part = part.trim();
            let (lines, at) = match part.strip_prefix('x') {
                Some(at) => (&mut guides.upright, at),
                None => (&mut guides.level, part.strip_prefix('y')?),
            };
            let at: f64 = at.parse().ok()?;
            if !(0. ..=16.).contains(&at) {
                return None;
            }
            lines.push(at);
        }
        Some(guides)
    }

    /// The two that go through the middle, which are there while nobody put any.
    pub fn usual(height: f64) -> Self {
        Self {
            upright: vec![8.],
            level: vec![height / 2.],
        }
    }
}

impl fmt::Display for Guides {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let round = |at: &f64| (at * 100.).round() / 100.;
        let upright = self.upright.iter().map(|at| format!("x{}", round(at)));
        let level = self.level.iter().map(|at| format!("y{}", round(at)));
        let all: Vec<_> = upright.chain(level).collect();
        match all.is_empty() {
            true => f.write_str("none"),
            false => f.write_str(&all.join(",")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guides_are_read_and_written() {
        for value in ["none", "x8,y4.5", "x2,x14,y1.25", "y3"] {
            assert_eq!(Guides::read(value).unwrap().to_string(), value);
        }
        for value in ["", "8", "x", "x17", "z2", "x-1", "x2,,y1", "xNaN"] {
            assert_eq!(Guides::read(value), None, "{value}");
        }
    }
}
