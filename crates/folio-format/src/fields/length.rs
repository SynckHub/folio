use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LengthUnit {
    Centimeters,
    Inches,
}

/// A length as people write it: `2.5 cm` or `1 in`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct Length {
    value: f32,
    unit: LengthUnit,
}

impl Length {
    fn new(value: f32, unit: LengthUnit) -> Self {
        // To the tenth of a millimetre, or the thousandth of an inch.
        let steps = match unit {
            LengthUnit::Centimeters => 100.,
            LengthUnit::Inches => 1000.,
        };
        let value = (value * steps).round() / steps;
        Self { value, unit }
    }

    pub fn from_points(points: f32, unit: LengthUnit) -> Self {
        Self::new(points / points_in(unit), unit)
    }

    pub fn unit(self) -> LengthUnit {
        self.unit
    }

    pub fn points(self) -> f32 {
        self.value * points_in(self.unit)
    }

    /// Reads `2.5 cm`, `25 mm`, `2,5cm`, `1 in` and `1"`, and a number alone in
    /// `unit` when there is one.
    pub fn read(text: &str, unit: Option<LengthUnit>) -> Option<Self> {
        use LengthUnit::*;
        let text = text.trim().to_lowercase().replace(',', ".");
        let (number, factor, unit) = [
            ("mm", 0.1, Centimeters),
            ("cm", 1., Centimeters),
            ("in", 1., Inches),
            ("\"", 1., Inches),
            ("″", 1., Inches),
        ]
        .into_iter()
        .find_map(|(name, factor, unit)| Some((text.strip_suffix(name)?, factor, unit)))
        .or_else(|| Some((text.as_str(), 1., unit?)))?;
        let value: f32 = number.trim().parse().ok()?;
        (value.is_finite() && value >= 0.).then(|| Self::new(value * factor, unit))
    }
}

fn points_in(unit: LengthUnit) -> f32 {
    match unit {
        LengthUnit::Centimeters => 72. / 2.54,
        LengthUnit::Inches => 72.,
    }
}

impl fmt::Display for Length {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unit = match self.unit {
            LengthUnit::Centimeters => "cm",
            LengthUnit::Inches => "in",
        };
        write!(f, "{} {unit}", self.value)
    }
}

impl From<Length> for String {
    fn from(length: Length) -> Self {
        length.to_string()
    }
}

impl TryFrom<String> for Length {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::read(&text, None).ok_or("a length such as 2.5 cm or 1 in")
    }
}

#[cfg(test)]
mod tests {
    use super::{LengthUnit::*, *};

    #[test]
    fn lengths_read_as_people_write_them() {
        for (text, unit, expected) in [
            ("2.5 cm", None, Some("2.5 cm")),
            (" 2,5CM ", None, Some("2.5 cm")),
            ("25 mm", None, Some("2.5 cm")),
            ("1 in", None, Some("1 in")),
            ("0.75\"", None, Some("0.75 in")),
            ("3", Some(Centimeters), Some("3 cm")),
            ("1.25", Some(Inches), Some("1.25 in")),
            ("2 cm", Some(Inches), Some("2 cm")),
            ("3", None, None),
            ("-1 cm", None, None),
            ("NaN cm", None, None),
            ("inf in", None, None),
            ("wide", Some(Centimeters), None),
            ("", Some(Centimeters), None),
        ] {
            let read = Length::read(text, unit).map(|length| length.to_string());
            assert_eq!(read.as_deref(), expected, "{text}");
        }
        assert_eq!(Length::read("1 in", None).unwrap().points(), 72.);
        assert!((Length::read("2.54 cm", None).unwrap().points() - 72.).abs() < 0.001);
        assert_eq!(Length::from_points(90., Inches).to_string(), "1.25 in");
    }
}
