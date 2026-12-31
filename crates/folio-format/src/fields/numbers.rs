use std::borrow::Cow;

use super::DateWords;

/// How the numbers of a folio look: `1,234.56` or as other languages have them. Its dates come
/// with them, as both follow the language.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct NumberFormat {
    /// Between thousands.
    pub group: char,
    pub decimal: char,
    /// The sign of a currency stands before the amount.
    pub is_sign_first: bool,
    pub words: DateWords,
}

const SPACE: char = '\u{a0}';

impl Default for NumberFormat {
    fn default() -> Self {
        Self::ENGLISH
    }
}

impl NumberFormat {
    pub const ENGLISH: Self = Self::new(',', '.', true);

    /// What the setting takes, each as it writes a number.
    pub const CHOICES: [&str; 4] = ["1,234.56", "1.234,56", "1 234,56", "1’234.56"];

    const fn new(group: char, decimal: char, is_sign_first: bool) -> Self {
        Self {
            group,
            decimal,
            is_sign_first,
            words: DateWords::ENGLISH,
        }
    }

    /// What somebody chose, and else that of the language.
    pub fn of(chosen: Option<&str>, language: Option<&str>) -> Self {
        let words = DateWords::of(language);
        let mut parts = language.unwrap_or_default().split(['-', '_']);
        let language = parts.next().unwrap_or_default().to_ascii_lowercase();
        let region = parts.find(|part| part.len() == 2).unwrap_or_default();
        let region = region.to_ascii_uppercase();
        let region = region.as_str();
        // Those of America that write numbers as English does.
        let north = [
            "US", "MX", "GT", "HN", "SV", "NI", "PA", "DO", "PR", "PE", "CU",
        ];
        let is_spain = language == "es" && matches!(region, "" | "ES");
        let is_after = !matches!(language.as_str(), "nl") && region != "BR";
        let is_after = is_after && (language != "es" || is_spain);
        let usual = match language.as_str() {
            "es" if north.contains(&region) => 0,
            "de" | "it" if matches!(region, "CH" | "LI") => 3,
            "es" | "de" | "it" | "pt" | "nl" | "da" | "id" | "tr" | "el" | "ro" | "hr" | "sl"
            | "sr" | "bs" | "mk" | "vi" | "ca" | "gl" | "eu" | "is" => 1,
            "fr" | "pl" | "cs" | "sk" | "ru" | "uk" | "be" | "bg" | "sv" | "nb" | "nn" | "no"
            | "fi" | "hu" | "et" | "lv" | "lt" => 2,
            _ => 0,
        };
        let mut choices = Self::CHOICES.iter();
        let numbers = match choices
            .position(|choice| Some(*choice) == chosen)
            .unwrap_or(usual)
        {
            1 => Self::new('.', ',', !is_after),
            2 => Self::new(SPACE, ',', !is_after),
            3 => Self::new('’', '.', true),
            _ => Self::ENGLISH,
        };
        Self { words, ..numbers }
    }

    /// The name of this one among the choices.
    pub fn name(self) -> &'static str {
        Self::CHOICES[match self.group {
            '.' => 1,
            SPACE => 2,
            '’' => 3,
            _ => 0,
        }]
    }

    /// Decimal digits, such as `-1250.50`, as somebody reads them.
    pub fn write(self, digits: &str) -> String {
        let (sign, digits) = digits
            .strip_prefix('-')
            .map_or(("", digits), |rest| ("-", rest));
        let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let mut text = sign.to_owned();
        for (index, digit) in integer.chars().enumerate() {
            if index != 0 && (integer.len() - index).is_multiple_of(3) {
                text.push(self.group);
            }
            text.push(digit);
        }
        if !fraction.is_empty() {
            text.push(self.decimal);
            text.push_str(fraction);
        }
        text
    }

    /// The same with the sign of a currency, or its code.
    pub(super) fn write_money(self, digits: &str, symbol: Option<&str>, code: &str) -> String {
        let (minus, digits) = digits
            .strip_prefix('-')
            .map_or(("", digits), |rest| ("-", rest));
        let amount = self.write(digits);
        match (self.is_sign_first, symbol) {
            (true, Some(symbol)) => format!("{minus}{symbol}{amount}"),
            (true, None) => format!("{minus}{code} {amount}"),
            (false, _) => format!("{minus}{amount}{SPACE}{}", symbol.unwrap_or(code)),
        }
    }

    /// A number that somebody can change, without anything between thousands.
    pub fn write_plain(self, digits: &str) -> String {
        digits.replace('.', self.decimal.encode_utf8(&mut [0; 4]))
    }

    /// What somebody typed with its number as English has it: `1.250,50 €` is `1,250.50 €`.
    /// What is no number in this format stays as it is.
    pub fn read(self, text: &str) -> Cow<'_, str> {
        if self.group == ',' {
            return text.into();
        }
        let core = text.trim_matches(|c: char| !c.is_ascii_digit());
        let is_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let (whole, fraction) = match core.rsplit_once(self.decimal) {
            Some((whole, fraction)) => (whole, Some(fraction)),
            None => (core, None),
        };
        let is_between =
            |c: char| c == self.group || matches!(c, ' ' | SPACE | '\u{202f}' | '’' | '\'');
        // Somebody who types a point where a space is usual means the same.
        let is_between = |c: char| is_between(c) || self.decimal == ',' && c == '.';
        let groups: Vec<_> = whole.split(is_between).collect();
        let is_grouped = groups.len() > 1
            && (1..=3).contains(&groups[0].len())
            && groups[0] != "0"
            && groups[1..].iter().all(|group| group.len() == 3);
        let is_number = groups.iter().all(|group| is_digits(group))
            && (is_grouped || groups.len() == 1)
            && fraction.is_none_or(is_digits);
        if !is_number || !is_grouped && fraction.is_none() {
            return text.into();
        }
        let mut number = groups.join(",");
        if let Some(fraction) = fraction {
            number.push('.');
            number.push_str(fraction);
        }
        text.replacen(core, &number, 1).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_has_its_numbers_unless_somebody_chose_others() {
        let money = |chosen, language| {
            let numbers = NumberFormat::of(chosen, language);
            numbers.write_money("-1234567.50", Some("€"), "EUR")
        };
        assert_eq!(money(None, None), "-€1,234,567.50");
        assert_eq!(money(None, Some("en-GB")), "-€1,234,567.50");
        assert_eq!(money(None, Some("es-MX")), "-€1,234,567.50");
        assert_eq!(money(None, Some("es-ES")), "-1.234.567,50\u{a0}€");
        assert_eq!(money(None, Some("nl")), "-€1.234.567,50");
        assert_eq!(money(None, Some("fr")), "-1\u{a0}234\u{a0}567,50\u{a0}€");
        assert_eq!(money(None, Some("de-CH")), "-€1’234’567.50");
        assert_eq!(money(Some("1,234.56"), Some("es")), "-€1,234,567.50");
        for choice in NumberFormat::CHOICES {
            assert_eq!(NumberFormat::of(Some(choice), None).name(), choice);
        }
    }

    #[test]
    fn what_is_typed_is_read_as_it_is_shown() {
        let spanish = NumberFormat::of(None, Some("es"));
        for (typed, read) in [
            ("1.250,50 €", "1,250.50 €"),
            ("1.200", "1,200"),
            ("-1,234", "-1.234"),
            ("12,5%", "12.5%"),
            ("1 200,5", "1,200.5"),
            // These say themselves what they are.
            ("1250.50", "1250.50"),
            ("0.125", "0.125"),
            ("1,234.56", "1,234.56"),
            ("1.2.2027", "1.2.2027"),
            ("42", "42"),
            ("B2 to B4", "B2 to B4"),
            ("", ""),
        ] {
            assert_eq!(spanish.read(typed), read);
        }
        assert_eq!(NumberFormat::ENGLISH.read("1.200"), "1.200");
        let swiss = NumberFormat::of(None, Some("de-CH"));
        assert_eq!(swiss.read("1’250.50"), "1,250.50");
        for digits in ["0", "-0.5", "999", "1000", "1234567.891"] {
            for choice in NumberFormat::CHOICES {
                let numbers = NumberFormat::of(Some(choice), None);
                let back = numbers.read(&numbers.write(digits)).replace(',', "");
                assert_eq!(back, digits);
                assert_eq!(numbers.read(&numbers.write_plain("1.5")), "1.5");
            }
        }
    }
}
