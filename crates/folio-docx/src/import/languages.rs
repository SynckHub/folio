//! The languages that a file of Office says its text is in. Word marks text by itself while one
//! writes, and other programs mark everything as English, so what the words tell goes first.

use std::collections::HashMap;

use folio_format::{Language, guess_language, is_same_language};

/// How many letters tell the language of a document.
const ENOUGH: usize = 20_000;

#[derive(Default)]
pub struct Languages {
    /// How many letters are marked as each. Those of our own files without a mark are in the
    /// language of a folio that does not say it.
    letters: HashMap<Option<String>, usize>,
    text: String,
    /// That of most of the text, as the file says it.
    said: String,
    /// That of the document, once all of it was read.
    usual: Option<String>,
    /// Somebody chose what is marked, in Folio.
    is_own: bool,
}

impl Languages {
    pub fn new(is_own: bool) -> Self {
        Self {
            is_own,
            ..Self::default()
        }
    }

    pub fn count(&mut self, language: Option<&str>, text: &str) {
        let letters = text.chars().filter(|sign| sign.is_alphabetic()).count();
        if language.is_some() || self.is_own {
            *self.letters.entry(language.map(str::to_owned)).or_default() += letters;
        }
        if self.text.len() < ENOUGH {
            self.text.push_str(text);
            self.text.push(' ');
        }
    }

    /// The language to say for the document. None is one that its words do not have, or that
    /// the file does not say.
    pub fn settle(&mut self) -> Option<String> {
        let letters = std::mem::take(&mut self.letters);
        if letters.get(&None).is_some_and(|count| *count > 0) {
            self.usual = Some(String::new());
            return None;
        }
        let letters = letters.into_iter();
        let (said, _) = letters.max_by_key(|(tag, count)| (*count, tag.clone()))?;
        let said = said?;
        let told = guess_language(&self.text, &[&said]).unwrap_or(&said);
        self.usual = Some(told.to_owned());
        let is_right = is_same_language(told, &said);
        self.said = said;
        let own = Language::read(&self.said).filter(|_| is_right)?;
        Some(own.to_string())
    }

    /// What a text says beside the document. The regions of one language are often mixed
    /// without a reason.
    pub fn of(&self, language: Option<&str>, unchecked: bool) -> Option<Language> {
        let usual = self.usual.as_deref()?;
        // Others say of fields, pictures and whole templates that nobody checks them.
        if self.is_own && unchecked {
            return Some(Language::NONE);
        }
        let own = language.filter(|own| *own != "zxx")?;
        if self.is_own {
            return Language::read(own).filter(|_| own != self.said);
        }
        let is_new = !is_same_language(own, usual) && !is_same_language(own, &self.said);
        Language::read(own).filter(|_| is_new)
    }

    /// Takes away the marks that the words contradict, and those of a few letters. A part is its
    /// words and its mark, and what has no words is none.
    pub fn correct<T>(&self, items: &mut [T], part: fn(&mut T) -> Option<Part<'_>>) {
        let Some(usual) = self.usual.as_ref().filter(|_| !self.is_own) else {
            return;
        };
        let mut start = 0;
        while start < items.len() {
            let Some((first, own)) = part(&mut items[start]) else {
                start += 1;
                continue;
            };
            let (mut text, own) = (first.to_owned(), *own);
            let mut end = start + 1;
            while let Some((next, language)) = items.get_mut(end).and_then(part)
                && (*language == own || next.trim().is_empty())
            {
                text.push_str(next);
                end += 1;
            }
            if let Some(language) = own {
                let is_short = text.chars().filter(|sign| sign.is_alphabetic()).count() < 4;
                let told = language
                    .tag()
                    .and_then(|tag| guess_language(&text, &[usual, tag]));
                if is_short || told.is_some_and(|told| is_same_language(told, usual)) {
                    for item in &mut items[start..end] {
                        if let Some((_, language)) = part(item) {
                            *language = None;
                        }
                    }
                }
            }
            start = end;
        }
    }
}

/// Some words, and the language that they are marked with.
pub type Part<'a> = (&'a str, &'a mut Option<Language>);
