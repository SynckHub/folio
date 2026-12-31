//! Fields and tables of documents that come from the sheets of their folio.
//! Those of open documents follow each change of the sheets. The others are
//! written when the sheets are saved.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use folio_format::Window as SheetPart;
use folio_format::{
    FieldType, FieldValue, Fields, Lists,
    commands::{self, Edit},
};
use folio_package::{Folio, FolioDocument, PartKind};
use gpui_kit::{prelude::*, *};
use sheet_core::{Book, Id};
use sheet_format::{Cells, DocumentText, Documents};
use sheet_links::{
    links::{self, Follow},
    windows,
};
use slide_format::Deck;

use crate::{
    comments::edit_anchors,
    document_view::DiskStamp,
    documents::DocumentView,
    explorer::properties::page_label,
    insert::Insert,
    l10n::{tr, tr_args},
    slides::{GoToNumbers, difference, window_thing},
    workspace::{Overlay, PickerKind, Workspace},
};

type Renames = BTreeMap<String, String>;

/// What the documents of a folio have from its open sheets.
#[derive(Default)]
pub(crate) struct Links {
    follow: Follow,
    /// The sources in the file of the folio, and when it was read for them.
    saved: BTreeSet<String>,
    stamp: DiskStamp,
    /// The documents in that file.
    pub(crate) documents: Documents,
    /// How the sources in that file are written now.
    renames: Renames,
    problems: BTreeSet<String>,
}

impl Links {
    fn read_saved(&mut self, book: &Book, root: &Path) {
        let stamp = DiskStamp::read(root).unwrap_or_default();
        if stamp == self.stamp {
            return;
        }
        // One that cannot be read says so where it is opened.
        if let Ok(folio) = Folio::open(root)
            && let Ok(documents) = saved_documents(&folio)
        {
            let list = documents.list.iter();
            let texts: Vec<_> = list.map(|document| document.text.as_str()).collect();
            self.saved = links::sources(&documents.fields, &texts);
            for (_, deck) in decks(&folio) {
                self.saved.extend(windows::sources(book, &deck));
            }
            self.documents = documents;
            self.stamp = stamp;
        }
    }

    fn note_renames(&mut self, renames: &Renames) {
        let mut all = Renames::new();
        for source in &self.saved {
            let now = self.renames.get(source).unwrap_or(source);
            let new = renames.get(now).unwrap_or(now);
            if new != source {
                all.insert(source.clone(), new.clone());
            }
        }
        self.renames = all;
    }
}

/// The documents in the file of a folio.
pub(crate) fn saved_documents(folio: &Folio) -> io::Result<Documents> {
    let list = folio.documents().iter().map(|document| {
        Ok(DocumentText {
            file: document.file().to_owned(),
            name: document.name().to_owned(),
            text: folio.document_text(document.file())?,
        })
    });
    Ok(Documents {
        list: list.collect::<io::Result<_>>()?,
        fields: folio.fields().cloned().unwrap_or_default(),
        lists: Lists::new(),
    })
}

/// The presentations of a folio that show something of its sheets.
fn decks(folio: &Folio) -> Vec<(FolioDocument, Deck)> {
    let parts = folio.parts().iter();
    let slides = parts.filter(|part| part.kind() == PartKind::Slides);
    let decks = slides.filter_map(|part| {
        let deck = Deck::parse(&folio.document_text(part.file()).ok()?);
        (!deck.windows().is_empty()).then(|| (part.clone(), deck))
    });
    decks.collect()
}

/// The fields as the sheets have them, if that is not what they are.
fn followed_fields(book: &Book, fields: &Fields, renames: &Renames) -> Option<Fields> {
    fields.sources().next()?;
    let mut renamed = fields.clone();
    renamed.rename_sources(|source| renames.get(source).cloned());
    let now = links::update(book, &renamed, &[]).fields.unwrap_or(renamed);
    (now != *fields).then_some(now)
}

/// The edits that make the tables of a text what the sheets have. The second
/// ones are of the text that the first ones leave.
fn followed_text(book: &Book, text: &str, renames: &Renames) -> [Vec<Edit>; 2] {
    let renamed = links::rename_sources(text, renames);
    let after = edited(text, &renamed);
    let mut update = links::update(book, &Fields::default(), &[&after]);
    [renamed, update.texts.remove(0)]
}

fn edited(text: &str, edits: &[Edit]) -> String {
    let mut text = text.to_owned();
    for (range, new) in edits.iter().rev() {
        text.replace_range(range.clone(), new);
    }
    text
}

impl Workspace {
    pub(crate) fn documents_of(&self, root: &Path, cx: &App) -> Vec<Entity<DocumentView>> {
        let tabs = self.tabs.entries().iter();
        tabs.filter(|tab| tab.read(cx).folio_path().as_deref() == Some(root))
            .cloned()
            .collect()
    }

    /// After a change of the sheets, the open documents say what they have now.
    pub(crate) fn follow_links(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book_mut(id) else {
            return;
        };
        let root = book.root().to_owned();
        book.links.read_saved(&book.view.read(cx).book, &root);
        let renames = book.links.follow.renames(&book.view.read(cx).book);
        book.links.note_renames(&renames);
        let open = self.documents_of(&root, cx);
        self.link_documents(id, &open, &renames, window, cx);
        self.give_documents(id, cx);
    }

    /// The sheets can read the documents as they are now, saved or not.
    pub(crate) fn give_documents(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(book) = self.book(id) else {
            return;
        };
        let root = book.root().to_owned();
        let mut documents = self.live_documents(&root, book.links.documents.clone(), cx);
        let view = book.view.clone();
        links::give_lists(&view.read(cx).book, &mut documents);
        let lists = Arc::new(documents.lists.clone());
        view.update(cx, |view, cx| view.set_documents(documents, cx));
        for tab in self.documents_of(&root, cx) {
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| editor.set_records(lists.clone(), cx));
        }
    }

    /// The sheets have the fields and the settings of the folio as they are now.
    pub(crate) fn follow_fields(&mut self, root: &Path, fields: &Fields, cx: &mut Context<Self>) {
        let Some(book) = self.book_at(root) else {
            return;
        };
        let view = &book.view;
        if view.read(cx).book.documents().fields != *fields {
            self.give_documents(view.entity_id(), cx);
        }
    }

    /// Whether text of a folio with an open document repeats for the records of its sheets.
    pub(crate) fn has_repeats(&self, root: &Path, cx: &App) -> bool {
        let members = self.members(root, cx);
        let mut members = members.iter().map(|member| member.syntax);
        members.any(|document| !document.record_sources().is_empty())
    }

    /// The documents of a folio with what those that are open have now.
    pub(crate) fn live_documents(
        &self,
        root: &Path,
        mut documents: Documents,
        cx: &App,
    ) -> Documents {
        for tab in self.documents_of(root, cx) {
            let tab = tab.read(cx);
            let editor = tab.editor.read(cx);
            let file = tab.document_file();
            let mut list = documents.list.iter_mut();
            if let Some(there) = list.find(|there| Some(&there.file) == file.as_ref()) {
                there.text = editor.snapshot().text();
            }
            if let Some(fields) = editor.package_fields() {
                documents.fields = Fields::clone(fields);
            }
        }
        documents
    }

    /// The same for a document that was just opened.
    pub(crate) fn link_opened(
        &mut self,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = tab.read(cx).folio_path();
        let has_repeats = root.as_ref().is_some_and(|root| self.has_repeats(root, cx));
        if tab.read(cx).has_windows() || has_repeats || tab.read(cx).has_repeats() {
            // It has none of what it shows of the sheets, and it is not among the tabs yet.
            if let Some(root) = &root {
                let staged = tab.read(cx).staged_folio.clone();
                let staged = staged.or_else(|| self.staging_for(root, cx));
                if let Err(error) = self.open_book_of(root, staged, window, cx) {
                    self.file_error(root, error, cx);
                }
            }
        }
        if let Some(book) = root.and_then(|root| self.book_at(&root)) {
            let (id, renames) = (book.id(), book.links.renames.clone());
            self.link_documents(id, std::slice::from_ref(tab), &renames, window, cx);
            self.give_documents(id, cx);
            // It has no tab yet.
            let sheets = self.book(id).map(|book| book.view.read(cx));
            let lists = sheets.map(|sheets| Arc::new(sheets.book.documents().lists.clone()));
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_records(lists.unwrap_or_default(), cx);
            });
        }
    }

    /// The sheets are those of the folio again, and with them the names.
    pub(crate) fn reset_links(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book_mut(id) else {
            return;
        };
        let root = book.root().to_owned();
        let links = std::mem::take(&mut book.links);
        book.links.read_saved(&book.view.read(cx).book, &root);
        let back = links.renames.into_iter().map(|(old, new)| (new, old));
        let open = self.documents_of(&root, cx);
        self.link_documents(id, &open, &back.collect(), window, cx);
        self.give_documents(id, cx);
    }

    fn link_documents(
        &mut self,
        id: EntityId,
        open: &[Entity<DocumentView>],
        renames: &Renames,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editors: Vec<_> = open.iter().map(|tab| tab.read(cx).editor.clone()).collect();
        let is_in_room = self.is_in_room(id, cx);
        let Some(book) = self.book_mut(id) else {
            return;
        };
        let Links { follow, saved, .. } = &mut book.links;
        let mut problems = BTreeSet::new();
        book.view.update(cx, |view, cx| {
            // What the file has is written in another way since the renames.
            let mut sources = saved.clone();
            for tab in open {
                sources.extend(tab.update(cx, |tab, cx| {
                    tab.follow_sheets(&view.book, renames, window, cx)
                }));
            }
            for editor in editors {
                editor.update(cx, |editor, cx| {
                    let book = &view.book;
                    let mut text = editor.snapshot().text();
                    // In a room the server does it, once for everybody.
                    if !is_in_room {
                        editor.follow_fields(|fields| followed_fields(book, fields, renames), cx);
                    }
                    if !is_in_room && links::may_follow(&text) {
                        for edits in followed_text(book, &text, renames) {
                            if !edits.is_empty() {
                                text = edited(&text, &edits);
                                editor.follow_edits(&edits, window, cx);
                            }
                        }
                    }
                    let none = Fields::default();
                    let fields = editor.package_fields().map_or(&none, |fields| fields);
                    sources.extend(links::sources(fields, &[&text]));
                    let left = links::update(book, fields, &[&text]).problems;
                    problems.extend(left.into_iter().map(|problem| problem.reason));
                });
            }
            follow.watch(&mut view.book, &sources);
        });
        let new = problems.difference(&book.links.problems).next().cloned();
        book.links.problems = problems;
        if let Some(new) = new {
            self.status = Some(new.into());
            cx.notify();
        }
    }

    /// The sheets were saved, so the documents without a tab get what they have.
    pub(crate) fn save_links(&mut self, id: EntityId, cx: &mut Context<Self>) -> io::Result<()> {
        let Some(book) = self.book(id) else {
            return Ok(());
        };
        let root = book.root().to_owned();
        if self.room(&root).is_some() {
            return Ok(());
        }
        let result = self.write_links(id, &root, cx);
        if let Some(book) = self.book_mut(id) {
            book.links.renames = Renames::default();
        }
        result
    }

    /// The same in `path`, which is the folio of the sheets or a copy of it.
    pub(crate) fn write_links(&self, id: EntityId, path: &Path, cx: &App) -> io::Result<()> {
        let Some(book) = self.book(id).filter(|book| !book.links.saved.is_empty()) else {
            return Ok(());
        };
        let open: BTreeSet<_> = self
            .documents_of(book.root(), cx)
            .iter()
            .filter_map(|tab| tab.read(cx).document_file())
            .collect();
        let renames = &book.links.renames;
        let sheets = &book.view.read(cx).book;
        let author = crate::tracking::author_here(cx);
        let mut folio = Folio::open(path)?;
        folio.set_author(&author);
        let documents = folio.documents().to_vec();
        let (mut texts, mut comments) = (Vec::new(), Vec::new());
        for document in &documents {
            let text = folio.document_text(document.file())?;
            if open.contains(document.file()) || !links::may_follow(&text) {
                continue;
            }
            let mut threads = folio.comments(document.id())?;
            let mut now = text.clone();
            for edits in followed_text(sheets, &text, renames) {
                let after = edited(&now, &edits);
                threads = edit_anchors(threads, &after, &edits, |thread| {
                    thread.anchor.resolve(&now)
                });
                now = after;
            }
            if now != text {
                texts.push((document.file().to_owned(), now));
                comments.push((document.id().to_owned(), threads));
            }
        }
        for (part, mut deck) in decks(&folio) {
            if open.contains(part.file()) {
                continue;
            }
            let was = deck.text();
            if deck.rename_sources(renames) {
                let text = deck.text();
                let edit = [difference(&was, &text)];
                let threads = edit_anchors(folio.comments(part.id())?, &text, &edit, |thread| {
                    thread.anchor.resolve(&was)
                });
                texts.push((part.file().to_owned(), text));
                comments.push((part.id().to_owned(), threads));
            }
        }
        // Those of open documents are saved with them.
        let fields = folio.fields().filter(|_| open.is_empty());
        let fields = fields.and_then(|fields| followed_fields(sheets, fields, renames));
        if fields.is_some() || !texts.is_empty() {
            let texts: Vec<_> = texts
                .iter()
                .map(|(f, t)| (f.as_str(), t.as_bytes()))
                .collect();
            let comments: Vec<_> = comments
                .iter()
                .map(|(i, t)| (i.as_str(), t.as_slice()))
                .collect();
            folio.write_documents_with_comments(&documents, &texts, fields.as_ref(), &comments)?;
        }
        Ok(())
    }
}

/// The name of a field for a source: `Terms!Price` is `price` in the file of `terms`.
fn name_for(from: &str, is_free: impl Fn(&str) -> bool) -> String {
    let plain = |text: &str| {
        let mut name = String::new();
        for c in text.chars() {
            match c {
                c if c.is_ascii_alphanumeric() => name.push(c.to_ascii_lowercase()),
                _ if !name.is_empty() && !name.ends_with('_') => name.push('_'),
                _ => {}
            }
        }
        let name = name.trim_end_matches('_').to_owned();
        if name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            name
        } else {
            format!("value_{name}")
        }
    };
    let (section, last) = from.rsplit_once(['!', '[']).unwrap_or((from, "value"));
    let name = format!("{}.{}", plain(section), plain(last));
    let more = (2..).map(|number| format!("{name}_{number}"));
    let mut names = std::iter::once(name.clone()).chain(more);
    names.find(|name| is_free(name)).expect("one is free")
}

impl Workspace {
    /// The sheets of the folio of a document.
    pub(crate) fn sheets_beside(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let root = self.tabs.get(id)?.read(cx).folio_path()?;
        match self.open_book(&root, window, cx) {
            Ok(book) => Some(book),
            Err(error) => {
                self.file_error(&root, error, cx);
                None
            }
        }
    }

    /// Undo or redo may have brought back what a sheet had before.
    pub(crate) fn link_again(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(book) = self.sheets_beside(id, window, cx) {
            self.follow_links(book, window, cx);
            self.forget_unshown_book(book, window, cx);
        }
    }

    /// What a field gets from a source: as the type that it has, or as the one
    /// that fits a field without any.
    pub(crate) fn value_of_source(
        &mut self,
        id: EntityId,
        from: &str,
        kind: Option<&FieldType>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<FieldValue, String> {
        let Some(id) = self.sheets_beside(id, window, cx) else {
            return Err(tr("no-sheets-to-insert").into());
        };
        let book = &self.book(id).expect("an open book").view.read(cx).book;
        let fitting = || links::fitting_value(book, from);
        let value = match kind {
            Some(kind) => links::field_value(book, from, kind),
            None => fitting().map_or_else(|| links::field_value(book, from, &FieldType::Text), Ok),
        };
        self.forget_unshown_book(id, window, cx);
        value
    }

    /// The names, tables and reports of the sheets, with what they have.
    pub(crate) fn sources_to_insert(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Insert> {
        let id = self.tabs.active_id();
        let active = self.tabs.active();
        // On a slide one value stands in the words.
        let is_slides = active.is_some_and(|tab| tab.read(cx).shows_slides());
        let editor = active.map(|tab| tab.read(cx).editor.clone());
        let Some(id) = id.and_then(|id| self.sheets_beside(id, window, cx)) else {
            return Vec::new();
        };
        let book = &self.book(id).expect("an open book").view.read(cx).book;
        let mut inserts = Vec::new();
        // The columns come first where the lines repeat for each row of a table.
        let editor = editor.map(|editor| editor.read(cx));
        let around = editor.and_then(|editor| editor.repeat_around(editor.selections()[0].head));
        if let Some((name, from)) = around
            && let Ok(list) = links::records(book, &from)
        {
            let first = list.rows.first();
            inserts.extend(list.names.iter().enumerate().map(|(column, title)| Insert {
                label: format!("{name}.{title}").into(),
                hint: first.and_then(|row| Some(row.get(column)?.clone().into())),
                text: format!("[[{name}.{title}]]").into(),
            }));
        }
        for section in book
            .doc()
            .sections()
            .filter(|section| section.words().is_none())
        {
            if section.is_charts() {
                if is_slides && book.things(section.id).len() == 1 {
                    inserts.push(Insert::source(&section.name, None));
                }
                continue;
            }
            if !section.has_cells() {
                continue;
            }
            let quoted = sheet_core::quote(&section.name);
            let names = book.names(section.id).into_iter();
            let names = names.map(|(name, _)| format!("{quoted}!{name}"));
            for source in names.chain([section.name.clone()]) {
                let hint = if let Some(value) = links::fitting_value(book, &source) {
                    if is_slides {
                        continue;
                    }
                    value.display().map(|shown| shown.to_owned().into())
                } else if let Ok(rows) = links::table_rows(book, &source) {
                    let mut args = FluentArgs::new();
                    args.set("rows", rows.len());
                    args.set("columns", rows[0].len());
                    Some(tr_args("from-sheet-size", &args))
                } else {
                    continue;
                };
                inserts.push(Insert::source(&source, hint));
            }
        }
        self.forget_unshown_book(id, window, cx);
        inserts
    }

    /// The tables that lines can repeat for, with how many rows each has.
    pub(crate) fn tables_to_repeat(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Insert> {
        let id = self.tabs.active_id();
        let Some(id) = id.and_then(|id| self.sheets_beside(id, window, cx)) else {
            return Vec::new();
        };
        let book = &self.book(id).expect("an open book").view.read(cx).book;
        let sections = book.doc().sections();
        let tables = sections.filter(|section| section.has_cells());
        let tables = tables.filter_map(|section| {
            let list = links::records(book, &section.name).ok()?;
            let mut args = FluentArgs::new();
            args.set("rows", list.rows.len());
            args.set("columns", list.names.len());
            let hint = tr_args("from-sheet-size", &args);
            Some(Insert::source(&section.name, Some(hint)))
        });
        let tables = tables.collect();
        self.forget_unshown_book(id, window, cx);
        tables
    }

    /// Repeats the selected lines for each row of a table.
    pub(crate) fn insert_repeat(
        &mut self,
        from: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let is_placed = tab.update(cx, |view, cx| {
            let selections = view.format_selections(cx);
            let change = commands::insert_repeat(view.text_target().0, selections[0], from);
            let is_placed = !change.edits.is_empty();
            view.apply_format_change(change, window, cx);
            is_placed
        });
        if !is_placed {
            self.status = Some(tr("repeat-elsewhere"));
            cx.notify();
        }
        self.link_again(tab.entity_id(), window, cx);
    }

    /// Puts a part of the sheets on a slide of the folio: of its only presentation, of the one
    /// that somebody chooses, or of a new one.
    pub(crate) fn show_on_slide(
        &mut self,
        book: EntityId,
        part: &SheetPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.book(book).map(|book| book.root().to_owned()) else {
            return;
        };
        let folio = match Folio::open(&root) {
            Ok(folio) => folio,
            Err(error) => return self.file_error(&root, error, cx),
        };
        let parts = folio.parts().iter();
        let slides = parts.filter(|part| part.kind() == PartKind::Slides);
        let slides: Vec<_> = slides.collect();
        match slides[..] {
            [] => self.new_slides_with(&root, part, window, cx),
            [only] => self.show_in(&root, only.file(), part, window, cx),
            _ => {
                let choices = slides.iter().map(|part| Insert {
                    label: part.name().to_owned().into(),
                    hint: None,
                    text: part.file().to_owned().into(),
                });
                let choices = choices.collect();
                self.open_picker(PickerKind::Presentations, window, cx);
                if let Some(Overlay::Picker(picker)) = &mut self.overlay {
                    picker.inserts = choices;
                }
                self.for_slide = Some((root, part.clone()));
            }
        }
    }

    /// Shows a part of the sheets in this presentation, and goes there.
    pub(crate) fn show_in(
        &mut self,
        root: &Path,
        file: &str,
        part: &SheetPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.open_folio_document(root, file, window, cx) else {
            return;
        };
        self.activate(id, window, cx);
        if let Some(tab) = self.tabs.get(id).cloned() {
            tab.update(cx, |view, cx| view.show_sheet_part(part, window, cx));
        }
    }

    /// Goes from a copy of the lines that repeat to its row of the table.
    pub(crate) fn go_to_record(
        &mut self,
        id: EntityId,
        from: &str,
        record: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.sheets_beside(id, window, cx) else {
            return;
        };
        let sheets = &self.book(book).expect("an open book").view.read(cx).book;
        match links::record_cell(sheets, from, record) {
            Ok((section, row, column)) => {
                self.go_to_cells(book, section, Cells::cell(row, column), window, cx);
            }
            Err(reason) => self.status = Some(reason.into()),
        }
        cx.notify();
    }

    pub(crate) fn go_to_cells(
        &mut self,
        book: EntityId,
        section: Id,
        cells: Cells,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.book(book).expect("an open book").view.clone();
        let doc = view.read(cx).book.doc();
        let Some((tab, _)) = doc.place(section) else {
            return;
        };
        let sheet = doc.tabs[tab].key;
        self.show_sheet(book, sheet, window, cx);
        view.update(cx, |view, cx| view.go_to(section, cells, window, cx));
    }

    /// Goes from a slide to the cells that it shows.
    pub(crate) fn go_to_numbers(
        &mut self,
        id: EntityId,
        GoToNumbers { from, cell }: &GoToNumbers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.sheets_beside(id, window, cx) else {
            return;
        };
        let sheets = &self.book(book).expect("an open book").view.read(cx).book;
        let found = sheets.place_of(from).and_then(|(id, area)| {
            let (rows, columns) = sheets.section(id)?.size();
            let cells = match cell {
                Some((row, column)) => Some(Cells::cell(*row, *column)),
                None => area.and_then(|area| area.within(rows, columns)),
            };
            Ok((id, cells.unwrap_or(Cells::cell(1, 1))))
        });
        match found {
            Ok((section, cells)) => self.go_to_cells(book, section, cells, window, cx),
            Err(reason) => self.status = Some(reason.into()),
        }
        cx.notify();
    }

    /// Writes a field for one cell, and a table for more, that stay what the
    /// sheet has.
    pub(crate) fn insert_from_sheet(
        &mut self,
        from: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let id = tab.entity_id();
        if from.starts_with("[[") {
            return self.insert_text(from, window, cx);
        }
        if tab.read(cx).shows_slides() {
            let part = SheetPart {
                from: from.to_owned(),
                ..SheetPart::default()
            };
            let thing = window_thing(&part);
            tab.update(cx, |view, cx| view.add_thing(thing, window, cx));
            return;
        }
        let Some(book) = self.sheets_beside(id, window, cx) else {
            return;
        };
        let sheets = &self.book(book).expect("an open book").view.read(cx).book;
        let found = match links::fitting_value(sheets, from) {
            Some(value) => Ok(Ok(value)),
            None => links::table_rows(sheets, from).map(Err),
        };
        match found {
            Ok(Ok(value)) => {
                let values = tab.read(cx).field_values(cx).into_owned();
                let mut there = values.sources();
                let there = there.find(|(_, source)| *source == from);
                let name = match there {
                    Some((name, _)) => name.to_owned(),
                    None => {
                        // One that the text has already, and that is empty, is
                        // what this fills.
                        let is_free = |name: &str| {
                            let there = values.get(name);
                            there.is_none_or(|there| {
                                there.display().or(there.formula()).is_none()
                                    && there.source().is_none()
                            }) && page_label(name).is_none()
                        };
                        let name = name_for(from, is_free);
                        self.set_field_value(id, &name, value, cx);
                        name
                    }
                };
                self.insert_text(&format!("{{{{{name}}}}}"), window, cx);
            }
            Ok(Err(rows)) => {
                let table = links::table_from(sheets, from, &rows);
                let is_placed = tab.update(cx, |view, cx| {
                    let selections = view.format_selections(cx);
                    let document = view.text_target().0;
                    let change = commands::insert_table(document, selections[0], &table);
                    let is_placed = !change.edits.is_empty();
                    view.apply_format_change(change, window, cx);
                    is_placed
                });
                if !is_placed {
                    self.status = Some(tr("from-sheet-elsewhere"));
                }
            }
            Err(reason) => self.status = Some(reason.into()),
        }
        self.follow_links(book, window, cx);
        self.forget_unshown_book(book, window, cx);
        cx.notify();
    }
}
