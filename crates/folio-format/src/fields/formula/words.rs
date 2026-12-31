use super::{Currency, FormulaError};

const SMALL: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

fn triplet(n: u64) -> String {
    let rest = (n % 100) as usize;
    let mut text = String::new();
    if n >= 100 {
        text = format!("{} hundred", SMALL[(n / 100) as usize]);
        if rest == 0 {
            return text;
        }
        text.push_str(" and ");
    }
    if rest < 20 {
        text.push_str(SMALL[rest]);
    } else {
        text.push_str(TENS[rest / 10]);
        if !rest.is_multiple_of(10) {
            text.push('-');
            text.push_str(SMALL[rest % 10]);
        }
    }
    text
}

/// The number below a hundred that these words say, such as `twenty-five`.
pub fn small_number(words: &str) -> Option<u64> {
    let words = words.replace(' ', "-");
    (0..100).find(|number| triplet(*number) == words)
}

fn integer(n: u64) -> Result<String, FormulaError> {
    if n > 999_999_999_999 {
        return Err(FormulaError::Range);
    }
    if n == 0 {
        return Ok(SMALL[0].into());
    }
    let mut text = String::new();
    for (unit, multiplier) in [
        (" billion", 1_000_000_000),
        (" million", 1_000_000),
        (" thousand", 1_000),
        ("", 1),
    ] {
        let group = n / multiplier % 1000;
        if group == 0 {
            continue;
        }
        if !text.is_empty() {
            text.push_str(if multiplier == 1 && group < 100 {
                " and "
            } else {
                " "
            });
        }
        text.push_str(&triplet(group));
        text.push_str(unit);
    }
    Ok(text)
}

fn parts(text: &str) -> Result<(&str, u64, &str), FormulaError> {
    let (sign, absolute) = text
        .strip_prefix('-')
        .map_or(("", text), |value| ("minus ", value));
    let (whole, fraction) = absolute.split_once('.').unwrap_or((absolute, ""));
    Ok((
        sign,
        whole.parse().map_err(|_| FormulaError::Range)?,
        fraction,
    ))
}

pub(super) fn number(text: &str) -> Result<String, FormulaError> {
    let (sign, whole, fraction) = parts(text)?;
    let mut text = format!("{sign}{}", integer(whole)?);
    if !fraction.is_empty() {
        text.push_str(" point");
        for digit in fraction.bytes() {
            text.push(' ');
            text.push_str(SMALL[(digit - b'0') as usize]);
        }
    }
    Ok(text)
}

pub(super) fn money(text: &str, currency: &Currency) -> Result<String, FormulaError> {
    let (major, majors, minor, minors) = match currency.code() {
        "GBP" => ("pound", "pounds", "penny", "pence"),
        "USD" => ("US dollar", "US dollars", "cent", "cents"),
        "EUR" => ("euro", "euros", "cent", "cents"),
        "JPY" => ("yen", "yen", "", ""),
        _ => {
            let amount = if text.contains('.') {
                text.trim_end_matches('0').trim_end_matches('.')
            } else {
                text
            };
            return Ok(format!("{} {}", number(amount)?, currency.code()));
        }
    };
    let (sign, whole, fraction) = parts(text)?;
    let mut text = format!(
        "{sign}{} {}",
        integer(whole)?,
        if whole == 1 { major } else { majors }
    );
    let fraction: u64 = fraction.parse().unwrap_or(0);
    if fraction != 0 {
        text.push_str(&format!(
            " and {fraction} {}",
            if fraction == 1 { minor } else { minors }
        ));
    }
    Ok(text)
}
