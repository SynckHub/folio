use std::{fmt, iter, ptr};

use objc2::{MainThreadMarker, rc::Retained, rc::autoreleasepool};
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSRange, NSString, NSTextCheckingType};

use crate::{Misspelling, dictionary_for, misspellings};

pub(super) struct Checker {
    checker: Retained<NSSpellChecker>,
    languages: Vec<String>,
    tag: isize,
    _main_thread: MainThreadMarker,
}

#[derive(Debug)]
pub(super) struct InitError;

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the macOS spell checker must be opened on the main thread")
    }
}

impl Checker {
    pub(super) fn new() -> Result<Self, InitError> {
        let main_thread = MainThreadMarker::new().ok_or(InitError)?;
        Ok(autoreleasepool(|_| {
            let checker = NSSpellChecker::sharedSpellChecker();
            let languages = checker
                .availableLanguages()
                .iter()
                .map(|language| language.to_string().replace('_', "-"))
                .collect();
            Self {
                checker,
                languages,
                tag: NSSpellChecker::uniqueSpellDocumentTag(),
                _main_thread: main_thread,
            }
        }))
    }

    pub(super) fn languages(&self) -> Vec<String> {
        self.languages.clone()
    }

    pub(super) fn supports_language(&self, language: &str) -> bool {
        self.dictionary(language).is_some()
    }

    fn dictionary(&self, language: &str) -> Option<&str> {
        dictionary_for(&self.languages, language)
    }

    pub(super) fn check(&self, text: &str, language: Option<&str>) -> Vec<Misspelling> {
        if text.is_empty() {
            return Vec::new();
        }
        autoreleasepool(|_| {
            let input = NSString::from_str(text);
            let length = input.length();
            if let Some(language) = language {
                let Some(language) = self.dictionary(language) else {
                    return Vec::new();
                };
                let language = ns_language(language);
                let mut offset = 0;
                let ranges = iter::from_fn(|| {
                    if offset >= length {
                        return None;
                    }
                    // SAFETY: word count is unused and may be null.
                    let range = unsafe {
                        self.checker
                            .checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                                &input,
                                offset as isize,
                                Some(&language),
                                false,
                                self.tag,
                                ptr::null_mut(),
                            )
                    };
                    let end = range.location.checked_add(range.length)?;
                    if range.length == 0 || range.location < offset || end > length {
                        return None;
                    }
                    offset = end;
                    Some((range.location, range.length))
                });
                misspellings(text, ranges)
            } else {
                // Unified checking honors the user's automatic language setting.
                // SAFETY: no options or output pointers are supplied.
                let results = unsafe {
                    self.checker
                        .checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
                            &input,
                            NSRange::new(0, length),
                            NSTextCheckingType::Spelling.0,
                            None,
                            self.tag,
                            None,
                            ptr::null_mut(),
                        )
                };
                misspellings(
                    text,
                    // Unified checking can also return other result types
                    // (it flagged the phrase "Drafting note" as one range);
                    // keep only spelling results.
                    results
                        .iter()
                        .filter(|result| result.resultType() == NSTextCheckingType::Spelling)
                        .map(|result| {
                            let range = result.range();
                            (range.location, range.length)
                        }),
                )
            }
        })
    }

    pub(super) fn suggestions(&self, word: &str, language: Option<&str>) -> Vec<String> {
        if word.is_empty() {
            return Vec::new();
        }
        autoreleasepool(|_| {
            let word = NSString::from_str(word);
            let language = match language {
                Some(language) => match self.dictionary(language) {
                    Some(tag) => Some(ns_language(tag)),
                    None => return Vec::new(),
                },
                None => None,
            };
            self.checker
                .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                    NSRange::new(0, word.length()),
                    &word,
                    language.as_deref(),
                    self.tag,
                )
                .map(|guesses| guesses.iter().map(|guess| guess.to_string()).collect())
                .unwrap_or_default()
        })
    }

    pub(super) fn learn(&self, word: &str, _: Option<&str>) {
        if !word.is_empty() {
            autoreleasepool(|_| self.checker.learnWord(&NSString::from_str(word)));
        }
    }

    pub(super) fn ignore(&self, word: &str) {
        if !word.is_empty() {
            autoreleasepool(|_| {
                self.checker
                    .ignoreWord_inSpellDocumentWithTag(&NSString::from_str(word), self.tag);
            });
        }
    }
}

impl Drop for Checker {
    fn drop(&mut self) {
        autoreleasepool(|_| self.checker.closeSpellDocumentWithTag(self.tag));
    }
}

fn ns_language(tag: &str) -> Retained<NSString> {
    NSString::from_str(&tag.replace('-', "_"))
}
