//! Brings together two versions of a folio, or of a part that is a file by itself, which were both
//! made of the same earlier one. It reads and writes no files: whoever keeps versions, such as a
//! version control system, gives the bytes and shows the report.

use std::{
    collections::{BTreeMap, HashMap},
    fmt, io,
    path::Path,
    sync::Arc,
};

mod review;

use folio_format::settle::{self, Clash, Difference, Done};
use folio_package::{Container, Entries, Entry, FolioDocument, PartKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use review::{Item, Resolved, Review};

/// Of the shape of a report.
const VERSION: u32 = 1;
/// A part that is a file by itself has no identity, and needs one only here.
const ALONE: &str = "00000000000000000000000000000001";

/// What the three files are.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Folio,
    Document,
    Sheet,
    Presentation,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Mine,
    Theirs,
}

pub struct Merged {
    pub report: Report,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Report {
    pub version: u32,
    pub changes: Changes,
    /// What both changed, so that somebody has to choose.
    pub cases: Vec<Case>,
}

/// What each side did since the file that both began with.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Changes {
    pub mine: Vec<Change>,
    pub theirs: Vec<Change>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Change {
    pub part: Part,
    /// For a person: `Calculation!B4`, `Slide 3, title`, `Line 12`.
    #[serde(rename = "where")]
    pub place: String,
    /// Such as `cell`, `words` or `field`. There can be new ones.
    pub what: String,
    pub kind: ChangeKind,
    /// `None` if it was not there. Both are `None` for what only looks different.
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Changed,
    Deleted,
    Moved,
}

/// A part of a folio, or with [`PartName::Folio`] all of it: its fields, its files.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Part {
    pub id: String,
    pub name: String,
    pub kind: PartName,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartName {
    Document,
    Sheet,
    Presentation,
    Folio,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Case {
    /// The same one for the same three files.
    pub id: String,
    pub part: Part,
    #[serde(rename = "where")]
    pub place: String,
    pub what: String,
    pub kind: CaseKind,
    /// `None` where it is not there.
    pub base: Option<String>,
    pub mine: Option<String>,
    pub theirs: Option<String>,
    pub in_result: Side,
    /// Whether somebody chose it. Until then it is what usually is right.
    pub chosen: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseKind {
    BothChanged,
    DeletedByMine,
    DeletedByTheirs,
}

/// One sentence, such as that one of the files cannot be read.
#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<Side> for settle::Side {
    fn from(side: Side) -> Self {
        match side {
            Side::Mine => Self::Mine,
            Side::Theirs => Self::Theirs,
        }
    }
}

impl Case {
    fn of(clash: Clash, id: String, parts: &Parts, in_result: Side, chosen: bool) -> Self {
        Self {
            id,
            part: parts.get(&clash.part),
            place: clash.place,
            what: clash.what.to_owned(),
            kind: match (&clash.base, &clash.mine, &clash.theirs) {
                (Some(_), None, _) => CaseKind::DeletedByMine,
                (Some(_), _, None) => CaseKind::DeletedByTheirs,
                _ => CaseKind::BothChanged,
            },
            base: clash.base,
            mine: clash.mine,
            theirs: clash.theirs,
            in_result,
            chosen,
        }
    }
}

impl Report {
    /// Whether nobody chose yet what stays in some case.
    pub fn is_open(&self) -> bool {
        self.cases.iter().any(|case| !case.chosen)
    }
}

impl Kind {
    /// By the name of the file.
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match extension.as_str() {
            "folio" => Self::Folio,
            "fdoc" => Self::Document,
            "fsheet" => Self::Sheet,
            "fslides" => Self::Presentation,
            _ => return None,
        })
    }

    /// The kind and the file of the part that is a file by itself.
    fn part(self) -> Option<(PartKind, &'static str)> {
        match self {
            Self::Folio => None,
            Self::Document => Some((PartKind::Document, "Document.fdoc")),
            Self::Sheet => Some((PartKind::Sheet, "Sheet.fsheet")),
            Self::Presentation => Some((PartKind::Slides, "Presentation.fslides")),
        }
    }

    fn read(self, bytes: &[u8]) -> io::Result<Entries> {
        let Some((kind, file)) = self.part() else {
            return Container::read(bytes);
        };
        let mut entries = Entries::new();
        let part = FolioDocument::part(ALONE.into(), file.into())?;
        Container::put_parts(&mut entries, kind, &[part])?;
        Container::insert(&mut entries, file, bytes)?;
        Ok(entries)
    }

    fn write(self, entries: &Entries) -> io::Result<Vec<u8>> {
        let Some((_, file)) = self.part() else {
            return Container::to_bytes(entries);
        };
        match entries.get(file) {
            Some(Entry::File(bytes)) => Ok(bytes.to_vec()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

/// Brings two versions of `base` together. `takes` has what somebody chose, by the `id` of each
/// case of an earlier report about the same three files.
///
/// # Errors
///
/// If one of the files cannot be read, or none of the cases has an `id` in `takes`.
pub fn merge(
    kind: Kind,
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    takes: &BTreeMap<String, Side>,
) -> Result<Merged, Error> {
    let files = Files::read(kind, base, mine, theirs)?;
    let (entries, report) = files.merge(takes)?;
    // Choosing one thing can settle another, which then is no case any more.
    let is_there = |report: &Report, id: &String| report.cases.iter().any(|case| case.id == *id);
    if takes.keys().any(|id| !is_there(&report, id)) {
        let (_, all) = files.merge(&BTreeMap::new())?;
        if let Some(id) = takes.keys().find(|id| !is_there(&all, id)) {
            return Err(Error(format!("these files have no case `{id}`")));
        }
    }
    // A file that nobody else changed stays as it is written.
    let bytes = if entries == files.mine {
        mine.to_vec()
    } else if entries == files.theirs {
        theirs.to_vec()
    } else {
        kind.write(&entries).map_err(failed)?
    };
    Ok(Merged { report, bytes })
}

fn failed(error: io::Error) -> Error {
    Error(format!("the versions cannot be brought together: {error}"))
}

struct Files {
    base: Entries,
    mine: Entries,
    theirs: Entries,
}

impl Files {
    fn read(kind: Kind, base: &[u8], mine: &[u8], theirs: &[u8]) -> Result<Self, Error> {
        let read = |bytes, which| {
            let entries = kind.read(bytes);
            entries.map_err(|error| Error(format!("{which} cannot be read: {error}")))
        };
        Ok(Self {
            base: read(base, "the version from before")?,
            mine: read(mine, "my version")?,
            theirs: read(theirs, "their version")?,
        })
    }

    fn merge(&self, takes: &BTreeMap<String, Side>) -> Result<(Entries, Report), Error> {
        let parts = Parts::of(self).map_err(failed)?;
        let files = self.digest();
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut cases: Vec<Case> = Vec::new();
        let mut choose = |clash: Clash| {
            let key = format!("{}\0{}\0{}", clash.part, clash.what, clash.place);
            let number = seen.entry(key.clone()).or_default();
            let id = id_of(&files, &key, *number);
            *number += 1;
            let taken = takes.get(&id).copied();
            let usual = match clash.usual() {
                settle::Side::Mine => Side::Mine,
                settle::Side::Theirs => Side::Theirs,
            };
            let side = taken.unwrap_or(usual);
            cases.push(Case::of(clash, id, &parts, side, taken.is_some()));
            side.into()
        };
        let merged = folio_room::merge(&self.base, &self.mine, &self.theirs, &mut choose);
        let merged = merged.map_err(failed)?;
        // What nobody could open is no result.
        folio_room::Folio::open(&merged.entries).map_err(failed)?;
        let changes = |all: Vec<Difference>| all.into_iter().map(|one| parts.change(one)).collect();
        let report = Report {
            version: VERSION,
            changes: Changes {
                mine: changes(merged.mine),
                theirs: changes(merged.theirs),
            },
            cases,
        };
        Ok((merged.entries, report))
    }

    /// Of all that the three files say, so that a choice is only good for them.
    fn digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        for entries in [&self.base, &self.mine, &self.theirs] {
            for (name, entry) in entries {
                let bytes: Arc<[u8]> = match entry {
                    Entry::File(bytes) => bytes.clone(),
                    Entry::Directory => Arc::default(),
                };
                hash.update(Sha256::digest(name));
                hash.update(Sha256::digest(&bytes));
            }
            hash.update([0; 32]);
        }
        hash.finalize().into()
    }
}

fn id_of(files: &[u8; 32], key: &str, number: usize) -> String {
    let mut hash = Sha256::new();
    hash.update(files);
    hash.update(key);
    hash.update(number.to_le_bytes());
    let bytes = hash.finalize();
    bytes[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// All that any of the three files lists, by the latest name.
struct Parts(BTreeMap<String, Part>);

impl Parts {
    fn of(files: &Files) -> io::Result<Self> {
        let mut parts: BTreeMap<String, Part> = BTreeMap::new();
        for entries in [&files.mine, &files.theirs, &files.base] {
            for part in Container::parts(entries)? {
                let kind = match part.kind() {
                    PartKind::Document => PartName::Document,
                    PartKind::Sheet => PartName::Sheet,
                    PartKind::Slides => PartName::Presentation,
                    PartKind::Other => PartName::Folio,
                };
                let (id, name) = (part.id().to_owned(), part.name().to_owned());
                parts.entry(id.clone()).or_insert(Part { id, name, kind });
            }
        }
        Ok(Self(parts))
    }

    fn get(&self, id: &str) -> Part {
        self.0.get(id).cloned().unwrap_or_else(|| Part {
            id: String::new(),
            name: String::new(),
            kind: PartName::Folio,
        })
    }

    fn change(&self, one: Difference) -> Change {
        Change {
            part: self.get(&one.part),
            place: one.place,
            what: one.what.to_owned(),
            kind: match one.done {
                Done::Added => ChangeKind::Added,
                Done::Changed => ChangeKind::Changed,
                Done::Deleted => ChangeKind::Deleted,
                Done::Moved => ChangeKind::Moved,
            },
            before: one.before,
            after: one.after,
        }
    }
}
