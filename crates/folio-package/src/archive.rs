use std::collections::{BTreeMap, HashSet, btree_map};
use std::fs;
use std::io::{self, Cursor, Read, Seek, Write};
use std::path::Path;
use std::sync::Arc;

use publish::Publisher;
use zip::read::{ArchiveOffset, Config, OwnedZipFileEntry};
use zip::unstable::read::ZipIterable;
use zip::{CompressionMethod, DateTime, ZipReadOptions, ZipWriter, write::SimpleFileOptions};

use folio_format::SETTINGS;

use crate::{
    FileStamp, FolioDocument, INFO, Info, PackageError, Publication, line_endings, storage,
};

pub(super) const MAX_ENTRIES: usize = 8192;
pub(super) const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
pub(super) const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
pub(super) const MAX_INFO_BYTES: u64 = 1024 * 1024;

pub type Entries = BTreeMap<String, Entry>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Directory,
    File(Arc<[u8]>),
}

/// The entries, and the texts among them whose line endings are not in the file as they are here.
pub(super) fn read(reader: impl Read + Seek, size: u64) -> io::Result<(Entries, Vec<String>)> {
    if size > MAX_ARCHIVE_BYTES {
        return Err(PackageError::ArchiveTooLarge.into());
    }
    let config = Config {
        archive_offset: ArchiveOffset::Known(0),
    };
    let mut zip = ZipIterable::try_new(reader, config)?.enforce_header_consistency(true);
    check_count(zip.len())?;

    let mut index = Vec::with_capacity(zip.len());
    let mut names = HashSet::with_capacity(zip.len());
    let mut remaining = MAX_TOTAL_BYTES;
    let mut central_start = None;
    let mut ranges = BTreeMap::new();
    let files = zip.files()?;
    while let Some(entry) = files.next() {
        let entry = OwnedZipFileEntry::from(entry?);
        let central_start = *central_start.get_or_insert(entry.central_header_start());
        if entry.central_header_start().saturating_sub(central_start) > MAX_DIRECTORY_BYTES {
            return Err(PackageError::ArchiveDirectoryTooLarge.into());
        }
        let name = std::str::from_utf8(entry.name_raw()).map_err(PackageError::InvalidEntryName)?;
        let is_dir = entry.is_dir();
        let name = if is_dir {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        storage::validate_path(name)?;
        if entry.is_symlink() {
            return Err(PackageError::ArchiveLink(name.into()).into());
        }
        if !names.insert(name.to_lowercase().to_uppercase()) {
            return Err(PackageError::DuplicateEntry(name.into()).into());
        }
        if entry.encrypted() {
            return Err(PackageError::EncryptedEntry(name.into()).into());
        }
        if !matches!(
            entry.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(PackageError::UnsupportedCompression(name.into()).into());
        }
        let limit = entry_limit(name).min(remaining);
        let size = entry.size();
        if size > limit {
            return Err(size_error(name));
        }
        let start = entry.header_start();
        let file = entry
            .as_ref()
            .with_reader(files.reader_mut(), ZipReadOptions::new())?;
        let end = file
            .data_start()
            .and_then(|start| start.checked_add(file.compressed_size()))
            .filter(|&end| end <= central_start)
            .ok_or_else(|| PackageError::TruncatedEntry(name.into()))?;
        if ranges
            .range(..start)
            .next_back()
            .is_some_and(|(_, &end)| end > start)
            || ranges
                .range(start..)
                .next()
                .is_some_and(|(&start, _)| start < end)
        {
            return Err(PackageError::OverlappingEntries.into());
        }
        ranges.insert(start, end);
        drop(file);
        remaining -= size;
        index.push((name.to_owned(), entry));
    }

    let mut entries = Entries::new();
    let mut remaining = MAX_TOTAL_BYTES;
    for (name, entry) in index {
        let limit = entry_limit(&name).min(remaining);
        let file = entry
            .as_ref()
            .with_reader(files.reader_mut(), ZipReadOptions::new())?;
        let bytes = read_bounded(file, limit, &name)?;
        if bytes.len() as u64 != entry.size() {
            return Err(PackageError::IncorrectEntrySize(name).into());
        }
        remaining -= bytes.len() as u64;
        let contents = if entry.is_dir() {
            if !bytes.is_empty() {
                return Err(PackageError::DirectoryContainsData(name).into());
            }
            Entry::Directory
        } else {
            Entry::File(bytes.into())
        };
        entries.insert(name, contents);
    }

    // ZIPs can omit directory entries. Check the full tree for file/directory collisions.
    let parents: Vec<_> = entries
        .keys()
        .filter_map(|path| path.rsplit_once('/').map(|(parent, _)| parent.to_owned()))
        .collect();
    for parent in parents {
        ensure_parents(&mut entries, &parent)?;
    }
    check_names(&entries)?;
    let unified = line_endings::unify(&mut entries);
    Ok((entries, unified))
}

// The unpacked tree is a build input for the bundled templates.
pub(super) fn collect_template(root: &Path) -> io::Result<Entries> {
    let mut entries = Entries::new();
    let mut remaining = MAX_TOTAL_BYTES;
    let mut directories = vec![(String::new(), root.to_owned())];
    while let Some((prefix, directory)) = directories.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(invalid_archive_name)?;
            let path = format!("{prefix}{name}");
            storage::validate_path(&path)?;
            check_count(entries.len() + 1)?;
            let metadata = storage::metadata(&entry.path())?;
            if metadata.is_dir() {
                directories.push((format!("{path}/"), entry.path()));
                entries.insert(path, Entry::Directory);
            } else if metadata.is_file() {
                let bytes = read_bounded(
                    fs::File::open(entry.path())?,
                    entry_limit(&path).min(remaining),
                    &path,
                )?;
                remaining -= bytes.len() as u64;
                entries.insert(path, Entry::File(bytes.into()));
            } else {
                return Err(PackageError::UnsupportedTemplateEntry(path).into());
            }
        }
    }
    Ok(entries)
}

fn invalid_archive_name(name: std::ffi::OsString) -> io::Error {
    PackageError::NonUtf8TemplateName(name).into()
}

pub(super) fn copy(
    publisher: Publisher<'_>,
    from: &Path,
    to: &Path,
    stamp: FileStamp,
) -> io::Result<Publication> {
    storage::require_file(from)?;
    let mut source = fs::File::open(from)?;
    if FileStamp::from_file(&source)? != stamp {
        return Err(PackageError::StaleArchive.into());
    }
    let size = source.metadata()?.len();
    storage::atomic_publish(publisher, to, false, None, |destination| {
        if io::copy(&mut source, destination)? != size || FileStamp::from_file(&source)? != stamp {
            return Err(PackageError::StaleArchive.into());
        }
        Ok(())
    })
}

pub(super) fn write(
    publisher: Publisher<'_>,
    out: &Path,
    entries: &Entries,
    replace: bool,
    stamp: Option<FileStamp>,
) -> io::Result<Publication> {
    let (entries, info) = checked(entries)?;
    storage::atomic_publish(publisher, out, replace, stamp, |file| {
        encode(file, &entries, &first(&info))
    })
}

/// The file of these entries in memory.
pub(super) fn to_bytes(entries: &Entries) -> io::Result<Vec<u8>> {
    let (entries, info) = checked(entries)?;
    let mut bytes = Cursor::new(Vec::new());
    encode(&mut bytes, &entries, &first(&info))?;
    Ok(bytes.into_inner())
}

/// Whether a package can have these entries.
pub(super) fn check(entries: &Entries) -> io::Result<()> {
    checked(entries).map(drop)
}

/// What is written before everything else.
fn first(info: &Info) -> Vec<&str> {
    let parts = info.parts.iter().map(FolioDocument::file);
    [INFO].into_iter().chain(parts).chain([SETTINGS]).collect()
}

/// The entries as they are written, if a package can have them.
fn checked(entries: &Entries) -> io::Result<(Entries, Info)> {
    let mut entries = entries.clone();
    line_endings::unify(&mut entries);
    check_names(&entries)?;
    let mut remaining = MAX_TOTAL_BYTES;
    for (name, entry) in &entries {
        if let Entry::File(bytes) = entry {
            let size = bytes.len() as u64;
            if size > entry_limit(name).min(remaining) {
                return Err(size_error(name));
            }
            remaining -= size;
        }
    }
    let info = Info::read(file(&entries, INFO)?)?;
    Ok((entries, info))
}

/// The entries of `first` go in front. None is compressed, so a small change of
/// one changes little of the file.
fn encode(writer: impl Write + Seek, entries: &Entries, first: &[&str]) -> io::Result<()> {
    let first = first.iter().copied();
    let first_set: HashSet<_> = first.clone().collect();
    let rest = entries.keys().map(String::as_str);
    // Keep unlisted entries for the checker. Assets and tracked entries
    // are emitted in path order, with tracked entries last.
    let order = first
        .chain(rest.clone().filter(|name| {
            !first_set.contains(name)
                && !name.starts_with("assets/")
                && !name.starts_with("tracked/")
        }))
        .chain(rest.clone().filter(|name| name.starts_with("assets/")))
        .chain(rest.filter(|name| name.starts_with("tracked/")));

    let mut zip = ZipWriter::new(writer);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(DateTime::default());
    let mut written = HashSet::new();
    for name in order {
        if let Some(Entry::File(bytes)) = entries.get(name)
            && written.insert(name)
        {
            let options = options.large_file(bytes.len() as u64 >= u32::MAX as u64);
            zip.start_file(name, options)?;
            zip.write_all(bytes)?;
        }
    }
    zip.finish()?;
    Ok(())
}

pub(super) fn file<'a>(entries: &'a Entries, path: &str) -> io::Result<&'a [u8]> {
    match entries.get(path) {
        Some(Entry::File(bytes)) => Ok(bytes),
        Some(Entry::Directory) => Err(PackageError::ExpectedFile(path.into()).into()),
        None => Err(PackageError::MissingFile(path.into()).into()),
    }
}

pub(super) fn insert_file(entries: &mut Entries, path: &str, bytes: &[u8]) -> io::Result<()> {
    if let Some((parent, _)) = path.rsplit_once('/') {
        ensure_parents(entries, parent)?;
    }
    if matches!(entries.get(path), Some(Entry::Directory)) {
        return Err(PackageError::ExpectedFile(path.into()).into());
    }
    entries.insert(path.to_owned(), Entry::File(bytes.into()));
    Ok(())
}

fn ensure_parents(entries: &mut Entries, directory: &str) -> io::Result<()> {
    let mut path = directory;
    loop {
        match entries.entry(path.to_owned()) {
            btree_map::Entry::Vacant(slot) => {
                slot.insert(Entry::Directory);
            }
            btree_map::Entry::Occupied(slot) if matches!(slot.get(), Entry::Directory) => {}
            btree_map::Entry::Occupied(_) => {
                return Err(PackageError::ExpectedDirectory(path.into()).into());
            }
        }
        check_count(entries.len())?;
        let Some((parent, _)) = path.rsplit_once('/') else {
            return Ok(());
        };
        path = parent;
    }
}

fn check_count(count: usize) -> io::Result<()> {
    if count > MAX_ENTRIES {
        return Err(PackageError::TooManyEntries.into());
    }
    Ok(())
}

fn check_names(entries: &Entries) -> io::Result<()> {
    check_count(entries.len())?;
    let mut names = HashSet::with_capacity(entries.len());
    for name in entries.keys() {
        storage::validate_path(name)?;
        if !names.insert(case_key(name)) {
            return Err(PackageError::DuplicateEntry(name.into()).into());
        }
    }
    Ok(())
}

pub(super) fn case_key(name: &str) -> String {
    name.to_lowercase().to_uppercase()
}

fn entry_limit(name: &str) -> u64 {
    if matches!(name, INFO | "tracked/info.json" | "tracked/version.json") {
        MAX_INFO_BYTES
    } else {
        MAX_ENTRY_BYTES
    }
}

pub(super) fn check_entry_size(name: &str, size: u64) -> io::Result<()> {
    if size > entry_limit(name) {
        return Err(size_error(name));
    }
    Ok(())
}

pub(super) fn read_bounded(reader: impl Read, limit: u64, name: &str) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(size_error(name));
    }
    Ok(bytes)
}

fn size_error(name: &str) -> io::Error {
    PackageError::EntryTooLarge(name.into()).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::SeekFrom;

    struct Interrupt<W> {
        writer: W,
        remaining: usize,
    }

    impl<W> Interrupt<W> {
        fn step(&mut self) -> io::Result<&mut W> {
            if self.remaining == 0 {
                Err(io::Error::other("simulated disk failure"))
            } else {
                self.remaining -= 1;
                Ok(&mut self.writer)
            }
        }
    }

    impl<W: Write> Write for Interrupt<W> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.step()?.write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.step()?.flush()
        }
    }

    impl<W: Seek> Seek for Interrupt<W> {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.step()?.seek(pos)
        }
    }

    #[test]
    fn every_interrupted_zip_write_leaves_the_previous_package_intact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Document.folio");
        let mut folio = crate::Folio::create(&path, "original").unwrap();
        folio.add_asset("assets/test", b"asset").unwrap();
        let original = fs::read(&path).unwrap();
        let mut entries = folio.entries().unwrap().clone();
        insert_file(&mut entries, crate::MAIN, "updated\né".as_bytes()).unwrap();

        let mut complete = Interrupt {
            writer: io::Cursor::new(Vec::new()),
            remaining: usize::MAX,
        };
        let first = [INFO, "text.fdoc", SETTINGS];
        encode(&mut complete, &entries, &first).unwrap();
        let steps = usize::MAX - complete.remaining;
        assert!(steps > entries.len());
        for remaining in 0..=steps {
            let result = storage::atomic_publish(
                Publisher::default(),
                &path,
                true,
                Some(folio.file_stamp()),
                |writer| encode(Interrupt { writer, remaining }, &entries, &first),
            );
            let expected = if remaining < steps {
                assert!(result.is_err(), "write step {remaining}");
                &original
            } else {
                result.unwrap();
                complete.writer.get_ref()
            };
            assert_eq!(
                &fs::read(&path).unwrap(),
                expected,
                "write step {remaining}"
            );
            let package = crate::Folio::open(&path).unwrap();
            assert_eq!(
                package.main_text().unwrap(),
                if remaining < steps {
                    "original"
                } else {
                    "updated\né"
                }
            );
            assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn archive_bounded_reader_checks_actual_bytes_without_a_zip_header() {
        assert_eq!(read_bounded(&b"abc"[..], 3, "entry").unwrap(), b"abc");
        let mut bytes = &b"abcdefgh"[..];
        assert!(read_bounded(&mut bytes, 3, "entry").is_err());
        assert_eq!(bytes, b"efgh");
    }
}
