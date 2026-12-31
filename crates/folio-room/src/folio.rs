//! A folio in a room: everything that it has, each part as what it is, and what people do to it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    sync::Arc,
};

use crop::Rope;
use folio_format::{Fields, SETTINGS, commands::Edit, edits::relocate};
use folio_package::{Author, ChangeAuthors, Container, Entries, Entry, FolioDocument, PartKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sheet_core::Book;
use sheet_format::{Package, TabFile};
use sheet_links::links;
use slide_format::{Deck, DeckChange, Identities};

use crate::{
    At, Place, assets,
    json::{Json, JsonChange},
    sheets::{self, SheetChange, SheetState},
    text::{between, edited, fits, over},
    threads::{self, Threads, ThreadsChange},
};

pub(crate) const INFO: &str = "info.json";
/// How large a folio can be, and how many parts it can have: a package has these limits too.
pub(crate) const MAX_SIZE: u64 = 240 << 20;
pub(crate) const MAX_PARTS: usize = 1000;
/// The same with the sheets, whose size is known only once they are written.
const MAX_PACKAGE: u64 = 256 << 20;
/// What one text can have, as in a package.
const MAX_TEXT: usize = 128 << 20;
/// The same for a file.
const MAX_FILE: u64 = 128 << 20;
/// How deep an entry that is JSON can be, for who reads it.
const MAX_DEPTH: usize = 64;
/// The version of a folio that its changes are shown against, and who made each.
pub(crate) const TRACKED: &str = "tracked/";
const AUTHORS: &str = "tracked/authors.json";
pub(crate) const TRACKED_INFO: &str = "tracked/info.json";
pub(crate) const RESULTS: &str = "results/";
const COMMENTS: &str = "comments/";

/// The contents of a file that a text cannot say, by its SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Blob {
    pub hash: String,
    pub size: u64,
}

impl Blob {
    pub fn of(bytes: &[u8]) -> Self {
        Self {
            hash: format!("{:x}", Sha256::digest(bytes)),
            size: bytes.len() as u64,
        }
    }

    /// Whether it can be that of a file, whoever says so. Its hash names a file here.
    pub fn is_valid(&self) -> bool {
        let is_digit = |digit: u8| matches!(digit, b'0'..=b'9' | b'a'..=b'f');
        self.hash.len() == 64 && self.hash.bytes().all(is_digit) && self.size <= MAX_FILE
    }
}

/// A state of a folio. A copy costs little, so one is kept for every change that somebody may
/// still build on.
#[derive(Clone, Debug)]
pub struct State {
    /// The entries that are JSON and that several people can change: the list of parts, the
    /// fields, and those of the version that changes are shown against.
    pub(crate) jsons: BTreeMap<String, Json>,
    /// The documents by their identity, and those of the earlier version after `tracked/`.
    pub(crate) texts: BTreeMap<String, Rope>,
    pub(crate) decks: BTreeMap<String, Arc<Deck>>,
    /// The comments of documents and presentations by the identity of these.
    pub(crate) threads: BTreeMap<String, Threads>,
    /// Who made each change since the earlier version. It follows from the changes, and the
    /// times in it can differ a little, so nobody sends or compares it.
    pub(crate) authors: BTreeMap<String, Arc<ChangeAuthors>>,
    /// Every other entry by its name.
    pub(crate) blobs: BTreeMap<String, Blob>,
    pub(crate) sheets: SheetState,
}

/// What one person did in a folio, against the state that it was made in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub jsons: BTreeMap<String, JsonChange>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, TextChange>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub decks: BTreeMap<String, PartOfDeck>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub threads: BTreeMap<String, ThreadsChange>,
    /// `None` for an entry that is gone.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub blobs: BTreeMap<String, Option<Blob>>,
    #[serde(skip_serializing_if = "SheetChange::is_empty")]
    pub sheets: SheetChange,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextChange {
    New(String),
    Edit(Vec<Edit>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartOfDeck {
    New(String, Identities),
    Change(DeckChange),
}

/// What somebody typed since a state, by the key of each text. From two texts alone nobody can
/// tell which of two equal words is new.
pub(crate) type Typed = BTreeMap<String, Vec<Edit>>;

/// All that an app needs to begin in a room, without the bytes of pictures and the like.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Copy {
    pub entries: BTreeMap<String, String>,
    pub blobs: BTreeMap<String, Blob>,
    /// The identities of what is in each presentation.
    pub decks: BTreeMap<String, Identities>,
}

/// A number for each part of a state, the same for everybody who has the same.
pub type Checks = BTreeMap<String, String>;

pub struct Folio {
    pub(crate) state: State,
    pub(crate) book: Book,
    /// The sheets as they were opened, with the entries that they had.
    opened: Opened,
    pub(crate) bytes: HashMap<String, Arc<[u8]>>,
    site: u32,
    /// Who makes the changes that come.
    author: Option<Author>,
}

/// The entries of the sheets, which stay as they are while nobody changes a sheet.
#[derive(Clone, Default)]
struct Opened {
    tabs: Vec<TabFile>,
    entries: Entries,
}

pub(crate) fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) fn case_key(name: &str) -> String {
    name.to_lowercase().to_uppercase()
}

fn tracked(id: &str) -> String {
    format!("{TRACKED}{id}")
}

fn parts_in(json: Option<&Json>) -> Vec<FolioDocument> {
    let list = json.map(|json| json.value()["com.synckhub.folio"]["parts"].clone());
    list.and_then(|list| serde_json::from_value(list).ok())
        .unwrap_or_default()
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.jsons.is_empty()
            && self.texts.is_empty()
            && self.decks.is_empty()
            && self.threads.is_empty()
            && self.blobs.is_empty()
            && self.sheets.is_empty()
    }

    /// The files that it needs beside what it says.
    pub fn blobs(&self) -> impl Iterator<Item = &Blob> {
        self.blobs.values().flatten()
    }

    /// The names of the files that come, change or go.
    pub(crate) fn files(&self) -> impl Iterator<Item = &String> {
        self.blobs.keys()
    }

    /// What it does to the fields.
    pub fn has_fields(&self) -> bool {
        self.jsons.keys().any(|name| Fields::is_entry(name))
    }

    /// The same done to other fields, such as those that undo brings back.
    pub fn follow_fields(&self, fields: &Fields) -> Option<Fields> {
        let follow = || Json::follow_fields(fields, &self.jsons);
        self.has_fields().then(follow).flatten()
    }

    /// Whether it changes more of the package than what is in its parts: the list of them, a
    /// picture, or the version that changes are shown against.
    pub fn is_of_package(&self) -> bool {
        let is_new = |change: &TextChange| matches!(change, TextChange::New(_));
        !self.jsons.is_empty()
            || !self.blobs.is_empty()
            || self
                .texts
                .iter()
                .any(|(key, one)| key.starts_with(TRACKED) || is_new(one))
            || self
                .decks
                .values()
                .any(|one| matches!(one, PartOfDeck::New(..)))
    }

    /// Whether it does nothing but comment.
    pub fn is_comments(&self) -> bool {
        let only = Self {
            threads: self.threads.clone(),
            sheets: self.sheets.only_comments(),
            ..Self::default()
        };
        only == *self
    }

    /// Whether it only edits documents that are there, and comments.
    pub fn is_suggestions(&self) -> bool {
        let is_live = |(key, change): (&String, &TextChange)| {
            !key.starts_with(TRACKED) && matches!(change, TextChange::Edit(_))
        };
        let rest = Self {
            texts: BTreeMap::new(),
            ..self.clone()
        };
        self.texts.iter().all(is_live) && rest.is_comments()
    }
}

/// Whether the name in the folder of the earlier version is one whose members are known.
fn is_json_of_folio(name: &str) -> bool {
    name.ends_with(".json") && !name.contains('/') || Fields::is_entry(name)
}

impl State {
    /// What the folio lists, in its order.
    pub fn parts(&self) -> Vec<FolioDocument> {
        parts_in(self.jsons.get(INFO))
    }

    pub fn text(&self, id: &str) -> Option<String> {
        self.texts.get(id).map(Rope::to_string)
    }

    pub fn deck(&self, id: &str) -> Option<&Arc<Deck>> {
        self.decks.get(id)
    }

    pub(crate) fn decks(&self) -> impl Iterator<Item = (&String, &Arc<Deck>)> {
        self.decks.iter()
    }

    pub fn fields(&self) -> Fields {
        let files = self.jsons.iter();
        let files = files.map(|(name, json)| (name.as_str(), &**json.bytes()));
        Fields::from_entries(files).unwrap_or_default()
    }

    pub(crate) fn json(&self, name: &str) -> Option<&Json> {
        self.jsons.get(name)
    }

    /// The other files of the folio by their name.
    pub fn blobs(&self) -> &BTreeMap<String, Blob> {
        &self.blobs
    }

    /// Who made each change in a document since its earlier version.
    pub fn authors(&self, id: &str) -> Option<&Arc<ChangeAuthors>> {
        self.authors.get(id)
    }

    /// The earlier version of a document, which is empty for one that is new since then.
    fn earlier(&self, id: &str) -> Option<String> {
        self.jsons.contains_key(TRACKED_INFO).then(|| {
            let text = self.texts.get(&tracked(id));
            text.map_or_else(String::new, Rope::to_string)
        })
    }

    pub fn threads(&self, id: &str) -> Threads {
        self.threads.get(id).cloned().unwrap_or_default()
    }

    /// Whether the change can be made against this state, whoever it comes from. What it is
    /// about can be gone in a later state, but not in this one, and it must make sense.
    pub fn fits(&self, change: &Change) -> bool {
        let is_known = |name: &str| {
            let inner = name.strip_prefix(TRACKED);
            name == INFO || Fields::is_entry(name) || inner.is_some_and(is_json_of_folio)
        };
        let stays = |name: &str, change: &JsonChange| {
            *change != JsonChange::Gone || ![INFO, SETTINGS].contains(&name)
        };
        change.jsons.iter().all(|(name, change)| {
            is_known(name) && stays(name, change) && change.depth() <= MAX_DEPTH
        }) && change.texts.iter().all(|(key, change)| match change {
            TextChange::New(_) => true,
            TextChange::Edit(edits) => {
                let text = self.texts.get(key);
                text.is_some_and(|text| fits(text, edits))
            }
        })
    }

    /// Whether a place of an app can be in this state.
    pub(crate) fn has(&self, place: &Place) -> bool {
        match (&place.at, self.texts.get(&place.part)) {
            (Some(At::Text(selections)), Some(text)) => {
                let is_there = |at: usize| at <= text.byte_len() && text.is_char_boundary(at);
                let mut selections = selections.iter();
                selections.all(|(from, to)| is_there(*from) && is_there(*to))
            }
            (Some(At::Text(_)), None) => false,
            _ => true,
        }
    }

    /// What each text that belongs to no sheet is of: its key, and its file in the package.
    fn text_files(&self) -> Vec<(String, String)> {
        let of = |parts: Vec<FolioDocument>, prefix: &str| {
            let documents = parts.into_iter();
            let documents = documents.filter(|part| part.kind() == PartKind::Document);
            let files = documents.map(|part| {
                let (id, file) = (part.id(), part.file());
                (format!("{prefix}{id}"), format!("{prefix}{file}"))
            });
            files.collect::<Vec<_>>()
        };
        let mut files = of(self.parts(), "");
        files.extend(of(parts_in(self.jsons.get(TRACKED_INFO)), TRACKED));
        files
    }

    /// The names of all the entries that it is written in, but those of sheets.
    fn names(&self) -> BTreeSet<String> {
        let parts = self.parts().into_iter().map(|part| part.file().to_owned());
        let names = self.jsons.keys().chain(self.blobs.keys()).cloned();
        names.chain(parts).map(|name| case_key(&name)).collect()
    }

    /// The words that the comments of a part are about.
    pub(crate) fn words(&self, id: &str) -> Option<String> {
        self.text(id)
            .or_else(|| self.decks.get(id).map(|deck| deck.text()))
    }
}

impl Folio {
    /// Reads a folio that is as its file has it.
    pub fn open(entries: &Entries) -> io::Result<Self> {
        let book = Book::new();
        let mut folio = Self {
            state: State {
                jsons: BTreeMap::new(),
                texts: BTreeMap::new(),
                decks: BTreeMap::new(),
                threads: BTreeMap::new(),
                authors: BTreeMap::new(),
                blobs: BTreeMap::new(),
                sheets: book.now(),
            },
            book,
            opened: Opened::default(),
            bytes: HashMap::new(),
            site: 0,
            author: None,
        };
        folio.read(entries, &BTreeMap::new())?;
        Ok(folio)
    }

    /// Makes it say what these entries say. What was there already stays the same thing.
    fn read(
        &mut self,
        entries: &Entries,
        identities: &BTreeMap<String, Identities>,
    ) -> io::Result<()> {
        let mut left = entries.clone();
        left.retain(|_, entry| matches!(entry, Entry::File(_)));
        let mut take = |name: &str| match left.remove(name) {
            Some(Entry::File(bytes)) => Some(bytes),
            _ => None,
        };
        let text = |name: &str, bytes: Option<Arc<[u8]>>| {
            let bytes = bytes.ok_or_else(|| invalid(format!("`{name}` is missing")))?;
            let text = String::from_utf8(bytes.to_vec());
            text.map_err(|_| invalid(format!("`{name}` is not text in UTF-8")))
        };
        let mut state = State {
            jsons: BTreeMap::new(),
            texts: BTreeMap::new(),
            decks: BTreeMap::new(),
            threads: BTreeMap::new(),
            authors: BTreeMap::new(),
            blobs: BTreeMap::new(),
            sheets: self.book.now(),
        };
        let parts = Container::parts(entries)?;
        let files = entries.keys().map(String::as_str);
        let files = files.filter(|name| Fields::is_entry(name) && *name != SETTINGS);
        for name in [INFO, SETTINGS].into_iter().chain(files) {
            let bytes = take(name).ok_or_else(|| invalid(format!("`{name}` is missing")))?;
            let json = Json::read(&bytes).ok_or_else(|| invalid(format!("`{name}` is broken")))?;
            state.jsons.insert(name.into(), json);
        }
        let mut sheets = Entries::new();
        for part in &parts {
            let id = part.id().to_owned();
            match part.kind() {
                PartKind::Document => {
                    let text = text(part.file(), take(part.file()))?;
                    state.texts.insert(id.clone(), Rope::from(text));
                }
                PartKind::Slides => {
                    let text = text(part.file(), take(part.file()))?;
                    let old = self.state.decks.get(&id);
                    let known = identities.get(&id);
                    let known = known.and_then(|known| Deck::with_identities(&text, known));
                    let deck = match (known, old) {
                        (Some(mut deck), _) => {
                            deck.set_site(self.site);
                            deck
                        }
                        (None, Some(old)) if old.text() == text => (**old).clone(),
                        (None, old) => {
                            let mut deck = Deck::parse(&text);
                            match old {
                                Some(old) => deck.keep_ids(old),
                                None => deck.set_site(self.site),
                            }
                            deck
                        }
                    };
                    state.decks.insert(id.clone(), Arc::new(deck));
                }
                PartKind::Sheet => {
                    let own = ["comments", "answers", "results"];
                    let own = own.map(|folder| format!("{folder}/{id}.json"));
                    for name in [part.file().to_owned()].iter().chain(&own) {
                        if let Some(bytes) = take(name) {
                            sheets.insert(name.clone(), Entry::File(bytes));
                        }
                    }
                    continue;
                }
                PartKind::Other => continue,
            }
            let threads = Container::comments(entries, part)?;
            take(&format!("{COMMENTS}{id}.json"));
            if !threads.is_empty() {
                state.threads.insert(id, Arc::new(threads));
            }
        }
        // The earlier version. If it cannot be read it is only kept.
        let info = entries.get(TRACKED_INFO).and_then(|entry| match entry {
            Entry::File(bytes) => Json::read(bytes),
            Entry::Directory => None,
        });
        if let Some(info) = info {
            let authors = Container::change_authors(entries).into_iter();
            state.authors = authors.map(|(id, one)| (id, Arc::new(one))).collect();
            take(AUTHORS);
            for part in parts_in(Some(&info)) {
                let file = format!("{TRACKED}{}", part.file());
                if part.kind() == PartKind::Document
                    && let Some(bytes) = take(&file)
                {
                    let rope = Rope::from(text(&file, Some(bytes))?);
                    state.texts.insert(tracked(part.id()), rope);
                }
            }
            let is_own = |name: &&String| name.strip_prefix(TRACKED).is_some_and(is_json_of_folio);
            let names: Vec<String> = left.keys().filter(is_own).cloned().collect();
            for name in names {
                if let Some(Entry::File(bytes)) = left.get(&name)
                    && let Some(json) = Json::read(bytes)
                {
                    state.jsons.insert(name.clone(), json);
                    left.remove(&name);
                }
            }
        }
        // Results are worked out again.
        left.retain(|name, _| !name.starts_with(RESULTS));
        for (name, entry) in left {
            if let Entry::File(bytes) = entry {
                state.blobs.insert(name, self.add_bytes(bytes));
            }
        }
        // The sheets last: nothing after them can fail.
        let mut with_sheets = sheets.clone();
        for name in [INFO, SETTINGS] {
            with_sheets.insert(name.into(), entries[name].clone());
        }
        let package = Package::from_entries(&with_sheets)?;
        links::give_fields(&mut self.book, state.fields());
        self.set_tabs(&package.tabs);
        state.sheets = self.book.now();
        self.opened = Opened {
            tabs: self.book.files().map_err(invalid)?,
            entries: sheets,
        };
        self.state = state;
        Ok(())
    }

    fn set_tabs(&mut self, tabs: &[TabFile]) {
        // Any text can be read: what is no section is shown as it is.
        _ = self.book.follow_files(tabs.to_vec());
    }

    /// Each person in a room has a number that nobody else ever had there.
    pub fn set_site(&mut self, site: u32) {
        self.site = site;
        for deck in self.state.decks.values_mut() {
            Arc::make_mut(deck).set_site(site);
        }
    }

    /// Who makes the changes from now on.
    pub fn set_author(&mut self, author: Option<Author>) {
        self.author = author;
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn book(&self) -> &Book {
        &self.book
    }

    /// The sheets, for a window that opens them.
    pub fn tabs(&mut self) -> io::Result<Vec<TabFile>> {
        self.book.files().map_err(invalid)
    }

    pub(crate) fn book_mut(&mut self) -> &mut Book {
        &mut self.book
    }

    pub fn is_tracked(&self) -> bool {
        self.state.jsons.contains_key(TRACKED_INFO)
    }

    /// What makes the changes of the documents tracked from now on.
    pub fn begin_tracking(&mut self, label: &str) -> io::Result<Change> {
        let mut entries = self.entries(false)?;
        Container::begin_tracking(&mut entries, label)?;
        let before = self.state.clone();
        let taken = self.take_entries(&entries);
        let change = self.difference(&before, &Typed::new());
        self.go_back_to(&before);
        taken.map(|()| change)
    }

    pub fn go_back_to(&mut self, state: &State) {
        if self.state.jsons != state.jsons {
            links::give_fields(&mut self.book, state.fields());
        }
        self.state = state.clone();
        self.book.go_back_to(&state.sheets);
    }

    // Files -----------------------------------------------------------------------

    pub fn add_bytes(&mut self, bytes: Arc<[u8]>) -> Blob {
        let blob = Blob::of(&bytes);
        self.bytes.entry(blob.hash.clone()).or_insert(bytes);
        blob
    }

    pub fn bytes(&self, hash: &str) -> Option<&Arc<[u8]>> {
        self.bytes.get(hash)
    }

    /// The files that another folio has.
    pub fn take_bytes_of(&mut self, other: Self) {
        self.bytes.extend(other.bytes);
    }

    /// Lets a file go that nothing in the folio is now.
    pub fn forget_bytes(&mut self, hash: &str) -> bool {
        let mut blobs = self.state.blobs.values();
        let is_loose = blobs.all(|blob| blob.hash != hash);
        is_loose && self.bytes.remove(hash).is_some()
    }

    /// Whether something in the folio is this file, also if it is not here yet.
    pub fn has_file(&self, hash: &str) -> bool {
        self.state.blobs.values().any(|blob| blob.hash == hash)
    }

    /// The files of the folio that are not here yet.
    pub fn missing(&self) -> Vec<Blob> {
        let blobs = self.state.blobs.values();
        let missing = blobs.filter(|blob| !self.bytes.contains_key(&blob.hash));
        missing.cloned().collect()
    }

    /// The entries of the package. Files that are not here yet are left out. The results of the
    /// sheets are in it only if `with_results` says so.
    pub fn entries(&mut self, with_results: bool) -> io::Result<Entries> {
        let mut entries = self.entries_without_files(with_results)?;
        for (name, blob) in &self.state.blobs {
            if let Some(bytes) = self.bytes.get(&blob.hash) {
                entries.insert(name.clone(), Entry::File(bytes.clone()));
            }
        }
        Ok(entries)
    }

    /// The entries that the parts of the folio say, and not those that are only files.
    fn entries_without_files(&mut self, with_results: bool) -> io::Result<Entries> {
        let state = &self.state;
        let mut entries = Entries::new();
        let mut insert = |name: &str, bytes: Arc<[u8]>| {
            entries.insert(name.to_owned(), Entry::File(bytes));
        };
        for (name, json) in &state.jsons {
            insert(name, json.bytes().clone());
        }
        for (key, file) in state.text_files() {
            if let Some(rope) = state.texts.get(&key) {
                insert(&file, rope.to_string().into_bytes().into());
            }
        }
        let parts = state.parts();
        for part in &parts {
            if let Some(deck) = state.decks.get(part.id()) {
                insert(part.file(), deck.text().into_bytes().into());
            }
        }
        let authors = state.authors.iter();
        let authors = authors.map(|(id, one)| (id.as_str(), &**one));
        Container::put_change_authors(&mut entries, authors)?;
        for part in &parts {
            if let Some(threads) = state.threads.get(part.id()) {
                Container::put_comments(&mut entries, part, threads)?;
            }
        }
        let tabs = self.book.files().map_err(invalid)?;
        if tabs == self.opened.tabs {
            let opened = self.opened.entries.iter();
            let opened = opened.filter(|(name, _)| with_results || !name.starts_with(RESULTS));
            entries.extend(opened.map(|(name, entry)| (name.clone(), entry.clone())));
            return Ok(entries);
        }
        let mut package = Package::beside(&entries, tabs);
        if with_results {
            self.book.put_in(&mut package).map_err(invalid)?;
        }
        package.entries()
    }

    /// What an app needs to begin.
    pub fn copy(&mut self) -> io::Result<Copy> {
        let entries = self.entries_without_files(false)?;
        let texts = entries.into_iter().filter_map(|(name, entry)| match entry {
            Entry::File(bytes) => Some((name, String::from_utf8_lossy(&bytes).into_owned())),
            Entry::Directory => None,
        });
        let decks = self.state.decks.iter();
        Ok(Copy {
            entries: texts.collect(),
            blobs: self.state.blobs.clone(),
            decks: decks
                .map(|(id, deck)| (id.clone(), deck.identities()))
                .collect(),
        })
    }

    /// Makes it say what the copy says.
    pub fn take_copy(&mut self, copy: &Copy) -> io::Result<()> {
        let entries = copy.entries.iter();
        let entries = entries
            .map(|(name, text)| (name.clone(), Entry::File(text.as_bytes().into())))
            .collect();
        self.read(&entries, &copy.decks)?;
        self.state.blobs = copy.blobs.clone();
        Ok(())
    }

    pub fn from_copy(copy: &Copy, site: u32) -> io::Result<Self> {
        let entries = copy.entries.iter();
        let entries: Entries = entries
            .map(|(name, text)| (name.clone(), Entry::File(text.as_bytes().into())))
            .collect();
        let mut folio = Self::open(&entries)?;
        folio.set_site(site);
        folio.take_copy(copy)?;
        Ok(folio)
    }

    /// Makes it say what a program wrote in the package. Files that are not here yet, which
    /// `entries` left out, are not gone.
    pub fn take_entries(&mut self, entries: &Entries) -> io::Result<()> {
        let missing = self.state.blobs.iter();
        let missing: Vec<(String, Blob)> = missing
            .filter(|(name, blob)| {
                !self.bytes.contains_key(&blob.hash) && !entries.contains_key(*name)
            })
            .map(|(name, blob)| (name.clone(), blob.clone()))
            .collect();
        self.read(entries, &BTreeMap::new())?;
        self.state.blobs.extend(missing);
        Ok(())
    }

    // Changes ---------------------------------------------------------------------

    /// What was done since `from`, a state of this folio.
    pub(crate) fn difference(&mut self, from: &State, typed: &Typed) -> Change {
        let now = &self.state;
        let mut change = Change::default();
        let names: BTreeSet<&String> = from.jsons.keys().chain(now.jsons.keys()).collect();
        for name in names {
            let difference = Json::difference(name, from.jsons.get(name), now.jsons.get(name));
            change
                .jsons
                .extend(difference.map(|difference| (name.clone(), difference)));
        }
        let Change { texts, decks, .. } = self.texts_since(from, typed);
        (change.texts, change.decks) = (texts, decks);
        let of: BTreeSet<&String> = from.threads.keys().chain(now.threads.keys()).collect();
        for id in of {
            let (old, new) = (from.threads(id), now.threads(id));
            let is_there = now.texts.contains_key(id) || now.decks.contains_key(id);
            if is_there && !Arc::ptr_eq(&old, &new) {
                let difference = threads::difference(&old, &new);
                if !difference.is_empty() {
                    change.threads.insert(id.clone(), difference);
                }
            }
        }
        for (name, blob) in &now.blobs {
            if from.blobs.get(name) != Some(blob) {
                change.blobs.insert(name.clone(), Some(blob.clone()));
            }
        }
        for name in from.blobs.keys() {
            if !now.blobs.contains_key(name) {
                change.blobs.insert(name.clone(), None);
            }
        }
        change.sheets = self.book.difference(&from.sheets);
        change
    }

    pub(crate) fn sheets_since(&mut self, from: &State) -> SheetChange {
        self.book.difference(&from.sheets)
    }

    /// What was done in documents and presentations since `from`. One that is gone is not in the
    /// list of parts any more.
    pub(crate) fn texts_since(&self, from: &State, typed: &Typed) -> Change {
        let now = &self.state;
        let mut change = Change::default();
        for (key, new) in &now.texts {
            match from.texts.get(key) {
                Some(old) => {
                    let guess = typed.get(key).cloned().unwrap_or_default();
                    let edits = between(old, new, guess);
                    if !edits.is_empty() {
                        change.texts.insert(key.clone(), TextChange::Edit(edits));
                    }
                }
                None => {
                    let new = TextChange::New(new.to_string());
                    change.texts.insert(key.clone(), new);
                }
            }
        }
        for (id, new) in &now.decks {
            match from.decks.get(id) {
                Some(old) if Arc::ptr_eq(old, new) => {}
                Some(old) => {
                    let difference = old.difference(new);
                    if !difference.is_empty() {
                        let difference = PartOfDeck::Change(difference);
                        change.decks.insert(id.clone(), difference);
                    }
                }
                None => {
                    let new = PartOfDeck::New(new.text(), new.identities());
                    change.decks.insert(id.clone(), new);
                }
            }
        }
        change
    }

    /// How many bytes the package has, about.
    pub(crate) fn size(&self) -> u64 {
        let state = &self.state;
        let blobs: u64 = state.blobs.values().map(|blob| blob.size).sum();
        let texts: usize = state.texts.values().map(Rope::byte_len).sum();
        let jsons: usize = state.jsons.values().map(|json| json.bytes().len()).sum();
        let decks: usize = state.decks.values().map(|deck| deck.text().len()).sum();
        let threads = state.threads.values().flat_map(|threads| threads.iter());
        let comments = threads.flat_map(|thread| &thread.comments);
        let comments: usize = comments.map(|one| one.text.len() + one.author.len()).sum();
        blobs.saturating_add((texts + jsons + decks + comments) as u64)
    }

    /// Whether it is more than a package can have.
    pub(crate) fn is_too_large(&self) -> bool {
        let mut texts = self.state.texts.values();
        self.size() > MAX_SIZE
            || self.state.parts().len() > MAX_PARTS
            || texts.any(|text| text.byte_len() > MAX_TEXT)
    }

    /// Whether the folio can still be written and opened after a change. Most changes cannot
    /// do anything about that. It asks nothing of the files but their names and sizes: in some
    /// rooms every app decides, and a file can come to one later than to another.
    pub(crate) fn check_after(&mut self, change: &Change) -> io::Result<()> {
        let sheets = &change.sheets;
        let is_plain = sheets.is_plain() && sheets.only_comments().is_empty();
        if !change.is_of_package() && change.threads.is_empty() && is_plain {
            return Ok(());
        }
        for (name, json) in &self.state.jsons {
            if Json::read(json.bytes()).is_none() {
                return Err(invalid(format!("`{name}` is too deep")));
            }
        }
        let mut entries = self.entries_without_files(false)?;
        let own = entries.values().map(|entry| match entry {
            Entry::File(bytes) => bytes.len() as u64,
            Entry::Directory => 0,
        });
        let mut left = MAX_PACKAGE.checked_sub(own.sum());
        for (name, blob) in &self.state.blobs {
            left = left.and_then(|left| left.checked_sub(blob.size));
            if !blob.is_valid() || left.is_none() {
                return Err(invalid(format!("`{name}` is too large")));
            }
            let nothing = Entry::File([].into());
            if entries.insert(name.clone(), nothing).is_some() {
                return Err(invalid(format!("there are two of `{name}`")));
            }
        }
        if !is_plain {
            Package::from_entries(&entries)?;
        }
        Container::check(&entries)
    }

    /// A place of the state `from`, in the state `to`: `typed` is what was done in the texts
    /// between them, in order.
    pub(crate) fn moved_place(
        &mut self,
        place: &Place,
        from: &State,
        typed: &[Typed],
        to: &State,
    ) -> Option<Place> {
        if !to.parts().iter().any(|part| part.id() == place.part) {
            return None;
        }
        let mut place = place.clone();
        place.at = place.at.and_then(|at| match at {
            At::Text(mut selections) => {
                let text = to.texts.get(&place.part)?;
                let end = text.byte_len();
                let edits = typed.iter().filter_map(|typed| typed.get(&place.part));
                for edits in edits {
                    for (start, cursor) in &mut selections {
                        *start = relocate(edits, *start, false);
                        *cursor = relocate(edits, *cursor, false);
                    }
                }
                let is_there = |at: usize| at <= end && text.is_char_boundary(at);
                selections.retain(|(start, cursor)| is_there(*start) && is_there(*cursor));
                Some(At::Text(selections))
            }
            At::Cells { section, cells } => {
                let (section, cells) =
                    sheets::moved_cells(&self.book, &from.sheets, &section, &cells, &to.sheets)?;
                Some(At::Cells { section, cells })
            }
            at @ At::Slide { .. } => Some(at),
        });
        Some(place)
    }

    /// Does something that was made against this very state.
    /// Says whether all of it could be done.
    pub fn receive(&mut self, change: &Change) -> bool {
        let is_done = sheets::receive(&mut self.book, &change.sheets);
        self.state.sheets = self.book.now();
        self.receive_rest(change);
        is_done
    }

    /// The same state as if all that was done since `base` had been done at once, as others do
    /// it: a comment can have another place after many small edits.
    pub(crate) fn at_once(&mut self, base: &State, change: &Change) {
        // It was done here before, so it can be done.
        _ = self.book.at_once(&base.sheets, &change.sheets);
        self.state = State {
            sheets: self.book.now(),
            ..base.clone()
        };
        self.receive_rest(change);
    }

    /// All but the sheets, which are as they are after the change.
    fn receive_rest(&mut self, change: &Change) {
        let before = self.state.clone();
        for (name, one) in &change.jsons {
            match Json::changed(name, before.jsons.get(name), one) {
                Some(json) => drop(self.state.jsons.insert(name.clone(), json)),
                None => drop(self.state.jsons.remove(name)),
            }
        }
        if self.state.jsons != before.jsons {
            links::give_fields(&mut self.book, self.state.fields());
        }
        for (key, one) in &change.texts {
            match (one, before.texts.get(key)) {
                (TextChange::New(text), None) => {
                    self.name_changes(key, &Rope::new(), &[(0..0, text.clone())]);
                    let rope = Rope::from(text.as_str());
                    self.state.texts.insert(key.clone(), rope);
                }
                (TextChange::Edit(edits), Some(old)) if fits(old, edits) => {
                    self.name_changes(key, old, edits);
                    let new = edited(old, edits);
                    if let Some(threads) = before.threads.get(key) {
                        let (old, new) = (old.to_string(), new.to_string());
                        let threads = threads::moved(threads, &old, edits, &new);
                        self.state.threads.insert(key.clone(), Arc::new(threads));
                    }
                    self.state.texts.insert(key.clone(), new);
                }
                _ => {}
            }
        }
        for (id, one) in &change.decks {
            match (one, before.decks.get(id)) {
                (PartOfDeck::New(text, identities), None) => {
                    let known = Deck::with_identities(text, identities);
                    let mut deck = known.unwrap_or_else(|| Deck::parse(text));
                    deck.set_site(self.site);
                    self.state.decks.insert(id.clone(), Arc::new(deck));
                }
                (PartOfDeck::Change(one), Some(old)) => {
                    let mut deck = (**old).clone();
                    deck.apply(one);
                    if let Some(threads) = before.threads.get(id) {
                        let (old, new) = (old.text(), deck.text());
                        let edits = folio_format::edits::difference(&old, &new);
                        let threads = threads::moved(threads, &old, &edits, &new);
                        self.state.threads.insert(id.clone(), Arc::new(threads));
                    }
                    self.state.decks.insert(id.clone(), Arc::new(deck));
                }
                _ => {}
            }
        }
        for (name, blob) in &change.blobs {
            match blob {
                Some(blob) => drop(self.state.blobs.insert(name.clone(), blob.clone())),
                None => drop(self.state.blobs.remove(name)),
            }
        }
        for (id, one) in &change.threads {
            let threads = threads::changed(&self.state.threads(id), one);
            self.state.threads.insert(id.clone(), Arc::new(threads));
        }
        if change.is_of_package() || !change.sheets.is_empty() {
            self.settle(&before);
        }
        let state = &mut self.state;
        let (texts, decks) = (&state.texts, &state.decks);
        state.threads.retain(|id, threads| {
            !threads.is_empty() && (texts.contains_key(id) || decks.contains_key(id))
        });
    }

    /// Notes who changed a text since the earlier version, or the earlier version itself.
    fn name_changes(&mut self, key: &str, old: &Rope, edits: &[Edit]) {
        let state = &self.state;
        let id = key.strip_prefix(TRACKED).unwrap_or(key);
        let (Some(earlier), Some(present)) = (state.earlier(id), state.texts.get(id)) else {
            if key == id && state.earlier(id).is_some() {
                // A new document is all by who made it.
                let mut names = ChangeAuthors::default();
                names.edit("", &mut String::new(), edits, self.author.as_ref());
                self.state.authors.insert(id.to_owned(), Arc::new(names));
            }
            return;
        };
        let mut names = match state.authors.get(id) {
            Some(names) => (**names).clone(),
            None => ChangeAuthors::new(&earlier, &present.to_string()),
        };
        if key == id {
            names.edit(&earlier, &mut old.to_string(), edits, self.author.as_ref());
        } else {
            names.accept(&mut old.to_string(), edits, &present.to_string());
        }
        self.state.authors.insert(id.to_owned(), Arc::new(names));
    }

    /// Makes the list of parts and what there is the same.
    fn settle(&mut self, before: &State) {
        let is_sheet = |part: &FolioDocument| part.kind() == PartKind::Sheet;
        if self.state.parts().iter().all(is_sheet) && self.book.doc().tabs.is_empty() {
            // Two people each deleted one of the last two parts.
            let info = before.jsons[INFO].clone();
            self.state.jsons.insert(INFO.into(), info);
            self.book.go_back_to(&before.sheets);
            self.state.sheets = before.sheets.clone();
        }
        let parts = self.state.parts();
        self.free_files(&parts, before);
        self.list_sheets();
        let parts = self.state.parts();
        let ids: BTreeSet<&str> = parts.iter().map(FolioDocument::id).collect();
        let earlier = parts_in(self.state.jsons.get(TRACKED_INFO));
        let earlier: BTreeSet<&str> = earlier.iter().map(FolioDocument::id).collect();
        let state = &mut self.state;
        state
            .texts
            .retain(|key, _| match key.strip_prefix(TRACKED) {
                Some(id) => earlier.contains(id),
                None => ids.contains(&**key),
            });
        state.decks.retain(|id, _| ids.contains(&**id));
        state.threads.retain(|id, _| ids.contains(&**id));
        let is_tracked = state.jsons.contains_key(TRACKED_INFO);
        state
            .authors
            .retain(|id, _| is_tracked && ids.contains(&**id));
    }

    /// The list says of the sheets what the workbook says.
    pub(crate) fn list_sheets(&mut self) {
        let parts = self.state.parts();
        let tabs = &self.book.doc().tabs;
        let sheets = tabs.iter().filter_map(|tab| {
            let listed = parts.iter().find(|part| part.id() == tab.id);
            let mut part = match listed {
                // Two people can give new sheets the same file at the same time, and then the
                // workbook gives one of them another.
                Some(part) => part.clone().in_file(&tab.file).ok()?,
                None => FolioDocument::part(tab.id.clone(), tab.file.clone()).ok()?,
            };
            if part.name() != tab.name {
                part.rename(&tab.name).ok()?;
            }
            Some(part)
        });
        let sheets: Vec<FolioDocument> = sheets.collect();
        let listed = parts.iter().filter(|part| part.kind() == PartKind::Sheet);
        if sheets.iter().eq(listed) {
            return;
        }
        let mut entries = Entries::new();
        for name in [INFO, SETTINGS] {
            let bytes = self.state.jsons[name].bytes().clone();
            entries.insert(name.into(), Entry::File(bytes));
        }
        if Container::put_parts(&mut entries, PartKind::Sheet, &sheets).is_ok()
            && let Entry::File(bytes) = &entries[INFO]
            && let Some(json) = Json::read(bytes)
        {
            self.state.jsons.insert(INFO.into(), json);
        }
    }

    /// Two people can give new parts the same file at the same time. The later one gets another.
    fn free_files(&mut self, parts: &[FolioDocument], before: &State) {
        let old = before.parts();
        let is_old = |part: &FolioDocument| old.iter().any(|old| old.id() == part.id());
        if parts.iter().all(is_old) {
            return;
        }
        let mut used = before.names();
        let mut renamed = Vec::new();
        for part in parts.iter().filter(|part| !is_old(part)) {
            if used.insert(case_key(part.file())) || part.kind() == PartKind::Sheet {
                continue;
            }
            let (stem, extension) = part.file().rsplit_once('.').unwrap_or((part.file(), ""));
            let file = (2..)
                .map(|number| format!("{stem}-{number}.{extension}"))
                .find(|file| used.insert(case_key(file)))
                .expect("some number is free");
            renamed.push((part.id().to_owned(), file, part.name().to_owned()));
        }
        if renamed.is_empty() {
            return;
        }
        let mut value = self.state.jsons[INFO].value().clone();
        let list = value["com.synckhub.folio"]["parts"].as_array_mut();
        for part in list.into_iter().flatten() {
            let of = |(id, ..): &&(String, String, String)| part["id"].as_str() == Some(id);
            if let Some((_, file, name)) = renamed.iter().find(of) {
                part["file"] = file.clone().into();
                // It keeps the name that people see.
                part["name"] = name.clone().into();
            }
        }
        self.state.jsons.insert(INFO.into(), Json::new(value));
    }

    /// `mine`, which was made against `base`, as a change of this folio: `theirs` came first, and
    /// `now` is the state after it.
    pub(crate) fn rebase(
        &mut self,
        base: &State,
        theirs: &Change,
        mine: &Change,
        now: &State,
    ) -> Change {
        let names = assets::renamed(&base.blobs, &mine.blobs, &now.blobs);
        let own = &assets::with_names(mine, &names, &now.blobs);
        let mut change = own.clone();
        // What was done in something that is gone, goes.
        change
            .texts
            .retain(|key, one| matches!(one, TextChange::New(_)) || now.texts.contains_key(key));
        change
            .decks
            .retain(|id, one| matches!(one, PartOfDeck::New(..)) || now.decks.contains_key(id));
        for (key, one) in &mut change.texts {
            let (TextChange::Edit(own), Some(TextChange::Edit(others))) =
                (&*one, theirs.texts.get(key))
            else {
                continue;
            };
            let own = over(&base.texts[key], others, own);
            *one = TextChange::Edit(own);
        }
        change
            .texts
            .retain(|_, one| !matches!(one, TextChange::Edit(edits) if edits.is_empty()));
        // The place of a new comment is in the text after my change.
        for (id, one) in &mut change.threads {
            let is_same = !theirs.texts.contains_key(id)
                && !theirs.decks.contains_key(id)
                && names.is_empty();
            if one.new.is_empty() || is_same {
                continue;
            }
            let (Some(old), Some(new)) = (
                words_after(base, id, mine),
                words_after(now, id, &change_of(id, &change.texts, own)),
            ) else {
                continue;
            };
            let edits = folio_format::edits::difference(&old, &new);
            one.new = threads::moved(&one.new, &old, &edits, &new);
        }
        change.sheets = self.book.rebase(&base.sheets, &own.sheets, &now.sheets);
        change
    }

    // Edits -----------------------------------------------------------------------

    /// Somebody edited a text, of which these are places as it is now.
    pub(crate) fn edit_text(&mut self, id: &str, edits: &[Edit]) -> bool {
        let change = Change {
            texts: BTreeMap::from([(id.to_owned(), TextChange::Edit(edits.to_vec()))]),
            ..Change::default()
        };
        let is_there = self.state.texts.contains_key(id) && self.state.fits(&change);
        if is_there {
            self.receive(&change);
        }
        is_there
    }

    /// A number for each part, the same for everybody who has the same.
    pub fn checks(&mut self) -> Checks {
        let mut checks = Checks::new();
        let mut add = |name: String, bytes: &[u8]| {
            checks.insert(name, Blob::of(bytes).hash[..16].to_owned());
        };
        let state = &self.state;
        for (name, json) in &state.jsons {
            add(name.clone(), json.bytes());
        }
        for (key, rope) in &state.texts {
            add(key.clone(), rope.to_string().as_bytes());
        }
        for (id, deck) in &state.decks {
            add(id.clone(), deck.text().as_bytes());
            let ids = serde_json::to_vec(&deck.identities()).expect("numbers");
            add(format!("identities/{id}"), &ids);
        }
        for (id, threads) in &state.threads {
            let threads = serde_json::to_vec(&**threads).expect("comments");
            add(format!("{COMMENTS}{id}"), &threads);
        }
        for (name, blob) in &state.blobs {
            add(name.clone(), blob.hash.as_bytes());
        }
        checks.insert("sheets".into(), format!("{:016x}", self.book.check()));
        checks
    }
}

/// The part of a change that is about the text or the presentation `id`.
fn change_of(id: &str, texts: &BTreeMap<String, TextChange>, mine: &Change) -> Change {
    let of = |all: &BTreeMap<String, TextChange>| {
        let one = all.get(id).map(|one| (id.to_owned(), one.clone()));
        one.into_iter().collect()
    };
    Change {
        texts: of(texts),
        decks: mine
            .decks
            .get(id)
            .map(|one| (id.to_owned(), one.clone()))
            .into_iter()
            .collect(),
        ..Change::default()
    }
}

/// What a text or a presentation says after a change of this state.
fn words_after(state: &State, id: &str, change: &Change) -> Option<String> {
    match (change.texts.get(id), change.decks.get(id)) {
        (Some(TextChange::Edit(edits)), _) => Some(edited(state.texts.get(id)?, edits).to_string()),
        (Some(TextChange::New(text)), _) => Some(text.clone()),
        (_, Some(PartOfDeck::Change(change))) => {
            let mut deck = (**state.decks.get(id)?).clone();
            deck.apply(change);
            Some(deck.text())
        }
        (_, Some(PartOfDeck::New(text, _))) => Some(text.clone()),
        _ => state.words(id),
    }
}
