//! The tools of an assistant. They work on a copy of whole folios, their
//! documents and their sheets, whichever of them the person asked from. The
//! program of the assistant starts Folio again to have them.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{self, BufRead, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use folio_format::{FieldType, Fields, Lists, NumberedLines, parse, table};
use folio_package::FolioDocument;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sheet_core::Book;
use sheet_format::{Package, Publisher};
use sheet_links::{
    links,
    windows::{self, Windows},
};
use sheet_tools::PART;
use shell::agent::{Action, Served, Tool};
use slide_format::Deck;

use crate::{agent_check, agent_screen, explorer::properties::page_label};

const DOCUMENT_GUIDE: &str = include_str!("agent_guide.txt");
/// How the person's Assistant calls the tools it needs most.
const CALLS: &str = include_str!("agent_calls.txt");
const SHEETS_GUIDE: &str = include_str!("agent_sheets.txt");
const SLIDES_GUIDE: &str = include_str!("agent_slides.txt");
const DOCUMENT_FORMAT: &str = include_str!("agent_format.txt");
const SHEETS_FORMAT: &str = "\nHOW SHEETS ARE WRITTEN\n\n";
const SLIDES_FORMAT: &str = "\nHOW A PRESENTATION IS WRITTEN\n\n";
/// For a folio with documents and presentations.
const SLIDES_TOO: &str = "- An edit of a presentation is on its slides at once, and the person can undo all of them with one step. In a document, each edit is a suggestion that the person accepts or rejects.\n";
/// For a folio with documents and sheets.
const BOTH_GUIDE: &str = include_str!("agent_both.txt");
/// For a folio, whose parts can change.
const PARTS_GUIDE: &str = include_str!("agent_parts.txt");
/// What few requests need, beside the documents for the assistant to open.
const HELP_GUIDE: &str = include_str!("agent_help.txt");

/// The files of a copy, beside its documents.
const CONTENTS: &str = "contents.json";
/// The settings and the fields of all files, by their whole names.
const FIELDS: &str = "fields";
const HELP: &str = "help.txt";
const SHEETS: &str = "Sheets.folio";
/// The edits that were made to the sheets and to the list of parts, one on each line.
pub const EDITS: &str = "edits.jsonl";

const DOCUMENT_TOOLS: Served = Served {
    names: &[
        "read", "find", "edit", "set", "check", "look", "open", "adjust",
    ],
    purpose: "You help someone with their document.",
    web: true,
    action: Action::of_tool,
};
const SLIDE_TOOLS: Served = Served {
    names: &["read", "find", "edit", "check", "look", "open", "adjust"],
    purpose: "You help someone with their presentation.",
    web: true,
    action: Action::of_tool,
};
const SHEET_TOOLS: Served = Served {
    names: &[
        "read", "show", "find", "edit", "ask", "check", "query", "look", "open", "adjust",
    ],
    purpose: "You help someone with their sheets.",
    web: true,
    action: Action::of_tool,
};
const FOLIO_TOOLS: Served = Served {
    names: &[
        "read", "show", "find", "edit", "set", "ask", "check", "query", "parts", "look", "open",
        "adjust",
    ],
    purpose: "You help someone with their documents, sheets and presentations.",
    web: true,
    action: Action::of_tool,
};
const ALL_TOOLS: Served = Served {
    names: &[
        "read", "show", "find", "edit", "set", "ask", "check", "query", "look", "open", "adjust",
    ],
    purpose: "You help someone with their documents and sheets.",
    web: true,
    action: Action::of_tool,
};

/// What a folio has, as the assistant and its tools are told.
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Contents {
    /// The name of the folio, which no other one of the copy has.
    pub name: String,
    /// The file of the folio, once it has one: what its sheets read is beside it.
    pub path: Option<PathBuf>,
    /// Who answers.
    pub by: String,
    /// The documents in their order, and the presentations after them.
    pub documents: Vec<Part>,
    /// The one that the person asked from.
    pub front: Option<usize>,
    pub sheets: Vec<String>,
    /// All of the parts in the order of the folio. It is empty for a document that is in none.
    pub order: Vec<PartId>,
    /// The text is a file of its own, without a format, fields and pages.
    pub plain: bool,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Part {
    pub name: String,
    /// Its file in the folio, which a cell of the sheets can name.
    pub file: String,
    /// It is a presentation.
    pub slides: bool,
}

/// One of the parts of a folio.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum PartId {
    /// A document or a presentation, by its place in [`Contents::documents`].
    Text(usize),
    /// A sheet, by its file.
    Sheet(String),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Document,
    Sheet,
    Presentation,
}

/// A place before or after another part.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Beside {
    pub part: PartId,
    pub after: bool,
}

/// What the assistant did to the list of parts.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum PartChange {
    /// A document or a presentation comes last in [`Contents::documents`], and its text is in
    /// the copy. That of a sheet is here.
    Add {
        kind: Kind,
        name: String,
        text: String,
        beside: Option<Beside>,
    },
    Rename {
        part: PartId,
        to: String,
    },
    Move {
        part: PartId,
        beside: Beside,
    },
    /// Whether it is in Support now.
    Support {
        part: PartId,
        is_in: bool,
    },
    /// The person has the last word on this one.
    Delete(PartId),
}

/// A line of [`EDITS`].
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub enum Edit {
    Sheets(Vec<Value>),
    Parts(PartChange),
}

/// What the assistant is given.
pub struct Copy {
    pub contents: Contents,
    pub texts: Vec<String>,
    pub fields: Option<Arc<Fields>>,
    pub sheets: Package,
}

impl Contents {
    /// The file of a document in the copy.
    pub fn file(&self, document: usize) -> String {
        match self.front == Some(document) {
            true => "document.txt".into(),
            false => format!("document-{}.txt", document + 1),
        }
    }

    /// Lists the sheets with these names and files.
    pub fn list_sheets(&mut self, sheets: &[(String, String)]) {
        // Another part may have the same name, but not the same file.
        let is_taken = |name: &str| self.documents.iter().any(|one| one.name == name);
        let names = sheets.iter().map(|(name, file)| match is_taken(name) {
            true => file.clone(),
            false => name.clone(),
        });
        self.sheets = names.collect();
        if self.order.is_empty() {
            return;
        }
        self.order.retain(|part| match part {
            PartId::Text(_) => true,
            PartId::Sheet(file) => sheets.iter().any(|(_, there)| there == file),
        });
        for (_, file) in sheets {
            let part = PartId::Sheet(file.clone());
            if !self.order.contains(&part) {
                self.place(part, None);
            }
        }
    }

    fn kind(&self, part: &PartId) -> Kind {
        match part {
            PartId::Sheet(_) => Kind::Sheet,
            PartId::Text(index) if self.documents[*index].slides => Kind::Presentation,
            PartId::Text(_) => Kind::Document,
        }
    }

    /// Puts a part in its place: beside another one, or after the last of its kind, as a folio
    /// does by itself.
    pub fn place(&mut self, part: PartId, beside: Option<&Beside>) {
        self.order.retain(|one| *one != part);
        let at = match beside {
            Some(beside) => {
                let there = self.order.iter().position(|one| *one == beside.part);
                there.map(|at| at + usize::from(beside.after))
            }
            None => {
                let kind = self.kind(&part);
                let last = self.order.iter().rposition(|one| self.kind(one) == kind);
                last.map(|at| at + 1)
            }
        };
        self.order.insert(at.unwrap_or(self.order.len()), part);
    }

    fn names(&self) -> String {
        let names: Vec<_> = self.documents.iter().map(|one| one.name.as_str()).collect();
        names.join(", ")
    }

    /// The document in which the fields of the folio are suggested.
    pub fn owner(&self) -> Option<usize> {
        let is_document = |index: &usize| !self.documents[*index].slides;
        let front = self.front.filter(is_document);
        front.or_else(|| self.documents.iter().position(|one| !one.slides))
    }

    /// The documents without the presentations.
    fn documents_in_order(&self) -> Vec<usize> {
        let mut all: Vec<_> = match self.order.is_empty() {
            true => (0..self.documents.len()).collect(),
            false => self
                .order
                .iter()
                .filter_map(|part| match part {
                    PartId::Text(index) => Some(*index),
                    PartId::Sheet(_) => None,
                })
                .collect(),
        };
        all.retain(|index| !self.documents[*index].slides);
        all
    }

    fn has_slides(&self) -> bool {
        self.documents.iter().any(|one| one.slides)
    }

    fn parts(&self) -> String {
        let mut parts = String::new();
        for (index, Part { name, slides, .. }) in self.documents.iter().enumerate() {
            let kind = if *slides { "presentation" } else { "document" };
            let front = if self.front == Some(index) {
                ", in front"
            } else {
                ""
            };
            parts += &format!("- the {kind} “{name}”{front}\n");
        }
        for name in &self.sheets {
            parts += &format!("- the sheet “{name}”\n");
        }
        parts
    }
}

/// What the folios of a copy have together.
struct Has {
    documents: bool,
    slides: bool,
    sheets: bool,
    /// There is more than one part, so tools take a name.
    parts: bool,
    /// Parts can come and go, so there are the tools for every kind.
    changes: bool,
    folios: bool,
}

impl Has {
    fn of(folios: &[&Contents]) -> Self {
        let parts = folios
            .iter()
            .map(|one| one.documents.len() + one.sheets.len());
        Self {
            documents: folios.iter().any(|one| one.owner().is_some()),
            slides: folios.iter().any(|one| one.has_slides()),
            sheets: folios.iter().any(|one| !one.sheets.is_empty()),
            parts: parts.sum::<usize>() > 1,
            changes: folios.iter().any(|one| !one.order.is_empty()),
            folios: folios.len() > 1,
        }
    }

    fn served(&self) -> Served {
        match (self.has_texts(), self.sheets) {
            _ if self.changes => FOLIO_TOOLS,
            (_, false) if self.slides && !self.documents => SLIDE_TOOLS,
            (_, false) => DOCUMENT_TOOLS,
            (false, _) => SHEET_TOOLS,
            _ => ALL_TOOLS,
        }
    }

    fn has_texts(&self) -> bool {
        self.documents || self.slides
    }

    /// The tools for the documents and the presentations.
    fn text_tools(&self) -> Vec<Value> {
        let mut tools = document_tools(self.parts);
        let what = match (self.slides, self.documents) {
            (false, _) => return tools,
            (true, false) => "the presentation",
            (true, true) => "the document or the presentation",
        };
        for tool in &mut tools {
            if tool["name"] != "set" {
                let about = tool["description"].as_str().unwrap_or_default();
                tool["description"] = about.replace("the document", what).into();
            }
        }
        let names = self.served().names;
        tools.retain(|tool| names.iter().any(|name| tool["name"] == *name));
        tools
    }

    /// The tools, for a model.
    fn definitions(&self) -> Vec<Value> {
        let mut tools = match self.changes {
            true => {
                let all = Self {
                    documents: true,
                    slides: true,
                    sheets: true,
                    parts: true,
                    ..*self
                };
                let mut tools = all.tools();
                tools.push(parts_tool());
                tools
            }
            false => self.tools(),
        };
        tools.extend(agent_screen::definitions());
        if self.folios {
            for tool in &mut tools {
                tool["inputSchema"]["properties"]["folio"] = json!({"type": "string"});
            }
        }
        tools
    }

    fn tools(&self) -> Vec<Value> {
        let documents = self.text_tools();
        if !self.sheets {
            return documents;
        }
        let sheets = sheet_tools::definitions(false);
        if !self.has_texts() {
            return sheets;
        }
        let named = |tools: &[Value], name: &str| {
            let mut tools = tools.iter();
            tools.find(|tool| tool["name"] == name).cloned()
        };
        // Those of the screen come after these.
        let both = ALL_TOOLS.names.iter().filter_map(|name| {
            match (named(&documents, name), named(&sheets, name)) {
                (Some(document), Some(sheet)) => Some(together(document, &sheet)),
                (Some(document), None) if *name == "set" => Some(with_source(document)),
                (one, other) => one.or(other),
            }
        });
        both.collect()
    }
}

/// What Folio lends to the person's Assistant: the tools for every kind of part. Those that
/// change something say so.
pub fn lent() -> Vec<Tool> {
    let all = Has {
        documents: true,
        slides: true,
        sheets: true,
        parts: true,
        changes: true,
        folios: true,
    };
    let tools = all.definitions().into_iter().map(|mut tool| {
        let name = tool["name"].as_str().unwrap_or_default().to_owned();
        Tool {
            kind: match name.as_str() {
                "edit" | "set" | "parts" => "WRITE",
                _ => "READ",
            },
            description: tool["description"].as_str().unwrap_or_default().to_owned(),
            input_schema: tool["inputSchema"].take(),
            name,
        }
    });
    tools.collect()
}

/// The tools that reach these folios.
pub fn served(folios: &[&Contents]) -> Served {
    Has::of(folios).served()
}

/// How to go about what the person has in front.
fn first_guide(folios: &[&Contents]) -> &'static str {
    let has = Has::of(folios);
    match folios[0].front.map(|front| &folios[0].documents[front]) {
        Some(front) if front.slides => SLIDES_GUIDE,
        Some(_) => DOCUMENT_GUIDE,
        None if has.sheets => SHEETS_GUIDE,
        None if has.documents => DOCUMENT_GUIDE,
        None => SLIDES_GUIDE,
    }
}

/// What the person's Assistant reads beside a message, in `room` characters: how to call the
/// tools, and what the part in front says. It is a document or a presentation of the first of
/// these, or this sheet with its cells.
pub fn message_guide(folios: &[&Copy], sheet: Option<(String, String)>, room: usize) -> String {
    let contents: Vec<_> = folios.iter().map(|one| &one.contents).collect();
    let (first, has) = (folios[0], Has::of(&contents));
    let mut guide = format!("\n\n{}{CALLS}", first_guide(&contents));
    if has.parts || has.folios {
        guide += "\nTHE PARTS\n";
        for one in &contents {
            guide += &format!("The folio “{}”:\n{}", one.name, one.parts());
        }
    }
    let left = |guide: &str| room.saturating_sub(guide.chars().count());
    if let Some((name, cells)) = sheet {
        guide += &format!("\nTHE SHEET “{name}” IN FRONT, AS `show` GIVES IT\n\n");
        let left = left(&guide);
        match cells.chars().count() > left {
            true => {
                let more = "\n[More follows: `show` it by its section.]";
                let fits = left.saturating_sub(more.len());
                guide.extend(cells.chars().take(fits));
                guide += more;
            }
            false => guide += &cells,
        }
    } else if let Some(front) = contents[0].front {
        let Part { name, slides, .. } = &contents[0].documents[front];
        let kind = if *slides { "PRESENTATION" } else { "DOCUMENT" };
        guide += &format!("\nTHE {kind} “{name}” IN FRONT, AS `read` GIVES IT\n\n");
        // What it says at its end of the lines that follow fits too.
        let size = left(&guide).saturating_sub(100);
        match first.texts[front].trim().is_empty() {
            true => guide += "It is empty.",
            false => {
                guide +=
                    &read(&first.texts[front], &first.numbers(front), 1, size).unwrap_or_default()
            }
        }
    }
    guide
}

/// What the assistant is told before the conversation about these folios. The
/// first of them is the one that the person asked from.
pub fn guide(folios: &[&Contents]) -> String {
    let has = Has::of(folios);
    let first = folios[0];
    let mut guide = first_guide(folios).to_owned();
    if has.documents && !folios.iter().all(|one| one.plain) {
        guide += DOCUMENT_FORMAT;
    }
    if has.slides {
        guide = guide + SLIDES_FORMAT + slide_format::GUIDE;
    }
    if has.sheets {
        guide = guide + SHEETS_FORMAT + sheet_tools::GUIDE;
    }
    if has.changes {
        guide += PARTS_GUIDE;
    }
    guide += agent_screen::GUIDE;
    if !has.parts && !has.folios && !has.changes {
        return guide;
    }
    if has.folios {
        guide += "\n# The folios\n\nThe person gave you these folios to work with. Your tools reach all of their parts, and nothing else. Name a folio and a part to the reader by their names.\n";
        for one in folios {
            guide += &format!("\nThe folio “{}”:\n{}", one.name, one.parts());
        }
        guide += &format!(
            "\nEvery tool takes the name of a \"folio\". Without one it is about “{}”. What a document and the sheets have in common, such as {{{{price}}}} or {{from=Payments}}, is always of one folio: what one folio needs from another, you read there and write here.\n",
            first.name
        );
    } else {
        guide += "\n# The folio\n\nWhat the person has in front is one part of a folio, and your tools reach all of them. Name a part to the reader by its name. The parts:\n";
        guide += &first.parts();
    }
    guide += "\"read\", \"find\" and \"edit\" take the name of a part. ";
    guide += match (first.front, first.sheets.is_empty()) {
        (Some(_), _) => "Without one they are about the part in front.\n",
        (None, false) => "Without one they are about the sheets.\n",
        (None, true) => "\n",
    };
    if has.documents && has.sheets {
        guide += BOTH_GUIDE;
    }
    if has.documents && has.slides {
        guide += SLIDES_TOO;
    }
    guide
}

/// Where a folio of a copy is. The first has the whole folder, with a folder in
/// it for each of the others.
pub fn place_of(folder: &Path, folio: usize) -> PathBuf {
    match folio {
        0 => folder.to_owned(),
        _ => folder.join(format!("folio-{}", folio + 1)),
    }
}

fn parts_tool() -> Value {
    let part = json!({"type": "string"});
    json!({
        "name": "parts",
        "description": "Add, rename, move or delete a whole document, sheet or presentation of the folio. `name` is that of the part, or the name of the new one. `add` takes its `kind`, and `text` if you have it. `rename` takes the new name in `to`. `move` takes in `before` or `after` the name of the part that it goes beside, and so can `add`; with `to` \"support\" it goes in Support, and with \"main\" it comes out. `delete` asks the person first.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["add", "rename", "move", "delete"]},
                "name": part,
                "kind": {"type": "string", "enum": ["document", "sheet", "presentation"]},
                "text": part,
                "to": part,
                "before": part,
                "after": part,
            },
            "required": ["action", "name"],
        },
    })
}

/// The tools for documents. With `named` there are other parts too.
fn document_tools(named: bool) -> Vec<Value> {
    let tool = |name: &str, about: &str, mut properties: Value, required: &[&str]| {
        if named && matches!(name, "find" | "edit") {
            properties["name"] = json!({"type": "string"});
        }
        json!({
            "name": name,
            "description": about,
            "inputSchema": {"type": "object", "properties": properties, "required": required},
        })
    };
    vec![
        tool(
            "read",
            "Read the document, or with `name` another one or a file that the guide names. A long one comes in parts: each says at its end from which line to read on, which you give as `from`.",
            json!({"name": {"type": "string"}, "from": {"type": "integer"}}),
            &[],
        ),
        tool(
            "find",
            "Show each line of the document that contains `text`, ignoring case and what makes words bold, italic, coloured or a link, as it is written, after its line number and, in brackets, the clause number that it prints. Each line is one paragraph, heading or table row. When there are too many, the answer says the line to go on from, which you give as `from`.",
            json!({"text": {"type": "string"}, "from": {"type": "integer"}}),
            &["text"],
        ),
        tool(
            "edit",
            "Replace `old_text` with `new_text`. `old_text` must occur exactly once in the document, so include enough surrounding text, or set `replace_all`. With an empty `old_text`, `new_text` is added at the end: this is how an empty document is written. In place of these, `changes` makes several replacements at once, all or none: [{\"old\": text, \"new\": text}], and \"all\": true for one that is made everywhere.",
            json!({
                "old_text": {"type": "string"},
                "new_text": {"type": "string"},
                "replace_all": {"type": "boolean"},
                "changes": {"type": "array", "items": {"type": "object"}},
            }),
            &[],
        ),
        tool(
            "set",
            "Suggest a value for a page setting or a field of the document. The guide says which names and values there are. Set several at once with `changes`: [{\"name\": \"paper\", \"value\": \"a4\"}, ...].",
            json!({
                "name": {"type": "string"},
                "value": {"type": "string"},
                "changes": {"type": "array", "items": {"type": "object"}},
            }),
            &[],
        ),
        tool(
            "check",
            "List broken references, fields without a value and calculations that fail.",
            json!({}),
            &[],
        ),
    ]
}

/// The tool that sets a field, where there are sheets that can have its value.
fn with_source(mut set: Value) -> Value {
    let about = set["description"].as_str().unwrap_or_default();
    set["description"] = format!(
        "{about} With `from` in place of `value`, a field has what a cell of the sheets has, such as Terms!Price, and follows it. `changes` takes that too: {{\"name\": \"price\", \"from\": \"Terms!Price\"}}."
    )
    .into();
    set["inputSchema"]["properties"]["from"] = json!({"type": "string"});
    set
}

/// One tool that does what it does for a document and for the sheets.
fn together(mut document: Value, sheet: &Value) -> Value {
    let about = |tool: &Value| tool["description"].as_str().unwrap_or_default().to_owned();
    document["description"] = format!(
        "For a document: {}\nFor the sheets: {}",
        about(&document),
        about(sheet)
    )
    .into();
    let schema = &mut document["inputSchema"];
    for (name, property) in sheet["inputSchema"]["properties"].as_object().unwrap() {
        schema["properties"][name] = property.clone();
    }
    let needed = |schema: &Value, name: &Value| {
        let required = schema["required"].as_array();
        required.is_some_and(|required| required.contains(name))
    };
    let required = schema["required"].as_array().unwrap().iter();
    let required = required.filter(|name| needed(&sheet["inputSchema"], name));
    schema["required"] = required.cloned().collect();
    document
}

impl Copy {
    /// The clause numbers that a document prints, by the index of their line.
    fn numbers(&self, document: usize) -> HashMap<usize, String> {
        if self.contents.plain || self.contents.documents[document].slides {
            return HashMap::new();
        }
        let order = self.contents.documents_in_order();
        let before = order.iter().take_while(|one| **one != document);
        let parsed: Vec<_> = before
            .chain([&document])
            .map(|index| parse(&self.texts[*index]))
            .collect();
        let lists = match parsed.iter().all(|text| text.record_sources().is_empty()) {
            true => Lists::new(),
            false => links::lists(&Book::open(&self.sheets.tabs), &parsed),
        };
        let fields = self.fields.as_deref().cloned().unwrap_or_default();
        agent_check::numbers(&parsed, &lists, &fields)
    }

    pub fn write(&self, folder: &Path) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        let contents = &self.contents;
        fs::write(folder.join(CONTENTS), json!(contents).to_string())?;
        for (index, text) in self.texts.iter().enumerate() {
            fs::write(folder.join(contents.file(index)), text)?;
        }
        // A folio without documents can get one.
        let has_texts = !contents.documents.is_empty() || !contents.order.is_empty();
        if has_texts && !contents.plain {
            let fields = self.fields.as_deref().cloned().unwrap_or_default();
            fs::write(folder.join(FIELDS), fields.to_json())?;
        }
        if (contents.owner().is_some() || !contents.order.is_empty()) && !contents.plain {
            fs::write(folder.join(HELP), HELP_GUIDE)?;
        }
        // The first sheet of a folio can ask what its documents say.
        if self.sheets.has_parts() {
            let mut sheets = self.sheets.clone();
            sheets.save_as(&folder.join(SHEETS), false, Publisher::default())?;
        }
        Ok(())
    }

    /// The texts, as they are in their files, and the fields as the assistant left them. The
    /// texts that it added are among them before it says so in [`EDITS`].
    pub fn read_back(&self, folder: &Path) -> io::Result<(Vec<String>, Option<Arc<Fields>>)> {
        let mut texts = Vec::new();
        loop {
            let path = folder.join(self.contents.file(texts.len()));
            if texts.len() >= self.contents.documents.len() && !path.exists() {
                break;
            }
            texts.push(read_file(&path)?);
        }
        let json = folder.join(FIELDS);
        let fields = match json.exists() {
            true => {
                let json = read_file(&json)?;
                let fields = Fields::from_json(json.as_bytes()).map_err(io::Error::other)?;
                Some(Arc::new(fields))
            }
            false => self.fields.clone(),
        };
        Ok((texts, fields))
    }
}

fn read_file(path: &Path) -> io::Result<String> {
    // A link could lead to a file that the assistant itself may not read.
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    fs::read_to_string(path)
}

/// What the assistant wrote, as the editor has text.
pub fn written_text(copy: &str, sent: &str) -> String {
    let copy = copy.replace("\r\n", "\n");
    let copy = copy.strip_prefix('\u{feff}').unwrap_or(&copy);
    // Tools that write files like to end them with a line ending.
    let copy = match copy.strip_suffix('\n') {
        Some(trimmed) if !sent.ends_with('\n') => trimmed,
        _ => copy,
    };
    copy.to_owned()
}

/// Serves the tools for the copy in a folder until the input ends.
pub fn serve(folder: &Path, input: impl BufRead, output: impl Write) -> io::Result<()> {
    let folders = (0..).map(|folio| place_of(folder, folio));
    let mut folios = Vec::new();
    for folder in folders.take_while(|folder| folder.join(CONTENTS).is_file()) {
        folios.push(Tools {
            contents: serde_json::from_slice(&fs::read(folder.join(CONTENTS))?)?,
            folder,
            taught: Vec::new(),
            leaving: Vec::new(),
            sheets: None,
            follow: links::Follow::default(),
            renames: Vec::new(),
            edited: false,
        });
    }
    let contents: Vec<_> = folios.iter().map(|folio| &folio.contents).collect();
    let has = Has::of(&contents);
    let definitions = has.definitions();
    let mut taught = Vec::new();
    for (is_there, kind) in [
        (has.documents, Kind::Document),
        (has.sheets, Kind::Sheet),
        (has.slides, Kind::Presentation),
    ] {
        taught.extend(is_there.then_some(kind));
    }
    for folio in &mut folios {
        folio.taught.clone_from(&taught);
    }
    sheet_tools::serve_tools(input, output, &definitions, "", |name, arguments| {
        match agent_screen::is_tool(name) {
            true => agent_screen::ask(folder, name, arguments),
            false => call(&mut folios, name, arguments),
        }
    })
}

/// Calls a tool for the folio that it names, or for the one asked from.
fn call(folios: &mut [Tools], tool: &str, arguments: &Value) -> Result<String> {
    let text = |key: &str| {
        let text = arguments[key].as_str().map(str::trim);
        text.filter(|text| !text.is_empty())
    };
    let folio = text("folio").filter(|_| folios.len() > 1);
    let names = |folios: &[Tools]| {
        let names: Vec<_> = folios
            .iter()
            .map(|one| one.contents.name.as_str())
            .collect();
        names.join(", ")
    };
    if let Some(name) = folio {
        let is_it = |one: &Tools| one.contents.name.to_lowercase() == name.to_lowercase();
        return match folios.iter().position(is_it) {
            Some(index) => folios[index].call(tool, arguments),
            None => Err(format!(
                "There is no folio named {name}, only {}.",
                names(folios)
            )),
        };
    }
    if tool == "check" && folios.len() > 1 {
        let mut found = String::new();
        for folio in folios {
            let said = folio.call(tool, arguments)?;
            found += &format!("The folio “{}”:\n{said}\n", folio.contents.name);
        }
        return Ok(found);
    }
    // The same is in all of them that have documents.
    let help = (text("name") == Some(HELP)).then(|| {
        let has_help = |one: &Tools| one.folder.join(HELP).is_file();
        folios.iter().position(has_help)
    });
    folios[help.flatten().unwrap_or(0)].call(tool, arguments)
}

type Result<T, E = String> = std::result::Result<T, E>;

struct Tools {
    folder: PathBuf,
    contents: Contents,
    /// Opened when they are first needed.
    sheets: Option<(Package, Book)>,
    /// The sheets have something else now than the documents show.
    edited: bool,
    /// The kinds of parts whose format the assistant was told.
    taught: Vec<Kind>,
    /// The parts that the person is asked to let go.
    leaving: Vec<PartId>,
    /// The places that the slides name, and how edits of the sheets write those now.
    follow: links::Follow,
    renames: Vec<BTreeMap<String, String>>,
}

enum Place {
    Document(usize),
    File(&'static str),
    /// The settings, or one file of fields, as the folio has it.
    Entry(String),
    Sheets,
}

fn failed(error: io::Error) -> String {
    error.to_string()
}

impl Tools {
    fn call(&mut self, tool: &str, arguments: &Value) -> Result<String> {
        let text = |key: &str| arguments[key].as_str();
        let name = text("name").map(str::trim).filter(|name| !name.is_empty());
        let from = arguments["from"].as_u64().unwrap_or(1).max(1) as usize;
        match tool {
            "read" | "find" => {
                // As it prints, a document is what the sheets read.
                let place = match arguments["printed"] == true {
                    true => Place::Sheets,
                    false => self.place(name)?,
                };
                let (text_there, numbers) = match place {
                    Place::Sheets => {
                        let said = self.in_sheets(tool, arguments);
                        // What was written since prints nothing yet, so its text is all there is.
                        if said.is_err()
                            && arguments["printed"] == true
                            && matches!(self.place(name), Ok(Place::Document(_)))
                        {
                            let mut plain = arguments.clone();
                            plain["printed"] = Value::Null;
                            return self.call(tool, &plain);
                        }
                        return said;
                    }
                    // The spaces of its lines matter, so nothing stands beside them.
                    Place::Document(index) if tool == "read" && self.is_slides(index) => {
                        (self.text(index)?, HashMap::new())
                    }
                    Place::Document(index) => {
                        let numbers = self.numbers(index)?;
                        (self.shown(index)?, numbers)
                    }
                    Place::Entry(ref name) => {
                        let fields = self.shown_fields()?;
                        let mut entries = fields.entries();
                        let bytes = entries.find(|(entry, _)| entry == name);
                        let bytes = bytes.ok_or_else(|| format!("There is no {name}."))?.1;
                        let json = String::from_utf8(bytes.into_owned());
                        (json.map_err(|error| error.to_string())?, HashMap::new())
                    }
                    Place::File(FIELDS) => {
                        let json = self.shown_fields()?.to_json();
                        let json = String::from_utf8(json).map_err(|error| error.to_string())?;
                        (json, HashMap::new())
                    }
                    Place::File(file) => {
                        let text = fs::read_to_string(self.folder.join(file)).map_err(failed)?;
                        (text, HashMap::new())
                    }
                };
                match (tool, text("text")) {
                    ("read", _) => read(&text_there, &numbers, from, PART),
                    (_, Some(wanted)) => {
                        let lines = match place {
                            Place::Document(index) if !self.is_slides(index) => {
                                NumberedLines::of(&parse(&text_there))
                            }
                            _ => NumberedLines::default(),
                        };
                        find(&text_there, (&lines, &numbers), wanted, from)
                    }
                    (_, None) => Err("Give text.".to_owned()),
                }
            }
            "edit" => self.edit_part(name, arguments),
            "set" => self.set(arguments),
            "check" => self.check(),
            "parts" => self.change_parts(arguments),
            _ => self.in_sheets(tool, arguments),
        }
    }

    /// Edits the part with this name: a document or a presentation, or the sheets. Whichever it
    /// is, one replacement can stand by itself and several in `changes`.
    fn edit_part(&mut self, name: Option<&str>, arguments: &Value) -> Result<String> {
        let text = |key: &str| arguments[key].as_str().unwrap_or_default();
        // Some models give every property, also those that say nothing.
        let one = [text("old_text"), text("new_text")];
        let one = one.iter().any(|text| !text.is_empty()).then(
            || json!({"old": one[0], "new": one[1], "all": arguments["replace_all"] == true}),
        );
        let given = match &arguments["changes"] {
            Value::Null => Vec::new(),
            _ => sheet_tools::changes_of(arguments)?,
        };
        let mut changes = match (one, given.is_empty()) {
            (Some(_), false) => {
                return Err("Give old_text and new_text, or `changes`, not both.".to_owned());
            }
            (Some(one), true) => vec![one],
            (None, false) => given.into_iter().map(as_replacement).collect(),
            (None, true) => return Err("Give old_text and new_text, or `changes`.".to_owned()),
        };
        let is_text = |change: &Value| change["new"].is_string();
        let stands_alone = arguments["changes"].as_array().is_none_or(Vec::is_empty);
        let documents = &self.contents.documents;
        let index = match (name, self.contents.front) {
            // What only the sheets know is theirs, whatever the name.
            _ if !changes.iter().any(is_text) => None,
            (None, _) if !stands_alone && !self.contents.sheets.is_empty() => None,
            (None, None) if documents.len() > 1 => {
                let names = self.contents.names();
                return Err(format!("Say in `name` which document: {names}."));
            }
            (None, None) if !documents.is_empty() => Some(0),
            _ => match self.place(name)? {
                Place::Document(index) => Some(index),
                Place::File(file) => return Err(format!("{file} cannot be edited. Use `set`.")),
                Place::Entry(file) => return Err(format!("{file} cannot be edited. Use `set`.")),
                Place::Sheets => None,
            },
        };
        if let Some(index) = index {
            let changes = changes.iter().map(|change| {
                Some(Replacement {
                    old: change["old"].as_str().unwrap_or_default(),
                    new: change["new"].as_str()?,
                    all: change["all"] == true,
                })
            });
            let changes: Option<Vec<_>> = changes.collect();
            let name = &self.contents.documents[index].name;
            let changes = changes.ok_or_else(|| {
                format!("“{name}” is a text: each change to it is {{\"old\": text, \"new\": text}}. Change the sheets in an edit of their own.")
            })?;
            return self.edit(index, &changes);
        }
        if let Some(name) = name
            && changes.iter().any(is_text)
        {
            let (_, book) = self.sheets()?;
            let mut tabs = book.doc().tabs.iter();
            let is_it = |one: &str| one.to_lowercase() == name.to_lowercase();
            if tabs.any(|tab| is_it(&tab.name) || is_it(&tab.file)) {
                for change in changes.iter_mut().filter(|change| is_text(change)) {
                    if change["sheet"].is_null() {
                        change["sheet"] = name.into();
                    }
                }
            } else if book.doc().named(name).is_none() {
                self.part(name)?;
            }
        }
        self.edit_sheets(changes.clone()).map_err(|problem| {
            let texts = self.texts().unwrap_or_default();
            let is_there = |text: &String| {
                let mut olds = changes.iter().filter_map(|change| change["old"].as_str());
                olds.any(|old| !old.is_empty() && text.contains(old))
            };
            match texts.iter().position(is_there) {
                Some(index) if name.is_none() => format!(
                    "{problem}\nThat text is in “{}”: give it as `name`.",
                    self.contents.documents[index].name
                ),
                _ => problem,
            }
        })
    }

    /// Sets one field or page setting, or each of `changes`. How numbers look and the spelling
    /// need the language, which nobody thinks of.
    fn set(&mut self, arguments: &Value) -> Result<String> {
        let mut said = self.set_all(arguments)?;
        if self
            .fields()
            .is_some_and(|fields| fields.language().is_none())
        {
            said += "\nThe folio does not say its language yet. If its text is not in English, set `language` too, such as es-ES: numbers and spelling follow it.";
        }
        Ok(said)
    }

    fn set_all(&mut self, arguments: &Value) -> Result<String> {
        if arguments["changes"].is_null() || arguments["changes"] == json!([]) {
            return self.set_one(arguments);
        }
        let changes = sheet_tools::changes_of(arguments)?;
        let (mut said, mut wrong) = (String::new(), String::new());
        for change in &changes {
            let name = change["name"].as_str().unwrap_or_default();
            match self.set_one(change) {
                Ok(done) => said += &format!("{name}: {done}\n"),
                Err(problem) => wrong += &format!("{name}: {problem}\n"),
            }
        }
        match (said.is_empty(), wrong.is_empty()) {
            (true, _) => Err(wrong),
            (false, true) => Ok(said),
            (false, false) => Ok(format!("{said}\nNot set:\n{wrong}")),
        }
    }

    fn set_one(&mut self, arguments: &Value) -> Result<String> {
        let text = |key: &str| match &arguments[key] {
            Value::String(text) => Some(text.trim().to_owned()),
            Value::Number(number) => Some(number.to_string()),
            Value::Bool(yes) => Some(if *yes { "yes" } else { "no" }.to_owned()),
            _ => None,
        };
        let source = text("from").filter(|from| !from.is_empty());
        let source = source.filter(|_| !self.contents.sheets.is_empty());
        let name = text("name").filter(|name| !name.is_empty());
        let (name, value) = match (name, text("value"), source) {
            // An empty value beside a source says nothing.
            (Some(name), value, Some(from)) if value.as_deref().unwrap_or_default().is_empty() => {
                return self.set_source(&name, &from);
            }
            (Some(_), Some(_), Some(_)) => return Err("Give value or from, not both.".to_owned()),
            (Some(name), Some(value), None) => (name, value),
            _ => return Err("Give name, and value or from.".to_owned()),
        };
        let owner = self.contents.owner();
        let mut fields = owner
            .and_then(|_| self.fields())
            .ok_or("This document has no page settings and no fields.")?;
        let texts = self.texts()?;
        let is_used = |name: &str| {
            let mut texts = texts.iter();
            texts.any(|text| parse(text).fields().any(|field| field.name == name))
        };
        let said = agent_check::set(&mut fields, &name, &value, is_used)?;
        fs::write(self.folder.join(FIELDS), fields.to_json()).map_err(failed)?;
        Ok(said)
    }

    /// What a name is about, or what is in front without one.
    fn place(&self, name: Option<&str>) -> Result<Place> {
        let Contents {
            documents, sheets, ..
        } = &self.contents;
        let Some(name) = name else {
            return match self.contents.front {
                Some(front) => Ok(Place::Document(front)),
                None if !sheets.is_empty() => Ok(Place::Sheets),
                None if documents.len() == 1 => Ok(Place::Document(0)),
                None => Err(format!(
                    "Say in `name` which document: {}.",
                    self.contents.names()
                )),
            };
        };
        let same = |document: &Part| {
            document.name.to_lowercase() == name.to_lowercase() || document.file == name
        };
        if let Some(index) = documents.iter().position(same) {
            return Ok(Place::Document(index));
        }
        if Fields::is_entry(name) && self.folder.join(FIELDS).is_file() {
            return Ok(Place::Entry(name.to_owned()));
        }
        let mut files = [FIELDS, HELP].into_iter();
        if let Some(file) = files.find(|file| *file == name && self.folder.join(file).is_file()) {
            return Ok(Place::File(file));
        }
        if sheets.is_empty() {
            let names = self.contents.names();
            return Err(format!("There is no document named {name}, only {names}."));
        }
        Ok(Place::Sheets)
    }

    fn is_slides(&self, document: usize) -> bool {
        self.contents.documents[document].slides
    }

    fn text(&self, document: usize) -> Result<String> {
        let path = self.folder.join(self.contents.file(document));
        fs::read_to_string(path).map_err(failed)
    }

    fn texts(&self) -> Result<Vec<String>> {
        (0..self.contents.documents.len())
            .map(|document| self.text(document))
            .collect()
    }

    fn fields(&self) -> Option<Fields> {
        let json = fs::read(self.folder.join(FIELDS)).ok()?;
        Fields::from_json(&json).ok()
    }

    fn sheets(&mut self) -> Result<&mut (Package, Book)> {
        if self.sheets.is_none() {
            let path = self.folder.join(SHEETS);
            let package = match path.is_file() {
                true => Package::open(&path).map_err(failed)?,
                false => Package::default(),
            };
            let mut book = Book::open(&package.tabs);
            book.set_home_of(self.contents.path.as_deref(), &package);
            self.sheets = Some((package, book));
        }
        Ok(self.sheets.as_mut().expect("it was just opened"))
    }

    /// A document as it is when it has followed the edits of the sheets. The
    /// copy of its text has none of that, since the open document follows them
    /// by itself and nobody has to decide on it.
    fn shown(&mut self, document: usize) -> Result<String> {
        let text = self.text(document)?;
        if !self.edited || self.is_slides(document) {
            return Ok(text);
        }
        let (_, book) = self.sheets()?;
        let update = links::update(book, &Fields::default(), &[&text]);
        Ok(links::with_edits(&text, &update.texts[0]))
    }

    fn shown_fields(&mut self) -> Result<Fields> {
        let fields = self.fields().unwrap_or_default();
        if !self.edited {
            return Ok(fields);
        }
        let (_, book) = self.sheets()?;
        Ok(links::update(book, &fields, &[]).fields.unwrap_or(fields))
    }

    fn numbers(&mut self, document: usize) -> Result<HashMap<usize, String>> {
        if self.contents.plain {
            return Ok(HashMap::new());
        }
        if self.is_slides(document) {
            return Ok(Deck::parse(&self.text(document)?).slides_of_lines());
        }
        // They go on from one document to the next.
        let mut texts = Vec::new();
        for index in self.contents.documents_in_order() {
            texts.push(self.text(index)?);
            if index == document {
                break;
            }
        }
        let fields = self.fields().unwrap_or_default();
        let parsed: Vec<_> = texts.iter().map(|text| parse(text)).collect();
        let lists = match parsed.iter().all(|text| text.record_sources().is_empty()) {
            true => Lists::new(),
            false => links::lists(&self.sheets()?.1, &parsed),
        };
        Ok(agent_check::numbers(&parsed, &lists, &fields))
    }

    /// The part with this name or file.
    fn part(&mut self, name: &str) -> Result<PartId> {
        let is_it =
            |one: &str, file: &str| one.to_lowercase() == name.to_lowercase() || file == name;
        let documents = &self.contents.documents;
        if let Some(index) = documents.iter().position(|one| is_it(&one.name, &one.file)) {
            return Ok(PartId::Text(index));
        }
        if !self.contents.sheets.is_empty() {
            let (_, book) = self.sheets()?;
            let mut tabs = book.doc().tabs.iter();
            if let Some(tab) = tabs.find(|tab| is_it(&tab.name, &tab.file)) {
                return Ok(PartId::Sheet(tab.file.clone()));
            }
        }
        let documents = self.contents.documents.iter().map(|one| &one.name);
        let names: Vec<_> = documents.chain(&self.contents.sheets).cloned().collect();
        Err(format!(
            "There is no part named {name}, only {}.",
            names.join(", ")
        ))
    }

    /// A name that a part can get.
    fn new_name(&mut self, name: &str, of: Option<&PartId>) -> Result<()> {
        let mut any = FolioDocument::new("any.fdoc".into()).map_err(failed)?;
        any.rename(name).map_err(failed)?;
        match self.part(name) {
            Ok(there) if Some(&there) != of => {
                Err(format!("There is a part named {name} already."))
            }
            _ => Ok(()),
        }
    }

    /// How a kind of part is written, when there was none of it before.
    fn teach(&mut self, kind: Kind) -> String {
        if self.taught.contains(&kind) {
            return String::new();
        }
        self.taught.push(kind);
        let guide = match kind {
            Kind::Document => DOCUMENT_FORMAT.to_owned(),
            Kind::Sheet => SHEETS_FORMAT.to_owned() + sheet_tools::GUIDE,
            Kind::Presentation => SLIDES_FORMAT.to_owned() + slide_format::GUIDE,
        };
        let both = [Kind::Document, Kind::Sheet];
        let is_both = both.contains(&kind) && both.iter().all(|one| self.taught.contains(one));
        format!("\n{guide}{}", if is_both { BOTH_GUIDE } else { "" })
    }

    fn change_parts(&mut self, arguments: &Value) -> Result<String> {
        let text = |key: &str| {
            let text = arguments[key].as_str().map(str::trim);
            text.filter(|text| !text.is_empty())
        };
        if self.contents.order.is_empty() {
            return Err("This document is in no folio, so it has no other parts.".to_owned());
        }
        let name = text("name").ok_or("Give the name of the part.")?;
        let beside = match (text("before"), text("after")) {
            (None, None) => None,
            (Some(_), Some(_)) => return Err("Give before or after, not both.".to_owned()),
            (before, after) => Some(Beside {
                part: self.part(before.or(after).unwrap_or_default())?,
                after: after.is_some(),
            }),
        };
        match text("action") {
            Some("add") => {
                let kind = serde_json::from_value(arguments["kind"].clone());
                let kind = kind.map_err(|_| "Give a kind: document, sheet or presentation.")?;
                self.new_name(name, None)?;
                // The spaces at its ends may mean something.
                let written = arguments["text"].as_str().unwrap_or_default();
                self.add_part(kind, name, written, beside)
            }
            Some("rename") => {
                let to = text("to").ok_or("Give the new name in `to`.")?;
                let part = self.part(name)?;
                self.new_name(to, Some(&part))?;
                match &part {
                    PartId::Text(index) => self.contents.documents[*index].name = to.to_owned(),
                    PartId::Sheet(file) => {
                        self.edit_book(&json!([{"rename": file, "to": to}]))?;
                    }
                }
                let to = to.to_owned();
                let said = format!("“{name}” is called “{to}” now.");
                self.note(PartChange::Rename { part, to })?;
                Ok(said)
            }
            Some("move") => {
                let part = self.part(name)?;
                if let (None, Some(to @ ("support" | "main"))) = (&beside, text("to")) {
                    let is_in = to == "support";
                    self.note(PartChange::Support { part, is_in })?;
                    return Ok("Moved.".to_owned());
                }
                let beside = beside.ok_or(
                    "Say in `before` or `after` which part it goes beside, or `to`: support or main.",
                )?;
                if beside.part == part {
                    return Err("A part cannot go beside itself.".to_owned());
                }
                self.contents.place(part.clone(), Some(&beside));
                self.note(PartChange::Move { part, beside })?;
                Ok("Moved.".to_owned())
            }
            Some("delete") => {
                let part = self.part(name)?;
                if !self.leaving.contains(&part) {
                    if self.contents.order.len() <= self.leaving.len() + 1 {
                        return Err("A folio needs at least one part.".to_owned());
                    }
                    self.leaving.push(part.clone());
                    self.note(PartChange::Delete(part))?;
                }
                Ok(format!(
                    "The person is asked below your answer whether to delete “{name}”. Until they agree it is still there."
                ))
            }
            _ => Err("Give an action: add, rename, move or delete.".to_owned()),
        }
    }

    fn note(&self, change: PartChange) -> Result<()> {
        sheet_view::add_line(&self.folder, EDITS, &Edit::Parts(change)).map_err(failed)
    }

    fn add_part(
        &mut self,
        kind: Kind,
        name: &str,
        text: &str,
        beside: Option<Beside>,
    ) -> Result<String> {
        let change = |text: &str| PartChange::Add {
            kind,
            name: name.to_owned(),
            text: text.to_owned(),
            beside: beside.clone(),
        };
        let mut said = format!("Added “{name}”.");
        if kind == Kind::Sheet {
            let wrong = self.edit_book(&json!([{"new_sheet": name, "text": text}]))?;
            let part = self.part(name)?;
            if beside.is_some() {
                self.contents.place(part, beside.as_ref());
            }
            self.note(change(text))?;
            if !text.trim().is_empty() {
                said = format!("{said}\n{wrong}");
            }
            return Ok(said + &self.teach(kind));
        }
        let index = self.contents.documents.len();
        let slides = kind == Kind::Presentation;
        let first = if slides { slide_format::NEW } else { "" };
        fs::write(self.folder.join(self.contents.file(index)), first).map_err(failed)?;
        let extension = if slides { "fslides" } else { "fdoc" };
        self.contents.documents.push(Part {
            name: name.to_owned(),
            file: format!("{name}.{extension}"),
            slides,
        });
        self.contents.place(PartId::Text(index), beside.as_ref());
        self.note(change(""))?;
        if !text.trim().is_empty() {
            said += "\n";
            let whole = Replacement {
                old: first,
                new: text,
                all: false,
            };
            said += &match self.edit(index, &[whole]) {
                Ok(edited) => edited,
                Err(problem) => format!("It is empty, because its text cannot be used: {problem}"),
            };
        }
        Ok(said + &self.teach(kind))
    }

    /// The names that the lines of the other documents have.
    fn labels_beside(&self, document: usize) -> Result<Vec<String>> {
        let texts = self.texts()?;
        let others = texts.iter().enumerate();
        let others = others.filter(|(index, _)| *index != document && !self.is_slides(*index));
        let labels = others.flat_map(|(_, text)| agent_check::labels(text));
        Ok(labels.collect())
    }

    /// Has a field show what a cell of the sheets has.
    fn set_source(&mut self, name: &str, from: &str) -> Result<String> {
        let mut fields = self.fields().unwrap_or_default();
        let field = fields.get(name).cloned();
        if page_label(name).is_some() || field.as_ref().is_some_and(|f| f.formula().is_some()) {
            return Err(format!("{name} is not a field that can have a value."));
        }
        agent_check::has_file(name)?;
        let (_, book) = self.sheets()?;
        let typed = field.filter(|f| *f.kind() != FieldType::Text || f.display().is_some());
        let fitting = match &typed {
            None => links::fitting_value(book, from),
            Some(_) => None,
        };
        let kind = typed.map_or(FieldType::Text, |field| field.kind().clone());
        let value = fitting.map_or_else(|| links::field_value(book, from, &kind), Ok)?;
        let shown = value.display().unwrap_or_default().to_owned();
        let had = fields
            .get(name)
            .is_some_and(|field| field.display().is_some());
        let done = if had { "Suggested" } else { "Set" };
        let is_new = fields.set_field(name, value);
        if !is_new.map_err(|_| format!("{name} cannot be the name of a field."))? {
            return Ok(format!("{name} already comes from {from}."));
        }
        fs::write(self.folder.join(FIELDS), fields.to_json()).map_err(failed)?;
        Ok(format!("{done}: {name} is {shown}, from {from}."))
    }

    /// A text whose new tables from the sheets have their rows.
    fn filled(&mut self, before: &[(String, Vec<Vec<String>>)], text: String) -> Result<String> {
        let document = parse(&text);
        let is_new = |from: &str| !before.iter().any(|(there, _)| there == from);
        let tables = table::tables(&document)
            .filter(|there| table::source(*there).is_some_and(is_new))
            .map(|there| there.span());
        let tables: Vec<_> = tables.collect();
        if tables.is_empty() {
            return Ok(text);
        }
        let is_in = |place: &Range<usize>| {
            let mut tables = tables.iter();
            tables.any(|table| table.start <= place.start && place.end <= table.end)
        };
        let (_, book) = self.sheets()?;
        let mut update = links::update(book, &Fields::default(), &[&text]);
        for problem in update.problems {
            if let links::Target::Table { range, .. } = &problem.target
                && is_in(range)
            {
                return Err(problem.reason);
            }
        }
        update.texts[0].retain(|(place, _)| is_in(place));
        Ok(links::with_edits(&text, &update.texts[0]))
    }

    /// What is wrong on slides that show the sheets as they are now. The open presentation gets
    /// the new names of its sheets by itself, as the documents do.
    fn slide_problems(&mut self, text: &str, fields: &Fields) -> Result<Vec<(String, String)>> {
        let mut deck = Deck::parse(text);
        if deck.windows().is_empty() {
            return Ok(agent_check::slides(&deck, fields, &Windows::new()));
        }
        for renames in &self.renames {
            deck.rename_sources(renames);
        }
        if self.contents.sheets.is_empty() {
            let gone = Err("This folio has no sheets".to_owned());
            let all = deck.windows().into_iter();
            let all = all.map(|window| (window, gone.clone())).collect();
            return Ok(agent_check::slides(&deck, fields, &all));
        }
        let (_, book) = self.sheets()?;
        let all = windows::windows(book, &deck, windows::ENGLISH);
        Ok(agent_check::slides(&deck, fields, &all))
    }

    /// Follows what the slides name, from before an edit of the sheets.
    fn follow_slides(&mut self) -> Result<()> {
        let mut decks = Vec::new();
        for index in 0..self.contents.documents.len() {
            if self.is_slides(index) {
                let mut deck = Deck::parse(&self.text(index)?);
                for renames in &self.renames {
                    deck.rename_sources(renames);
                }
                decks.push(deck);
            }
        }
        if decks.iter().all(|deck| deck.windows().is_empty()) {
            return Ok(());
        }
        let mut follow = std::mem::take(&mut self.follow);
        let (_, book) = self.sheets()?;
        let mut sources = BTreeSet::new();
        for deck in &decks {
            sources.extend(windows::sources(book, deck));
        }
        follow.watch(book, &sources);
        self.follow = follow;
        Ok(())
    }

    /// An edit of a presentation, and what is wrong since.
    fn edit_slides(&mut self, document: usize, changes: &[Replacement]) -> Result<String> {
        let text = self.text(document)?;
        let (after, said) = all_replaced(&text, changes)?;
        let path = self.folder.join(self.contents.file(document));
        fs::write(path, &after).map_err(failed)?;
        let fields = self.fields().unwrap_or_default();
        let mut known: Vec<_> = self
            .slide_problems(&text, &fields)?
            .into_iter()
            .map(|(_, problem)| problem)
            .collect();
        let mut new = self.slide_problems(&after, &fields)?;
        new.retain(|(_, problem)| {
            let at = known.iter().position(|known| known == problem);
            at.map(|at| known.swap_remove(at)).is_none()
        });
        Ok(match new.is_empty() {
            true => said,
            false => format!("{said}\nTo correct with another edit:{}", listed(&new)),
        })
    }

    fn edit(&mut self, document: usize, changes: &[Replacement]) -> Result<String> {
        const FOLLOWS: &str = "This is in a table that has what the sheets have. Change it in the sheets, and the table follows.";
        if self.is_slides(document) {
            return self.edit_slides(document, changes);
        }
        let text = self.text(document)?;
        let (after, said) = match all_replaced(&text, changes) {
            Err(problem) => {
                let shown = self.shown(document)?;
                let mut olds = changes.iter().map(|change| change.old);
                let follows = olds.any(|old| !text.contains(old) && shown.contains(old));
                return Err(if follows { FOLLOWS.to_owned() } else { problem });
            }
            Ok(replaced) => replaced,
        };
        let before = from_sheets(&text);
        let mut left = from_sheets(&after).into_iter();
        if left.any(|(from, cells)| {
            let mut alike = before.iter().filter(|(source, _)| *source == from);
            alike.clone().next().is_some() && !alike.any(|(_, was)| *was == cells)
        }) {
            return Err(FOLLOWS.to_owned());
        }
        let after = match self.contents.sheets.is_empty() {
            true => after,
            false => self.filled(&before, after)?,
        };
        let path = self.folder.join(self.contents.file(document));
        fs::write(path, &after).map_err(failed)?;
        if self.contents.plain {
            return Ok(said);
        }
        let fields = self.fields().unwrap_or_default();
        let elsewhere = self.labels_beside(document)?;
        let mut said = said + &agent_check::check(&text, &after, &fields, &elsewhere);
        let known = self.repeat_problems(&text)?;
        for problem in self.repeat_problems(&after)? {
            if !known.contains(&problem) {
                said += &format!("\n- {problem}");
            }
        }
        Ok(said)
    }

    /// What is wrong where a text repeats for the rows of a table.
    fn repeat_problems(&mut self, text: &str) -> Result<BTreeSet<String>> {
        if !parse(text).has_repeats() {
            return Ok(BTreeSet::new());
        }
        let (_, book) = self.sheets()?;
        let problems = links::check(book, &Fields::default(), &[text]).into_iter();
        let problems = problems.filter(|one| matches!(one.target, links::Target::Repeat { .. }));
        Ok(problems.map(|one| one.reason).collect())
    }

    fn check(&mut self) -> Result<String> {
        let has_sheets = !self.contents.sheets.is_empty();
        if self.contents.documents.is_empty() {
            return self.in_sheets("check", &json!({}));
        }
        let mut found = String::new();
        let fields = self.shown_fields()?;
        let mut texts = Vec::new();
        for (index, Part { name, slides, .. }) in self.contents.documents.clone().iter().enumerate()
        {
            let text = self.shown(index)?;
            if *slides {
                let problems = self.slide_problems(&text, &fields)?;
                if !problems.is_empty() {
                    found += &format!("In “{name}”:{}\n", listed(&problems));
                }
                continue;
            }
            if !self.contents.plain {
                let problems = agent_check::review(&text, &fields, &self.labels_beside(index)?);
                if !problems.is_empty() {
                    found += &format!("In “{name}”:{problems}\n");
                }
            }
            texts.push(text);
        }
        if has_sheets || texts.iter().any(|text| parse(text).has_repeats()) {
            let (_, book) = self.sheets()?;
            let texts: Vec<_> = texts.iter().map(String::as_str).collect();
            let gone = links::update(book, &fields, &texts).problems.into_iter();
            let gone: BTreeSet<_> = gone.map(|problem| problem.reason).collect();
            for reason in gone {
                found += &format!("What a document has from the sheets: {reason}\n");
            }
        }
        if found.is_empty() {
            found = match (self.contents.owner().is_some(), self.contents.has_slides()) {
                (true, false) => "Nothing is wrong in the documents.\n",
                (false, _) => "Nothing is wrong in the presentation.\n",
                (true, true) => "Nothing is wrong in the documents and on the slides.\n",
            }
            .to_owned();
        }
        if has_sheets {
            found = found + "In the sheets:\n" + &self.in_sheets("check", &json!({}))?;
        }
        Ok(found)
    }

    fn in_sheets(&mut self, tool: &str, arguments: &Value) -> Result<String> {
        if self.contents.sheets.is_empty() {
            return Err("This folio has no sheets.".to_owned());
        }
        self.call_book(tool, arguments)
    }

    fn edit_sheets(&mut self, changes: Vec<Value>) -> Result<String> {
        if self.contents.sheets.is_empty() {
            return Err("This folio has no sheets.".to_owned());
        }
        let by = self.contents.by.clone();
        let (_, book) = self.sheets()?;
        if let Some(sheet) = sheet_tools::deleted_sheet(book, &changes) {
            return Err(format!(
                "Nothing was changed: “{sheet}” is a whole sheet, and the person decides on that. Ask for it with `parts`."
            ));
        }
        // What was found has with it where it is from, as the answers have.
        let mut resolved = changes.clone();
        sheet_tools::resolve(book, &mut resolved, &by)?;
        let said = self.edit_book(&json!(changes))?;
        let mut changes = resolved;
        let (_, book) = self.sheets()?;
        sheet_tools::note_sources(book, &mut changes);
        sheet_view::add_line(&self.folder, EDITS, &Edit::Sheets(changes)).map_err(failed)?;
        Ok(said)
    }

    /// Edits the copy of the sheets, also the first one.
    fn edit_book(&mut self, changes: &Value) -> Result<String> {
        self.follow_slides()?;
        let said = self.call_book("edit", &json!({"changes": changes}))?;
        let path = self.folder.join(SHEETS);
        let (package, book) = self.sheets()?;
        package.tabs = book.files()?;
        match package.path() {
            Some(_) => package.save(Publisher::default()).map(drop),
            None => package
                .save_as(&path, false, Publisher::default())
                .map(drop),
        }
        .map_err(failed)?;
        let tabs = book.doc().tabs.iter();
        let tabs: Vec<_> = tabs
            .map(|tab| (tab.name.clone(), tab.file.clone()))
            .collect();
        self.contents.list_sheets(&tabs);
        self.edited = true;
        Ok(said)
    }

    fn call_book(&mut self, tool: &str, arguments: &Value) -> Result<String> {
        let mut arguments = arguments.clone();
        arguments["by"] = self.contents.by.as_str().into();
        let mut fields = self.fields();
        for renames in &self.renames {
            if let Some(fields) = &mut fields {
                fields.rename_sources(|source| renames.get(source).cloned());
            }
        }
        let mut follow = std::mem::take(&mut self.follow);
        let (_, book) = self.sheets()?;
        if let Some(fields) = fields {
            links::give_fields(book, fields);
        }
        let said = sheet_tools::call(book, tool, &arguments);
        let renames = follow.renames(book);
        let said = said?;
        self.follow = follow;
        if !renames.is_empty() {
            self.renames.push(renames);
        }
        Ok(said)
    }
}

/// What is wrong on slides, each on a line.
fn listed(problems: &[(String, String)]) -> String {
    let lines = problems
        .iter()
        .map(|(place, problem)| format!("\n- {place}: {problem}"));
    lines.collect()
}

/// The tables of a text that come from the sheets: where from, and what their
/// cells show.
fn from_sheets(text: &str) -> Vec<(String, Vec<Vec<String>>)> {
    if !text.contains("from=") {
        return Vec::new();
    }
    let document = parse(text);
    let tables = table::tables(&document).filter_map(|there| {
        let from = table::source(there)?.to_owned();
        let rows = table::grid(there).into_iter().map(|row| {
            let cells = row.iter().map(|cell| table::cell_text(cell.node));
            cells.collect()
        });
        Some((from, rows.collect()))
    });
    tables.collect()
}

/// A text from a line on, and after it what is no part of it: the numbers that
/// its clauses print, which an assistant that counts them often gets wrong, and
/// where to read on.
/// The text from a line on, as much of it as `most` bytes take.
fn read(text: &str, numbers: &HashMap<usize, String>, from: usize, most: usize) -> Result<String> {
    let count = text.lines().count();
    if from > count.max(1) {
        return Err(format!("The last line is {count}."));
    }
    let (mut part, mut clauses, mut next) = (String::new(), String::new(), None);
    for (index, line) in text.split_inclusive('\n').enumerate().skip(from - 1) {
        let clause = numbers.get(&index).map_or(String::new(), |number| {
            let start: String = line.trim().chars().take(48).collect();
            format!("\n{number}: {start}")
        });
        let size = part.len() + clauses.len() + line.len() + clause.len();
        if !part.is_empty() && size > most {
            next = Some(index + 1);
            break;
        }
        part += line;
        clauses += &clause;
    }
    if !clauses.is_empty() {
        part += &format!(
            "\n[Not part of the document: the number each clause prints, and how its line starts.{clauses}]"
        );
    }
    if let Some(next) = next {
        part += &format!(
            "\n[These were lines {from} to {} of {count}. Read on with `from`: {next}.]",
            next - 1
        );
    }
    Ok(part)
}

/// The lines that contain `wanted`, whatever its case and also through marks such as those of
/// bold, with their number and the one that their clause prints.
fn find(
    text: &str,
    (lines, numbers): (&NumberedLines, &HashMap<usize, String>),
    wanted: &str,
    from: usize,
) -> Result<String> {
    if wanted.is_empty() {
        return Err("text is empty.".to_owned());
    }
    let mut found = String::new();
    let all = folio_format::lines_with(text, wanted);
    for (index, line) in all.skip_while(|(index, _)| index + 1 < from) {
        if !found.is_empty() && found.len() + line.len() > PART {
            found += &format!("More lines contain it. Go on with `from`: {}.\n", index + 1);
            break;
        }
        let number = numbers.get(&index);
        let number = number.map_or(String::new(), |number| format!(" [{number}]"));
        let place = lines.place(index);
        let place = place.map_or("header or footer".to_owned(), |line| line.to_string());
        found += &format!("{place}{number}: {line}\n");
    }
    if found.is_empty() {
        return Ok(format!("No line contains {wanted}."));
    }
    Ok(found)
}

/// A passage of a text, and what comes in its place.
struct Replacement<'a> {
    old: &'a str,
    new: &'a str,
    all: bool,
}

/// A change with the names that one replacement by itself has for the same.
fn as_replacement(mut change: Value) -> Value {
    if let Some(change) = change.as_object_mut() {
        for (other, name) in [
            ("old_text", "old"),
            ("new_text", "new"),
            ("replace_all", "all"),
        ] {
            if let Some(value) = change.remove(other) {
                change.entry(name).or_insert(value);
            }
        }
    }
    change
}

/// A text with all of these replacements, one after another, or none.
fn all_replaced(text: &str, changes: &[Replacement]) -> Result<(String, String)> {
    if let [Replacement { old, new, all }] = changes {
        return replaced(text, old, new, *all);
    }
    let (mut after, mut said) = (text.to_owned(), String::new());
    for (index, Replacement { old, new, all }) in changes.iter().enumerate() {
        let number = index + 1;
        let (now, done) = replaced(&after, old, new, *all)
            .map_err(|problem| format!("Nothing was changed. Change {number}: {problem}"))?;
        after = now;
        said += &format!("{number}. {done}\n");
    }
    Ok((after, said.trim_end().to_owned()))
}

/// How long a passage is whose length may be the point of the request.
const COUNTED: usize = 40;

/// A text with `new` in the place of `old`, and what to say of it.
fn replaced(text: &str, old: &str, new: &str, all: bool) -> Result<(String, String)> {
    if old == new {
        return Err("old_text and new_text are the same.".to_owned());
    }
    // The document may end its lines with CR LF, which an assistant often drops.
    let crlf = |text: &str| text.replace("\r\n", "\n").replace('\n', "\r\n");
    let (old, new) = if (!old.is_empty() && text.contains(old)) || !text.contains("\r\n") {
        (old.to_owned(), new.to_owned())
    } else {
        (crlf(old), crlf(new))
    };
    // Some models write every backslash twice.
    let single = |text: &str| text.replace(r"\\", r"\");
    let (old, new) = if !text.contains(&old) && text.contains(&single(&old)) {
        (single(&old), single(&new))
    } else {
        (old, new)
    };
    Ok(if old.is_empty() {
        let ending = match text.trim_start_matches('\u{feff}') {
            started if started.is_empty() || started.ends_with('\n') => "",
            _ if text.contains("\r\n") => "\r\n",
            _ => "\n",
        };
        // Parts that both bring the empty line between them leave one.
        let part = new.trim_start_matches(['\r', '\n']);
        let empty = text.ends_with("\n\n") || text.ends_with("\n\r\n");
        let lead = &new[..new.len() - part.len()];
        let keep = match (text.is_empty(), empty) {
            (true, _) => lead.len(),
            (_, true) => 0,
            (_, false) => lead.find('\n').map_or(0, |end| end + 1),
        };
        let new = format!("{}{part}", &lead[..keep]);
        (format!("{text}{ending}{new}"), "Added.".to_owned())
    } else {
        match text.matches(old.as_str()).count() {
            0 => {
                let near = sheet_tools::nearest(text, &old);
                let near = near.map_or("Read it again and copy the text exactly.".into(), |near| {
                    format!("What comes nearest is:\n{near}\nCopy it exactly.")
                });
                return Err(format!("old_text does not occur in the text. {near}"));
            }
            count if count > 1 && !all => {
                return Err(format!(
                    "old_text occurs {count} times. Include more of the surrounding text, or set replace_all."
                ));
            }
            1 => {
                // An assistant is no judge of how much it shortened a text.
                let words = |text: &str| text.split_whitespace().count();
                let said = match (words(&old), words(&new)) {
                    (before, after) if before >= COUNTED && before != after => {
                        format!("Edited: {before} words became {after}.")
                    }
                    _ => "Edited.".to_owned(),
                };
                (text.replacen(&old, &new, 1), said)
            }
            count => (
                text.replace(&old, &new),
                format!("Edited in {count} places."),
            ),
        }
    })
}

#[cfg(test)]
mod tests {
    use sheet_format::TabFile;

    use super::*;

    const SHEET: &str = "\
::: grid Terms {rows=2 columns=2}
name Price = B1

| Price | 12
| Twice | =B1*2
:::
";

    /// The copy of a folio with these documents, the first in front, and a sheet
    /// if there is one.
    fn copy(documents: &[(&str, &str)], sheet: Option<&str>, fields: &str) -> tempfile::TempDir {
        let part = |(name, text): &(&str, &str)| {
            let slides = text.starts_with("::: slide");
            Part {
                name: (*name).into(),
                file: format!("{name}.{}", if slides { "fslides" } else { "fdoc" }),
                slides,
            }
        };
        let mut sheets = Package::default();
        sheets.tabs = sheet
            .map(|text| TabFile {
                file: "Deal.fsheet".into(),
                name: "Deal".into(),
                text: text.into(),
                ..TabFile::default()
            })
            .into_iter()
            .collect();
        let copy = Copy {
            contents: Contents {
                documents: documents.iter().map(part).collect(),
                front: (!documents.is_empty()).then_some(0),
                sheets: sheets.tabs.iter().map(|tab| tab.name.clone()).collect(),
                ..Contents::default()
            },
            texts: documents.iter().map(|(_, text)| (*text).into()).collect(),
            fields: Some(Arc::new(Fields::from_json(fields.as_bytes()).unwrap())),
            sheets,
        };
        let folder = tempfile::tempdir().unwrap();
        copy.write(folder.path()).unwrap();
        folder
    }

    fn exchange(folder: &Path, requests: &[Value]) -> Vec<Value> {
        let line = |request: &Value| format!("{request}\n");
        let input: String = requests.iter().map(line).collect();
        let mut output = Vec::new();
        serve(folder, input.as_bytes(), &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        let replies = output
            .lines()
            .map(|line| serde_json::from_str(line).unwrap());
        replies.collect()
    }

    /// The answers of tools that are called one after the other.
    fn calls(folder: &Path, calls: &[(&str, Value)]) -> Vec<Result<String>> {
        let requests = calls.iter().map(|(name, arguments)| {
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": name, "arguments": arguments}})
        });
        let replies = exchange(folder, &requests.collect::<Vec<_>>());
        let answers = replies.iter().map(|reply| {
            let text = reply["result"]["content"][0]["text"].as_str().unwrap();
            match reply["result"]["isError"] == true {
                true => Err(text.to_owned()),
                false => Ok(text.to_owned()),
            }
        });
        answers.collect()
    }

    fn call(folder: &Path, name: &str, arguments: Value) -> Result<String> {
        calls(folder, &[(name, arguments)]).remove(0)
    }

    /// The program lets the assistant use the tools that it was told of, so
    /// those that are served are the same.
    #[test]
    fn a_folio_has_the_tools_of_its_parts() {
        let document = [("Agreement", "")];
        let slides = [("Board", "::: slide\n# One\n:::\n")];
        for (documents, sheet, expected) in [
            (&document[..], None, DOCUMENT_TOOLS),
            (&slides[..], None, SLIDE_TOOLS),
            (&slides[..], Some(SHEET), ALL_TOOLS),
            (&[], Some(SHEET), SHEET_TOOLS),
            (&document[..], Some(SHEET), ALL_TOOLS),
        ] {
            let folder = copy(documents, sheet, "{}");
            let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
            let reply = exchange(folder.path(), &[list]).remove(0);
            let tools = reply["result"]["tools"].as_array().unwrap();
            let names: Vec<_> = tools.iter().map(|tool| tool["name"].as_str()).collect();
            let expected: Vec<_> = expected.names.iter().copied().map(Some).collect();
            assert_eq!(names, expected);
            let edit = tools.iter().find(|tool| tool["name"] == "edit").unwrap();
            let schema = &edit["inputSchema"];
            let has = |name: &str| !schema["properties"][name].is_null();
            assert_eq!(has("old_text"), !documents.is_empty());
            assert!(has("changes"));
            let required = schema["required"].as_array().unwrap().len();
            assert_eq!(required == 0, !documents.is_empty());
        }
    }

    /// Parts can come and go in a folio, so it has the tools for every kind from the start, and
    /// the format of a new kind comes with its first part.
    #[test]
    fn the_parts_of_a_folio_change() {
        let folder = copy(
            &[("Agreement", "#. Sale\n"), ("Annex", "#. Price\n")],
            None,
            "{}",
        );
        let path = folder.path().join(CONTENTS);
        let mut contents: Contents = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        contents.order = vec![PartId::Text(0), PartId::Text(1)];
        fs::write(&path, json!(contents).to_string()).unwrap();
        let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let reply = exchange(folder.path(), &[list]).remove(0);
        let tools = reply["result"]["tools"].as_array().unwrap();
        let names: Vec<_> = tools.iter().map(|tool| tool["name"].as_str()).collect();
        let expected: Vec<_> = FOLIO_TOOLS.names.iter().copied().map(Some).collect();
        assert_eq!(names, expected);

        let answers = calls(
            folder.path(),
            &[
                (
                    "parts",
                    json!({"action": "add", "name": "Schedule", "kind": "document", "text": "#. Goods\n", "before": "Annex"}),
                ),
                ("read", json!({"name": "Annex"})),
                (
                    "parts",
                    json!({"action": "move", "name": "Annex", "before": "Agreement"}),
                ),
                ("read", json!({"name": "Schedule"})),
                (
                    "parts",
                    json!({"action": "add", "name": "Deal", "kind": "sheet"}),
                ),
                (
                    "edit",
                    json!({"changes": [{"sheet": "Deal", "old": "", "new": SHEET}]}),
                ),
                ("show", json!({"name": "Terms"})),
                (
                    "parts",
                    json!({"action": "rename", "name": "Deal", "to": "Costs"}),
                ),
                ("edit", json!({"changes": [{"delete": "Costs"}]})),
                (
                    "edit",
                    json!({"changes": [{"rename": "Costs", "to": "X"}, {"delete": "X"}]}),
                ),
                ("parts", json!({"action": "delete", "name": "Costs"})),
                ("read", json!({"name": "Costs"})),
                (
                    "parts",
                    json!({"action": "rename", "name": "Annex", "to": "schedule"}),
                ),
                (
                    "parts",
                    json!({"action": "add", "name": "Board", "kind": "presentation", "text": "::: slide\n# One\n:::\n"}),
                ),
                ("read", json!({"name": "Board"})),
            ],
        );
        let ok = |index: usize| answers[index].as_deref().unwrap();
        // The numbers of the clauses follow the order.
        assert!(
            ok(1).contains("3: #. Price") || ok(1).contains("3.: #. Price"),
            "{}",
            ok(1)
        );
        assert!(
            ok(3).contains("#. Goods\n") && ok(3).contains("\n3"),
            "{}",
            ok(3)
        );
        assert!(ok(4).contains(sheet_tools::GUIDE), "{}", ok(4));
        assert!(ok(6).contains("24"), "{}", ok(6));
        for refused in [8, 9] {
            let refused = answers[refused].as_ref().unwrap_err();
            assert!(refused.contains("whole sheet"), "{refused}");
        }
        assert!(ok(10).contains("still there"));
        assert!(ok(11).contains("::: grid Terms"));
        assert!(answers[12].as_ref().unwrap_err().contains("already"));
        assert!(ok(13).contains(slide_format::GUIDE));
        assert_eq!(ok(14), "::: slide\n# One\n:::\n");
        let lines: Vec<Edit> = sheet_view::new_lines(folder.path(), EDITS, &mut 0).unwrap();
        let kinds: Vec<_> = lines
            .iter()
            .map(|line| match line {
                Edit::Sheets(_) => "sheets",
                Edit::Parts(PartChange::Add { .. }) => "add",
                Edit::Parts(PartChange::Move { .. }) => "move",
                Edit::Parts(PartChange::Support { .. }) => "support",
                Edit::Parts(PartChange::Rename { .. }) => "rename",
                Edit::Parts(PartChange::Delete(_)) => "delete",
            })
            .collect();
        assert_eq!(
            kinds,
            ["add", "move", "add", "sheets", "rename", "delete", "add"]
        );
    }

    #[test]
    fn read_reaches_only_the_parts_of_the_folio() {
        let folder = copy(&[("Agreement", "Café.\n"), ("Annex", "More\n")], None, "{}");
        fs::write(folder.path().join("secret.txt"), "code word").unwrap();
        let read = |arguments| call(folder.path(), "read", arguments);
        assert_eq!(read(json!({})).unwrap(), "Café.\n");
        assert_eq!(read(json!({"name": "annex"})).unwrap(), "More\n");
        assert_eq!(read(json!({"name": "Annex.fdoc"})).unwrap(), "More\n");
        assert_eq!(read(json!({"name": "fields"})).unwrap(), "{}\n");
        let absolute = folder.path().join("secret.txt");
        for name in ["secret.txt", "./secret.txt", absolute.to_str().unwrap()] {
            let refused = read(json!({"name": name})).unwrap_err();
            assert!(refused.contains("Agreement, Annex"), "{refused}");
        }
    }

    #[test]
    fn slides_are_read_as_they_are_and_an_edit_says_what_is_wrong_since() {
        let slides = "::: slide\n# Price\n[row]\n  - {{deal.price}}\n:::\n\n::: slide {hidden}\n![Logo](assets/logo.png)\n:::\n";
        let parts = [("Agreement", "#. Sale\n"), ("Board", slides)];
        let folder = copy(&parts, None, r#"{"deal.price": "12"}"#);
        let edit = |old: &str, new: &str| {
            let edit = json!({"old_text": old, "new_text": new, "name": "Board"});
            ("edit", edit)
        };
        let answers = calls(
            folder.path(),
            &[
                ("read", json!({"name": "Board"})),
                ("find", json!({"text": "LOGO", "name": "Board"})),
                ("check", json!({})),
                edit("# Price", "# The price is agreed"),
                edit(
                    "[row]\n  - {{deal.price}}\n",
                    "[row]{fill=accent}\n  - {{deal.price}}\n[number]\n",
                ),
                ("check", json!({})),
            ],
        );
        assert_eq!(answers[0].as_deref(), Ok(slides));
        assert_eq!(
            answers[1].as_deref(),
            Ok("8 [hidden slide]: ![Logo](assets/logo.png)\n")
        );
        // Nothing is wrong but that it looks bare, which an edit does not say again.
        let check = answers[2].as_ref().unwrap();
        assert!(
            check.contains("line 1 [slide 1]: The lower half"),
            "{check}"
        );
        assert_eq!(check.lines().count(), 2, "{check}");
        assert_eq!(answers[3].as_deref(), Ok("Edited."));
        for answer in &answers[4..6] {
            let answer = answer.as_ref().unwrap();
            assert!(
                answer.contains("line 3 [slide 1]: `[row]` is shown as text"),
                "{answer}"
            );
            assert!(
                answer.contains("line 5 [slide 1]: `[number]` has no text"),
                "{answer}"
            );
        }
        // Page settings and the values of fields are suggested in a document.
        let alone = copy(&parts[1..], Some(SHEET), "{}");
        let set = call(
            alone.path(),
            "set",
            json!({"name": "deal.price", "value": "13"}),
        );
        assert!(set.is_err(), "{set:?}");
    }

    #[test]
    fn a_document_is_edited_by_its_name_and_its_numbers_go_on() {
        let parts = [
            ("Agreement", "#. Sale\n"),
            ("Annex", "#. Price\n   #. Tax\n"),
        ];
        let folder = copy(&parts, None, "{}");
        let answers = calls(
            folder.path(),
            &[
                ("find", json!({"text": "tax", "name": "Annex"})),
                ("read", json!({"name": "Annex"})),
                (
                    "edit",
                    json!({"old_text": "Tax", "new_text": "Fees\n---", "name": "Annex"}),
                ),
                ("edit", json!({"old_text": "Fees", "new_text": "Tax"})),
                (
                    "edit",
                    json!({"old_text": "", "new_text": "See [](#gone) and {{deal.buyer}}."}),
                ),
                ("check", json!({})),
            ],
        );
        assert_eq!(answers[0].as_deref(), Ok("2 [2.1]:    #. Tax\n"));
        let read = answers[1].as_ref().unwrap();
        assert!(
            read.starts_with("#. Price\n   #. Tax\n\n[Not part"),
            "{read}"
        );
        assert!(
            read.ends_with("starts.\n2: #. Price\n2.1: #. Tax]"),
            "{read}"
        );
        let edited = answers[2].as_ref().unwrap();
        assert!(edited.starts_with("Edited.") && edited.contains("[line]"));
        assert!(answers[3].is_err());
        let check = answers[5].as_ref().unwrap();
        for found in [
            "In “Agreement”",
            "{#gone}",
            "{{deal.buyer}}",
            "In “Annex”",
            "[line]",
        ] {
            assert!(check.contains(found), "{found}: {check}");
        }
        let annex = fs::read_to_string(folder.path().join("document-2.txt")).unwrap();
        assert_eq!(annex, "#. Price\n   #. Fees\n---\n");
    }

    /// From a document the tools reach the sheets, and what the document has
    /// from them is changed there.
    #[test]
    fn a_document_follows_the_sheets_that_are_edited_beside_it() {
        const TABLE: &str =
            "Price: {{deal.price}}\n\n| Price {from=Terms} | 12 |\n| Twice | 24 |\n";
        let fields = r#"{"deal.price": {"type": "number", "value": "12", "from": "Terms!Price"}}"#;
        let folder = copy(&[("Agreement", TABLE)], Some(SHEET), fields);
        let answers = calls(
            folder.path(),
            &[
                ("read", json!({"name": "Terms"})),
                ("query", json!({"sql": "select 1 + 1 as two"})),
                (
                    "edit",
                    json!({"changes": [{"set": "Terms!B1", "to": "15"}]}),
                ),
                ("read", json!({})),
                ("read", json!({"name": "fields"})),
                ("edit", json!({"old_text": "| 30 |", "new_text": "| 31 |"})),
                ("edit", json!({"old_text": "| 24 |", "new_text": "| 31 |"})),
                ("set", json!({"name": "deal.price", "value": "16"})),
                (
                    "edit",
                    json!({"old_text": "Price:", "new_text": "The price:"}),
                ),
                ("check", json!({})),
                (
                    "edit",
                    json!({"changes": [{"set": "Terms!B1", "to": "1"}], "old_text": "a", "new_text": "b"}),
                ),
            ],
        );
        assert!(answers[0].as_ref().unwrap().contains("=B1*2"));
        assert!(answers[1].as_ref().unwrap().contains("| 2"));
        assert!(answers[2].as_ref().unwrap().contains("Terms!B2: 24 -> 30"));
        let shown = TABLE.replace("12", "15").replace("24", "30");
        assert_eq!(answers[3].as_ref(), Ok(&shown));
        assert!(answers[4].as_ref().unwrap().contains("\"15\""));
        for refused in &answers[5..8] {
            let refused = refused.as_ref().unwrap_err();
            assert!(refused.contains("sheets have"), "{refused}");
        }
        assert_eq!(answers[8].as_deref(), Ok("Edited."));
        let check = answers[9].as_ref().unwrap();
        assert!(
            check.contains("Nothing is wrong in the documents."),
            "{check}"
        );
        assert!(answers[10].is_err());
        // Nothing of what follows by itself is an edit of the document.
        let text = fs::read_to_string(folder.path().join("document.txt")).unwrap();
        assert_eq!(text, TABLE.replace("Price:", "The price:"));
        let edits = fs::read_to_string(folder.path().join(EDITS)).unwrap();
        assert_eq!(edits, "[{\"set\":\"Terms!B1\",\"to\":\"15\"}]\n");
    }

    /// The assistant links a document to the sheets, and copies nothing.
    #[test]
    fn a_document_gets_values_and_tables_from_the_sheets() {
        let text = "Price: {{deal.price}}\n\nEnd\n";
        let folder = copy(
            &[("Agreement", text)],
            Some(SHEET),
            r#"{"language": "en-GB"}"#,
        );
        let table = |from: &str| json!({"old_text": "\nEnd", "new_text": format!("| {{from={from}}} |\n\nEnd")});
        let answers = calls(
            folder.path(),
            &[
                ("set", json!({"name": "deal.price", "from": "Terms!Price"})),
                ("set", json!({"name": "deal.other", "from": "Terms!C9"})),
                ("set", json!({"name": "paper", "from": "Terms!Price"})),
                ("edit", table("Nothing")),
                (
                    "edit",
                    json!({"changes": [], "old_text": "\nEnd", "new_text": "| {from=Terms}\n\nEnd"}),
                ),
                ("check", json!({})),
            ],
        );
        assert_eq!(
            answers[0].as_deref(),
            Ok("Set: deal.price is 12, from Terms!Price.")
        );
        for refused in &answers[1..4] {
            assert!(refused.is_err(), "{refused:?}");
        }
        assert!(answers[4].is_ok(), "{:?}", answers[4]);
        let there = fs::read_to_string(folder.path().join("document.txt")).unwrap();
        let filled = "Price: {{deal.price}}\n| Price {from=Terms} | 12 {align=right} |\n| Twice | 24 |\n\nEnd\n";
        assert_eq!(there, filled);
        let check = answers[5].as_ref().unwrap();
        assert!(
            check.contains("Nothing is wrong in the documents."),
            "{check}"
        );
        let fields = fs::read_to_string(folder.path().join(FIELDS)).unwrap();
        assert!(fields.contains(r#""from": "Terms!Price""#), "{fields}");
    }

    /// However an assistant writes an edit, it reaches the part that it names.
    #[test]
    fn an_edit_and_its_changes_reach_the_part_with_their_name() {
        let folder = copy(
            &[
                (
                    "Plan",
                    "# Plan\n\nIt costs {{deal.total}} for {{deal.who}}.\nBye.\n",
                ),
                ("Board", "::: slide\n# One\n:::\n"),
            ],
            Some(SHEET),
            "{}",
        );
        let answers = calls(
            folder.path(),
            &[
                (
                    "edit",
                    json!({"name": "Board", "changes": [{"old": "# One", "new": "# Two"}, {"old_text": "Two", "new_text": "Three"}]}),
                ),
                (
                    "edit",
                    json!({"name": "Plan", "old_text": "", "new_text": "", "changes": [{"old": "costs", "new": "is"}, {"old": "Gone", "new": "Here"}]}),
                ),
                (
                    "edit",
                    json!({"name": "Plan", "old_text": "# Plan\nIt costs", "new_text": "x"}),
                ),
                (
                    "edit",
                    json!({"changes": [{"old": "# Plan", "new": "# Trip"}]}),
                ),
                (
                    "edit",
                    json!({"name": "Bord", "changes": [{"old": "", "new": "# Four"}]}),
                ),
                (
                    "edit",
                    json!({"name": "Board", "changes": [{"old": "Three", "new": "Four"}, {"set": "Terms!B1", "to": "1"}]}),
                ),
                (
                    "edit",
                    json!({"name": "Deal", "old_text": "| Price | 12", "new_text": "| Price | 15"}),
                ),
                (
                    "edit",
                    json!({"changes": [{"old": "| Twice | B1*2", "new": ""}]}),
                ),
                (
                    "set",
                    json!({"changes": [
                        {"name": "deal.total", "from": "Terms!Price"},
                        {"name": "deal.who", "value": 4},
                        {"name": "paper", "value": "a4"},
                        {"name": "deal.nobody", "value": "x"},
                    ]}),
                ),
                ("read", json!({"name": "Plan", "printed": true})),
            ],
        );
        let wrong = |index: usize| answers[index].as_ref().unwrap_err();
        assert!(answers[0].is_ok(), "{answers:?}");
        assert!(wrong(1).starts_with("Nothing was changed. Change 2:"));
        assert!(wrong(2).contains("\n# Plan\n"), "{}", wrong(2));
        assert!(wrong(3).contains("“Plan”"), "{}", wrong(3));
        assert!(wrong(4).contains("no part named Bord"), "{}", wrong(4));
        assert!(wrong(5).contains("“Board” is a text"), "{}", wrong(5));
        assert!(answers[6].is_ok(), "{answers:?}");
        assert!(wrong(7).contains("| Twice | =B1*2"), "{}", wrong(7));
        assert!(answers[9].as_ref().unwrap().contains("It costs"));
        let set = answers[8].as_ref().unwrap();
        assert!(set.contains("deal.total is 15") && set.contains("Not set:\ndeal.nobody"));
        let text = |name: &str| fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!(text("document-2.txt"), "::: slide\n# Three\n:::\n");
        assert!(text("document.txt").contains("It costs {{deal.total}}"));
    }

    #[test]
    fn a_long_document_comes_whole_in_parts() {
        let line = |line| format!("#. Clause {line} binds the Müller company and its heirs.\r\n");
        let source: String = (1..=900).map(line).collect();
        let folder = copy(&[("Agreement", &source)], None, "{}");
        for (tool, mut arguments) in [("read", json!({})), ("find", json!({"text": "MÜLLER"}))] {
            let (mut whole, mut parts) = (String::new(), 0);
            loop {
                let answer = call(folder.path(), tool, arguments.clone()).unwrap();
                assert!(answer.len() < PART + 400);
                let (text, _) = answer.split_once("\n[Not").unwrap_or((&answer, ""));
                whole += text;
                parts += 1;
                let last = answer.trim_end().trim_end_matches(']');
                let Some((_, next)) = last.rsplit_once("on with `from`: ") else {
                    break;
                };
                let next: usize = next.trim_end_matches('.').parse().unwrap();
                arguments["from"] = json!(next);
            }
            assert!(parts > 2);
            if tool == "read" {
                assert_eq!(whole, source);
            } else {
                assert_eq!(whole.matches("binds").count(), 900);
            }
        }
        let past = call(folder.path(), "read", json!({"from": 901}));
        assert_eq!(past, Err("The last line is 900.".to_owned()));
    }

    #[test]
    fn find_shows_the_numbered_lines_that_contain_the_text() {
        let source = "\u{feff}# Sale\r\n1. The Seller sells.\r\n\r\n#. Price: €1,250, paid to the seller.\r\n3. Café Müller.\r\n#. The **Selling** [Shareholder](https://a.example)";
        let folder = copy(&[("Agreement", source)], None, "{}");
        let find = |arguments| call(folder.path(), "find", arguments);
        assert_eq!(
            find(json!({"text": "SELLER"})).unwrap(),
            "2 [1]: 1. The Seller sells.\n4 [2]: #. Price: €1,250, paid to the seller.\n"
        );
        assert_eq!(
            find(json!({"text": "MÜLLER"})).unwrap(),
            "5 [3]: 3. Café Müller.\n"
        );
        // Words are found through marks, and the line comes as it is written.
        assert_eq!(
            find(json!({"text": "selling shareholder"})).unwrap(),
            "6 [4]: #. The **Selling** [Shareholder](https://a.example)\n"
        );
        assert_eq!(
            find(json!({"text": "buyer"})).unwrap(),
            "No line contains buyer."
        );
        assert!(find(json!({"text": ""})).is_err());
        assert!(find(json!({})).is_err());
        let across = find(json!({"text": "sells.\n"})).unwrap();
        assert_eq!(across, "No line contains sells.\n.");
    }

    #[test]
    fn edit_replaces_exact_passages_or_adds_at_the_end_byte_for_byte() {
        let cases = [
            // (document, old, new, replace_all, result or None when refused)
            (
                "1. The seller delivers.\n",
                "delivers",
                "ships",
                false,
                Some("1. The seller ships.\n"),
            ),
            ("A fee.\r\nA fee.\r\n", "A fee.", "A price.", false, None),
            (
                "A fee.\r\nA fee.\r\n",
                "A fee.\n",
                "A price.\n",
                true,
                Some("A price.\r\nA price.\r\n"),
            ),
            (
                "A fee.\r\nB fee.\r\n",
                "fee.\nB",
                "price.\nB",
                false,
                Some("A price.\r\nB fee.\r\n"),
            ),
            (
                "A fee.\nB fee.\r\n",
                "fee.\nB",
                "cost.\nB",
                false,
                Some("A cost.\nB fee.\r\n"),
            ),
            (
                "| A \\ B \\[x] |\n",
                r"A \\ B \\[x]",
                r"A \\ C",
                false,
                Some("| A \\ C |\n"),
            ),
            (r"A \\ B", r"A \\ B", r"A \\ C", false, Some(r"A \\ C")),
            ("A fee.\n", "price", "cost", true, None),
            ("A fee.\n", "fee", "fee", false, None),
            ("A fee.\n", "", "", false, None),
            (
                "\u{feff}Café\n",
                "Café",
                "Bar",
                false,
                Some("\u{feff}Bar\n"),
            ),
            // Nothing to replace adds at the end, on a line of its own.
            ("", "", "# Sale\n", false, Some("# Sale\n")),
            ("\u{feff}", "", "# Sale", false, Some("\u{feff}# Sale")),
            ("# Sale", "", "1. Price.", false, Some("# Sale\n1. Price.")),
            (
                "# Sale",
                "",
                "\n\n1. Price.",
                false,
                Some("# Sale\n\n1. Price."),
            ),
            (
                "# Sale\n",
                "",
                "\n\n1. Price.",
                false,
                Some("# Sale\n\n1. Price."),
            ),
            (
                "# Sale\n\n",
                "",
                "\n1. Price.",
                false,
                Some("# Sale\n\n1. Price."),
            ),
            (
                "# Sale\r\n\r\n",
                "",
                "\n\n  1. Price.",
                false,
                Some("# Sale\r\n\r\n  1. Price."),
            ),
            (
                "# Sale\r\n\r\n1. Price.",
                "",
                "2. Law.\n",
                false,
                Some("# Sale\r\n\r\n1. Price.\r\n2. Law.\r\n"),
            ),
        ];
        for (index, (before, old, new, all, after)) in cases.into_iter().enumerate() {
            let edited = replaced(before, old, new, all).map(|(text, _)| text);
            assert_eq!(edited.ok().as_deref(), after, "case {index}");
        }
    }
}
