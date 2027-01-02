//! What an assistant does in the sheets, and the copy that it works on to answer
//! the questions of tables. What a person asks is about the whole folio, so the
//! window has that answered and brings the edits here.
use std::{
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use gpui_kit::{prelude::*, *};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sheet_core::Book;
use sheet_format::{Documents, Package, Publisher, TabFile};
use shell::agent::{Assistants, Attachment, Entry, ProviderUi as _};

use crate::{
    Look,
    asking::{self, Batch},
    book_view::BookView,
    l10n::{tr, tr_args},
};

/// The copy in the folder of a request.
const COPY: &str = "Book.folio";
/// What the request is, for the tools.
const REQUEST: &str = "request.json";
/// The most bytes of the selected cells that go with a request.
const CONTEXT: usize = 6_000;

/// What the tools have to know beside the copy.
#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Request {
    /// The file of the open book, once it has one: its documents are beside it.
    pub path: Option<PathBuf>,
    /// Who answers.
    pub by: String,
    /// The questions that are asked.
    pub batch: Batch,
}

/// Writes the copy that a request works on.
pub(crate) fn write_copy(
    folder: &Path,
    tabs: Vec<TabFile>,
    assets: Vec<(String, Arc<[u8]>)>,
    documents: &Documents,
    request: &Request,
) -> Result<(), String> {
    let mut package = Package::default();
    package.tabs = asking::prepared(tabs, &request.batch)?;
    package.assets = assets;
    package
        .add_documents(documents)
        .and_then(|_| package.save_as(&folder.join(COPY), false, Publisher::default()))
        .and_then(|_| fs::write(folder.join(REQUEST), json!(request).to_string()))
        .map_err(copy_failed)
}

/// Whether the tools of this folder are those for the questions of a table.
pub fn is_request(folder: &Path) -> bool {
    folder.join(REQUEST).is_file()
}

/// The tools that work on the copy in a folder. The program of the assistant
/// starts this application again to have them.
pub fn serve(folder: &Path, input: impl BufRead, output: impl Write) -> io::Result<()> {
    let request: Request = serde_json::from_slice(&fs::read(folder.join(REQUEST))?)?;
    let mut copy = None;
    sheet_tools::serve(input, output, false, |name, arguments| {
        let book = match &mut copy {
            Some(copy) => copy,
            None => {
                let package = Package::open(&folder.join(COPY)).map_err(|e| e.to_string())?;
                let mut book = Book::open(&package.tabs);
                book.set_home_of(request.path.as_deref(), &package);
                copy.insert(book)
            }
        };
        let mut arguments = arguments.clone();
        arguments["by"] = request.by.as_str().into();
        request.batch.call(folder, book, name, &arguments)
    })
}

/// Adds a line to a file that the open book reads while it grows.
pub fn add_line(folder: &Path, file: &str, line: &impl Serialize) -> io::Result<()> {
    let mut to = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(file))?;
    writeln!(to, "{}", json!(line))
}

/// The lines of such a file after those that were `taken` already.
pub fn new_lines<T: DeserializeOwned>(
    folder: &Path,
    file: &str,
    taken: &mut usize,
) -> io::Result<Vec<T>> {
    let text = match fs::read_to_string(folder.join(file)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        text => text?,
    };
    // The last line may still be on its way.
    let whole = text.rfind('\n').map_or(0, |end| end + 1);
    let lines: Vec<_> = text[..whole].lines().collect();
    let new = lines[(*taken).min(lines.len())..]
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    *taken = lines.len();
    Ok(new)
}

/// The program that answers now and its model, as an answer names them.
pub fn answerer(cx: &App) -> String {
    let preferences = &cx.global::<Look>().assistants;
    let assistants = cx.global::<Assistants>();
    let Some(provider) = assistants.used(preferences) else {
        return String::new();
    };
    let name = provider.name();
    let connected = assistants.connected(provider);
    let model = connected.and_then(|connected| {
        let choice = preferences.of(provider).offered(&connected.models);
        Some(choice.model(&connected.models)?.name.clone())
    });
    match model {
        Some(model) if !model.starts_with(name.as_ref()) => format!("{name} {model}"),
        Some(model) => model,
        None => name.into(),
    }
}

/// What one request did.
#[derive(Default)]
pub struct Done {
    cells: usize,
    /// The sheets that it added.
    pub added: Vec<u32>,
    names: Vec<String>,
    /// Edits that did not fit the open book any more.
    missed: usize,
    edits: usize,
    /// The state that the last edit left.
    last: Option<u64>,
    /// The sheet that was written last.
    pub sheet: Option<u32>,
}

impl Done {
    /// What the conversation says of it.
    pub fn told(&self) -> Vec<Entry> {
        let count = |key: &'static str, count: usize| {
            let mut args = FluentArgs::new();
            args.set("count", count);
            Entry::Activity(tr_args(key, &args))
        };
        let made = (self.edits > self.missed).then(|| match self.cells {
            0 => Entry::Activity(tr("agent-changed")),
            cells => count("agent-changed-cells", cells),
        });
        let added = self.names.iter().map(|name| {
            let mut args = FluentArgs::new();
            args.set("name", name.as_str());
            Entry::Activity(tr_args("agent-added", &args))
        });
        let missed = (self.missed > 0).then(|| count("agent-missed", self.missed));
        added.chain(made).chain(missed).collect()
    }
}

impl BookView {
    /// What is selected, with what is in it if that is to be sent.
    pub fn agent_context(&mut self, whole: bool, window: &Window, cx: &App) -> Option<Attachment> {
        let words = self.focused_words(window, cx);
        if words.is_some_and(|id| !self.is_note(id)) {
            let (_, words) = self.words_here(window, cx)?;
            return Some(Attachment {
                label: tr("agent-selection"),
                text: words.quote.into(),
            });
        }
        let (id, cells) = self.range()?;
        let label = self.place_label();
        let mut text = String::new();
        if whole {
            let name = format!("{}!{cells}", sheet_core::quote(&self.section_label(id)));
            let show = json!({"name": name, "formulas": true});
            text = sheet_tools::call(&mut self.book, "show", &show).unwrap_or_default();
            if text.len() > CONTEXT {
                text.truncate(text.floor_char_boundary(CONTEXT));
                text.push('…');
            }
        }
        Some(Attachment {
            label,
            text: text.into(),
        })
    }

    /// The cells of a sheet with their results and formulas, for a message of the person.
    pub fn agent_sheet(&mut self, name: &str) -> String {
        let tab = self.book.doc().tabs.iter().find(|tab| tab.name == name);
        let sections = tab.into_iter().flat_map(|tab| tab.sections());
        let names: Vec<_> = sections.map(|one| sheet_core::quote(&one.name)).collect();
        let shown = names.into_iter().filter_map(|name| {
            let show = json!({"name": name, "formulas": true});
            sheet_tools::call(&mut self.book, "show", &show).ok()
        });
        shown.collect::<Vec<_>>().join("\n")
    }

    /// A new request marks what it changes, and not what an earlier one did.
    pub fn forget_changes(&mut self) {
        self.changed.clear();
    }

    /// Makes an edit of the assistant in the open book. All of a request is one
    /// step to undo, unless the person changed something meanwhile.
    pub fn take_edit(
        &mut self,
        changes: &[Value],
        by: &str,
        done: &mut Done,
        cx: &mut Context<Self>,
    ) {
        let state = self.book.state();
        let keys =
            |book: &Book| -> Vec<u32> { book.doc().tabs.iter().map(|tab| tab.key).collect() };
        let before = keys(&self.book);
        let goes_on = done.last == Some(state);
        self.remember_place();
        done.edits += 1;
        let made = self.book.change(&tr("step-assistant"), |book| {
            sheet_tools::repeat(book, changes, by)
        });
        if made.is_err() {
            done.missed += 1;
            return;
        }
        if self.book.state() == state {
            return;
        }
        if goes_on {
            self.book.join_steps();
        }
        done.last = Some(self.book.state());
        done.cells = self.mark_changes();
        let new = keys(&self.book);
        let new = new.into_iter().filter(|key| !before.contains(key));
        done.added.extend(new);
        let doc = self.book.doc();
        // A later edit can give one another name, or take it away again.
        let tabs = doc.tabs.iter();
        let added = tabs.filter(|tab| done.added.contains(&tab.key));
        done.names = added.map(|tab| tab.name.clone()).collect();
        let written = self.book.just_written();
        let sheet = written.first().and_then(|(id, ..)| doc.place(*id));
        done.sheet = sheet.map(|(tab, _)| doc.tabs[tab].key).or(done.sheet);
        self.changed_outside(cx);
    }
}

pub(crate) fn copy_failed(error: io::Error) -> String {
    let mut args = FluentArgs::new();
    args.set("detail", error.to_string());
    tr_args("agent-copy-failed", &args).into()
}
