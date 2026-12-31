//! What is read of a folio, whatever part it is in. Only what is about sheets
//! starts their calculation.

use std::{
    collections::HashMap,
    env::temp_dir,
    fmt::Write as _,
    fs::File,
    io,
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

use folio_format::{
    Columns, Cover, Document, Evaluation, FieldValue, Fields, FormulaResult, Lists, NotePlace,
    NumberedLines, Resources, numbers_of_lines, parse,
};
use folio_package::{
    Container, Entries, Entry, Folio, FolioDocument, PackageError, PartKind, Publication,
    write_file,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sheet_core::Book;
use sheet_format::{Package, Publisher, is_tab};
use sheet_links::{
    links,
    windows::{ENGLISH, WithSheets, windows},
};
use slide_format::Deck;

use crate::{edit, follow, messages, on_cells};

pub type Result<T> = std::result::Result<T, String>;

/// What all the fields and the settings are called together.
pub const FIELDS: &str = "fields";

/// A folio as it is while a command works on it.
pub struct Open {
    pub path: PathBuf,
    /// Nothing for a presentation that is a file by itself.
    container: Option<Container>,
    /// What the file has, with the changes of this command.
    pub entries: Entries,
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub fn is_folio(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("folio"))
}

/// Whether the file is one presentation by itself.
pub fn is_slides(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("fslides"))
}

/// What a kind of part is called.
pub fn kind_name(kind: PartKind) -> &'static str {
    match kind {
        PartKind::Document => "document",
        PartKind::Slides => "presentation",
        PartKind::Sheet => "sheet",
        PartKind::Other => "part",
    }
}

/// A presentation by itself has no pictures and no fields.
struct Alone;

impl Resources for Alone {
    fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::NotFound.into())
    }

    fn window(&self, _: &folio_format::Window) -> Option<folio_format::Seen> {
        Some(Err(
            "this presentation is a file by itself, without sheets".into()
        ))
    }
}

impl Open {
    pub fn new(path: &Path) -> Result<Self> {
        if is_slides(path) {
            let failed = |error: &dyn std::fmt::Display| messages::file_failed(path, error);
            let bytes = std::fs::read(path).map_err(|error| failed(&error))?;
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let mut entries = Entries::new();
            Container::add_slides(&mut entries, &name, &bytes).map_err(|error| failed(&error))?;
            return Ok(Self {
                path: path.into(),
                container: None,
                entries,
            });
        }
        if !is_folio(path) {
            return Err(messages::expected_folio(path));
        }
        let container =
            Container::open(path).map_err(|error| messages::open_failed(path, &error))?;
        let entries = container.entries().clone();
        Ok(Self {
            path: path.into(),
            container: Some(container),
            entries,
        })
    }

    /// Who changes what is saved.
    pub fn set_author(&mut self, name: &str) {
        if let Some(container) = &mut self.container {
            container.set_author(name);
        }
    }

    /// Writes the file. One presentation by itself stays that.
    pub fn save(&mut self) -> Result<()> {
        let saved = match &mut self.container {
            Some(container) => container
                .save(self.entries.clone(), Publisher::default())
                .and_then(|saved| placed(&self.path, saved)),
            None => match &self.parts()?[..] {
                [part] if self.fields()?.iter().next().is_none() => {
                    write_file(&self.path, self.bytes(part.file())?)
                }
                _ => return Err(messages::ONE_PRESENTATION.into()),
            },
        };
        saved.map_err(|error| messages::file_failed(&self.path, &error))
    }

    pub fn parts(&self) -> Result<Vec<FolioDocument>> {
        Container::parts(&self.entries).map_err(|error| messages::open_failed(&self.path, &error))
    }

    pub fn parts_of(&self, kind: PartKind) -> Result<Vec<FolioDocument>> {
        let mut parts = self.parts()?;
        parts.retain(|part| part.kind() == kind);
        Ok(parts)
    }

    pub fn documents(&self) -> Result<Vec<FolioDocument>> {
        self.parts_of(PartKind::Document)
    }

    pub fn sheets(&self) -> Result<Vec<FolioDocument>> {
        self.parts_of(PartKind::Sheet)
    }

    pub fn slides(&self) -> Result<Vec<FolioDocument>> {
        self.parts_of(PartKind::Slides)
    }

    /// The documents and the presentations, which are one text each.
    pub fn texts_of_parts(&self) -> Result<Vec<FolioDocument>> {
        let mut parts = self.documents()?;
        parts.extend(self.slides()?);
        Ok(parts)
    }

    fn bytes(&self, file: &str) -> Result<&[u8]> {
        match self.entries.get(file) {
            Some(Entry::File(bytes)) => Ok(bytes),
            _ => Err(format!("`{file}` is missing from the file")),
        }
    }

    pub fn text(&self, file: &str) -> Result<String> {
        let text = String::from_utf8(self.bytes(file)?.into());
        text.map_err(|_| format!("`{file}` is not text in UTF-8"))
    }

    pub fn fields(&self) -> Result<Fields> {
        Container::fields(&self.entries).map_err(|error| error.to_string())
    }

    pub fn put_fields(&mut self, fields: &Fields) -> Result<()> {
        Container::put_fields(&mut self.entries, fields).map_err(|error| error.to_string())
    }

    /// The names of the parts and the files of fields in Support.
    fn in_support(&self) -> Result<Vec<String>> {
        let parts = self.parts()?.into_iter().filter(FolioDocument::is_support);
        let mut names: Vec<_> = parts.map(|part| part.name().to_owned()).collect();
        let places = Container::places(&self.entries).map_err(|error| error.to_string())?;
        let files = places.iter().filter(|place| place.support);
        let files = files.filter(|place| place.file.starts_with("fields/"));
        names.extend(files.map(|place| place.file.clone()));
        Ok(names)
    }

    /// The document or the presentation with this name or file, if there is one.
    pub fn named(&self, name: &str) -> Result<Option<FolioDocument>> {
        let parts = self.parts()?;
        if let Some(part) = parts.iter().find(|part| same(part.file(), name)) {
            return Ok(is_text(part).then(|| part.clone()));
        }
        let named: Vec<_> = parts
            .iter()
            .filter(|part| part.kind() != PartKind::Other && same(part.name(), name))
            .collect();
        match named[..] {
            [part] if is_text(part) => Ok(Some(part.clone())),
            [] | [_] => Ok(None),
            _ => {
                let files: Vec<_> = named.iter().map(|part| part.file()).collect();
                Err(format!(
                    "several parts are called `{name}`: say which one by its file, {}",
                    files.join(" or ")
                ))
            }
        }
    }

    /// The one of this kind, or why there is none.
    pub fn text_part(&self, name: &str, kind: PartKind) -> Result<FolioDocument> {
        let wanted = kind_name(kind);
        match self.named(name)? {
            Some(part) if part.kind() == kind => Ok(part),
            Some(part) => Err(format!(
                "`{name}` is a {}, not a {wanted}",
                kind_name(part.kind())
            )),
            None => Err(format!("there is no {wanted} `{name}`; {}", self.names()?)),
        }
    }

    fn names(&self) -> Result<String> {
        let mut names = Vec::new();
        for kind in [PartKind::Document, PartKind::Slides] {
            let parts = self.parts_of(kind)?;
            let of_kind: Vec<_> = parts.iter().map(FolioDocument::name).collect();
            if !of_kind.is_empty() {
                names.push(format!(
                    "the {}s are: {}",
                    kind_name(kind),
                    of_kind.join(", ")
                ));
            }
        }
        Ok(match names.is_empty() {
            true => "the folio has no documents and no presentations".into(),
            false => names.join("; "),
        })
    }

    /// The sheets, calculated.
    pub fn book(&self) -> Result<(Package, Book)> {
        if self.sheets()?.is_empty() {
            return Err("this folio has no sheets".into());
        }
        self.book_for_sheets()
    }

    /// The same, also to add the first sheet.
    pub fn book_for_sheets(&self) -> Result<(Package, Book)> {
        let package = self.package()?;
        let mut book = Book::open_package(&package);
        let documents = book.documents().clone();
        if documents.list.iter().any(|one| one.text.contains(":::")) {
            links::give_documents(&mut book, documents);
        }
        Ok((package, book))
    }

    /// All that the folio has with the changes of this command, to save it.
    pub fn package(&self) -> Result<Package> {
        let container = self.container.clone();
        let container = container.ok_or(messages::ONE_PRESENTATION)?;
        Package::of(container, &self.entries)
            .map_err(|error| messages::file_failed(&self.path, &error))
    }

    /// The numbers that the clauses of each document print, by its file and by
    /// the index of their line. They go on from one document to the next. In a
    /// presentation each line has that of its slide.
    pub fn numbers(&self) -> Result<HashMap<String, Numbers>> {
        let mut files = Vec::new();
        let mut parsed = Vec::new();
        for document in self.documents()? {
            parsed.push(parse(&self.text(document.file())?));
            files.push(document.file().to_owned());
        }
        let lists = self.lists(&parsed.iter().collect::<Vec<_>>())?;
        let style = self.fields()?.numbering_style();
        let printed = numbers_of_lines(&parsed, &lists, &style);
        let mut all: HashMap<String, Numbers> = HashMap::new();
        for ((file, document), printed) in files.into_iter().zip(&parsed).zip(printed) {
            let lines = NumberedLines::of(document);
            all.insert(file, Numbers { printed, lines });
        }
        for part in self.slides()? {
            let numbers = Numbers {
                printed: Deck::parse(&self.text(part.file())?).slides_of_lines(),
                ..Numbers::default()
            };
            all.insert(part.file().to_owned(), numbers);
        }
        Ok(all)
    }

    /// Uses what the slides of a presentation show: the pictures and the fields of the file, as
    /// it is saved, and the sheets.
    pub fn with_resources<T>(
        &self,
        deck: &Deck,
        with: impl FnOnce(&dyn Resources) -> T,
    ) -> Result<T> {
        if self.container.is_none() {
            return Ok(with(&Alone));
        }
        let folio = Folio::open(&self.path);
        let folio = folio.map_err(|error| messages::open_failed(&self.path, &error))?;
        if deck.windows().is_empty() {
            return Ok(with(&folio));
        }
        let book = self.book_for_sheets()?.1;
        Ok(with(&WithSheets {
            from: &folio,
            windows: &windows(&book, deck, ENGLISH),
            lists: &Lists::new(),
            alone: None,
        }))
    }

    /// The records for the text of the documents that repeats.
    pub fn lists(&self, documents: &[&Document]) -> Result<Lists> {
        match documents.iter().all(|one| one.record_sources().is_empty()) {
            true => Ok(Lists::new()),
            false => Ok(links::lists(
                &self.book_for_sheets()?.1,
                documents.iter().copied(),
            )),
        }
    }

    /// What there is to correct in the presentations, or in the one with this identifier.
    pub fn problems_of_slides(&self, only: Option<&str>) -> Result<Vec<String>> {
        let numbers = self.numbers()?;
        let mut parts = self.slides()?;
        parts.retain(|part| only.is_none_or(|id| part.id() == id));
        let mut lines = Vec::new();
        for part in parts {
            let deck = Deck::parse(&self.text(part.file())?);
            let problems =
                self.with_resources(&deck, |from| folio_print::check_slides(&deck, from))?;
            for problem in problems {
                let index = problem.line.saturating_sub(1);
                let place = place_of(part.name(), index, &numbers[part.file()]);
                lines.push(format!("{place}: {}", problem.message));
            }
        }
        Ok(lines)
    }
}

fn is_text(part: &FolioDocument) -> bool {
    matches!(part.kind(), PartKind::Document | PartKind::Slides)
}

/// A sheet that is a file by itself.
pub fn sheet_alone(path: &Path) -> Result<(Package, Book)> {
    let package = Package::open(path).map_err(|error| messages::file_failed(path, &error))?;
    let book = Book::open_package(&package);
    Ok((package, book))
}

/// Opens the file, runs a tool and saves what it changed. The file of a folio in which several
/// people work is written all the time, so what comes too late is done again on the new one.
pub fn call(path: &Path, name: &str, arguments: &Value) -> Result<String> {
    let _turn = if name == "edit" { turn(path) } else { None };
    let changed = PackageError::ChangedOnDisk.to_string();
    let mut called = once(path, name, arguments);
    for _ in 0..5 {
        if !matches!(&called, Err(problem) if problem.contains(&changed)) {
            break;
        }
        sleep(Duration::from_millis(100));
        called = once(path, name, arguments);
    }
    called
}

/// Several agents can edit one file at the same time. Each waits until it has the file for itself,
/// so that it reads what the one before it wrote. Without a place for the lock it goes on: what
/// comes too late is found when it is saved.
fn turn(path: &Path) -> Option<File> {
    let path = path.canonicalize().ok()?;
    let name = Sha256::digest(path.as_os_str().as_encoded_bytes());
    let lock = File::create(temp_dir().join(format!("folio-{name:x}.lock"))).ok()?;
    lock.lock().ok()?;
    Some(lock)
}

fn once(path: &Path, name: &str, arguments: &Value) -> Result<String> {
    if is_tab(path) {
        let (mut package, mut book) = sheet_alone(path)?;
        let text = sheet_tools::call(&mut book, name, arguments)?;
        if name == "edit" {
            save_sheets(&mut package, &mut book)?;
        }
        return Ok(text);
    }
    let folio = Open::new(path)?;
    let given = |key: &str| {
        let text = arguments[key].as_str().map(str::trim);
        text.filter(|text| !text.is_empty())
    };
    match name {
        "read" => {
            let from = arguments["from"].as_u64().unwrap_or(1).max(1) as usize;
            if arguments["printed"] == true {
                let name = given("name").ok_or("give the name of the document")?;
                let name = folio.text_part(name, PartKind::Document)?.file().to_owned();
                let read = json!({"name": name, "from": from});
                return sheet_tools::call(&mut folio.book_for_sheets()?.1, "read", &read);
            }
            read(&folio, given("name"), from)
        }
        "find" => {
            let wanted = given("text").ok_or("give the text to find")?;
            find(&folio, wanted, given("name"))
        }
        "show" => match given("name") {
            Some(cells) => {
                let shown = match folio.sheets()?.is_empty() {
                    true => Err("this folio has no sheets".into()),
                    false => sheet_tools::call(&mut folio.book()?.1, name, arguments),
                };
                shown.or_else(|problem| match folio.named(cells)? {
                    Some(part) => Err(format!(
                        "`{cells}` is a {}: `read` gives its text",
                        kind_name(part.kind())
                    )),
                    None => Err(problem),
                })
            }
            None => list(&folio),
        },
        "check" => check(path).map(|(text, _)| text),
        "edit" => edit::edit(folio, arguments),
        _ => sheet_tools::call(&mut folio.book()?.1, name, arguments),
    }
}

pub fn save_sheets(package: &mut Package, book: &mut Book) -> Result<()> {
    book.put_in(package)?;
    let saved = package.save(Publisher::default());
    let path = package.path().unwrap_or(Path::new(""));
    let saved = saved.and_then(|saved| placed(path, saved));
    saved.map_err(|error| messages::file_failed(path, &error))
}

/// The file has what was saved, unless another program was faster by a moment. Then that one's
/// goes back in its place, and this is to be done again.
fn placed(path: &Path, saved: Option<Publication>) -> io::Result<()> {
    let Some(mut saved) = saved else {
        return Ok(());
    };
    if let Some(theirs) = saved.conflict.take()
        && publish::replace_observed(path, &theirs, Some(saved.stamp))?.is_some()
    {
        return Err(PackageError::ChangedOnDisk.into());
    }
    saved.finish()
}

/// All the settings and the fields, by their whole names.
fn fields_text(fields: &Fields) -> String {
    String::from_utf8(fields.to_json()).expect("fields are UTF-8")
}

fn read(folio: &Open, name: Option<&str>, from: usize) -> Result<String> {
    let Some(name) = name else {
        return sheet_tools::page(&everything(folio)?, from);
    };
    if same(name, FIELDS) {
        return sheet_tools::page(&fields_text(&folio.fields()?), from);
    }
    if Fields::is_entry(name) {
        return sheet_tools::page(&folio.text(name)?, from);
    }
    if let Some(part) = folio.named(name)? {
        let text = match part.kind() {
            PartKind::Slides => folio.text(part.file())?,
            _ => document_text(folio, &part, &folio.numbers()?)?,
        };
        return sheet_tools::page(&text, from);
    }
    if folio.sheets()?.is_empty() {
        return Err(messages::nothing_named(name, &folio.names()?));
    }
    let read = json!({"name": name, "from": from});
    sheet_tools::call(&mut folio.book()?.1, "read", &read).map_err(|problem| {
        let names = folio.names().unwrap_or_default();
        format!("{problem}; {names}")
    })
}

/// All parts in their order, and the fields. Each has its name above it, unless
/// there is only one.
fn everything(folio: &Open) -> Result<String> {
    let numbers = folio.numbers()?;
    let mut texts = Vec::new();
    let mut book = None;
    let mut sheets = 0;
    for part in folio.parts()? {
        let text = match part.kind() {
            PartKind::Document => document_text(folio, &part, &numbers)?,
            PartKind::Sheet => {
                if book.is_none() {
                    book = Some(folio.book()?.1);
                }
                let text = sheet_tools::tab_text(book.as_mut().unwrap(), sheets)?;
                sheets += 1;
                text
            }
            PartKind::Slides => folio.text(part.file())?,
            PartKind::Other => {
                format!("[{} is of a kind that is not known here]\n", part.file())
            }
        };
        let name = format!("{} {}", kind_name(part.kind()), part.name());
        texts.push((name, text));
    }
    let fields = folio.fields()?;
    if fields.iter().next().is_some() {
        texts.push((FIELDS.into(), fields_text(&fields)));
    }
    if let [(_, text)] = &mut texts[..] {
        return Ok(std::mem::take(text));
    }
    let mut whole = String::new();
    for (name, text) in texts {
        _ = writeln!(whole, "=== {name} ===");
        whole += &text;
        if !whole.ends_with('\n') {
            whole.push('\n');
        }
    }
    Ok(whole)
}

/// The text of a document, and after it the numbers that its clauses print,
/// which who counts them often gets wrong.
fn document_text(
    folio: &Open,
    document: &FolioDocument,
    numbers: &HashMap<String, Numbers>,
) -> Result<String> {
    let mut text = folio.text(document.file())?;
    let lines: Vec<_> = text.lines().collect();
    let mut counted = String::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(number) = numbers[document.file()].printed.get(&index)
            && line.contains("#. ")
        {
            let start: String = line.trim().chars().take(48).collect();
            _ = writeln!(counted, "{number}: {start}");
        }
    }
    if !counted.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text +=
            "\n[Not in the text: the number that each clause prints, and how its line starts]\n";
        text += &counted;
    }
    Ok(text)
}

fn find(folio: &Open, wanted: &str, name: Option<&str>) -> Result<String> {
    let only = name.map(|name| folio.named(name)).transpose()?.flatten();
    let documents = match (&only, name) {
        (Some(document), _) => vec![document.clone()],
        (None, Some(_)) => Vec::new(),
        (None, None) => folio.texts_of_parts()?,
    };
    let mut text = String::new();
    if !documents.is_empty() {
        let mut lines = Vec::new();
        let numbers = folio.numbers()?;
        for document in &documents {
            let text = folio.text(document.file())?;
            let numbers = &numbers[document.file()];
            lines.extend(lines_with(document.name(), &text, wanted, numbers));
        }
        if only.is_none() {
            lines.extend(fields_with(&folio.fields()?, wanted));
        }
        for (index, line) in lines.iter().enumerate() {
            if index > 0 && text.len() + line.len() > sheet_tools::PART / 2 {
                _ = writeln!(
                    text,
                    "[and {} more: look for more words, or in one part]",
                    lines.len() - index
                );
                break;
            }
            text += line;
            text.push('\n');
        }
        if lines.is_empty() {
            let place = only.map_or_else(
                || match folio.slides().is_ok_and(|slides| slides.is_empty()) {
                    true => "the documents".into(),
                    false => "the documents and the presentations".into(),
                },
                |document| format!("{:?}", document.name()),
            );
            _ = writeln!(text, "`{wanted}` is nowhere in {place}.");
        }
    } else if name.is_some() && folio.sheets()?.is_empty() {
        return Err(messages::nothing_named(name.unwrap(), &folio.names()?));
    }
    let is_in_sheets = match name {
        Some(_) => documents.is_empty(),
        None => !folio.sheets()?.is_empty(),
    };
    if is_in_sheets {
        let find = json!({"text": wanted, "name": name});
        text += &sheet_tools::call(&mut folio.book()?.1, "find", &find)?;
    }
    Ok(text)
}

/// The lines of a document that have a text, whole, so that `edit` can use them.
fn lines_with(name: &str, text: &str, wanted: &str, numbers: &Numbers) -> Vec<String> {
    folio_format::lines_with(text, wanted)
        .map(|(index, line)| format!("{}: {line}", place_of(name, index, numbers)))
        .collect()
}

/// What stands beside the lines of a part, each by its index.
#[derive(Default)]
pub struct Numbers {
    /// What its clause prints, or its slide.
    printed: HashMap<usize, String>,
    lines: NumberedLines,
}

/// `Agreement, line 12 [8.4(a)]`, with the number that the line prints, or its slide.
pub fn place_of(name: &str, index: usize, numbers: &Numbers) -> String {
    let printed = numbers.printed.get(&index);
    let printed = printed.map_or(String::new(), |number| format!(" [{number}]"));
    messages::line_of(name, numbers.lines.place(index)) + &printed
}

fn fields_with(fields: &Fields, wanted: &str) -> Vec<String> {
    let wanted = wanted.to_lowercase();
    let values = values(fields).into_iter();
    values
        .filter(|(name, value)| {
            name.contains(&wanted)
                || value.to_lowercase().contains(&wanted)
                || fields
                    .get(name)
                    .and_then(|field| field.canonical().or(field.formula()))
                    .is_some_and(|value| value.to_lowercase().contains(&wanted))
        })
        .map(|(name, value)| format!("field {name}: {value}"))
        .collect()
}

/// What each field prints.
pub fn values(fields: &Fields) -> Vec<(String, String)> {
    let mut evaluation = Evaluation::new(fields);
    let names = fields.iter().map(|(name, _)| name);
    names
        .map(|name| {
            let outline = fields.get(name).and_then(FieldValue::outline);
            let checked = outline.map(|outline| (outline, evaluation.check(name)));
            if let Some((outline, Ok(()))) = checked {
                return (name.to_owned(), outline);
            }
            let result = match checked {
                Some((_, Err(error))) => FormulaResult::Error(error),
                _ => evaluation.field(name),
            };
            let value = match result {
                FormulaResult::Filled(value) => value,
                FormulaResult::Unfilled => "empty".into(),
                FormulaResult::Error(error) => format!("error: {error}"),
            };
            (name.to_owned(), value)
        })
        .collect()
}

/// What a document says of its own pages.
fn pages_of(document: &FolioDocument) -> String {
    let pages = document.pages();
    let cover = document.cover().map(|cover| match cover {
        Cover::Top => "a cover with its text at the top",
        Cover::Middle => "a cover with its text in the middle",
        Cover::Bottom => "a cover with its text at the bottom",
    });
    let paper = pages.paper.map(|paper| format!(", paper {paper}"));
    let margins = pages.margins.map(|margins| format!(", margins {margins}"));
    let said = [
        cover.map(|cover| format!(", {cover}")),
        pages.landscape.then(|| ", landscape".to_owned()),
        paper,
        margins,
        (pages.columns != Columns::One).then(|| format!(", {} columns", pages.columns.count())),
        (pages.notes == NotePlace::End).then(|| ", footnotes at its end".to_owned()),
    ];
    said.into_iter().flatten().collect()
}

/// What the folio has: its documents, its presentations, its sheets and their sections.
fn list(folio: &Open) -> Result<String> {
    let mut text = String::new();
    for document in folio.documents()? {
        let written = folio.text(document.file())?;
        _ = writeln!(
            text,
            "Document {}: {} lines, {} words{}",
            document.name(),
            written.lines().count(),
            written.split_whitespace().count(),
            pages_of(&document)
        );
    }
    for part in folio.slides()? {
        let written = folio.text(part.file())?;
        _ = writeln!(
            text,
            "Presentation {}: {} slides",
            part.name(),
            Deck::parse(&written).slides().count()
        );
    }
    if !folio.sheets()?.is_empty() {
        text += &sheet_tools::call(&mut folio.book()?.1, "show", &json!({}))?;
    }
    text += &messages::in_support(&folio.in_support()?);
    Ok(text)
}

/// Everything that is wrong, and whether anything is.
pub fn check(path: &Path) -> Result<(String, bool)> {
    let mut found = [Vec::new(), Vec::new()];
    let book = if is_tab(path) {
        let book = sheet_alone(path)?.1;
        found[0].extend(on_cells::check(&book, &Alone));
        Some(book)
    } else {
        let folio = Open::new(path)?;
        found = problems(path)?;
        let documents = folio.texts()?;
        let has_book = !folio.sheets()?.is_empty() || follow::has_sources(&documents);
        let book = has_book.then(|| folio.book_for_sheets()).transpose()?;
        if let Some((_, book)) = &book {
            found[0].extend(follow::check(&folio, book, &documents)?);
        }
        book.map(|(_, book)| book)
    };
    if let Some(book) = book {
        let [wrong, known] = sheet_tools::findings(&book);
        found[0].extend(wrong);
        found[1].extend(known);
    }
    Ok((sheet_tools::list_findings(&found), !found[0].is_empty()))
}

/// What is wrong in the documents and the presentations that a file has, and what is good to
/// know.
pub fn problems(path: &Path) -> Result<[Vec<String>; 2]> {
    let open = Open::new(path)?;
    if open.container.is_none() {
        return Ok([open.problems_of_slides(None)?, Vec::new()]);
    }
    let folio = Folio::open(path).map_err(|error| messages::open_failed(path, &error))?;
    let (known, wrong): (Vec<_>, Vec<_>) = folio_package::check(&folio)
        .into_iter()
        .partition(|problem| problem.kind.is_warning());
    let [mut wrong, mut known] = [wrong, known].map(|problems| {
        let lines = problems.iter();
        lines
            .map(|problem| {
                let file = problem.part.to_string_lossy();
                let detail = messages::problem(&problem.kind);
                let place = messages::line_of(&name_of(&folio, &file), problem.line);
                format!("{place}: {detail}")
            })
            .collect::<Vec<_>>()
    });
    let mut texts = Vec::new();
    for document in open.documents()? {
        texts.push(parse(&open.text(document.file())?));
    }
    let missing = folio_print::missing_fonts(&texts, &open.fields()?);
    known.extend(missing.into_iter().map(messages::missing_font));
    wrong.extend(open.problems_of_slides(None)?);
    if !open.sheets()?.is_empty() {
        let book = open.book_for_sheets()?.1;
        wrong.extend(on_cells::check(&book, &folio));
    }
    Ok([wrong, known])
}

pub fn name_of(folio: &Folio, file: &str) -> String {
    let documents = folio.documents().iter();
    let mut named = documents.filter(|document| document.file() == file);
    named
        .next()
        .map_or(file, |document| document.name())
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use publish::{Checkpoint, with_checkpoints};

    use super::*;

    thread_local! {
        static FASTER: RefCell<Option<(PathBuf, PathBuf)>> = const { RefCell::new(None) };
    }

    /// Another program writes the file between the last look at it and the moment it is replaced.
    #[test]
    fn what_another_program_wrote_at_that_moment_stays() {
        let folder = tempfile::tempdir().unwrap();
        let (path, other) = (folder.path().join("A.folio"), folder.path().join("B"));
        for (path, text) in [(&path, "One\nTwo\n"), (&other, "One\nTwo\nTheirs\n")] {
            let mut entries = Entries::new();
            Container::add_document(&mut entries, "Text", text.as_bytes()).unwrap();
            write_file(path, &Container::to_bytes(&entries).unwrap()).unwrap();
        }
        FASTER.set(Some((other, path.clone())));
        let faster = |at: Checkpoint| {
            if at == Checkpoint::Replace
                && let Some((from, to)) = FASTER.take()
            {
                std::fs::rename(from, to).unwrap();
            }
        };
        let edit = json!({"changes": [{"document": "Text", "old": "One", "new": "Mine"}]});
        with_checkpoints(faster, || call(&path, "edit", &edit)).unwrap();
        assert!(FASTER.take().is_none());
        let text = call(&path, "read", &json!({"name": "Text"})).unwrap();
        assert!(text.contains("Mine") && text.contains("Theirs"), "{text}");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
