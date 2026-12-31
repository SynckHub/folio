//! What somebody else changed in a file that was changed here too, for the person here to keep or
//! refuse one by one, in the program where they can also write over it.

use std::collections::{BTreeMap, HashMap};

use folio_format::settle::{self, Clash};
use folio_package::{Container, Entries, Entry};

use crate::{Case, Error, Files, Kind, PartName, Parts, Side, failed, id_of};

/// Says that three versions have changes that are tracked. Their documents are shown against
/// another text then, so that their lines are items.
const TRACKED: &str = "tracked/info.json";

/// A review of `theirs` by whoever has `mine`.
pub struct Review {
    kind: Kind,
    files: Files,
    mine: Vec<u8>,
    parts: Parts,
    digest: [u8; 32],
    is_tracked: bool,
}

/// One thing that they changed. It is in the result until somebody refuses it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub case: Case,
    /// Both changed it, so that somebody has to choose.
    pub is_clash: bool,
}

/// What comes out of what was chosen so far.
pub struct Resolved {
    pub entries: Entries,
    /// All that is asked, but for what is in the text of a document: that is what differs there
    /// from `before`.
    pub items: Vec<Item>,
    /// The lines of documents that both changed. The text has theirs.
    pub lines: Vec<Case>,
    /// The text of each document of mine, by its identity.
    pub before: BTreeMap<String, String>,
}

/// Puts the cells of each part in the order in which they stand. The others stay in their places.
fn in_order(items: &mut [Item]) {
    let mut parts: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        if item.case.what == "cell" {
            let part = item.case.part.id.clone();
            parts.entry(part).or_default().push(index);
        }
    }
    for places in parts.into_values() {
        let mut cells: Vec<Item> = places.iter().map(|at| items[*at].clone()).collect();
        let mut sections: Vec<String> = Vec::new();
        cells.sort_by_cached_key(|item| {
            let (section, cells) = item.case.place.rsplit_once('!').unwrap_or_default();
            let known = sections.iter().position(|there| there == section);
            let section = known.unwrap_or_else(|| {
                sections.push(section.to_owned());
                sections.len() - 1
            });
            let first = cells.split(':').next().unwrap_or_default();
            let column = first.trim_end_matches(|c: char| c.is_ascii_digit());
            let row: u32 = first[column.len()..].parse().unwrap_or(0);
            let column = (column.len(), column.to_owned());
            (section, row, column)
        });
        for (at, item) in places.into_iter().zip(cells) {
            items[at] = item;
        }
    }
}

fn replaced(bytes: &[u8], old: &str, new: &str) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.replace(old, new).into_bytes(),
        Err(_) => bytes.to_vec(),
    }
}

impl Kind {
    /// A part in a folio has the line endings of folios. One by itself may have those of Windows,
    /// and it is worked on in a folio.
    fn with_line_feeds(self, bytes: &[u8]) -> Vec<u8> {
        match self {
            Self::Folio => bytes.to_vec(),
            _ => replaced(bytes, "\r\n", "\n"),
        }
    }
}

impl Review {
    /// # Errors
    ///
    /// If one of the files cannot be read.
    pub fn open(kind: Kind, base: &[u8], mine: &[u8], theirs: &[u8]) -> Result<Self, Error> {
        let [base, own, theirs] = [base, mine, theirs].map(|bytes| kind.with_line_feeds(bytes));
        let files = Files::read(kind, &base, &own, &theirs)?;
        let all = [&files.base, &files.mine, &files.theirs];
        Ok(Self {
            kind,
            mine: mine.to_vec(),
            parts: Parts::of(&files).map_err(failed)?,
            digest: files.digest(),
            is_tracked: all.iter().any(|entries| entries.contains_key(TRACKED)),
            files,
        })
    }

    /// Brings them together with what was chosen, by the `id` of the items. What nobody chose is
    /// as theirs has it. An `id` that is not asked any more, since something else that was refused
    /// had it, does nothing.
    ///
    /// # Errors
    ///
    /// If they cannot be brought together.
    pub fn resolve(&self, takes: &BTreeMap<String, Side>) -> Result<Resolved, Error> {
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut items = Vec::new();
        let mut lines = Vec::new();
        let mut choose = |clash: Clash| {
            let is_clash = !clash.is_alone;
            let key = format!(
                "{}\0{}\0{}\0{is_clash}",
                clash.part, clash.what, clash.place
            );
            let number = seen.entry(key.clone()).or_default();
            let id = id_of(&self.digest, &key, *number);
            *number += 1;
            let taken = takes.get(&id).copied();
            let side = taken.unwrap_or(Side::Theirs);
            let case = Case::of(clash, id, &self.parts, side, taken.is_some());
            if !self.is_tracked && case.what == "words" && case.part.kind == PartName::Document {
                lines.push(case);
                return settle::Side::Theirs;
            }
            items.push(Item { case, is_clash });
            side.into()
        };
        let Files { base, mine, theirs } = &self.files;
        let reviewed = folio_room::review(base, mine, theirs, &mut choose).map_err(failed)?;
        // What nobody could open is no result.
        folio_room::Folio::open(&reviewed.entries).map_err(failed)?;
        let before = match self.is_tracked {
            true => BTreeMap::new(),
            false => reviewed.before,
        };
        in_order(&mut items);
        Ok(Resolved {
            entries: reviewed.entries,
            items,
            lines,
            before,
        })
    }

    /// The working folio after something else was chosen, which made `now` of `was`. What the
    /// person wrote there besides stays.
    ///
    /// # Errors
    ///
    /// If they cannot be brought together.
    pub fn follow(live: &Entries, was: &Entries, now: &Entries) -> Result<Entries, Error> {
        if live == was {
            return Ok(now.clone());
        }
        let merged = folio_room::merge(was, live, now, &mut |_| settle::Side::Theirs);
        let mut entries = merged.map_err(failed)?.entries;
        // A picture that nothing shows now is needed again if they choose otherwise.
        for (name, entry) in now {
            if name.starts_with("assets/") && !entries.contains_key(name) {
                entries.insert(name.clone(), entry.clone());
            }
        }
        Ok(entries)
    }

    /// The bytes of the file that the review ends with, in the kind that the three files are of.
    /// `None` if the working folio got something that such a file cannot have.
    ///
    /// # Errors
    ///
    /// If the working folio cannot be read.
    pub fn finish(&self, live: &Entries) -> Result<Option<Vec<u8>>, Error> {
        let Files { base, mine, theirs } = &self.files;
        let entries = folio_room::without_unused(live, [base, mine, theirs]).map_err(failed)?;
        // What was calculated follows from the rest, and is no change.
        fn said(entries: &Entries) -> impl Iterator<Item = (&String, &Entry)> {
            entries.iter().filter(|(name, entry)| {
                matches!(entry, Entry::File(_)) && !name.starts_with("results/")
            })
        }
        // A file in which nothing else stays is as it is written.
        if said(&entries).eq(said(mine)) {
            return Ok(Some(self.mine.clone()));
        }
        if let Some((_, file)) = self.kind.part() {
            let parts = Container::parts(&entries).map_err(failed)?;
            let has_more = said(&entries).any(|(name, entry)| {
                name != "info.json" && name != file && mine.get(name) != Some(entry)
            });
            let is_there = parts.len() == 1 && parts[0].file() == file;
            if has_more || !is_there {
                return Ok(None);
            }
        }
        let bytes = self.kind.write(&entries).map_err(failed)?;
        // The lines end as those of mine do.
        let feeds = self.mine.iter().filter(|byte| **byte == b'\n').count();
        let is_windows = self.kind.part().is_some()
            && self.mine.windows(2).filter(|two| two == b"\r\n").count() * 2 > feeds;
        Ok(Some(match is_windows {
            true => replaced(&bytes, "\n", "\r\n"),
            false => bytes,
        }))
    }
}
