//! `tracked/authors.json`: the names of all documents.

use std::{collections::BTreeMap, io, ops::Range};

use chrono::DateTime;
use flate2::Crc;
use serde::{Deserialize, Serialize};

use super::{Author, AuthorSpan, ChangeAuthors, difference};
use crate::{Entries, Folio, FolioDocument, INFO, Info, archive, tracking};

pub(crate) const AUTHORS: &str = "tracked/authors.json";

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
struct File {
    /// By the identifier of the document.
    documents: BTreeMap<String, Stored>,
}

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
struct Stored {
    #[serde(skip_serializing_if = "StoredText::is_empty")]
    added: StoredText,
    #[serde(skip_serializing_if = "StoredText::is_empty")]
    removed: StoredText,
}

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
struct StoredText {
    /// Of the whole text, in bytes.
    length: usize,
    spans: Vec<StoredSpan>,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
struct StoredSpan {
    start: usize,
    end: usize,
    author: String,
    time: String,
    /// Of the bytes there and around, so that it is known whether they are still these.
    check: String,
}

/// So many bytes before and after a span are in its check.
const AROUND: usize = 32;

impl Stored {
    /// The names of the changes between the earlier and the present text.
    fn names(&self, [earlier, present]: &[String; 2]) -> ChangeAuthors {
        let (removed, added) = (self.removed.spans(earlier), self.added.spans(present));
        ChangeAuthors::with(earlier, present, &removed, &added)
    }
}

impl StoredText {
    fn new(text: &str, spans: &[AuthorSpan]) -> Self {
        let spans = spans.iter().map(|AuthorSpan { range, author }| StoredSpan {
            start: range.start,
            end: range.end,
            author: author.name().to_owned(),
            time: author.time_text(),
            check: check(text, range),
        });
        Self {
            length: text.len(),
            spans: spans.collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The spans that are still in the text for certain: at their place, or as far from its
    /// end as they were.
    fn spans(&self, text: &str) -> Vec<AuthorSpan> {
        let mut spans: Vec<AuthorSpan> = Vec::new();
        for span in &self.spans {
            let end = spans.last().map_or(0, |last| last.range.end);
            let is_here = |range: &Range<usize>| {
                end <= range.start
                    && range.start < range.end
                    && text.get(range.clone()).is_some()
                    && check(text, range) == span.check
            };
            let from_end = |at: usize| (text.len() + at).checked_sub(self.length);
            let places = [
                Some(span.start..span.end),
                from_end(span.start)
                    .zip(from_end(span.end))
                    .map(|(start, end)| start..end),
            ];
            let range = places.into_iter().flatten().find(is_here);
            let time = DateTime::parse_from_rfc3339(&span.time).ok();
            let author = time.and_then(|time| Author::new(&span.author, time.to_utc()));
            if let Some((range, author)) = range.zip(author) {
                spans.push(AuthorSpan { range, author });
            }
        }
        spans
    }
}

fn check(text: &str, range: &Range<usize>) -> String {
    let around = range.start.saturating_sub(AROUND)..(range.end + AROUND).min(text.len());
    let mut crc = Crc::new();
    crc.update(&text.as_bytes()[around]);
    format!("{:08x}", crc.sum())
}

/// The names in the entry. An entry that cannot be read has none.
fn read(entries: &Entries) -> io::Result<File> {
    match entries.contains_key(AUTHORS) {
        true => Ok(serde_json::from_slice(archive::file(entries, AUTHORS)?)?),
        false => Ok(File::default()),
    }
}

fn write(entries: &mut Entries, file: &File) -> io::Result<()> {
    if file.documents.is_empty() {
        entries.remove(AUTHORS);
        return Ok(());
    }
    let mut bytes = serde_json::to_vec_pretty(file)?;
    bytes.push(b'\n');
    archive::insert_file(entries, AUTHORS, &bytes)
}

/// The documents of the present and of the earlier version, if there is one.
fn documents(entries: &Entries) -> Option<[Vec<FolioDocument>; 2]> {
    let info = |name| Info::read(archive::file(entries, name).ok()?).ok();
    Some([
        info(INFO)?.documents,
        info(tracking::TRACKED_INFO)?.documents,
    ])
}

/// The earlier and the present text of a document.
fn texts(
    entries: &Entries,
    [present, earlier]: &[Vec<FolioDocument>; 2],
    id: &str,
) -> Option<[String; 2]> {
    let file = |documents: &[FolioDocument]| {
        let mut documents = documents.iter();
        Some(
            documents
                .find(|document| document.id() == id)?
                .file()
                .to_owned(),
        )
    };
    let text = |name: &str| crate::text(archive::file(entries, name).ok()?).ok();
    Some([
        file(earlier).map_or(Some(String::new()), |file| {
            text(&tracking::tracked_path(&file))
        })?,
        text(&file(present)?)?,
    ])
}

/// The names of every document that has some.
pub(crate) fn all(entries: &Entries) -> BTreeMap<String, ChangeAuthors> {
    let (Some(listed), Ok(file)) = (documents(entries), read(entries)) else {
        return BTreeMap::new();
    };
    let names = file.documents.into_iter().filter_map(|(id, stored)| {
        let names = stored.names(&texts(entries, &listed, &id)?);
        Some((id, names))
    });
    names.collect()
}

/// Writes these names and no others.
pub(crate) fn put<'a>(
    entries: &mut Entries,
    names: impl IntoIterator<Item = (&'a str, &'a ChangeAuthors)>,
) -> io::Result<()> {
    let listed = documents(entries);
    let mut file = File::default();
    for (id, names) in names {
        let texts = listed
            .as_ref()
            .and_then(|listed| texts(entries, listed, id));
        let Some([earlier, present]) = texts else {
            continue;
        };
        if names.is_about(&earlier, &present) {
            let stored = Stored {
                added: StoredText::new(&present, &names.added()),
                removed: StoredText::new(&earlier, &names.removed()),
            };
            if !stored.added.is_empty() || !stored.removed.is_empty() {
                file.documents.insert(id.to_owned(), stored);
            }
        }
    }
    write(entries, &file)
}

/// Makes the names in `new` be about its texts. `live` are those of documents whose changes
/// were followed as they were made. The others follow from `old`, and `author` made what is
/// different there.
pub(crate) fn update(
    old: &Entries,
    new: &mut Entries,
    live: &[(&str, &ChangeAuthors)],
    author: Option<&Author>,
) -> io::Result<()> {
    let named = new.contains_key(AUTHORS) || author.is_some() || !live.is_empty();
    // One that was exchanged is about the new texts already.
    if !named || old.get(AUTHORS) != new.get(AUTHORS) {
        return Ok(());
    }
    let Some(listed) = documents(new) else {
        return Ok(());
    };
    let before = documents(old);
    let known = read(new);
    let mut file = known.as_ref().cloned().unwrap_or_default();
    if let Some([present, _]) = &before {
        for old in present {
            if !listed[0].iter().any(|document| document.id() == old.id()) {
                file.documents.remove(old.id());
            }
        }
    }
    for document in &listed[0] {
        let id = document.id();
        let Some(now) = texts(new, &listed, id) else {
            continue;
        };
        let [earlier, present] = &now;
        let stored = file.documents.get(id).cloned().unwrap_or_default();
        let live = live.iter().find(|(of, _)| *of == id);
        let live = live.map(|(_, names)| *names);
        let live = live.filter(|names| names.is_about(earlier, present));
        let was = before.as_ref().and_then(|listed| texts(old, listed, id));
        // Then those that have no place now stay too: their text may come back.
        let is_same = was.as_ref() == Some(&now)
            && live.is_none_or(|live| {
                live.added() == stored.added.spans(present)
                    && live.removed() == stored.removed.spans(earlier)
            });
        // Without an earlier version before, tracking starts with this.
        if is_same || live.is_none() && before.is_none() {
            continue;
        }
        let names = match (live, was) {
            (Some(live), _) => live.clone(),
            (None, Some(mut was)) => {
                let mut names = stored.names(&was);
                let [old_earlier, old_present] = &mut was;
                let accepted = difference(old_earlier, earlier);
                names.accept(old_earlier, &accepted, old_present);
                names.follow(old_earlier, old_present, present, author);
                names
            }
            (None, None) => {
                let mut names = ChangeAuthors::new(earlier, earlier);
                names.follow(earlier, &mut earlier.clone(), present, author);
                names
            }
        };
        let stored = Stored {
            added: StoredText::new(present, &names.added()),
            removed: StoredText::new(earlier, &names.removed()),
        };
        match stored.added.is_empty() && stored.removed.is_empty() {
            true => file.documents.remove(id),
            false => file.documents.insert(id.to_owned(), stored),
        };
    }
    match known {
        Ok(known) if known == file => Ok(()),
        // It stays as it is until there are names to write.
        Err(_) if file.documents.is_empty() => Ok(()),
        _ => write(new, &file),
    }
}

/// Gives the names to a text whose lines end otherwise now.
pub(crate) fn relocate(
    entries: &mut Entries,
    name: &str,
    old: &str,
    new: &str,
    place: impl Fn(usize) -> usize,
) {
    let (Some([present, earlier]), Ok(mut file)) = (documents(entries), read(entries)) else {
        return;
    };
    let tracked = name.strip_prefix(tracking::PREFIX);
    let (documents, name) = match tracked {
        Some(name) => (earlier, name),
        None => (present, name),
    };
    let mut documents = documents.iter();
    let id = documents
        .find(|document| document.file() == name)
        .map(FolioDocument::id);
    let Some(stored) = id.and_then(|id| file.documents.get_mut(id)) else {
        return;
    };
    let stored = match tracked {
        Some(_) => &mut stored.removed,
        None => &mut stored.added,
    };
    if stored.is_empty() {
        return;
    }
    let mut spans = stored.spans(old);
    for span in &mut spans {
        span.range = place(span.range.start)..place(span.range.end);
    }
    spans.retain(|span| !span.range.is_empty());
    *stored = StoredText::new(new, &spans);
    // It was read, so it can be written.
    _ = write(entries, &file);
}

/// What is wrong with the entry: that it cannot be read, or else the documents in which
/// a name has no place.
pub(crate) fn problems(entries: &Entries) -> io::Result<Vec<FolioDocument>> {
    let file = read(entries)?;
    let Some(listed) = documents(entries) else {
        return Ok(Vec::new());
    };
    let mut lost = listed[0].clone();
    lost.retain(|document| {
        let stored = file.documents.get(document.id());
        let texts = texts(entries, &listed, document.id());
        stored
            .zip(texts)
            .is_some_and(|(stored, [earlier, present])| {
                stored.added.spans(&present).len() < stored.added.spans.len()
                    || stored.removed.spans(&earlier).len() < stored.removed.spans.len()
            })
    });
    Ok(lost)
}

impl Folio {
    /// Who made the changes of a document since the earlier version, or `None` without one.
    /// What the entry says about other texts is left out.
    pub fn change_authors(&self, id: &str) -> io::Result<Option<ChangeAuthors>> {
        let entries = self.entries()?;
        let texts = documents(entries).and_then(|listed| texts(entries, &listed, id));
        Ok(texts.map(|texts| {
            let mut file = read(entries).unwrap_or_default();
            let stored = file.documents.remove(id).unwrap_or_default();
            stored.names(&texts)
        }))
    }

    /// From now on, what is written over a text of this folio without names of its own is a
    /// change by this person.
    pub fn set_author(&mut self, name: &str) {
        self.author = Some(name.to_owned());
    }
}
