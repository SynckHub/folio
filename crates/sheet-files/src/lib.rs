//! The text of a document, so that an AI can answer questions about it, and
//! the check that the words it quotes are really there.

mod find;
mod messages;
mod pdf;

use std::{
    fs,
    io::{self, Read as _},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use folio_docx::LossKind;
use folio_format::{Document, Fields, parse, plain_texts, running_texts};
use folio_package::FolioArchive;
use sha2::{Digest as _, Sha256};

pub use find::{Place, closest, find};

/// The kinds of files that can be read, by the end of their names.
pub const KINDS: &[&str] = &["pdf", "docx", "folio", "fdoc", "txt", "md", "csv"];

const MAX_FILE: u64 = 256 << 20;
/// A file that is only text.
const MAX_PLAIN: usize = 16 << 20;
/// All the text of one document.
const MAX_TEXT: usize = 16 << 20;
const MAX_TIME: Duration = Duration::from_secs(60);
/// Documents nest, and the callers may have small stacks.
const STACK: usize = 16 << 20;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Text {
    /// The first is page 1. A format without pages has one.
    pub pages: Vec<String>,
    /// What could not be read, or was read in a way that matters, in sentences.
    pub notes: Vec<String>,
    /// The [`digest`] of the bytes that this was read from.
    pub digest: String,
}

/// The SHA-256 of the bytes of a file, in hexadecimal.
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The [`digest`] of a file, without reading what it says.
pub fn digest_file(path: &Path) -> Result<String, String> {
    let mut hash = Sha256::new();
    io::copy(&mut open(path)?, &mut hash).map_err(|error| messages::unreadable(path, &error))?;
    Ok(format!("{:x}", hash.finalize()))
}

/// Reads a document. The errors say what to do about them.
pub fn read(path: &Path) -> Result<Text, String> {
    let mut bytes = Vec::new();
    open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| messages::unreadable(path, &error))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    read_bytes(&name, bytes)
}

/// Reads a document whose `name` says what it is.
pub fn read_bytes(name: &str, bytes: Vec<u8>) -> Result<Text, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err(messages::large_file(name));
    }
    let kind = Path::new(name)
        .extension()
        .and_then(|kind| kind.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let stop = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::sync_channel(1);
    let reader = thread::Builder::new()
        .name("read document".into())
        .stack_size(STACK)
        .spawn({
            let (name, stop) = (name.to_owned(), Arc::clone(&stop));
            move || {
                let digest = digest(&bytes);
                let read = read_kind(&name, &kind, bytes, &stop);
                let _ = send.send(read.map(|(pages, notes)| Text {
                    pages,
                    notes,
                    digest,
                }));
            }
        })
        .map_err(|error| messages::unreadable(Path::new(name), &error))?;
    let read = receive.recv_timeout(MAX_TIME);
    match read {
        Err(RecvTimeoutError::Timeout) => {
            stop.store(true, Ordering::Relaxed);
            return Err(messages::slow(name));
        }
        // It ended without an answer: a bug in a reader met a broken file.
        Err(RecvTimeoutError::Disconnected) => {
            let _ = reader.join();
            return Err(messages::damaged(name));
        }
        Ok(read) => read,
    }
    .and_then(|text| usable(name, text))
}

/// What a document says whose text is known already.
pub fn read_text(name: &str, text: &str) -> Result<Text, String> {
    usable(
        name,
        Text {
            pages: vec![text.into()],
            notes: Vec::new(),
            digest: digest(text.as_bytes()),
        },
    )
}

fn usable(name: &str, text: Text) -> Result<Text, String> {
    if text.pages.iter().map(String::len).sum::<usize>() > MAX_TEXT {
        return Err(messages::long_text(name));
    }
    let mut pages = text.pages.iter();
    match pages.any(|page| page.contains(char::is_alphanumeric)) {
        true => Ok(text),
        false => Err(messages::empty(name)),
    }
}

/// Opens a regular file: a pipe or a device could wait or go on for ever.
fn open(path: &Path) -> Result<fs::File, String> {
    let failed = |error: io::Error| messages::unreadable(path, &error);
    if !fs::metadata(path).map_err(failed)?.is_file() {
        return Err(messages::no_file(path));
    }
    let file = fs::File::open(path).map_err(failed)?;
    if file.metadata().map_err(failed)?.len() > MAX_FILE {
        return Err(messages::large_file(&path.display().to_string()));
    }
    Ok(file)
}

type Read = (Vec<String>, Vec<String>);

fn read_kind(name: &str, kind: &str, bytes: Vec<u8>, stop: &AtomicBool) -> Result<Read, String> {
    match kind {
        "pdf" => pdf::read(name, bytes, stop),
        "docx" => word(name, &bytes),
        "folio" => {
            let archive = FolioArchive::from_bytes(&bytes).map_err(|_| messages::damaged(name))?;
            let sources: Vec<_> = archive
                .documents()
                .iter()
                .map(|document| {
                    let bytes = archive.document_bytes(document.file())?;
                    let source = str::from_utf8(bytes).map_err(io::Error::other)?;
                    Ok((document.name(), source))
                })
                .collect::<io::Result<_>>()
                .map_err(|_| messages::damaged(name))?;
            Ok((vec![folio_text(&sources, archive.fields())], Vec::new()))
        }
        "fdoc" => {
            let source = plain(name, bytes)?;
            let text = folio_text(&[(name, &source)], &Fields::default());
            Ok((vec![text], Vec::new()))
        }
        "txt" | "md" | "csv" => Ok((vec![plain(name, bytes)?], Vec::new())),
        "doc" => Err(messages::old_word(name)),
        _ => Err(messages::unknown(name)),
    }
}

/// The text of the documents of a folio, each a name and its source.
fn folio_text(sources: &[(&str, &str)], fields: &Fields) -> String {
    let documents: Vec<Document> = sources.iter().map(|(_, source)| parse(source)).collect();
    let mut whole = String::new();
    for ((name, _), text) in sources.iter().zip(plain_texts(&documents, fields)) {
        if sources.len() > 1 {
            whole.extend([name, "\n"]);
        }
        whole += &text;
    }
    for line in running_texts(fields) {
        whole.extend([line.as_str(), "\n"]);
    }
    whole
}

fn plain(name: &str, bytes: Vec<u8>) -> Result<String, String> {
    if bytes.len() > MAX_PLAIN {
        return Err(messages::long_text(name));
    }
    let text = String::from_utf8(bytes).map_err(|_| messages::other_encoding(name))?;
    if text.contains('\0') {
        return Err(messages::other_encoding(name));
    }
    Ok(match text.strip_prefix('\u{feff}') {
        Some(text) => text.to_owned(),
        None => text,
    })
}

fn word(name: &str, bytes: &[u8]) -> Result<Read, String> {
    let import = folio_docx::import(bytes).map_err(|error| match error {
        folio_docx::DocxError::Package(folio_docx::PackageError::Locked) => messages::locked(name),
        folio_docx::DocxError::Package(folio_docx::PackageError::OlderFormat) => {
            messages::old_word(name)
        }
        _ => messages::damaged(name),
    })?;
    let accepted = |kind: &LossKind| matches!(kind, LossKind::AcceptedChanges(_));
    let mut notes = Vec::new();
    if import.earlier.is_some() || import.losses.iter().any(|loss| accepted(&loss.kind)) {
        notes.push(messages::TRACKED_CHANGES.into());
    }
    notes.extend(
        import
            .losses
            .iter()
            .filter(|loss| {
                matches!(
                    loss.kind,
                    LossKind::HiddenTextOmitted
                        | LossKind::DrawingFlattened
                        | LossKind::MissingFootnoteDefinition
                )
            })
            .map(|loss| loss.kind.to_string()),
    );
    // One text, as in Word.
    let text = import.texts().collect::<Vec<_>>().join("\n");
    Ok((vec![folio_text(&[(name, &text)], &import.fields)], notes))
}

#[cfg(test)]
mod tests;
