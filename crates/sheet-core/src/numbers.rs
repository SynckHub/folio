//! Finds the numbers of a text that are not in what it was made from. It is for
//! people to look at, so what is easily right, such as a date, a count of a few
//! or a number that was rounded, is not among them.

/// A number that a text says.
struct Said<'a> {
    /// As it is written, with its sign for money and its `%`.
    text: &'a str,
    /// What it can mean, as `1.250` does, each with how much its last digit is.
    values: Vec<(f64, f64)>,
    /// It says nothing about an amount: a year, a date or the number of a line.
    is_free: bool,
}

/// The numbers that a text can use.
#[derive(Default)]
pub(crate) struct Known(Vec<f64>);

impl Known {
    pub fn add(&mut self, number: f64) {
        self.0.push(number.abs());
    }

    pub fn add_text(&mut self, text: &str) {
        for said in numbers_in(text) {
            self.0.extend(said.values.iter().map(|(value, _)| value));
        }
    }

    /// Whether one of them is this one, or is rounded to it.
    fn has(&self, (value, unit): (f64, f64)) -> bool {
        let room = unit / 2. + value.abs() * 1e-9;
        self.0.iter().any(|known| (known - value).abs() <= room)
    }
}

/// The numbers that are not known, each once, as they are written.
pub(crate) fn unknown_numbers(text: &str, known: &Known) -> Vec<String> {
    let mut unknown: Vec<String> = Vec::new();
    for said in numbers_in(text) {
        let is_known = said.is_free || said.values.iter().any(|value| known.has(*value));
        if !is_known && !unknown.iter().any(|text| text == said.text) {
            unknown.push(said.text.into());
        }
    }
    unknown
}

/// The next words that make a number so many times larger.
const TIMES: [(&str, f64); 9] = [
    ("k", 1e3),
    ("thousand", 1e3),
    ("m", 1e6),
    ("mn", 1e6),
    ("million", 1e6),
    ("b", 1e9),
    ("bn", 1e9),
    ("billion", 1e9),
    ("trillion", 1e12),
];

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

fn is_month(word: &str) -> bool {
    let word = word.to_lowercase();
    let mut months = MONTHS.iter();
    word.len() >= 3 && months.any(|month| *month == word || word == month[..3] || word == "sept")
}

fn is_digit(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_digit())
}

fn numbers_in(text: &str) -> Vec<Said<'_>> {
    let mut numbers = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find(|c: char| c.is_ascii_digit()) {
        let start = at + found;
        // `Q1` and `A4` are names.
        let before = text[..start].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            let rest = &text[start..];
            let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
            at = end.map_or(text.len(), |end| start + end);
            continue;
        }
        let mut end = start;
        let mut chars = text[start..].char_indices().peekable();
        while let Some((index, c)) = chars.next() {
            let goes_on = c.is_ascii_digit()
                || ".,'’:/-\u{a0}\u{202f}".contains(c)
                    && is_digit(chars.peek().map(|(_, next)| *next));
            if !goes_on {
                break;
            }
            end = start + index + c.len_utf8();
        }
        at = end;
        let whole = &text[start..end];
        let parts: Vec<&str> = whole.split([':', '/', '-']).collect();
        let is_range = whole.contains('-') && parts.len() == 2 && !is_year(parts[0]);
        if parts.len() > 1 && !is_range {
            let values = parts.iter().flat_map(|part| values_of(part)).collect();
            numbers.push(Said {
                text: whole,
                values,
                is_free: true,
            });
            continue;
        }
        let mut from = start;
        for part in &parts {
            numbers.push(number(text, from, from + part.len()));
            from += part.len() + 1;
        }
    }
    numbers
}

fn is_year(digits: &str) -> bool {
    digits.len() == 4
        && digits
            .parse()
            .is_ok_and(|year: u32| (1900..=2100).contains(&year))
}

/// The number between two places of a text, with what stands around it.
fn number(text: &str, start: usize, end: usize) -> Said<'_> {
    let digits = &text[start..end];
    let mut values = values_of(digits);
    let after = &text[end..];
    let before = text[..start].trim_end_matches([' ', '\u{a0}']);
    let money = before.chars().next_back().filter(|c| "£$€¥".contains(*c));
    let first = money.map_or(start, |sign| before.len() - sign.len_utf8());
    // The word that follows, right there or after a space.
    let is_apart = after.starts_with([' ', '\u{a0}']);
    let next = after.trim_start_matches([' ', '\u{a0}']);
    let word = |text: &str| {
        text.find(|c: char| !c.is_alphabetic())
            .unwrap_or(text.len())
    };
    let next_word = &next[..word(next)];
    let lower = next_word.to_lowercase();
    let to_word = text.len() - next.len();
    let mut last = end;
    let is_percent = next.starts_with('%') || lower == "percent" || next.starts_with("per cent");
    if is_percent {
        if next.starts_with('%') {
            last = to_word + 1;
        }
        let parts = values.clone().into_iter();
        values.extend(parts.map(|(value, unit)| (value / 100., unit / 100.)));
    }
    let times = TIMES.iter().find(|(word, _)| *word == lower);
    if let Some((_, times)) = times {
        last = to_word + next_word.len();
        let more = values.clone().into_iter();
        // `5 m` can be metres.
        values.extend(more.map(|(value, unit)| (value * times, unit * times)));
    }
    let is_plain = digits.bytes().all(|b| b.is_ascii_digit()) && !is_percent && times.is_none();
    let small: Option<u32> = digits.parse().ok().filter(|_| is_plain && money.is_none());
    let attached = |words: &[&str]| !is_apart && words.contains(&&*lower);
    let is_day = |number: u32| {
        let of = next.strip_prefix("of ").unwrap_or(next);
        let before = before.trim_end_matches(',');
        let start = before.rfind(|c: char| !c.is_alphabetic());
        let word_before = &before[start.map_or(0, |at| {
            at + before[at..].chars().next().map_or(1, char::len_utf8)
        })..];
        number <= 31 && (is_month(&of[..word(of)]) || is_month(word_before))
    };
    let line = text[..start].rsplit('\n').next().unwrap_or_default();
    let starts_item =
        line.trim().is_empty() && (after.starts_with(". ") || after.starts_with(") "));
    let is_free = values.is_empty()
        || values.iter().any(|(value, _)| *value == 0.)
        || attached(&["st", "nd", "rd", "th", "am", "pm"])
        || small
            .is_some_and(|number| number <= 12 || is_year(digits) || is_day(number) || starts_item);
    Said {
        text: &text[first..last],
        values,
        is_free,
    }
}

/// What digits with their signs can mean, each with how much the last digit
/// that says something is. Nothing if they are no number, as in `1.2.3`.
fn values_of(digits: &str) -> Vec<(f64, f64)> {
    let digits: String = digits
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
        .collect();
    let read = |decimal: Option<usize>| {
        let plain = |text: &str| text.replace(['.', ','], "");
        let (whole, part) = match decimal {
            Some(at) => (plain(&digits[..at]), plain(&digits[at + 1..])),
            None => (plain(&digits), String::new()),
        };
        let value: f64 = format!("{whole}.{part}0").parse().unwrap_or_default();
        let unit = match part.is_empty() {
            false => 0.1f64.powi(part.len() as i32),
            // 4,100 can be rounded to hundreds, and 4,000 too, but not more.
            true => {
                let zeros = whole.len() - whole.trim_end_matches('0').len();
                10f64.powi(zeros.min(whole.len().saturating_sub(2)) as i32)
            }
        };
        (value, unit)
    };
    let signs: Vec<(usize, char)> = digits
        .match_indices(['.', ','])
        .map(|(at, sign)| (at, sign.chars().next().unwrap_or('.')))
        .collect();
    let has_groups = |signs: &[(usize, char)], end: usize| {
        let ends = signs.iter().skip(1).map(|(at, _)| *at).chain([end]);
        signs.iter().zip(ends).all(|((at, _), end)| end - at == 4)
    };
    match &signs[..] {
        [] => vec![read(None)],
        [(at, _)] if digits.len() - at == 4 && !digits.starts_with('0') => {
            vec![read(None), read(Some(*at))]
        }
        [(at, _)] => vec![read(Some(*at))],
        [groups @ .., (at, last)] => {
            let is_same = groups.iter().all(|(_, sign)| sign == last);
            if is_same && has_groups(&signs, digits.len()) {
                vec![read(None)]
            } else if !is_same
                && groups.iter().all(|(_, sign)| sign != last)
                && has_groups(groups, *at)
            {
                vec![read(Some(*at))]
            } else {
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_that_nobody_gave_is_found() {
        let mut known = Known::default();
        for number in [1500., 4096.4, 0.1234, -320., 46329., 2_150_000., 0.05] {
            known.add(number);
        }
        known.add_text("Alder, invoice 2217 of 2026-11-23, £75.50");
        for (text, unknown) in [
            // As they are, and rounded.
            ("Alder owes £1,500, or £1500.00.", ""),
            ("About 4,100, or 4,096, or £4.1k", ""),
            ("It is 12% or 12.3 %, and 5 percent.", ""),
            ("£2.2 million, 2.15m and 2,150,000", ""),
            ("A loss of -320 and (£75.5), or 1.500 in Spain", ""),
            // What is no amount.
            ("In 2025 there were 3, and 12 the year before.", ""),
            ("On 3 November, 30 June 2027, on March 31, the 21st", ""),
            ("23 de noviembre, 2026-11-23, 3/11/2026, 10:30, 2026-27", ""),
            ("Q3, A4 and FY2031 for invoice 2217, version 1.20.3", ""),
            ("13. One\n14) Two", ""),
            ("Nobody owes £0 or 0%", ""),
            // The others.
            ("Alder owes £4,200.", "£4,200"),
            ("4,096.5 and 4,096.5 again", "4,096.5"),
            ("It grew by 7%, or £7", "7%|£7"),
            ("From 100-200", "100|200"),
            ("13 of them, 37 % and 3.2 million", "13|37 %|3.2 million"),
            ("£1,600.", "£1,600"),
        ] {
            assert_eq!(unknown_numbers(text, &known).join("|"), unknown, "{text}");
        }
    }
}
