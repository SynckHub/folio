//! The questions of a condition as a box offers them: by what the cells have, with the values as
//! somebody writes them.
use fluent_bundle::FluentArgs;
use gpui_kit::SharedString;
use sheet_core::{Among, Ask, Book, Id, Period};
use sheet_format::{Cells, Input, date_of};

use crate::{
    l10n::{tr, tr_args},
    typed::{self, Habits},
};

/// What most of some cells have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    Numbers,
    Days,
    Words,
    Mixed,
}

/// One with its name, and what a list says of it.
type Named = (Ask, &'static str, &'static str);

const ASKS: &[Named] = &[
    (Ask::Greater, "rule-greater", "rule-is-greater"),
    (Ask::AtLeast, "rule-at-least", "rule-is-at-least"),
    (Ask::Less, "rule-less", "rule-is-less"),
    (Ask::AtMost, "rule-at-most", "rule-is-at-most"),
    (Ask::Between, "rule-between", "rule-is-between"),
    (Ask::NotBetween, "rule-not-between", "rule-is-not-between"),
    (Ask::Equal, "rule-equal", "rule-is-equal"),
    (Ask::NotEqual, "rule-not-equal", "rule-is-not-equal"),
    (Ask::Contains, "rule-contains", "rule-has-text"),
    (Ask::NotContains, "rule-not-contains", "rule-has-not-text"),
    (Ask::Begins, "rule-begins", "rule-begins-with"),
    (Ask::Ends, "rule-ends", "rule-ends-with"),
    (Ask::Highest, "rule-highest", "rule-is-highest"),
    (Ask::Lowest, "rule-lowest", "rule-is-lowest"),
    (
        Ask::HighestPart,
        "rule-highest-part",
        "rule-is-highest-part",
    ),
    (Ask::LowestPart, "rule-lowest-part", "rule-is-lowest-part"),
    (Ask::AboveAverage, "rule-above", "rule-is-above"),
    (Ask::BelowAverage, "rule-below", "rule-is-below"),
    (Ask::Repeated, "rule-repeated", "rule-is-repeated"),
    (Ask::Once, "rule-once", "rule-is-once"),
    (Ask::Empty, "rule-empty", "rule-is-empty"),
    (Ask::Filled, "rule-filled", "rule-is-filled"),
    (Ask::Error, "rule-error", "rule-is-error"),
];
pub(crate) const PERIODS: &[(Period, &str)] = &[
    (Period::Today, "period-today"),
    (Period::Yesterday, "period-yesterday"),
    (Period::Tomorrow, "period-tomorrow"),
    (Period::ThisWeek, "period-this-week"),
    (Period::LastWeek, "period-last-week"),
    (Period::NextWeek, "period-next-week"),
    (Period::ThisMonth, "period-this-month"),
    (Period::LastMonth, "period-last-month"),
    (Period::NextMonth, "period-next-month"),
    (Period::ThisYear, "period-this-year"),
    (Period::LastYear, "period-last-year"),
    (Period::NextYear, "period-next-year"),
    (Period::Last7Days, "period-last-7-days"),
    (Period::Next7Days, "period-next-7-days"),
];
const OF_NUMBERS: &[Ask] = &[
    Ask::Greater,
    Ask::AtLeast,
    Ask::Less,
    Ask::AtMost,
    Ask::Between,
    Ask::Equal,
    Ask::NotEqual,
    Ask::Highest,
    Ask::Lowest,
    Ask::AboveAverage,
    Ask::BelowAverage,
];
const OF_DAYS: &[Ask] = &[
    Ask::During(Period::Today),
    Ask::Greater,
    Ask::Less,
    Ask::Between,
    Ask::Equal,
    Ask::NotEqual,
];
const OF_WORDS: &[Ask] = &[
    Ask::Equal,
    Ask::NotEqual,
    Ask::Contains,
    Ask::NotContains,
    Ask::Begins,
    Ask::Ends,
];
const OF_ALL: &[Ask] = &[Ask::Repeated, Ask::Empty, Ask::Filled, Ask::Error];

/// Whether two are the same but for which days they are about.
pub(crate) fn is_same_sort(one: Ask, other: Ask) -> bool {
    one == other || matches!((one, other), (Ask::During(_), Ask::During(_)))
}

pub(crate) fn name_of(ask: Ask) -> SharedString {
    match ASKS.iter().find(|(there, ..)| *there == ask) {
        Some((_, name, _)) => tr(name),
        None => tr("rule-during"),
    }
}

/// Those that a box offers, and the one that is chosen.
pub(crate) fn offered(content: Content, chosen: Option<Ask>) -> Vec<Ask> {
    let own: &[&[Ask]] = match content {
        Content::Numbers => &[OF_NUMBERS],
        Content::Days => &[OF_DAYS],
        Content::Words => &[OF_WORDS],
        Content::Mixed => &[OF_NUMBERS, OF_WORDS, OF_DAYS],
    };
    let mut all: Vec<Ask> = Vec::new();
    for ask in own
        .iter()
        .chain([&OF_ALL])
        .copied()
        .flatten()
        .copied()
        .chain(chosen)
    {
        if !all.iter().any(|there| is_same_sort(*there, ask)) {
            all.push(ask);
        }
    }
    all
}

pub(crate) fn content_of(book: &Book, id: Id, areas: &[Cells]) -> Content {
    /// The cells that are looked at.
    const MOST: usize = 300;
    let (mut numbers, mut days, mut words) = (0, 0, 0);
    let cells = areas.iter().flat_map(|cells| cells.iter()).take(MOST);
    for (row, column) in cells {
        match book.value(id, row, column) {
            Input::Text(_) | Input::Marked(_) => words += 1,
            Input::Number(..) => {
                let is_day = |text: String| text.starts_with("DATE(");
                match book.in_formula(id, row, column).is_some_and(is_day) {
                    true => days += 1,
                    false => numbers += 1,
                }
            }
            _ => {}
        }
    }
    // The names of the columns are words.
    let most = [
        (numbers, Content::Numbers),
        (days, Content::Days),
        (words, Content::Words),
    ];
    let (count, content) = most
        .into_iter()
        .max_by_key(|(count, _)| *count)
        .expect("three");
    match count * 3 > (numbers + days + words) * 2 {
        true => content,
        false => Content::Mixed,
    }
}

fn is_percent(text: &str) -> bool {
    text.trim().ends_with('%') && matches!(Input::parse(text.trim()), Input::Number(..))
}

/// What someone wrote to compare with, as a formula says it.
fn literal(text: &str, habits: Habits) -> Option<String> {
    let quoted = |text: &str| format!("\"{}\"", text.replace('"', "\"\""));
    Some(match typed::read(text, habits) {
        Input::Empty => return None,
        Input::Formula(formula) => formula,
        Input::Text(text) => quoted(&text),
        Input::Number(number, Some(format)) if format.contains('y') && number.fract() == 0. => {
            let (year, month, day) = date_of(number as i64)?;
            format!("DATE({year},{month},{day})")
        }
        Input::Number(..) if is_percent(&habits.numbers.read(text)) => {
            habits.numbers.read(text.trim()).replace(',', "")
        }
        Input::Number(number, _) => number.to_string(),
        other => other.write(),
    })
}

/// The other way.
fn written(literal: &str, habits: Habits) -> String {
    let inside = literal
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'));
    if let Some(text) = inside {
        let text = text.replace("\"\"", "\"");
        return match typed::read(&text, habits) {
            Input::Text(same) if same == text => text,
            _ => format!("'{text}"),
        };
    }
    let date = literal
        .strip_prefix("DATE(")
        .and_then(|rest| rest.strip_suffix(')'))
        .map(|rest| rest.split(',').map(str::parse::<i32>).collect::<Vec<_>>());
    if let Some([Ok(year), Ok(month), Ok(day)]) = date.as_deref() {
        return format!("{year:04}-{month:02}-{day:02}");
    }
    match Input::parse(literal) {
        Input::Text(_) => format!("={}", typed::as_typed(literal, habits.numbers)),
        Input::Number(..) => habits.write(literal.into()),
        _ => literal.into(),
    }
}

/// The values that somebody wrote, as the formula of a question has them. `None` if one is missing.
pub(crate) fn values_for(ask: Ask, texts: &[String; 2], habits: Habits) -> Option<[String; 2]> {
    let mut values = [String::new(), String::new()];
    for (value, text) in values.iter_mut().zip(texts).take(ask.values()) {
        *value = match ask.is_about_text() {
            true => text.clone(),
            false => literal(text, habits)?,
        };
        if value.is_empty() {
            return None;
        }
    }
    Some(values)
}

/// The other way.
pub(crate) fn texts_of(ask: Ask, values: &[String; 2], habits: Habits) -> [String; 2] {
    let mut texts = values.clone();
    if !ask.is_about_text() {
        for text in texts.iter_mut().take(ask.values()) {
            *text = written(text, habits);
        }
    }
    texts
}

/// The question that a formula is, and what somebody writes to ask it.
pub(crate) fn read(formula: &str, among: &Among, habits: Habits) -> Option<(Ask, [String; 2])> {
    let (ask, values) = Ask::read(formula, among)?;
    let texts = texts_of(ask, &values, habits);
    // One that would come out another way stays a formula.
    let is_same = values_for(ask, &texts, habits).as_ref() == Some(&values);
    is_same.then_some((ask, texts))
}

/// What a list says of it.
pub(crate) fn about(ask: Ask, texts: &[String; 2]) -> SharedString {
    if let Ask::During(period) = ask {
        let mut periods = PERIODS.iter();
        let period = periods
            .find(|(there, _)| *there == period)
            .expect("all are there");
        return tr(period.1);
    }
    let mut args = FluentArgs::new();
    args.set("value", texts[0].clone());
    args.set("other", texts[1].clone());
    let named = ASKS.iter().find(|(there, ..)| *there == ask);
    tr_args(named.expect("all are there").2, &args)
}

#[cfg(test)]
mod tests {
    use folio_format::DateOrder;
    use sheet_core::{Among, Ask};

    use super::{Habits, read, values_for};

    #[test]
    fn a_condition_is_read_as_it_was_asked() {
        let usual = Habits {
            order: DateOrder::Day,
            numbers: Default::default(),
        };
        let among = Among {
            cell: "C2".into(),
            all: vec!["$C$2:$C$9".into()],
        };
        for (ask, first, second, formula) in [
            (Ask::Less, "0", "", "C2<0"),
            (Ask::Greater, "=$A$1", "", "C2>$A$1"),
            (Ask::Between, "1", "10%", "AND(C2>=1,C2<=10%)"),
            (Ask::Equal, "Open", "", "C2=\"Open\""),
            (Ask::Equal, "'5", "", "C2=\"5\""),
            (Ask::Less, "2026-12-01", "", "C2<DATE(2026,12,1)"),
            (
                Ask::Contains,
                "a \"b\"",
                "",
                "ISNUMBER(SEARCH(\"a \"\"b\"\"\",C2))",
            ),
            (Ask::Empty, "", "", "C2=\"\""),
            (Ask::AtLeast, "5", "", "C2>=5"),
        ] {
            let texts = [first.to_string(), second.to_string()];
            let values = values_for(ask, &texts, usual).unwrap();
            assert_eq!(ask.formula(&among, [&values[0], &values[1]]), formula);
            assert_eq!(
                read(formula, &among, usual),
                Some((ask, texts)),
                "{formula}"
            );
        }
        let nothing = Default::default();
        assert_eq!(values_for(Ask::Less, &nothing, usual), None);
        assert_eq!(values_for(Ask::Begins, &nothing, usual), None);
        assert_eq!(read("C20<5", &among, usual), None);
    }
}
