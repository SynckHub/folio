use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    iter,
};

use windows::{
    Win32::{
        Foundation::{RPC_E_CHANGED_MODE, S_OK},
        Globalization::{
            GetUserPreferredUILanguages, ISpellChecker, ISpellCheckerFactory, MUI_LANGUAGE_NAME,
            SpellCheckerFactory,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance,
            CoInitializeEx, CoTaskMemFree, CoUninitialize, IEnumString,
        },
    },
    core::{PCWSTR, PWSTR},
};

use crate::{Misspelling, dictionary_for, misspellings};

pub(super) type InitError = windows::core::Error;

pub(super) struct Checker {
    default_language: Option<String>,
    ignored: RefCell<HashSet<Vec<u16>>>,
    checkers: RefCell<HashMap<String, ISpellChecker>>,
    factory: ISpellCheckerFactory,
    // Drop the COM interfaces before releasing the apartment.
    _apartment: ComApartment,
}

impl Checker {
    pub(super) fn new() -> Result<Self, InitError> {
        let apartment = ComApartment::new()?;
        // SAFETY: this thread has an initialized apartment. The CLSID and
        // interface are the documented in-process spelling factory.
        let factory =
            unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }?;
        Ok(Self {
            default_language: default_ui_language(),
            ignored: RefCell::default(),
            checkers: RefCell::default(),
            factory,
            _apartment: apartment,
        })
    }

    pub(super) fn languages(&self) -> Vec<String> {
        // SAFETY: the factory is used on its COM thread.
        unsafe { self.factory.SupportedLanguages() }
            .map(strings)
            .unwrap_or_default()
    }

    pub(super) fn supports_language(&self, language: &str) -> bool {
        self.checker(Some(language)).is_some()
    }

    pub(super) fn check(&self, text: &str, language: Option<&str>) -> Vec<Misspelling> {
        if text.is_empty() {
            return Vec::new();
        }
        let Some(checker) = self.checker(language) else {
            return Vec::new();
        };
        // Check takes a terminated string. Treat embedded NUL as a word
        // separator, keeping all UTF-16 offsets the same as in the input.
        let input: Vec<u16> = text
            .encode_utf16()
            .map(|unit| if unit == 0 { u16::from(b' ') } else { unit })
            .chain(iter::once(0))
            .collect();
        // SAFETY: the input is terminated and lives through enumeration on
        // the checker's COM thread.
        let Ok(errors) = (unsafe { checker.Check(PCWSTR(input.as_ptr())) }) else {
            return Vec::new();
        };
        let ranges = iter::from_fn(|| {
            let mut error = None;
            // SAFETY: this out parameter and any returned interface are used
            // on the same thread that called Check.
            unsafe {
                if errors.Next(&mut error) != S_OK {
                    return None;
                }
                let error = error?;
                Some((
                    error.StartIndex().ok()? as usize,
                    error.Length().ok()? as usize,
                ))
            }
        });
        misspellings(text, ranges)
    }

    pub(super) fn suggestions(&self, word: &str, language: Option<&str>) -> Vec<String> {
        let Some(word) = wide_word(word) else {
            return Vec::new();
        };
        let Some(checker) = self.checker(language) else {
            return Vec::new();
        };
        // SAFETY: the word is terminated and lives through enumeration on
        // the checker's COM thread.
        unsafe { checker.Suggest(PCWSTR(word.as_ptr())) }
            .map(strings)
            .unwrap_or_default()
    }

    pub(super) fn learn(&self, word: &str, language: Option<&str>) {
        if let Some(word) = wide_word(word)
            && let Some(checker) = self.checker(language)
        {
            // SAFETY: the word is terminated and the checker is on its COM thread.
            let _ = unsafe { checker.Add(PCWSTR(word.as_ptr())) };
        }
    }

    pub(super) fn ignore(&self, word: &str) {
        let Some(word) = wide_word(word) else {
            return;
        };
        if self.ignored.borrow_mut().insert(word.clone()) {
            let checkers: Vec<_> = self.checkers.borrow().values().cloned().collect();
            for checker in checkers {
                // SAFETY: the word is terminated and the checker is on its COM thread.
                let _ = unsafe { checker.Ignore(PCWSTR(word.as_ptr())) };
            }
        }
    }

    fn checker(&self, language: Option<&str>) -> Option<ISpellChecker> {
        let language = language.or(self.default_language.as_deref())?;
        let key = language.to_ascii_lowercase();
        if let Some(checker) = self.checkers.borrow().get(&key) {
            return Some(checker.clone());
        }
        let languages = self.languages();
        let tag = wide_word(dictionary_for(&languages, language)?)?;
        // SAFETY: the tag is terminated and the factory is on its COM thread.
        let checker = unsafe { self.factory.CreateSpellChecker(PCWSTR(tag.as_ptr())) }.ok()?;
        // Windows stores ignored words on each ISpellChecker instance.
        let ignored = self.ignored.borrow().clone();
        for word in ignored {
            // SAFETY: the word is terminated and the checker is on its COM thread.
            let _ = unsafe { checker.Ignore(PCWSTR(word.as_ptr())) };
        }
        self.checkers.borrow_mut().insert(key, checker.clone());
        Some(checker)
    }
}

struct ComApartment;

impl ComApartment {
    fn new() -> Result<Self, InitError> {
        // SAFETY: the reserved parameter is null. Each successful call,
        // including S_FALSE, is balanced by CoUninitialize on this thread.
        unsafe {
            let mut status = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if status == RPC_E_CHANGED_MODE {
                status = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            status.ok()?;
        }
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: the enclosing checker is thread bound by its COM interfaces.
        unsafe { CoUninitialize() };
    }
}

fn default_ui_language() -> Option<String> {
    let mut count = 0;
    let mut length = 0;
    // SAFETY: the first call sizes the buffer; the second receives exactly
    // that many writable UTF-16 code units.
    unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut length).ok()?;
        let mut buffer = vec![0; length as usize];
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        )
        .ok()?;
        // Windows returns the current display language first.
        let end = buffer.iter().position(|&unit| unit == 0)?;
        if end == 0 {
            return None;
        }
        String::from_utf16(&buffer[..end]).ok()
    }
}

fn strings(enumerator: IEnumString) -> Vec<String> {
    let mut strings = Vec::new();
    loop {
        let mut entry = [PWSTR::null()];
        // SAFETY: a single item is requested, so the count pointer may be null.
        // The returned string is terminated and owned by the caller.
        unsafe {
            if enumerator.Next(&mut entry, None) != S_OK || entry[0].is_null() {
                break;
            }
            let string = entry[0].to_string();
            CoTaskMemFree(Some(entry[0].as_ptr().cast()));
            strings.extend(string);
        }
    }
    strings
}

fn wide_word(word: &str) -> Option<Vec<u16>> {
    if word.is_empty() || word.contains('\0') {
        return None;
    }
    Some(word.encode_utf16().chain(iter::once(0)).collect())
}
