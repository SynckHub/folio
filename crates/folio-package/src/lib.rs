//! Folio ZIP archives and their document, field and asset resources.

mod archive;
mod authors;
mod check;
mod comments;
mod container;
mod documents;
mod error;
mod line_endings;
mod repair;
mod storage;
mod tracking;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::{fmt, fs};

use documents::Info;
use folio_format::{Cover, Fields, OwnPages, Resources, commands::set_table_source};
use publish::Publisher;

pub use archive::{Entries, Entry};
pub use authors::{Author, AuthorSpan, ChangeAuthors};
pub use check::{Diagnostic, DiagnosticKind, check};
pub use comments::{Comment, CommentAnchor, CommentThread, comment_id, is_time};
pub use container::Container;
pub use documents::{FolioDocument, PartKind, Place};
pub use error::PackageError;
pub use publish::FileIdentity as FileStamp;
pub use repair::{Damage, Harm, Repair, Thing, repair};
pub use tracking::{TrackedVersion, VersionSource, asset_references};

const INFO: &str = "info.json";
const MAIN: &str = "text.fdoc";
const FORMAT_VERSION: u64 = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    Folio(PathBuf),
    Plain(PathBuf),
}

#[derive(Debug)]
pub struct Publication {
    pub stamp: FileStamp,
    pub conflict: Option<PathBuf>,
    pub cleanup_error: Option<io::Error>,
}

impl Publication {
    pub fn finish(self) -> io::Result<()> {
        self.cleanup_error.map_or(Ok(()), Err)
    }
}

/// A document that a new folio starts with.
pub struct NewDocument<'a> {
    pub name: &'a str,
    pub text: &'a str,
    pub pages: OwnPages,
    pub cover: Option<Cover>,
    pub threads: &'a [CommentThread],
}

pub struct Folio {
    source: Source,
    archive: Option<FolioArchive>,
    stamp: FileStamp,
    /// Who makes the changes that are written without names of their own.
    author: Option<String>,
}

/// The contents of one folio generation, independently of its storage path.
pub struct FolioArchive {
    entries: Entries,
    /// The texts that do not have the line endings of a folio in the file. Here they do.
    unified: Vec<String>,
    fields: Fields,
    info: Info,
}

impl FolioArchive {
    fn read(reader: impl io::Read + io::Seek, size: u64) -> io::Result<Self> {
        let (entries, unified) = archive::read(reader, size)?;
        let (info, fields) = metadata(&entries)?;
        Ok(Self {
            entries,
            unified,
            fields,
            info,
        })
    }

    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        Self::read(Cursor::new(bytes), bytes.len() as u64)
    }

    pub fn documents(&self) -> &[FolioDocument] {
        &self.info.documents
    }

    /// The documents and everything else that the folio lists, in its order.
    pub fn parts(&self) -> &[FolioDocument] {
        &self.info.parts
    }

    pub fn document_bytes(&self, file: &str) -> io::Result<&[u8]> {
        documents::validate_file(file)?;
        archive::file(&self.entries, file)
    }

    pub fn fields(&self) -> &Fields {
        &self.fields
    }

    /// Asset paths and contents in archive entry name order.
    pub fn assets(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.entries.iter().filter_map(|(name, entry)| match entry {
            Entry::File(bytes) if name.starts_with("assets/") => {
                Some((name.as_str(), bytes.as_ref()))
            }
            _ => None,
        })
    }
}

static WRITES: Mutex<()> = Mutex::new(());

impl fmt::Debug for Folio {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Folio")
            .field("source", &self.source)
            .finish()
    }
}

impl Folio {
    pub fn open(path: &Path) -> io::Result<Self> {
        storage::require_file(path)?;
        let disk_path = dunce::canonicalize(path)?;
        let file = fs::File::open(&disk_path)?;
        let stamp = FileStamp::from_file(&file)?;
        let size = file.metadata()?.len();
        match storage::extension(path).as_deref() {
            Some("folio") => {
                let archive = FolioArchive::read(&file, size)?;
                if FileStamp::from_file(&file)? != stamp {
                    return Err(PackageError::StaleArchive.into());
                }
                Ok(Self {
                    source: Source::Folio(disk_path),
                    archive: Some(archive),
                    stamp,
                    author: None,
                })
            }
            Some("md" | "txt") => Ok(Self {
                source: Source::Plain(disk_path),
                archive: None,
                stamp,
                author: None,
            }),
            _ => Err(storage::invalid_document(path)),
        }
    }

    pub fn source(&self) -> Source {
        self.source.clone()
    }

    /// The generation this file was opened from or last saved to.
    pub fn file_stamp(&self) -> FileStamp {
        self.stamp
    }

    pub fn description(&self) -> Option<&str> {
        self.archive.as_ref()?.info.description()
    }

    pub fn format_version(&self) -> Option<u64> {
        self.archive.as_ref().map(|_| FORMAT_VERSION)
    }

    pub fn create(path: &Path, text: &str) -> io::Result<Self> {
        Self::create_with_assets(path, text, &[])
    }

    /// Publish an imported document only after its text and assets have been written.
    pub fn create_with_assets(
        path: &Path,
        text: &str,
        assets: &[(String, Vec<u8>)],
    ) -> io::Result<Self> {
        Self::create_with_fields(path, text, &Fields::default(), assets)
    }

    pub fn create_with_fields(
        path: &Path,
        text: &str,
        fields: &Fields,
        assets: &[(String, Vec<u8>)],
    ) -> io::Result<Self> {
        Self::create_with_comments(path, text, fields, assets, &[])
    }

    pub fn create_with_comments(
        path: &Path,
        text: &str,
        fields: &Fields,
        assets: &[(String, Vec<u8>)],
        threads: &[CommentThread],
    ) -> io::Result<Self> {
        Self::create_named(path, "Document 1", text, fields, assets, threads)
    }

    pub fn create_named(
        path: &Path,
        name: &str,
        text: &str,
        fields: &Fields,
        assets: &[(String, Vec<u8>)],
        threads: &[CommentThread],
    ) -> io::Result<Self> {
        Self::create_published(
            path,
            name,
            text,
            fields,
            assets,
            threads,
            Publisher::default(),
        )
    }

    pub fn create_published(
        path: &Path,
        name: &str,
        text: &str,
        fields: &Fields,
        assets: &[(String, Vec<u8>)],
        threads: &[CommentThread],
        publisher: Publisher<'_>,
    ) -> io::Result<Self> {
        let document = NewDocument {
            name,
            text,
            pages: OwnPages::default(),
            cover: None,
            threads,
        };
        Self::publish_new(path, &[document], fields, assets, publisher)
    }

    /// A folio with these documents, in their order.
    pub fn create_with_documents(
        path: &Path,
        documents: &[NewDocument<'_>],
        fields: &Fields,
        assets: &[(String, Vec<u8>)],
    ) -> io::Result<Self> {
        Self::publish_new(path, documents, fields, assets, Publisher::default())
    }

    fn publish_new(
        path: &Path,
        new: &[NewDocument<'_>],
        fields: &Fields,
        assets: &[(String, Vec<u8>)],
        publisher: Publisher<'_>,
    ) -> io::Result<Self> {
        storage::require_extension(path, "folio")?;
        let mut entries = Entries::new();
        let mut documents = Vec::new();
        for new in new {
            let file = match documents.is_empty() {
                true => MAIN.to_owned(),
                false => documents::free_file(&entries, new.name, PartKind::Document),
            };
            let mut document = FolioDocument::new(file)?;
            document.rename(new.name)?;
            document.set_pages(new.pages);
            document.set_cover(new.cover);
            archive::insert_file(&mut entries, document.file(), new.text.as_bytes())?;
            documents.push(document);
        }
        documents::validate_list(&documents)?;
        let info = Info::new(documents);
        archive::insert_file(&mut entries, INFO, &info.update(&info.parts).unwrap())?;
        Container::put_fields(&mut entries, fields)?;
        for (path, bytes) in assets {
            asset_path(path)?;
            if entries.contains_key(path) {
                return Err(PackageError::AlreadyExists(path.into()).into());
            }
            archive::insert_file(&mut entries, path, bytes)?;
        }
        for (document, new) in info.documents.iter().zip(new) {
            comments::write(&mut entries, document.id(), new.threads)?;
        }
        let publication = archive::write(publisher, path, &entries, false, None)?;
        let stamp = publication.stamp;
        publication.finish()?;
        let folio = Self::open(path)?;
        if folio.stamp != stamp {
            return Err(PackageError::ChangedOnDisk.into());
        }
        Ok(folio)
    }

    pub fn main_text(&self) -> io::Result<String> {
        match &self.source {
            Source::Plain(path) => {
                storage::require_file(path)?;
                fs::read_to_string(path)
            }
            Source::Folio(_) => {
                let first = self.documents().first();
                self.document_text(first.map_or(MAIN, FolioDocument::file))
            }
        }
    }

    pub fn write_main_text(&mut self, bytes: &[u8]) -> io::Result<()> {
        match &self.source {
            Source::Plain(path) => {
                std::str::from_utf8(bytes).map_err(PackageError::InvalidText)?;
                self.stamp = write_file_checked(path, bytes, Some(self.stamp))?;
                Ok(())
            }
            Source::Folio(_) => self.write_document(None, Some(bytes), None),
        }
    }

    pub fn archive(&self) -> Option<&FolioArchive> {
        self.archive.as_ref()
    }

    pub fn documents(&self) -> &[FolioDocument] {
        self.archive().map_or(&[], FolioArchive::documents)
    }

    /// The documents and everything else that the folio lists, in its order.
    pub fn parts(&self) -> &[FolioDocument] {
        self.archive().map_or(&[], FolioArchive::parts)
    }

    /// Writes the order, the names and the setup of the same parts.
    pub fn write_parts(&mut self, parts: &[FolioDocument]) -> io::Result<()> {
        let archive = self.archive.as_ref().ok_or_else(plain_resources)?;
        documents::validate_list(parts)?;
        let files = |parts: &[FolioDocument]| -> BTreeSet<_> {
            let parts = parts.iter();
            parts
                .map(|p| (p.id().to_owned(), p.file().to_owned()))
                .collect()
        };
        if files(parts) != files(archive.parts()) {
            return Err(PackageError::InvalidDocumentList.into());
        }
        let Some(info) = archive.info.update(parts) else {
            return Ok(());
        };
        let mut updated = archive.entries.clone();
        archive::insert_file(&mut updated, INFO, &info)?;
        self.commit(updated)
    }

    /// Where the files of fields, the pictures and the properties are in the list.
    pub fn places(&self) -> io::Result<Vec<Place>> {
        Container::places(self.entries()?)
    }

    pub fn write_places(&mut self, places: &[Place]) -> io::Result<()> {
        let mut updated = self.entries()?.clone();
        Container::put_places(&mut updated, places)?;
        self.commit(updated)
    }

    /// Puts a part, or what has a place, beside another one. Says whether it was elsewhere.
    pub fn move_beside(&mut self, file: &str, beside: &str, after: bool) -> io::Result<bool> {
        let mut updated = self.entries()?.clone();
        Container::move_beside(&mut updated, file, beside, after)?;
        let has_moved = &updated != self.entries()?;
        self.commit(updated)?;
        Ok(has_moved)
    }

    /// Puts these sheets in Support.
    pub fn support_sheets(&mut self, is_one: impl Fn(&FolioDocument) -> bool) -> io::Result<()> {
        let sheets = self.parts().iter();
        let sheets = sheets.filter(|part| part.kind() == PartKind::Sheet && is_one(part));
        let files: Vec<_> = sheets.map(|part| part.file().to_owned()).collect();
        if files.is_empty() {
            return Ok(());
        }
        let mut updated = self.entries()?.clone();
        for file in &files {
            Container::set_support(&mut updated, file, true)?;
        }
        self.commit(updated)
    }

    /// Puts a part, or what has a place, in Support or out of it.
    pub fn set_support(&mut self, file: &str, is_support: bool) -> io::Result<()> {
        let mut updated = self.entries()?.clone();
        Container::set_support(&mut updated, file, is_support)?;
        self.commit(updated)
    }

    pub fn document_text(&self, file: &str) -> io::Result<String> {
        text(self.document_bytes(file)?)
    }

    pub fn document_bytes(&self, file: &str) -> io::Result<&[u8]> {
        self.archive()
            .ok_or_else(plain_resources)?
            .document_bytes(file)
    }

    /// The files at the root that could be documents or sheets, listed or not.
    pub fn part_files(&self) -> Vec<String> {
        self.archive
            .as_ref()
            .into_iter()
            .flat_map(|archive| &archive.entries)
            .filter(|(file, entry)| {
                matches!(entry, Entry::File(_))
                    && !file.contains('/')
                    && documents::kind(file) != PartKind::Other
            })
            .map(|(file, _)| file.clone())
            .collect()
    }

    /// Asset paths and sizes in archive entry name order.
    pub fn assets(&self) -> impl Iterator<Item = (&str, u64)> {
        self.archive
            .as_ref()
            .into_iter()
            .flat_map(FolioArchive::assets)
            .map(|(name, bytes)| (name, bytes.len() as u64))
    }

    /// Borrow the contents of an asset from the open archive.
    pub fn asset_bytes(&self, path: &str) -> io::Result<&[u8]> {
        asset_path(path)?;
        self.read_entry(path)
    }

    /// The folio-wide values, or `None` for standalone text.
    pub fn fields(&self) -> Option<&Fields> {
        self.archive().map(FolioArchive::fields)
    }

    pub fn write_fields(&mut self, fields: &Fields) -> io::Result<()> {
        self.write_document(None, None, Some(fields))
    }

    /// Append a document with a unique archive filename and the supplied display name.
    pub fn add_document(&mut self, name: &str, bytes: &[u8]) -> io::Result<String> {
        self.insert_document(self.documents().len(), name, None, bytes)
    }

    /// Adds a presentation, and gives its file.
    pub fn add_slides(&mut self, name: &str, bytes: &[u8]) -> io::Result<String> {
        let mut updated = self.entries()?.clone();
        let file = Container::add_slides(&mut updated, name, bytes)?;
        self.commit(updated)?;
        Ok(file)
    }

    pub fn remove_slides(&mut self, file: &str) -> io::Result<()> {
        let mut updated = self.entries()?.clone();
        Container::remove_slides(&mut updated, file)?;
        self.commit(updated)
    }

    /// The same at a place in the list, as a cover or not.
    pub fn insert_document(
        &mut self,
        index: usize,
        name: &str,
        cover: Option<Cover>,
        bytes: &[u8],
    ) -> io::Result<String> {
        let file = documents::free_file(self.entries()?, name, PartKind::Document);
        let mut document = FolioDocument::new(file.clone())?;
        document.set_name(name);
        document.set_cover(cover);
        let mut documents = self.documents().to_vec();
        documents.insert(index, document);
        self.write_documents(&documents, &[(&file, bytes)], None)?;
        Ok(file)
    }

    pub fn write_document(
        &mut self,
        file: Option<&str>,
        bytes: Option<&[u8]>,
        fields: Option<&Fields>,
    ) -> io::Result<()> {
        let documents = self.documents().to_vec();
        let texts = bytes
            .map(|bytes| {
                let file = file
                    .or_else(|| documents.first().map(FolioDocument::file))
                    .ok_or_else(plain_resources)?;
                Ok::<_, io::Error>((file, bytes))
            })
            .transpose()?;
        self.write_documents(&documents, texts.as_slice(), fields)
    }

    /// Save a folio's order, names, edited texts and fields in one replacement.
    pub fn write_documents(
        &mut self,
        documents: &[FolioDocument],
        texts: &[(&str, &[u8])],
        fields: Option<&Fields>,
    ) -> io::Result<()> {
        self.write_documents_with_comments(documents, texts, fields, &[])
    }

    pub fn write_documents_with_comments(
        &mut self,
        documents: &[FolioDocument],
        texts: &[(&str, &[u8])],
        fields: Option<&Fields>,
        comments: &[(&str, &[CommentThread])],
    ) -> io::Result<()> {
        let publisher = Publisher::default();
        self.publish_documents(documents, texts, fields, comments, &[], publisher)?
            .map_or(Ok(()), Publication::finish)
    }

    /// Saves with the comments and the names of changes that are given by document identifier.
    pub fn publish_documents(
        &mut self,
        documents: &[FolioDocument],
        texts: &[(&str, &[u8])],
        fields: Option<&Fields>,
        comments: &[(&str, &[CommentThread])],
        authors: &[(&str, &ChangeAuthors)],
        publisher: Publisher<'_>,
    ) -> io::Result<Option<Publication>> {
        let mut updated = self.entries()?.clone();
        self.update_documents(&mut updated, documents, texts, fields, comments)?;
        self.publish(updated, authors, publisher)
    }

    fn update_documents(
        &self,
        updated: &mut Entries,
        documents: &[FolioDocument],
        texts: &[(&str, &[u8])],
        fields: Option<&Fields>,
        comments: &[(&str, &[CommentThread])],
    ) -> io::Result<()> {
        let archive = self.archive.as_ref().ok_or_else(plain_resources)?;
        let parts = archive.info.with_documents(documents);
        documents::validate_list(&parts)?;
        let existing: HashSet<_> = archive
            .info
            .documents
            .iter()
            .map(FolioDocument::file)
            .collect();
        let listed: HashSet<_> = documents.iter().map(FolioDocument::file).collect();
        // Presentations are texts too. They are written here, but not listed here.
        let slides = || {
            let parts = archive.info.parts.iter();
            parts.filter(|part| part.kind() == PartKind::Slides)
        };
        let supplied: HashSet<_> = texts.iter().map(|&(file, _)| file).collect();
        for file in existing.difference(&listed) {
            updated.remove(*file);
        }
        for file in listed.difference(&supplied) {
            archive::file(updated, file)?;
        }
        for &(file, bytes) in texts {
            std::str::from_utf8(bytes).map_err(PackageError::InvalidText)?;
            let is_slides = slides().any(|part| part.file() == file);
            if !listed.contains(file) && !is_slides {
                return Err(storage::invalid_path(file));
            }
            if !existing.contains(file) && !is_slides && updated.contains_key(file) {
                return Err(PackageError::AlreadyExists(file.into()).into());
            }
            archive::insert_file(updated, file, bytes)?;
        }
        let mut ids: HashSet<_> = documents.iter().map(FolioDocument::id).collect();
        ids.extend(slides().map(FolioDocument::id));
        for entry in &archive.info.documents {
            if !ids.contains(entry.id()) {
                updated.remove(&comments::path(entry.id()));
            }
        }
        for &(id, threads) in comments {
            if !ids.contains(id) {
                return Err(storage::invalid_path(id));
            }
            comments::write(updated, id, threads)?;
        }
        if let Some(fields) = fields.filter(|&fields| fields != &archive.fields) {
            Container::put_fields(updated, fields)?;
        }
        // The fields may have changed what it says of their files.
        let info = Info::read(archive::file(updated, INFO)?)?;
        if let Some(bytes) = info.update(&parts) {
            archive::insert_file(updated, INFO, &bytes)?;
        }
        Ok(())
    }

    /// Save a copy, optionally replacing one document and the shared fields.
    pub fn save_copy(
        &self,
        path: &Path,
        content: Option<(&str, &[u8], &Fields)>,
    ) -> io::Result<()> {
        let (texts, fields) = match content {
            Some((file, bytes, fields)) => (Some((file, bytes)), Some(fields)),
            None => (None, None),
        };
        self.save_copy_with_documents(path, self.documents(), texts.as_slice(), fields)
    }

    pub fn save_copy_with_documents(
        &self,
        path: &Path,
        documents: &[FolioDocument],
        texts: &[(&str, &[u8])],
        fields: Option<&Fields>,
    ) -> io::Result<()> {
        self.save_copy_with_comments(path, documents, texts, fields, &[])
    }

    pub fn save_copy_with_comments(
        &self,
        path: &Path,
        documents: &[FolioDocument],
        texts: &[(&str, &[u8])],
        fields: Option<&Fields>,
        comments: &[(&str, &[CommentThread])],
    ) -> io::Result<()> {
        self.publish_copy(
            path,
            documents,
            texts,
            fields,
            comments,
            &[],
            Publisher::default(),
        )?
        .finish()
    }

    pub fn publish_copy(
        &self,
        path: &Path,
        documents: &[FolioDocument],
        texts: &[(&str, &[u8])],
        fields: Option<&Fields>,
        comments: &[(&str, &[CommentThread])],
        authors: &[(&str, &ChangeAuthors)],
        publisher: Publisher<'_>,
    ) -> io::Result<Publication> {
        storage::require_extension(path, "folio")?;
        let mut entries = self.entries()?.clone();
        self.update_documents(&mut entries, documents, texts, fields, comments)?;
        self.update_authors(&mut entries, authors)?;
        if let (Source::Folio(source), Some(archive)) = (&self.source, &self.archive)
            && archive.entries == entries
        {
            return archive::copy(publisher, source, path, self.archive_stamp(source)?);
        }
        archive::write(publisher, path, &entries, false, None)
    }

    /// Write a copy for someone else. It holds only the listed documents, the
    /// pictures and files they use, the fields and the sendable comments, so
    /// nothing else in the folio can leave with it. `tracked` also keeps the
    /// earlier version. There are no sheets in it, so what came from one is now
    /// a plain value or table.
    ///
    /// `texts` supplies live text by document file, and `comments` live threads
    /// and `authors` live names of changes by document identifier.
    pub fn write_sendable_copy(
        &self,
        path: &Path,
        texts: &BTreeMap<String, String>,
        fields: &Fields,
        comments: &BTreeMap<String, Vec<CommentThread>>,
        authors: &BTreeMap<String, ChangeAuthors>,
        tracked: bool,
    ) -> io::Result<()> {
        storage::require_extension(path, "folio")?;
        if FileStamp::read(path)?.is_some_and(|stamp| stamp.same_file(self.stamp)) {
            return Err(PackageError::ReplacesOriginal.into());
        }
        let source = self.entries()?;
        let mut entries = Entries::new();
        let info = &self.archive.as_ref().ok_or_else(plain_resources)?.info;
        documents::validate_list(self.documents())?;
        match info.update(self.documents()) {
            Some(bytes) => archive::insert_file(&mut entries, INFO, &bytes)?,
            None => archive::insert_file(&mut entries, INFO, self.read_entry(INFO)?)?,
        }
        let mut fields = fields.clone();
        fields.remove_sources();
        Container::put_fields(&mut entries, &fields)?;
        let mut assets = BTreeSet::new();
        for document in self.documents() {
            let file = document.file();
            let text = without_sources(match texts.get(file) {
                Some(text) => text.clone(),
                None => self.document_text(file)?,
            });
            archive::insert_file(&mut entries, file, text.as_bytes())?;
            assets.extend(asset_references(&folio_format::parse(&text)));
            let stored;
            let threads = match comments.get(document.id()) {
                Some(threads) => threads,
                None => {
                    stored = self.comments(document.id())?;
                    &stored
                }
            };
            let threads: Vec<_> = threads
                .iter()
                .filter(|thread| thread.is_sendable(&text))
                .cloned()
                .collect();
            comments::write(&mut entries, document.id(), &threads)?;
        }
        if tracked {
            for (name, entry) in source {
                if let Entry::File(bytes) = entry
                    && name.starts_with(tracking::PREFIX)
                {
                    let plain = tracking::without_sources(name, bytes)?;
                    archive::insert_file(&mut entries, name, &plain)?;
                }
            }
            // The names are about the texts with their sources.
            let mut whole = source.clone();
            for document in self.documents() {
                if let Some(text) = texts.get(document.file()) {
                    archive::insert_file(&mut whole, document.file(), text.as_bytes())?;
                }
            }
            let authors: Vec<_> = authors.iter().map(|(id, one)| (id.as_str(), one)).collect();
            authors::update(source, &mut whole, &authors, None)?;
            entries.remove(authors::AUTHORS);
            if let Some(names) = whole.get(authors::AUTHORS) {
                entries.insert(authors::AUTHORS.into(), names.clone());
            }
            authors::update(&whole, &mut entries, &[], None)?;
            assets.extend(self.tracked_shared_assets()?);
        }
        for path in assets {
            // A missing picture is already a problem in the original.
            if let Some(Entry::File(bytes)) = source.get(&path) {
                archive::insert_file(&mut entries, &path, bytes)?;
            }
        }
        archive::write(Publisher::default(), path, &entries, true, None)?.finish()
    }

    pub fn add_asset(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
        self.update_asset(path, Some(bytes))
    }

    /// Store the asset or reuse an identical file at this path. Returns false
    /// when the name is occupied and a different name must be used.
    pub fn store_asset(&mut self, path: &str, bytes: &[u8]) -> io::Result<bool> {
        asset_path(path)?;
        archive::check_entry_size(path, bytes.len() as u64)?;
        let entries = self.entries()?;
        if let Some(entry) = entries.get(path) {
            return Ok(matches!(entry, Entry::File(existing) if existing.as_ref() == bytes));
        }
        let key = archive::case_key(path);
        if entries.keys().any(|name| archive::case_key(name) == key) {
            return Ok(false);
        }
        self.add_asset(path, bytes).map(|()| true)
    }

    /// Transfer referenced assets in one archive replacement. Existing equal
    /// assets keep their names. Reserve incoming names before finding suffixes.
    pub fn copy_assets_from(
        &mut self,
        source: &Self,
        paths: &HashSet<String>,
    ) -> io::Result<HashMap<String, String>> {
        let mut updated = self.entries()?.clone();
        let paths: BTreeSet<_> = paths
            .iter()
            .filter(|path| asset_path(path).is_ok())
            .collect();
        let reserved: HashSet<_> = paths.iter().map(|path| archive::case_key(path)).collect();
        let mut names: HashMap<_, _> = updated
            .keys()
            .map(|path| (archive::case_key(path), path.clone()))
            .collect();
        let mut rewrites = HashMap::new();
        for path in paths {
            let bytes = source.read_entry(path)?;
            let key = archive::case_key(path);
            let name = if let Some(existing) = names.get(&key) {
                if matches!(updated.get(existing), Some(Entry::File(file)) if file.as_ref() == bytes)
                {
                    if existing != path {
                        rewrites.insert(path.clone(), existing.clone());
                    }
                    continue;
                }
                let folder = path.rsplit_once('/').unwrap().0;
                if folder.len() + 3 > 1024 {
                    return Err(storage::invalid_path(path));
                }
                (2..)
                    .map(|number| suffixed_asset(path, number))
                    .find(|name| {
                        let key = archive::case_key(name);
                        !reserved.contains(&key) && !names.contains_key(&key)
                    })
                    .unwrap()
            } else {
                path.clone()
            };
            asset_path(&name)?;
            archive::check_entry_size(&name, bytes.len() as u64)?;
            names.insert(archive::case_key(&name), name.clone());
            if &name != path {
                rewrites.insert(path.clone(), name.clone());
            }
            updated.insert(name, Entry::File(bytes.into()));
        }
        self.commit(updated)?;
        Ok(rewrites)
    }

    fn entries(&self) -> io::Result<&Entries> {
        self.archive
            .as_ref()
            .map(|archive| &archive.entries)
            .ok_or_else(plain_resources)
    }

    fn read_entry(&self, path: &str) -> io::Result<&[u8]> {
        archive::file(self.entries()?, path)
    }

    fn archive_stamp(&self, path: &Path) -> io::Result<FileStamp> {
        if FileStamp::read(path)? == Some(self.stamp) {
            return Ok(self.stamp);
        }
        // Changing permissions also changes ctime. A changed stamp is safe
        // only if the same archive still has precisely the opened contents.
        let current = Self::open(path)?;
        if !current.stamp.same_file(self.stamp) || current.entries()? != self.entries()? {
            return Err(PackageError::StaleArchive.into());
        }
        Ok(current.stamp)
    }

    fn update_authors(
        &self,
        updated: &mut Entries,
        live: &[(&str, &ChangeAuthors)],
    ) -> io::Result<()> {
        let author = self.author.as_deref().and_then(Author::now);
        authors::update(self.entries()?, updated, live, author.as_ref())
    }

    fn commit(&mut self, updated: Entries) -> io::Result<()> {
        self.publish(updated, &[], Publisher::default())?
            .map_or(Ok(()), Publication::finish)
    }

    fn publish(
        &mut self,
        mut updated: Entries,
        authors: &[(&str, &ChangeAuthors)],
        publisher: Publisher<'_>,
    ) -> io::Result<Option<Publication>> {
        let Source::Folio(path) = &self.source else {
            return Err(plain_resources());
        };
        let _guard = WRITES.lock().unwrap();
        line_endings::unify(&mut updated);
        self.update_authors(&mut updated, authors)?;
        if self.entries()? == &updated {
            self.archive_stamp(path)?;
            return Ok(None);
        }
        let (info, fields) = metadata(&updated)?;
        let expected = self.archive_stamp(path)?;
        let publication = archive::write(publisher, path, &updated, true, Some(expected))?;
        self.stamp = publication.stamp;
        let archive = self.archive.as_mut().unwrap();
        archive.entries = updated;
        archive.unified.clear();
        archive.info = info;
        archive.fields = fields;
        Ok(Some(publication))
    }
}

/// For who has a folio in memory.
impl Resources for FolioArchive {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        asset_path(path)?;
        archive::file(&self.entries, path).map(<[u8]>::to_vec)
    }

    fn fields(&self) -> Option<&Fields> {
        Some(&self.fields)
    }

    fn pages(&self, file: Option<&str>) -> OwnPages {
        documents::pages(self.documents(), file)
    }

    fn cover(&self, file: Option<&str>) -> Option<Cover> {
        documents::cover(self.documents(), file)
    }

    fn is_listed(&self, file: Option<&str>) -> bool {
        documents::entry(self.parts(), file).is_none_or(FolioDocument::is_listed)
    }

    fn is_printed(&self, file: Option<&str>) -> bool {
        documents::entry(self.parts(), file).is_none_or(FolioDocument::is_printed)
    }
}

impl Resources for Folio {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        self.asset_bytes(path).map(<[u8]>::to_vec)
    }

    fn fields(&self) -> Option<&Fields> {
        self.fields()
    }

    fn pages(&self, file: Option<&str>) -> folio_format::OwnPages {
        documents::pages(self.documents(), file)
    }

    fn cover(&self, file: Option<&str>) -> Option<Cover> {
        documents::cover(self.documents(), file)
    }

    fn is_listed(&self, file: Option<&str>) -> bool {
        documents::entry(self.parts(), file).is_none_or(FolioDocument::is_listed)
    }

    fn is_printed(&self, file: Option<&str>) -> bool {
        documents::entry(self.parts(), file).is_none_or(FolioDocument::is_printed)
    }
}

fn metadata(entries: &Entries) -> io::Result<(Info, Fields)> {
    Ok((
        Info::read(archive::file(entries, INFO)?)?,
        Container::fields(entries)?,
    ))
}

/// A text whose tables do not say from which sheet they came.
fn without_sources(mut text: String) -> String {
    let document = folio_format::parse(&text);
    let edits: Vec<_> = folio_format::table::tables(&document)
        .filter_map(|table| set_table_source(&text, table, None))
        .collect();
    for (range, group) in edits.into_iter().rev() {
        text.replace_range(range, &group);
    }
    text
}

/// The settings and the fields in a folder of the package.
fn read_fields(entries: &Entries, folder: &str) -> io::Result<Fields> {
    let files = entries.iter().filter_map(|(name, entry)| match entry {
        Entry::File(bytes) => Some((name.strip_prefix(folder)?, bytes.as_ref())),
        Entry::Directory => None,
    });
    Fields::from_entries(files).map_err(|(entry, error)| {
        PackageError::InvalidFields(format!("{folder}{entry}"), error).into()
    })
}

fn write_fields(entries: &mut Entries, folder: &str, fields: &Fields) -> io::Result<()> {
    entries.retain(|name, _| !name.strip_prefix(folder).is_some_and(Fields::is_entry));
    for (name, bytes) in fields.entries() {
        archive::insert_file(entries, &format!("{folder}{name}"), &bytes)?;
    }
    Ok(())
}

fn suffixed_asset(path: &str, number: u64) -> String {
    let (folder, filename) = path.rsplit_once('/').unwrap();
    let (stem, extension) = filename
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map_or((filename, ""), |(stem, _)| (stem, &filename[stem.len()..]));
    let limit = 255usize.min(1024 - folder.len() - 1);
    let suffix = format!("-{number}");
    let extension = &extension[..extension.floor_char_boundary(limit.saturating_sub(suffix.len()))];
    let limit = limit.saturating_sub(suffix.len() + extension.len());
    let stem = &stem[..stem.floor_char_boundary(limit)];
    let extension = extension.trim_end_matches(['.', ' ']);
    format!("{folder}/{stem}{suffix}{extension}")
}

fn asset_path(path: &str) -> io::Result<()> {
    storage::validate_path(path)?;
    if !path.starts_with("assets/") {
        return Err(storage::invalid_path(path));
    }
    Ok(())
}

fn text(bytes: &[u8]) -> io::Result<String> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|error| PackageError::InvalidText(error).into())
}

fn plain_resources() -> io::Error {
    PackageError::PlainResources.into()
}

/// Compile an unpacked template source tree into a bundled folio.
pub fn build_template(source: &Path, destination: &Path) -> io::Result<()> {
    storage::require_extension(destination, "folio")?;
    let entries = archive::collect_template(source)?;
    let (info, _) = metadata(&entries)?;
    documents::validate_list(&info.parts)?;
    for document in &info.documents {
        text(archive::file(&entries, document.file())?)?;
    }
    archive::write(Publisher::default(), destination, &entries, true, None)?.finish()
}

/// Write bytes atomically, retaining permissions when replacing a file.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    storage::atomic_publish(Publisher::default(), path, true, None, |file| {
        file.write_all(bytes)
    })?
    .finish()
}

/// Check the observed generation before publishing, or create without replacing.
pub fn write_file_checked(
    path: &Path,
    bytes: &[u8],
    expected: Option<FileStamp>,
) -> io::Result<FileStamp> {
    let publication = publish_file_checked(path, bytes, expected, Publisher::default())?;
    let stamp = publication.stamp;
    publication.finish()?;
    Ok(stamp)
}

pub fn publish_file_checked(
    path: &Path,
    bytes: &[u8],
    expected: Option<FileStamp>,
    publisher: Publisher<'_>,
) -> io::Result<Publication> {
    let _guard = WRITES.lock().unwrap();
    storage::atomic_publish(publisher, path, expected.is_some(), expected, |file| {
        file.write_all(bytes)
    })
}
