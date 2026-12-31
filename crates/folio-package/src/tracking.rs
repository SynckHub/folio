use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    io,
};

use chrono::{SecondsFormat, Utc};
use folio_format::{Document, Fields, Kind, Resources, parse};
use serde::{Deserialize, Serialize};

use crate::{
    Container, Entries, Folio, FolioDocument, INFO, Info, PackageError, archive, asset_path, check,
    read_fields, text, write_fields,
};

const VERSION: &str = "tracked/version.json";
pub(super) const TRACKED_INFO: &str = "tracked/info.json";
pub(super) const PREFIX: &str = "tracked/";

#[derive(Deserialize, Serialize)]
struct Version {
    label: String,
    created: String,
    source: VersionSource,
    shared_assets: BTreeSet<String>,
}

/// Where a tracked version came from.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionSource {
    /// The document when tracking was turned on.
    Tracking,
    /// The document before the tracked changes of an imported Word file.
    Word,
}

pub struct TrackedVersion {
    version: Version,
    entries: Entries,
    info: Info,
    fields: Fields,
}

impl TrackedVersion {
    pub fn label(&self) -> &str {
        &self.version.label
    }

    pub fn source(&self) -> VersionSource {
        self.version.source
    }

    pub fn created(&self) -> &str {
        &self.version.created
    }

    pub fn documents(&self) -> &[FolioDocument] {
        &self.info.documents
    }

    pub fn document_text(&self, id: &str) -> io::Result<Option<String>> {
        self.documents()
            .iter()
            .find(|document| document.id() == id)
            .map(|document| {
                archive::file(&self.entries, &tracked_path(document.file())).and_then(text)
            })
            .transpose()
    }

    pub fn fields(&self) -> &Fields {
        &self.fields
    }
}

impl Resources for TrackedVersion {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        asset_path(path)?;
        if self.version.shared_assets.contains(path) {
            archive::file(&self.entries, path).map(<[u8]>::to_vec)
        } else {
            archive::file(&self.entries, &tracked_path(path)).map(<[u8]>::to_vec)
        }
    }

    fn fields(&self) -> Option<&Fields> {
        Some(&self.fields)
    }

    fn pages(&self, file: Option<&str>) -> folio_format::OwnPages {
        crate::documents::pages(self.documents(), file)
    }

    fn cover(&self, file: Option<&str>) -> Option<folio_format::Cover> {
        crate::documents::cover(self.documents(), file)
    }

    fn is_listed(&self, file: Option<&str>) -> bool {
        crate::documents::entry(self.documents(), file).is_none_or(FolioDocument::is_listed)
    }

    fn is_printed(&self, file: Option<&str>) -> bool {
        crate::documents::entry(self.documents(), file).is_none_or(FolioDocument::is_printed)
    }
}

impl Folio {
    /// Snapshot the document list and any supplied live values.
    pub fn create_tracked(
        &mut self,
        source: VersionSource,
        label: &str,
        documents: &[FolioDocument],
        texts: &BTreeMap<String, Vec<u8>>,
        fields: &Fields,
    ) -> io::Result<TrackedVersion> {
        let mut updated = self.entries()?.clone();
        track(&mut updated, source, label, documents, texts, fields)?;
        self.commit(updated)?;
        self.require_tracked()
    }

    pub fn tracked(&self) -> io::Result<Option<TrackedVersion>> {
        let Some(archive) = &self.archive else {
            return Ok(None);
        };
        let Some(version) = read_version(&archive.entries)? else {
            return Ok(None);
        };
        let info = Info::read(archive::file(&archive.entries, TRACKED_INFO)?)?;
        let fields = read_fields(&archive.entries, PREFIX)?;
        Ok(Some(TrackedVersion {
            version,
            entries: archive.entries.clone(),
            info,
            fields,
        }))
    }

    pub fn write_tracked_text(&mut self, document: &FolioDocument, bytes: &[u8]) -> io::Result<()> {
        std::str::from_utf8(bytes).map_err(PackageError::InvalidText)?;
        let tracked = self.require_tracked()?;
        let mut updated = self.entries()?.clone();
        if let Some(entry) = tracked
            .documents()
            .iter()
            .find(|entry| entry.id() == document.id())
        {
            archive::insert_file(&mut updated, &tracked_path(entry.file()), bytes)?;
        } else {
            let mut entry = document.clone();
            let file_key = archive::case_key(entry.file());
            if tracked
                .documents()
                .iter()
                .any(|other| archive::case_key(other.file()) == file_key)
            {
                entry.set_file(format!("document-{}.fdoc", entry.id()));
            }
            let mut documents = tracked.documents().to_vec();
            documents.push(entry.clone());
            crate::documents::validate_list(&documents)?;
            let metadata = tracked.info.update(&documents).unwrap();
            archive::insert_file(&mut updated, &tracked_path(entry.file()), bytes)?;
            archive::insert_file(&mut updated, TRACKED_INFO, &metadata)?;
        }
        self.commit(updated)
    }

    pub fn write_tracked_fields(&mut self, fields: &Fields) -> io::Result<()> {
        let tracked = self.require_tracked()?;
        if tracked.fields() == fields {
            return Ok(());
        }
        let mut updated = self.entries()?.clone();
        write_fields(&mut updated, PREFIX, fields)?;
        self.commit(updated)
    }

    pub fn write_tracked_asset(&mut self, path: &str, bytes: Option<&[u8]>) -> io::Result<()> {
        asset_path(path)?;
        let mut updated = self.entries()?.clone();
        let mut version = read_version(&updated)?
            .ok_or_else(|| io::Error::from(PackageError::MissingTrackedVersion))?;
        let shared = bytes.is_some() && bytes == optional(archive::file(&updated, path))?;
        let changed_sharing = if shared {
            version.shared_assets.insert(path.to_owned())
        } else {
            version.shared_assets.remove(path)
        };
        match bytes {
            Some(bytes) if !shared => {
                archive::insert_file(&mut updated, &tracked_path(path), bytes)?
            }
            _ => {
                updated.remove(&tracked_path(path));
            }
        }
        if changed_sharing {
            write_version(&mut updated, &version)?;
        }
        self.commit(updated)
    }

    pub fn remove_asset(&mut self, path: &str) -> io::Result<()> {
        self.update_asset(path, None)
    }

    pub(super) fn update_asset(&mut self, path: &str, bytes: Option<&[u8]>) -> io::Result<()> {
        asset_path(path)?;
        let entries = self.entries()?;
        let old = optional(archive::file(entries, path))?;
        if old == bytes {
            return Ok(());
        }
        let mut updated = entries.clone();
        let tracked = tracked_path(path);
        if let Some(mut version) = read_version(entries)? {
            if version.shared_assets.remove(path) {
                archive::insert_file(
                    &mut updated,
                    &tracked,
                    old.ok_or_else(|| PackageError::MissingSharedAsset(path.into()))?,
                )?;
                write_version(&mut updated, &version)?;
            } else if bytes.is_some() && bytes == optional(archive::file(entries, &tracked))? {
                updated.remove(&tracked);
                version.shared_assets.insert(path.to_owned());
                write_version(&mut updated, &version)?;
            }
        }
        match bytes {
            Some(bytes) => archive::insert_file(&mut updated, path, bytes)?,
            None => {
                updated.remove(path);
            }
        }
        self.commit(updated)
    }

    /// Remove only the kept copy.
    pub fn delete_tracked(&mut self) -> io::Result<()> {
        let mut updated = self.entries()?.clone();
        updated.retain(|name, _| name != "tracked" && !name.starts_with(PREFIX));
        self.commit(updated)
    }

    pub(super) fn tracked_shared_assets(&self) -> io::Result<BTreeSet<String>> {
        Ok(read_version(self.entries()?)?
            .map(|version| version.shared_assets)
            .unwrap_or_default())
    }

    fn require_tracked(&self) -> io::Result<TrackedVersion> {
        self.tracked()?
            .ok_or_else(|| io::Error::from(PackageError::MissingTrackedVersion))
    }
}

/// An entry of the kept version for someone who does not get the sheets.
pub(super) fn without_sources<'a>(name: &str, bytes: &'a [u8]) -> io::Result<Cow<'a, [u8]>> {
    let entry = name.strip_prefix(PREFIX).unwrap_or(name);
    if Fields::is_entry(entry) {
        let mut fields = Fields::from_entries([(entry, bytes)])
            .map_err(|(_, error)| PackageError::InvalidFields(name.to_owned(), error))?;
        fields.remove_sources();
        let mut files = fields.entries();
        let (_, bytes) = files.find(|(name, _)| name == entry).expect("it was read");
        return Ok(bytes.into_owned().into());
    }
    if name.ends_with(".fdoc") {
        return Ok(crate::without_sources(text(bytes)?).into_bytes().into());
    }
    Ok(bytes.into())
}

fn read_version(entries: &Entries) -> io::Result<Option<Version>> {
    let Some(bytes) = optional(archive::file(entries, VERSION))? else {
        return Ok(None);
    };
    let version: Version =
        serde_json::from_slice(bytes).map_err(PackageError::InvalidVersionJson)?;
    if chrono::DateTime::parse_from_rfc3339(&version.created).is_err() {
        return Err(PackageError::InvalidTrackedVersion.into());
    }
    for path in &version.shared_assets {
        asset_path(path)?;
    }
    Ok(Some(version))
}

/// Keeps the documents and the fields as they are now, to track what changes.
fn track(
    entries: &mut Entries,
    source: VersionSource,
    label: &str,
    documents: &[FolioDocument],
    texts: &BTreeMap<String, Vec<u8>>,
    fields: &Fields,
) -> io::Result<()> {
    crate::documents::validate_list(documents)?;
    if entries.contains_key(VERSION) {
        return Err(PackageError::AlreadyExists(VERSION.into()).into());
    }
    let mut version = Version {
        label: label.to_owned(),
        created: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        source,
        shared_assets: BTreeSet::new(),
    };
    for document in documents {
        let file = document.file();
        crate::documents::validate_file(file)?;
        let bytes = match texts.get(file) {
            Some(bytes) => bytes.clone(),
            None => archive::file(entries, file)?.to_vec(),
        };
        for path in asset_references(&parse(
            std::str::from_utf8(&bytes).map_err(PackageError::InvalidText)?,
        )) {
            if optional(archive::file(entries, &path))?.is_some() {
                version.shared_assets.insert(path);
            }
        }
        archive::insert_file(entries, &tracked_path(file), &bytes)?;
    }
    let info = archive::file(entries, INFO)?;
    let info = match Info::read(info)?.update(documents) {
        Some(bytes) => bytes,
        None => info.to_vec(),
    };
    archive::insert_file(entries, TRACKED_INFO, &info)?;
    write_fields(entries, PREFIX, fields)?;
    write_version(entries, &version)
}

impl Container {
    /// Tracks what changes in the documents of a folio from now on, if nothing does.
    pub fn begin_tracking(entries: &mut Entries, label: &str) -> io::Result<()> {
        if entries.contains_key(VERSION) {
            return Ok(());
        }
        let documents = Info::read(archive::file(entries, INFO)?)?.documents;
        let fields = Container::fields(entries)?;
        let source = VersionSource::Tracking;
        track(
            entries,
            source,
            label,
            &documents,
            &BTreeMap::new(),
            &fields,
        )
    }
}

fn write_version(entries: &mut Entries, version: &Version) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(version).map_err(PackageError::InvalidVersionJson)?;
    bytes.push(b'\n');
    archive::insert_file(entries, VERSION, &bytes)
}

pub(super) fn tracked_path(path: &str) -> String {
    format!("{PREFIX}{path}")
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Paths referenced by figures or links that resolve inside the folio.
pub fn asset_references(document: &Document) -> impl Iterator<Item = String> + '_ {
    check::nodes(document)
        .filter(|node| matches!(node.kind(), Kind::Figure | Kind::Picture | Kind::Link))
        .filter_map(|node| node.children().find(|child| child.kind() == Kind::Target))
        .map(|target| check::unescape_target(target.text()))
        .filter(|path| asset_path(path).is_ok())
}
