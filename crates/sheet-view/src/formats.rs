//! How numbers are written: `#,##0.00`, `0%`, `dd/mm/yyyy`.
use folio_format::{Currency, DateOrder, DateWords, NumberFormat};

use crate::typed::Habits;

/// Where the digits after the point of a format are, or would be.
fn decimals_of(section: &str) -> Option<(usize, usize, usize)> {
    let mut chars = section.char_indices();
    let (mut end, mut point, mut count) = (None, None, 0);
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' | '_' | '*' => drop(chars.next()),
            '"' => drop(chars.find(|(_, c)| *c == '"')),
            '[' => drop(chars.find(|(_, c)| *c == ']')),
            'E' | 'e' | '/' => break,
            '0' | '#' | '?' => {
                end = Some(at + 1);
                if point.is_some() {
                    count += 1;
                }
            }
            '.' if point.is_none() && end.is_some() => point = Some(at),
            _ => {}
        }
    }
    let end = end?;
    Some((
        point.unwrap_or(end),
        end.max(point.map_or(0, |at| at + 1)),
        count,
    ))
}

/// A format with one more decimal, or one less.
pub(crate) fn with_decimals(format: &str, more: bool, shown: &str) -> String {
    if format.is_empty() || format.eq_ignore_ascii_case("general") {
        let places = shown.rsplit_once('.').map_or(0, |(_, decimals)| {
            decimals.chars().take_while(char::is_ascii_digit).count()
        });
        let places = if more {
            places + 1
        } else {
            places.saturating_sub(1)
        };
        return match places {
            0 => "0".into(),
            places => format!("0.{}", "0".repeat(places)),
        };
    }
    let mut sections = vec![String::new()];
    let mut quoted = false;
    for c in format.chars() {
        quoted ^= c == '"';
        if c == ';' && !quoted {
            sections.push(String::new());
        } else {
            sections.last_mut().expect("there is one").push(c);
        }
    }
    for section in &mut sections {
        let Some((start, end, count)) = decimals_of(section) else {
            continue;
        };
        let places = if more {
            (count + 1).min(15)
        } else {
            count.saturating_sub(1)
        };
        let decimals = match places {
            0 => String::new(),
            places => format!(".{}", "0".repeat(places)),
        };
        section.replace_range(start..end, &decimals);
    }
    sections.join(";")
}

/// Whole numbers with those below zero in brackets, and a dash for nothing.
pub(crate) const ACCOUNTING: &str = "#,##0_);(#,##0);\"–\"_)";

/// What a number is, as the panel offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    General,
    Number,
    Money,
    Accounting,
    Percent,
    Date,
    Time,
    Fraction,
    Scientific,
    Text,
    /// Of a cell and not of its number, so that no format says them.
    YesNo,
    TickBox,
}

impl Kind {
    pub const ALL: [Self; 12] = [
        Self::General,
        Self::Number,
        Self::Money,
        Self::Accounting,
        Self::Percent,
        Self::Fraction,
        Self::Date,
        Self::Time,
        Self::Scientific,
        Self::Text,
        Self::YesNo,
        Self::TickBox,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "as-general",
            Self::Number => "as-number",
            Self::Money => "as-money",
            Self::Accounting => "as-accounting",
            Self::Percent => "as-percent",
            Self::Date => "as-date",
            Self::Time => "as-time",
            Self::Fraction => "as-fraction",
            Self::Scientific => "as-scientific",
            Self::Text => "as-text",
            Self::YesNo => "as-yes-no",
            Self::TickBox => "as-tick-box",
        }
    }

    pub fn has_decimals(self) -> bool {
        self.has_negatives() || matches!(self, Self::Accounting | Self::Scientific)
    }

    pub fn has_negatives(self) -> bool {
        matches!(self, Self::Number | Self::Money | Self::Percent)
    }
}

/// How a number below zero looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Below {
    Minus,
    Red,
    Brackets,
    RedBrackets,
}

impl Below {
    pub const ALL: [Self; 4] = [Self::Minus, Self::Red, Self::Brackets, Self::RedBrackets];
}

/// A number format as somebody chooses it, and not as its code says it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Style {
    pub kind: Kind,
    pub decimals: usize,
    /// Between thousands stands a sign.
    pub groups: bool,
    pub below: Below,
    /// The code of the money, such as `EUR`.
    pub currency: String,
    /// The sign of the money stands before the number.
    pub sign_first: bool,
    /// Of a date, a time or a fraction, which has no parts to choose.
    code: String,
}

pub(crate) const FRACTIONS: [&str; 6] = ["# ?/?", "# ??/??", "# ?/2", "# ?/4", "# ?/8", "# ??/100"];
pub(crate) const TIMES: [&str; 4] = ["hh:mm", "hh:mm:ss", "h:mm AM/PM", "[h]:mm"];

/// The dates that are usual in a folio with these words.
pub(crate) fn dates(order: DateOrder, words: DateWords) -> Vec<String> {
    let mut long = words.names().long;
    let mut middle = "d mmm yyyy";
    if words == DateWords::ENGLISH && order == DateOrder::Month {
        (long, middle) = ("mmmm d, yyyy", "mmm d, yyyy");
    }
    let short = order.format();
    let mut dates = vec![short.to_owned(), long.to_owned()];
    // These say the year first, and have other words between.
    if !long.starts_with('y') {
        dates.insert(1, middle.into());
        dates.push(format!("dddd, {long}"));
        dates.push("mmmm yyyy".into());
        dates.push(
            if middle.starts_with('d') {
                "d mmm"
            } else {
                "mmm d"
            }
            .into(),
        );
    }
    if short != "yyyy-mm-dd" {
        dates.push("yyyy-mm-dd".into());
    }
    dates.push(format!("{short} hh:mm"));
    dates
}

impl Style {
    /// The usual one of a kind.
    pub fn usual(kind: Kind, Habits { order, numbers }: Habits, locale: &str) -> Self {
        let currency = currency_of(locale);
        let code = match kind {
            Kind::Date => order.format(),
            Kind::Time => TIMES[0],
            Kind::Fraction => FRACTIONS[0],
            _ => "",
        };
        Self {
            kind,
            decimals: match kind {
                Kind::Number | Kind::Scientific => 2,
                Kind::Money => digits_of(currency),
                _ => 0,
            },
            groups: kind == Kind::Number,
            below: Below::Minus,
            currency: currency.into(),
            sign_first: numbers.is_sign_first,
            code: code.into(),
        }
    }

    /// Another currency, with the decimals that it has.
    pub fn with_currency(mut self, code: &str, numbers: NumberFormat) -> Self {
        self.currency = code.into();
        self.decimals = digits_of(code);
        self.sign_first = numbers.is_sign_first;
        self
    }

    pub fn code(&self) -> String {
        let decimals = match self.decimals {
            0 => String::new(),
            places => format!(".{}", "0".repeat(places)),
        };
        let whole = if self.groups { "#,##0" } else { "0" };
        let number = match self.kind {
            Kind::General | Kind::YesNo | Kind::TickBox => return "general".into(),
            Kind::Text => return "@".into(),
            Kind::Date | Kind::Time | Kind::Fraction => return self.code.clone(),
            Kind::Accounting => {
                return format!("#,##0{decimals}_);(#,##0{decimals});\"–\"_)");
            }
            Kind::Scientific => return format!("0{decimals}E+00"),
            Kind::Number => format!("{whole}{decimals}"),
            Kind::Percent => format!("{whole}{decimals}%"),
            Kind::Money => {
                let sign = sign_of(&self.currency);
                let is_word = sign == self.currency;
                match (self.sign_first, sign) {
                    (true, "$") => format!("$#,##0{decimals}"),
                    (true, sign) if is_word => format!("[${sign} ]#,##0{decimals}"),
                    (true, sign) => format!("[${sign}]#,##0{decimals}"),
                    (false, sign) => format!("#,##0{decimals} [${sign}]"),
                }
            }
        };
        match self.below {
            // A sign of money would else stand before the minus.
            Below::Minus if self.kind == Kind::Money => format!("{number};-{number}"),
            Below::Minus => number,
            Below::Red => format!("{number};[Red]-{number}"),
            Below::Brackets => format!("{number}_);({number})"),
            Below::RedBrackets => format!("{number}_);[Red]({number})"),
        }
    }

    /// What a code says. Nothing for one that somebody wrote in another way.
    pub fn read(format: &str) -> Option<Self> {
        if format.is_empty() || format.eq_ignore_ascii_case("general") {
            return Some(Self::usual(Kind::General, Habits::default(), ""));
        }
        let of = |kind| Self {
            code: format.into(),
            ..Self::usual(kind, Habits::default(), "")
        };
        if format == "@" {
            return Some(of(Kind::Text));
        }
        if FRACTIONS.contains(&format) {
            return Some(of(Kind::Fraction));
        }
        if sheet_format::is_date_format(format) {
            let is_date = format.contains(['y', 'd']) || format.contains("mmm");
            return Some(of(if is_date { Kind::Date } else { Kind::Time }));
        }
        let plain = plain(format);
        let first = format.split(';').next().unwrap_or_default();
        let (start, _, decimals) = decimals_of(first)?;
        let sign = CURRENCIES
            .iter()
            .map(|(code, _)| *code)
            .chain(code_in(first))
            // `$` is also in `A$`.
            .filter(|code| self::plain(first).contains(sign_of(code)))
            .max_by_key(|code| sign_of(code).len());
        let kind = if format.contains('–') {
            Kind::Accounting
        } else if format.contains('E') && sign.is_none() {
            Kind::Scientific
        } else if format.contains('%') {
            Kind::Percent
        } else if sign.is_some() {
            Kind::Money
        } else {
            Kind::Number
        };
        let below = match (format.contains("[Red]"), format.contains('(')) {
            (false, false) => Below::Minus,
            (true, false) => Below::Red,
            (false, true) => Below::Brackets,
            (true, true) => Below::RedBrackets,
        };
        let currency = sign.unwrap_or("USD");
        let at = first.find(sign_of(currency));
        let style = Self {
            decimals,
            groups: first.contains("#,##0"),
            below,
            currency: currency.into(),
            sign_first: at.is_none_or(|at| at < start),
            ..of(kind)
        };
        (self::plain(&style.code()) == plain).then_some(style)
    }
}

/// A code without what only says it in another way: `\(` and `"("` are `(`,
/// `[$€-2]` is `€`, and `_)` is a little room.
fn plain(format: &str) -> String {
    let mut plain = String::new();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' | '"' => {}
            '_' => drop(chars.next()),
            '[' if chars.peek() == Some(&'$') => {
                let sign: String = chars.by_ref().skip(1).take_while(|c| *c != ']').collect();
                plain.push_str(sign.split('-').next().unwrap_or_default());
            }
            c => plain.push(c),
        }
    }
    plain
}

/// The code of a currency that has no sign, as in `[$MAD ]`.
fn code_in(section: &str) -> Option<&str> {
    let (_, rest) = section.split_once("[$")?;
    let code = rest.split([']', '-']).next()?.trim();
    Currency::new(code).map(|_| code)
}

fn sign_of(code: &str) -> &str {
    let currency = Currency::new(code);
    currency
        .and_then(|currency| currency.symbol())
        .unwrap_or(code)
}

fn digits_of(code: &str) -> usize {
    Currency::new(code).map_or(2, |currency| currency.digits())
}

/// The money that the list offers, and what it is called.
pub(crate) const CURRENCIES: [(&str, &str); 34] = [
    ("AED", "currency-aed"),
    ("ARS", "currency-ars"),
    ("AUD", "currency-aud"),
    ("BRL", "currency-brl"),
    ("CAD", "currency-cad"),
    ("CHF", "currency-chf"),
    ("CLP", "currency-clp"),
    ("CNY", "currency-cny"),
    ("COP", "currency-cop"),
    ("CZK", "currency-czk"),
    ("DKK", "currency-dkk"),
    ("EUR", "currency-eur"),
    ("GBP", "currency-gbp"),
    ("HKD", "currency-hkd"),
    ("HUF", "currency-huf"),
    ("IDR", "currency-idr"),
    ("ILS", "currency-ils"),
    ("INR", "currency-inr"),
    ("JPY", "currency-jpy"),
    ("KRW", "currency-krw"),
    ("MXN", "currency-mxn"),
    ("NOK", "currency-nok"),
    ("NZD", "currency-nzd"),
    ("PEN", "currency-pen"),
    ("PLN", "currency-pln"),
    ("RON", "currency-ron"),
    ("SAR", "currency-sar"),
    ("SEK", "currency-sek"),
    ("SGD", "currency-sgd"),
    ("TRY", "currency-try"),
    ("UAH", "currency-uah"),
    ("USD", "currency-usd"),
    ("UYU", "currency-uyu"),
    ("ZAR", "currency-zar"),
];

/// The money of the place where this computer is.
pub(crate) fn currency_of(locale: &str) -> &'static str {
    let region = locale
        .split(['-', '_', '.'])
        .skip(1)
        .find(|part| part.len() == 2)
        .unwrap_or("US")
        .to_uppercase();
    match &*region {
        "AT" | "BE" | "CY" | "DE" | "EE" | "ES" | "FI" | "FR" | "GR" | "HR" | "IE" | "IT"
        | "LT" | "LU" | "LV" | "MT" | "NL" | "PT" | "SI" | "SK" => "EUR",
        "LI" => "CHF",
        // The code of most currencies starts with that of the country.
        region => CURRENCIES
            .iter()
            .map(|(code, _)| *code)
            .find(|code| code.starts_with(region))
            .unwrap_or("USD"),
    }
}

/// Codes to start from, and what they are for.
pub(crate) const EXAMPLES: [(&str, &str, f64); 6] = [
    ("0.0\"x\"", "example-multiple", 2.5),
    ("0\" days\"", "example-words", 30.),
    ("00000", "example-zeros", 42.),
    ("+0.0%;-0.0%;0.0%", "example-plus", 0.125),
    ("#,##0,\"k\"", "example-thousands", 12500.),
    ("#,##0;-#,##0;\"–\"", "example-dash", 0.),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_format_gets_more_and_fewer_decimals() {
        let more = |format| with_decimals(format, true, "");
        let fewer = |format| with_decimals(format, false, "");
        assert_eq!(more("#,##0"), "#,##0.0");
        assert_eq!(more("#,##0.00"), "#,##0.000");
        assert_eq!(fewer("#,##0.0"), "#,##0");
        assert_eq!(fewer("#,##0"), "#,##0");
        assert_eq!(more("0%"), "0.0%");
        assert_eq!(fewer("0.00%"), "0.0%");
        assert_eq!(
            more("$#,##0.00;[Red]($#,##0.00);\"-\"??"),
            "$#,##0.000;[Red]($#,##0.000);\"-\"??.0"
        );
        assert_eq!(more("0.0\"x\""), "0.00\"x\"");
        assert_eq!(more("#,##0 [$€]"), "#,##0.0 [$€]");
        assert_eq!(more("dd/mm/yyyy"), "dd/mm/yyyy");
        assert_eq!(with_decimals("general", true, "3.25"), "0.000");
        assert_eq!(with_decimals("", false, "3.25"), "0.0");
        assert_eq!(with_decimals("", false, "3"), "0");
    }

    #[test]
    fn a_style_reads_back_from_its_code() {
        let habits = Habits {
            order: DateOrder::Day,
            numbers: NumberFormat::of(None, Some("es")),
        };
        let mut tried = 0;
        for kind in &Kind::ALL[..10] {
            let kind = *kind;
            for decimals in 0..=6 {
                for below in Below::ALL {
                    for (currency, _) in CURRENCIES.iter().chain([&("MAD", "")]) {
                        for sign_first in [true, false] {
                            let mut style = Style::usual(kind, habits, "es-ES");
                            if kind.has_decimals() {
                                style.decimals = decimals;
                            }
                            if kind.has_negatives() {
                                style.below = below;
                            }
                            if kind == Kind::Money {
                                style.currency = (*currency).into();
                                style.sign_first = sign_first;
                            }
                            let read = Style::read(&style.code());
                            let read = read.unwrap_or_else(|| panic!("{}", style.code()));
                            assert_eq!((read.kind, read.code()), (kind, style.code()));
                            if kind == Kind::Money {
                                assert_eq!(read.currency, style.currency);
                                assert_eq!(read.sign_first, sign_first);
                            }
                            tried += 1;
                        }
                    }
                }
            }
        }
        assert!(tried > 1000);
        // As Excel writes them.
        for (code, kind, below) in [
            (
                "\"$\"#,##0.00_);\\(\"$\"#,##0.00\\)",
                Kind::Money,
                Below::Brackets,
            ),
            ("[$€-2]#,##0;-[$€-2]#,##0", Kind::Money, Below::Minus),
            (
                "#,##0.00_);[Red](#,##0.00)",
                Kind::Number,
                Below::RedBrackets,
            ),
            ("d-mmm-yy", Kind::Date, Below::Minus),
        ] {
            let style = Style::read(code).unwrap_or_else(|| panic!("{code}"));
            assert_eq!((style.kind, style.below), (kind, below), "{code}");
        }
        for code in EXAMPLES.map(|(code, ..)| code) {
            assert_eq!(Style::read(code), None, "{code}");
        }
    }

    #[test]
    fn money_is_that_of_the_place() {
        for (locale, code) in [
            ("en-US", "USD"),
            ("es-ES", "EUR"),
            ("en_GB.UTF-8", "GBP"),
            ("de-Latn-CH", "CHF"),
            ("es-AR", "ARS"),
            ("C", "USD"),
        ] {
            assert_eq!(currency_of(locale), code);
        }
    }
}
