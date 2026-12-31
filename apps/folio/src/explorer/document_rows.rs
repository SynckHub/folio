use crate::chrome::input;
use std::{
    ffi::OsStr,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use folio_editor::Selection;
use folio_format::{Cover, Fields, Margins, OwnPages, Paper};
use folio_package::{Container, FileStamp, Folio, FolioDocument, PartKind, Publication};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::*,
    *,
};
use publish::Publisher;

use super::{RowKey, package::Contents};
use crate::{
    books::OpenBook,
    documents::{
        DocumentView, Location, MAIN, OutputSources, StagedFolio, default_presentation_name,
        is_slides, path_stem,
    },
    file_commands::{is_powerpoint_path, powerpoint_notice, read_powerpoint, require_extension},
    l10n::{tr, tr_args},
    metrics,
    palette::Palette,
    preferences::Settings,
    tabs::TabId,
    workspace::{Panel, Workspace},
};

pub(super) struct Rename {
    pub(super) root: PathBuf,
    /// The part of the folio. None is the folio itself.
    pub(super) file: Option<String>,
    /// The tab that it is written in, and not the Explorer.
    tab: Option<TabId>,
    pub(super) input: Entity<InputState>,
    return_focus: FocusHandle,
    _subscription: Subscription,
}

#[derive(Clone)]
pub(super) struct DocumentDrag {
    pub(super) root: PathBuf,
    pub(super) file: String,
    pub(super) name: SharedString,
}

pub(super) struct DragLabel(SharedString, Palette);

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        document_drag_label(self.0.clone(), self.1, cx)
    }
}

pub(super) fn document_drag_label(name: SharedString, palette: Palette, cx: &App) -> Div {
    div()
        .px(metrics::S8)
        .py(metrics::S4)
        .rounded(metrics::RADIUS)
        .bg(palette.accent)
        .text_color(white())
        .text_size(metrics::text(cx))
        .max_w(metrics::DRAG_LABEL_MAX_WIDTH)
        .truncate()
        .child(name)
}

pub(super) fn drag_label(drag: &DocumentDrag, palette: Palette, cx: &mut App) -> Entity<DragLabel> {
    cx.new(|_| DragLabel(drag.name.clone(), palette))
}

const TRASH_ORIGIN: &str = " (from ";

fn trash_origin(root: &Path) -> String {
    format!("{TRASH_ORIGIN}{})", path_stem(root))
}

fn imported_document_name<'a>(stem: &'a str, root: &Path) -> &'a str {
    if let Some(name) = stem.strip_suffix(&trash_origin(root)) {
        return if name.is_empty() { stem } else { name };
    }
    let Some(base) = stem.strip_suffix(')') else {
        return stem;
    };
    // Find the opening parenthesis of the final group, accounting for parentheses in the folio stem.
    let mut depth = 0;
    for (index, bracket) in base.rmatch_indices(['(', ')']) {
        match bracket {
            ")" => depth += 1,
            "(" if depth > 0 => depth -= 1,
            _ => {
                if base[index..]
                    .strip_prefix(TRASH_ORIGIN.trim_start())
                    .is_some_and(|origin| !origin.is_empty())
                    && let Some(name) = base[..index]
                        .strip_suffix(' ')
                        .filter(|name| !name.is_empty())
                {
                    return name;
                }
                return stem;
            }
        }
    }
    // A folio stem can also contain unpaired parentheses.
    base.rsplit_once(TRASH_ORIGIN)
        .filter(|(name, origin)| !name.is_empty() && !origin.is_empty())
        .map_or(stem, |(name, _)| name)
}

fn trash_copy(
    root: &Path,
    name: &str,
    extension: &str,
    bytes: &[u8],
    trash: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let filename = format!("{name}{}.{extension}", trash_origin(root));
    if Path::new(&filename).file_name() != Some(OsStr::new(&filename))
        || (cfg!(windows) && filename.contains(':'))
    {
        return Err(io::Error::other(
            tr("explorer-trash-document-name-error").to_string(),
        ));
    }
    #[cfg(unix)]
    let temporary = {
        use std::os::unix::fs::PermissionsExt;
        tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()?
    };
    #[cfg(not(unix))]
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join(filename);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?
        .write_all(bytes)?;
    trash(&path)
}

pub(crate) fn trash_document(path: &Path) -> io::Result<()> {
    if cfg!(test) {
        panic!("tests must inject a Trash function");
    }
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = trash::TrashContext::new();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context.delete(path).map_err(io::Error::other)
    }
    #[cfg(not(target_os = "macos"))]
    trash::delete(path).map_err(io::Error::other)
}

/// Whether the part has another place now.
pub(crate) fn place_part(
    folio: &mut Folio,
    file: &str,
    target: &str,
    after: bool,
) -> io::Result<bool> {
    let is_part = |file: &str| folio.parts().iter().any(|part| part.file() == file);
    // A sheet can be newer than the file.
    if [file, target].map(is_part) == [false; 2] {
        return Ok(false);
    }
    folio.move_beside(file, target, after)
}

/// The name of one more presentation in a folio.
fn next_presentation_name(folio: &Folio) -> SharedString {
    let there = folio
        .parts()
        .iter()
        .filter(|part| part.kind() == PartKind::Slides);
    default_presentation_name(there.count() + 1)
}

/// An open document of a folio, and what it has.
pub(crate) struct OpenPart {
    pub(crate) tab: Entity<DocumentView>,
    file: Option<String>,
    pub(crate) bytes: Vec<u8>,
    pub(crate) comments: Option<Vec<folio_package::CommentThread>>,
    pub(crate) fields: Option<Arc<Fields>>,
}

impl Workspace {
    pub(crate) fn document_entries(&self, root: &Path) -> Option<&[FolioDocument]> {
        let contents = self.explorer.contents(root)?;
        Some(contents.documents.as_slice())
    }

    /// The documents and the sheets of a folio.
    fn part_entries(&self, root: &Path) -> Option<Vec<FolioDocument>> {
        if let Some(entries) = self.explorer.entries(root) {
            return Some(entries.to_vec());
        }
        let folio = Folio::open(root).ok()?;
        Some(Contents::from_folio(&folio).parts)
    }

    /// Shows a document or a sheet of a folio.
    pub(crate) fn show_part(
        &mut self,
        root: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if super::is_sheet(file) {
            return self.open_sheet(root, file, window, cx).is_some();
        }
        let Some(id) = self.open_folio_document(root, file, window, cx) else {
            return false;
        };
        self.activate(id, window, cx);
        true
    }

    /// Shows what a folio begins with.
    pub(crate) fn show_folio(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let parts = self.part_entries(root).unwrap_or_default();
        let file = parts.first().map_or(MAIN, FolioDocument::file);
        self.show_part(root, file, window, cx)
    }

    pub(crate) fn output_sources(&self, tab: &DocumentView, cx: &App) -> OutputSources {
        self.collect_output_sources(tab, false, cx)
    }

    pub(crate) fn collect_output_sources(
        &self,
        tab: &DocumentView,
        word: bool,
        cx: &App,
    ) -> OutputSources {
        let mut output = OutputSources {
            windows: tab.windows(),
            ..OutputSources::default()
        };
        let Some(root) = tab.folio_path() else {
            return output;
        };
        if !tab.is_slides()
            && let Some(ready) = self.on_paper.get(&root)
        {
            output.sheets = Some(ready.sheets.clone());
            output.windows = Some(ready.windows.clone());
        }
        for tab in self.tabs.entries() {
            let view = tab.read(cx);
            if view.folio_path().as_ref() != Some(&root) {
                continue;
            }
            let Some(file) = view.document_file() else {
                continue;
            };
            let editor = view.editor.read(cx);
            if view.is_slides() {
                output.open_slides.insert(file, editor.snapshot().text());
                continue;
            }
            let source = if word {
                let source = String::from_utf8(editor.bytes()).expect("UTF-8 editor");
                if let Some(authors) = view.change_authors(source.as_bytes()) {
                    output.open_authors.insert(file.clone(), authors.clone());
                }
                if !view.comments.unreadable {
                    output
                        .open_comments
                        .insert(file.clone(), view.comments.for_export(editor, &source));
                }
                source
            } else {
                editor.snapshot().text()
            };
            output.open.insert(file, source);
        }
        output
    }

    pub(crate) fn open_folio_primary(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        // One that cannot be read says so when it is opened.
        let parts = self.part_entries(root).unwrap_or_default();
        let first = |kind| parts.iter().find(|part| part.kind() == kind);
        // A folio can have a presentation and no document, and only sheets too.
        let text = first(PartKind::Document).or_else(|| first(PartKind::Slides));
        let location = match text {
            None if !parts.is_empty() => Location::Contents(root.to_owned()),
            _ => Location::folio_document(root.to_owned(), text.map_or(MAIN, FolioDocument::file)),
        };
        self.open_part_at(root, location, window, cx)
    }

    pub(crate) fn open_folio_document(
        &mut self,
        root: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let location = Location::folio_document(root.to_owned(), file);
        self.open_part_at(root, location, window, cx)
    }

    fn open_part_at(
        &mut self,
        root: &Path,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let file = location.document_file();
        if let Some(tab) = self.tabs.entries().iter().find(|tab| {
            let view = tab.read(cx);
            view.folio_path().as_deref() == Some(root) && view.document_file() == file
        }) {
            return Some(tab.entity_id());
        }
        let staging = self.staging_for(root, cx);
        let id = self.load_document(location, window, cx)?;
        self.tabs.get(id).unwrap().update(cx, |view, cx| {
            view.set_staging(staging, cx);
        });
        Some(id)
    }

    pub(crate) fn staging_for(&self, root: &Path, cx: &App) -> Option<Arc<StagedFolio>> {
        self.stages(cx).find(|stage| stage.path() == root).cloned()
    }

    pub(crate) fn changed_folio(
        &mut self,
        root: &Path,
        folio: &Folio,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.explorer.packages.entry(root.to_owned()).or_default();
        state.task = None;
        state.result = Some(Ok(Contents::from_folio(folio)));
        self.sync_folio(root, window, cx);
        self.refresh_explorer(true, cx);
        cx.notify();
    }

    pub(super) fn reorder_folio_document(
        &mut self,
        drag: &DocumentDrag,
        root: &Path,
        target: &str,
        after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drag.root != root || drag.file == target {
            return;
        }
        for file in [&drag.file, target] {
            if !self.is_in_file(root, file, window, cx) {
                return;
            }
        }
        self.move_part(root, &drag.file, target, after, window, cx);
    }

    /// Change the pages a document prints on.
    pub(crate) fn set_document_pages(
        &mut self,
        root: &Path,
        file: &str,
        change: impl FnOnce(&mut FolioDocument),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result: io::Result<()> = (|| {
            let mut folio = Folio::open(root)?;
            let mut documents = folio.documents().to_vec();
            if let Some(entry) = documents.iter_mut().find(|entry| entry.file() == file) {
                change(entry);
            }
            if documents != folio.documents() {
                folio.write_documents(&documents, &[], None)?;
                self.changed_folio(root, &folio, window, cx);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    pub(crate) fn change_own_pages(
        &mut self,
        change: impl FnOnce(&mut OwnPages),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.tabs.active().map(|tab| tab.read(cx)) else {
            return;
        };
        let Some((root, file)) = view.folio_path().zip(view.document_file()) else {
            return;
        };
        let change = |document: &mut FolioDocument| {
            let mut pages = document.pages();
            change(&mut pages);
            document.set_pages(pages);
        };
        self.set_document_pages(&root, &file, change, window, cx);
    }

    /// Gives a field of the page setup a value: for this document alone if it has its own.
    pub(crate) fn set_page_setup(
        &mut self,
        field: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let own = tab.read(cx).own_pages;
        match field {
            "paper" if own.paper.is_some() => {
                let paper = Paper::read(value, None);
                self.change_own_pages(|own| own.paper = paper, window, cx);
            }
            "margins" if own.margins.is_some() => {
                let margins = Margins::read(value, None);
                self.change_own_pages(|own| own.margins = margins, window, cx);
            }
            _ => {
                tab.update(cx, |tab, cx| tab.commit_field(field, value, cx));
            }
        }
    }

    /// Give the folio a cover, or show the one it has.
    pub(crate) fn insert_cover_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let view = tab.read(cx);
        let Some(root) = view.folio_path() else {
            return;
        };
        let title = match &view.staged_folio {
            Some(_) => tr("cover-title"),
            None => crate::documents::path_stem(&root),
        };
        let mut entries = self.document_entries(&root).into_iter().flatten();
        if let Some(cover) = entries.find(|entry| entry.cover().is_some()) {
            let file = cover.file().to_owned();
            if let Some(id) = self.open_folio_document(&root, &file, window, cx) {
                self.activate(id, window, cx);
            }
            self.status = Some(tr("cover-already-here"));
            cx.notify();
            return;
        }
        let heading = folio_format::commands::literal(&title);
        let text = format!("# {heading} {{align=center size=28}}\n");
        let page = Some(Cover::Middle);
        if self.insert_page(&root, 0, tr("cover-page"), page, &text, window, cx)
            && let Some(tab) = self.tabs.active()
        {
            // Ready for another title to be written over it.
            let title = Selection {
                anchor: 2,
                head: 2 + heading.len(),
            };
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![title], window, cx);
            });
        }
    }

    /// Give the folio a page with its table of contents, after its covers.
    pub(crate) fn insert_contents_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.tabs.active().and_then(|tab| tab.read(cx).folio_path());
        let Some(root) = root else {
            return;
        };
        if self.go_to_contents(&root, window, cx) {
            return;
        }
        let covers = self
            .document_entries(&root)
            .into_iter()
            .flatten()
            .take_while(|entry| entry.cover().is_some())
            .count();
        let name = tr("contents-page");
        let text = format!("# {name}\n\n[contents]\n");
        self.insert_page(&root, covers, name, None, &text, window, cx);
    }

    /// Whether the folio has the new document.
    fn insert_page(
        &mut self,
        root: &Path,
        index: usize,
        name: SharedString,
        cover: Option<Cover>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let result = Folio::open(root).and_then(|mut folio| {
            folio.set_author(&crate::tracking::author_here(cx));
            let file = folio.insert_document(index, &name, cover, text.as_bytes())?;
            self.show_added_document(root, &folio, &file, window, cx);
            Ok(())
        });
        match result {
            Ok(()) => true,
            Err(error) => {
                self.file_error(root, error, cx);
                false
            }
        }
    }

    /// The part that a new one comes after: the selected one, or that in front.
    fn part_before_new(&self, root: &Path, cx: &App) -> Option<String> {
        // Keep the selected document when the folio row's context menu is used.
        if let Some(RowKey::Document(selected, file)) = self.explorer.selection.as_ref()
            && selected == root
        {
            return Some(file.clone());
        }
        if self.active_root(cx).as_deref() != Some(root) {
            return None;
        }
        match self.tabs.active_sheet() {
            Some((id, sheet)) => Some(self.book(id)?.sheet(sheet, cx)?.1),
            None => self.tabs.active()?.read(cx).document_file(),
        }
    }

    pub(super) fn new_explorer_document(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let after = self.part_before_new(root, cx);
        let result: io::Result<()> = (|| {
            let mut folio = Folio::open(root)?;
            let mut documents = folio.documents().to_vec();
            let on_disk = folio.part_files();
            let (number, file) = (documents.len().min(1) + 1..)
                .map(|number| (number, format!("document-{number}.fdoc")))
                .find(|(_, file)| !on_disk.iter().any(|entry| entry.eq_ignore_ascii_case(file)))
                .unwrap();
            let mut entry = FolioDocument::new(file.clone())?;
            entry.rename(&crate::documents::default_document_name(number))?;
            documents.push(entry);
            folio.write_documents(&documents, &[(&file, b"")], None)?;
            if let Some(after) = after {
                place_part(&mut folio, &file, &after, true)?;
            }
            self.show_added_document(root, &folio, &file, window, cx);
            self.rename_explorer_document(root, &file, window, cx);
            Ok(())
        })();
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    pub(crate) fn new_explorer_slides(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let after = self.part_before_new(root, cx);
        let result = Folio::open(root).and_then(|mut folio| {
            let name = next_presentation_name(&folio);
            let file = folio.add_slides(&name, slide_format::NEW.as_bytes())?;
            if let Some(after) = after {
                place_part(&mut folio, &file, &after, true)?;
            }
            self.show_added_document(root, &folio, &file, window, cx);
            self.rename_explorer_document(root, &file, window, cx);
            Ok(())
        });
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    /// A new presentation whose first slide shows a part of a sheet.
    pub(crate) fn new_slides_with(
        &mut self,
        root: &Path,
        part: &folio_format::Window,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = Folio::open(root).and_then(|mut folio| {
            let look = slide_format::NEW.split("::: slide").next();
            let text = look.unwrap_or_default().to_owned() + &crate::slides::slide_with(part);
            let name = next_presentation_name(&folio);
            let file = folio.add_slides(&name, text.as_bytes())?;
            self.show_added_document(root, &folio, &file, window, cx);
            Ok(())
        });
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    pub(crate) fn new_explorer_sheet(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let after = self.part_before_new(root, cx);
        if let Some(file) = self.new_sheet(root, after.as_deref(), window, cx) {
            self.expand_package(root, cx);
            self.rename_explorer_document(root, &file, window, cx);
        }
    }

    /// Whether the file has this part or this file of fields, which is saved for that where it
    /// is new.
    fn is_in_file(
        &mut self,
        root: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if super::is_sheet(file) {
            let saved = self.save_sheet_of(root, file, window, cx);
            return saved
                .map_err(|error| self.file_error(root, error, cx))
                .is_ok();
        }
        let is_known = |workspace: &Self| {
            let contents = workspace.explorer.contents(root);
            contents.is_none_or(|contents| {
                contents.parts.iter().any(|part| part.file() == file)
                    || contents.places.iter().any(|place| place.file == file)
            })
        };
        is_known(self) || self.save_folio(root, window, cx)
    }

    /// Puts something of a folio in Support, or takes it out.
    pub(crate) fn set_support(
        &mut self,
        root: &Path,
        file: &str,
        is_support: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_in_file(root, file, window, cx) {
            return;
        }
        let result = Folio::open(root).and_then(|mut folio| {
            folio.set_support(file, is_support)?;
            self.changed_folio(root, &folio, window, cx);
            Ok(())
        });
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    /// Puts a part of a folio beside another one.
    pub(crate) fn move_part(
        &mut self,
        root: &Path,
        file: &str,
        target: &str,
        after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = Folio::open(root).and_then(|mut folio| {
            if place_part(&mut folio, file, target, after)? {
                self.changed_folio(root, &folio, window, cx);
            }
            Ok(())
        });
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    pub(super) fn choose_explorer_document(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .set_title(tr("explorer-add-document-from-file"))
            .add_filter(
                tr("explorer-document-file-type"),
                &[
                    "fdoc", "fslides", "fsheet", "xlsx", "xlsm", "csv", "tsv", "pptx", "pptm",
                    "potx", "ppsx",
                ],
            )
            .pick_file();
        let root = root.to_owned();
        cx.spawn_in(window, async move |entity, cx| {
            if let Some(file) = picker.await {
                let _ = cx.update(|window, cx| {
                    entity.update(cx, |workspace, cx| {
                        workspace.add_explorer_document(&root, file.path(), window, cx);
                    })
                });
            }
        })
        .detach();
    }

    fn add_explorer_document(
        &mut self,
        root: &Path,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sheet_view::is_sheet_file(path) {
            return self.add_sheet_file(root, path, window, cx);
        }
        if is_powerpoint_path(path) {
            return self.add_powerpoint_file(root, path, window, cx);
        }
        let is_slides = path.to_str().is_some_and(is_slides);
        let extension = if is_slides { "fslides" } else { "fdoc" };
        let bytes = match require_extension(path, extension).and_then(|()| fs::read(path)) {
            Ok(bytes) => bytes,
            Err(error) => return self.file_error(path, error, cx),
        };
        let stem = path_stem(path);
        let name = imported_document_name(&stem, root);
        let result = Folio::open(root).and_then(|mut folio| {
            folio.set_author(&crate::tracking::author_here(cx));
            let file = match is_slides {
                true => folio.add_slides(name, &bytes)?,
                false => folio.add_document(name, &bytes)?,
            };
            self.show_added_document(root, &folio, &file, window, cx);
            Ok(())
        });
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    /// Adds the slides of a PowerPoint file to a folio.
    pub(crate) fn add_powerpoint_file(
        &mut self,
        root: &Path,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = imported_document_name(&path_stem(path), root).to_owned();
        let added = Container::open(root).and_then(|mut folio| {
            let mut entries = folio.entries().clone();
            let is_taken = |path: &str| {
                let mut names = entries.keys();
                names.any(|name| name.eq_ignore_ascii_case(path))
            };
            let import = read_powerpoint(path, &is_taken)?;
            let file = import.put_in(&mut entries, &name)?;
            folio.save(entries, Publisher::default())?;
            Ok((file, powerpoint_notice(&import)))
        });
        let shown = added.and_then(|(file, notice)| {
            let folio = Folio::open(root)?;
            self.show_added_document(root, &folio, &file, window, cx);
            self.show_exchange_notice(notice, cx);
            Ok(())
        });
        if let Err(error) = shown {
            self.file_error(root, error, cx);
        }
    }

    fn show_added_document(
        &mut self,
        root: &Path,
        folio: &Folio,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.changed_folio(root, folio, window, cx);
        self.expand_package(root, cx);
        if let Some(id) = self.open_folio_document(root, file, window, cx) {
            self.activate(id, window, cx);
        }
        self.explorer
            .select(RowKey::Document(root.to_owned(), file.to_owned()));
    }

    /// Opens the assets of a folio in the Explorer.
    pub(crate) fn show_assets(
        &mut self,
        root: &Path,
        folio: &Folio,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.explorer.expanded_assets.insert(root.to_owned());
        self.changed_folio(root, folio, window, cx);
        self.expand_package(root, cx);
        self.explorer.select(RowKey::Assets(root.to_owned()));
    }

    pub(super) fn rename_explorer_document(
        &mut self,
        root: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .part_entries(root)
            .and_then(|entries| entries.into_iter().find(|entry| entry.file() == file))
            .map(|entry| entry.name().to_owned())
        else {
            return;
        };
        // Without the Explorer it is written in its tab.
        let tab = match cx.global::<Settings>().panels.visible(Panel::Explorer) {
            true => None,
            false => self.tabs.active_tab(),
        };
        self.start_rename(root, Some(file), tab, name, window, cx);
    }

    pub(super) fn rename_explorer_folio(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The name of one in a room is that of the room.
        if self.room(root).is_none() {
            let name = self.name_of_folio(root, cx);
            self.start_rename(root, None, None, name, window, cx);
        }
    }

    fn name_of_folio(&self, root: &Path, cx: &App) -> String {
        match self.staging_for(root, cx) {
            Some(stage) => stage.name().to_string(),
            None => path_stem(root).to_string(),
        }
    }

    /// What a tab has the name of, if one can change it: a part of a folio, or a folio with
    /// only one.
    pub(crate) fn named_by_tab(&self, tab: TabId, cx: &App) -> Option<(PathBuf, Option<String>)> {
        let root = self.root_of(tab.part(), cx)?;
        let (file, is_alone) = match tab {
            TabId::Document(id) if !self.tabs.is_unavailable(id) => {
                let document = self.tabs.get(id)?.read(cx);
                let is_alone = self.document_name(document, cx).is_none();
                (document.document_file(), is_alone)
            }
            TabId::Sheet(id, sheet) => {
                let book = self.book(id)?;
                let file = book.sheet(sheet, cx).map(|(_, file)| file);
                (file, self.is_only_sheet(book, cx))
            }
            _ => return None,
        };
        let file = file.filter(|_| !is_alone);
        // The name of a folio in a room is that of the room.
        (file.is_some() || self.room(&root).is_none()).then_some((root, file))
    }

    pub(crate) fn rename_in_tab(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, file)) = self.named_by_tab(tab, cx) else {
            return;
        };
        let name = match file {
            Some(_) => self.view_tab_title(tab, cx).to_string(),
            None => self.name_of_folio(&root, cx),
        };
        self.start_rename(&root, file.as_deref(), Some(tab), name, window, cx);
    }

    pub(crate) fn is_renaming(&self, tab: TabId) -> bool {
        let rename = self.explorer.rename.as_ref();
        rename.is_some_and(|rename| rename.tab == Some(tab))
    }

    fn start_rename(
        &mut self,
        root: &Path,
        file: Option<&str>,
        tab: Option<TabId>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            let all = 0..name.len();
            input.set_value(name, window, cx);
            input.set_selected_range(all, cx);
            input
        });
        let subscription =
            cx.subscribe_in(&input, window, |workspace, input, event, window, cx| {
                if workspace
                    .explorer
                    .rename
                    .as_ref()
                    .is_none_or(|rename| rename.input != *input)
                {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => {
                        workspace.commit_explorer_rename(true, window, cx)
                    }
                    InputEvent::Blur => workspace.commit_explorer_rename(false, window, cx),
                    _ => {}
                }
            });
        if let Some(file) = file {
            self.explorer
                .select(RowKey::Document(root.to_owned(), file.to_owned()));
        }
        let focus = input.focus_handle(cx);
        self.explorer.rename = Some(Rename {
            root: root.to_owned(),
            file: file.map(str::to_owned),
            tab,
            input: input.clone(),
            return_focus: window
                .focused(cx)
                .unwrap_or_else(|| self.explorer.focus.clone()),
            _subscription: subscription,
        });
        focus.focus(window, cx);
        cx.notify();
    }

    fn commit_explorer_rename(
        &mut self,
        keep_invalid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = self.explorer.rename.take() else {
            return;
        };
        let value = rename.input.read(cx).value();
        let name = value.trim();
        if name.is_empty() {
            if keep_invalid {
                self.status = Some(tr("explorer-empty-document-name"));
                self.explorer.rename = Some(rename);
            }
            cx.notify();
            return;
        }
        if keep_invalid {
            rename.return_focus.focus(window, cx);
        }
        self.status = None;
        match &rename.file {
            Some(file) => self.rename_part(&rename.root, file, name, window, cx),
            None => self.rename_folio(&rename.root, name, window, cx),
        }
    }

    /// Gives a folio another name. One that was saved is saved first, so that its file has all
    /// that is in it, and then its file gets the name.
    fn rename_folio(
        &mut self,
        root: &Path,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = name.strip_suffix(".folio").unwrap_or(name).trim();
        if name == self.name_of_folio(root, cx) {
            return cx.notify();
        }
        if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', ':']) {
            self.status = Some(tr("explorer-folio-name-error"));
            return cx.notify();
        }
        if let Some(stage) = self.staging_for(root, cx) {
            if let Err(error) = stage.rename(name) {
                self.file_error(root, error, cx);
            }
            return cx.notify();
        }
        let path = root.with_file_name(format!("{name}.folio"));
        // Only the case of the letters can be another one on the same file.
        let is_other = dunce::canonicalize(&path)
            .is_ok_and(|other| dunce::canonicalize(root).is_ok_and(|root| root != other));
        if is_other {
            let mut args = FluentArgs::new();
            args.set("path", path.to_string_lossy().into_owned());
            self.status = Some(tr_args("package-already-exists", &args));
            return cx.notify();
        }
        if !self.save_folio(root, window, cx) {
            return;
        }
        if let Err(error) = fs::rename(root, &path) {
            return self.file_error(root, error, cx);
        }
        let book = self.book_at(root).map(OpenBook::id);
        let parts = self.open_parts(root, cx);
        let moved = FileStamp::read(&path).and_then(|stamp| {
            let stamp = stamp.ok_or(io::ErrorKind::NotFound)?;
            self.follow_to(root, &path, parts, book, stamp, window, cx)
        });
        if let Err(error) = moved {
            self.file_error(&path, error, cx);
        }
        self.sync_folio(&path, window, cx);
        self.reload_tracking_folio(&path, cx);
        if let Some(tree) = self.tree.as_mut() {
            let _ = tree.reveal(&path);
        }
        self.note_recent(path, false, cx);
        self.refresh_explorer(true, cx);
        cx.notify();
    }

    /// Gives a document, a sheet or a presentation another name.
    pub(crate) fn rename_part(
        &mut self,
        root: &Path,
        file: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if super::is_sheet(file) {
            return self.rename_sheet(root, file, name, window, cx);
        }
        let result: io::Result<()> = (|| {
            let mut folio = Folio::open(root)?;
            let mut parts = folio.parts().to_vec();
            if let Some(entry) = parts.iter_mut().find(|entry| entry.file() == file)
                && entry.name() != name
            {
                entry.rename(name)?;
                folio.write_parts(&parts)?;
                self.changed_folio(root, &folio, window, cx);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    pub(crate) fn commit_document_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_explorer_rename(false, window, cx);
    }

    pub(super) fn confirm_remove_explorer_document(
        &mut self,
        root: &Path,
        file: &str,
        trash: impl FnOnce(&Path) -> io::Result<()> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entries) = self.part_entries(root).filter(|entries| entries.len() > 1) else {
            return;
        };
        let Some(entry) = entries.iter().find(|entry| entry.file() == file) else {
            return;
        };
        let mut args = FluentArgs::new();
        args.set("name", entry.name().to_owned());
        let prompt = window.prompt(
            PromptLevel::Warning,
            &tr_args("explorer-remove-document-prompt", &args),
            Some(&tr("explorer-remove-document-detail")),
            &[
                PromptButton::new(tr("explorer-remove-document")),
                PromptButton::cancel(tr("cancel")),
            ],
            cx,
        );
        let root = root.to_owned();
        let file = file.to_owned();
        cx.spawn_in(window, async move |entity, cx| {
            if prompt.await.ok() == Some(0) {
                let _ = cx.update(|window, cx| {
                    entity.update(cx, |workspace, cx| {
                        workspace.remove_explorer_document(&root, &file, trash, window, cx);
                    })
                });
            }
        })
        .detach();
    }

    pub(crate) fn remove_explorer_document(
        &mut self,
        root: &Path,
        file: &str,
        trash: impl FnOnce(&Path) -> io::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if super::is_sheet(file) {
            let keep = |name: &str, text: &[u8]| trash_copy(root, name, "fsheet", text, trash);
            if self.delete_sheet(root, file, keep, window, cx) {
                self.show_folio(root, window, cx);
            }
            return;
        }
        let result: io::Result<()> = (|| {
            let mut folio = Folio::open(root)?;
            if folio.parts().len() <= 1 {
                return Ok(());
            }
            let Some(entry) = folio.parts().iter().find(|entry| entry.file() == file) else {
                return Ok(());
            };
            let name = entry.name().to_owned();
            let removed = self.tabs.entries().iter().find(|tab| {
                let view = tab.read(cx);
                view.folio_path().as_deref() == Some(root)
                    && view.document_file().as_deref() == Some(file)
            });
            let open_bytes = removed.map(|tab| tab.read(cx).editor.read(cx).bytes());
            let bytes = match &open_bytes {
                Some(bytes) => bytes,
                None => folio.document_bytes(file)?,
            };
            let removed = removed.map(Entity::entity_id);
            if is_slides(file) {
                trash_copy(root, &name, "fslides", bytes, trash)?;
                folio.remove_slides(file)?;
            } else {
                trash_copy(root, &name, "fdoc", bytes, trash)?;
                let mut documents = folio.documents().to_vec();
                documents.retain(|entry| entry.file() != file);
                folio.write_documents(&documents, &[], None)?;
            }
            let parts = Contents::from_folio(&folio).parts;
            if let Some(part) = parts.first() {
                self.show_part(root, part.file(), window, cx);
            }
            if let Some(id) = removed {
                self.forget_tab(id, window, cx);
            }
            self.changed_folio(root, &folio, window, cx);
            Ok(())
        })();
        if let Err(error) = result {
            self.file_error(root, error, cx);
        }
    }

    /// What the open documents of a folio have now.
    pub(crate) fn open_parts(&self, root: &Path, cx: &App) -> Vec<OpenPart> {
        self.tabs
            .entries()
            .iter()
            .filter_map(|tab| {
                let view = tab.read(cx);
                (view.folio_path().as_deref() == Some(root)).then(|| OpenPart {
                    tab: tab.clone(),
                    file: view.document_file(),
                    bytes: view.editor.read(cx).bytes(),
                    comments: view.comments_for_save(cx),
                    fields: view.editor.read(cx).package_fields().cloned(),
                })
            })
            .collect()
    }

    /// Writes a folio to another file, with what its open documents have.
    pub(crate) fn write_with_parts(
        root: &Path,
        path: &Path,
        parts: &[OpenPart],
        publisher: publish::Publisher<'_>,
        cx: &App,
    ) -> io::Result<Publication> {
        let folio = Folio::open(root)?;
        let list = folio.documents().to_vec();
        let writes: Vec<_> = parts
            .iter()
            .filter_map(|part| Some((part.file.as_deref()?, part.bytes.as_slice())))
            .collect();
        let mut comment_writes = Vec::new();
        for part in parts {
            comment_writes.extend(crate::documents::with_id(
                folio.parts(),
                part.file.as_deref(),
                part.comments.as_deref(),
            )?);
        }
        let mut authors = Vec::new();
        for part in parts {
            let of = part.tab.read(cx).change_authors(&part.bytes);
            authors.extend(crate::documents::with_id(
                folio.parts(),
                part.file.as_deref(),
                of,
            )?);
        }
        let fields = parts.first().and_then(|part| part.fields.as_deref());
        folio.publish_copy(
            path,
            &list,
            &writes,
            fields,
            &comment_writes,
            &authors,
            publisher,
        )
    }

    /// Saves a folio to a new file, with what its open parts have now. They are
    /// parts of that one then.
    pub(crate) fn save_folio_as(
        &mut self,
        root: &Path,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        // Keep the staging directory alive while its open parts adopt the saved folio.
        let _staging = self.staging_for(root, cx);
        let book = self.book_at(root).map(OpenBook::id);
        let parts = self.open_parts(root, cx);
        // The destination may fail or the process may die while encoding it.
        // Keep every open member and the staged archive until publication succeeds.
        for part in &parts {
            part.tab
                .update(cx, |view, cx| view.checkpoint_recovery(cx))?;
        }
        #[cfg(test)]
        crate::tests::save_recovery::first_save_checkpoint();
        let journal = crate::recovery::publish_directory(&self.recovery_directory());
        let publisher = publish::Publisher::new(&journal);
        let published = Self::write_with_parts(root, path, &parts, publisher, cx)?;
        if let Some(error) = published.cleanup_error {
            return Err(error);
        }
        self.follow_to(root, path, parts, book, published.stamp, window, cx)
    }

    /// What is open of a folio is of this file now, which has all that is in it.
    #[expect(clippy::too_many_arguments)]
    fn follow_to(
        &mut self,
        root: &Path,
        path: &Path,
        parts: Vec<OpenPart>,
        book: Option<EntityId>,
        stamp: FileStamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        if self.explorer.expanded.remove(root) {
            self.explorer.expanded.insert(path.to_owned());
        }
        if self.explorer.expanded_assets.remove(root) {
            self.explorer.expanded_assets.insert(path.to_owned());
        }
        if self.explorer.expanded_support.remove(root) {
            self.explorer.expanded_support.insert(path.to_owned());
        }
        self.explorer.packages.remove(root);
        for OpenPart { tab, file, .. } in parts {
            let location = match file {
                Some(file) => Location::folio_document(path.to_owned(), &file),
                None => Location::Contents(path.to_owned()),
            };
            tab.update(cx, |view, cx| {
                let result = view.adopt_saved_folio(location, stamp, cx);
                cx.notify();
                result
            })?;
        }
        match book {
            Some(id) => self.adopt_book(id, path, window, cx),
            None => Ok(()),
        }
    }

    pub(super) fn explorer_rename_control(
        &self,
        root: &Path,
        file: Option<&str>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let rename = self.explorer.rename.as_ref().filter(|rename| {
            rename.tab.is_none() && rename.root == root && rename.file.as_deref() == file
        })?;
        Some(Self::rename_control(rename, cx))
    }

    pub(crate) fn tab_rename_control(&self, tab: TabId, cx: &Context<Self>) -> Option<AnyElement> {
        let rename = self.explorer.rename.as_ref();
        let rename = rename.filter(|rename| rename.tab == Some(tab))?;
        Some(Self::rename_control(rename, cx))
    }

    fn rename_control(rename: &Rename, cx: &Context<Self>) -> AnyElement {
        let p = Palette::interface(cx);
        div()
            .id("rename")
            // A click in it is not one on its row or its tab.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .flex_1()
            .min_w(Pixels::ZERO)
            .on_action(cx.listener(
                |workspace, _: &gpui_kit::component::input::Escape, window, cx| {
                    if let Some(rename) = workspace.explorer.rename.take() {
                        rename.return_focus.focus(window, cx);
                        cx.notify();
                    }
                },
            ))
            .h(metrics::control_mini() + metrics::S2)
            .flex()
            .items_center()
            .rounded(metrics::RADIUS)
            .border(metrics::SEPARATOR)
            .border_color(p.accent_ink)
            .child(
                input(&rename.input, cx)
                    .appearance(false)
                    .px(metrics::S4)
                    .h_full()
                    .id("explorer-rename-document-input")
                    .aria_label(tr("explorer-rename-document")),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{DocumentDrag, Folio, FolioDocument, RowKey, Workspace, tr};
    use crate::explorer::RowAction;
    use crate::{
        commands::{Command, Save},
        tabs::TabId,
        tests::{folio_entries, folio_entry, open_workspace, update},
    };
    use gpui_kit::{AppContext, Context, TestAppContext, Window, test::TestWindowExt};
    use std::{fs, io, path::Path};

    fn names(workspace: &Workspace, root: &Path) -> Vec<String> {
        workspace
            .document_entries(root)
            .unwrap()
            .iter()
            .map(|entry| entry.name().to_owned())
            .collect()
    }

    fn assert_info(root: &Path, entries: &[(&str, &str, Option<&str>)]) {
        let bytes = folio_entry(root, "info.json");
        let parts = entries.iter().map(|(id, file, name)| {
            let name = name.map_or(String::new(), |name| format!(",\n        \"name\": {name:?}"));
            format!("      {{\n        \"id\": \"{id}\",\n        \"file\": \"{file}\"{name}\n      }}")
        }).collect::<Vec<_>>().join(",\n");
        let expected = format!(
            "{{\n  \"com.synckhub.folio\": {{\n    \"version\": 1,\n    \"parts\": [\n{parts}\n    ]\n  }}\n}}\n"
        );
        assert_eq!(bytes, expected.as_bytes());
    }

    fn replace_rename(
        workspace: &mut Workspace,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let input = workspace.explorer.rename.as_ref().unwrap().input.clone();
        input.update(cx, |input, cx| {
            input.set_value(value.to_owned(), window, cx)
        });
        workspace.commit_explorer_rename(true, window, cx);
    }

    #[gpui_kit::test]
    fn explorer_saves_rename_reorder_add_and_remove(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap().join("Draft.folio");
        let mut folio = Folio::create(&root, "Agreement\n").unwrap();
        let primary = folio.documents()[0].id().to_owned();
        let mut second = FolioDocument::new("fees.fdoc".into()).unwrap();
        second.rename("Fees").unwrap();
        let secondary = second.id().to_owned();
        let entries = [folio.documents()[0].clone(), second];
        folio
            .write_documents(&entries, &[("fees.fdoc", b"Fees\n")], None)
            .unwrap();

        let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
        let fees_tab = update(cx, window, &workspace, |workspace, window, cx| {
            workspace.open_path(root.clone(), window, cx);
            workspace.show_contents(window, cx);
            let id = workspace
                .open_folio_document(&root, "fees.fdoc", window, cx)
                .unwrap();
            workspace.activate(id, window, cx);
            id
        });
        cx.run_until_parked();
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.rename_explorer_document(&root, "fees.fdoc", window, cx);
            replace_rename(workspace, " ", window, cx);
            assert!(workspace.explorer.rename.is_some());
            replace_rename(workspace, "Schedule of Fees", window, cx);
            let view = workspace.tabs.get(fees_tab).unwrap().read(cx);
            assert_eq!(view.title.as_ref(), "Schedule of Fees");
            assert!(!view.dirty);
            assert_eq!(workspace.tabs.active_tab(), Some(TabId::Document(fees_tab)));
        });
        assert_info(
            &root,
            &[
                (&primary, "text.fdoc", Some("Document 1")),
                (&secondary, "fees.fdoc", Some("Schedule of Fees")),
            ],
        );
        assert_eq!(folio_entry(&root, "fees.fdoc"), b"Fees\n");

        cx.update_window(window, |_, window, cx| {
            window.drag_to(
                RowKey::Document(root.clone(), "fees.fdoc".into()).element_id(),
                (
                    RowKey::Document(root.clone(), "text.fdoc".into()).element_id(),
                    "before",
                ),
                cx,
            );
        })
        .unwrap();
        cx.read(|cx| {
            assert_eq!(
                names(workspace.read(cx), &root),
                ["Schedule of Fees", "Document 1"]
            )
        });
        assert_info(
            &root,
            &[
                (&secondary, "fees.fdoc", Some("Schedule of Fees")),
                (&primary, "text.fdoc", Some("Document 1")),
            ],
        );

        let added = update(cx, window, &workspace, |workspace, window, cx| {
            workspace.new_explorer_document(&root, window, cx);
            assert_eq!(
                names(workspace, &root),
                ["Schedule of Fees", "Document 2", "Document 1"]
            );
            assert_eq!(folio_entry(&root, "document-2.fdoc"), b"");
            replace_rename(workspace, "Exhibit", window, cx);
            workspace.document_entries(&root).unwrap()[1]
                .id()
                .to_owned()
        });
        assert_info(
            &root,
            &[
                (&secondary, "fees.fdoc", Some("Schedule of Fees")),
                (&added, "document-2.fdoc", Some("Exhibit")),
                (&primary, "text.fdoc", Some("Document 1")),
            ],
        );
        assert_eq!(folio_entry(&root, "document-2.fdoc"), b"");
        assert_eq!(folio_entry(&root, "text.fdoc"), b"Agreement\n");

        let before = folio_entries(&root);
        let archive = fs::read(&root).unwrap();
        let trash = dir.path().join("fake-trash");
        fs::create_dir(&trash).unwrap();
        update(cx, window, &workspace, |workspace, window, cx| {
            let editor = workspace
                .tabs
                .get(fees_tab)
                .unwrap()
                .read(cx)
                .editor
                .clone();
            editor.update(cx, |editor, cx| {
                editor.replace_source_range(0..0, "Unsaved ", window, cx)
            });
            let trash = trash.clone();
            let checked_root = root.clone();
            workspace.confirm_remove_explorer_document(
                &root,
                "fees.fdoc",
                move |copy| {
                    assert_eq!(fs::read(&checked_root).unwrap(), archive);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let mode = copy.parent().unwrap().metadata()?.permissions().mode();
                        assert_eq!(mode & 0o777, 0o700);
                    }
                    fs::rename(copy, trash.join(copy.file_name().unwrap()))
                },
                window,
                cx,
            );
        });
        assert_eq!(
            cx.pending_prompt().unwrap().1,
            tr("explorer-remove-document-detail").as_ref(),
        );
        cx.simulate_prompt_answer(&tr("explorer-remove-document"));
        cx.run_until_parked();
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 1);
        assert_eq!(
            fs::read(trash.join("Schedule of Fees (from Draft).fdoc")).unwrap(),
            b"Unsaved Fees\n"
        );
        cx.read(|cx| assert!(workspace.read(cx).tabs.get(fees_tab).is_none()));
        let unchanged = before
            .into_iter()
            .filter(|(name, _)| name != "info.json" && name != "fees.fdoc")
            .collect::<Vec<_>>();
        let after = folio_entries(&root);
        assert!(after.iter().all(|(name, _)| name != "fees.fdoc"));
        assert_eq!(&after[1..], unchanged.as_slice());
        assert_info(
            &root,
            &[
                (&added, "document-2.fdoc", Some("Exhibit")),
                (&primary, "text.fdoc", Some("Document 1")),
            ],
        );
    }

    #[gpui_kit::test]
    fn failed_trash_leaves_folio_and_tab_intact(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap().join("Draft.folio");
        let mut folio = Folio::create(&root, "Main").unwrap();
        let file = folio.add_document("Fees", b"Fees\n").unwrap();
        let before = fs::read(&root).unwrap();
        let mut staging = None;
        let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
        let id = update(cx, window, &workspace, |workspace, window, cx| {
            let id = workspace
                .open_folio_document(&root, &file, window, cx)
                .unwrap();
            workspace.remove_explorer_document(
                &root,
                &file,
                |copy| {
                    assert_eq!(fs::read(copy)?, b"Fees\n");
                    staging = Some(copy.parent().unwrap().to_owned());
                    Err(io::Error::other("injected Trash failure"))
                },
                window,
                cx,
            );
            id
        });
        assert_eq!(fs::read(&root).unwrap(), before);
        assert!(!staging.unwrap().exists());
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert!(workspace.tabs.get(id).is_some());
            assert!(
                workspace
                    .status
                    .as_ref()
                    .unwrap()
                    .contains("injected Trash failure")
            );
        });
    }

    #[gpui_kit::test]
    fn failed_trash_copy_write_leaves_folio_intact(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap().join("Draft.folio");
        let mut folio = Folio::create(&root, "Main").unwrap();
        let file = folio.add_document(&"a".repeat(300), b"Fees\n").unwrap();
        let before = fs::read(&root).unwrap();
        let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.remove_explorer_document(
                &root,
                &file,
                |_| panic!("a failed write must never reach the Trash"),
                window,
                cx,
            );
            assert!(workspace.status.is_some());
        });
        assert_eq!(fs::read(&root).unwrap(), before);
    }

    #[gpui_kit::test]
    fn adding_a_trashed_document_preserves_bytes_and_uses_the_next_free_filename(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dunce::canonicalize(dir.path()).unwrap();
        let root = folder.join("Draft (from Client).folio");
        let mut folio = Folio::create(&root, "Main").unwrap();
        let bytes = b"Terms\nMixed\nNo trailing newline";
        let file = folio.add_document("Fees", bytes).unwrap();
        let destination = folder.join("Destination.folio");
        let mut target = Folio::create(&destination, "Main").unwrap();
        target.add_document("FEES-2", b"Existing second").unwrap();
        target.add_document("FEES-3", b"Existing third").unwrap();
        let restored = folder.join("Fees (from Draft (from Client)).fdoc");
        let revised = folder.join("Fees (from Draft) (Revised).fdoc");
        fs::write(&revised, b"Revised").unwrap();
        let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.remove_explorer_document(
                &root,
                &file,
                |copy| {
                    assert_eq!(copy.file_name(), restored.file_name());
                    fs::rename(copy, &restored)
                },
                window,
                cx,
            );
            workspace.add_explorer_document(&destination, &revised, window, cx);
            workspace.add_explorer_document(&destination, &restored, window, cx);
            workspace.add_explorer_document(&destination, &restored, window, cx);
        });
        assert_eq!(fs::read(&restored).unwrap(), bytes);
        let folio = Folio::open(&destination).unwrap();
        let mut documents = folio.documents().iter().rev();
        for expected in ["Fees-4.fdoc", "Fees.fdoc"] {
            let document = documents.next().unwrap();
            assert_eq!(document.file(), expected);
            assert_eq!(document.name(), "Fees");
            assert_eq!(folio.document_bytes(expected).unwrap(), bytes);
        }
        assert_eq!(
            folio.document_bytes("FEES-2.fdoc").unwrap(),
            b"Existing second"
        );
        assert_eq!(
            documents.next().unwrap().name(),
            "Fees (from Draft) (Revised)"
        );
    }

    #[gpui_kit::test]
    fn untitled_folio_keeps_its_tree_and_document_list_on_first_save(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
        let (root, primary) = update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(Command::NewDocument, window, cx);
            let tab = workspace.tabs.active().unwrap();
            assert_eq!(tab.read(cx).title.as_ref(), "Document 1");
            (tab.read(cx).folio_path().unwrap(), tab.entity_id())
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(("tab", primary)).label(), Some("Untitled"));
        })
        .unwrap();
        cx.read(|cx| {
            let rows = workspace.read(cx).explorer_rows(cx);
            assert!(matches!(rows[0].key, RowKey::Untitled(_)));
            assert_eq!(rows[0].label.as_ref(), "Untitled");
            assert_eq!(rows[0].expanded, Some(true));
            assert!(!rows[0].active);
            assert_eq!(rows[1].label.as_ref(), "Document 1");
            assert!(matches!(rows[1].key, RowKey::Document(..)));
            assert!(rows[1].active);
            assert!(matches!(rows[2].key, RowKey::Support(_)));
            assert_eq!(rows[2].expanded, Some(false));
            assert_eq!(rows.len(), 3);
        });

        let assets = RowKey::Assets(root.clone()).element_id();
        cx.update_window(window, |_, window, cx| {
            window.click(RowKey::Support(root.clone()).element_id(), cx);
            window.render_frame(cx);
            window.click(assets.clone(), cx);
            window.render_frame(cx);
            assert_eq!(
                window.find((assets.clone(), "empty")).label(),
                Some("No assets")
            );
        })
        .unwrap();
        let (text, added) = update(cx, window, &workspace, |workspace, window, cx| {
            workspace.explorer_action(
                &RowKey::Document(root.clone(), "text.fdoc".into()),
                RowAction::NewDocument,
                window,
                cx,
            );
            replace_rename(workspace, "Appendix", window, cx);
            let drag = DocumentDrag {
                root: root.clone(),
                file: "document-2.fdoc".into(),
                name: "Appendix".into(),
            };
            workspace.reorder_folio_document(&drag, &root, "text.fdoc", false, window, cx);
            assert_eq!(names(workspace, &root), ["Appendix", "Document 1"]);
            let entries = workspace.document_entries(&root).unwrap();
            (entries[1].id().to_owned(), entries[0].id().to_owned())
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(("tab", primary)).label(), Some("Document 1"));
            assert_eq!(
                window
                    .find(RowKey::Document(root.clone(), "text.fdoc".into()).element_id())
                    .label(),
                Some("Document 1")
            );
            assert_eq!(
                window.find((assets.clone(), "empty")).label(),
                Some("No assets")
            );
        })
        .unwrap();
        Folio::open(&root)
            .unwrap()
            .add_asset("assets/test.csv", b"A,B")
            .unwrap();
        update(cx, window, &workspace, |workspace, _, cx| {
            workspace.refresh_explorer(true, cx)
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window
                    .find(RowKey::Asset(root.clone(), "assets/test.csv".into()).element_id())
                    .label(),
                Some("test.csv")
            );
            assert!(window.try_find((assets.clone(), "empty")).is_none());
        })
        .unwrap();
        cx.simulate_input(window, "Appendix text");
        let destination = dir.path().join("Saved.folio");
        cx.dispatch_action(window, Save);
        cx.simulate_new_path_selection(|_| Some(destination.clone()));
        cx.run_until_parked();
        assert_info(
            &destination,
            &[
                (&added, "document-2.fdoc", Some("Appendix")),
                (&text, "text.fdoc", Some("Document 1")),
            ],
        );
        assert_eq!(
            folio_entry(&destination, "document-2.fdoc"),
            b"Appendix text"
        );
        assert_eq!(folio_entry(&destination, "assets/test.csv"), b"A,B");
        let destination = dunce::canonicalize(destination).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window
                    .find(RowKey::Asset(destination, "assets/test.csv".into()).element_id())
                    .label(),
                Some("test.csv")
            );
        })
        .unwrap();
        cx.read(|cx| {
            let tabs = workspace.read(cx).tabs.entries();
            assert_eq!(tabs.len(), 2);
            assert!(tabs.iter().all(|tab| tab.read(cx).staged_folio.is_none()));
        });
    }
}
