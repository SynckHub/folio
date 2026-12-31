//! Conditional formatting and limits on what is typed, from Excel and back.
//! Excel has a kind of rule for each question: here they are all a formula.

use ironcalc::import::Limit;
use ironcalc_base::{
    Model,
    cf_types::{
        CfRule, Cfvo, ColorScaleThreshold, ConditionalFormatting, IconThreshold, PeriodType,
        TextOperator, ValueOperator, icon_set_icons,
    },
    types::{Color as Paint, Dxf, DxfFont, NumFmt, Style, Worksheet},
};
use sheet_core::{
    Among, Ask, Period, Piece, Usual, formula_at, look_of, pieces, plain_style, quote,
    style_of as style_of_look,
};
use sheet_format::{
    Area, Attribute, Bar, Cells, ColorScale, DATE_FORMAT, IconSet, Icons, Input, Look, MAX_COLUMNS,
    MAX_ROWS, Scale, ScalePlace, is_with_condition,
};

/// What Excel paints a link with, of any year.
pub(crate) const LINK_COLORS: [&str; 3] = ["#0563c1", "#0000ff", "#467886"];

/// A rule of Excel as we have them.
pub(crate) struct Condition {
    pub areas: Vec<Area>,
    pub look: Look,
    /// For the cell `first`. A scale has none.
    pub when: Option<String>,
    pub first: Cells,
    stops: bool,
}

/// What is not here, or not quite: the cells of each.
#[derive(Default)]
pub(crate) struct Left {
    pub bars: Vec<String>,
    pub icons: Vec<String>,
    pub conditions: Vec<String>,
    pub limits: Vec<String>,
}

/// An area that ends with the sheet, or with the grid.
fn area_of(
    (row, column, last_row, last_column): (i32, i32, i32, i32),
    grid: Cells,
) -> Option<Area> {
    let cells = Cells {
        row: row as u32,
        column: column as u32,
        last_row: last_row as u32,
        last_column: last_column as u32,
    };
    if (cells.row, cells.last_row) == (1, MAX_ROWS) && cells.last_column < MAX_COLUMNS {
        let (first, last) = (cells.column, cells.last_column);
        return Some(Area::Columns { first, last });
    }
    if (cells.column, cells.last_column) == (1, MAX_COLUMNS) && cells.last_row < MAX_ROWS {
        let (first, last) = (cells.row, cells.last_row);
        return Some(Area::Rows { first, last });
    }
    Some(Area::Cells(cells.common(&grid)?))
}

/// `$A$1:$A$9`
fn fixed(area: &Area) -> String {
    let side = |column: Option<u32>, row: Option<u32>| {
        let column = column.map(|column| format!("${}", sheet_format::column_name(column)));
        let row = row.map(|row| format!("${row}"));
        format!("{}{}", column.unwrap_or_default(), row.unwrap_or_default())
    };
    let (first, last) = match *area {
        Area::Cells(cells) => (
            side(Some(cells.column), Some(cells.row)),
            side(Some(cells.last_column), Some(cells.last_row)),
        ),
        Area::Columns { first, last } => (side(Some(first), None), side(Some(last), None)),
        Area::Rows { first, last } => (side(None, Some(first)), side(None, Some(last))),
    };
    format!("{first}:{last}")
}

/// A formula of the file without the marks that Excel puts on newer functions.
fn plain(formula: &str) -> String {
    let formula = formula.trim().trim_start_matches('=');
    let formula = formula.replace(['\n', '\r', '\t'], " ");
    ["_xlfn._xlws.", "_xlfn.", "_xludf."]
        .iter()
        .fold(formula, |text, mark| text.replace(mark, ""))
}

/// Between brackets where it is compared and compares by itself.
fn compared(formula: &str) -> String {
    let formula = plain(formula);
    let compares = pieces(&formula)
        .iter()
        .any(|piece| matches!(piece, Piece::Other(text) if text.contains(['=', '<', '>'])));
    if compares && !formula.starts_with('"') {
        format!("({formula})")
    } else {
        formula
    }
}

fn period(period: &PeriodType) -> Option<Period> {
    Some(match period {
        PeriodType::Between | PeriodType::NotBetween => return None,
        PeriodType::Yesterday => Period::Yesterday,
        PeriodType::Today => Period::Today,
        PeriodType::Tomorrow => Period::Tomorrow,
        PeriodType::Last7Days => Period::Last7Days,
        PeriodType::Next7Days => Period::Next7Days,
        PeriodType::LastWeek => Period::LastWeek,
        PeriodType::ThisWeek => Period::ThisWeek,
        PeriodType::NextWeek => Period::NextWeek,
        PeriodType::LastMonth => Period::LastMonth,
        PeriodType::ThisMonth => Period::ThisMonth,
        PeriodType::NextMonth => Period::NextMonth,
        PeriodType::LastYear => Period::LastYear,
        PeriodType::ThisYear => Period::ThisYear,
        PeriodType::NextYear => Period::NextYear,
    })
}

/// The formula that says what a rule of Excel asks about a cell.
fn when(rule: &CfRule, cell: &str, areas: &[Area]) -> Option<String> {
    let among = Among {
        cell: cell.into(),
        all: areas.iter().map(fixed).collect(),
    };
    let (mut first, mut second) = (String::new(), String::new());
    let extreme = |ask: Ask, part: Ask, percent: bool| if percent { part } else { ask };
    let ask = match rule {
        CfRule::CellIs {
            operator,
            formula,
            formula2,
            ..
        } => {
            first = compared(formula);
            second = formula2.as_deref().map(compared).unwrap_or_default();
            match operator {
                ValueOperator::Between | ValueOperator::NotBetween if second.is_empty() => {
                    return None;
                }
                ValueOperator::Between => Ask::Between,
                ValueOperator::NotBetween => Ask::NotBetween,
                ValueOperator::Equal => Ask::Equal,
                ValueOperator::NotEqual => Ask::NotEqual,
                ValueOperator::GreaterThan => Ask::Greater,
                ValueOperator::GreaterThanOrEqual => Ask::AtLeast,
                ValueOperator::LessThan => Ask::Less,
                ValueOperator::LessThanOrEqual => Ask::AtMost,
            }
        }
        CfRule::Formula { formula, .. } => return Some(plain(formula)),
        CfRule::Text {
            operator, value, ..
        } => {
            first.clone_from(value);
            match operator {
                TextOperator::Contains => Ask::Contains,
                TextOperator::DoesNotContain => Ask::NotContains,
                TextOperator::BeginsWith => Ask::Begins,
                TextOperator::EndsWith => Ask::Ends,
                TextOperator::Equals => {
                    first = format!("\"{}\"", value.replace('"', "\"\""));
                    Ask::Equal
                }
            }
        }
        CfRule::TimePeriod { time_period, .. } => Ask::During(period(time_period)?),
        CfRule::DuplicateValues { .. } => Ask::Repeated,
        CfRule::UniqueValues { .. } => Ask::Once,
        CfRule::Blanks { .. } => return Some(format!("TRIM({cell})=\"\"")),
        CfRule::NotBlanks { .. } => return Some(format!("TRIM({cell})<>\"\"")),
        CfRule::Errors { .. } => Ask::Error,
        CfRule::NoErrors { .. } => return Some(format!("NOT(ISERROR({cell}))")),
        CfRule::AboveAverage { .. } => Ask::AboveAverage,
        CfRule::BelowAverage { .. } => Ask::BelowAverage,
        CfRule::Top10 { rank, percent, .. } => {
            first = rank.to_string();
            extreme(Ask::Highest, Ask::HighestPart, *percent)
        }
        CfRule::Bottom10 { rank, percent, .. } => {
            first = rank.to_string();
            extreme(Ask::Lowest, Ask::LowestPart, *percent)
        }
        CfRule::ColorScale { .. }
        | CfRule::DataBar { .. }
        | CfRule::IconSet { .. }
        | CfRule::IconRating { .. } => return None,
    };
    Some(ask.formula(&among, [&first, &second]))
}

/// The look that a rule gives, and whether those under it do not count.
fn style_of(rule: &CfRule) -> Option<(u32, bool)> {
    match rule {
        CfRule::CellIs {
            dxf_id,
            stop_if_true,
            ..
        }
        | CfRule::Formula {
            dxf_id,
            stop_if_true,
            ..
        }
        | CfRule::Text {
            dxf_id,
            stop_if_true,
            ..
        }
        | CfRule::TimePeriod {
            dxf_id,
            stop_if_true,
            ..
        }
        | CfRule::DuplicateValues {
            dxf_id,
            stop_if_true,
        }
        | CfRule::UniqueValues {
            dxf_id,
            stop_if_true,
        }
        | CfRule::Blanks {
            dxf_id,
            stop_if_true,
        }
        | CfRule::NotBlanks {
            dxf_id,
            stop_if_true,
        }
        | CfRule::Errors {
            dxf_id,
            stop_if_true,
        }
        | CfRule::NoErrors {
            dxf_id,
            stop_if_true,
        }
        | CfRule::AboveAverage {
            dxf_id,
            stop_if_true,
        }
        | CfRule::BelowAverage {
            dxf_id,
            stop_if_true,
        }
        | CfRule::Top10 {
            dxf_id,
            stop_if_true,
            ..
        }
        | CfRule::Bottom10 {
            dxf_id,
            stop_if_true,
            ..
        } => Some((*dxf_id, *stop_if_true)),
        _ => None,
    }
}

/// What a differential style of a file says.
pub(crate) fn look(model: &Model, dxf: u32, usual: &Style) -> Look {
    let Some(dxf) = model.workbook.styles.dxfs.get(dxf as usize) else {
        return Look::default();
    };
    let theme = model.get_theme();
    let all = look_of(&dxf.apply_to(usual), usual, &theme);
    let mut look = Look::default();
    for (attribute, value) in all.iter().filter(|(word, _)| is_with_condition(*word)) {
        look.set(attribute, value);
    }
    // The usual does not go without saying over the look of a cell.
    if let Some(font) = &dxf.font {
        if font.color.is_some() {
            look.set(Attribute::Color, &font.color.to_rgb(&theme));
        }
        for (attribute, value) in [
            (Attribute::Bold, font.b),
            (Attribute::Italic, font.i),
            (Attribute::Underline, font.u),
            (Attribute::Strike, font.strike),
        ] {
            if value == Some(false) {
                look.set(attribute, "no");
            }
        }
    }
    look
}

/// The colours in our words, and whether they are not quite the same.
/// What Excel calls the icons of a set.
fn icon_set_name(set: IconSet, count: usize) -> &'static str {
    match (set, count) {
        (IconSet::Arrows, 4) => "4Arrows",
        (IconSet::Arrows, 5) => "5Arrows",
        (IconSet::Arrows, _) => "3Arrows",
        (IconSet::Lights, 4) => "4TrafficLights",
        (IconSet::Lights, _) => "3TrafficLights1",
        (IconSet::Marks, _) => "3Symbols",
        (IconSet::Triangles, _) => "3Triangles",
        (IconSet::Flags, _) => "3Flags",
    }
}

/// Where something starts, and whether that is only near it.
fn place(cfvo: &Cfvo) -> (Option<ScalePlace>, bool) {
    match cfvo {
        Cfvo::Min => (Some(ScalePlace::Part(0.)), false),
        Cfvo::Max => (Some(ScalePlace::Part(1.)), false),
        Cfvo::Number(value) => (Some(ScalePlace::Value(*value)), false),
        Cfvo::Percent(part) => (Some(ScalePlace::Part(part / 100.)), false),
        Cfvo::Percentile(part) => (
            Some(ScalePlace::Part(part / 100.)),
            ![0., 100.].contains(part),
        ),
        Cfvo::Formula(formula) => {
            let number = plain(formula).parse().ok().filter(|n: &f64| n.is_finite());
            (number.map(ScalePlace::Value), number.is_none())
        }
    }
}

/// A bar or icons as we have them, and whether something of them is another way.
fn bar_or_icons(model: &Model, rule: &CfRule) -> Option<(Scale, bool)> {
    match rule {
        CfRule::DataBar {
            min,
            max,
            positive_color,
            show_value,
            ..
        } => {
            let theme = model.get_theme();
            let ends = [min, max].map(|end| end.as_ref().map_or((None, false), place));
            let bar = Bar {
                color: positive_color.to_rgb(&theme).to_lowercase(),
                ends: ends.map(|(end, _)| end),
            };
            let is_approximate = !show_value || ends.iter().any(|(_, is_near)| *is_near);
            Some((Scale::Bar(bar), is_approximate))
        }
        CfRule::IconSet {
            thresholds,
            show_value,
        } => {
            let count = thresholds.len();
            let signs: Vec<_> = thresholds.iter().map(|one| &one.icon).collect();
            // Those of other colours, or of a mix, are the ones that are nearest.
            let found = IconSet::ALL.iter().find_map(|set| {
                let name = icon_set_name(*set, count);
                let mut own = icon_set_icons(name).filter(|own| own.len() == count)?;
                let is_same = |own: &[(ironcalc_base::cf_types::Icon, Paint)]| {
                    own.iter().map(|(icon, _)| icon).eq(signs.iter().copied())
                };
                let is_exact = |own: &[(ironcalc_base::cf_types::Icon, Paint)]| {
                    let colors = thresholds.iter().map(|one| &one.color);
                    own.iter().map(|(_, color)| color).eq(colors)
                };
                let (one, last) = (own.first()?.1.clone(), &thresholds.last()?.color);
                // All of the same form are known by their colours.
                if is_same(&own) && (is_exact(&own) || one != *last) {
                    return Some((*set, false, !is_exact(&own)));
                }
                own.reverse();
                is_same(&own).then(|| (*set, true, !is_exact(&own)))
            });
            let (set, is_reversed, is_other) = found?;
            let from: Vec<_> = thresholds
                .iter()
                .skip(1)
                .map(|one| place(&one.cfvo))
                .collect();
            let is_near = is_other
                || !show_value
                || from.iter().any(|(_, is_near)| *is_near)
                || thresholds.iter().skip(1).any(|one| !one.is_strict);
            let mut icons = Icons {
                set,
                from: from
                    .into_iter()
                    .map(|(place, _)| place)
                    .collect::<Option<_>>()?,
                is_reversed,
            };
            // As they are when nothing says it.
            if icons.from == [ScalePlace::Part(0.33), ScalePlace::Part(0.67)] {
                icons.from.clear();
            }
            Some((Scale::Icons(icons), is_near))
        }
        _ => None,
    }
}

fn scale(model: &Model, thresholds: &[ColorScaleThreshold]) -> Option<(Scale, bool)> {
    let theme = model.get_theme();
    let mut is_approximate = false;
    let mut colors = Vec::new();
    for (index, ColorScaleThreshold { cfvo, color }) in thresholds.iter().enumerate() {
        let is_last = index + 1 == thresholds.len();
        let place = match cfvo {
            Cfvo::Min if index == 0 => None,
            Cfvo::Max if is_last => None,
            Cfvo::Percentile(part) if *part == 50. && index > 0 && !is_last => None,
            cfvo => {
                let (place, is_near) = place(cfvo);
                is_approximate |= is_near;
                place
            }
        };
        colors.push((color.to_rgb(&theme).to_lowercase(), place));
    }
    let scale = Scale::Colors(ColorScale { colors });
    // Only what can be read back.
    Scale::parse(&scale.write()).map(|scale| (scale, is_approximate))
}

/// The rules of a sheet in our order, where a later one wins.
pub(crate) fn conditions(
    model: &Model,
    worksheet: &Worksheet,
    usual: &Style,
    (rows, columns): (u32, u32),
    left: &mut Left,
) -> Vec<Condition> {
    let grid = Cells {
        row: 1,
        column: 1,
        last_row: rows,
        last_column: columns,
    };
    let mut rules: Vec<&ConditionalFormatting> = worksheet.conditional_formatting.iter().collect();
    rules.sort_by_key(|rule| rule.priority);
    let mut found: Vec<Condition> = Vec::new();
    for ConditionalFormatting { range, cf_rule, .. } in rules {
        let name = || format!("{}!{}", quote(&worksheet.name), range.replace(' ', ","));
        let of_file: Vec<Cells> = range
            .split_whitespace()
            .filter_map(|area| Area::parse(area)?.within(MAX_ROWS, MAX_COLUMNS))
            .collect();
        // Its formula is for the first row and the first column of them all.
        let row = of_file.iter().map(|cells| cells.row).min();
        let column = of_file.iter().map(|cells| cells.column).min();
        let Some(first) = row
            .zip(column)
            .map(|(row, column)| Cells::cell(row, column))
        else {
            continue;
        };
        let areas: Vec<Area> = of_file
            .iter()
            .filter_map(|cells| {
                let ends = (cells.last_row as i32, cells.last_column as i32);
                area_of(
                    (cells.row as i32, cells.column as i32, ends.0, ends.1),
                    grid,
                )
            })
            .collect();
        if areas.is_empty() {
            continue;
        }
        let mut new = Condition {
            areas,
            look: Look::default(),
            when: None,
            first,
            stops: false,
        };
        let sign = bar_or_icons(model, cf_rule);
        let sign = sign.filter(|(scale, _)| Scale::parse(&scale.write()).is_some());
        if let CfRule::DataBar { .. } | CfRule::IconSet { .. } | CfRule::IconRating { .. } = cf_rule
        {
            let missed = match cf_rule {
                CfRule::DataBar { .. } => &mut left.bars,
                _ => &mut left.icons,
            };
            let Some((scale, is_approximate)) = sign else {
                missed.push(name());
                continue;
            };
            new.look.set(Attribute::Scale, &scale.write());
            if is_approximate || new.areas.len() > 1 {
                missed.push(name());
            }
        } else if let CfRule::ColorScale { thresholds } = cf_rule {
            let Some((scale, is_approximate)) = scale(model, thresholds) else {
                left.conditions.push(name());
                continue;
            };
            new.look.set(Attribute::Scale, &scale.write());
            let is_under = |other: &Condition| other.when.is_some() && other.common(&new);
            let is_other_order = found
                .iter()
                .any(|other| is_under(other) && other.look.get(Attribute::Fill).is_some());
            if is_approximate || new.areas.len() > 1 || is_other_order {
                left.conditions.push(name());
            }
        } else {
            let cell = first.to_string();
            let Some(when) = when(cf_rule, &cell, &new.areas) else {
                continue;
            };
            new.when = Some(when);
            if let Some((dxf, stops)) = style_of(cf_rule) {
                new.look = look(model, dxf, usual);
                new.stops = stops;
            }
        }
        found.push(new);
    }
    if stop(&mut found) {
        left.conditions.push(quote(&worksheet.name));
    }
    found.retain(|condition| !condition.look.is_empty());
    found
}

impl Condition {
    fn cells(&self) -> impl Iterator<Item = Cells> {
        let areas = self.areas.iter();
        areas.filter_map(|area| area.within(MAX_ROWS, MAX_COLUMNS))
    }

    fn common(&self, other: &Condition) -> bool {
        self.cells()
            .any(|cells| other.cells().any(|other| other.intersects(&cells)))
    }

    /// The formula for the first of some cells.
    pub fn when_at(&self, cells: Cells) -> Option<String> {
        let when = self.when.as_ref()?;
        Some(formula_at(when, self.first, cells))
    }
}

/// Where one rule stops those under it, those say so themselves. Whether there
/// is one that cannot.
fn stop(found: &mut [Condition]) -> bool {
    let mut is_lost = false;
    for index in 0..found.len() {
        let (under, rest) = found.split_at_mut(index);
        let above = &rest[0];
        if !above.stops {
            continue;
        }
        for other in under.iter_mut().filter(|other| other.common(above)) {
            // What it says itself wins anyway.
            let of_scale = |word| {
                if word == Attribute::Scale {
                    Attribute::Fill
                } else {
                    word
                }
            };
            let mut words = other.look.iter();
            if words.all(|(word, _)| above.look.get(of_scale(word)).is_some()) {
                continue;
            }
            let is_covered = other.cells().all(|cells| {
                let mut all = above.cells();
                all.any(|there| there.common(&cells) == Some(cells))
            });
            match (above.when_at(other.first), &mut other.when) {
                (Some(stops), Some(when)) if is_covered => {
                    *when = format!("AND(NOT({stops}),{when})");
                }
                _ => is_lost = true,
            }
        }
    }
    is_lost
}

/// The check that says what can be typed in cells. `value` is what the formula
/// calls them, and `bound` reads a formula of the limit for them.
pub(crate) fn check_of(
    limit: &Limit,
    value: &str,
    is_1904: bool,
    bound: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut is_true_of_nothing = limit.kind != "custom";
    let literal = |text: &str| plain(text).parse::<f64>().ok();
    let bound = |text: &str| -> Option<String> {
        let Some(number) = literal(text).filter(|_| limit.kind == "date") else {
            return bound(&compared(text));
        };
        let days = if is_1904 { 1462. } else { 0. };
        let date = Input::Number(number + days, Some(DATE_FORMAT.into())).write();
        let parts: Vec<u32> = date
            .split('-')
            .filter_map(|part| part.parse().ok())
            .collect();
        Some(match parts[..] {
            [year, month, day] => format!("DATE({year},{month},{day})"),
            _ => plain(text),
        })
    };
    if limit.kind == "custom" {
        let check = bound(&plain(&limit.first))?;
        return Some(format!("IF({value}=\"\",TRUE,{check})"));
    }
    let measured = match limit.kind.as_str() {
        "textLength" => format!("LEN({value})"),
        "whole" | "decimal" | "date" | "time" => value.to_string(),
        _ => return None,
    };
    let second = limit.second.as_deref();
    let mut parts: Vec<(&str, &str)> = match limit.operator.as_str() {
        "between" => vec![(">=", &limit.first), ("<=", second?)],
        "notBetween" => vec![("<", &limit.first), (">", second?)],
        "equal" => vec![("=", &limit.first)],
        "notEqual" => vec![("<>", &limit.first)],
        "greaterThan" => vec![(">", &limit.first)],
        "greaterThanOrEqual" => vec![(">=", &limit.first)],
        "lessThan" => vec![("<", &limit.first)],
        "lessThanOrEqual" => vec![("<=", &limit.first)],
        _ => return None,
    };
    let is_either = limit.operator == "notBetween";
    // A text is more than any number.
    let is_open = !parts
        .iter()
        .any(|(sign, _)| ["<=", "<", "="].contains(sign))
        || is_either;
    // An empty cell counts as 0.
    let of_nothing: Vec<bool> = parts
        .iter()
        .map(|(sign, bound)| {
            literal(bound).is_some_and(|bound| match *sign {
                "<" => 0. < bound,
                "<=" => 0. <= bound,
                "=" => 0. == bound,
                "<>" => 0. != bound,
                ">" => 0. > bound,
                _ => 0. >= bound,
            })
        })
        .collect();
    is_true_of_nothing &= match is_either {
        true => of_nothing.contains(&true),
        false => !of_nothing.contains(&false),
    };
    let mut all: Vec<String> = Vec::new();
    for (sign, text) in parts.drain(..) {
        all.push(format!("{measured}{sign}{}", bound(text)?));
    }
    let joined = |all: &[String], sign: &str| match all {
        [one] => one.clone(),
        all => {
            let all = all.iter().map(|part| format!("({part})"));
            all.collect::<Vec<_>>().join(sign)
        }
    };
    if is_either {
        all = vec![joined(&all, "+")];
    }
    match limit.kind.as_str() {
        "whole" => all.insert(0, format!("{value}=INT({value})")),
        "textLength" => {}
        _ if is_open => {
            all.insert(0, format!("ISNUMBER({value})"));
            is_true_of_nothing = false;
        }
        _ => {}
    }
    let check = joined(&all, "*");
    Some(match is_true_of_nothing {
        true => check,
        false => format!("IF({value}=\"\",TRUE,{check})"),
    })
}

/// The limit that a check comes from, for cells that the check calls `value`. Nothing if it says
/// something that no limit says.
pub(crate) fn limit_of(check: &str, value: &str, cells: Cells) -> Option<Limit> {
    // Brackets that say nothing are not in the file.
    let of_numbers = format!("ISNUMBER({value})");
    let check = &check.replace(&format!("{of_numbers}*"), &format!("({of_numbers})*"));
    let body = check.strip_prefix(&format!("IF({value}=\"\",TRUE,"));
    let body = body.and_then(|rest| rest.strip_suffix(')'));
    let mut parts = in_brackets(body.unwrap_or(check), '*');
    let length = format!("LEN({value})");
    let (mut kind, mut measured) = ("decimal", value);
    if parts[0] == format!("{value}=INT({value})") {
        kind = "whole";
        parts.remove(0);
    } else if parts[0] == of_numbers {
        parts.remove(0);
    }
    let is_either = parts.len() == 1 && in_brackets(parts[0], '+').len() == 2;
    if is_either {
        parts = in_brackets(parts[0], '+');
    }
    if parts.first()?.starts_with(&length) {
        (kind, measured) = ("textLength", &length);
    }
    if kind == "decimal" && parts.iter().any(|part| part.contains("DATE(")) {
        kind = "date";
    }
    let bounds = parts.iter().map(|part| {
        let rest = part.strip_prefix(measured)?;
        let signs = [">=", "<=", "<>", "=", "<", ">"];
        let sign = signs.into_iter().find(|sign| rest.starts_with(sign))?;
        Some((sign, rest[sign.len()..].to_owned()))
    });
    let bounds = bounds.collect::<Option<Vec<_>>>()?;
    let operator = match &bounds[..] {
        [(">=", _), ("<=", _)] => "between",
        [("<", _), (">", _)] => "notBetween",
        [("=", _)] => "equal",
        [("<>", _)] => "notEqual",
        [(">", _)] => "greaterThan",
        [(">=", _)] => "greaterThanOrEqual",
        [("<", _)] => "lessThan",
        [("<=", _)] => "lessThanOrEqual",
        _ => return None,
    };
    let mut bounds = bounds.into_iter().map(|(_, bound)| bound);
    let limit = Limit {
        ranges: vec![(
            cells.row as i32,
            cells.column as i32,
            cells.last_row as i32,
            cells.last_column as i32,
        )],
        kind: kind.into(),
        operator: operator.into(),
        first: bounds.next()?,
        second: bounds.next(),
        allows_blank: true,
    };
    // It has to say the same when it comes back.
    let again = check_of(&limit, value, false, |bound| Some(bound.to_owned()));
    (again.as_ref() == Some(check)).then_some(limit)
}

/// The parts of `(A1>1)*(A1<9)`, or all of it if it is not written so.
fn in_brackets(text: &str, sign: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    loop {
        let mut depth = 0;
        let end = rest.char_indices().find(|(_, letter)| {
            depth += i32::from(*letter == '(') - i32::from(*letter == ')');
            depth == 0
        });
        let Some((end, ')')) = end else {
            return vec![text];
        };
        parts.push(&rest[1..end]);
        rest = &rest[end + 1..];
        if rest.is_empty() {
            return parts;
        }
        let Some(after) = rest.strip_prefix(sign) else {
            return vec![text];
        };
        rest = after;
    }
}

// To Excel ----------------------------------------------------------------------

/// What a look with a condition adds to a style.
pub(crate) fn dxf_of(look: &Look, format: impl Fn(&str) -> String) -> Dxf {
    use Attribute::*;
    let style = style_of_look(look, &plain_style(), Usual::plain());
    let is_on = |attribute| look.get(attribute).map(|value| value == "yes");
    let has = |attributes: &[Attribute]| attributes.iter().any(|word| look.get(*word).is_some());
    Dxf {
        font: has(&[Bold, Italic, Underline, Strike, Color]).then(|| DxfFont {
            strike: is_on(Strike),
            u: is_on(Underline),
            b: is_on(Bold),
            i: is_on(Italic),
            sz: None,
            color: match has(&[Color]) {
                true => style.font.color,
                false => Paint::None,
            },
        }),
        fill: has(&[Fill]).then_some(style.fill),
        border: has(&[Top, Right, Bottom, Left]).then_some(style.border),
        num_fmt: has(&[Format]).then(|| NumFmt {
            // Below are those that Excel knows by their number.
            num_fmt_id: 164,
            format_code: format(&style.num_fmt),
        }),
        alignment: None,
    }
}

pub(crate) fn scale_rule(scale: &Scale) -> CfRule {
    let of = |place: ScalePlace| match place {
        ScalePlace::Value(value) => Cfvo::Number(value),
        ScalePlace::Part(part) => Cfvo::Percent(part * 100.),
    };
    let scale = match scale {
        Scale::Colors(scale) => scale,
        Scale::Bar(bar) => {
            let [min, max] = bar.ends.map(|end| match end {
                Some(ScalePlace::Part(0.)) => Some(Cfvo::Min),
                Some(ScalePlace::Part(1.)) => Some(Cfvo::Max),
                end => end.map(of),
            });
            return CfRule::DataBar {
                min,
                max,
                positive_color: Paint::Rgb(bar.color.to_uppercase()),
                negative_color: Paint::Rgb("#F8696B".into()),
                is_gradient: false,
                show_value: true,
            };
        }
        Scale::Icons(icons) => {
            let places = icons.places();
            let name = icon_set_name(icons.set, places.len() + 1);
            let mut signs = icon_set_icons(name).unwrap_or_default();
            if icons.is_reversed {
                signs.reverse();
            }
            let from = std::iter::once(ScalePlace::Part(0.)).chain(places);
            let thresholds = signs.into_iter().zip(from);
            let thresholds = thresholds.map(|((icon, color), place)| IconThreshold {
                icon,
                cfvo: of(place),
                color,
                is_strict: true,
            });
            return CfRule::IconSet {
                thresholds: thresholds.collect(),
                show_value: true,
            };
        }
    };
    let last = scale.colors.len() - 1;
    let thresholds = scale.colors.iter().enumerate();
    let thresholds = thresholds.map(|(index, (color, place))| ColorScaleThreshold {
        cfvo: match place {
            Some(ScalePlace::Value(value)) => Cfvo::Number(*value),
            Some(ScalePlace::Part(part)) => Cfvo::Percent(part * 100.),
            None if index == 0 => Cfvo::Min,
            None if index == last => Cfvo::Max,
            None => Cfvo::Percentile(50.),
        },
        color: Paint::Rgb(color.to_uppercase()),
    });
    CfRule::ColorScale {
        thresholds: thresholds.collect(),
    }
}
