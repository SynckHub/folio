//! Spell checking for visible text through the operating system's dictionaries.
//!
//! On macOS, Folio confines the shared AppKit spell checker to the main thread.
//! Apple does not document a threading guarantee for `NSSpellChecker`, and its
//! initialization can wait for the main thread. Construct and use the checker
//! on the UI thread, checking small batches such as individual paragraphs.
//! On Windows, use and drop a checker on the thread that created it, which
//! retains a COM apartment initialization for the checker's lifetime.
//!
//! [Apple's AppKit documentation]: https://developer.apple.com/documentation/appkit/nsspellchecker
//! [Chromium's initialization fix]: https://chromium.googlesource.com/chromium/src/+/538927051a3d50e26caca31779bad202c11deb00
//!
//! See [Apple's AppKit documentation] and [Chromium's initialization fix].

use std::{fmt, ops::Range};

use folio_format::{is_same_language, language_code};
use languages::person_languages;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

/// A spell checker with its own session ignore list.
pub struct SpellChecker(platform::Checker);

/// An initialization failure.
#[derive(Debug)]
pub struct SpellError(platform::InitError);

impl fmt::Display for SpellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for SpellError {}

/// A misspelled portion of the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misspelling {
    /// UTF-8 byte range in the exact text passed to [SpellChecker::check].
    pub range: Range<usize>,
}

impl SpellChecker {
    /// Opens a spell-checking session on the calling thread.
    ///
    /// On macOS this returns an error when called off the main thread.
    pub fn new() -> Result<Self, SpellError> {
        platform::Checker::new().map(Self).map_err(SpellError)
    }

    /// Returns the BCP 47 tags of the available dictionaries.
    pub fn languages(&self) -> Vec<String> {
        self.0.languages()
    }

    /// Those of [person_languages] that there is a dictionary for. macOS says of every dictionary that it is chosen for spelling.
    pub fn chosen_languages(&self) -> Vec<String> {
        let mut chosen = person_languages();
        chosen.retain(|tag| self.supports_language(tag));
        chosen.truncate(8);
        chosen
    }

    /// Whether the OS can check this explicit BCP 47 tag, or its language as another region
    /// writes it.
    pub fn supports_language(&self, language: &str) -> bool {
        self.0.supports_language(language)
    }

    /// Checks visible text. Pass a BCP 47 tag to select a dictionary, or
    /// `None` to use macOS language preferences or the Windows display language.
    pub fn check(&self, text: &str, language: Option<&str>) -> Vec<Misspelling> {
        self.0.check(text, language)
    }

    /// Returns the system's suggestions for a word, in its preferred order.
    /// Language selection works as in [Self::check].
    pub fn suggestions(&self, word: &str, language: Option<&str>) -> Vec<String> {
        self.0.suggestions(word, language)
    }

    /// Adds a word to the operating system's user dictionary. Windows
    /// selects its dictionary as in [Self::check]. macOS shares learned words.
    pub fn learn(&self, word: &str, language: Option<&str>) {
        self.0.learn(word, language);
    }

    /// Ignores a word across languages for the lifetime of this checker.
    pub fn ignore(&self, word: &str) {
        self.0.ignore(word);
    }
}

/// The dictionary for a language: its own, or else that of the language as others write it.
fn dictionary_for<'a>(dictionaries: &'a [String], tag: &str) -> Option<&'a str> {
    let code = language_code(tag);
    let find = |wanted: &str| {
        let mut all = dictionaries.iter();
        all.find(|own| own.eq_ignore_ascii_case(wanted))
    };
    // Norwegian is written in Bokmål unless somebody says otherwise.
    let code = if code.eq_ignore_ascii_case("no") {
        "nb"
    } else {
        code
    };
    find(tag)
        .or_else(|| find(code))
        .or_else(|| find(&format!("{code}-{code}")))
        .or_else(|| dictionaries.iter().find(|own| is_same_language(own, code)))
        .map(String::as_str)
}

fn misspellings(text: &str, ranges: impl Iterator<Item = (usize, usize)>) -> Vec<Misspelling> {
    let mut ranges = ranges.peekable();
    if ranges.peek().is_none() {
        return Vec::new();
    }

    // Both platforms index UTF-16 code units. A boundary inside a surrogate
    // pair has no corresponding UTF-8 offset.
    let offsets = (!text.is_ascii()).then(|| {
        let mut offsets = Vec::new();
        for (byte, ch) in text.char_indices() {
            offsets.push(Some(byte));
            if ch.len_utf16() == 2 {
                offsets.push(None);
            }
        }
        offsets.push(Some(text.len()));
        offsets
    });
    let byte_offset = |index| match &offsets {
        Some(offsets) => offsets.get(index).copied().flatten(),
        None => (index <= text.len()).then_some(index),
    };

    ranges
        .filter_map(|(start, length)| {
            let end = start.checked_add(length)?;
            let range = byte_offset(start)?..byte_offset(end)?;
            (!range.is_empty()).then_some(Misspelling { range })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_has_a_dictionary_wherever_it_is_spoken() {
        let mac = ["en", "en-GB", "es", "nb", "pt-BR", "pt-PT"].map(str::to_owned);
        let windows = ["en-US", "es-ES", "es-MX"].map(str::to_owned);
        for (all, tag, dictionary) in [
            (&mac[..], "en-US", Some("en")),
            (&mac, "en-gb", Some("en-GB")),
            (&mac, "es-ES", Some("es")),
            (&mac, "pt", Some("pt-PT")),
            (&mac, "no", Some("nb")),
            (&mac, "fr", None),
            (&mac, "pt-AO", Some("pt-PT")),
            (&windows, "es-MX", Some("es-MX")),
            (&windows, "es-US", Some("es-ES")),
        ] {
            assert_eq!(dictionary_for(all, tag), dictionary, "{tag}");
        }
    }

    #[test]
    fn utf16_ranges_map_to_utf8_boundaries() {
        let text = "é法🇪🇸 agrement";
        assert_eq!(
            misspellings(
                text,
                [
                    (0, 2),
                    (2, 4),
                    (7, 8),
                    (3, 1),
                    (2, 1),
                    (7, 9),
                    (0, 0),
                    (usize::MAX, 1)
                ]
                .into_iter()
            ),
            [
                Misspelling { range: 0..5 },
                Misspelling { range: 5..13 },
                Misspelling { range: 14..22 },
            ]
        );
        assert_eq!(
            misspellings("agrement", [(0, 8), (1, 8)].into_iter()),
            [Misspelling { range: 0..8 }]
        );
    }
}
