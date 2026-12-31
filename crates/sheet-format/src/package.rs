use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use folio_format::{Fields, Lists, SETTINGS};
use folio_package::{
    Comment, CommentAnchor, Container, Entries, Entry, FileStamp, FolioDocument, PartKind,
    Publication, comment_id,
};
use publish::Publisher;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Answers, Cells, area::Area};

/// The sheets of a folio, or of a `.fsheet` file, which is one by itself. What
/// else the folio has is kept as it is.
#[derive(Clone, Debug, Default)]
pub struct Package {
    pub tabs: Vec<TabFile>,
    /// Pictures and the like, by their path under `assets/`. All the parts of a
    /// folio share them, so here one only adds.
    pub assets: Vec<(String, Arc<[u8]>)>,
    /// The results of each tab when it was saved, by its identity.
    pub results: BTreeMap<String, Arc<[u8]>>,
    /// The entries without those of the sheets.
    others: Entries,
    source: Option<Source>,
}

#[derive(Clone, Debug)]
enum Source {
    Container(Container),
    /// One tab in a file by itself.
    Tab(PathBuf, FileStamp, String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabFile {
    /// Which part of the folio it is, also after it gets another name. Empty
    /// until it is opened or saved.
    pub id: String,
    pub file: String,
    pub name: String,
    pub text: String,
    pub comments: Vec<Thread>,
    /// Where the answers in its tables come from. A `.fsheet` file has no place
    /// for them.
    pub answers: Answers,
}

/// The documents of a folio, which its sheets can read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Documents {
    /// In their order, since the numbers of the clauses go on in the next one.
    pub list: Vec<DocumentText>,
    pub fields: Fields,
    /// The records for their text that repeats, as far as somebody gave them.
    pub lists: Lists,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocumentText {
    pub file: String,
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    #[serde(flatten)]
    pub anchor: Anchor,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolved: bool,
    pub comments: Vec<Comment>,
}

/// What a comment is about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Anchor {
    /// Cells of a section, or records of a table by the rows it shows.
    Cells {
        section: String,
        #[serde(with = "cells")]
        cells: Cells,
    },
    /// Words in the text of the tab.
    Text { text: CommentAnchor },
}

mod cells {
    use super::*;
    pub fn serialize<S: serde::Serializer>(cells: &Cells, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(cells)
    }
    pub fn deserialize<'a, D: serde::Deserializer<'a>>(from: D) -> Result<Cells, D::Error> {
        let text = String::deserialize(from)?;
        Cells::parse(&text)
            .ok_or_else(|| serde::de::Error::custom(format!("`{text}` is not a range of cells")))
    }
}

#[derive(Serialize, Deserialize)]
struct Comments {
    threads: Vec<Thread>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

pub fn is_tab(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("fsheet"))
}

/// The pictures that lie on the cells.
impl folio_format::Resources for Package {
    fn asset(&self, path: &str) -> io::Result<Vec<u8>> {
        let own = self.assets.iter().find(|(own, _)| own == path);
        let (_, bytes) = own.ok_or(io::ErrorKind::NotFound)?;
        Ok(bytes.to_vec())
    }
}

impl Package {
    pub fn open(path: &Path) -> io::Result<Self> {
        if is_tab(path) {
            let path = dunce::canonicalize(path)?;
            let stamp = FileStamp::read(&path)?.ok_or(io::ErrorKind::NotFound)?;
            let text = String::from_utf8(fs::read(&path)?)
                .map_err(|_| invalid("the file is not text in UTF-8"))?;
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            return Ok(Self {
                tabs: vec![TabFile {
                    id: comment_id()?,
                    file: format!("{name}.fsheet"),
                    name: name.into(),
                    text: text.clone(),
                    ..Default::default()
                }],
                source: Some(Source::Tab(path, stamp, text)),
                ..Default::default()
            });
        }
        let container = Container::open(path)?;
        let entries = container.entries().clone();
        Self::of(container, &entries)
    }

    /// The sheets of a folio with these entries, which are not saved yet if they
    /// are other ones than the file has. They are then saved with the sheets.
    pub fn of(container: Container, entries: &Entries) -> io::Result<Self> {
        let mut package = Self::from_entries(entries)?;
        package.source = Some(Source::Container(container));
        Ok(package)
    }

    /// A folio in memory.
    pub fn from_bytes(bytes: &[u8]) -> io::Result<Self> {
        Self::from_entries(&Container::read(bytes)?)
    }

    /// The sheets among these entries.
    pub fn from_entries(entries: &Entries) -> io::Result<Self> {
        let mut others = entries.clone();
        let mut take = |path: &str| match others.remove(path) {
            Some(Entry::File(bytes)) => Ok(bytes),
            _ => Err(invalid(format!("`{path}` is missing from the file"))),
        };
        let text = |path: &str, bytes: &[u8]| {
            String::from_utf8(bytes.into())
                .map_err(|_| invalid(format!("`{path}` is not text in UTF-8")))
        };
        let mut names = HashSet::new();
        let mut tabs = Vec::new();
        let mut results = BTreeMap::new();
        for part in Container::parts(entries)? {
            if part.kind() != PartKind::Sheet {
                continue;
            }
            let id = part.id().to_owned();
            let (file, name) = (part.file().to_owned(), part.name().to_owned());
            if !names.insert(name.to_lowercase()) {
                return Err(invalid(format!("two sheets are called `{name}`")));
            }
            let comments = entry_of("comments", &id);
            let comments = match take(&comments) {
                Ok(bytes) => {
                    serde_json::from_slice::<Comments>(&bytes)
                        .map_err(|error| invalid(format!("`{comments}`: {error}")))?
                        .threads
                }
                Err(_) => Vec::new(),
            };
            // What cannot be read stays among the entries that are not ours.
            let answers = entry_of("answers", &id);
            let found = match entries.get(&answers) {
                Some(Entry::File(bytes)) => Answers::read(bytes),
                _ => None,
            };
            if found.is_some() {
                take(&answers)?;
            }
            if let Ok(bytes) = take(&entry_of("results", &id)) {
                results.insert(id.clone(), bytes);
            }
            tabs.push(TabFile {
                text: text(&file, &take(&file)?)?,
                id,
                file,
                name,
                comments,
                answers: found.unwrap_or_default(),
            });
        }
        let assets = others.iter().filter_map(|(path, entry)| match entry {
            Entry::File(bytes) if path.starts_with("assets/") => {
                Some((path.clone(), bytes.clone()))
            }
            _ => None,
        });
        let assets = assets.collect();
        Ok(Self {
            tabs,
            assets,
            results,
            others,
            source: None,
        })
    }

    /// These sheets beside the other entries of a folio.
    pub fn beside(others: &Entries, tabs: Vec<TabFile>) -> Self {
        Self {
            tabs,
            others: others.clone(),
            ..Self::default()
        }
    }

    /// Takes what was written to the folio since by who does not know its sheets.
    /// If they are other ones now, it changes nothing and gives the new package.
    pub fn refresh(&mut self) -> io::Result<Option<Self>> {
        let Some(Source::Container(old)) = &self.source else {
            return Ok(None);
        };
        if FileStamp::read(old.path())? == Some(old.stamp()) {
            return Ok(None);
        }
        let new = Container::open(old.path())?;
        let mut package = Self::from_entries(new.entries())?;
        let was = Self::from_entries(old.entries())?;
        package.source = Some(Source::Container(new));
        if package.tabs != was.tabs {
            return Ok(Some(package));
        }
        let is_known = |path: &str| {
            let known = was.assets.iter().chain(&package.assets);
            known.into_iter().any(|(known, _)| known == path)
        };
        let mut added = std::mem::take(&mut self.assets);
        added.retain(|(path, _)| !is_known(path));
        self.assets = package.assets;
        self.assets.extend(added);
        self.others = package.others;
        self.source = package.source;
        Ok(None)
    }

    /// New sheets get their identity.
    fn identify(&mut self) -> io::Result<()> {
        for tab in self.tabs.iter_mut().filter(|tab| tab.id.is_empty()) {
            tab.id = comment_id()?;
        }
        Ok(())
    }

    /// Everything that the folio has, with its sheets as they are now.
    pub fn entries(&self) -> io::Result<Entries> {
        let old = match &self.source {
            Some(Source::Container(container)) => Some(container.entries()),
            _ => None,
        };
        let mut entries = self.others.clone();
        // A JSON that says the same keeps its bytes.
        let mut insert = |path: &str, value: Value| {
            let kept = old.and_then(|old| match old.get(path)? {
                Entry::File(bytes) => Some(bytes),
                Entry::Directory => None,
            });
            match kept {
                Some(bytes) if serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v == value) => {
                    Container::insert(&mut entries, path, bytes)
                }
                _ => {
                    let mut bytes = serde_json::to_vec_pretty(&value).expect("plain values");
                    bytes.push(b'\n');
                    Container::insert(&mut entries, path, &bytes)
                }
            }
        };
        for tab in self.tabs.iter().filter(|tab| !tab.comments.is_empty()) {
            insert(
                &entry_of("comments", &tab.id),
                json!({ "threads": tab.comments }),
            )?;
        }
        for tab in self.tabs.iter().filter(|tab| !tab.answers.is_empty()) {
            insert(&entry_of("answers", &tab.id), tab.answers.write())?;
        }
        let listed = match self.others.contains_key("info.json") {
            true => Container::parts(&self.others)?,
            false => Vec::new(),
        };
        let parts = self.tabs.iter().map(|tab| {
            let listed = listed.iter().find(|part| part.id() == tab.id);
            let mut part = match listed {
                Some(part) => part.clone(),
                None => FolioDocument::part(tab.id.clone(), tab.file.clone())?,
            };
            if part.name() != tab.name {
                part.rename(&tab.name)?;
            }
            Ok(part)
        });
        let parts = parts.collect::<io::Result<Vec<_>>>()?;
        Container::put_parts(&mut entries, PartKind::Sheet, &parts)?;
        for tab in &self.tabs {
            Container::insert(&mut entries, &tab.file, tab.text.as_bytes())?;
            if let Some(results) = self.results.get(&tab.id) {
                Container::insert(&mut entries, &entry_of("results", &tab.id), results)?;
            }
        }
        for (path, bytes) in &self.assets {
            Container::insert(&mut entries, path, bytes)?;
        }
        Ok(entries)
    }

    /// The documents that the folio has beside its sheets. One that cannot be
    /// read is as one that is not there.
    pub fn documents(&self) -> Documents {
        let text = |path: &str| match self.others.get(path)? {
            Entry::File(bytes) => str::from_utf8(bytes).ok(),
            Entry::Directory => None,
        };
        let parts = Container::parts(&self.others).unwrap_or_default();
        let documents = parts.iter().filter(|p| p.kind() == PartKind::Document);
        let list = documents.filter_map(|part| {
            Some(DocumentText {
                file: part.file().into(),
                name: part.name().into(),
                text: text(part.file())?.into(),
            })
        });
        let fields = Container::fields(&self.others).ok();
        Documents {
            list: list.collect(),
            fields: fields.unwrap_or_default(),
            lists: Lists::new(),
        }
    }

    /// Gives documents to a folio that has none, so that a copy of its sheets
    /// can read them.
    pub fn add_documents(&mut self, documents: &Documents) -> io::Result<()> {
        if documents.list.is_empty() {
            return Ok(());
        }
        let parts = documents.list.iter().map(|document| {
            let mut part = FolioDocument::new(document.file.clone())?;
            if part.name() != document.name {
                part.rename(&document.name)?;
            }
            Ok(part)
        });
        let parts = parts.collect::<io::Result<Vec<_>>>()?;
        Container::put_parts(&mut self.others, PartKind::Document, &parts)?;
        for document in &documents.list {
            Container::insert(&mut self.others, &document.file, document.text.as_bytes())?;
        }
        Container::put_fields(&mut self.others, &documents.fields)
    }

    /// Gives fields to a folio, but for those that it has.
    pub fn add_fields(&mut self, fields: &Fields) -> io::Result<()> {
        if fields.of_files().next().is_none() {
            return Ok(());
        }
        // A new folio gets its settings when it is saved.
        let mut all = match self.others.contains_key(SETTINGS) {
            true => Container::fields(&self.others)?,
            false => Fields::default(),
        };
        all.add(fields);
        Container::put_fields(&mut self.others, &all)
    }

    /// Whether there is a sheet or a document in it.
    pub fn has_parts(&self) -> bool {
        !self.tabs.is_empty() || !self.others.is_empty()
    }

    /// Where it was opened or saved.
    pub fn path(&self) -> Option<&Path> {
        match self.source.as_ref()? {
            Source::Container(container) => Some(container.path()),
            Source::Tab(path, ..) => Some(path),
        }
    }

    pub fn stamp(&self) -> Option<FileStamp> {
        match self.source.as_ref()? {
            Source::Container(container) => Some(container.stamp()),
            Source::Tab(_, stamp, _) => Some(*stamp),
        }
    }

    /// Whether a `.fsheet` file can hold all of it.
    pub fn fits_a_tab(&self) -> bool {
        only_tab(&self.tabs).is_ok_and(|tab| tab.answers.is_empty())
    }

    /// Writes it where it was opened. Nothing is written if nothing changed.
    pub fn save(&mut self, publisher: Publisher<'_>) -> io::Result<Option<Publication>> {
        self.identify()?;
        let entries = match &self.source {
            Some(Source::Container(_)) => self.entries()?,
            _ => Entries::new(),
        };
        match self.source.as_mut().ok_or(io::ErrorKind::NotFound)? {
            Source::Container(container) => container.save(entries, publisher),
            Source::Tab(path, stamp, saved) => {
                let tab = only_tab(&self.tabs)?;
                if tab.text == *saved && FileStamp::read(path)? == Some(*stamp) {
                    return Ok(None);
                }
                let publication = folio_package::publish_file_checked(
                    path,
                    tab.text.as_bytes(),
                    Some(*stamp),
                    publisher,
                )?;
                *stamp = publication.stamp;
                *saved = tab.text.clone();
                Ok(Some(publication))
            }
        }
    }

    /// Writes it to another file, which becomes its own. It replaces a file
    /// that is there only if `replace` says so.
    pub fn save_as(
        &mut self,
        path: &Path,
        replace: bool,
        publisher: Publisher<'_>,
    ) -> io::Result<Publication> {
        let stamp = if replace {
            FileStamp::read(path)?
        } else {
            None
        };
        let publication = if is_tab(path) {
            let tab = only_tab(&self.tabs)?;
            folio_package::publish_file_checked(path, tab.text.as_bytes(), stamp, publisher)?
        } else {
            self.identify()?;
            Container::write(path, &self.entries()?, stamp, publisher)?
        };
        self.source = Some(if is_tab(path) {
            Source::Tab(
                dunce::canonicalize(path)?,
                publication.stamp,
                self.tabs[0].text.clone(),
            )
        } else {
            Source::Container(Container::open(path)?)
        });
        Ok(publication)
    }

    /// A file name for a new tab with this name, that no other has.
    pub fn file_for(name: &str, taken: &[TabFile]) -> String {
        let clean: String = name
            .chars()
            .map(|c| {
                if c.is_control() || "<>:\"/|?*\\".contains(c) {
                    '-'
                } else {
                    c
                }
            })
            .take(60)
            .collect();
        let clean = clean.trim_matches([' ', '.']);
        let clean = if clean.is_empty() { "Sheet" } else { clean };
        let free = |stem: &str| {
            let file = format!("{stem}.fsheet");
            // The rules of names are the container's.
            Container::insert(&mut Entries::new(), &file, b"").is_ok()
                && taken
                    .iter()
                    .all(|tab| tab.file.to_lowercase() != file.to_lowercase())
        };
        if free(clean) {
            return format!("{clean}.fsheet");
        }
        (2..)
            .map(|n| format!("{clean} {n}"))
            .find(|stem| free(stem))
            .map_or_else(|| unreachable!(), |stem| format!("{stem}.fsheet"))
    }
}

/// The tab of a `.fsheet` file, which has a place for nothing else.
fn only_tab(tabs: &[TabFile]) -> io::Result<&TabFile> {
    match tabs {
        [tab] if tab.comments.is_empty() => Ok(tab),
        [_] => Err(invalid(
            "a `.fsheet` file has no comments: save it as `.folio`",
        )),
        _ => Err(invalid(
            "a `.fsheet` file has one sheet: save it as `.folio`",
        )),
    }
}

fn entry_of(folder: &str, id: &str) -> String {
    format!("{folder}/{id}.json")
}

impl Anchor {
    pub fn cells(section: &str, area: Area, rows: u32, columns: u32) -> Option<Self> {
        Some(Anchor::Cells {
            section: section.into(),
            cells: area.within(rows, columns)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(name: &str, text: &str) -> TabFile {
        TabFile {
            file: format!("{name}.fsheet"),
            name: name.into(),
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_file_is_saved_and_opened() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Model.folio");
        let mut package = Package {
            tabs: vec![tab("Model", "a\n"), tab("Terms", "")],
            ..Default::default()
        };
        package.tabs[1].name = "Terms: all".into();
        package.tabs[0].comments.push(Thread {
            id: folio_package::comment_id().unwrap(),
            anchor: Anchor::Cells {
                section: "Sellers".into(),
                cells: Cells::parse("B2:C4").unwrap(),
            },
            resolved: false,
            comments: vec![Comment::new("Ana".into(), "Why?".into()).unwrap()],
        });
        package
            .assets
            .push(("assets/logo.png".into(), (*b"png").into()));
        package
            .save_as(&path, false, Publisher::default())
            .unwrap()
            .finish()
            .unwrap();
        assert!(package.save_as(&path, false, Publisher::default()).is_err());

        let mut opened = Package::open(&path).unwrap();
        assert_eq!(opened.tabs, package.tabs);
        assert_eq!(opened.assets, package.assets);
        let bytes = fs::read(&path).unwrap();
        assert!(opened.save(Publisher::default()).unwrap().is_none());
        assert_eq!(fs::read(&path).unwrap(), bytes);

        opened.tabs[0].text = "b".into();
        assert!(opened.save(Publisher::default()).unwrap().is_some());
        assert_eq!(Package::open(&path).unwrap().tabs[0].text, "b");
        // Another program wrote it since.
        package.tabs[0].text = "c".into();
        assert!(package.save(Publisher::default()).is_err());
    }

    #[test]
    fn what_is_not_ours_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Model.folio");
        let mut entries = Entries::new();
        let info = br#"{"other":1,"com.synckhub.folio":{"version":1,"parts":[
            {"id":"00000000000000000000000000000001","file":"text.fdoc","cover":"middle"},
            {"id":"00000000000000000000000000000002","file":"A.fsheet","tone":"dark"},
            {"id":"00000000000000000000000000000003","file":"Board.fslides"}],"more":2}}"#;
        for (name, bytes) in [
            ("info.json", &info[..]),
            ("settings.json", b"{ }"),
            ("text.fdoc", b"The price\n"),
            ("A.fsheet", b"x"),
            ("Board.fslides", b"\xff"),
            ("comments/00000000000000000000000000000003.json", b"theirs"),
            ("notes/b.txt", b"y"),
        ] {
            Container::insert(&mut entries, name, bytes).unwrap();
        }
        Container::write(&path, &entries, None, Publisher::default())
            .unwrap()
            .finish()
            .unwrap();
        let mut package = Package::open(&path).unwrap();
        assert!(package.save(Publisher::default()).unwrap().is_none());
        package.tabs.push(tab("B", "z"));
        package.save(Publisher::default()).unwrap();
        let container = Container::open(&path).unwrap();
        for (name, entry) in &entries {
            assert!(name == "info.json" || container.entries().get(name) == Some(entry));
        }
        let Entry::File(info) = &container.entries()["info.json"] else {
            panic!()
        };
        let info: Value = serde_json::from_slice(info).unwrap();
        let ours = &info["com.synckhub.folio"];
        assert_eq!((&info["other"], &ours["more"]), (&json!(1), &json!(2)));
        let parts = ours["parts"].as_array().unwrap();
        let files: Vec<_> = parts.iter().map(|part| &part["file"]).collect();
        assert_eq!(
            files,
            ["text.fdoc", "A.fsheet", "B.fsheet", "Board.fslides"]
        );
        assert_eq!(
            (&parts[0]["cover"], &parts[1]["tone"]),
            (&json!("middle"), &json!("dark"))
        );
    }

    #[test]
    fn sheets_and_documents_are_saved_in_turns() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Deal.folio");
        folio_package::Folio::create(&path, "One").unwrap();
        let mut package = Package::open(&path).unwrap();
        assert!(package.tabs.is_empty());
        package.tabs = vec![tab("Model", "a")];
        package.save(Publisher::default()).unwrap();
        let mut folio = folio_package::Folio::open(&path).unwrap();

        // The text of the sheet is not saved yet when the document is.
        package.tabs[0].text = "b".into();
        folio.write_main_text(b"Two").unwrap();
        assert!(package.save(Publisher::default()).is_err());
        assert!(package.refresh().unwrap().is_none());
        package.save(Publisher::default()).unwrap();
        let folio = folio_package::Folio::open(&path).unwrap();
        assert_eq!(folio.main_text().unwrap(), "Two");
        let mut other = Package::open(&path).unwrap();
        assert_eq!(other.tabs[0].text, "b");

        other.tabs[0].text = "c".into();
        other.save(Publisher::default()).unwrap();
        let theirs = package.refresh().unwrap().unwrap();
        assert_eq!(
            (theirs.tabs[0].text.as_str(), package.tabs[0].text.as_str()),
            ("c", "b")
        );
    }

    #[test]
    fn answers_are_beside_the_text() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Model.folio");
        let mut package = Package {
            tabs: vec![tab("A", "a"), tab("B", "b")],
            ..Default::default()
        };
        let answers =
            br#"{"answers": [{"section": "T", "cell": "B2", "value": "4", "more": 1}, 5]}"#;
        package.tabs[0].answers = Answers::read(answers).unwrap();
        let save = |package: &mut Package| {
            package.save_as(&path, true, Publisher::default()).unwrap();
        };
        save(&mut package);
        let mut opened = Package::open(&path).unwrap();
        assert_eq!(opened.tabs, package.tabs);
        assert!(opened.save(Publisher::default()).unwrap().is_none());
        // What is not a list of answers stops nothing, and stays.
        let mut entries = opened.entries().unwrap();
        let answers = entry_of("answers", &opened.tabs[1].id);
        Container::insert(&mut entries, &answers, b"broken").unwrap();
        let mut package = Package::from_entries(&entries).unwrap();
        assert!(package.tabs[1].answers.is_empty());
        save(&mut package);
        let container = Container::open(&path).unwrap();
        let broken = Entry::File((*b"broken").into());
        assert_eq!(container.entries()[&answers], broken);
        // A sheet by itself is saved without them.
        package.tabs.pop();
        let alone = folder.path().join("A.fsheet");
        package
            .save_as(&alone, false, Publisher::default())
            .unwrap();
        assert_eq!(fs::read(&alone).unwrap(), b"a");
        assert!(!package.fits_a_tab());
    }

    #[test]
    fn a_tab_by_itself_is_a_text_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Budget.fsheet");
        fs::write(&path, "hello\r\n").unwrap();
        let mut package = Package::open(&path).unwrap();
        assert_eq!(package.tabs[0].name, "Budget");
        package.tabs[0].text += "more";
        package.save(Publisher::default()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"hello\r\nmore");
        // It has no place for comments or for another tab, and says so.
        package.tabs[0].comments.push(Thread {
            id: "a".into(),
            anchor: Anchor::Cells {
                section: "A".into(),
                cells: Cells::cell(1, 1),
            },
            resolved: false,
            comments: vec![Comment::new("Ana".into(), "Why?".into()).unwrap()],
        });
        assert!(!package.fits_a_tab());
        assert!(package.save(Publisher::default()).is_err());
        package.tabs[0].comments.clear();
        package.tabs.push(tab("Second", ""));
        assert!(package.save(Publisher::default()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"hello\r\nmore");
    }

    #[test]
    fn names_make_files() {
        let taken = [tab("Terms", ""), tab("Terms 2", "")];
        assert_eq!(Package::file_for("terms", &taken), "terms 3.fsheet");
        assert_eq!(
            Package::file_for("P&L: 2026/27", &[]),
            "P&L- 2026-27.fsheet"
        );
        assert_eq!(Package::file_for("...", &[]), "Sheet.fsheet");
        assert_eq!(Package::file_for("CON", &[]), "CON 2.fsheet");
    }
}
