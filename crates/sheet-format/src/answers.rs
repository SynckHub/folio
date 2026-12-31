//! Where the answers in a table, the records that were found, and the texts of reports come from,
//! beside the text of the sheet.

use std::collections::{BTreeMap, HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    Cells,
    section::{Section, Table},
    tab::Tab,
    value::Input,
};

/// `answers/<sheet>.json`
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answers {
    /// By section and cell, one for each.
    pub of_cells: Vec<OfCell>,
    /// By section, one for each.
    pub found: Vec<Found>,
    /// Entries that say something else. They are kept.
    pub others: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfCell {
    pub section: String,
    /// Row and column, as the sheet shows them: the first record is in row 2.
    /// `None` for the text of a report.
    #[serde(with = "cell", default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<(u32, u32)>,
    #[serde(flatten)]
    pub answer: Answer,
}

/// What an AI answered in a cell, and from what.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    /// As a record has it, or the hash of the text of a report. If there is
    /// another one, a person typed it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_found: bool,
    #[serde(default)]
    pub by: String,
    /// When, as RFC 3339 has it.
    #[serde(default)]
    pub at: String,
    /// A hash of the question and of all that it read.
    #[serde(default)]
    pub basis: String,
    /// Words of a document that show it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// The document that has the quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// A person said that it is right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirmed: bool,
    #[serde(flatten)]
    pub others: Map<String, Value>,
}

/// What an AI found with the question of a table.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub section: String,
    #[serde(flatten)]
    pub search: Search,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<FoundRow>,
}

/// The last time that somebody asked for the records of a table.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Search {
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at: String,
    /// A hash of the question, of what the columns hold, and of all that it read.
    #[serde(default)]
    pub basis: String,
    /// The documents, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
    /// The parts of them that nobody answered for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<Unread>,
}

/// A part of a document.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Unread {
    pub file: String,
    /// The pages of a PDF.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<(u32, u32)>,
    /// How it begins, if it has no pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// A record that was found, and what is suggested about it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundRow {
    /// As the sheet shows it: the first record is in row 2. `None` if it is not
    /// in the table: it is suggested, or was left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
    #[serde(flatten)]
    pub find: Find,
    /// What the documents say now, if that is something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<Find>,
    /// The documents do not say it any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// A person does not want it in the table.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub left_out: bool,
    /// A person said that it is right.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirmed: bool,
}

/// One thing that a document says.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Find {
    /// As a record has them, by the names of the columns. If the record has
    /// another one, a person typed it.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
    #[serde(default)]
    pub quote: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default)]
    pub file: String,
}

impl FoundRow {
    /// Whether somebody has still to say what is done with it.
    pub fn is_open(&self) -> bool {
        self.now.is_some() || self.gone || self.row.is_none() && !self.left_out
    }

    /// Whether they say something of the same record.
    pub fn is_same(&self, other: &Self) -> bool {
        self.row == other.row && (self.row.is_some() || self.find == other.find)
    }

    /// Goes with a column that has another name now.
    pub fn rename(&mut self, old: &str, new: &str) {
        for find in [Some(&mut self.find), self.now.as_mut()]
            .into_iter()
            .flatten()
        {
            if let Some(value) = find.values.remove(old) {
                find.values.insert(new.into(), value);
            }
        }
    }
}

impl Found {
    /// Goes with a column that has another name now.
    pub fn rename(&mut self, old: &str, new: &str) {
        self.rows.iter_mut().for_each(|row| row.rename(old, new));
    }

    /// Goes with the records. One that went away was left out by who took it
    /// away, unless the documents do not say it either.
    pub fn go(&mut self, to: impl Fn(u32) -> Option<u32>) {
        self.rows.retain_mut(|found| {
            let Some(row) = found.row else { return true };
            found.row = to(row);
            if found.row.is_none() {
                if found.gone {
                    return false;
                }
                found.find = found.now.take().unwrap_or(std::mem::take(&mut found.find));
                (found.left_out, found.confirmed) = (true, false);
            }
            true
        });
        self.sort();
    }

    /// Puts its rows in their one order: those of the table, and then the others.
    pub fn sort(&mut self) {
        let key = |row: &FoundRow| {
            let find = &row.find;
            let place = (find.file.clone(), find.page, find.quote.clone());
            (row.row.is_none(), row.row, place, find.values.clone())
        };
        self.rows.sort_by_cached_key(key);
        self.rows.dedup_by(|b, a| a.is_same(b));
    }
}

mod cell {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        cell: &Option<(u32, u32)>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        match cell {
            Some((row, column)) => to.collect_str(&Cells::cell(*row, *column)),
            None => to.serialize_none(),
        }
    }
    pub fn deserialize<'a, D: serde::Deserializer<'a>>(
        from: D,
    ) -> Result<Option<(u32, u32)>, D::Error> {
        let text = String::deserialize(from)?;
        let cell = Cells::parse(&text).filter(Cells::is_single);
        cell.map(|cell| Some((cell.row, cell.column)))
            .ok_or_else(|| serde::de::Error::custom(format!("`{text}` is not a cell")))
    }
}

impl Answers {
    pub fn is_empty(&self) -> bool {
        self.of_cells.is_empty() && self.found.is_empty() && self.others.is_empty()
    }

    /// `None` if it is not a list of answers.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut file: Value = serde_json::from_slice(bytes).ok()?;
        let Value::Array(entries) = file.get_mut("answers")?.take() else {
            return None;
        };
        let found = file.get_mut("found").map(Value::take);
        let mut answers = Self {
            found: found.map_or(Some(Vec::new()), |found| Vec::deserialize(found).ok())?,
            ..Self::default()
        };
        for entry in entries {
            match OfCell::deserialize(&entry) {
                Ok(answer) => answers.of_cells.push(answer),
                Err(_) => answers.others.push(entry),
            }
        }
        answers.sort();
        Some(answers)
    }

    pub fn write(&self) -> Value {
        let of_cells = self.of_cells.iter().map(|answer| json!(answer));
        let all = of_cells.chain(self.others.iter().cloned());
        let mut file = json!({ "answers": all.collect::<Vec<_>>() });
        if !self.found.is_empty() {
            file["found"] = json!(self.found);
        }
        file
    }

    /// Puts them in their one order. Of two for a cell the first counts.
    pub fn sort(&mut self) {
        let key = |answer: &OfCell| (answer.section.clone(), answer.cell);
        self.of_cells.sort_by_key(key);
        let mut kept: Vec<OfCell> = Vec::with_capacity(self.of_cells.len());
        for answer in std::mem::take(&mut self.of_cells) {
            match kept.last() {
                Some(last) if key(last) == key(&answer) => self.others.push(json!(answer)),
                _ => kept.push(answer),
            }
        }
        self.of_cells = kept;
        self.found.iter_mut().for_each(Found::sort);
        self.found.sort_by(|a, b| a.section.cmp(&b.section));
        self.found.dedup_by(|b, a| a.section == b.section);
    }

    /// Goes with the records and the columns when somebody changed the text of
    /// the sheet: a record with the same values is the same one.
    pub fn follow(&mut self, old: &str, new: &str) {
        if self.is_empty() || old == new {
            return;
        }
        let (old, new) = (Tab::parse(old), Tab::parse(new));
        let note = renamed(&notes(&old), &notes(&new));
        let (old, new) = (tables(&old), tables(&new));
        let names = |tables: &BTreeMap<String, _>| tables.keys().cloned().collect::<Vec<_>>();
        let renamed = renamed(&names(&old), &names(&new));
        let mut places: HashMap<String, Option<Follow>> = HashMap::new();
        let mut place_of = |section: &str| {
            let there = places.entry(section.into()).or_insert_with(|| {
                let was = old.get(section)?;
                let is = match &renamed {
                    Some((old, new)) if old == section => new,
                    _ => section,
                };
                Some(Follow::new(was, new.get(is)?))
            });
            there.clone()
        };
        for found in &mut self.found {
            // As below.
            let Some(place) = place_of(&found.section) else {
                continue;
            };
            found.section.clone_from(&place.name);
            for (old, new) in &place.names {
                found.rename(old, new);
            }
            found.go(|row| {
                let record = (row as usize).checked_sub(2)?;
                Some((*place.records.get(record)?)? as u32 + 2)
            });
        }
        self.of_cells.retain_mut(|answer| {
            let Some((row, column)) = answer.cell else {
                if let Some((_, new)) = note.as_ref().filter(|(old, _)| *old == answer.section) {
                    answer.section.clone_from(new);
                }
                return true;
            };
            let Some(place) = place_of(&answer.section) else {
                // Its section is not there, or cannot be read now.
                return true;
            };
            let row = place.records.get((row as usize).wrapping_sub(2));
            let column = place.columns.get((column as usize).wrapping_sub(1));
            let (Some(Some(row)), Some(Some(column))) = (row, column) else {
                return false;
            };
            answer.section.clone_from(&place.name);
            answer.cell = Some((*row as u32 + 2, *column as u32 + 1));
            true
        });
        self.sort();
    }
}

/// The one that is called otherwise now, if it is one alone.
fn renamed(old: &[String], new: &[String]) -> Option<(String, String)> {
    let missing = |a: &[String], b: &[String]| -> Vec<String> {
        let names = a.iter().filter(|name| !b.contains(name));
        names.cloned().collect()
    };
    match (&missing(old, new)[..], &missing(new, old)[..]) {
        ([was], [is]) => Some((was.clone(), is.clone())),
        _ => None,
    }
}

/// The names of the reports with a text.
fn notes(tab: &Tab) -> Vec<String> {
    let notes = tab.sections().filter_map(|section| match section {
        Section::Report(report) if report.note.is_some() => Some(report.name.clone()),
        _ => None,
    });
    notes.collect()
}

fn tables(tab: &Tab) -> BTreeMap<String, &Table> {
    let tables = tab.sections().filter_map(|section| match section {
        Section::Table(table) => Some((table.name.clone(), table)),
        _ => None,
    });
    tables.collect()
}

/// Where the columns and the records of a table are in its new text.
#[derive(Clone)]
struct Follow {
    name: String,
    /// The columns that are called otherwise now.
    names: Vec<(String, String)>,
    columns: Vec<Option<usize>>,
    records: Vec<Option<usize>>,
}

impl Follow {
    fn new(old: &Table, new: &Table) -> Self {
        let find = |table: &Table, name: &str| {
            let name = name.to_lowercase();
            let mut columns = table.columns.iter();
            columns.position(|column| column.name.to_lowercase() == name)
        };
        let columns: Vec<Option<usize>> = (0..)
            .zip(&old.columns)
            .map(|(index, column)| {
                find(new, &column.name).or_else(|| {
                    // It has another name in the same place.
                    let there = new.columns.get(index)?;
                    let is_new = find(old, &there.name).is_none();
                    (is_new && old.columns.len() == new.columns.len()).then_some(index)
                })
            })
            .collect();
        let names = old
            .columns
            .iter()
            .zip(&columns)
            .filter_map(|(old, new_at)| {
                let new = &new.columns[(*new_at)?].name;
                (old.name != *new).then(|| (old.name.clone(), new.clone()))
            });
        Self {
            name: new.name.clone(),
            names: names.collect(),
            columns,
            records: pairs(&old.records, &new.records),
        }
    }
}

/// Which of the new records each of the old ones is: the one that says the same,
/// and if there are as many as before, the others in their order.
pub fn pairs(old: &[Vec<Input>], new: &[Vec<Input>]) -> Vec<Option<usize>> {
    let key = |record: &Vec<Input>| format!("{record:?}");
    let mut same: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (index, record) in new.iter().enumerate() {
        same.entry(key(record)).or_default().push_back(index);
    }
    let mut pairs: Vec<_> = old
        .iter()
        .map(|record| same.get_mut(&key(record))?.pop_front())
        .collect();
    if old.len() == new.len() {
        let mut left: Vec<usize> = same.into_values().flatten().collect();
        left.sort_unstable();
        let others = pairs.iter_mut().filter(|pair| pair.is_none());
        for (pair, index) in others.zip(left) {
            *pair = Some(index);
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(section: &str, cell: (u32, u32), value: &str) -> OfCell {
        OfCell {
            section: section.into(),
            cell: Some(cell),
            answer: Answer {
                value: value.into(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn entries_that_say_something_else_are_kept() {
        let text = r#"{"answers": [
            {"section": "B", "cell": "C3", "value": "x", "by": "a", "at": "", "basis": "1", "page": 2, "more": [1]},
            {"section": "A", "cell": "C10", "not_found": true, "by": "", "at": "", "basis": ""},
            {"section": "A", "cell": "C9:D9"},
            7,
            {"section": "A", "cell": "C2", "page": "two"},
            {"section": "B", "cell": "C3", "value": "again"},
            {"section": "B", "value": "a hash", "by": "a", "at": "", "basis": "1"}
        ]}"#;
        let answers = Answers::read(text.as_bytes()).unwrap();
        let cells: Vec<_> = answers.of_cells.iter().map(|a| a.cell).collect();
        assert_eq!(cells, [Some((10, 3)), None, Some((3, 3))]);
        assert_eq!(answers.of_cells[2].answer.others["more"], json!([1]));
        assert_eq!(answers.others.len(), 4);
        let written = answers.write();
        assert_eq!(
            written["answers"][1],
            json!({"section": "B", "value": "a hash", "by": "a", "at": "", "basis": "1"})
        );
        assert_eq!(
            written["answers"][2],
            json!({"section": "B", "cell": "C3",
            "value": "x", "by": "a", "at": "", "basis": "1", "page": 2, "more": [1]})
        );
        assert_eq!(Answers::read(written.to_string().as_bytes()), Some(answers));
        for wrong in ["", "[]", "{}", r#"{"answers": 1}"#] {
            assert_eq!(Answers::read(wrong.as_bytes()), None);
        }
    }

    #[test]
    fn they_follow_a_text_that_somebody_changed() {
        let old = "::: table T\nName\nLaw ? Which?\n\n| a | x\n| b | y\n| c | z\n:::\n";
        let follow = |new: &str| {
            let mut answers = Answers::default();
            for (row, value) in [(2, "x"), (3, "y"), (4, "z")] {
                answers.of_cells.push(answer("T", (row, 2), value));
            }
            answers.follow(old, new);
            let of_cells = answers.of_cells.iter();
            let said = of_cells.map(|a| {
                let cell = a.cell.unwrap();
                format!("{}!{cell:?} {}", a.section, a.answer.value)
            });
            said.collect::<Vec<_>>().join(", ")
        };
        for (from, to, expected) in [
            (
                "| b | y\n",
                "| new | n\n| b | y\n",
                "T!(2, 2) x, T!(4, 2) y, T!(5, 2) z",
            ),
            ("| b | y\n", "", "T!(2, 2) x, T!(3, 2) z"),
            // The records are as many, so they are the same ones.
            (
                "| b | y\n",
                "| b | w\n",
                "T!(2, 2) x, T!(3, 2) y, T!(4, 2) z",
            ),
            ("| a | x\n| b | y\n", "| b | y\n", "T!(2, 2) y, T!(3, 2) z"),
            (
                "| b | y\n| c | z\n",
                "| c | z\n| b | y\n",
                "T!(2, 2) x, T!(3, 2) z, T!(4, 2) y",
            ),
            ("Law ?", "Which law ?", "T!(2, 2) x, T!(3, 2) y, T!(4, 2) z"),
            (
                "Name\n",
                "Id = 1\nName\n",
                "T!(2, 3) x, T!(3, 3) y, T!(4, 3) z",
            ),
            ("Law ? Which?\n\n| a | x\n| b | y\n| c | z\n", "\n| a\n", ""),
            (
                "table T",
                "table New",
                "New!(2, 2) x, New!(3, 2) y, New!(4, 2) z",
            ),
            // It cannot be read now, and maybe it can later.
            ("| c", "| 1 | 2 | c", "T!(2, 2) x, T!(3, 2) y, T!(4, 2) z"),
        ] {
            assert_eq!(follow(&old.replace(from, to)), expected, "{to}");
        }
    }

    #[test]
    fn what_was_found_goes_with_its_table() {
        let old = "::: table T\n? All, in [A]\nName\nLaw\n\n| a | x\n| b | y\n| c | z\n:::\n";
        let text = r#"{"answers": [], "found": [{"section": "T", "by": "a", "at": "", "basis": "1",
            "read": ["A"], "unread": [{"file": "A", "pages": [3, 9]}], "rows": [
            {"row": 2, "values": {"Name": "a", "Law": "x"}, "quote": "a x", "file": "A"},
            {"row": 3, "values": {"Name": "b"}, "quote": "b y", "file": "A", "confirmed": true,
             "now": {"values": {"Name": "bb"}, "quote": "bb y", "file": "A"}},
            {"row": 4, "values": {"Name": "c"}, "quote": "c z", "file": "A", "gone": true},
            {"values": {"Name": "d"}, "quote": "d", "file": "A", "left_out": true}]}]}"#;
        let answers = Answers::read(text.as_bytes()).unwrap();
        assert_eq!(
            answers.write(),
            serde_json::from_str::<Value>(text).unwrap()
        );
        let follow = |new: &str| {
            let mut answers = answers.clone();
            answers.follow(old, new);
            let found = &answers.found[0];
            let rows = found.rows.iter().map(|row| {
                let out = if row.left_out { " out" } else { "" };
                format!("{:?} {}{out}", row.row, row.find.quote)
            });
            format!("{}: {}", found.section, rows.collect::<Vec<_>>().join(", "))
        };
        let d = "None d out";
        assert_eq!(
            follow(&old.replace("| a | x\n", "").replace("table T", "table U")),
            format!("U: Some(2) b y, Some(3) c z, None a x out, {d}")
        );
        assert_eq!(
            follow(&old.replace("| b | y\n| c | z\n", "")),
            format!("T: Some(2) a x, None bb y out, {d}")
        );
        let mut renamed = answers.clone();
        renamed.follow(old, &old.replace("Name", "Who"));
        assert_eq!(renamed.found[0].rows[0].find.values["Who"], "a");
    }

    #[test]
    fn a_text_goes_with_its_report() {
        let note = "::: report Note\n? Who owes, from [T]?\n---\nAlder.\n:::\n";
        let entry = br#"{"answers": [{"section": "Note", "value": "a hash"}]}"#;
        for (new, expected) in [
            (note.replace("Alder", "Birch"), "Note"),
            (note.replace("report Note", "report Letter"), "Letter"),
            // It is not there now, and can come back.
            (String::new(), "Note"),
        ] {
            let mut answers = Answers::read(entry).unwrap();
            answers.follow(note, &new);
            assert_eq!(answers.of_cells[0].section, expected);
        }
    }
}
