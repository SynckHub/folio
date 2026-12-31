//! Dates, and yes and no, as the language of a folio has them. The names come from `pure-rust-locales`.
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};

/// The words of a language, English if we do not have those of the language.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct DateWords(u8);

pub struct Names {
    code: &'static str,
    /// Beside a day, as in `5 marca`.
    pub months: Vec<String>,
    /// By themselves, as in `marzec 2027`.
    pub months_alone: Vec<String>,
    pub months_short: Vec<String>,
    /// From Sunday.
    pub days: Vec<String>,
    pub days_short: Vec<String>,
    pub yes: String,
    pub no: String,
    /// The whole date, as a number format has it.
    pub long: &'static str,
}

const DE: &str = r#"d "de" mmmm "de" yyyy"#;
const PLAIN: &str = "d mmmm yyyy";
const POINT: &str = "d. mmmm yyyy";
const EAST: &str = r#"yyyy"年"m"月"d"日""#;

static ALL: LazyLock<Vec<Names>> = LazyLock::new(|| {
    macro_rules! names {
        ($($code:literal $locale:ident $long:expr;)*) => {
            vec![$({
                use pure_rust_locales::$locale::{LC_MESSAGES, LC_TIME};
                let alone = LC_TIME::ALT_MON.unwrap_or(LC_TIME::MON);
                Names::new(
                    $code,
                    $long,
                    [LC_TIME::MON, alone, LC_TIME::ABMON, LC_TIME::DAY, LC_TIME::ABDAY],
                    [LC_MESSAGES::YESSTR, LC_MESSAGES::NOSTR],
                )
            }),*]
        };
    }
    names! {
        "en" en_GB PLAIN;
        "es" es_ES DE;
        "pt" pt_PT DE;
        "gl" gl_ES DE;
        "ca" ca_ES r#"d mmmm "de" yyyy"#;
        "eu" eu_ES r#"yyyy"(e)ko" mmmm d"(a)""#;
        "fr" fr_FR PLAIN;
        "it" it_IT PLAIN;
        "ro" ro_RO PLAIN;
        "nl" nl_NL PLAIN;
        "de" de_DE POINT;
        "da" da_DK POINT;
        "nb" nb_NO POINT;
        "nn" nn_NO POINT;
        "is" is_IS POINT;
        "sv" sv_SE PLAIN;
        "fi" fi_FI POINT;
        "et" et_EE POINT;
        "lv" lv_LV r#"yyyy". gada "d. mmmm"#;
        "lt" lt_LT r#"yyyy "m." mmmm d "d.""#;
        "pl" pl_PL PLAIN;
        "cs" cs_CZ POINT;
        "sk" sk_SK POINT;
        "sl" sl_SI POINT;
        "hr" hr_HR r#"d. mmmm yyyy".""#;
        "bs" bs_BA r#"d. mmmm yyyy".""#;
        "sr" sr_RS r#"d. mmmm yyyy".""#;
        "mk" mk_MK r#"d mmmm yyyy" г.""#;
        "bg" bg_BG r#"d mmmm yyyy" г.""#;
        "ru" ru_RU r#"d mmmm yyyy" г.""#;
        "uk" uk_UA r#"d mmmm yyyy" р.""#;
        "be" be_BY r#"d mmmm yyyy" г.""#;
        "hu" hu_HU r#"yyyy". "mmmm d".""#;
        "el" el_GR PLAIN;
        "tr" tr_TR PLAIN;
        "id" id_ID PLAIN;
        "vi" vi_VN "d mmmm, yyyy";
        "ja" ja_JP EAST;
        "zh" zh_CN EAST;
        "ko" ko_KR r#"yyyy"년 "m"월 "d"일""#;
    }
});

impl Names {
    fn new(
        code: &'static str,
        long: &'static str,
        lists: [&[&str]; 5],
        [yes, no]: [Option<&str>; 2],
    ) -> Self {
        let is_capital = matches!(code, "en" | "de" | "el" | "tr" | "id");
        let word = |word: &&str| match is_capital {
            true => word.trim().to_owned(),
            false => word.trim().to_lowercase(),
        };
        let [
            mut months,
            mut months_alone,
            mut months_short,
            days,
            days_short,
        ] = lists.map(|list| list.iter().map(word).collect::<Vec<_>>());
        let each = |months: &mut Vec<String>, change: &dyn Fn(&str) -> String| {
            months.iter_mut().for_each(|month| *month = change(month));
        };
        match code {
            "ca" => {
                let bare = |month: &str| month.trim_start_matches("de ").replace("d’", "");
                each(&mut months_short, &bare);
                each(&mut months_alone, &bare);
            }
            "eu" => each(&mut months, &|month| format!("{month}ren")),
            "fi" => each(&mut months, &|month| format!("{month}ta")),
            "sk" => {
                let genitive = "januára februára marca apríla mája júna júla augusta septembra \
                                októbra novembra decembra";
                months = genitive.split_whitespace().map(str::to_owned).collect();
            }
            _ => {}
        }
        let answer = |word: &str| {
            let mut letters = word.chars();
            let first = letters.next().into_iter().flat_map(char::to_uppercase);
            first.chain(letters).collect()
        };
        Self {
            code,
            months,
            months_alone,
            months_short,
            days,
            days_short,
            yes: answer(yes.unwrap_or("Yes")),
            no: answer(match code {
                "zh" => "否",
                _ => no.unwrap_or("No"),
            }),
            long,
        }
    }
}

/// Which part of a date comes first when it has only numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateOrder {
    #[default]
    Day,
    Month,
    Year,
}

impl DateOrder {
    /// From a locale such as `en-US` or `es-ES`.
    pub fn of(locale: &str) -> Self {
        let region = locale
            .split(['-', '_', '.'])
            .skip(1)
            .find(|part| part.len() == 2)
            .unwrap_or("");
        match region.to_ascii_uppercase().as_str() {
            "US" | "PH" | "PR" | "GU" | "FM" => Self::Month,
            "CN" | "JP" | "KR" | "TW" | "HU" | "LT" | "MN" | "SE" | "CA" => Self::Year,
            _ => Self::Day,
        }
    }

    /// As the language of a folio has it. English does not say it without a region: it is spoken
    /// where the month comes first and where the day does.
    pub fn of_language(language: Option<&str>) -> Option<Self> {
        let tag = language?;
        let has_region = tag.split(['-', '_']).skip(1).any(|part| part.len() == 2);
        let words = DateWords::of(language);
        match (has_region, words == DateWords::ENGLISH) {
            (true, _) => Some(Self::of(tag)),
            (false, true) => None,
            (false, false) if words.names().long.starts_with('y') => Some(Self::Year),
            (false, false) => Some(Self::Day),
        }
    }

    /// The number format of a date in this order.
    pub fn format(self) -> &'static str {
        match self {
            Self::Day => "dd/mm/yyyy",
            Self::Month => "mm/dd/yyyy",
            Self::Year => "yyyy-mm-dd",
        }
    }
}

impl DateWords {
    pub const ENGLISH: Self = Self(0);

    pub fn of(language: Option<&str>) -> Self {
        let language = language.unwrap_or_default();
        let code = language.split(['-', '_']).next().unwrap_or_default();
        let code = match code.to_ascii_lowercase().as_str() {
            "no" => "nb".to_owned(),
            code => code.to_owned(),
        };
        let at = ALL.iter().position(|names| names.code == code);
        Self(at.unwrap_or_default() as u8)
    }

    pub fn names(self) -> &'static Names {
        &ALL[usize::from(self.0)]
    }

    pub fn yes_no(self, is_yes: bool) -> &'static str {
        let names = self.names();
        if is_yes { &names.yes } else { &names.no }
    }

    /// The whole date, as in `5 de marzo de 2027`.
    pub fn write(self, date: NaiveDate) -> String {
        let names = self.names();
        let mut text = String::new();
        // Every second part stands between quotes.
        for (index, part) in names.long.split('"').enumerate() {
            if index % 2 == 1 {
                text.push_str(part);
                continue;
            }
            let mut rest = part;
            while let Some(first) = rest.chars().next() {
                let long = rest.len() - rest.trim_start_matches(first).len();
                match (first, long) {
                    ('d', _) => text += &date.day().to_string(),
                    ('m', 1) => text += &date.month().to_string(),
                    ('m', _) => text += &names.months[date.month0() as usize],
                    ('y', _) => text += &date.year().to_string(),
                    _ => text.push_str(&rest[..long]),
                }
                rest = &rest[long..];
            }
        }
        text
    }

    /// Reads the whole date as it is written, and `5 marzo 2027`.
    pub fn read(self, text: &str) -> Option<NaiveDate> {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = text.to_lowercase();
        let numbers: Vec<u32> = text
            .split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        let names = self.names();
        let (first, last) = (*numbers.first()?, *numbers.last()?);
        (1..=12).find_map(|month| {
            [(first, last), (last, first)]
                .into_iter()
                .find_map(|(day, year)| {
                    let year = i32::try_from(year).ok()?;
                    let date = NaiveDate::from_ymd_opt(year, month, day)?;
                    let at = month as usize - 1;
                    let is_plain = [&names.months, &names.months_alone, &names.months_short]
                        .iter()
                        .any(|list| text == format!("{day} {} {year}", list[at]).to_lowercase());
                    ((1..=9999).contains(&year)
                        && (is_plain || text == self.write(date).to_lowercase()))
                    .then_some(date)
                })
        })
    }

    /// The month with this name, and whether that is its whole name.
    pub fn month(self, word: &str) -> Option<(u32, bool)> {
        let word = word.trim_end_matches('.').to_lowercase();
        let names = self.names();
        let at = |is_it: &dyn Fn(&str) -> bool| {
            let lists = [&names.months, &names.months_alone, &names.months_short];
            let found = lists.map(|list| list.iter().position(|name| is_it(&name.to_lowercase())));
            found.into_iter().flatten().next()
        };
        if let Some(month) = at(&|name| name == word) {
            let is_whole = [&names.months[month], &names.months_alone[month]]
                .iter()
                .any(|name| name.to_lowercase() == word);
            return Some((month as u32 + 1, is_whole));
        }
        let is_start = |name: &str| word.chars().count() >= 3 && name.starts_with(&word);
        at(&is_start).map(|month| (month as u32 + 1, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_reads_as_the_language_has_it_and_is_read_back() {
        let date = NaiveDate::from_ymd_opt(2027, 3, 5).unwrap();
        for (language, written) in [
            ("en-US", "5 March 2027"),
            ("es-AR", "5 de marzo de 2027"),
            ("pt-BR", "5 de março de 2027"),
            ("ca", "5 de març de 2027"),
            ("fr", "5 mars 2027"),
            ("de", "5. März 2027"),
            ("no", "5. mars 2027"),
            ("fi", "5. maaliskuuta 2027"),
            ("pl", "5 marca 2027"),
            ("sk", "5. marca 2027"),
            ("ru", "5 марта 2027 г."),
            ("hu", "2027. március 5."),
            ("lv", "2027. gada 5. marts"),
            ("lt", "2027 m. kovo 5 d."),
            ("eu", "2027(e)ko martxoaren 5(a)"),
            ("vi", "5 tháng 3, 2027"),
            ("ja", "2027年3月5日"),
            ("ko", "2027년 3월 5일"),
            ("xx", "5 March 2027"),
        ] {
            assert_eq!(DateWords::of(Some(language)).write(date), written);
        }
        for names in ALL.iter() {
            let words = DateWords::of(Some(names.code));
            for month in 1..=12 {
                let date = NaiveDate::from_ymd_opt(2027, month, 12).unwrap();
                let written = words.write(date);
                assert_eq!(words.read(&written), Some(date), "{written}");
            }
        }
        let spanish = DateWords::of(Some("es"));
        assert_eq!(spanish.read(" 5 Marzo 2027"), Some(date));
        assert_eq!(spanish.read("5 o 6 de marzo de 2027"), None);
        assert_eq!(spanish.month("mar"), Some((3, false)));
        assert_eq!(spanish.yes_no(true), "Sí");
    }
}
