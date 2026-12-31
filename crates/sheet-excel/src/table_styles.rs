//! The looks that Excel has ready for a table, as it shows them itself. A file says only their
//! names: ten families, each in black and in the six accents of the theme.

use std::collections::BTreeSet;

use ironcalc_base::types::{Color, Theme};
use sheet_format::{Attribute, Look};

/// What a table without colors of its own has there.
pub const USUAL: &str = "TableStyleLight1";

/// A color of the theme and how much lighter or darker it is.
type Shade = (i32, f64);

const LIGHT: i32 = 0;
const DARK: i32 = 1;
const FIRST_ACCENT: i32 = 4;

/// What a part of a table has over the parts before it.
#[derive(Clone, Copy, Default)]
struct Paint {
    fill: Option<Shade>,
    ink: Option<Shade>,
    is_bold: bool,
}

type Line = Option<(&'static str, Shade)>;

/// The lines go between two cells, or around the table.
#[derive(Clone, Copy, Default)]
struct Style {
    whole: Paint,
    band: Paint,
    /// The first and the last column, if the table says that they stand out.
    side: Paint,
    header: Paint,
    total: Paint,
    above: Line,
    under_header: Line,
    rows: Line,
    over_total: Line,
    below: Line,
    /// On the left and on the right.
    around: Line,
    columns: Line,
    beside_side: Line,
    /// Its lines between rows and columns are those of the bands.
    has_lines_of_bands: bool,
}

/// Which parts of a table show, and where they are.
pub struct Table<'a> {
    pub style: &'a str,
    pub rows: u32,
    pub columns: u32,
    pub has_header: bool,
    pub has_total: bool,
    pub has_first: bool,
    pub has_last: bool,
    pub has_row_bands: bool,
    pub has_column_bands: bool,
    /// Its hidden rows, which the bands do not count.
    pub hidden: BTreeSet<u32>,
}

impl Style {
    fn named(name: &str) -> Option<Self> {
        let name = name.strip_prefix("TableStyle")?;
        let (family, number) = name.split_at(name.find(|c: char| c.is_ascii_digit())?);
        let place = number.parse::<i32>().ok().filter(|number| *number > 0)? - 1;
        let nth = place % 7;
        let accent = match nth {
            0 => DARK,
            nth => FIRST_ACCENT + nth - 1,
        };
        let is_black = nth == 0;
        let color = (accent, 0.);
        let shade = |black: Shade, tint: f64| if is_black { black } else { (accent, tint) };
        let (pale, strong) = (shade((LIGHT, -0.15), 0.8), shade((LIGHT, -0.35), 0.6));
        let soft = shade(color, 0.4);
        let (light, dark) = ((LIGHT, 0.), (DARK, 0.));
        let bold = Paint {
            is_bold: true,
            ..Paint::default()
        };
        let filled = |fill: Shade| Paint {
            fill: Some(fill),
            ..Paint::default()
        };
        let solid = |fill: Shade| Paint {
            fill: Some(fill),
            ink: Some(light),
            is_bold: true,
        };
        let thin = |color: Shade| Some(("thin", color));
        let medium = |color: Shade| Some(("medium", color));
        let double = |color: Shade| Some(("double", color));
        let usual = Self {
            side: bold,
            header: bold,
            total: bold,
            ..Self::default()
        };
        Some(match (family, place / 7) {
            ("Light", 0) => Self {
                whole: Paint {
                    ink: Some(shade(dark, -0.25)),
                    ..Paint::default()
                },
                band: filled(pale),
                above: thin(color),
                under_header: thin(color),
                over_total: thin(color),
                below: thin(color),
                ..usual
            },
            ("Light", 1) => Self {
                header: solid(color),
                above: thin(color),
                rows: thin(color),
                over_total: double(color),
                below: thin(color),
                around: thin(color),
                columns: thin(color),
                has_lines_of_bands: true,
                ..usual
            },
            ("Light", 2) => Self {
                band: filled(pale),
                above: thin(color),
                under_header: medium(color),
                rows: thin(color),
                over_total: double(color),
                below: thin(color),
                around: thin(color),
                columns: thin(color),
                ..usual
            },
            ("Medium", 0) => Self {
                band: filled(pale),
                header: solid(color),
                above: thin(soft),
                rows: thin(soft),
                over_total: double(color),
                below: thin(soft),
                around: thin(soft),
                ..usual
            },
            ("Medium", 1) => Self {
                whole: filled(pale),
                band: filled(strong),
                side: solid(color),
                header: solid(color),
                total: solid(color),
                under_header: Some(("thick", light)),
                rows: thin(light),
                over_total: Some(("thick", light)),
                columns: thin(light),
                ..usual
            },
            ("Medium", 2) => {
                let line = thin(dark).filter(|_| is_black);
                Self {
                    band: filled((LIGHT, -0.15)),
                    side: solid(color),
                    header: solid(color),
                    total: Paint::default(),
                    above: medium(dark),
                    under_header: medium(dark),
                    rows: line,
                    over_total: double(dark),
                    below: medium(dark),
                    around: line,
                    columns: line,
                    ..usual
                }
            }
            ("Medium", 3) => Self {
                whole: filled(pale),
                band: filled(strong),
                above: thin(soft),
                rows: thin(soft),
                over_total: medium(color),
                below: thin(soft),
                around: thin(soft),
                columns: thin(soft),
                ..usual
            },
            ("Dark", 0) => {
                let side = shade((DARK, 0.25), -0.25);
                Self {
                    whole: Paint {
                        fill: Some(shade((DARK, 0.45), 0.)),
                        ink: Some(light),
                        ..Paint::default()
                    },
                    band: filled(side),
                    side: Paint {
                        is_bold: true,
                        ..filled(side)
                    },
                    header: solid(dark),
                    total: solid(shade((DARK, 0.15), -0.5)),
                    under_header: medium(light),
                    over_total: medium(light),
                    beside_side: medium(light),
                    ..usual
                }
            }
            // Black, and then the accents in pairs.
            ("Dark", 1) if nth < 4 => {
                let body = FIRST_ACCENT + 2 * (nth - 1);
                let (pale, strong) = match nth {
                    0 => (pale, strong),
                    _ => ((body, 0.8), (body, 0.6)),
                };
                Self {
                    whole: filled(pale),
                    band: filled(strong),
                    header: Paint {
                        fill: Some(if is_black { dark } else { (body + 1, 0.) }),
                        ink: Some(light),
                        is_bold: false,
                    },
                    over_total: double(dark),
                    ..usual
                }
            }
            _ => return None,
        })
    }
}

/// What is behind the names of the columns and behind the bands.
pub fn colors(name: &str, theme: &Theme) -> [Option<String>; 2] {
    let style = Style::named(name).filter(|_| name != USUAL);
    let of = |paint: Paint| paint.fill.map(|(place, tint)| Color::Theme(place, tint));
    let of = |paint| of(paint).map(|color| color.to_rgb(theme).to_lowercase());
    style.map_or([None, None], |style| [of(style.header), of(style.band)])
}

/// What each cell of a table has by its style, row by row: nothing by one that is not Excel's
/// own. The line between two cells is of the one above or on the left.
pub fn looks(table: &Table, theme: &Theme) -> Vec<((u32, u32), Look)> {
    let Some(style) = Style::named(table.style) else {
        return Vec::new();
    };
    let first = 1 + u32::from(table.has_header);
    let last = table.rows - u32::from(table.has_total && table.rows > 1);
    let is_side = |column: u32| {
        (table.has_first && column == 1) || (table.has_last && column == table.columns)
    };
    let of_bands = |line: Line, is_on: bool| line.filter(|_| is_on || !style.has_lines_of_bands);
    let of_cell = |row: u32, column: u32, seen: u32| {
        let (is_header, is_total) = (row < first, row > last);
        let is_band = |is_on: bool, place: u32| is_on && place.is_multiple_of(2);
        let is_inside = !is_header && !is_total;
        let is_band = is_inside
            && (is_band(table.has_row_bands, seen) || is_band(table.has_column_bands, column - 1));
        let parts = [
            (true, style.whole),
            (is_band, style.band),
            (is_side(column), style.side),
            (is_header, style.header),
            (is_total, style.total),
        ];
        let mut look = Look::default();
        let mut set = |attribute: Attribute, value: String| look.set(attribute, &value);
        let color = |(place, tint): Shade| Color::Theme(place, tint).to_rgb(theme).to_lowercase();
        let parts = parts.into_iter().filter(|(is_there, _)| *is_there);
        let all = parts.fold(Paint::default(), |all, (_, part)| Paint {
            fill: part.fill.or(all.fill),
            ink: part.ink.or(all.ink),
            is_bold: part.is_bold || all.is_bold,
        });
        if let Some(fill) = all.fill {
            set(Attribute::Fill, color(fill));
        }
        // Black is what a text is anyway.
        if let Some(ink) = all.ink.map(color).filter(|ink| ink != "#000000") {
            set(Attribute::Color, ink);
        }
        if all.is_bold {
            set(Attribute::Bold, "yes".into());
        }
        let rows = of_bands(style.rows, table.has_row_bands);
        let bottom = match row {
            _ if row == table.rows => style.below,
            _ if is_header => style.under_header.or(rows),
            _ if row == last => style.over_total,
            _ => rows,
        };
        let columns = of_bands(style.columns, table.has_column_bands && is_inside);
        let is_beside = is_side(column) && column == 1 || is_side(column + 1);
        let right = match column {
            _ if column == table.columns => style.around,
            _ => style.beside_side.filter(|_| is_beside).or(columns),
        };
        for (attribute, line) in [
            (Attribute::Top, style.above.filter(|_| row == 1)),
            (Attribute::Left, style.around.filter(|_| column == 1)),
            (Attribute::Bottom, bottom),
            (Attribute::Right, right),
        ] {
            if let Some((kind, shade)) = line {
                set(
                    attribute,
                    match color(shade) {
                        color if color == "#000000" => kind.into(),
                        color => format!("{kind} {color}"),
                    },
                );
            }
        }
        look
    };
    let mut looks = Vec::new();
    // How many rows of the data are seen above.
    let mut seen = 0;
    for row in 1..=table.rows {
        looks.extend((1..=table.columns).map(|column| ((row, column), of_cell(row, column, seen))));
        seen += u32::from(row >= first && !table.hidden.contains(&row));
    }
    looks
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header, a row with a band, one without and the totals of each family, as Excel shows
    /// them.
    #[test]
    fn every_family_has_its_colors() {
        let theme = Theme::default();
        let of = |style: &str| {
            let table = Table {
                style,
                rows: 4,
                columns: 1,
                has_header: true,
                has_total: true,
                has_first: false,
                has_last: false,
                has_row_bands: true,
                has_column_bands: false,
                hidden: BTreeSet::new(),
            };
            let looks = looks(&table, &theme).into_iter();
            let colors = looks.map(|(_, look)| {
                let of = |attribute| look.get(attribute).unwrap_or("-").to_owned();
                format!("{}/{}", of(Attribute::Fill), of(Attribute::Color))
            });
            colors.collect::<Vec<_>>().join(" ")
        };
        for (style, colors) in [
            ("Light1", "-/- #d9d9d9/- -/- -/-"),
            ("Light2", "-/#305697 #d8e2f3/#305697 -/#305697 -/#305697"),
            ("Light9", "#4472c4/#ffffff -/- -/- -/-"),
            ("Light16", "-/- #d8e2f3/- -/- -/-"),
            ("Medium1", "#000000/#ffffff #d9d9d9/- -/- -/-"),
            ("Medium2", "#4472c4/#ffffff #d8e2f3/- -/- -/-"),
            (
                "Medium9",
                "#4472c4/#ffffff #b5c8e8/- #d8e2f3/- #4472c4/#ffffff",
            ),
            ("Medium16", "#4472c4/#ffffff #d9d9d9/- -/- -/-"),
            ("Medium23", "#d8e2f3/- #b5c8e8/- #d8e2f3/- #d8e2f3/-"),
            (
                "Dark1",
                "#000000/#ffffff #404040/#ffffff #737373/#ffffff #262626/#ffffff",
            ),
            (
                "Dark2",
                "#000000/#ffffff #305697/#ffffff #4472c4/#ffffff #203965/#ffffff",
            ),
            ("Dark9", "#ed7d31/#ffffff #b5c8e8/- #d8e2f3/- #d8e2f3/-"),
            ("Dark12", ""),
            ("Medium0", ""),
        ] {
            assert_eq!(of(&format!("TableStyle{style}")), colors, "{style}");
        }
    }
}
