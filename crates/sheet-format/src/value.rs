//! What is typed in a cell, as plain text.

use crate::marks::Marked;

/// The contents of a cell. A value can bring the number format that its
/// spelling shows: a date, a percentage, thousands or money. It counts only
/// where nothing else gives the cell a format.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Input {
    #[default]
    Empty,
    /// Without the `=`.
    Formula(String),
    Number(f64, Option<String>),
    Boolean(bool),
    /// `#N/A` and the like.
    Error(String),
    Text(String),
    /// A text of which a part stands out.
    Marked(Marked),
}

pub const DATE_FORMAT: &str = "yyyy-mm-dd";
pub const DATE_TIME_FORMAT: &str = "yyyy-mm-dd hh:mm";
pub const TIME_FORMAT: &str = "hh:mm";

const ERRORS: &[&str] = &[
    "#N/A", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#NULL!", "#CIRC!", "#SPILL!",
    "#CALC!",
];

impl Input {
    /// Reads the text of a cell. Anything that is not a plain value, or that
    /// follows a `'`, is text.
    pub fn parse(text: &str) -> Self {
        if text.is_empty() {
            return Input::Empty;
        }
        if let Some(text) = text.strip_prefix('\'') {
            return Input::Text(text.into());
        }
        if let Some(formula) = text.strip_prefix('=') {
            let formula = formula.trim();
            return if formula.is_empty() {
                Input::Text(text.into())
            } else {
                Input::Formula(formula.into())
            };
        }
        if text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false") {
            return Input::Boolean(text.eq_ignore_ascii_case("true"));
        }
        if text.starts_with('#')
            && let Some(error) = ERRORS.iter().find(|e| e.eq_ignore_ascii_case(text))
        {
            return Input::Error((*error).into());
        }
        if let Some((number, format)) = number(text) {
            return Input::Number(number, format);
        }
        Input::Text(text.into())
    }

    /// As a cell of a grid is written: with the signs of the format that a
    /// number has, if they say all of it.
    pub fn spell(&self) -> String {
        match self {
            Input::Number(number, Some(format)) => {
                spelled(*number, format).unwrap_or_else(|| self.write())
            }
            _ => self.write(),
        }
    }

    /// The one spelling of it. Reading it back gives the same contents, with
    /// the format of a date if the number is written as one.
    pub fn write(&self) -> String {
        match self {
            Input::Empty => String::new(),
            Input::Formula(formula) => format!("={formula}"),
            Input::Number(number, format) => match format.as_deref().and_then(date_shape) {
                Some(shape) => date_text(*number, shape).unwrap_or_else(|| number_text(*number)),
                None => number_text(*number),
            },
            Input::Boolean(true) => "TRUE".into(),
            Input::Boolean(false) => "FALSE".into(),
            Input::Error(error) => error.clone(),
            Input::Text(text) => {
                if !text.is_empty() && Input::parse(text) == Input::Text(text.clone()) {
                    text.clone()
                } else {
                    format!("'{text}")
                }
            }
            Input::Marked(marked) => marked.write(),
        }
    }

    /// Its words, if it is a text.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Input::Text(text) => Some(text),
            Input::Marked(marked) => Some(marked.text()),
            _ => None,
        }
    }
}

/// A number with the signs of its format, if reading that gives the same:
/// `10%`, `£5,000.00`.
fn spelled(number: f64, format: &str) -> Option<String> {
    let text = if let Some(digits) = format.strip_suffix('%') {
        format!("{:.*}%", decimals(digits), number * 100.0)
    } else {
        let start = format.find(['#', '0'])?;
        let end = format.rfind('0')? + 1;
        let (whole, fraction) = {
            let text = format!("{:.*}", decimals(&format[start..end]), number.abs());
            let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
            (whole.to_string(), fraction.to_string())
        };
        let sign = if number < 0.0 { "-" } else { "" };
        let mut text = format!("{sign}{}", &format[..start]);
        for (index, digit) in whole.chars().enumerate() {
            if index > 0 && (whole.len() - index).is_multiple_of(3) {
                text.push(',');
            }
            text.push(digit);
        }
        if !fraction.is_empty() {
            text = format!("{text}.{fraction}");
        }
        text + &format[end..]
    };
    let same = Input::Number(number, Some(format.into()));
    (Input::parse(&text) == same).then_some(text)
}

/// A percentage with all its digits, `7.5%`, or the number where that is not the same.
pub(crate) fn percent(number: f64) -> String {
    let text = format!("{:.10}", number * 100.0);
    let text = format!("{}%", text.trim_end_matches('0').trim_end_matches('.'));
    match Input::parse(&text) {
        Input::Number(same, _) if same == number => text,
        _ => number_text(number),
    }
}

fn number_text(number: f64) -> String {
    let size = number.abs();
    if size != 0.0 && !(1e-6..1e15).contains(&size) {
        format!("{number:e}")
    } else {
        format!("{number}")
    }
}

fn number(text: &str) -> Option<(f64, Option<String>)> {
    if let Some(number) = plain_number(text) {
        return Some((number, None));
    }
    if let Some((serial, format)) = date(text) {
        return Some((serial, Some(format.into())));
    }
    if let Some(number) = text.strip_suffix('%') {
        let number = number.trim_end();
        let decimals = decimals(number);
        // By the text, so that 7% is 0.07 and not 0.07000000000000001.
        let value = format!("{}e-2", plain_number(number)?).parse().ok()?;
        let zeros = if decimals == 0 {
            String::new()
        } else {
            format!(".{}", "0".repeat(decimals))
        };
        return Some((value, Some(format!("0{zeros}%"))));
    }
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, text),
    };
    let is_money = |c: char| "$£€¥₹₩₺₽₪".contains(c);
    let first = rest.chars().next()?;
    let last = rest.chars().next_back()?;
    let (before, digits, after) = if is_money(first) {
        (
            first.to_string(),
            rest[first.len_utf8()..].trim_start(),
            String::new(),
        )
    } else if is_money(last) {
        (
            String::new(),
            rest[..rest.len() - last.len_utf8()].trim_end(),
            format!(" {last}"),
        )
    } else {
        (String::new(), rest, String::new())
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    // `1.250,50` is written another way, and must not be read as 1.2505.
    if fraction.contains(',') {
        return None;
    }
    let groups: Vec<_> = whole.split(',').collect();
    let grouped = groups.len() > 1
        && (1..=3).contains(&groups[0].len())
        && groups[1..].iter().all(|group| group.len() == 3);
    if digits.starts_with(['-', '+']) || (groups.len() > 1 && !grouped) {
        return None;
    }
    if !grouped && before.is_empty() && after.is_empty() {
        return None;
    }
    let value = plain_number(&digits.replace(',', ""))?;
    let decimals = decimals(digits);
    let zeros = if decimals == 0 {
        String::new()
    } else {
        format!(".{}", "0".repeat(decimals))
    };
    let whole = if grouped || !before.is_empty() || !after.is_empty() {
        "#,##0"
    } else {
        "0"
    };
    Some((sign * value, Some(format!("{before}{whole}{zeros}{after}"))))
}

fn decimals(text: &str) -> usize {
    text.split_once('.')
        .map_or(0, |(_, decimals)| decimals.len())
}

/// Digits with one point and one exponent at most. A number with a zero in
/// front or with more than 15 digits is a code, not an amount.
fn plain_number(text: &str) -> Option<f64> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (unsigned, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    if whole.len() + fraction.len() == 0
        || !digits(whole)
        || !digits(fraction)
        || mantissa.ends_with('.')
        || (whole.len() > 1 && whole.starts_with('0'))
        || (whole.len() > 15 && !whole[15..].bytes().all(|b| b == b'0'))
    {
        return None;
    }
    if let Some(exponent) = exponent {
        let exponent = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
        if exponent.is_empty() || exponent.len() > 3 || !digits(exponent) {
            return None;
        }
    }
    text.parse().ok().filter(|number: &f64| number.is_finite())
}

// Dates ---------------------------------------------------------------------

const UNIX: i64 = 25_569;

/// Days since 1899-12-30, as spreadsheets count them.
pub fn date_serial(year: i32, month: u32, day: u32) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=days).contains(&day) || !(1900..=9999).contains(&year) {
        return None;
    }
    // Howard Hinnant's days_from_civil
    let y = i64::from(if month <= 2 { year - 1 } else { year });
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy =
        (153 * (i64::from(month) + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468 + UNIX)
}

pub fn date_of(serial: i64) -> Option<(i32, u32, u32)> {
    let z = serial - UNIX + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    (1900..=9999).contains(&year).then_some((year, month, day))
}

fn date(text: &str) -> Option<(f64, &'static str)> {
    let bytes = text.as_bytes();
    if bytes.len() >= 10 && bytes[4] == b'-' && bytes[7] == b'-' {
        let day = date_serial(
            fixed(&bytes[..4])? as i32,
            fixed(&bytes[5..7])?,
            fixed(&bytes[8..10])?,
        )? as f64;
        // 1 January and 1 March 1900 differ from Excel's: it has a 29 February.
        if day < 61.0 {
            return None;
        }
        return match bytes.get(10) {
            None => Some((day, DATE_FORMAT)),
            Some(b' ' | b'T') => Some((day + time(&bytes[11..])?, DATE_TIME_FORMAT)),
            Some(_) => None,
        };
    }
    Some((time(bytes)?, TIME_FORMAT))
}

fn time(bytes: &[u8]) -> Option<f64> {
    let (hour, minute, second) = match bytes {
        [_, _, b':', _, _] => (fixed(&bytes[..2])?, fixed(&bytes[3..])?, 0),
        [_, _, b':', _, _, b':', _, _] => (
            fixed(&bytes[..2])?,
            fixed(&bytes[3..5])?,
            fixed(&bytes[6..])?,
        ),
        _ => return None,
    };
    (hour < 24 && minute < 60 && second < 60)
        .then(|| f64::from(hour * 3600 + minute * 60 + second) / 86_400.0)
}

fn fixed(bytes: &[u8]) -> Option<u32> {
    bytes.iter().try_fold(0, |number, byte| {
        byte.is_ascii_digit()
            .then(|| number * 10 + u32::from(byte - b'0'))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Date,
    DateTime,
    Time,
}

/// Whether a number with this format is a date or a time.
pub fn is_date_format(format: &str) -> bool {
    date_shape(format).is_some()
}

/// Whether it shows only an hour.
pub(crate) fn is_time_format(format: &str) -> bool {
    date_shape(format) == Some(Shape::Time)
}

fn date_shape(format: &str) -> Option<Shape> {
    let (mut date, mut time) = (false, false);
    let mut chars = format.split(';').next()?.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => while chars.next().is_some_and(|c| c != '"') {},
            '\\' | '_' | '*' => {
                chars.next();
            }
            '[' => {
                let inner: String = chars.by_ref().take_while(|c| *c != ']').collect();
                // Elapsed time has no date to write.
                if !inner.is_empty() && inner.chars().all(|c| "hmsHMS".contains(c)) {
                    return None;
                }
            }
            'd' | 'D' | 'y' | 'Y' => date = true,
            'h' | 'H' | 's' | 'S' => time = true,
            // Of a month if there is no hour, and that is a date.
            'm' | 'M' if !time => date = true,
            'm' | 'M' => {}
            '0' | '#' | '?' if !time => return None,
            'G' | 'E' => return None,
            _ => {}
        }
    }
    match (date, time) {
        (true, false) => Some(Shape::Date),
        (true, true) => Some(Shape::DateTime),
        (false, true) => Some(Shape::Time),
        (false, false) => None,
    }
}

/// The date as text, if that text is exactly this number.
fn date_text(number: f64, shape: Shape) -> Option<String> {
    let day = number.floor();
    let seconds = ((number - day) * 86_400.0).round() as u32;
    let clock = || {
        let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        if second == 0 {
            format!("{hour:02}:{minute:02}")
        } else {
            format!("{hour:02}:{minute:02}:{second:02}")
        }
    };
    let text = if shape == Shape::Time && day == 0.0 {
        clock()
    } else {
        let (year, month, date) = date_of(day as i64)?;
        let mut text = format!("{year:04}-{month:02}-{date:02}");
        if shape != Shape::Date || seconds > 0 {
            text += " ";
            text += &clock();
        }
        text
    };
    // What a shape alone does not say is said by a format line, but the shape
    // of the text must be the one that it is read with.
    (date(&text)?.0 == number).then_some(text)
}

/// The format that a cell has when only its text says so.
pub fn implied_format(text: &str) -> Option<String> {
    match Input::parse(text) {
        Input::Number(_, format) => format,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> (f64, Option<String>) {
        match Input::parse(text) {
            Input::Number(number, format) => (number, format),
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn values_are_read_as_written() {
        for (text, value, format) in [
            ("4000", 4000.0, None),
            ("-0.5", -0.5, None),
            (".5", 0.5, None),
            ("1e-9", 1e-9, None),
            ("7%", 0.07, Some("0%")),
            ("-2.50%", -0.025, Some("0.00%")),
            ("1,250", 1250.0, Some("#,##0")),
            ("£1,250.00", 1250.0, Some("£#,##0.00")),
            ("-$5", -5.0, Some("$#,##0")),
            ("5 €", 5.0, Some("#,##0 €")),
            ("2026-12-23", 46379.0, Some(DATE_FORMAT)),
            ("2026-12-23 12:00", 46379.5, Some(DATE_TIME_FORMAT)),
            ("06:00", 0.25, Some(TIME_FORMAT)),
        ] {
            assert_eq!(number(text), (value, format.map(Into::into)), "{text}");
        }
    }

    #[test]
    fn the_rest_is_text() {
        for text in [
            "00123",
            "1,25",
            "12,3456",
            "1.2.3",
            "+34 600 000",
            "1234567890123456",
            "2026-02-29",
            "24:00",
            "3-4",
            "1.",
            "-",
            "%",
            "£",
            "$1.250,50",
            "1.250,50 €",
            "inf",
            "NaN",
            "0x10",
            "=",
            "#5",
            "A|B",
        ] {
            assert_eq!(Input::parse(text), Input::Text(text.into()));
        }
        assert_eq!(Input::parse("'=1"), Input::Text("=1".into()));
        assert_eq!(Input::parse("= A1 "), Input::Formula("A1".into()));
        assert_eq!(Input::parse("true"), Input::Boolean(true));
        assert_eq!(Input::parse("#n/a"), Input::Error("#N/A".into()));
    }

    #[test]
    fn a_date_is_written_as_one_if_its_format_is() {
        let write = |number, format: &str| Input::Number(number, Some(format.into())).write();
        assert_eq!(write(46379.0, "d mmm yyyy"), "2026-12-23");
        assert_eq!(write(46379.0, "[$-409]d-mmm-yy;@"), "2026-12-23");
        assert_eq!(write(46379.5, "d mmm yyyy"), "2026-12-23 12:00");
        assert_eq!(write(0.25, "h:mm AM/PM"), "06:00");
        assert_eq!(write(1.25, "[h]:mm"), "1.25");
        assert_eq!(write(12.0, "0.00"), "12");
        assert_eq!(write(-4.0, "yyyy"), "-4");
        assert_eq!(write(46379.123456789, "yyyy"), "46379.123456789");
        assert_eq!(write(2026.0, "0\"y\""), "2026");
        assert_eq!(Input::Number(1e300, None).write(), "1e300");
    }

    #[test]
    fn every_day_is_the_next() {
        let mut serial = date_serial(1900, 3, 1).unwrap();
        assert_eq!(serial, 61);
        while let Some((year, month, day)) = date_of(serial) {
            assert_eq!(date_serial(year, month, day), Some(serial));
            serial += 1;
        }
        assert_eq!(serial, date_serial(9999, 12, 31).unwrap() + 1);
    }

    proptest::proptest! {
        #[test]
        fn what_is_written_reads_back(text in "[-+=#'$£0-9.,%eE: a-z|]{0,14}", number: f64) {
            let input = Input::Text(text.clone());
            proptest::prop_assert_eq!(Input::parse(&input.write()), input);
            if let Input::Number(value, _) = Input::parse(&text) {
                let again = Input::parse(&Input::Number(value, None).write());
                proptest::prop_assert_eq!(again, Input::Number(value, None));
            }
            if number.is_finite() {
                let input = Input::Number(number, None);
                proptest::prop_assert_eq!(Input::parse(&input.write()), input);
            }
        }
    }
}
