use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use publish::Publisher;

use folio_format::{Fields, SETTINGS};

use crate::{
    Author, ChangeAuthors, CommentThread, Entries, FileStamp, FolioDocument, INFO, Info,
    PackageError, PartKind, Place, Publication, WRITES, archive, authors, comments, documents,
    line_endings, read_fields, storage, write_fields,
};

/// The file of a folio as its entries, for who knows parts that are not documents.
/// It is read and written by the same rules.
#[derive(Clone, Debug)]
pub struct Container {
    path: PathBuf,
    entries: Entries,
    stamp: FileStamp,
    author: Option<String>,
}

impl Container {
    pub fn open(path: &Path) -> io::Result<Self> {
        storage::require_file(path)?;
        let path = dunce::canonicalize(path)?;
        let file = fs::File::open(&path)?;
        let stamp = FileStamp::from_file(&file)?;
        let (entries, _) = archive::read(&file, file.metadata()?.len())?;
        if FileStamp::from_file(&file)? != stamp {
            return Err(PackageError::StaleArchive.into());
        }
        Ok(Self {
            path,
            entries,
            stamp,
            author: None,
        })
    }

    /// From now on, what differs in a text when the entries are saved is a change by this
    /// person, in a folio with an earlier version.
    pub fn set_author(&mut self, name: &str) {
        self.author = Some(name.to_owned());
    }

    pub fn read(bytes: &[u8]) -> io::Result<Entries> {
        Ok(archive::read(io::Cursor::new(bytes), bytes.len() as u64)?.0)
    }

    /// The file that has these entries.
    pub fn to_bytes(entries: &Entries) -> io::Result<Vec<u8>> {
        crate::metadata(entries)?;
        archive::to_bytes(entries)
    }

    /// Whether a folio can have these entries, and can be opened again.
    pub fn check(entries: &Entries) -> io::Result<()> {
        let (info, _) = crate::metadata(entries)?;
        // Sheets have comments of another kind, which who reads the sheets checks.
        for part in info
            .parts
            .iter()
            .filter(|part| part.kind() != PartKind::Sheet)
        {
            Self::comments(entries, part)?;
        }
        archive::check(entries)
    }

    /// Who made each change since the earlier version, by the identifier of the document.
    pub fn change_authors(entries: &Entries) -> BTreeMap<String, ChangeAuthors> {
        authors::all(entries)
    }

    /// Writes who made each change. They are about the texts in these entries.
    pub fn put_change_authors<'a>(
        entries: &mut Entries,
        names: impl IntoIterator<Item = (&'a str, &'a ChangeAuthors)>,
    ) -> io::Result<()> {
        authors::put(entries, names)
    }

    pub fn entries(&self) -> &Entries {
        &self.entries
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stamp(&self) -> FileStamp {
        self.stamp
    }

    /// Writes the entries. It replaces only the file of this `stamp`; without one
    /// there must be none.
    pub fn write(
        path: &Path,
        entries: &Entries,
        stamp: Option<FileStamp>,
        publisher: Publisher<'_>,
    ) -> io::Result<Publication> {
        storage::require_extension(path, "folio")?;
        crate::metadata(entries)?;
        let _guard = WRITES.lock().unwrap();
        archive::write(publisher, path, entries, stamp.is_some(), stamp)
    }

    /// Writes the entries where it was opened, unless they are the same.
    pub fn save(
        &mut self,
        mut entries: Entries,
        publisher: Publisher<'_>,
    ) -> io::Result<Option<Publication>> {
        line_endings::unify(&mut entries);
        let author = self.author.as_deref().and_then(Author::now);
        authors::update(&self.entries, &mut entries, &[], author.as_ref())?;
        if self.entries == entries && FileStamp::read(&self.path)? == Some(self.stamp) {
            return Ok(None);
        }
        let publication = Self::write(&self.path, &entries, Some(self.stamp), publisher)?;
        self.stamp = publication.stamp;
        self.entries = entries;
        Ok(Some(publication))
    }

    pub fn insert(entries: &mut Entries, path: &str, bytes: &[u8]) -> io::Result<()> {
        storage::validate_path(path)?;
        archive::insert_file(entries, path, bytes)
    }

    /// Adds a document after the others that these entries list.
    pub fn add_document(entries: &mut Entries, name: &str, bytes: &[u8]) -> io::Result<()> {
        Self::add(entries, PartKind::Document, name, bytes).map(drop)
    }

    /// Adds a presentation after the others, also to entries that are no folio yet, and
    /// gives its file.
    pub fn add_slides(entries: &mut Entries, name: &str, bytes: &[u8]) -> io::Result<String> {
        Self::add(entries, PartKind::Slides, name, bytes)
    }

    fn add(entries: &mut Entries, kind: PartKind, name: &str, bytes: &[u8]) -> io::Result<String> {
        let file = documents::free_file(entries, name, kind);
        let mut document = FolioDocument::new(file.clone())?;
        document.rename(name)?;
        let mut parts = match entries.contains_key(INFO) {
            true => Self::parts(entries)?,
            false => Vec::new(),
        };
        parts.retain(|part| part.kind() == kind);
        parts.push(document);
        Self::put_parts(entries, kind, &parts)?;
        archive::insert_file(entries, &file, bytes)?;
        Ok(file)
    }

    /// Takes a presentation out, with its comments.
    pub fn remove_slides(entries: &mut Entries, file: &str) -> io::Result<()> {
        let mut parts = Self::parts(entries)?;
        parts.retain(|part| part.kind() == PartKind::Slides);
        let index = parts.iter().position(|part| part.file() == file);
        let Some(index) = index else {
            return Err(PackageError::MissingFile(file.into()).into());
        };
        let part = parts.remove(index);
        Self::put_parts(entries, PartKind::Slides, &parts)?;
        entries.remove(file);
        entries.remove(&comments::path(part.id()));
        Ok(())
    }

    /// What the folio of these entries lists.
    pub fn parts(entries: &Entries) -> io::Result<Vec<FolioDocument>> {
        Ok(Info::read(archive::file(entries, INFO)?)?.parts)
    }

    /// Puts a part, or what has a place, beside another one, and in Support if that is. The
    /// parts come first in each of the two: a part goes after the last of them, and
    /// another thing before the first of its kind, where they are not of the same.
    pub fn move_beside(
        entries: &mut Entries,
        file: &str,
        beside: &str,
        after: bool,
    ) -> io::Result<()> {
        let missing = |file: &str| PackageError::MissingFile(file.into());
        let info = Info::read(archive::file(entries, INFO)?)?;
        if let Some(moved) = FolioDocument::moved(&info.parts, file, beside, after) {
            if let Some(bytes) = info.update(&moved) {
                archive::insert_file(entries, INFO, &bytes)?;
            }
            return Ok(());
        }
        let own = places(&info, entries);
        if let Some(moved) = Place::moved(&own, file, beside, after) {
            return Self::put_places(entries, &moved);
        }
        if let Some(part) = info.parts.iter().find(|part| part.file() == beside) {
            let is_support = part.is_support();
            let mut own = own;
            let at = own.iter().position(|place| place.file == file);
            let mut place = own.remove(at.ok_or_else(|| missing(file))?);
            place.support = is_support;
            own.insert(0, place);
            return Self::put_places(entries, &own);
        }
        let place = own.iter().find(|place| place.file == beside);
        let is_support = place.ok_or_else(|| missing(beside))?.support;
        let mut parts = info.parts.clone();
        let at = parts.iter().position(|part| part.file() == file);
        let mut part = parts.remove(at.ok_or_else(|| missing(file))?);
        part.set_support(is_support);
        parts.push(part);
        if let Some(bytes) = info.update(&parts) {
            archive::insert_file(entries, INFO, &bytes)?;
        }
        Ok(())
    }

    /// Where the files of fields, the pictures and the properties are in the list.
    pub fn places(entries: &Entries) -> io::Result<Vec<Place>> {
        Ok(places(&Info::read(archive::file(entries, INFO)?)?, entries))
    }

    pub fn put_places(entries: &mut Entries, now: &[Place]) -> io::Result<()> {
        let info = Info::read(archive::file(entries, INFO)?)?;
        if places(&info, entries) != now {
            archive::insert_file(entries, INFO, &info.with_places(now))?;
        }
        Ok(())
    }

    /// Puts a part, or what has a place, in Support or out of it. It goes after what is there,
    /// and a file of fields after the last of them.
    pub fn set_support(entries: &mut Entries, file: &str, is_support: bool) -> io::Result<()> {
        let info = Info::read(archive::file(entries, INFO)?)?;
        let mut parts = info.parts.clone();
        if let Some(at) = parts.iter().position(|part| part.file() == file) {
            if parts[at].is_support() != is_support {
                let mut part = parts.remove(at);
                part.set_support(is_support);
                parts.push(part);
            }
            if let Some(bytes) = info.update(&parts) {
                archive::insert_file(entries, INFO, &bytes)?;
            }
            return Ok(());
        }
        let mut places = places(&info, entries);
        let at = places.iter().position(|place| place.file == file);
        let at = at.ok_or_else(|| PackageError::MissingFile(file.into()))?;
        if places[at].support != is_support {
            let mut place = places.remove(at);
            place.support = is_support;
            let is_fields = |place: &Place| Fields::is_entry(&place.file) && place.file != SETTINGS;
            let is_there = |other: &Place| other.support == is_support && is_fields(other);
            let to = match is_fields(&place) {
                true => places.iter().rposition(is_there).map_or(0, |at| at + 1),
                false => places.len(),
            };
            places.insert(to, place);
        }
        Self::put_places(entries, &places)
    }

    /// The comments of a document or a presentation.
    pub fn comments(entries: &Entries, part: &FolioDocument) -> io::Result<Vec<CommentThread>> {
        comments::read(entries, &comments::path(part.id()))
    }

    /// Lists these as the parts of a kind, in the places of those there were.
    /// Entries that are no folio yet become one.
    pub fn put_parts(
        entries: &mut Entries,
        kind: PartKind,
        now: &[FolioDocument],
    ) -> io::Result<()> {
        let info = match entries.contains_key(INFO) {
            true => Info::read(archive::file(entries, INFO)?)?,
            false => Info::new(Vec::new()),
        };
        let parts = documents::replace(&info.parts, kind, now);
        documents::validate_list(&parts)?;
        if let Some(bytes) = info.update(&parts) {
            archive::insert_file(entries, INFO, &bytes)?;
        }
        if !entries.contains_key(SETTINGS) {
            archive::insert_file(entries, SETTINGS, b"{}\n")?;
        }
        Ok(())
    }

    /// The settings and the fields of these entries.
    pub fn fields(entries: &Entries) -> io::Result<Fields> {
        archive::file(entries, SETTINGS)?;
        read_fields(entries, "")
    }

    /// Makes the settings and the files of fields these, and takes away the files that are not
    /// among them. A file that comes where one goes has its place.
    pub fn put_fields(entries: &mut Entries, fields: &Fields) -> io::Result<()> {
        let info = entries.get(INFO).and_then(|_| {
            let info = Info::read(archive::file(entries, INFO).ok()?).ok()?;
            info.has_places().then_some(info)
        });
        let before = info.as_ref().map(|info| places(info, entries));
        write_fields(entries, "", fields)?;
        if let (Some(info), Some(before)) = (info, before) {
            let is_in = |places: &[Place], file: &str| places.iter().any(|one| one.file == file);
            let now = places(&info, entries);
            let mut come = now.iter().filter(|place| !is_in(&before, &place.file));
            let mut gone = before.iter().filter(|place| !is_in(&now, &place.file));
            let mut after = now.clone();
            if let (Some(come), None, Some(gone), None) =
                (come.next(), come.next(), gone.next(), gone.next())
            {
                after = before.clone();
                let place = after.iter_mut().find(|place| place.file == gone.file);
                come.file.clone_into(&mut place.expect("it was there").file);
            }
            if after != before {
                archive::insert_file(entries, INFO, &info.with_places(&after))?;
            }
        }
        Ok(())
    }
}

fn places(info: &Info, entries: &Entries) -> Vec<Place> {
    let files = entries.keys().map(String::as_str);
    info.places(files.filter(|file| *file != SETTINGS && Fields::is_entry(file)))
}
