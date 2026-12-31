use std::{collections::HashSet, io, ops::Range};

use chrono::{DateTime, SecondsFormat, Utc};
use folio_format::commands::Edit;
use serde::{Deserialize, Serialize};

use crate::{Container, Entries, Folio, FolioDocument, PackageError, archive, documents};

pub(super) const PREFIX: &str = "comments/";
const CONTEXT: usize = 32;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CommentAnchor {
    pub start: usize,
    pub end: usize,
    pub quote: String,
    pub prefix: String,
    pub suffix: String,
    /// The words that it was about before somebody replaced them. If they come back, as after
    /// an undo, it is about them again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<Box<CommentAnchor>>,
}

impl CommentAnchor {
    pub fn at(text: &str, range: Range<usize>) -> Option<Self> {
        let quote = text.get(range.clone())?;
        let prefix = &text[..range.start];
        let prefix_start = prefix
            .char_indices()
            .rev()
            .nth(CONTEXT)
            .map_or(0, |(index, ch)| index + ch.len_utf8());
        let suffix = &text[range.end..];
        let suffix_end = suffix
            .char_indices()
            .nth(CONTEXT)
            .map_or(suffix.len(), |(index, _)| index);
        Some(Self {
            start: range.start,
            end: range.end,
            quote: quote.into(),
            prefix: prefix[prefix_start..].into(),
            suffix: suffix[..suffix_end].into(),
            replaced: None,
        })
    }

    /// The same words after the edits of `old`, in order, that gave `new`. If an
    /// edit replaced some of them and they are not in what it wrote, that is
    /// what the comment is about now.
    pub fn moved(&self, old: &str, edits: &[Edit], new: &str) -> Option<Self> {
        let range = self.resolve(old)?;
        let (mut start, mut end) = (range.start, range.end);
        let mut is_replaced = false;
        for (of, with) in edits.iter().rev() {
            if of.end <= range.start {
                start = start - of.len() + with.len();
                end = end - of.len() + with.len();
            } else if of.start < range.end {
                is_replaced = true;
                start = start.min(of.start);
                end = end.max(of.end) - of.len() + with.len();
            }
        }
        let mut replaced = self.replaced.clone();
        if is_replaced {
            let written = &new[start..end];
            let words = [Some(self), self.replaced.as_deref()];
            let found = words.into_iter().flatten().find_map(|words| {
                let words = Self {
                    start: words.start.saturating_sub(start),
                    end: words.end.saturating_sub(start),
                    ..words.clone()
                };
                let place = words.resolve(written)?;
                Some((place, words.replaced))
            });
            match found {
                Some((place, before)) => {
                    (start, end) = (start + place.start, start + place.end);
                    replaced = before;
                }
                None => replaced = replaced.or_else(|| Some(Box::new(self.clone()))),
            }
        }
        let anchor = Self::at(new, start..end).filter(|_| start < end)?;
        Some(Self { replaced, ..anchor })
    }

    /// Keep a still-valid range. Otherwise rank exact, possibly overlapping
    /// matches by adjacent context, distance, then earlier source position.
    pub fn resolve(&self, text: &str) -> Option<Range<usize>> {
        let range = self.start..self.end;
        if text.get(range.clone()) == Some(self.quote.as_str())
            && (!self.quote.is_empty()
                || (text[..range.start].ends_with(&self.prefix)
                    && text[range.end..].starts_with(&self.suffix)))
        {
            return Some(range);
        }

        let score = |start: usize| {
            let end = start + self.quote.len();
            let prefix = text[..start]
                .chars()
                .rev()
                .zip(self.prefix.chars().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let suffix = text[end..]
                .chars()
                .zip(self.suffix.chars())
                .take_while(|(a, b)| a == b)
                .count();
            (
                std::cmp::Reverse(prefix + suffix),
                start.abs_diff(self.start),
                start,
            )
        };
        if self.quote.is_empty() {
            if self.prefix.is_empty() && self.suffix.is_empty() {
                return None;
            }
            return text
                .char_indices()
                .map(|(index, _)| index)
                .chain([text.len()])
                .filter(|&index| {
                    text[..index].ends_with(&self.prefix) && text[index..].starts_with(&self.suffix)
                })
                .min_by_key(|&index| score(index))
                .map(|index| index..index);
        }
        let mut tail = text;
        let mut offset = 0;
        let mut best = None;
        while let Some(index) = tail.find(&self.quote) {
            let start = offset + index;
            let candidate = score(start);
            if best.is_none_or(|best| candidate < best) {
                best = Some(candidate);
            }
            offset = start + self.quote.chars().next().unwrap().len_utf8();
            tail = &text[offset..];
        }
        best.map(|(_, _, start)| start..start + self.quote.len())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CommentThread {
    pub id: String,
    pub anchor: CommentAnchor,
    pub shared: bool,
    pub resolved: bool,
    pub comments: Vec<Comment>,
}

impl CommentThread {
    pub fn new(anchor: CommentAnchor, comment: Comment) -> io::Result<Self> {
        Ok(Self {
            id: documents::new_id()?,
            anchor,
            shared: false,
            resolved: false,
            comments: vec![comment],
        })
    }

    /// Whether the thread may leave with its document: shared, open, and still
    /// attached to words in `text`.
    pub fn is_sendable(&self, text: &str) -> bool {
        self.shared && !self.resolved && self.anchor.resolve(text).is_some()
    }

    pub fn duplicate(&self) -> io::Result<Self> {
        let mut copy = self.clone();
        copy.id = documents::new_id()?;
        for comment in &mut copy.comments {
            comment.id = documents::new_id()?;
        }
        Ok(copy)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub created: String,
    pub text: String,
}

impl Comment {
    pub fn new(author: String, text: String) -> io::Result<Self> {
        Self::at(
            author,
            Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
            text,
        )
    }

    pub fn at(author: String, created: String, text: String) -> io::Result<Self> {
        Ok(Self {
            id: documents::new_id()?,
            author,
            created,
            text,
        })
    }
}

/// Whether a comment can have this as its time.
pub fn is_time(text: &str) -> bool {
    DateTime::parse_from_rfc3339(text).is_ok()
}

/// A new identifier for a thread.
pub fn comment_id() -> io::Result<String> {
    documents::new_id()
}

#[derive(Deserialize, Serialize)]
struct File<T> {
    threads: T,
}

impl Folio {
    /// Read a live document's sidecar by its stable document ID.
    pub fn comments(&self, id: &str) -> io::Result<Vec<CommentThread>> {
        let is_text = |part: &FolioDocument| crate::documents::is_text(part.file());
        if !self
            .parts()
            .iter()
            .any(|part| part.id() == id && is_text(part))
        {
            return Err(PackageError::UnknownCommentDocument(id.into()).into());
        }
        read(self.entries()?, &path(id))
    }

    /// Duplicate the source and its comments in the same archive replacement.
    pub fn duplicate_document(&mut self, id: &str, file: String) -> io::Result<String> {
        let mut documents = self.documents().to_vec();
        let index = documents
            .iter()
            .position(|entry| entry.id() == id)
            .ok_or_else(|| PackageError::UnknownDocument(id.into()))?;
        let duplicate = documents[index].duplicate(file.clone())?;
        let comments = self
            .comments(id)?
            .iter()
            .map(CommentThread::duplicate)
            .collect::<io::Result<Vec<_>>>()?;
        let bytes = self.document_bytes(documents[index].file())?.to_vec();
        let id = duplicate.id().to_owned();
        documents.insert(index + 1, duplicate);
        self.write_documents_with_comments(
            &documents,
            &[(&file, &bytes)],
            None,
            &[(&id, &comments)],
        )?;
        Ok(id)
    }
}

impl Container {
    /// Gives a document or a presentation these comments, and no others.
    pub fn put_comments(
        entries: &mut Entries,
        part: &FolioDocument,
        threads: &[CommentThread],
    ) -> io::Result<()> {
        write(entries, part.id(), threads)
    }

    /// Makes edits in a document, given in order, and keeps its comments with
    /// their words.
    pub fn edit_document(
        entries: &mut Entries,
        document: &FolioDocument,
        edits: &[Edit],
    ) -> io::Result<()> {
        let old = crate::text(archive::file(entries, document.file())?)?;
        let mut new = old.clone();
        for (range, with) in edits.iter().rev() {
            new.replace_range(range.clone(), with);
        }
        archive::insert_file(entries, document.file(), new.as_bytes())?;
        // Those that cannot be read stay as they are, and `check` says so.
        let Ok(mut threads) = read(entries, &path(document.id())) else {
            return Ok(());
        };
        for thread in &mut threads {
            if let Some(anchor) = thread.anchor.moved(&old, edits, &new) {
                thread.anchor = anchor;
            }
        }
        write(entries, document.id(), &threads)
    }
}

pub(super) fn path(id: &str) -> String {
    format!("{PREFIX}{id}.json")
}

pub(super) fn read(entries: &Entries, path: &str) -> io::Result<Vec<CommentThread>> {
    if !entries.contains_key(path) {
        return Ok(Vec::new());
    }
    let file: File<Vec<CommentThread>> = serde_json::from_slice(archive::file(entries, path)?)
        .map_err(|error| PackageError::InvalidCommentsJson {
            path: path.into(),
            error,
        })?;
    validate(path, &file.threads)?;
    Ok(file.threads)
}

pub(super) fn write(entries: &mut Entries, id: &str, threads: &[CommentThread]) -> io::Result<()> {
    let path = path(id);
    if read(entries, &path).is_ok_and(|saved| saved == threads) {
        return Ok(());
    }
    validate(&path, threads)?;
    if threads.is_empty() {
        entries.remove(&path);
    } else {
        let mut bytes = serde_json::to_vec_pretty(&File { threads }).map_err(|error| {
            PackageError::InvalidCommentsJson {
                path: path.clone(),
                error,
            }
        })?;
        bytes.push(b'\n');
        archive::insert_file(entries, &path, &bytes)?;
    }
    Ok(())
}

fn validate(path: &str, threads: &[CommentThread]) -> io::Result<()> {
    let mut ids = HashSet::new();
    for thread in threads {
        let anchor = &thread.anchor;
        if !documents::valid_id(&thread.id)
            || !ids.insert(&thread.id)
            || anchor.end.checked_sub(anchor.start) != Some(anchor.quote.len())
            || anchor.prefix.chars().count() > CONTEXT
            || anchor.suffix.chars().count() > CONTEXT
            || thread.comments.is_empty()
        {
            return Err(PackageError::InvalidCommentThread(path.into()).into());
        }
        for comment in &thread.comments {
            if !documents::valid_id(&comment.id)
                || !ids.insert(&comment.id)
                || !is_time(&comment.created)
            {
                return Err(PackageError::InvalidComment(path.into()).into());
            }
        }
    }
    Ok(())
}
