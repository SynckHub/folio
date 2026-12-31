//! Clean Word exchange for Folio v0.

mod comments;
mod error;
mod export;
mod import;
mod loss;
mod original;
mod package;
mod picture;
mod redline;
mod running;
pub mod shapes;

use std::{fs, io, path::Path};

pub use error::{DocxError, PackageError, PartError};
pub use export::webp_to_png;
pub use export::{Original, export, export_documents, export_redline, export_with_comments};
pub use folio_format::Resources;
use folio_format::{Cover, OwnPages};
use folio_package::{
    AuthorSpan, ChangeAuthors, CommentThread, Folio, FolioDocument, NewDocument, Publication,
    VersionSource,
};
pub use import::languages::{Languages, Part};
pub use import::{TextPlace, import, literal_number, page_font, write_text};
use loss::Losses;
pub use loss::{Loss, LossKind, LossLocation};
/// What every file of Office is made of.
pub use package::{Escaped, image_type, write_zip};
pub use picture::picture_to_png;

/// Page sizes in twips: width, height.
const NORMAL_MARGIN: u64 = 1_440;

/// A length in points as Word writes it, in twentieths of one.
fn twips(points: f32) -> u64 {
    (points * 20.).round() as u64
}

/// The documents that a Word file has in it, its properties as fields, and the pictures that they
/// show.
#[derive(Debug)]
pub struct Import {
    /// At least one.
    pub documents: Vec<ImportedDocument>,
    pub fields: folio_format::Fields,
    pub assets: Vec<(String, Vec<u8>)>,
    /// The document before the tracked changes in it.
    pub earlier: Option<Earlier>,
    pub losses: Vec<Loss>,
}

#[derive(Debug)]
pub struct ImportedDocument {
    /// None if nothing in it says what it is.
    pub title: Option<DocumentTitle>,
    pub source: String,
    pub pages: OwnPages,
    pub cover: Option<Cover>,
    pub comments: Vec<CommentThread>,
    /// Who added what, as the tracked changes say. In the earlier version, this is who took
    /// out what.
    pub added: Vec<AuthorSpan>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DocumentTitle {
    Cover,
    Contents,
    Text(String),
}

/// What the documents of a Word file are called where their words do not say it.
pub struct DocumentNames<'a> {
    pub cover: &'a str,
    pub contents: &'a str,
    /// The one with this number.
    pub other: &'a dyn Fn(usize) -> String,
}

#[derive(Debug)]
pub struct Earlier {
    pub documents: Vec<ImportedDocument>,
    pub fields: folio_format::Fields,
    /// A picture also in the current document has the same path there.
    pub assets: Vec<(String, Vec<u8>)>,
    /// Who made the changes, in order of appearance.
    pub authors: Vec<String>,
}

impl Import {
    /// The text of each document.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        texts(&self.documents)
    }

    /// All of its text, for a file that has one document.
    #[cfg(test)]
    fn source(&self) -> &str {
        assert_eq!(self.documents.len(), 1, "{self:#?}");
        &self.documents[0].source
    }

    #[cfg(test)]
    fn comments(&self) -> &[CommentThread] {
        &self.documents[0].comments
    }

    /// Write a new folio. The documents before their tracked changes become the
    /// version that the current ones are compared with.
    pub fn create(&self, path: &Path, names: &DocumentNames<'_>, label: &str) -> io::Result<Folio> {
        let called = self.names(names);
        let documents: Vec<_> = self
            .documents
            .iter()
            .zip(&called)
            .map(|(document, name)| NewDocument {
                name,
                text: &document.source,
                pages: document.pages,
                cover: document.cover,
                threads: &document.comments,
            })
            .collect();
        let mut folio = Folio::create_with_documents(path, &documents, &self.fields, &self.assets)?;
        if let Some(earlier) = &self.earlier
            && let Err(error) = earlier.track(&mut folio, &self.documents, label)
        {
            fs::remove_file(path)?;
            return Err(error);
        }
        Ok(folio)
    }

    /// A name for each document, which no other one has.
    fn names(&self, names: &DocumentNames<'_>) -> Vec<String> {
        let mut called = Vec::<String>::new();
        for (index, document) in self.documents.iter().enumerate() {
            let name = match &document.title {
                _ if self.documents.len() == 1 => (names.other)(1),
                Some(DocumentTitle::Cover) => names.cover.to_owned(),
                Some(DocumentTitle::Contents) => names.contents.to_owned(),
                Some(DocumentTitle::Text(text)) => text.clone(),
                None => (names.other)(index + 1),
            };
            let numbered = (2..).map(|number| format!("{name} ({number})"));
            let mut free = std::iter::once(name.clone()).chain(numbered);
            called.extend(free.find(|name| !called.contains(name)));
        }
        called
    }
}

fn texts(documents: &[ImportedDocument]) -> impl Iterator<Item = &str> {
    documents.iter().map(|document| document.source.as_str())
}

impl Earlier {
    /// The text of each document.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        texts(&self.documents)
    }

    #[cfg(test)]
    fn source(&self) -> &str {
        assert_eq!(self.documents.len(), 1, "{self:#?}");
        &self.documents[0].source
    }

    fn track(
        &self,
        folio: &mut Folio,
        current: &[ImportedDocument],
        label: &str,
    ) -> io::Result<()> {
        let now = folio.documents().to_vec();
        let mut documents = Vec::new();
        let mut texts = std::collections::BTreeMap::new();
        // The place in this version of each current document.
        let mut places = vec![None; current.len()];
        let is_same_count = self.documents.len() == current.len();
        for (index, earlier) in self.documents.iter().enumerate() {
            // The changes can add a section or take one out.
            let same = match is_same_count {
                true => Some(index),
                false => current.iter().enumerate().position(|(at, own)| {
                    let is_free = !texts.contains_key(now[at].file());
                    is_free && own.title.is_some() && own.title == earlier.title
                }),
            };
            let mut document = match same {
                Some(at) => {
                    places[at] = Some(index);
                    now[at].clone()
                }
                None => FolioDocument::new(format!("earlier-{}.fdoc", index + 1))?,
            };
            document.set_pages(earlier.pages);
            document.set_cover(earlier.cover);
            texts.insert(
                document.file().to_owned(),
                earlier.source.clone().into_bytes(),
            );
            documents.push(document);
        }
        let tracked =
            folio.create_tracked(VersionSource::Word, label, &documents, &texts, &self.fields)?;
        for (path, bytes) in &self.assets {
            if tracked.asset(path).is_ok() {
                continue;
            }
            folio.write_tracked_asset(path, Some(bytes))?;
        }
        let names = current.iter().zip(places).map(|(own, place)| {
            let earlier = place.map(|index: usize| &self.documents[index]);
            let (text, removed) = earlier.map_or(("", &[][..]), |document| {
                (&document.source, &document.added)
            });
            ChangeAuthors::with(text, &own.source, removed, &own.added)
        });
        let names: Vec<_> = names.collect();
        let names: Vec<_> = now.iter().map(FolioDocument::id).zip(&names).collect();
        folio
            .publish_documents(&now, &[], None, &[], &names, Default::default())?
            .map_or(Ok(()), Publication::finish)
    }
}

/// A complete Word package and a report of conversion losses.
#[derive(Debug)]
pub struct Export {
    pub bytes: Vec<u8>,
    pub losses: Vec<Loss>,
}

/// Whether an address can stand in a file that goes to others.
pub fn external_link(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && ["http", "https", "mailto"]
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    })
}

#[cfg(test)]
mod tests;
