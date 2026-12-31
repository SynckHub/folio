use std::{collections::HashSet, io, path::Path};

use folio_format::{Columns, Cover, Margins, NotePlace, OwnPages, Paper, SETTINGS};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{Entries, FORMAT_VERSION, INFO, PackageError, archive, storage};

fn yes() -> bool {
    true
}

fn is_yes(value: &bool) -> bool {
    *value
}

/// What a part of a folio is, which the extension of its file says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PartKind {
    Document,
    Sheet,
    /// A presentation.
    Slides,
    /// Another program knows it. It is kept as it is.
    Other,
}

/// A document or another part of a folio, as `info.json` lists it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FolioDocument {
    id: String,
    file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Prints on sideways pages.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    landscape: bool,
    /// The paper and the margins of its pages, where they are not those of the folio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paper: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    margins: Option<String>,
    #[serde(default, skip_serializing_if = "is_usual")]
    columns: Columns,
    /// Where its footnotes are printed.
    #[serde(default, skip_serializing_if = "is_usual")]
    notes: NotePlace,
    /// Prints before the numbered pages, with its text here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cover: Option<Cover>,
    /// Whether the table of contents lists it.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    contents: bool,
    /// Whether it is printed with the others.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    print: bool,
    /// Whether it is in Support, after everything else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    support: bool,
    /// What the list says of it that is not ours.
    #[serde(flatten)]
    others: Map<String, Value>,
}

fn is_usual<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl FolioDocument {
    pub fn new(file: String) -> io::Result<Self> {
        validate_file(&file)?;
        Self::part(new_id()?, file)
    }

    /// A part of any kind that already has an identity.
    pub fn part(id: String, file: String) -> io::Result<Self> {
        validate_part(&file)?;
        if !valid_id(&id) {
            return Err(PackageError::InvalidDocumentId.into());
        }
        Ok(Self {
            id,
            file,
            name: None,
            landscape: false,
            paper: None,
            margins: None,
            columns: Columns::default(),
            notes: NotePlace::default(),
            cover: None,
            contents: true,
            print: true,
            support: false,
            others: Map::new(),
        })
    }

    pub fn kind(&self) -> PartKind {
        kind(&self.file)
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn file(&self) -> &str {
        &self.file
    }

    pub(super) fn set_file(&mut self, file: String) {
        self.file = file;
    }

    /// The same part in another file.
    pub fn in_file(mut self, file: &str) -> io::Result<Self> {
        validate_part(file)?;
        file.clone_into(&mut self.file);
        Ok(self)
    }

    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or_else(|| {
            Path::new(&self.file)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&self.file)
        })
    }

    pub fn rename(&mut self, name: &str) -> io::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(PackageError::EmptyDocumentName.into());
        }
        self.set_name(name);
        Ok(())
    }

    pub(super) fn set_name(&mut self, name: &str) {
        if name != self.name() {
            self.name = Some(name.to_owned());
        }
    }

    /// What it says of its pages itself.
    pub fn pages(&self) -> OwnPages {
        OwnPages {
            paper: self
                .paper
                .as_deref()
                .and_then(|text| Paper::read(text, None)),
            margins: self
                .margins
                .as_deref()
                .and_then(|text| Margins::read(text, None)),
            landscape: self.landscape,
            columns: self.columns,
            notes: self.notes,
        }
    }

    pub fn set_pages(&mut self, pages: OwnPages) {
        let now = self.pages();
        if pages.paper != now.paper {
            self.paper = pages.paper.map(|paper| paper.to_string());
        }
        if pages.margins != now.margins {
            self.margins = pages.margins.map(|margins| margins.to_string());
        }
        self.landscape = pages.landscape;
        self.columns = pages.columns;
        self.notes = pages.notes;
    }

    /// What it says of its paper or its margins that means nothing.
    pub fn wrong_pages(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let pages = self.pages();
        let paper = self.paper.as_deref().filter(|_| pages.paper.is_none());
        let margins = self.margins.as_deref().filter(|_| pages.margins.is_none());
        let paper = paper.map(|text| ("paper", text));
        paper
            .into_iter()
            .chain(margins.map(|text| ("margins", text)))
    }

    pub fn cover(&self) -> Option<Cover> {
        self.cover
    }

    pub fn set_cover(&mut self, cover: Option<Cover>) {
        self.cover = cover;
    }

    /// Whether the table of contents lists it.
    pub fn is_listed(&self) -> bool {
        self.contents
    }

    pub fn set_listed(&mut self, is_listed: bool) {
        self.contents = is_listed;
    }

    /// Whether it is printed with the other parts.
    pub fn is_printed(&self) -> bool {
        self.print
    }

    pub fn set_printed(&mut self, is_printed: bool) {
        self.print = is_printed;
    }

    /// Whether it is in Support, after everything else.
    pub fn is_support(&self) -> bool {
        self.support
    }

    /// Puts it in Support, where it is not printed and not in the table of contents until
    /// somebody says so, or takes it out.
    pub fn set_support(&mut self, is_support: bool) {
        if self.support != is_support {
            self.support = is_support;
            self.print = !is_support;
            self.contents = !is_support;
        }
    }

    /// These parts with one of them beside another, in Support if that is, or nothing if
    /// either is not there.
    pub fn moved(parts: &[Self], file: &str, beside: &str, after: bool) -> Option<Vec<Self>> {
        let place = |file: &str| parts.iter().position(|part| part.file() == file);
        let (from, to) = (place(file)?, place(beside)?);
        let is_support = parts[to].support;
        let mut moved = moved(parts, from, to, after);
        let part = moved.iter_mut().find(|part| part.file() == file)?;
        part.set_support(is_support);
        Some(moved)
    }

    pub fn duplicate(&self, file: String) -> io::Result<Self> {
        let mut document = Self::new(file)?;
        document.name = Some(self.name().to_owned());
        document.landscape = self.landscape;
        document.columns = self.columns;
        document.notes = self.notes;
        document.paper.clone_from(&self.paper);
        document.margins.clone_from(&self.margins);
        document.cover = self.cover;
        document.contents = self.contents;
        document.print = self.print;
        document.support = self.support;
        Ok(document)
    }
}

fn moved<T: Clone>(list: &[T], from: usize, beside: usize, after: bool) -> Vec<T> {
    let to = beside + usize::from(after);
    let mut moved = list.to_vec();
    let one = moved.remove(from);
    moved.insert(to - usize::from(from < to), one);
    moved
}

/// Something in the list of a folio that is no part: a file of fields, the pictures or the
/// properties.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    /// The entry, or [`Place::ASSETS`].
    pub file: String,
    /// Whether it is in Support.
    pub support: bool,
}

impl Place {
    pub const ASSETS: &str = "assets/";

    /// These places with one of them beside another, or nothing if either is not there.
    pub fn moved(places: &[Self], file: &str, beside: &str, after: bool) -> Option<Vec<Self>> {
        let place = |file: &str| places.iter().position(|place| place.file == file);
        let (from, to) = (place(file)?, place(beside)?);
        let mut moved = moved(places, from, to, after);
        let place = moved.iter_mut().find(|place| place.file == file)?;
        place.support = places[to].support;
        Some(moved)
    }
}

/// The part of the list that this file is.
pub(super) fn entry<'a>(
    parts: &'a [FolioDocument],
    file: Option<&str>,
) -> Option<&'a FolioDocument> {
    parts.iter().find(|part| Some(part.file()) == file)
}

pub(super) fn new_id() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(PackageError::IdGeneration)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn validate_file(file: &str) -> io::Result<()> {
    if file.contains('/') {
        return Err(storage::invalid_path(file));
    }
    storage::validate_path(file)?;
    if is_text(file) {
        return Ok(());
    }
    storage::require_extension(Path::new(file), "fdoc")
}

/// Whether the part is one text, as documents and presentations are.
pub(super) fn is_text(file: &str) -> bool {
    matches!(kind(file), PartKind::Document | PartKind::Slides)
}

pub(super) fn kind(file: &str) -> PartKind {
    match storage::extension(Path::new(file)).as_deref() {
        Some("fdoc") => PartKind::Document,
        Some("fsheet") => PartKind::Sheet,
        Some("fslides") => PartKind::Slides,
        _ => PartKind::Other,
    }
}

/// The file for a new part with this name, which no entry has.
pub(super) fn free_file(entries: &Entries, name: &str, kind: PartKind) -> String {
    let (stem, extension) = match kind {
        PartKind::Slides => ("presentation", "fslides"),
        _ => ("document", "fdoc"),
    };
    let used: HashSet<_> = entries.keys().map(|file| archive::case_key(file)).collect();
    (1..)
        .map(|number| {
            let file = if number == 1 {
                format!("{name}.{extension}")
            } else {
                format!("{name}-{number}.{extension}")
            };
            if validate_file(&file).is_ok() {
                file
            } else {
                format!("{stem}-{number}.{extension}")
            }
        })
        .find(|file| !used.contains(&archive::case_key(file)))
        .unwrap()
}

/// The file of a part is at the root, and is none that a folio has anyway.
fn validate_part(file: &str) -> io::Result<()> {
    if file.contains('/') || [INFO, SETTINGS].contains(&file) {
        return Err(storage::invalid_path(file));
    }
    storage::validate_path(file)
}

/// Puts those that are now of one kind in the place of those that were. New ones
/// go after the last of their kind, or at the end.
pub(super) fn replace(
    parts: &[FolioDocument],
    kind: PartKind,
    now: &[FolioDocument],
) -> Vec<FolioDocument> {
    let mut now = now.iter().cloned();
    let mut left = parts.iter().filter(|part| part.kind() == kind).count();
    let mut merged = Vec::new();
    for part in parts {
        if part.kind() == kind {
            left -= 1;
            merged.extend(now.next());
            if left == 0 {
                merged.extend(now.by_ref());
            }
        } else {
            merged.push(part.clone());
        }
    }
    merged.extend(now);
    merged
}

pub(super) fn validate_list(documents: &[FolioDocument]) -> io::Result<()> {
    let mut ids = HashSet::new();
    let mut files = HashSet::new();
    if documents.is_empty()
        || documents
            .iter()
            .any(|entry| !ids.insert(entry.id()) || !files.insert(archive::case_key(entry.file())))
    {
        return Err(PackageError::InvalidDocumentList.into());
    }
    Ok(())
}

pub(super) fn pages(documents: &[FolioDocument], file: Option<&str>) -> OwnPages {
    let mut entries = documents.iter();
    let entry = entries.find(|entry| file == Some(entry.file()));
    entry.map(FolioDocument::pages).unwrap_or_default()
}

pub(super) fn cover(documents: &[FolioDocument], file: Option<&str>) -> Option<Cover> {
    let mut entries = documents.iter();
    entries.find(|entry| file == Some(entry.file()))?.cover
}

/// What `places` says of each.
const MAIN: &str = "main";
const SUPPORT: &str = "support";

/// The parts in Support come after the others, which are numbered as if it had none.
fn support_last(parts: &[FolioDocument]) -> Vec<FolioDocument> {
    let mut parts = parts.to_vec();
    parts.sort_by_key(FolioDocument::is_support);
    parts
}

pub(super) struct Info {
    value: Value,
    /// Everything that the folio lists, in its order.
    pub parts: Vec<FolioDocument>,
    /// Only the documents.
    pub documents: Vec<FolioDocument>,
}

impl Info {
    pub fn read(bytes: &[u8]) -> io::Result<Self> {
        let value: Value = serde_json::from_slice(bytes).map_err(PackageError::InvalidInfo)?;
        if value["com.synckhub.folio"]["version"].as_u64() != Some(FORMAT_VERSION) {
            return Err(PackageError::UnsupportedInfo.into());
        }
        let parts: Vec<FolioDocument> =
            serde_json::from_value(value["com.synckhub.folio"]["parts"].clone())
                .map_err(PackageError::InvalidInfo)?;
        if parts.is_empty() {
            return Err(PackageError::NoDocuments.into());
        }
        for part in &parts {
            validate_part(part.file())?;
            if !valid_id(&part.id) {
                return Err(PackageError::InvalidDocumentId.into());
            }
        }
        let parts = support_last(&parts);
        Ok(Self {
            value,
            documents: documents_of(&parts),
            parts,
        })
    }

    pub fn new(parts: Vec<FolioDocument>) -> Self {
        Self {
            value: json!({"com.synckhub.folio": {"version": FORMAT_VERSION}}),
            documents: documents_of(&parts),
            parts,
        }
    }

    /// The parts with these documents instead of those that it has.
    pub fn with_documents(&self, documents: &[FolioDocument]) -> Vec<FolioDocument> {
        replace(&self.parts, PartKind::Document, documents)
    }

    /// The bytes for another list, or none if it says that already.
    pub fn update(&self, parts: &[FolioDocument]) -> Option<Vec<u8>> {
        let parts = support_last(parts);
        if self.value["com.synckhub.folio"].get("parts").is_some() && self.parts == parts {
            return None;
        }
        Some(self.with("parts", json!(parts)))
    }

    fn with(&self, member: &str, now: Value) -> Vec<u8> {
        let mut value = self.value.clone();
        value["com.synckhub.folio"][member] = now;
        let mut bytes = serde_json::to_vec_pretty(&value).expect("serializable info.json");
        bytes.push(b'\n');
        bytes
    }

    /// Where the files of fields, the pictures and the properties are, in the order of the
    /// list. Those of which it says nothing come last, the files of fields by their names.
    pub fn places<'a>(&self, fields: impl Iterator<Item = &'a str>) -> Vec<Place> {
        let own = [Place::ASSETS, SETTINGS].map(|file| (file.to_owned(), true));
        let mut left: Vec<_> = fields
            .map(|file| (file.to_owned(), false))
            .chain(own)
            .collect();
        let said = self.value["com.synckhub.folio"]["places"].as_object();
        let mut places = Vec::new();
        for (file, place) in said.into_iter().flatten() {
            let Some(at) = left.iter().position(|(other, _)| other == file) else {
                continue;
            };
            let (file, usual) = left.remove(at);
            let support = match place.as_str() {
                Some(SUPPORT) => true,
                Some(MAIN) => false,
                _ => usual,
            };
            places.push(Place { file, support });
        }
        let left = left.into_iter();
        places.extend(left.map(|(file, support)| Place { file, support }));
        places
    }

    /// The bytes with these places.
    pub fn with_places(&self, places: &[Place]) -> Vec<u8> {
        let places = places.iter().map(|place| {
            let own = if place.support { SUPPORT } else { MAIN };
            (place.file.clone(), Value::from(own))
        });
        self.with("places", Value::Object(places.collect()))
    }

    pub fn has_places(&self) -> bool {
        self.value["com.synckhub.folio"].get("places").is_some()
    }

    pub fn description(&self) -> Option<&str> {
        self.value["com.synckhub.folio"]["description"].as_str()
    }
}

fn documents_of(parts: &[FolioDocument]) -> Vec<FolioDocument> {
    let documents = parts
        .iter()
        .filter(|part| part.kind() == PartKind::Document);
    documents.cloned().collect()
}
