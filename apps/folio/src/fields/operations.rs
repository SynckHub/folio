use std::{io, path::Path, rc::Rc, sync::Arc};

use folio_editor::Selection;
use folio_format::{Evaluation, FieldValue, Fields, field_name};
use folio_package::Folio;
use gpui_kit::{prelude::*, *};
use sheet_core::{Book, FieldUse};
use sheet_format::Package;

use super::{
    FieldsTable,
    model::{List, Part, Target, Use, UseSource, source_uses},
};
use crate::{
    document_view::DiskStamp,
    documents::{DocumentResources, Mode},
    explorer::properties::page_label,
    l10n::tr,
    slides::GoToNumbers,
    tabs::TabId,
    workspace::Workspace,
};

fn archive_parts(folio: &Folio) -> io::Result<Vec<Part>> {
    folio
        .documents()
        .iter()
        .map(|entry| {
            Ok(Part {
                file: entry.file().to_owned(),
                name: entry.name().to_owned(),
                source: folio.document_text(entry.file())?,
            })
        })
        .collect()
}

/// The formulas of the sheets of a folio, as they are saved, that use its fields.
fn saved_uses(folio: &Folio, root: &Path) -> io::Result<Vec<FieldUse>> {
    let package = Package::open(root)?;
    let Some(fields) = folio.fields() else {
        return Ok(Vec::new());
    };
    let is_used = |file: &str| {
        let name = format!("{file}.");
        package.tabs.iter().any(|tab| tab.text.contains(&name))
    };
    // Reading the sheets takes longer than reading their text.
    Ok(match fields.files().any(is_used) {
        true => Book::open_package(&package).uses_of_fields(),
        false => Vec::new(),
    })
}

/// What uses the fields of a folio, as it is saved.
#[derive(Clone, Default)]
pub(super) struct Saved {
    parts: Vec<Part>,
    uses: Vec<FieldUse>,
}

impl Saved {
    fn read(root: &Path) -> io::Result<Self> {
        let folio = Folio::open(root)?;
        Ok(Self {
            parts: archive_parts(&folio)?,
            uses: saved_uses(&folio, root)?,
        })
    }
}

impl Workspace {
    /// What is there now: the open documents and sheets, and the others as they are saved.
    fn with_open(&self, root: &Path, saved: &mut Saved, cx: &App) {
        self.open_sources(root, &mut saved.parts, cx);
        if let Some(book) = self.book_at(root) {
            saved.uses = book.view.read(cx).book.uses_of_fields();
        }
    }

    fn open_sources(&self, root: &Path, parts: &mut [Part], cx: &App) {
        for tab in self.tabs.entries() {
            let view = tab.read(cx);
            if view.folio_path().as_deref() == Some(root)
                && let Some(part) = parts
                    .iter_mut()
                    .find(|part| view.document_file().as_ref() == Some(&part.file))
            {
                part.source =
                    String::from_utf8(view.editor.read(cx).bytes()).expect("UTF-8 editor");
            }
        }
    }

    pub(super) fn field_model(&self, id: EntityId, cx: &App) -> List {
        let view = self.tabs.get(id).unwrap().read(cx);
        let values = view.field_values(cx);
        let mut there = Saved::default();
        if let Some(root) = view.folio_path() {
            let FieldsTable { archive, .. } = self.tabs.fields(id).unwrap();
            let stamp = DiskStamp::read(&root).ok();
            let mut cached = archive.borrow_mut();
            if cached
                .as_ref()
                .is_none_or(|(path, known, _)| path != &root || Some(*known) != stamp)
                && let Some(stamp) = stamp
                && let Ok(saved) = Saved::read(&root)
            {
                *cached = Some((root.clone(), stamp, saved));
            }
            if let Some((path, _, saved)) = &*cached
                && path == &root
            {
                there = saved.clone();
            }
            self.with_open(&root, &mut there, cx);
        }
        if there.parts.is_empty() {
            there.parts.push(Part {
                file: view.document_file().unwrap_or_default(),
                name: view.title.to_string(),
                source: String::from_utf8(view.editor.read(cx).bytes()).expect("UTF-8 editor"),
            });
        }
        List::new(&there.parts, &there.uses, &values)
    }

    /// Every field of the folio, whether or not its Fields tab is open.
    pub(super) fn all_fields(&self, id: EntityId, cx: &App) -> List {
        self.current_field_usage(id, cx).unwrap_or_else(|_| {
            let view = self.tabs.get(id).unwrap().read(cx);
            List::new(&[], &[], &view.field_values(cx))
        })
    }

    /// The fields that can be written in the text, with what each shows.
    pub(crate) fn fields_to_insert(&self, id: EntityId, cx: &App) -> Vec<(String, Option<String>)> {
        let view = self.tabs.get(id).unwrap().read(cx);
        let values = view.field_values(cx);
        let mut evaluation = Evaluation::new(&values);
        let list = self.all_fields(id, cx);
        let title = values.value("title").map(|_| "title");
        list.keys()
            .filter(|key| *key != "title" && page_label(key).is_none())
            .chain(title)
            .map(|key| {
                let outline = values.get(key).and_then(FieldValue::outline);
                let shown = match outline {
                    Some(outline) => Some(outline),
                    None => evaluation.field(key).display().map(Into::into),
                };
                (key.to_owned(), shown)
            })
            .collect()
    }

    /// The fields that the text shows and that somebody fills.
    pub(crate) fn fields_to_fill(&self, id: EntityId, cx: &App) -> Vec<String> {
        let view = self.tabs.get(id).unwrap().read(cx);
        let values = view.field_values(cx);
        let list = self.all_fields(id, cx);
        let is_shown = |name: &str| {
            !list.uses(&Target::field(name)).is_empty()
                || values.running_fields().any(|field| field == name)
        };
        let is_open = |name: &str| {
            (name == "title" || page_label(name).is_none())
                && values
                    .get(name)
                    .is_none_or(|value| value.formula().is_none())
        };
        let running = values.running_fields();
        let running = running.filter(|name| !list.keys().any(|key| key == *name));
        let names = list.keys().chain(running);
        names
            .filter(|name| is_shown(name) && is_open(name))
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn current_field_usage(&self, id: EntityId, cx: &App) -> io::Result<List> {
        let view = self.tabs.get(id).unwrap().read(cx);
        let Some(root) = view.folio_path() else {
            return Ok(self.field_model(id, cx));
        };
        let mut there = Saved::read(&root)?;
        self.with_open(&root, &mut there, cx);
        Ok(List::new(&there.parts, &there.uses, &view.field_values(cx)))
    }

    pub(crate) fn set_field_value(
        &mut self,
        id: EntityId,
        key: &str,
        value: FieldValue,
        cx: &mut Context<Self>,
    ) -> bool {
        if !key.contains('.') && page_label(key).is_none() {
            self.status = Some(tr("fields-needs-file"));
            cx.notify();
            return false;
        }
        let mut fields = self
            .tabs
            .get(id)
            .unwrap()
            .read(cx)
            .field_values(cx)
            .into_owned();
        if fields.set_field(key, value) != Ok(true) {
            return false;
        }
        self.update_fields(id, fields, cx);
        true
    }

    pub(super) fn update_fields(&mut self, id: EntityId, fields: Fields, cx: &mut Context<Self>) {
        let root = self.tabs.get(id).unwrap().read(cx).folio_path();
        let fields = Arc::new(fields);
        for tab in self.tabs.entries() {
            let view = tab.read(cx);
            if tab.entity_id() == id || root.is_some() && view.folio_path() == root {
                view.editor.clone().update(cx, |editor, cx| {
                    let before = editor.package_fields().cloned();
                    editor.set_package_fields(Some(fields.clone()), cx);
                    if let Some(before) = before {
                        editor.record_field_edit(before);
                    }
                });
            }
        }
        self.refresh_properties(id, cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn rename_field_in_front(
        &mut self,
        from: &str,
        to: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        let id = self.tabs.active_id().unwrap();
        self.rename_field_target(id, &Target::field(from), to, window, cx)
    }

    pub(super) fn rename_field_target(
        &mut self,
        id: EntityId,
        target: &Target,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        let view = self.tabs.get(id).unwrap().read(cx);
        let Some(root) = view.folio_path() else {
            return Err(tr("fields-rename-save-first"));
        };
        if self.room(&root).is_some() && !self.flush_room(&root, window, cx) {
            return Err(tr("fields-rename-conflict"));
        }
        let initial_stamp = DiskStamp::read(&root)
            .map_err(|error| crate::diagnostics::file_diagnostic(&error).render())?;
        let open: Vec<_> = self
            .tabs
            .entries()
            .iter()
            .filter(|tab| tab.read(cx).folio_path().as_ref() == Some(&root))
            .cloned()
            .collect();
        for tab in &open {
            tab.update(cx, |view, cx| view.read_disk(window, cx))
                .map_err(|error| crate::diagnostics::file_diagnostic(&error).render())?;
            if tab.read(cx).conflict.is_some() {
                return Err(tr("fields-rename-conflict"));
            }
        }
        let mut folio = Folio::open(&root)
            .map_err(|error| crate::diagnostics::file_diagnostic(&error).render())?;
        if DiskStamp::read(&root)
            .map_err(|error| crate::diagnostics::file_diagnostic(&error).render())?
            != initial_stamp
        {
            return Err(tr("fields-rename-conflict"));
        }
        let mut parts = archive_parts(&folio)
            .map_err(|error| crate::diagnostics::file_diagnostic(&error).render())?;
        if open.iter().any(|tab| {
            let file = tab.read(cx).document_file();
            file.is_some_and(|file| !parts.iter().any(|part| part.file == file))
        }) {
            return Err(tr("fields-rename-conflict"));
        }
        self.open_sources(&root, &mut parts, cx);
        let mut fields = self
            .tabs
            .get(id)
            .unwrap()
            .read(cx)
            .field_values(cx)
            .into_owned();
        for tab in &open {
            let view = tab.read(cx);
            if view.field_values(cx).as_ref() != &fields
                && view.field_values(cx).as_ref() != folio.fields().unwrap()
            {
                return Err(tr("fields-rename-conflict"));
            }
        }
        let mut uses = saved_uses(&folio, &root)
            .map_err(|error| crate::diagnostics::file_diagnostic(&error).render())?;
        if let Some(book) = self.book_at(&root) {
            if book.conflict.is_some() {
                return Err(tr("fields-rename-conflict"));
            }
            uses = book.view.read(cx).book.uses_of_fields();
        }
        if !List::new(&parts, &uses, &fields).rename_valid(target, name) {
            return Err(tr("fields-name-conflict"));
        }
        let names = uses.iter().flat_map(|there| &there.names);
        let is_in_sheets = names.into_iter().any(|key| target.matches(key));
        fields.rename_formula_references(|key| target.renamed(key, name));
        if target.is_file() && !name.contains('.') {
            let renamed = fields.rename_file(&target.key, name);
            renamed.map_err(|_| tr("fields-name-conflict"))?;
        } else {
            fields.rename_keys(|key| field_name(key).then(|| target.renamed(key, name)).flatten());
        }
        let changed: Vec<_> = parts
            .iter()
            .map(|part| {
                let edits = part.edits(target, name);
                let mut updated = part.source.clone();
                for (range, name) in edits.iter().rev() {
                    updated.replace_range(range.clone(), name);
                }
                (edits, updated.into_bytes())
            })
            .collect();
        let texts: Vec<_> = parts
            .iter()
            .zip(&changed)
            .map(|(part, (_, bytes))| (part.file.as_str(), bytes.as_slice()))
            .collect();
        folio.set_author(&crate::tracking::author_here(cx));
        // Save the archive atomically before committing the in-memory
        // transactions. A failed write therefore leaves every buffer intact.
        let documents = folio.documents().to_vec();
        let comments: Vec<_> = documents
            .iter()
            .zip(&parts)
            .zip(&changed)
            .filter_map(|((entry, part), (edits, updated))| {
                let updated = std::str::from_utf8(updated).expect("UTF-8 field edits");
                let threads = if let Some(view) = open.iter().find_map(|tab| {
                    let view = tab.read(cx);
                    (view.document_file().as_ref() == Some(&part.file)).then_some(view)
                }) {
                    if view.comments.unreadable {
                        return None;
                    }
                    view.comments.for_source_edit(
                        view.editor.read(cx),
                        &part.source,
                        updated,
                        edits,
                    )
                } else {
                    if edits.is_empty() {
                        return None;
                    }
                    crate::comments::edit_anchors(
                        folio.comments(entry.id()).ok()?,
                        updated,
                        edits,
                        |thread| thread.anchor.resolve(&part.source),
                    )
                };
                Some((entry.id(), threads))
            })
            .collect();
        let writes: Vec<_> = comments
            .iter()
            .map(|(id, threads)| (*id, threads.as_slice()))
            .collect();
        folio
            .write_documents_with_comments(&documents, &texts, Some(&fields), &writes)
            .map_err(|error| crate::diagnostics::file_diagnostic(&error).render())?;
        for tab in &open {
            if let Some(table) = self.tabs.fields_mut(tab.entity_id())
                && target.is_file()
                && table.file.as_deref() == Some(&target.key)
            {
                table.file = Some(name.to_owned()).filter(|name| !name.contains('.'));
            }
        }
        let stamp = DiskStamp::read(&root).unwrap_or_default();
        let fields = Arc::new(fields);
        let resources = Rc::new(DocumentResources::of(folio).with_fields(Some(fields.clone())));
        for tab in &open {
            let Some(file) = tab.read(cx).document_file() else {
                // It has only the fields.
                tab.update(cx, |view, cx| {
                    view.editor.update(cx, |editor, cx| {
                        editor.set_package_fields(Some(fields.clone()), cx);
                        editor.set_resources(Some(resources.clone()), cx);
                    });
                    view.finish_field_rename(Vec::new(), fields.clone(), stamp, cx);
                });
                self.refresh_properties(tab.entity_id(), cx);
                continue;
            };
            let index = parts
                .iter()
                .position(|part| part.file == file)
                .expect("open folio entry");
            let (edits, bytes) = &changed[index];
            tab.update(cx, |view, cx| {
                view.editor.update(cx, |editor, cx| {
                    if !edits.is_empty() {
                        editor.rename_field_references(&parts[index].source, edits, window, cx);
                    }
                    editor.set_package_fields(Some(fields.clone()), cx);
                    editor.set_resources(Some(resources.clone()), cx);
                });
                if let Some((_, threads)) =
                    comments.iter().find(|(id, _)| *id == documents[index].id())
                {
                    view.comments.saved(threads.clone());
                }
                view.finish_field_rename(bytes.clone(), fields.clone(), stamp, cx);
            });
            self.refresh_properties(tab.entity_id(), cx);
        }
        if is_in_sheets {
            self.rename_fields_of_sheets(&root, target, name, window, cx);
        }
        self.sync_folio_projections(&root, cx);
        self.refresh_explorer(true, cx);
        self.search_files(window, cx);
        cx.notify();
        Ok(())
    }

    /// The formulas of the sheets have the new name too, and are saved as the documents are.
    fn rename_fields_of_sheets(
        &mut self,
        root: &Path,
        target: &Target,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = match self.open_book(root, window, cx) {
            Ok(id) => id,
            Err(error) => return self.file_error(root, error, cx),
        };
        self.follow_links(id, window, cx);
        let view = self.book(id).expect("an open book").view.clone();
        view.update(cx, |view, cx| {
            view.rename_fields(|key| target.renamed(key, name), cx);
        });
        self.save_book(id, window, cx);
        self.forget_unshown_book(id, window, cx);
    }

    pub(crate) fn field_history(
        &mut self,
        id: EntityId,
        redo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_fields_draft(window, cx);
        let view = self.tabs.get(id).unwrap().read(cx);
        let root = view.folio_path();
        let editor = view.editor.clone();
        let changed = editor.update(cx, |editor, cx| editor.undo_field_edit(redo, window, cx));
        if !changed {
            if !redo {
                self.undo_field_rename(id, window, cx);
            }
            return;
        }
        if let Some(fields) = editor.read(cx).package_fields().cloned() {
            for tab in self.tabs.entries() {
                let view = tab.read(cx);
                if tab.entity_id() != id && root.is_some() && view.folio_path() == root {
                    view.editor.clone().update(cx, |editor, cx| {
                        editor.set_package_fields(Some(fields.clone()), cx);
                    });
                }
            }
        }
        self.refresh_properties(id, cx);
        cx.notify();
    }

    fn undo_field_rename(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, to)) = self
            .tabs
            .fields(id)
            .and_then(|table| table.rename_undo.last())
            .cloned()
        else {
            return;
        };
        let target = Target {
            key: to,
            group: from.group,
        };
        match self.rename_field_target(id, &target, &from.key, window, cx) {
            Ok(()) => {
                self.tabs.fields_mut(id).unwrap().rename_undo.pop();
                self.select_target(id, from, cx);
                self.status = None;
            }
            Err(error) => self.status = Some(error),
        }
        cx.notify();
    }

    pub(super) fn open_field_use(
        &mut self,
        id: EntityId,
        occurrence: &Use,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.tabs.get(id).unwrap().read(cx);
        let file = match &occurrence.source {
            UseSource::Document { file, .. } => file,
            UseSource::Sheet { place } => {
                let there = GoToNumbers {
                    from: place.clone(),
                    cell: None,
                };
                self.dismiss_overlay(window, cx);
                return self.go_to_numbers(id, &there, window, cx);
            }
            UseSource::Formula { field } => {
                let values = view.field_values(cx);
                let current = values.get(field).is_some_and(|owner| {
                    owner
                        .references()
                        .any(|(key, span)| key == occurrence.key && span == occurrence.span)
                });
                if !current {
                    self.status = Some(tr("fields-use-changed"));
                    cx.notify();
                    return;
                }
                let target = Target::field(field);
                self.dismiss_overlay(window, cx);
                let table = self.tabs.fields_mut(id).unwrap();
                table.unfilled = false;
                table
                    .search
                    .update(cx, |search, cx| search.set_value("", window, cx));
                self.select_target(id, target, cx);
                self.begin_field_edit(None, window, cx);
                return;
            }
        };
        let tab = if let Some(root) = view.folio_path() {
            self.open_folio_document(&root, file, window, cx)
        } else {
            Some(id)
        };
        let Some(tab) = tab else {
            return;
        };
        let view = self.tabs.get(tab).unwrap().read(cx);
        let mode = if view.mode == Mode::Output {
            Mode::RichText
        } else {
            view.mode
        };
        let bytes = view.editor.read(cx).bytes();
        let source = std::str::from_utf8(&bytes).expect("UTF-8 editor");
        if !source_uses(&folio_format::parse(source))
            .into_iter()
            .any(|(key, span)| key == occurrence.key && span == occurrence.span)
        {
            self.status = Some(tr("fields-use-changed"));
            cx.notify();
            return;
        }
        let selection = Selection {
            anchor: occurrence.span.start,
            head: occurrence.span.end,
        };
        self.dismiss_overlay(window, cx);
        self.jump_to_tab(tab, mode, selection, window, cx);
    }

    pub(super) fn current_fields(&self) -> Option<EntityId> {
        if let Some(TabId::Fields(id)) = self.tabs.active_tab() {
            Some(id)
        } else {
            None
        }
    }
}
