//! What can be read of a damaged folio, as a folio that opens.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{self, Read};
use std::path::Path;

use flate2::{Crc, read::DeflateDecoder};
use folio_format::{Fields, SETTINGS, parse};
use publish::Publisher;
use serde_json::Value;

use crate::{
    Container, Entries, FORMAT_VERSION, FolioArchive, FolioDocument, INFO, Info, PackageError,
    PartKind, Publication, archive, asset_references, documents, storage,
};

/// A folio made of what a damaged one still has.
#[derive(Debug)]
pub struct Repair {
    entries: Entries,
    /// What is not as it was. Without any, only the file around the parts was damaged.
    pub found: Vec<Damage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Damage {
    /// The list of parts: their names, their order and their setup.
    List,
    /// The fields, with the names of those whose value could not be read.
    Fields(Vec<String>),
    In(Thing, Harm),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Thing {
    /// A document, a sheet or a presentation, by its name.
    Part(String),
    /// The comments of a part.
    Comments(String),
    /// The answers of assistants in a sheet.
    Answers(String),
    Picture(String),
    File(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Harm {
    /// One bit was wrong, and is right again.
    Mended,
    /// Something in it is wrong. The line is the first that shows it.
    Wrong(Option<usize>),
    /// Its end is missing.
    Cut,
    Lost,
    /// The list did not have it, and has it now at the end.
    Unlisted,
    /// The file has another with the same name, which is left out.
    Twice,
}

impl Repair {
    pub fn entries(&self) -> &Entries {
        &self.entries
    }

    /// Writes the folio in a new file.
    pub fn write(&self, path: &Path, publisher: Publisher<'_>) -> io::Result<Publication> {
        Container::write(path, &self.entries, None, publisher)
    }
}

/// Reads all that these bytes of a folio still have. Gives none when nothing is
/// damaged, and fails when there is no part to read.
pub fn repair(bytes: &[u8]) -> io::Result<Option<Repair>> {
    let mut found = Vec::new();
    let mut rescued = rescue(bytes, &mut found)?;

    let info = rescued.remove(INFO);
    let read = info.as_ref().map(|info| Info::read(&info.bytes));
    if let Some(info) = &info
        && let Ok(value) = serde_json::from_slice::<Value>(&info.bytes)
        && (value["com.synckhub.folio"]["version"].as_u64())
            .is_some_and(|version| version > FORMAT_VERSION)
    {
        return Err(PackageError::UnsupportedInfo.into());
    }
    let is_listed = matches!((&info, &read), (Some(info), Some(Ok(_))) if info.is_right());
    let original = info.map(|info| info.bytes).unwrap_or_default();
    let (info, listed) = match read {
        Some(Ok(info)) => {
            let parts = info.parts.clone();
            (info, parts)
        }
        _ => (Info::new(Vec::new()), listed_in(&original)),
    };

    let mut parts: Vec<FolioDocument> = Vec::new();
    for part in listed {
        if (parts.iter()).any(|other| other.id() == part.id() || other.file() == part.file()) {
            continue;
        }
        match rescued.contains_key(part.file()) {
            true => parts.push(part),
            false => found.push(Damage::In(Thing::Part(part.name().into()), Harm::Lost)),
        }
    }
    add_unlisted(&rescued, &mut parts, is_listed, &mut found)?;
    if parts.is_empty() {
        return Err(PackageError::NothingToRescue.into());
    }
    if !is_listed {
        found.push(Damage::List);
    }

    let names: BTreeMap<_, _> = (parts.iter())
        .map(|part| (part.id(), part.name()))
        .collect();
    let mut entries = Entries::new();
    for part in &parts {
        let mut entry = rescued.remove(part.file()).expect("a rescued part");
        if part.kind() != PartKind::Other {
            let text = readable(&mut entry);
            if part.kind() == PartKind::Document {
                let pictures: HashSet<_> = asset_references(&parse(&text)).collect();
                let mut lost: Vec<_> = (pictures.into_iter())
                    .filter(|path| !rescued.contains_key(path))
                    .collect();
                lost.sort();
                found.extend(
                    (lost.into_iter()).map(|path| Damage::In(thing(&path, &names), Harm::Lost)),
                );
            }
        }
        if let Some(harm) = entry.harm {
            found.push(Damage::In(Thing::Part(part.name().into()), harm));
        }
        archive::insert_file(&mut entries, part.file(), &entry.bytes)?;
    }
    let mut files: Vec<String> = rescued.keys().cloned().collect();
    files.retain(|name| Fields::is_entry(name) && name != SETTINGS);
    files.insert(0, SETTINGS.to_owned());
    let mut lost: Option<Vec<String>> = None;
    for name in files {
        let (bytes, gone) = rescue_fields(&name, rescued.remove(&name));
        if let Some(gone) = gone {
            lost.get_or_insert_default().extend(gone);
        }
        archive::insert_file(&mut entries, &name, &bytes)?;
    }
    found.extend(lost.map(Damage::Fields));
    for (path, entry) in rescued {
        // The results of a sheet are worked out again.
        if entry.harm.is_some() && path.starts_with("results/") {
            continue;
        }
        let harm = match archive::insert_file(&mut entries, &path, &entry.bytes) {
            Ok(()) => entry.harm,
            Err(_) => Some(Harm::Lost),
        };
        found.extend(harm.map(|harm| Damage::In(thing(&path, &names), harm)));
    }
    let info = info.update(&parts).unwrap_or(original);
    archive::insert_file(&mut entries, INFO, &info)?;
    if found.is_empty() && FolioArchive::from_bytes(bytes).is_ok() {
        return Ok(None);
    }
    Ok(Some(Repair { entries, found }))
}

fn thing(path: &str, names: &BTreeMap<&str, &str>) -> Thing {
    let of = |folder: &str| {
        let id = path.strip_prefix(folder)?.strip_suffix(".json")?;
        Some((*names.get(id)?).to_owned())
    };
    if let Some(name) = of("comments/") {
        Thing::Comments(name)
    } else if let Some(name) = of("answers/") {
        Thing::Answers(name)
    } else if let Some(name) = path.strip_prefix("assets/") {
        Thing::Picture(name.into())
    } else {
        Thing::File(path.into())
    }
}

/// The parts that a broken list still names.
fn listed_in(bytes: &[u8]) -> Vec<FolioDocument> {
    let text = String::from_utf8_lossy(bytes);
    text.match_indices('{')
        .filter_map(|(at, _)| {
            let mut values = serde_json::Deserializer::from_str(&text[at..]).into_iter();
            let part: FolioDocument = values.next()?.ok()?;
            FolioDocument::part(part.id().into(), part.file().into()).ok()?;
            Some(part)
        })
        .collect()
}

/// Lists the documents, sheets and presentations that the list does not have.
fn add_unlisted(
    rescued: &BTreeMap<String, Rescued>,
    parts: &mut Vec<FolioDocument>,
    is_listed: bool,
    found: &mut Vec<Damage>,
) -> io::Result<()> {
    let unlisted: Vec<_> = (rescued.keys())
        .filter(|file| !file.contains('/') && documents::kind(file) != PartKind::Other)
        .filter(|file| !parts.iter().any(|part| part.file() == *file))
        .collect();
    // Comments and answers that no part has are of the only part without a name.
    let ids: HashSet<_> = (rescued.keys())
        .filter_map(|path| path.split_once('/'))
        .filter(|(folder, _)| ["comments", "answers", "results"].contains(folder))
        .filter_map(|(_, file)| file.strip_suffix(".json"))
        .filter(|id| documents::valid_id(id) && !parts.iter().any(|part| part.id() == *id))
        .collect();
    let id = match (unlisted.len(), ids.len()) {
        (1, 1) => ids.into_iter().next().map(str::to_owned),
        _ => None,
    };
    for file in unlisted {
        let id = id.clone().map_or_else(documents::new_id, Ok)?;
        let part = FolioDocument::part(id, file.clone())?;
        if is_listed {
            let name = part.name().to_owned();
            found.push(Damage::In(Thing::Part(name), Harm::Unlisted));
        }
        parts.push(part);
    }
    Ok(())
}

/// Makes the bytes of a part a text, which says where it is wrong.
fn readable(entry: &mut Rescued) -> String {
    let mut text = match std::str::from_utf8(&entry.bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => {
            entry.harm.get_or_insert(Harm::Wrong(None));
            String::from_utf8_lossy(&entry.bytes).into_owned()
        }
    };
    if entry.harm == Some(Harm::Cut) {
        text.truncate(text.trim_end_matches(char::REPLACEMENT_CHARACTER).len());
    }
    if let Some(Harm::Wrong(line)) = &mut entry.harm {
        let is_strange = |c: char| {
            c == char::REPLACEMENT_CHARACTER || c.is_control() && !['\n', '\r', '\t'].contains(&c)
        };
        *line = text.lines().position(|line| line.contains(is_strange));
        *line = line.map(|line| line + 1);
    }
    entry.bytes = text.clone().into_bytes();
    text
}

/// The fields that can be read, and when some cannot, their names.
fn rescue_fields(file: &str, entry: Option<Rescued>) -> (Vec<u8>, Option<Vec<String>>) {
    let Some(entry) = entry else {
        return (b"{}\n".to_vec(), Some(Vec::new()));
    };
    let is_right = |bytes: &[u8]| Fields::from_entries([(file, bytes)]).is_ok();
    if is_right(&entry.bytes) {
        let is_wrong = !entry.is_right();
        return (entry.bytes, is_wrong.then(Vec::new));
    }
    let text = String::from_utf8_lossy(&entry.bytes);
    let mut kept = serde_json::Map::new();
    let mut lost = Vec::new();
    let mut rest = text.trim_start().trim_start_matches('{');
    while let Some(at) = rest.find('"') {
        rest = &rest[at..];
        let mut names = serde_json::Deserializer::from_str(rest).into_iter::<String>();
        let name = names.next().and_then(Result::ok);
        let after = rest.get(names.byte_offset()..).unwrap_or_default();
        let (Some(name), Some(value)) = (name, after.trim_start().strip_prefix(':')) else {
            rest = &rest[1..];
            continue;
        };
        let mut values = serde_json::Deserializer::from_str(value).into_iter::<Value>();
        if let Some(Ok(read)) = values.next() {
            rest = &value[values.byte_offset()..];
            let one = serde_json::json!({ name.as_str(): read });
            if is_right(one.to_string().as_bytes()) {
                kept.entry(name).or_insert(read);
                continue;
            }
        } else {
            // Not what is inside of a value that is broken.
            let end = match value.trim_start().starts_with('{') {
                true => value.find('}'),
                false => value.find('\n'),
            };
            rest = &value[end.unwrap_or(value.len())..];
        }
        let folder = file
            .strip_prefix("fields/")
            .and_then(|file| file.strip_suffix(".json"));
        lost.push(folder.map_or(name.clone(), |file| format!("{file}.{name}")));
    }
    let mut bytes = serde_json::to_vec_pretty(&kept).expect("plain values");
    bytes.push(b'\n');
    (bytes, Some(lost))
}

/// The bytes of an entry, and what is wrong with them.
struct Rescued {
    bytes: Vec<u8>,
    harm: Option<Harm>,
}

impl Rescued {
    fn is_right(&self) -> bool {
        self.quality() > 1
    }

    /// How much there is to trust.
    fn quality(&self) -> u8 {
        match self.harm {
            None => 3,
            Some(Harm::Mended) => 2,
            Some(Harm::Wrong(_)) => 1,
            _ => 0,
        }
    }
}

const LOCAL: &[u8] = b"PK\x03\x04";
const CENTRAL: &[u8] = b"PK\x01\x02";
const DESCRIPTOR: &[u8] = b"PK\x07\x08";
const END: &[u8] = b"PK\x05\x06";

/// What the ZIP says of an entry, in front of it or in the list at its end.
struct Header {
    name: Vec<u8>,
    data: usize,
    method: u16,
    crc: u32,
    /// None when only the list at the end has the size.
    size: Option<usize>,
    is_encrypted: bool,
}

fn number(bytes: &[u8], at: usize, length: usize) -> Option<usize> {
    let bytes = bytes.get(at..at.checked_add(length)?)?;
    Some((bytes.iter().rev()).fold(0, |number, &byte| number << 8 | usize::from(byte)))
}

impl Header {
    /// The fields from the flags to the length of the name are the same in both places.
    fn read(bytes: &[u8], flags_at: usize, name_at: usize, data: Option<usize>) -> Option<Self> {
        let flags = number(bytes, flags_at, 2)?;
        let length = number(bytes, flags_at + 20, 2)?;
        let extra = number(bytes, flags_at + 22, 2)?;
        let packed = number(bytes, flags_at + 12, 4)?;
        Some(Self {
            name: bytes.get(name_at..name_at + length)?.to_vec(),
            data: data.unwrap_or(name_at + length + extra),
            method: number(bytes, flags_at + 2, 2)? as u16,
            crc: number(bytes, flags_at + 8, 4)? as u32,
            size: (flags & 8 == 0 || packed > 0).then_some(packed),
            is_encrypted: flags & 1 != 0,
        })
    }

    /// The path of a file, unless it can be none.
    fn path(&self) -> Option<&str> {
        let name = std::str::from_utf8(&self.name).ok()?;
        storage::validate_path(name).ok()?;
        Some(name)
    }

    /// What there is of the entry, and where it surely ends. The ZIP has something at each
    /// of the `starts`.
    fn rescue(&self, bytes: &[u8], starts: &[usize], limit: u64) -> Option<(Rescued, usize)> {
        let rest = bytes.get(self.data..).filter(|_| !self.is_encrypted)?;
        let limit = limit.min(archive::MAX_ENTRY_BYTES);
        match self.method {
            0 => {
                let whole = self.size.and_then(|size| rest.get(..size));
                if let Some(whole) = whole.filter(|whole| whole.len() as u64 <= limit) {
                    let mut whole = whole.to_vec();
                    let end = self.data + whole.len();
                    let harm = match crc(&whole) == self.crc {
                        true => Some(None),
                        false => mend(&mut whole, self.crc).then_some(Some(Harm::Mended)),
                    };
                    if let Some(harm) = harm {
                        return Some((Rescued { bytes: whole, harm }, end));
                    }
                }
                let next = starts.partition_point(|&start| start < self.data);
                let next = starts.get(next).copied().unwrap_or(bytes.len());
                let end = match self.size.map(|size| self.data.saturating_add(size)) {
                    Some(end) if starts.binary_search(&end).is_ok() => end,
                    Some(end) => end.min(next),
                    None => next,
                };
                let bytes_left = bytes.get(self.data..end)?;
                let harm = match end == bytes.len() {
                    true => Harm::Cut,
                    false => Harm::Wrong(None),
                };
                let is_small = bytes_left.len() as u64 <= limit;
                is_small.then(|| {
                    let bytes = bytes_left.to_vec();
                    let harm = Some(harm);
                    (Rescued { bytes, harm }, self.data)
                })
            }
            8 => {
                let mut decoder = DeflateDecoder::new(rest).take(limit + 1);
                let mut unpacked = Vec::new();
                // What came before an error is kept.
                let is_read = decoder.read_to_end(&mut unpacked).is_ok();
                if unpacked.len() as u64 > limit {
                    return None;
                }
                let end = self.data + decoder.get_ref().total_in() as usize;
                let after =
                    end + 4 * usize::from(bytes[end.min(bytes.len())..].starts_with(DESCRIPTOR));
                let expected = match self.size {
                    Some(_) => Some(self.crc),
                    None => number(bytes, after, 4).map(|crc| crc as u32),
                };
                let harm = if is_read && expected == Some(crc(&unpacked)) {
                    None
                } else if !is_read && end >= bytes.len() {
                    Some(Harm::Cut)
                } else {
                    Some(Harm::Wrong(None))
                };
                let end = if harm.is_none() { end } else { self.data };
                let bytes = unpacked;
                Some((Rescued { bytes, harm }, end))
            }
            _ => None,
        }
    }
}

/// Every file that the bytes of a ZIP still have, without help of its list.
fn rescue(bytes: &[u8], found: &mut Vec<Damage>) -> io::Result<BTreeMap<String, Rescued>> {
    if bytes.len() as u64 > archive::MAX_ARCHIVE_BYTES {
        return Err(PackageError::ArchiveTooLarge.into());
    }
    let marks: Vec<_> = (bytes.windows(4).enumerate())
        .filter(|(_, mark)| [LOCAL, CENTRAL, DESCRIPTOR, END].contains(mark))
        .map(|(at, _)| at)
        .collect();
    let mut places: BTreeMap<usize, Vec<Header>> = BTreeMap::new();
    for &at in &marks {
        if bytes[at..].starts_with(LOCAL) {
            let header = Header::read(bytes, at + 6, at + 30, None);
            places.entry(at).or_default().extend(header);
        } else if bytes[at..].starts_with(CENTRAL)
            && let Some(length) = number(bytes, at + 28, 2)
            && let Some(place) = number(bytes, at + 42, 4)
        {
            // Only the header in front of the entry says how much more it has before the data,
            // and that number can be wrong.
            let extra = number(bytes, place + 28, 2).unwrap_or(0);
            for extra in [extra, 0] {
                let data = place + 30 + length + extra;
                let header = Header::read(bytes, at + 8, at + 46, Some(data));
                places.entry(place).or_default().extend(header);
            }
        }
    }

    let mut rescued: BTreeMap<String, Rescued> = BTreeMap::new();
    let mut paths: BTreeMap<String, String> = BTreeMap::new();
    let mut remaining = archive::MAX_TOTAL_BYTES;
    let mut until = 0;
    let starts: BTreeSet<_> = places.keys().chain(&marks).copied().collect();
    let starts: Vec<_> = starts.into_iter().collect();
    for (at, headers) in places {
        // A file inside of another that is whole is part of it.
        if at < until {
            continue;
        }
        let is_marked = bytes[at.min(bytes.len())..].starts_with(LOCAL);
        let mut best: Option<(&str, Rescued, usize)> = None;
        for header in &headers {
            let Some((path, (entry, end))) =
                header.path().zip(header.rescue(bytes, &starts, remaining))
            else {
                continue;
            };
            let is_there = is_marked
                || entry.is_right()
                || bytes[at.min(bytes.len())..]
                    .get(30..)
                    .is_some_and(|rest| rest.starts_with(&header.name));
            let is_better = best.as_ref().is_none_or(|(other, best, _)| {
                match entry.quality().cmp(&best.quality()) {
                    Ordering::Equal => *other != path && uses(bytes, path) > uses(bytes, other),
                    order => order.is_gt(),
                }
            });
            if is_there && is_better {
                best = Some((path, entry, end));
            }
        }
        let Some((path, entry, end)) = best else {
            continue;
        };
        until = end;
        remaining = remaining.saturating_sub(entry.bytes.len() as u64);
        let key = archive::case_key(path);
        if let Some(other) = paths.get(&key) {
            let first = &rescued[other];
            let (is_better, is_same) = (
                entry.quality() > first.quality(),
                entry.bytes == first.bytes,
            );
            if !is_same && entry.is_right() && first.is_right() {
                found.push(Damage::In(Thing::File(path.into()), Harm::Twice));
            }
            if !is_better {
                continue;
            }
            rescued.remove(other);
        } else if rescued.len() >= archive::MAX_ENTRIES {
            break;
        }
        paths.insert(key, path.into());
        rescued.insert(path.into(), entry);
    }
    Ok(rescued)
}

/// How often the folio has a name, which tells the right one of two.
fn uses(bytes: &[u8], path: &str) -> usize {
    match [INFO, SETTINGS].contains(&path) {
        true => usize::MAX,
        false => (bytes.windows(path.len()))
            .filter(|name| *name == path.as_bytes())
            .count(),
    }
}

fn crc(bytes: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.update(bytes);
    crc.sum()
}

/// Turns the only bit that is wrong, when that gives this checksum. The checksum
/// tells every single bit of a file of this size from every other.
fn mend(bytes: &mut [u8], expected: u32) -> bool {
    const LARGEST: usize = 16 * 1024 * 1024;
    if bytes.len() > LARGEST {
        return false;
    }
    let shift = |mut state: u32| {
        for _ in 0..8 {
            state = state >> 1 ^ if state & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
        state
    };
    let table: Vec<u32> = (0..256).map(shift).collect();
    // What a wrong bit in the last byte changes in the checksum, then in the one before.
    let mut changes: [u32; 8] = std::array::from_fn(|bit| table[1 << bit]);
    let wrong = crc(bytes) ^ expected;
    for byte in bytes.iter_mut().rev() {
        if let Some(bit) = changes.iter().position(|&change| change == wrong) {
            *byte ^= 1 << bit;
            return true;
        }
        for change in &mut changes {
            *change = table[(*change & 0xff) as usize] ^ *change >> 8;
        }
    }
    false
}
