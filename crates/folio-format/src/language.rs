//! The language of a text: what a group says it is, and what its words tell.

use std::fmt;

/// A language as `language=es-ES` says it, or that the text is in none, whose spelling is not
/// checked: a name, a code.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub struct Language([u8; Self::LONGEST]);

impl Language {
    /// `zh-Hant-TW`.
    const LONGEST: usize = 10;
    pub const NONE: Self = Self(*b"none\0\0\0\0\0\0");

    /// `es`, `es-ES`, `es-419`, `sr-Latn` or `zh-Hant-TW`, in small letters and capitals as they
    /// are usually written, or `none`.
    pub fn read(tag: &str) -> Option<Self> {
        if tag == "none" {
            return Some(Self::NONE);
        }
        let is_letters = |part: &str| part.bytes().all(|byte| byte.is_ascii_alphabetic());
        let mut parts = tag.split('-').peekable();
        let code = parts.next()?;
        if !matches!(code.len(), 2 | 3) || !is_letters(code) {
            return None;
        }
        let mut text = code.to_ascii_lowercase();
        if let Some(script) = parts.next_if(|part| part.len() == 4 && is_letters(part)) {
            text.push('-');
            text.push_str(&script[..1].to_ascii_uppercase());
            text.push_str(&script[1..].to_ascii_lowercase());
        }
        let is_region = |part: &&str| {
            part.len() == 2 && is_letters(part)
                || part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit())
        };
        if let Some(region) = parts.next_if(is_region) {
            text.push('-');
            text.push_str(&region.to_ascii_uppercase());
        }
        let mut bytes = [0; Self::LONGEST];
        bytes
            .get_mut(..text.len())?
            .copy_from_slice(text.as_bytes());
        parts.next().is_none().then_some(Self(bytes))
    }

    /// As it is written.
    pub fn as_str(&self) -> &str {
        let end = self.0.iter().position(|byte| *byte == 0);
        std::str::from_utf8(&self.0[..end.unwrap_or(self.0.len())]).unwrap()
    }

    /// The language, unless it is none.
    pub fn tag(&self) -> Option<&str> {
        (*self != Self::NONE).then(|| self.as_str())
    }
}

impl fmt::Debug for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `es` of `es-ES`.
pub fn language_code(tag: &str) -> &str {
    tag.split(['-', '_']).next().unwrap_or_default()
}

/// Whether two tags are of one language, wherever it is spoken.
pub fn is_same_language(a: &str, b: &str) -> bool {
    language_code(a).eq_ignore_ascii_case(language_code(b))
}

/// The language that a text is in, if its words tell. Of the languages in `known`, those of
/// the person, a sentence is enough, and the answer is as it is there, with its region. Any
/// other one needs a paragraph.
pub fn guess_language<'a>(text: &str, known: &[&'a str]) -> Option<&'a str> {
    /// Letters, below which one word can be of many languages.
    const SENTENCE: usize = 20;
    const PARAGRAPH: usize = 120;
    let letters = text.chars().filter(|sign| sign.is_alphabetic()).count();
    if letters < SENTENCE {
        return None;
    }
    let of_person = |lang: whatlang::Lang| {
        let code = code_of(lang)?;
        known
            .iter()
            .copied()
            .find(|tag| is_same_language(tag, code))
    };
    let whole = whatlang::detect(text)?;
    if whole.is_reliable() {
        let own = of_person(whole.lang());
        return own.or_else(|| code_of(whole.lang()).filter(|_| letters >= PARAGRAPH));
    }
    let allowed = whatlang::Lang::all().iter().copied();
    let allowed: Vec<_> = allowed.filter(|lang| of_person(*lang).is_some()).collect();
    if allowed.len() < 2 {
        return None;
    }
    let among = whatlang::Detector::with_allowlist(allowed).detect(text)?;
    among.is_reliable().then(|| of_person(among.lang()))?
}

fn code_of(lang: whatlang::Lang) -> Option<&'static str> {
    use whatlang::Lang::*;
    Some(match lang {
        Eng => "en",
        Spa => "es",
        Por => "pt",
        Fra => "fr",
        Deu => "de",
        Ita => "it",
        Cat => "ca",
        Nld => "nl",
        Dan => "da",
        Nob => "nb",
        Swe => "sv",
        Fin => "fi",
        Est => "et",
        Lav => "lv",
        Lit => "lt",
        Pol => "pl",
        Ces => "cs",
        Slk => "sk",
        Slv => "sl",
        Hrv => "hr",
        Srp => "sr",
        Hun => "hu",
        Ron => "ro",
        Bul => "bg",
        Mkd => "mk",
        Rus => "ru",
        Ukr => "uk",
        Bel => "be",
        Ell => "el",
        Tur => "tr",
        Ara => "ar",
        Heb => "he",
        Hin => "hi",
        Tel => "te",
        Vie => "vi",
        Ind => "id",
        Kor => "ko",
        Jpn => "ja",
        Cmn => "zh",
        Lat => "la",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_read_as_it_is_usually_written() {
        for (tag, read) in [
            ("es", Some("es")),
            ("ES-es", Some("es-ES")),
            ("es-419", Some("es-419")),
            ("zh-hant-tw", Some("zh-Hant-TW")),
            ("none", Some("none")),
            ("spanish", None),
            ("e", None),
            ("es-", None),
            ("es-ES-ES", None),
            ("es_ES", None),
            ("ñu", None),
        ] {
            let language = Language::read(tag);
            assert_eq!(language.as_ref().map(Language::as_str), read, "{tag}");
        }
        assert_eq!(Language::NONE.tag(), None);
    }

    #[test]
    fn the_words_tell_the_language() {
        let known = ["en-US", "es-MX"];
        for (text, language) in [
            (
                "The Seller shall deliver the goods to the Buyer.",
                Some("en-US"),
            ),
            (
                "El Vendedor entregará los bienes al Comprador.",
                Some("es-MX"),
            ),
            (
                "The price of the shares is payable in cash at Closing.",
                Some("en-US"),
            ),
            (
                "El precio de las acciones se pagará en efectivo al cierre.",
                Some("es-MX"),
            ),
            ("IBM 2027", None),
            ("Force majeure", None),
            // One sentence in a language that the person does not have can be a quotation.
            ("Le vendeur doit livrer.", None),
        ] {
            assert_eq!(guess_language(text, &known), language, "{text}");
        }
        let french = "Le vendeur s'engage à livrer les marchandises à l'acheteur dans les \
                      trente jours suivant la signature du présent contrat, sauf en cas de \
                      force majeure ou de retard imputable à l'acheteur.";
        assert_eq!(guess_language(french, &known), Some("fr"));
        assert_eq!(guess_language(french, &["en"]), Some("fr"));
    }
}
