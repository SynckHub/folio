//! What a person types in a cell. A file has one spelling for each value; a
//! person writes dates and numbers as they are used to.
use folio_format::{DateOrder, DateWords, NumberFormat, small_number};
use sheet_core::{Book, Id};
use sheet_format::{Input, date_serial};

/// The local date and time as a number of days.
pub(crate) fn now() -> f64 {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    let day = sheet_format::date_serial(now.year(), now.month(), now.day());
    day.unwrap_or_default() as f64 + f64::from(now.num_seconds_from_midnight()) / 86_400.
}

/// How a person writes dates and numbers in this folio.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Habits {
    pub order: DateOrder,
    pub numbers: NumberFormat,
}

impl Habits {
    pub fn of(book: &Book) -> Self {
        Self {
            order: DateOrder::of_language(book.documents().fields.language())
                .unwrap_or_else(|| DateOrder::of(&sys_locale::get_locale().unwrap_or_default())),
            numbers: book.numbers(),
        }
    }

    /// A number as a file has it, as a person does here.
    pub fn write(self, text: String) -> String {
        let here = self.numbers.write_plain(&text);
        match read(&here, self) == Input::parse(&text) {
            true => here,
            false => text,
        }
    }
}

/// What a cell has, for a person to change. Its number is written as this folio
/// does, if what is read back is the same.
pub(crate) fn text_to_edit(book: &Book, (id, row, column): (Id, u32, u32)) -> String {
    let text = book.text_to_edit(id, row, column);
    let habits = Habits::of(book);
    match book.input(id, row, column) {
        Input::Number(..) => habits.write(text),
        Input::Formula(_) => as_typed(&text, habits.numbers),
        _ => text,
    }
}

/// A formula that somebody typed as a file has it: `=SUM(A1;1,5)` is `=SUM(A1,1.5)` where
/// numbers have a decimal comma, as in Excel.
pub(crate) fn in_file(formula: &str, numbers: NumberFormat) -> String {
    translated(formula, numbers, true)
}

/// The other way.
pub(crate) fn as_typed(formula: &str, numbers: NumberFormat) -> String {
    translated(formula, numbers, false)
}

fn translated(formula: &str, numbers: NumberFormat, is_typed: bool) -> String {
    if numbers.decimal != ',' {
        return formula.into();
    }
    let mut whole = String::new();
    let mut in_braces = false;
    let mut rest = formula;
    while let Some(first) = rest.chars().next() {
        let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
        let mark = if is_typed { ',' } else { '.' };
        let starts_number = first.is_ascii_digit()
            || (first == mark || first == '.')
                && rest[1..].starts_with(|c: char| c.is_ascii_digit())
                && !whole
                    .ends_with(|c: char| is_word(c) || matches!(c, ')' | ']' | '"' | '\'' | '}'));
        let end = |found: Option<usize>| found.unwrap_or(rest.len());
        let length = if starts_number {
            let is_digit = |c: char| c.is_ascii_digit() || c == '.' || is_typed && c == ',';
            let length = end(rest.find(|c| !is_digit(c)));
            // `1;` and `1,` end with what separates.
            length - usize::from(length > 1 && rest[..length].ends_with(','))
        } else if matches!(first, '"' | '\'') {
            end(rest[1..].find(first).map(|at| at + 2))
        } else if first == '[' {
            let mut depth = 0;
            end(rest.char_indices().find_map(|(at, c)| {
                depth += i32::from(c == '[') - i32::from(c == ']');
                (depth == 0).then_some(at + 1)
            }))
        } else if is_word(first) {
            end(rest.find(|c| !is_word(c)))
        } else {
            first.len_utf8()
        };
        let (piece, after) = rest.split_at(length);
        match piece {
            _ if starts_number && !is_typed => whole += &piece.replace('.', ","),
            _ if starts_number => match piece.strip_prefix(',') {
                Some(decimals) => whole = whole + "." + decimals,
                None => {
                    let read = numbers.read(piece);
                    match read == piece {
                        true => whole += piece,
                        false => whole += &read.replace(',', ""),
                    }
                }
            },
            ";" if is_typed && !in_braces => whole.push(','),
            "\\" if is_typed && in_braces => whole.push(','),
            "," if !is_typed => whole.push(if in_braces { '\\' } else { ';' }),
            _ => whole += piece,
        }
        match piece {
            "{" => in_braces = true,
            "}" => in_braces = false,
            _ => {}
        }
        rest = after;
    }
    whole
}

/// Reads what was typed in a cell.
pub(crate) fn read(text: &str, habits: Habits) -> Input {
    let Habits { order, numbers } = habits;
    let trimmed = text.trim();
    if let Some(input) = number_as_excel_has_it(trimmed, habits) {
        return input;
    }
    let number = numbers.read(trimmed);
    if number != trimmed
        && let number @ Input::Number(..) = Input::parse(&number)
    {
        return number;
    }
    if let Some(formula) = trimmed.strip_prefix('=') {
        return Input::parse(&format!("={}", closed(&in_file(formula, numbers))));
    }
    // `+A1` and `-1300-380` start a formula as well.
    if let Some(sign @ ('+' | '-')) = trimmed.chars().next()
        && matches!(Input::parse(trimmed), Input::Text(_))
        && decimal_comma(trimmed).is_none()
    {
        let rest = &trimmed[1..];
        let sum = Some(in_english(rest, numbers)).filter(|sum| is_sum(sum));
        let rest = in_file(rest, numbers);
        if sum.is_some() || starts_formula(&rest) {
            let formula = closed(sum.as_deref().unwrap_or(&rest));
            return Input::Formula(match sign {
                '+' => formula,
                _ => format!("-{formula}"),
            });
        }
    }
    match Input::parse(trimmed) {
        Input::Text(_) if text.starts_with('\'') => Input::parse(text),
        Input::Text(_) => date(trimmed, order, numbers.words)
            .or_else(|| decimal_comma(trimmed).map(|text| Input::parse(&text)))
            .unwrap_or_else(|| Input::parse(text)),
        input => input,
    }
}

/// What a file has no spelling for and Excel reads as a number: `+5`, `(100)`, `$-5`, `5.`,
/// `1 1/2` and times such as `9:30 pm`.
fn number_as_excel_has_it(text: &str, habits: Habits) -> Option<Input> {
    let amount = |text: &str| {
        let is_plain = text.starts_with(|c: char| !matches!(c, '+' | '-' | '(' | '='));
        let is_plain =
            is_plain && !text.contains([':', '/']) && !text.contains(char::is_alphabetic);
        match read(text, habits) {
            Input::Number(number, format) if is_plain => Some((number, format)),
            _ => None,
        }
    };
    if let Some(rest) = text.strip_prefix('+') {
        let (number, format) = amount(rest)?;
        return Some(Input::Number(number, format));
    }
    if let Some(rest) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let (number, format) = amount(rest)?;
        return Some(Input::Number(-number, format));
    }
    if let Some((sign, rest)) = text.split_once('-')
        && matches!(sign, "$" | "€" | "£" | "¥")
        && rest.starts_with(|c: char| c.is_ascii_digit())
    {
        let (number, format) = amount(&format!("{sign}{rest}"))?;
        return Some(Input::Number(-number, format));
    }
    if let Some(whole) = text.strip_suffix('.')
        && whole
            .trim_start_matches('-')
            .bytes()
            .all(|b| b.is_ascii_digit())
        && let number @ Input::Number(..) = Input::parse(whole)
    {
        return Some(number);
    }
    fraction(text).or_else(|| clock(text, habits))
}

/// How one would type a number that was said, if engines write it in another way: `Five`,
/// `Minus 40` and `9.30 p.m.`.
pub(crate) fn spoken(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    if let Some(number) = small_number(&text) {
        return Some(number.to_string());
    }
    let is_number =
        |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit() || "$€£¥".contains(c));
    for minus in ["minus ", "menos ", "moins ", "meno "] {
        if let Some(rest) = text.strip_prefix(minus) {
            let number = small_number(rest).map(|number| number.to_string());
            let number = number.or_else(|| is_number(rest).then(|| rest.to_owned()))?;
            return Some(format!("-{number}"));
        }
    }
    let (time, half) = [("a.m", "am"), ("p.m", "pm")]
        .into_iter()
        .find_map(|(said, half)| {
            let time = text.trim_end_matches('.').strip_suffix(said)?;
            Some((time.trim_end(), half))
        })?;
    let is_time = is_number(time) && time.chars().all(|c| c.is_ascii_digit() || ".:".contains(c));
    let minutes = if time.contains(['.', ':']) { "" } else { ":00" };
    is_time.then(|| format!("{}{minutes} {half}", time.replace('.', ":")))
}

/// `1 1/2`. Without the whole number it is a date elsewhere, so that one stays a text.
fn fraction(text: &str) -> Option<Input> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => (-1., digits),
        None => (1., text),
    };
    let (whole, part) = digits.split_once(' ')?;
    let (over, under) = part.trim().split_once('/')?;
    let number = |text: &str, most: usize| {
        let is_number = text.len() <= most && text.bytes().all(|b| b.is_ascii_digit());
        is_number.then(|| text.parse::<f64>().ok()).flatten()
    };
    let (whole, over, under) = (number(whole, 9)?, number(over, 2)?, number(under, 2)?);
    let format = if under < 10. { "# ?/?" } else { "# ??/??" };
    (under > 0.).then(|| Input::Number(sign * (whole + over / under), Some(format.into())))
}

/// `9:30`, `10:30:15`, `9:30 pm`, `36:00` and a date before one of them.
fn clock(text: &str, habits: Habits) -> Option<Input> {
    let colon = text.find(':')?;
    let start = text[..colon].rfind(' ').map_or(0, |space| space + 1);
    let (day, time) = (text[..start].trim(), text[start..].to_ascii_lowercase());
    let (time, half) = match (time.strip_suffix("am"), time.strip_suffix("pm")) {
        (Some(time), _) => (time.trim_end(), Some(0)),
        (_, Some(time)) => (time.trim_end(), Some(12)),
        _ => (&*time, None),
    };
    let parts: Vec<&str> = time.split(':').collect();
    let two = |text: &str| {
        let is_two = text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit());
        is_two.then(|| text.parse::<u32>().ok()).flatten()
    };
    let hour = parts[0];
    if hour.is_empty() || hour.len() > 4 || !hour.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut hour: u32 = hour.parse().ok()?;
    let (minute, second) = match parts[1..] {
        [minute] => (two(minute)?, None),
        [minute, second] => (two(minute)?, Some(two(second)?)),
        _ => return None,
    };
    if let Some(half) = half {
        if !(1..=12).contains(&hour) {
            return None;
        }
        hour = hour % 12 + half;
    }
    if minute > 59 || second.is_some_and(|second| second > 59) || hour > 23 && !day.is_empty() {
        return None;
    }
    let mut format = match (half, second) {
        (Some(_), None) => "h:mm AM/PM",
        (Some(_), Some(_)) => "h:mm:ss AM/PM",
        (None, None) if hour > 23 => "[h]:mm",
        (None, Some(_)) if hour > 23 => "[h]:mm:ss",
        (None, None) => "hh:mm",
        (None, Some(_)) => "hh:mm:ss",
    }
    .to_owned();
    let seconds = hour * 3600 + minute * 60 + second.unwrap_or(0);
    let mut number = f64::from(seconds) / 86_400.;
    if !day.is_empty() {
        let Input::Number(serial, Some(of_day)) = read(day, habits) else {
            return None;
        };
        if !sheet_format::is_date_format(&of_day) {
            return None;
        }
        number += serial;
        format = format!("{of_day} {format}");
    }
    Some(Input::Number(number, Some(format)))
}

/// A sum with its numbers as a formula has them: `1.300,5-380` is `1300.5-380`.
fn in_english(text: &str, numbers: NumberFormat) -> String {
    let mut whole = String::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let is_digit = |c: char| c.is_ascii_digit() || c == '.' || c == ',';
        let end = match is_digit(first) {
            true => rest.find(|c| !is_digit(c)).unwrap_or(rest.len()),
            false => first.len_utf8(),
        };
        let (piece, after) = rest.split_at(end);
        whole += &match is_digit(first) {
            true => numbers.read(piece).replace(',', ""),
            false => piece.to_owned(),
        };
        rest = after;
    }
    whole
}

/// Whether each space is beside a sign, unlike those of `34 600 000` and `see note 3`.
fn is_spaced(text: &str) -> bool {
    let is_sign = |c: char| "+-*/^&,;<>=".contains(c);
    let words: Vec<&str> = text.split(' ').filter(|word| !word.is_empty()).collect();
    !text.starts_with(' ')
        && words.windows(2).all(|pair| {
            pair[0].ends_with(|c| is_sign(c) || c == '(')
                || pair[1].starts_with(|c| is_sign(c) || c == ')')
        })
}

/// `1300-380` and `(5 + 3) * 2`.
fn is_sum(text: &str) -> bool {
    let is_sign = |c: char| "+-*/^".contains(c);
    text.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '(')
        && text.ends_with(|c: char| c.is_ascii_digit() || c == ')' || c == '%')
        && text.contains(is_sign)
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || is_sign(c) || ".()% ".contains(c))
        && is_spaced(text)
}

fn starts_formula(rest: &str) -> bool {
    let first = rest.chars().next();
    let has_reference = rest
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '$')
        .any(|word| {
            let digits = word.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '$');
            digits.len() < word.len()
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
        });
    first.is_some_and(|c| c.is_ascii_alphanumeric() || c == '(' || c == '$')
        && is_spaced(rest)
        && (has_reference || rest.contains('('))
}

/// The formula of `-Price*2`, if what it names is there.
pub(crate) fn with_name(text: &str, is_name: &dyn Fn(&str) -> bool) -> Option<Input> {
    let text = text.trim();
    let rest = text.strip_prefix(['+', '-'])?;
    let mut words = rest.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '.');
    let is_formula = is_spaced(rest) && words.any(is_name);
    is_formula.then(|| Input::Formula(closed(text.strip_prefix('+').unwrap_or(text))))
}

/// A formula with the `)` that were left out at its end.
fn closed(formula: &str) -> String {
    let (mut open, mut quoted) = (0_i32, None);
    for c in formula.chars() {
        match (c, quoted) {
            ('"' | '\'', None) => quoted = Some(c),
            (c, Some(q)) if c == q => quoted = None,
            ('(', None) => open += 1,
            (')', None) => open -= 1,
            _ => {}
        }
    }
    let mut formula = formula.to_owned();
    if quoted == Some('"') {
        formula.push('"');
    }
    formula.extend(std::iter::repeat_n(')', open.max(0) as usize));
    formula
}

/// `1250,50` and `1.250,50` as `1250.50` and `1,250.50`. A comma before three
/// digits stands for thousands, so that one is not touched.
fn decimal_comma(text: &str) -> Option<String> {
    let digits = text.trim_matches(|c: char| !c.is_ascii_digit());
    let (whole, decimals) = digits.split_once(',')?;
    if decimals.contains([',', '.']) || decimals.is_empty() {
        return None;
    }
    let is_grouped = whole.contains('.');
    if !decimals.bytes().all(|b| b.is_ascii_digit()) || (!is_grouped && decimals.len() == 3) {
        return None;
    }
    let number = format!("{}.{decimals}", whole.replace('.', ","));
    let text = text.replacen(digits, &number, 1);
    matches!(Input::parse(&text), Input::Number(..)).then_some(text)
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

fn date(text: &str, order: DateOrder, words: DateWords) -> Option<Input> {
    // The whole date as the language of the folio has it: 5 de marzo de 2027.
    if words != DateWords::ENGLISH
        && let Some(date) = words.read(text)
        && words.write(date).to_lowercase() == text.to_lowercase()
    {
        use chrono::Datelike as _;
        let serial = date_serial(date.year(), date.month(), date.day())?;
        return Some(Input::Number(
            serial as f64,
            Some(words.names().long.into()),
        ));
    }
    // `-1,5-2` is a sum.
    if text.starts_with(['-', '+']) {
        return None;
    }
    let separator = text.chars().find(|c| matches!(c, '/' | '-' | '.' | ' '))?;
    let parts: Vec<&str> = text
        .split([separator, ','])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let number = |part: &str| -> Option<i32> {
        (part.len() <= 4 && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let year = |part: &str| -> Option<i32> {
        let value = number(part)?;
        match part.len() {
            4 => Some(value),
            // As others do: up to 29 is this century.
            1 | 2 => Some(value + if value < 30 { 2000 } else { 1900 }),
            _ => None,
        }
    };
    let month_name = |part: &str| {
        if words != DateWords::ENGLISH
            && let Some((month, is_whole)) = words.month(part)
        {
            return Some((month, !is_whole));
        }
        let part = part.to_ascii_lowercase();
        let index = MONTHS
            .iter()
            .position(|month| part.len() >= 3 && month.starts_with(&part));
        index.map(|index| (index as u32 + 1, part.len() == 3))
    };
    let build = |day: &str, month: u32, of: &str, format: String| {
        let day = u32::try_from(number(day)?).ok()?;
        let serial = date_serial(year(of)?, month, day)?;
        Some(Input::Number(serial as f64, Some(format)))
    };
    if let [a, b, c] = parts[..] {
        // 23 Dec 2026, and Dec 23, 2026.
        for (day, name, name_first) in [(a, b, false), (b, a, true)] {
            if let Some((month, short)) = month_name(name) {
                let name = if short { "mmm" } else { "mmmm" };
                let years = if c.len() == 4 { "yyyy" } else { "yy" };
                let format = match (name_first, separator) {
                    (true, _) => format!("{name} d, {years}"),
                    (false, separator) => format!("d{separator}{name}{separator}{years}"),
                };
                return build(day, month, c, format);
            }
        }
        if separator == ' ' {
            return None;
        }
        // With points only a whole date is one: 1.2.3 is a version.
        if separator == '.' && c.len() != 4 && c.len() != 2 {
            return None;
        }
        let part = |text: &str, letter: &str| letter.repeat(text.len().clamp(1, 4));
        let years = if a.len() == 4 || c.len() == 4 {
            "yyyy"
        } else {
            "yy"
        };
        let s = separator;
        if a.len() == 4 || order == DateOrder::Year && c.len() <= 2 {
            let format = format!("{years}{s}{}{s}{}", part(b, "m"), part(c, "d"));
            return build(c, u32::try_from(number(b)?).ok()?, a, format);
        }
        let (first, second) = (number(a)?, number(b)?);
        // The only way that makes sense, if there is just one.
        let month_first = match order {
            DateOrder::Month => first <= 12,
            _ => second > 12 && first <= 12,
        };
        return if month_first {
            let format = format!("{}{s}{}{s}{years}", part(a, "m"), part(b, "d"));
            build(b, first as u32, c, format)
        } else {
            let format = format!("{}{s}{}{s}{years}", part(a, "d"), part(b, "m"));
            build(a, second as u32, c, format)
        };
    }
    if let [name, of] = parts[..]
        && let Some((month, short)) = month_name(name)
        && of.len() == 4
    {
        let name = if short { "mmm" } else { "mmmm" };
        return build("1", month, of, format!("{name}{separator}yyyy"));
    }
    // 5 Jan and Jan 5 are of this year.
    if let [a, b] = parts[..]
        && matches!(separator, ' ' | '-')
    {
        for (day, name, name_first) in [(a, b, false), (b, a, true)] {
            if let Some((month, short)) = month_name(name)
                && day.len() <= 2
            {
                let name = if short { "mmm" } else { "mmmm" };
                let format = match name_first {
                    true => format!("{name}{separator}d"),
                    false => format!("d{separator}{name}"),
                };
                use chrono::Datelike as _;
                let year = chrono::Local::now().year().to_string();
                return build(day, month, &year, format);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usual(order: DateOrder) -> Habits {
        Habits {
            order,
            numbers: NumberFormat::ENGLISH,
        }
    }

    fn number(text: &str, order: DateOrder) -> (f64, Option<String>) {
        match read(text, usual(order)) {
            Input::Number(number, format) => (number, format),
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn dates_are_read_as_people_write_them() {
        use DateOrder::*;
        for (text, order, format) in [
            ("2026-12-23", Month, "yyyy-mm-dd"),
            ("23/12/2026", Day, "dd/mm/yyyy"),
            ("23/12/26", Month, "dd/mm/yy"),
            ("12/23/2026", Month, "mm/dd/yyyy"),
            ("12/23/2026", Day, "mm/dd/yyyy"),
            ("23.12.2026", Day, "dd.mm.yyyy"),
            ("23-Dec-26", Day, "d-mmm-yy"),
            ("23 December 2026", Day, "d mmmm yyyy"),
            ("Dec 23, 2026", Month, "mmm d, yyyy"),
            ("2026/12/23", Day, "yyyy/mm/dd"),
        ] {
            assert_eq!(number(text, order), (46379., Some(format.into())), "{text}");
        }
        // As the language of the folio has it, and English as well.
        let spanish = Habits {
            order: DateOrder::Day,
            numbers: NumberFormat::of(None, Some("es")),
        };
        for (text, format) in [
            ("23 de diciembre de 2026", r#"d "de" mmmm "de" yyyy"#),
            ("23 dic 2026", "d mmm yyyy"),
            ("23 diciembre 2026", "d mmmm yyyy"),
            ("23 December 2026", "d mmmm yyyy"),
        ] {
            let read = read(text, spanish);
            assert_eq!(read, Input::Number(46379., Some(format.into())), "{text}");
        }
        // The same text is another day in another place, and in another language.
        let order = |language| DateOrder::of_language(Some(language));
        let orders = ["es", "en-US", "en-GB", "ja", "sv-SE"].map(order);
        assert_eq!(orders, [Day, Month, Day, Year, Year].map(Some));
        assert_eq!(number("3/4/2026", Day).0, 46115.);
        assert_eq!(number("3/4/2026", Month).0, 46085.);
        assert_eq!(number("Jan 2027", Day).0, 46388.);
        for text in [
            "1.2.3",
            "31/2/2026",
            "3-4",
            "Dec 2, x",
            "A-12-2026",
            "Section 2 2026",
        ] {
            assert_eq!(read(text, usual(Day)), Input::Text(text.into()), "{text}");
        }
    }

    #[test]
    fn a_comma_can_stand_before_the_decimals() {
        for (text, value, format) in [
            ("1250,50", 1250.5, None),
            ("1.250,50", 1250.5, Some("#,##0.00")),
            ("-0,5", -0.5, None),
            ("12,5%", 0.125, Some("0.0%")),
            ("1,250", 1250., Some("#,##0")),
            ("1.250,50 €", 1250.5, Some("#,##0.00 €")),
        ] {
            assert_eq!(
                number(text, DateOrder::Day),
                (value, format.map(Into::into)),
                "{text}"
            );
        }
        assert_eq!(
            read("Smith, 5", usual(DateOrder::Day)),
            Input::Text("Smith, 5".into())
        );
    }

    #[test]
    fn a_number_that_is_edited_and_left_so_is_the_same() {
        for choice in NumberFormat::CHOICES {
            let habits = Habits {
                order: DateOrder::Day,
                numbers: NumberFormat::of(Some(choice), None),
            };
            let texts = [
                "1.234", "1234", "1234.5", "-0.125", "12.5%", "1.5E+20", "0.001",
            ];
            for text in texts {
                let here = habits.write(text.into());
                assert_eq!(read(&here, habits), Input::parse(text), "{choice}: {here}");
            }
        }
        let spanish = Habits {
            order: DateOrder::Day,
            numbers: NumberFormat::of(None, Some("es")),
        };
        assert_eq!(spanish.write("1.234".into()), "1,234");
        assert_eq!(read("1.234", spanish), Input::parse("1,234"));
        let day = Input::Number(46379., Some("dd.mm.yyyy".into()));
        assert_eq!(read("23.12.2026", spanish), day);
    }

    #[test]
    fn a_formula_is_closed_and_can_start_with_a_sign() {
        let formula = |text| match read(text, usual(DateOrder::Day)) {
            Input::Formula(formula) => formula,
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(formula("=SUM(A1:A3"), "SUM(A1:A3)");
        assert_eq!(formula("=IF(A1=\"(\",1,(2"), "IF(A1=\"(\",1,(2))");
        assert_eq!(formula("+A1*2"), "A1*2");
        assert_eq!(formula("-B2"), "-B2");
        assert_eq!(formula("-A1 + B1"), "-A1 + B1");
        assert_eq!(formula("-1300-380"), "-1300-380");
        assert_eq!(formula("+5*(2 + 1)"), "5*(2 + 1)");
        for text in ["-", "- see note 3", "+34 600 000", "-5-", "-x", "'=A1"] {
            assert!(
                matches!(read(text, usual(DateOrder::Day)), Input::Text(_)),
                "{text}"
            );
        }
        assert_eq!(read(" 5 ", usual(DateOrder::Day)), Input::Number(5., None));
        assert_eq!(
            read(" a ", usual(DateOrder::Day)),
            Input::Text(" a ".into())
        );
    }

    #[test]
    fn a_formula_has_the_decimals_of_who_writes_it() {
        let spanish = NumberFormat::of(None, Some("es"));
        for (typed, file) in [
            ("=1,5+2", "=1.5+2"),
            ("=SUMA.X(A1;1,5;-0,25)*$B$2", "=SUMA.X(A1,1.5,-0.25)*$B$2"),
            (
                "=IF(A1>=0,5;\"a,b;1.5\";'Q1, 2.5'!B2)",
                "=IF(A1>=0.5,\"a,b;1.5\",'Q1, 2.5'!B2)",
            ),
            ("=SUM({1,5\\2;3\\4})", "=SUM({1.5,2;3,4})"),
            (
                "=Work[[Net, due]]*price.total",
                "=Work[[Net, due]]*price.total",
            ),
            ("=1,5E3+F(;2)", "=1.5E3+F(,2)"),
        ] {
            assert_eq!(in_file(typed, spanish), file);
            assert_eq!(as_typed(file, spanish), typed);
        }
        // What has only one meaning is read too.
        assert_eq!(
            in_file("=ROUND(A1,2)+,5+1.300,5+1.5", spanish),
            "=ROUND(A1,2)+.5+1300.5+1.5"
        );
        assert_eq!(in_file("=PMT(0,05;", spanish), "=PMT(0.05,");
        assert_eq!(in_file("=F(1;2)", NumberFormat::ENGLISH), "=F(1;2)");
    }

    #[test]
    fn numbers_that_are_said_are_typed() {
        for (said, typed) in [
            ("Five", "5"),
            ("Twenty-five", "25"),
            ("Minus 40", "-40"),
            ("menos 12,5", "-12,5"),
            ("9.30 a.m", "9:30 am"),
            ("9 p.m.", "9:00 pm"),
        ] {
            assert_eq!(spoken(said).as_deref(), Some(typed), "{said}");
        }
        for text in ["Five men", "Minus the rent", "1200", "At 9 a.m.", "Menos"] {
            assert_eq!(spoken(text), None, "{text}");
        }
    }

    #[test]
    fn numbers_are_read_as_excel_reads_them() {
        for (text, value, format) in [
            ("+5", 5., None),
            ("(100)", -100., None),
            ("(1,250.50)", -1250.5, Some("#,##0.00")),
            ("$-5", -5., Some("$#,##0")),
            ("5.", 5., None),
            ("1 1/2", 1.5, Some("# ?/?")),
            ("9:30", 0.395_833_333_333_333_3, Some("hh:mm")),
            ("9:30 pm", 0.895_833_333_333_333_4, Some("h:mm AM/PM")),
            ("12:00 am", 0., Some("h:mm AM/PM")),
            ("06:00:00", 0.25, Some("hh:mm:ss")),
            ("36:00", 1.5, Some("[h]:mm")),
            ("23/12/2026 6:00", 46379.25, Some("dd/mm/yyyy hh:mm")),
        ] {
            let read = number(text, DateOrder::Day);
            assert_eq!(read, (value, format.map(Into::into)), "{text}");
        }
        use chrono::Datelike as _;
        let year = chrono::Local::now().year();
        let day = |month, day| date_serial(year, month, day).unwrap() as f64;
        assert_eq!(
            number("5 Jan", DateOrder::Day),
            (day(1, 5), Some("d mmm".into()))
        );
        assert_eq!(
            number("March 3", DateOrder::Day),
            (day(3, 3), Some("mmmm d".into()))
        );
        for text in [
            "1/2", "3-4", "16:9", "(see 3)", "5 x", "10:75", "May", "(A1)", "1 000",
        ] {
            let read = read(text, usual(DateOrder::Day));
            assert_eq!(read, Input::Text(text.into()), "{text}");
        }
        let spanish = Habits {
            order: DateOrder::Day,
            numbers: NumberFormat::of(None, Some("es")),
        };
        let sum = Input::Formula("-1300.5-380".into());
        assert_eq!(read("-1.300,5-380", spanish), sum);
        assert_eq!(read("-1,5-2", spanish), Input::Formula("-1.5-2".into()));
        let is_name = |name: &str| name == "Price";
        let named = Input::Formula("-Price*2".into());
        assert_eq!(with_name("-Price*2", &is_name), Some(named));
        assert_eq!(with_name("- Price", &is_name), None);
    }
}
