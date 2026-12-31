//! What is said about a file that cannot be read, and what to do then.

use std::{io, path::Path};

pub const TRACKED_CHANGES: &str =
    "The document has tracked changes. It was read as if all of them were accepted.";

pub fn unreadable(path: &Path, error: &io::Error) -> String {
    let path = path.display();
    match error.kind() {
        io::ErrorKind::NotFound => {
            format!("{path}: there is no such file. Check its name and its folder.")
        }
        io::ErrorKind::PermissionDenied => {
            format!("{path}: this file may not be opened. Change its permissions or move it.")
        }
        _ => format!("{path}: the file could not be read ({error}). Try again."),
    }
}

pub fn no_file(path: &Path) -> String {
    format!("{}: this is not a file. Name a document.", path.display())
}

pub fn unknown(name: &str) -> String {
    format!(
        "{name}: this kind of file cannot be read. Save it as PDF, Word (.docx), Folio, .txt, .md or .csv."
    )
}

pub fn old_word(name: &str) -> String {
    format!("{name}: this is the older Word format. Open it in Word and save it as .docx.")
}

pub fn locked(name: &str) -> String {
    format!("{name}: the file has a password. Save a copy without it and use that one.")
}

pub fn unsupported_lock(name: &str) -> String {
    format!(
        "{name}: the file is protected in a way that cannot be read. Save a copy without protection."
    )
}

pub fn no_pdf(name: &str) -> String {
    format!("{name}: this is not a PDF, whatever its name says. Export it again as PDF.")
}

pub fn damaged(name: &str) -> String {
    format!(
        "{name}: the file is damaged or is not what its name says. Open it in its own program and save it again."
    )
}

pub fn empty(name: &str) -> String {
    format!("{name}: there is no text in this file.")
}

pub fn scanned(name: &str) -> String {
    format!(
        "{name}: this PDF has pictures of pages and no text. Recognise its text first, for example with OCR in the PDF reader, and save it."
    )
}

pub fn other_encoding(name: &str) -> String {
    format!("{name}: this is not text in UTF-8. Save it again as UTF-8.")
}

pub fn large_file(name: &str) -> String {
    format!("{name}: the file is larger than 256 MB. Split it into smaller ones.")
}

pub fn long_text(name: &str) -> String {
    format!("{name}: the file has more than 16 MB of text. Split it into smaller ones.")
}

pub fn slow(name: &str) -> String {
    format!("{name}: reading it takes more than a minute. Split it into smaller files.")
}

/// These pages gave no text.
pub fn pages_without_text(pages: &[usize]) -> String {
    format!(
        "No text on {}. {} may be blank or a picture.",
        named(pages),
        if pages.len() == 1 { "It" } else { "They" }
    )
}

pub fn pages_cut(pages: &[usize]) -> String {
    format!("Only a part of {} could be read.", named(pages))
}

pub fn pages_failed(pages: &[usize]) -> String {
    format!("The text of {} could not be read.", named(pages))
}

/// "page 3" or "pages 1, 4–9".
fn named(pages: &[usize]) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for &page in pages {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == page => *last = page,
            _ => runs.push((page, page)),
        }
    }
    let runs: Vec<_> = runs
        .into_iter()
        .map(|(first, last)| match first == last {
            true => first.to_string(),
            false => format!("{first}–{last}"),
        })
        .collect();
    let word = if pages.len() == 1 { "page" } else { "pages" };
    format!("{word} {}", runs.join(", "))
}
