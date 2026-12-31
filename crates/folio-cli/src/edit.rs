//! Changes to the parts of a folio, all of them or none, saved once.

use std::{collections::HashSet, fmt::Write as _};

use folio_format::{FieldType, SETTINGS, parse};
use folio_package::{Container, FolioDocument, PartKind, Place};
use serde_json::{Value, json};
use sheet_format::{Documents, Tab};
use sheet_tools::short;

use crate::{
    CHANGES, fields,
    follow::{self, Followed},
    parts::{self, Open, Result, kind_name, place_of, same, values},
};

/// What is no part is called this in the list of a folio.
fn place_name(file: &str) -> &str {
    match file {
        SETTINGS => "properties",
        Place::ASSETS => "assets",
        _ => file.trim_start_matches("fields/").trim_end_matches(".json"),
    }
}

/// Places that a refusal shows.
const SHOWN: usize = 8;

pub fn edit(mut folio: Open, arguments: &Value) -> Result<String> {
    let mut changes = sheet_tools::changes_of(arguments)?;
    if changes.is_empty() {
        return Err(format!(
            "there is no change to make. A change is one of:\n{CHANGES}"
        ));
    }
    // As the sheets call one without a name.
    folio.set_author(arguments["by"].as_str().unwrap_or("Assistant"));
    let was = folio.texts()?;
    let count = changes.len();
    let mut done = Done::default();
    for (index, change) in changes.iter_mut().enumerate() {
        match folio.change(change, &mut done) {
            Ok(true) => *change = Value::Null,
            Ok(false) => done.has_sheets = true,
            Err(problem) => {
                let which = match count {
                    1 => String::new(),
                    _ => format!("change {} of {count}: ", index + 1),
                };
                let end = if problem.contains('\n') { "\n" } else { ". " };
                return Err(format!(
                    "{which}{}{end}Nothing was changed.",
                    problem.trim_end()
                ));
            }
        }
    }
    let now = folio.texts()?;
    let mut decks = folio.decks_with_windows()?;
    let can_break = !done.lines.is_empty() || !decks.is_empty();
    let before = match can_break {
        true => parts::problems(&folio.path)?,
        false => Default::default(),
    };
    let mut in_sheets = String::new();
    let mut followed = Followed::default();
    let mut used_in_sheets = HashSet::new();
    let has_other_fields = was.fields != now.fields && !folio.sheets()?.is_empty();
    if done.has_sheets || has_other_fields || follow::has_sources(&now) {
        let sheets = |folio: &Open| -> Result<_> {
            let mut book = folio.book_for_sheets()?.1;
            let fields = folio.fields()?;
            let from_fields = match has_other_fields {
                true => follow::take_fields(
                    &mut book,
                    &was,
                    &Documents {
                        fields,
                        ..now.clone()
                    },
                ),
                false => String::new(),
            };
            let mut follow = follow::watch(&now, &decks, &mut book);
            let mut said = String::new();
            if done.has_sheets {
                let edit = json!({"changes": changes, "by": arguments["by"]});
                said = sheet_tools::call(&mut book, "edit", &edit)?;
            }
            let renames = follow.renames(&book);
            Ok((book, renames, said, from_fields))
        };
        let mut sheets_now = sheets(&folio)?;
        if !done.untyped.is_empty() {
            // What calculates with these fields needs their types, which come from the cells.
            folio.fit(&sheets_now.0, &sheets_now.1, &done.untyped)?;
            sheets_now = sheets(&folio)?;
        }
        let (mut book, renames, said, from_fields) = sheets_now;
        in_sheets = said;
        followed = folio.follow(&mut book, &renames, &was)?;
        followed.answer += &from_fields;
        let uses = book.uses_of_fields().into_iter();
        used_in_sheets.extend(uses.flat_map(|of| of.names));
        for (file, deck) in &mut decks {
            if deck.rename_sources(&renames) {
                folio.put(file, deck.text().as_bytes())?;
            }
        }
        // The sheets and the documents are written once, together.
        parts::save_sheets(&mut folio.package()?, &mut book)?;
    } else {
        folio.save().map_err(|problem| {
            format!("{}. Nothing was changed.", problem.trim_end_matches('.'))
        })?;
    }
    if done.lines.is_empty() {
        let mut answer = followed.answer;
        if can_break {
            describe(&mut answer, before, parts::problems(&folio.path)?);
        }
        return Ok(match answer.trim_start() {
            "" => in_sheets,
            answer => format!("{}\n\n{answer}", in_sheets.trim_end()),
        });
    }
    let mut answer = format!("Done.\n{}", done.lines.concat());
    let old = values(&was.fields);
    for (name, value) in values(&folio.fields()?) {
        let before = old.iter().find(|(old, _)| *old == name);
        let before = before.map_or("empty", |(_, before)| before);
        if before != value && !followed.fields.contains(&name) {
            _ = writeln!(answer, "{name}: {} -> {}", short(before), short(&value));
        }
    }
    answer += &followed.answer;
    if !done.new_fields.is_empty() {
        let used = folio.used_fields()?;
        let is_used = |name: &String| used.contains(name) || used_in_sheets.contains(name);
        let unused = done.new_fields.iter().filter(|name| !is_used(name));
        for name in unused {
            _ = writeln!(
                answer,
                "`{name}` is a new field, and no text has {{{{{name}}}}} yet."
            );
        }
    }
    describe(&mut answer, before, parts::problems(&folio.path)?);
    if done.has_sheets {
        answer += "\nIn the sheets:\n";
        answer += &in_sheets;
    }
    Ok(answer)
}

/// What an edit did in the documents.
#[derive(Default)]
struct Done {
    lines: Vec<String>,
    new_fields: Vec<String>,
    /// Empty fields that got a source, and no type.
    untyped: Vec<String>,
    /// Whether a change is for the sheets.
    has_sheets: bool,
}

/// What is wrong since an edit, as the answer of the sheets says it.
fn describe(answer: &mut String, before: [Vec<String>; 2], now: [Vec<String>; 2]) {
    // The line can be another one now.
    let key = |problem: &str| match problem.split_once(", line ") {
        Some((name, rest)) => {
            let detail = rest.split_once(": ").map_or(rest, |(_, detail)| detail);
            format!("{name}: {detail}")
        }
        None => problem.to_owned(),
    };
    let titles = ["Wrong since this edit", "Good to know"];
    let mut left = 0;
    for (index, (title, (before, now))) in
        titles.iter().zip(before.into_iter().zip(now)).enumerate()
    {
        let mut before: Vec<_> = before.iter().map(|problem| key(problem)).collect();
        let mut new = Vec::new();
        for problem in now {
            let known = key(&problem);
            match before.iter().position(|before| *before == known) {
                Some(at) => {
                    before.swap_remove(at);
                    left += usize::from(index == 0);
                }
                None => new.push(problem),
            }
        }
        if !new.is_empty() {
            _ = writeln!(answer, "\n{title}:");
            for problem in new.iter().take(30) {
                _ = writeln!(answer, "- {problem}");
            }
        }
    }
    if left > 0 {
        let are = if left == 1 { " is" } else { "s are" };
        _ = writeln!(
            answer,
            "\n{left} earlier problem{are} still there; `check` lists them all."
        );
    }
}

/// The text that a change looks for and the new one, spelled as a document is: a presentation
/// that is a file by itself may end its lines with CR LF, and some models write each backslash
/// twice.
fn spelled(text: &str, old: &str, new: &str) -> (String, String) {
    let is_there = !old.is_empty() && text.contains(old);
    let [mut old, mut new] = [old, new].map(|given| {
        let lines = given.replace("\r\n", "\n");
        match text.contains("\r\n") {
            _ if is_there => given.to_owned(),
            true => lines.replace('\n', "\r\n"),
            false => lines,
        }
    });
    let single = |text: &str| text.replace(r"\\", r"\");
    if !text.contains(&old) && text.contains(&single(&old)) {
        (old, new) = (single(&old), single(&new));
    }
    (old, new)
}

/// Sections are only for sheets and presentations. In a document they would print as they
/// stand.
pub fn refuse_sections(text: &str) -> Result<()> {
    let has = |kinds: &[&str]| {
        let mut lines = text.lines().filter_map(|line| line.strip_prefix("::: "));
        lines.any(|line| {
            let kind = line.split([' ', '{']).next().unwrap_or_default();
            kinds.contains(&kind)
        })
    };
    if has(&["grid", "table", "report"]) {
        return Err(
            "a grid, a table or a report between `:::` lines belongs in a sheet, not in a document"
                .into(),
        );
    }
    match has(&["slide", "look"]) {
        true => {
            Err("slides between `:::` lines belong in a presentation, not in a document".into())
        }
        false => Ok(()),
    }
}

impl Open {
    pub fn put(&mut self, file: &str, bytes: &[u8]) -> Result<()> {
        Container::insert(&mut self.entries, file, bytes).map_err(|error| error.to_string())
    }

    /// Makes a change of a document, a presentation or a field, or says that it is for the sheets.
    fn change(&mut self, change: &Value, done: &mut Done) -> Result<bool> {
        let text = |key: &str| change[key].as_str();
        if let Some(name) = text("new_document") {
            let written = text("text").unwrap_or_default();
            refuse_sections(written)?;
            self.refuse_taken(name, PartKind::Document)?;
            Container::add_document(&mut self.entries, name.trim(), written.as_bytes())
                .map_err(|error| error.to_string())?;
            done.lines
                .push(format!("{}: a new document\n", name.trim()));
            if !change["pages"].is_null() {
                let file = self.text_part(name, PartKind::Document)?.file().to_owned();
                self.set_pages(&file, &change["pages"])?;
            }
            return Ok(true);
        }
        if let Some(name) = text("new_presentation") {
            let written = text("text").unwrap_or(slide_format::NEW);
            self.refuse_taken(name, PartKind::Slides)?;
            Container::add_slides(&mut self.entries, name.trim(), written.as_bytes())
                .map_err(|error| error.to_string())?;
            done.lines
                .push(format!("{}: a new presentation\n", name.trim()));
            return Ok(true);
        }
        if let Some(name) = text("field") {
            let mut values = self.fields()?;
            let to = match &change["to"] {
                _ if change["from"].is_string() => String::new(),
                Value::String(text) => text.clone(),
                Value::Number(number) => number.to_string(),
                Value::Bool(yes) => if *yes { "yes" } else { "no" }.into(),
                Value::Null if change.get("to").is_some() => String::new(),
                _ => {
                    return Err(
                        "say the value of the field in `to`, or the cell it comes from in `from`"
                            .into(),
                    );
                }
            };
            let is_empty = values
                .get(name)
                .is_none_or(|field| *field.kind() == FieldType::Text && field.display().is_none());
            if is_empty && change["from"].is_string() && change["type"].is_null() {
                done.untyped.push(name.into());
            }
            match fields::set(&mut values, name, &to, change)? {
                None => done
                    .lines
                    .push(format!("{name}: it had that value already\n")),
                Some(is_new) => {
                    // The answer shows the values that change.
                    done.lines.push(String::new());
                    if is_new {
                        done.new_fields.push(name.into());
                    }
                }
            }
            self.put_fields(&values)?;
            return Ok(true);
        }
        let all = change["all"] == true;
        for kind in [PartKind::Document, PartKind::Slides] {
            let Some(name) = text(kind_name(kind)) else {
                continue;
            };
            let document = self.text_part(name, kind)?;
            if kind == PartKind::Document && !change["pages"].is_null() {
                self.set_pages(document.file(), &change["pages"])?;
                done.lines
                    .push(format!("{}: its pages are other ones\n", document.name()));
                if text("new").is_none() && text("text").is_none() {
                    return Ok(true);
                }
            }
            if let Some(new) = text("new") {
                let old = text("old").unwrap_or_default();
                self.replace(&[document], old, new, all, 0, done)?;
            } else if let Some(whole) = text("text") {
                if kind == PartKind::Document {
                    refuse_sections(whole)?;
                }
                self.put(document.file(), whole.as_bytes())?;
                let count = whole.lines().count();
                done.lines
                    .push(format!("{}: all new, {count} lines\n", document.name()));
            } else {
                return Err(format!(
                    "with `{}`, give `old` and `new`, or its whole new `text`",
                    kind_name(kind)
                ));
            }
            return Ok(true);
        }
        if let Some(name) = text("sheet")
            && let Some(part) = self.named(name)?
        {
            let kind = kind_name(part.kind());
            return Err(format!("`{name}` is a {kind}: say `{kind}`"));
        }
        let old = text("old").unwrap_or_default();
        if let (Some(new), None) = (text("new"), text("sheet")) {
            return self.change_anywhere(old, new, all, done);
        }
        if let Some(name) = text("rename").or(text("delete"))
            && let Some(document) = self.text_to_change(name)?
        {
            let kind = document.kind();
            let mut documents = self.parts_of(kind)?;
            let at = documents.iter().position(|one| one.id() == document.id());
            let at = at.ok_or("it is not there")?;
            if text("rename").is_some() {
                let to = text("to").ok_or("say the new name in `to`")?;
                if !same(to, document.name()) {
                    self.refuse_taken(to, kind)?;
                }
                documents[at]
                    .rename(to)
                    .map_err(|error| error.to_string())?;
                Container::put_parts(&mut self.entries, kind, &documents)
                    .map_err(|error| error.to_string())?;
                done.lines.push(format!(
                    "{} is called {} now\n",
                    document.name(),
                    documents[at].name()
                ));
            } else {
                if self.parts()?.len() < 2 {
                    return Err("a folio needs at least one part".into());
                }
                documents.remove(at);
                Container::put_parts(&mut self.entries, kind, &documents)
                    .map_err(|error| error.to_string())?;
                self.entries.remove(document.file());
                let comments = format!("comments/{}.json", document.id());
                self.entries.remove(&comments);
                done.lines.push(format!("{}: deleted\n", document.name()));
            }
            return Ok(true);
        }
        if let Some(name) = text("move") {
            let (beside, after) = match (text("before"), text("after"), text("to")) {
                (Some(beside), None, None) => (beside, false),
                (None, Some(beside), None) => (beside, true),
                (None, None, Some(to @ ("support" | "main"))) => {
                    let (file, name) = self.in_the_list(name)?;
                    let is_support = to == "support";
                    Container::set_support(&mut self.entries, &file, is_support)
                        .map_err(|error| error.to_string())?;
                    let place = if is_support { "in" } else { "out of" };
                    done.lines.push(format!("{name} is {place} Support now\n"));
                    return Ok(true);
                }
                _ => {
                    return Err("say in `before` or `after` which part it goes beside, or `to`: \"support\" or \"main\"".into());
                }
            };
            let (part, beside) = (self.in_the_list(name)?, self.in_the_list(beside)?);
            if part.0 == beside.0 {
                return Err(format!("`{name}` cannot go beside itself"));
            }
            Container::move_beside(&mut self.entries, &part.0, &beside.0, after)
                .map_err(|error| error.to_string())?;
            let side = if after { "after" } else { "before" };
            done.lines
                .push(format!("{} is {side} {} now\n", part.1, beside.1));
            return Ok(true);
        }
        const OF_SHEETS: [&str; 14] = [
            "sheet",
            "answer",
            "found",
            "confirm",
            "set",
            "add",
            "insert",
            "delete",
            "rename",
            "new_sheet",
            "comment",
            "reply",
            "resolve",
            "new",
        ];
        if !OF_SHEETS.iter().any(|key| change.get(key).is_some()) {
            return Err(format!("a change is one of:\n{CHANGES}"));
        }
        let is_first = !done.has_sheets && self.sheets()?.is_empty();
        if is_first && text("new_sheet").is_none() {
            return Err(match text("rename").or(text("delete")) {
                Some(name) => self.text_part(name, PartKind::Document).unwrap_err(),
                None => "this folio has no sheets, and that is a change of a sheet".into(),
            });
        }
        Ok(false)
    }

    fn set_pages(&mut self, file: &str, to: &Value) -> Result<()> {
        let mut documents = self.documents()?;
        let document = documents.iter_mut().find(|one| one.file() == file);
        fields::set_pages(document.ok_or("it is not there")?, to, &self.fields()?)?;
        Container::put_parts(&mut self.entries, PartKind::Document, &documents)
            .map_err(|error| error.to_string())
    }

    fn refuse_taken(&self, name: &str, kind: PartKind) -> Result<()> {
        let parts = self.parts_of(kind)?;
        match parts.iter().any(|one| same(one.name(), name.trim())) {
            true => Err(format!("there is a {} `{name}` already", kind_name(kind))),
            false => Ok(()),
        }
    }

    /// The file and the name of a part, of a file of fields, of the assets or of the properties.
    fn in_the_list(&self, name: &str) -> Result<(String, String)> {
        let part = self.any_part(name);
        if let Ok(part) = &part {
            return Ok((part.file().to_owned(), part.name().to_owned()));
        }
        let places = Container::places(&self.entries).map_err(|error| error.to_string())?;
        let known = places.into_iter().find_map(|place| {
            let label = place_name(&place.file).to_owned();
            (same(&place.file, name) || same(&label, name)).then_some((place.file, label))
        });
        known.map_or_else(|| Err(part.unwrap_err()), Ok)
    }

    /// A part of any kind, by its name or its file.
    fn any_part(&self, name: &str) -> Result<FolioDocument> {
        let parts = self.parts()?;
        let by_file = parts.iter().find(|part| same(part.file(), name));
        let mut named = parts.iter().filter(|part| same(part.name(), name));
        match (by_file, named.next(), named.next()) {
            (Some(part), ..) | (None, Some(part), None) => Ok(part.clone()),
            (None, None, _) => Err(format!(
                "there is no part `{name}` before this edit; a new one is moved in another edit"
            )),
            (None, Some(one), Some(other)) => Err(format!(
                "several parts are called `{name}`: say which one by its file, {} or {}",
                one.file(),
                other.file()
            )),
        }
    }

    /// A document or a presentation to rename or delete. Its name can be that of a section too, and
    /// then one has to say its file.
    fn text_to_change(&self, name: &str) -> Result<Option<FolioDocument>> {
        let Some(document) = self.named(name)? else {
            return Ok(None);
        };
        if same(document.file(), name) {
            return Ok(Some(document));
        }
        for sheet in self.sheets()? {
            let is_section = Tab::parse(&self.text(sheet.file())?)
                .parts
                .iter()
                .any(|part| match part {
                    sheet_format::Part::Section(section, _) => same(section.name(), name),
                    _ => false,
                });
            if is_section {
                let kind = kind_name(document.kind());
                return Err(format!(
                    "a {kind} and a section are called `{name}`: the {kind} is `{}`; to change the section, give the {kind} another name first",
                    document.file()
                ));
            }
        }
        Ok(Some(document))
    }

    /// Replaces a text wherever it is, in a document, a presentation or a sheet.
    fn change_anywhere(
        &mut self,
        old: &str,
        new: &str,
        all: bool,
        done: &mut Done,
    ) -> Result<bool> {
        let documents = self.texts_of_parts()?;
        let sheets = self.sheets()?;
        if old.is_empty() {
            let is_sheet = documents.is_empty() && sheets.len() == 1;
            if !is_sheet && (documents.len() != 1 || !sheets.is_empty()) {
                return Err(
                    "say in `document`, `presentation` or `sheet` to which one to add".into(),
                );
            }
            if !is_sheet {
                self.replace(&documents, old, new, all, 0, done)?;
            }
            return Ok(!is_sheet);
        }
        let count = |file: &str| -> Result<usize> {
            let text = self.text(file)?;
            Ok(text.matches(&spelled(&text, old, new).0).count())
        };
        let of = |parts: &[FolioDocument]| -> Result<usize> {
            parts.iter().map(|part| count(part.file())).sum()
        };
        let (in_documents, in_sheets) = (of(&documents)?, of(&sheets)?);
        let has_sheets = !sheets.is_empty() || done.has_sheets;
        if in_documents == 0 && has_sheets {
            return Ok(false);
        }
        self.replace(&documents, old, new, all, in_sheets, done)?;
        Ok(in_sheets == 0)
    }

    /// Replaces a text in documents and presentations, where it has to be once or `all` says so.
    fn replace(
        &mut self,
        documents: &[FolioDocument],
        old: &str,
        new: &str,
        all: bool,
        in_sheets: usize,
        done: &mut Done,
    ) -> Result<()> {
        if old == new {
            return Err("`old` and `new` are the same".into());
        }
        let refuse = |document: &FolioDocument| match document.kind() {
            PartKind::Document => refuse_sections(new),
            _ => Ok(()),
        };
        if let ("", [document]) = (old, documents) {
            refuse(document)?;
            let text = self.text(document.file())?;
            let (_, new) = spelled(&text, old, new);
            let ending = match text.trim_start_matches('\u{feff}') {
                started if started.is_empty() || started.ends_with('\n') => "",
                _ if text.contains("\r\n") => "\r\n",
                _ => "\n",
            };
            self.put(document.file(), format!("{text}{ending}{new}").as_bytes())?;
            let lines = match new.lines().count() {
                1 => "1 line".into(),
                count => format!("{count} lines"),
            };
            done.lines
                .push(format!("{}: {lines} added\n", document.name()));
            return Ok(());
        }
        let mut found = Vec::new();
        for document in documents {
            let text = self.text(document.file())?;
            let (old, new) = spelled(&text, old, new);
            let places: Vec<usize> = text.match_indices(&old).map(|(at, _)| at).collect();
            if !places.is_empty() {
                refuse(document)?;
                found.push((document, text, old, new, places));
            }
        }
        let count = found.iter().map(|(.., places)| places.len()).sum::<usize>();
        if count == 0 {
            return Err(self.nowhere(documents, old)?);
        }
        if count + in_sheets > 1 && !all {
            let numbers = self.numbers()?;
            let mut problem = format!("`{}` is there {} times", short(old), count + in_sheets);
            let places = found.iter().flat_map(|(document, text, _, _, places)| {
                places.iter().map(move |at| (*document, text, *at))
            });
            for (document, text, at) in places.take(SHOWN) {
                let index = text[..at].matches('\n').count();
                let line = text.lines().nth(index).unwrap_or_default();
                let place = place_of(document.name(), index, &numbers[document.file()]);
                _ = write!(problem, "\n  {place}: {}", short(line));
            }
            if count > SHOWN {
                _ = write!(problem, "\n  and {} more", count - SHOWN);
            }
            if in_sheets > 0 {
                _ = write!(problem, "\n  and {in_sheets} in the sheets");
            }
            return Err(problem
                + "\nGive more of the text around it, say in which `document` or `presentation`, or `\"all\": true`");
        }
        for (document, _, old, new, places) in found {
            let edits = places.iter().map(|at| (*at..at + old.len(), new.clone()));
            let edits: Vec<_> = edits.collect();
            Container::edit_document(&mut self.entries, document, &edits)
                .map_err(|error| error.to_string())?;
            let places = match places.len() {
                1 => "1 place".into(),
                count => format!("{count} places"),
            };
            done.lines
                .push(format!("{}: changed in {places}\n", document.name()));
        }
        Ok(())
    }

    /// Says that a text is not there, with the line that is like it.
    fn nowhere(&self, documents: &[FolioDocument], old: &str) -> Result<String> {
        let plain = |text: &str| {
            let text = text.to_lowercase().replace(['“', '”'], "\"");
            let words: Vec<_> = text.split_whitespace().collect();
            words.join(" ").replace(['‘', '’'], "'")
        };
        let problem = format!("`{}` is not in the text", short(old));
        let wanted = old.lines().map(plain).find(|line| !line.is_empty());
        for document in documents {
            let text = self.text(document.file())?;
            for (index, line) in text.lines().enumerate() {
                if wanted.as_ref().is_some_and(|old| plain(line).contains(old)) {
                    let place = place_of(document.name(), index, &Default::default());
                    return Ok(format!(
                        "{problem}. This is like it, so copy it exactly:\n  {place}: {line}"
                    ));
                }
            }
        }
        Ok(problem + "; read it again and copy it exactly")
    }

    /// The fields that the folio prints or calculates with.
    fn used_fields(&self) -> Result<HashSet<String>> {
        let fields = self.fields()?;
        let mut used: HashSet<String> = fields.running_fields().map(str::to_owned).collect();
        for (_, field) in fields.iter() {
            let names = field.references();
            used.extend(names.map(|(name, _)| name.to_owned()));
        }
        for document in self.texts_of_parts()? {
            let parsed = parse(&self.text(document.file())?);
            used.extend(parsed.fields().map(|field| field.name.to_owned()));
            let formulas = parsed.formulas();
            used.extend(formulas.flat_map(|formula| {
                let names = formula.references();
                names.map(|(name, _)| name.to_owned())
            }));
        }
        Ok(used)
    }
}
