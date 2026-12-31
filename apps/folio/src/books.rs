//! The sheets of the open folios. Those of one folio are one view with one
//! calculation and one undo, and each has a tab of its own.

use std::{
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use folio_format::Fields;
use folio_package::Folio;
use gpui_kit::{prelude::*, *};
use serde::{Deserialize, Serialize};
use sheet_core::Book;
use sheet_format::{Answers, Package, TabFile, Thread};
use sheet_view::{BookEvent, BookView, Look};
use shell::{agent::ChatWorkspace as _, settings_view::ASSISTANTS, statistics};

use crate::{
    chrome::{ButtonLabel as _, banner, button, icon},
    documents::{DocumentResources, Location, StagedFolio, path_name, path_stem},
    file_commands::{choose_destination, count_file, kind_of, may_replace},
    images::Picture,
    l10n::tr,
    links::Links,
    metrics,
    navigation::Visit,
    palette::Palette,
    preferences::{ReadingWidth, Settings, document_dialog_directory},
    recovery::{self, Draft},
    sheet_output::SheetOutput,
    tabs::TabId,
    ui_assets::regular,
    workspace::{Panel, PickerKind, Workspace},
    workspace_search::Scope,
};

fn notice_row(id: &'static str, text: SharedString, p: Palette) -> Stateful<Div> {
    banner(p)
        .id(id)
        .bg(p.selection)
        .child(div().flex_1().min_w(Pixels::ZERO).child(text))
}

/// How the sheets are seen, as the settings say.
pub(crate) fn follow_settings(cx: &mut App) {
    let settings = cx.global::<Settings>();
    let look = Look {
        zoom: settings.text_zoom,
        text_width: settings.reading_width.pixels(|name| match name {
            // The lines of a sheet are on no page of their own.
            ReadingWidth::Page => ReadingWidth::Standard.width(),
            name => name.width(),
        }),
        bar_lines: settings.formula_bar_lines,
        spelling: Some(crate::document_view::spelling_options(cx)),
        assistants: settings.assistants.clone(),
        numbers: settings.numbers.format(),
        enter_moves: settings.enter_moves,
        formula_jumps: settings.formula_jumps,
        print_lines: settings.print_lines,
    };
    if !cx.has_global::<Look>() || *cx.global::<Look>() != look {
        cx.set_global(look);
    }
}

const DRAFT_INTERVAL: Duration = Duration::from_secs(1);

pub(crate) struct OpenBook {
    pub view: Entity<BookView>,
    pub output: Entity<SheetOutput>,
    package: Package,
    /// The folio, as the rest of the window names it.
    root: PathBuf,
    /// What the documents of the folio have from the sheets.
    pub links: Links,
    /// How many documents were beside the sheets when they were opened.
    documents: usize,
    /// The folio was never saved.
    pub staged: Option<Arc<StagedFolio>>,
    /// The state of the book that the folio has.
    saved: Option<u64>,
    /// The folio has other sheets now, and there are changes here too.
    pub conflict: Option<Package>,
    /// It opened with other results than it was saved with, and nobody has
    /// looked at them yet.
    pub unlike_saved: bool,
    record: PathBuf,
    draft: Option<Task<()>>,
    pub notice: Option<SharedString>,
    _events: Subscription,
}

/// A sheet as it goes on paper, with the folio whose paper and pictures it has.
pub(crate) struct SheetPages {
    pub folio: PathBuf,
    pub parts: Vec<folio_print::SheetPart>,
}

impl SheetPages {
    pub fn layout(&self) -> io::Result<folio_print::PrintLayout> {
        let resources = Folio::open(&self.folio)?;
        let resources = DocumentResources::of(resources);
        folio_print::layout_sheet(&self.parts, &resources).map_err(io::Error::other)
    }
}

/// A sheet in a draft.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SheetDraft {
    id: String,
    file: String,
    name: String,
    text: String,
    comments: Vec<Thread>,
    answers: Option<serde_json::Value>,
}

impl SheetDraft {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    fn of(tab: &TabFile) -> Self {
        Self {
            id: tab.id.clone(),
            file: tab.file.clone(),
            name: tab.name.clone(),
            text: tab.text.clone(),
            comments: tab.comments.clone(),
            answers: (!tab.answers.is_empty()).then(|| tab.answers.write()),
        }
    }

    fn tab(&self) -> TabFile {
        let answers = self.answers.as_ref().map(|value| value.to_string());
        TabFile {
            id: self.id.clone(),
            file: self.file.clone(),
            name: self.name.clone(),
            text: self.text.clone(),
            comments: self.comments.clone(),
            answers: answers
                .and_then(|answers| Answers::read(answers.as_bytes()))
                .unwrap_or_default(),
        }
    }
}

fn hash_of(tabs: &[TabFile]) -> String {
    let sheets: Vec<_> = tabs.iter().map(SheetDraft::of).collect();
    recovery::hash(&serde_json::to_vec(&sheets).expect("plain values"))
}

impl OpenBook {
    pub fn id(&self) -> EntityId {
        self.view.entity_id()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folio whose paper and pictures the sheets have.
    pub fn folio(&self) -> PathBuf {
        match &self.staged {
            Some(staged) => staged.path(),
            None => self.root.clone(),
        }
    }

    pub fn name(&self) -> SharedString {
        match &self.staged {
            Some(stage) => stage.name(),
            None => path_stem(self.root()),
        }
    }

    /// The state of the sheets, for the row under the page.
    pub fn state(&self, cx: &App) -> SharedString {
        match &self.notice {
            Some(notice) => notice.clone(),
            None if self.is_dirty(cx) => tr("unsaved"),
            None if self.staged.is_some() => tr("draft"),
            None => tr("saved"),
        }
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        let view = self.view.read(cx);
        view.has_plain_waiting() || self.saved != Some(view.book.state())
    }

    /// Also a folio made from a template or another file, which is nowhere yet.
    pub fn is_unsaved(&self, cx: &App) -> bool {
        let staged = self.staged.as_deref();
        self.is_dirty(cx) || staged.is_some_and(|stage| stage.template_directory().is_some())
    }

    /// The name and the file of a sheet.
    pub fn sheet(&self, sheet: u32, cx: &App) -> Option<(SharedString, String)> {
        let tabs = &self.view.read(cx).book.doc().tabs;
        let tab = tabs.iter().find(|tab| tab.key == sheet)?;
        Some((tab.name.clone().into(), tab.file.clone()))
    }

    /// How many documents and sheets the folio has, as far as is known here.
    pub fn part_count(&self, cx: &App) -> usize {
        self.documents + self.view.read(cx).sheets().len()
    }

    pub fn sheet_in(&self, file: &str, cx: &App) -> Option<u32> {
        sheet_of(self.view.read(cx), file)
    }

    fn record(&self) -> PathBuf {
        match &self.staged {
            Some(stage) => stage
                .recovery_directory()
                .join(self.record.file_name().unwrap()),
            None => self.record.clone(),
        }
    }

    pub fn clear_draft(&mut self) -> io::Result<()> {
        self.draft = None;
        recovery::remove(&self.record())
    }

    pub fn note_saved(&mut self, cx: &App) {
        self.saved = Some(self.view.read(cx).book.state());
    }

    /// The folio has these sheets now.
    fn take(&mut self, package: Package, window: &mut Window, cx: &mut App) {
        let files = package.tabs.clone();
        self.package = package;
        self.conflict = None;
        self.saved = Some(self.view.update(cx, |view, cx| {
            view.take_files(files, window, cx);
            view.book.state()
        }));
    }
}

impl Workspace {
    pub(crate) fn book(&self, id: EntityId) -> Option<&OpenBook> {
        self.books.iter().find(|book| book.id() == id)
    }

    pub(crate) fn book_mut(&mut self, id: EntityId) -> Option<&mut OpenBook> {
        self.books.iter_mut().find(|book| book.id() == id)
    }

    pub(crate) fn book_at(&self, root: &Path) -> Option<&OpenBook> {
        let is = |book: &&OpenBook| book.root() == root || book.package.path() == Some(root);
        self.books.iter().find(is)
    }

    /// The sheets in front, if one of them is.
    pub(crate) fn active_book(&self) -> Option<&OpenBook> {
        self.book(self.tabs.active_sheet()?.0)
    }

    pub(crate) fn active_view(&self) -> Option<&Entity<BookView>> {
        self.active_book().map(|book| &book.view)
    }

    /// The sheets of a folio, opened if they are not. A folio without any gets
    /// none here.
    pub(crate) fn open_book(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<EntityId> {
        let staged = self.staging_for(root, cx);
        self.open_book_of(root, staged, window, cx)
    }

    /// The same where it is known whether the folio was ever saved.
    pub(crate) fn open_book_of(
        &mut self,
        root: &Path,
        staged: Option<Arc<StagedFolio>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<EntityId> {
        if let Some(book) = self.book_at(root) {
            return Ok(book.id());
        }
        let package = Package::open(root)?;
        Ok(self.add_book(package, staged, window, cx))
    }

    fn add_book(
        &mut self,
        package: Package,
        staged: Option<Arc<StagedFolio>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let book = Book::open_package(&package);
        let (saved, unlike_saved) = (book.state(), !book.differences().is_empty());
        let view = cx.new(|cx| BookView::new(book, window, cx));
        Self::show_pictures_of_sheets(&view, package.path(), cx);
        view.update(cx, |view, cx| view.read_documents(false, cx));
        let id = view.entity_id();
        let events = cx.subscribe_in(&view, window, move |workspace, _, event, window, cx| {
            workspace.on_book_event(id, event, window, cx);
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        let name = folio_package::comment_id().expect("the system has random numbers");
        let folio = package.path().map(folio_package::Folio::open);
        let documents = folio.and_then(Result::ok);
        let root = match &staged {
            Some(stage) => stage.path(),
            None => package.path().expect("sheets of a folio").to_owned(),
        };
        let output = cx.new(|cx| SheetOutput::new(view.clone(), root.clone(), cx));
        cx.observe(&output, |_, _, cx| cx.notify()).detach();
        self.books.push(OpenBook {
            view,
            output,
            root,
            links: Links::default(),
            documents: documents.map_or(0, |folio| folio.documents().len()),
            package,
            staged,
            saved: Some(saved),
            conflict: None,
            unlike_saved,
            record: self.recovery_directory().join(format!("{name}.json")),
            draft: None,
            notice: None,
            _events: events,
        });
        self.follow_links(id, window, cx);
        let root = self.books.last().expect("it was just added").root.clone();
        self.share_sheets(&root, window, cx);
        id
    }

    /// The rest of the folio is another one now.
    pub(crate) fn follow_package(
        &mut self,
        id: EntityId,
        package: Package,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book_mut(id) else {
            return;
        };
        let view = book.view.clone();
        view.update(cx, |view, _| view.book.set_home(&package));
        Self::show_pictures_of_sheets(&view, package.path(), cx);
        let book = self.book_mut(id).expect("an open book");
        book.package = package;
    }

    /// The pictures on the cells are in the folio.
    fn show_pictures_of_sheets(view: &Entity<BookView>, root: Option<&Path>, cx: &mut App) {
        if let Some(folio) = root.and_then(|root| Folio::open(root).ok()) {
            let resources = Rc::new(DocumentResources::of(folio));
            view.update(cx, |view, cx| view.set_resources(resources, cx));
        }
    }

    /// Shows the sheet that is in this file of a folio.
    pub(crate) fn open_sheet(
        &mut self,
        root: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<TabId> {
        let id = match self.open_book(root, window, cx) {
            Ok(id) => id,
            Err(error) => {
                self.open_failed(root, error, window, cx);
                return None;
            }
        };
        let sheet = self.book(id)?.sheet_in(file, cx)?;
        self.show_sheet(id, sheet, window, cx);
        Some(TabId::Sheet(id, sheet))
    }

    /// Goes to a sheet, which gets a tab if it has none.
    pub(crate) fn show_sheet(
        &mut self,
        id: EntityId,
        sheet: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.book(id).map(|book| book.view.clone()) else {
            return;
        };
        self.note_visit(cx);
        view.update(cx, |view, cx| view.show_sheet(sheet, window, cx));
        let tab = self.tabs.open_sheet(id, sheet);
        self.bring_to_front(tab, window, cx);
        self.note_visit(cx);
    }

    /// The tabs of the window have the sheet that a book shows, and none that is
    /// gone.
    fn follow_sheets(&mut self, id: EntityId, cx: &App) {
        let Some(book) = self.book(id) else {
            return;
        };
        let view = book.view.read(cx);
        let (shown, sheets) = (view.sheet(), view.sheets().to_vec());
        let open: Vec<_> = self.tabs.sheets_of(id).collect();
        let was = self.tabs.active_sheet();
        for gone in open.iter().filter(|sheet| !sheets.contains(sheet)) {
            self.tabs.replace_sheet(id, *gone, shown);
        }
        // The page went to another sheet by itself, as an undo or a link does.
        if let Some((active, sheet)) = was
            && active == id
            && sheet != shown
        {
            let tab = self.tabs.open_sheet(id, shown);
            self.tabs.activate(tab);
        }
    }

    fn on_book_event(
        &mut self,
        id: EntityId,
        event: &BookEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_sheets(id, cx);
        if let Some(peek @ TabId::Sheet(of, _)) = self.tabs.peek()
            && of == id
            && self.tabs.active_tab() == Some(peek)
            && self.book(id).is_some_and(|book| book.is_dirty(cx))
        {
            self.tabs.keep();
        }
        let is_active = self.tabs.active_sheet().is_some_and(|(book, _)| book == id);
        match event {
            BookEvent::Changed => {
                self.status = None;
                self.follow_links(id, window, cx);
                self.schedule_draft(id, cx);
                let root = self.book(id).map(|book| book.root().to_owned());
                if let Some(root) = root {
                    self.tell_sheets(&root, window, cx);
                }
            }
            BookEvent::Selected if is_active => {
                self.status = None;
                self.note_visit(cx);
                let root = self.book(id).map(|book| book.root().to_owned());
                if let Some(root) = root {
                    self.wake_room(&root);
                }
            }
            BookEvent::Selected => {}
            BookEvent::BarLines(lines) => {
                let lines = *lines;
                let set = |settings: &mut Settings| settings.formula_bar_lines = lines;
                self.change_settings(set, window, cx);
            }
            BookEvent::PrintLines => {
                let set = |settings: &mut Settings| settings.print_lines = !settings.print_lines;
                self.change_settings(set, window, cx);
            }
            BookEvent::LocalAi(action) => self.start_local_ai(*action, window, cx),
            BookEvent::GoTo => self.open_picker(PickerKind::Places, window, cx),
            BookEvent::Find(replaces) => {
                self.open_search(Some(Scope::Here), *replaces, window, cx);
            }
            BookEvent::ShowComments => self.show_panel(Panel::Comments, window, cx),
            BookEvent::ShowAnswers => self.show_panel(Panel::Answers, window, cx),
            BookEvent::ShowChecks => self.show_panel(Panel::Checks, window, cx),
            BookEvent::ShowFormat => self.show_panel(Panel::Format, window, cx),
            BookEvent::ShowReport => self.show_panel(Panel::Report, window, cx),
            BookEvent::ShowNames => self.show_panel(Panel::Names, window, cx),
            BookEvent::SetUpAssistant => self.show_settings(ASSISTANTS, window, cx),
            BookEvent::OpenDocument(file) => {
                let root = self.book(id).map(|book| book.root().to_owned());
                let opened =
                    root.and_then(|root| self.open_folio_document(&root, file, window, cx));
                if let Some(document) = opened {
                    self.activate(document, window, cx);
                }
            }
            BookEvent::ShowOnSlide(part) => self.show_on_slide(id, part, window, cx),
            BookEvent::ChoosePictures => self.choose_pictures_for_cells(id, window, cx),
            BookEvent::PastePicture => self.paste_picture_on_cells(id, window, cx),
            BookEvent::KeepPictures(pictures) => self.keep_pictures(id, pictures, cx),
            BookEvent::DropPictures(paths, at) => {
                let pictures: Vec<_> = paths.iter().map(|path| Picture::File(path)).collect();
                self.pictures_on_cells(id, &pictures, Some(*at), window, cx);
            }
            BookEvent::SaveFirst => {
                self.save(id, false, None, window, cx);
            }
        }
        cx.notify();
    }

    /// Changes the sheets of a folio, and saves it, as every change in the
    /// Explorer does. It can be undone in the sheets.
    fn change_sheets<T>(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut BookView, &mut Window, &mut Context<BookView>) -> Option<T>,
    ) -> Option<(EntityId, T)> {
        let id = match self.open_book(root, window, cx) {
            Ok(id) => id,
            Err(error) => {
                self.file_error(root, error, cx);
                return None;
            }
        };
        let view = self.book(id)?.view.clone();
        let (done, notice) = view.update(cx, |view, cx| {
            let done = change(view, window, cx);
            (done, view.notice.clone())
        });
        let Some(made) = done else {
            self.status = notice;
            self.forget_unshown_book(id, window, cx);
            cx.notify();
            return None;
        };
        self.follow_sheets(id, cx);
        let saved = self.save_book(id, window, cx);
        self.forget_unshown_book(id, window, cx);
        saved.then_some((id, made))
    }

    /// Slides that are open show parts of these sheets, documents repeat text for their rows, or they are printed with an open document.
    pub(crate) fn is_on_slides(&self, id: EntityId, cx: &App) -> bool {
        let Some(book) = self.book(id) else {
            return false;
        };
        let open = self.documents_of(book.root(), cx);
        open.iter().any(|tab| tab.read(cx).has_windows())
            || self.has_repeats(book.root(), cx)
            || self.prints_sheets(book.root(), cx)
    }

    /// Closes the tabs of the sheets of a folio, whose slides go on showing them.
    pub(crate) fn close_sheets(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.tabs.active_tab();
        for sheet in self.tabs.sheets_of(id).collect::<Vec<_>>() {
            self.tabs.close_sheet(id, sheet);
            self.history.remove(Some(TabId::Sheet(id, sheet)));
        }
        self.after_tab_closed(active, window, cx);
    }

    /// Sheets that were opened only to change them have no tab.
    pub(crate) fn forget_unshown_book(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_shown = self.tabs.sheets_of(id).next().is_some() || self.is_on_slides(id, cx);
        if !is_shown && self.book(id).is_some_and(|book| !book.is_dirty(cx)) {
            self.forget_book(id, window, cx);
        }
    }

    /// An empty sheet, after another part of the folio or at the end.
    pub(crate) fn new_sheet(
        &mut self,
        root: &Path,
        after: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let made = self.change_sheets(root, window, cx, |view, window, cx| {
            view.new_sheet(None, window, cx)?;
            file_in_front(view)
        });
        self.show_new_sheet(root, made?.1, after, window, cx)
    }

    pub(crate) fn duplicate_sheet(
        &mut self,
        root: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let made = self.change_sheets(root, window, cx, |view, window, cx| {
            view.duplicate_sheet(sheet_of(view, file)?, window, cx)?;
            file_in_front(view)
        });
        self.show_new_sheet(root, made?.1, Some(file), window, cx)
    }

    fn show_new_sheet(
        &mut self,
        root: &Path,
        file: String,
        after: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(after) = after {
            self.move_part(root, &file, after, true, window, cx);
        }
        self.open_sheet(root, &file, window, cx)?;
        Some(file)
    }

    pub(crate) fn rename_sheet(
        &mut self,
        root: &Path,
        file: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_sheets(root, window, cx, |view, _, cx| {
            let sheet = sheet_of(view, file)?;
            view.rename_sheet(sheet, name, cx).then_some(())
        });
    }

    /// A sheet that is removed is an error where another one reads it. Its text
    /// as it is goes to `keep` first.
    pub(crate) fn delete_sheet(
        &mut self,
        root: &Path,
        file: &str,
        keep: impl FnOnce(&str, &[u8]) -> io::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let kept = self.open_book(root, window, cx).and_then(|id| {
            let view = self.book(id).expect("an open book").view.clone();
            let files = view.update(cx, |view, _| view.book.files());
            let files = files.map_err(io::Error::other)?;
            let tab = files.iter().find(|tab| tab.file == file);
            let tab = tab.ok_or(io::ErrorKind::NotFound)?;
            keep(&tab.name, tab.text.as_bytes())?;
            Ok((id, files.len()))
        });
        let (id, count) = match kept {
            Ok(kept) => kept,
            Err(error) => {
                self.file_error(root, error, cx);
                return false;
            }
        };
        if count > 1 {
            let deleted = self.change_sheets(root, window, cx, |view, _, cx| {
                view.delete_sheet(sheet_of(view, file)?, cx);
                view.notice.is_none().then_some(())
            });
            return deleted.is_some();
        }
        // Without sheets there is nothing left to show.
        if self.room(root).is_some() {
            if !self.flush_room(root, window, cx) {
                return false;
            }
            self.follow_package_in_sheets(root, cx);
        }
        let journal = recovery::publish_directory(&self.recovery_directory());
        let book = self.book_mut(id).expect("an open book");
        book.package.tabs.clear();
        book.package.results.clear();
        let saved = book.package.save(publish::Publisher::new(&journal));
        match saved {
            Ok(_) => {
                self.forget_book(id, window, cx);
                self.after_save(root, window, cx);
                true
            }
            Err(error) => {
                self.file_error(root, error, cx);
                false
            }
        }
    }

    /// What is in the page goes to the package, also what is being typed.
    fn gather(&mut self, id: EntityId, window: &mut Window, cx: &mut App) -> Result<u64, String> {
        let book = self.book_mut(id).ok_or("no such book")?;
        let package = &mut book.package;
        book.view.update(cx, |view, cx| {
            view.commit(window, cx);
            view.leave_texts(window, cx);
            view.book.put_in(package)?;
            Ok(view.book.state())
        })
    }

    /// Whether the sheets are safe in their folio now.
    pub(crate) fn save_book(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let root = self.book(id).map(|book| book.root().to_owned());
        if let Some(root) = root.filter(|root| self.room(root).is_some()) {
            // What is being typed belongs to it too.
            let view = self.book(id).expect("an open book").view.clone();
            view.update(cx, |view, cx| {
                view.commit(window, cx);
                view.leave_texts(window, cx);
            });
            let is_saved = self.flush_room(&root, window, cx);
            self.after_save(&root, window, cx);
            return is_saved;
        }
        self.read_book(id, true, window, cx);
        let journal = recovery::publish_directory(&self.recovery_directory());
        let Some(book) = self.book(id) else {
            return false;
        };
        let root = book.root().to_owned();
        if book.conflict.is_some() {
            return false;
        }
        let state = match self.gather(id, window, cx) {
            Ok(state) => state,
            Err(error) => {
                self.file_error_detail(&root, error, cx);
                return false;
            }
        };
        // What was being typed is in the sheets only now.
        self.follow_links(id, window, cx);
        let book = self.book_mut(id).expect("an open book");
        let publisher = publish::Publisher::new(&journal);
        let saved = match root.exists() {
            true => book.package.save(publisher),
            false => book.package.save_as(&root, false, publisher).map(Some),
        };
        match saved {
            Ok(publication) => {
                book.saved = Some(state);
                book.notice = publication.and_then(|saved| {
                    recovery::publish_notice(&root, saved.conflict.as_deref(), saved.cleanup_error)
                });
                self.status = None;
                let cleared = match self.book_mut(id) {
                    Some(book) => book.clear_draft(),
                    None => Ok(()),
                };
                if let Err(error) = cleared.and_then(|()| self.save_links(id, cx)) {
                    self.file_error(&root, error, cx);
                }
                self.after_save(&root, window, cx);
                true
            }
            Err(error) => {
                self.file_error(&root, error, cx);
                false
            }
        }
    }

    fn after_save(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_folio(root, window, cx);
        self.refresh_explorer(true, cx);
        cx.notify();
    }

    /// Takes what is in the folio now. If the sheets are other ones and there are
    /// changes here too, a person says which ones stay.
    pub(crate) fn read_book(
        &mut self,
        id: EntityId,
        saving: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.books.iter().position(|book| book.id() == id) else {
            return;
        };
        // In a room the file follows the sheets, and not they the file.
        if self.room(self.books[place].root()).is_some() {
            return;
        }
        let is_busy = {
            let book = &self.books[place];
            book.is_dirty(cx) || book.view.read(cx).is_typing()
        };
        let book = &mut self.books[place];
        match book.package.refresh() {
            Ok(Some(package)) if is_busy => book.conflict = Some(package),
            Ok(Some(package)) if package.tabs.is_empty() => {
                self.forget_book(id, window, cx);
            }
            Ok(Some(package)) => {
                book.take(package, window, cx);
                self.reset_links(id, window, cx);
            }
            Ok(None) => return,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let notice = Some(tr("disk-deleted"));
                if book.notice == notice {
                    return;
                }
                book.notice = notice;
                book.saved = None;
            }
            // A file that is half written is read again later.
            Err(error) if saving => {
                let root = book.root().to_owned();
                return self.file_error(&root, error, cx);
            }
            Err(_) => return,
        }
        self.follow_sheets(id, cx);
        cx.notify();
    }

    pub(crate) fn check_books(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.books.iter().map(OpenBook::id).collect();
        for id in ids {
            self.read_book(id, false, window, cx);
            // Also the files that the sheets ask.
            if let Some(view) = self.book(id).map(|book| book.view.clone()) {
                view.update(cx, |view, cx| view.read_documents(true, cx));
            }
        }
    }

    /// Which sheets stay, those here or those in the folio.
    pub(crate) fn resolve_book(
        &mut self,
        id: EntityId,
        theirs: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book_mut(id) else {
            return;
        };
        let Some(package) = book.conflict.take() else {
            return;
        };
        if theirs {
            book.take(package, window, cx);
            self.reset_links(id, window, cx);
        } else {
            book.package = package;
            book.saved = None;
        }
        self.follow_sheets(id, cx);
        cx.notify();
    }

    /// The sheets are in this new folio now, where the others of the folio were
    /// saved.
    pub(crate) fn adopt_book(
        &mut self,
        id: EntityId,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let package = Package::open(path)?;
        let book = self.book_mut(id).expect("an open book");
        let cleared = book.clear_draft();
        book.package = package;
        book.root = path.to_owned();
        book.staged = None;
        book.conflict = None;
        book.saved = None;
        let (view, package) = (book.view.clone(), &book.package);
        view.update(cx, |view, _| view.book.set_home(package));
        Self::show_pictures_of_sheets(&view, Some(path), cx);
        cleared?;
        match self.save_book(id, window, cx) {
            true => Ok(()),
            false => Err(io::Error::other(tr("sheets-not-saved").to_string())),
        }
    }

    pub(crate) fn forget_book(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.books.iter().position(|book| book.id() == id) else {
            return;
        };
        self.follow_topics(cx);
        let active = self.tabs.active_tab();
        let open: Vec<_> = self.tabs.sheets_of(id).collect();
        for sheet in open {
            self.tabs.close_sheet(id, sheet);
            self.history.remove(Some(TabId::Sheet(id, sheet)));
        }
        let mut book = self.books.remove(place);
        if let Err(error) = book.clear_draft() {
            self.file_error(&book.record(), error, cx);
        }
        self.after_tab_closed(active, window, cx);
    }

    /// Closes the tab of a sheet. The last one of its folio closes the sheets.
    pub(crate) fn close_sheet(
        &mut self,
        id: EntityId,
        sheet: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.sheets_of(id).all(|open| open == sheet) {
            return self.close_tab(id, window, cx);
        }
        let active = self.tabs.active_tab();
        self.tabs.close_sheet(id, sheet);
        self.history.remove(Some(TabId::Sheet(id, sheet)));
        self.after_tab_closed(active, window, cx);
    }

    /// Something else is in front if the tab in front was closed.
    fn after_tab_closed(
        &mut self,
        before: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tabs.active_tab() {
            Some(now) if Some(now) != before => self.activate_tab(now, window, cx),
            Some(_) => {}
            None => self.focus_document(window, cx),
        }
        self.status = None;
        cx.notify();
    }

    fn schedule_draft(&mut self, id: EntityId, cx: &mut Context<Self>) {
        let Some(place) = self.books.iter().position(|book| book.id() == id) else {
            return;
        };
        if self.room(self.books[place].root()).is_some()
            || self.books[place].draft.is_some()
            || !self.books[place].is_dirty(cx)
        {
            return;
        }
        self.books[place].draft = Some(cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(DRAFT_INTERVAL).await;
            let draft = workspace.update(cx, |workspace, cx| {
                let place = workspace.books.iter().position(|book| book.id() == id)?;
                let book = &mut workspace.books[place];
                if !book.is_dirty(cx) {
                    book.draft = None;
                    return None;
                }
                // One that cannot be written says so when it is saved.
                let files = book.view.update(cx, |view, _| view.book.files()).ok();
                Some((
                    book.record(),
                    book.root().to_owned(),
                    book.package.tabs.clone(),
                    files?,
                    book.view.read(cx).book.state(),
                ))
            });
            let Ok(Some((record, root, saved, files, state))) = draft else {
                return;
            };
            let path = record.clone();
            let written = cx
                .background_executor()
                .spawn(async move {
                    let mut draft = Draft::new(Some(Location::Folio(root)), &[], Vec::new());
                    draft.saved_hash = hash_of(&saved);
                    draft.sheets = Some(files.iter().map(SheetDraft::of).collect());
                    draft.write(&path)
                })
                .await;
            let _ = workspace.update(cx, |workspace, cx| {
                if let Err(error) = written {
                    workspace.file_error(&record, error, cx);
                }
                match workspace.book_mut(id) {
                    Some(book) => {
                        book.draft = None;
                        let now = book.view.read(cx).book.state();
                        if now != state {
                            workspace.schedule_draft(id, cx);
                        }
                    }
                    // It was closed while the draft was being written.
                    None => _ = recovery::remove(&record),
                }
            });
        }));
    }

    /// Goes on with a draft: the sheets of its folio get the changes on top.
    pub(crate) fn restore_book(
        &mut self,
        draft: &Draft,
        record: PathBuf,
        staging: Option<Arc<StagedFolio>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let location = draft.location.as_ref();
        let root = location.and_then(Location::package_path);
        let root = root.ok_or(io::ErrorKind::InvalidData)?;
        let id = match self.book_at(root) {
            Some(book) if book.is_dirty(cx) => {
                self.status = Some(tr("path-already-open"));
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            Some(book) => book.id(),
            None => self.add_book(Package::open(root)?, staging, window, cx),
        };
        let sheets = draft.sheets.as_deref().unwrap_or_default();
        let files: Vec<_> = sheets.iter().map(SheetDraft::tab).collect();
        let book = self.book_mut(id).expect("an open book");
        book.record = record;
        if hash_of(&book.package.tabs) != draft.saved_hash {
            book.conflict = Some(book.package.clone());
        }
        let view = book.view.clone();
        view.update(cx, |view, cx| view.take_files(files, window, cx));
        let sheet = view.read(cx).sheet();
        if let Some(root) = self.book(id).map(|book| book.root().to_owned()) {
            self.expand_package(&root, cx);
        }
        self.show_sheet(id, sheet, window, cx);
        Ok(())
    }

    /// A new folio with sheets and no document.
    pub(crate) fn stage_sheets(
        &mut self,
        stage: io::Result<StagedFolio>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shown = stage.and_then(|stage| self.open_staged_sheets(stage, None, window, cx));
        match shown {
            Ok(()) => true,
            Err(error) => {
                self.file_error(&self.recovery_directory(), error, cx);
                false
            }
        }
    }

    pub(crate) fn open_staged_sheets(
        &mut self,
        stage: StagedFolio,
        file: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let stage = Arc::new(stage.with_number(self.next_untitled_number(cx)));
        let package = Package::open(&stage.path())?;
        let root = stage.path();
        let id = self.add_book(package, Some(stage), window, cx);
        let view = self.book(id).expect("an open book").view.read(cx);
        let sheet = file.and_then(|file| sheet_of(view, file));
        let sheet = sheet.unwrap_or_else(|| view.sheet());
        self.expand_package(&root, cx);
        self.show_sheet(id, sheet, window, cx);
        Ok(())
    }

    /// The folio of the sheets as it was saved the last time.
    pub(crate) fn saved_sheets(&self, id: EntityId) -> Option<Package> {
        self.book(id).map(|book| book.package.clone())
    }

    pub(crate) fn new_sheet_folio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new = sheet_view::new_sheets();
        let mut fields = Fields::default();
        if let Some(language) = crate::language::only_one() {
            fields
                .set("language", &language)
                .expect("a valid field name");
        }
        let stage = StagedFolio::with_sheets(
            new,
            &[],
            Vec::new(),
            &fields,
            &self.recovery_directory(),
            None,
        );
        self.stage_sheets(stage, window, cx);
    }

    pub(crate) fn new_from_sheet(
        &mut self,
        sheet: &TabFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = Path::new(&sheet.file);
        let tabs = vec![sheet.clone()];
        let stage = StagedFolio::with_sheets(
            tabs,
            &[],
            Vec::new(),
            &Fields::default(),
            &self.recovery_directory(),
            Some(name),
        );
        self.stage_sheets(stage, window, cx);
    }

    /// A file of another program, or a `.fsheet`, becomes a new folio.
    pub(crate) fn open_sheet_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started = Instant::now();
        let read = match sheet_view::read_sheets(path, &|_| false) {
            Ok(read) => read,
            Err(error) => {
                statistics::count(&["failed", "open", kind_of(path)]);
                return self.file_error_detail(path, error, cx);
            }
        };
        let recovery = self.recovery_directory();
        let stage = StagedFolio::with_sheets(
            read.tabs,
            &read.support,
            read.pictures,
            &read.fields,
            &recovery,
            Some(path),
        );
        if self.stage_sheets(stage, window, cx) {
            count_file("open", path, started);
            if read.notice.is_some() {
                self.status = read.notice;
            }
        }
    }

    /// Adds the sheets of a file to a folio.
    pub(crate) fn add_sheet_file(
        &mut self,
        root: &Path,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut folio = match Folio::open(root) {
            Ok(folio) => folio,
            Err(error) => return self.file_error(root, error, cx),
        };
        let taken: Vec<_> = folio
            .assets()
            .map(|(path, _)| path.to_lowercase())
            .collect();
        let is_taken = |path: &str| taken.contains(&path.to_lowercase());
        let read = match sheet_view::read_sheets(path, &is_taken) {
            Ok(read) => read,
            Err(error) => return self.file_error_detail(path, error, cx),
        };
        for (path, bytes) in &read.pictures {
            if let Err(error) = folio.store_asset(path, bytes) {
                return self.file_error(root, error, cx);
            }
        }
        if let Err(error) = self.add_fields(folio, root, &read.fields, cx) {
            return self.file_error(root, error, cx);
        }
        let mut support = Vec::new();
        let made = self.change_sheets(root, window, cx, |view, window, cx| {
            let first = view.add_files(&read.tabs, window, cx)?;
            // They can have got another name here.
            let new = view.book.doc().tabs.iter();
            let new = new.skip_while(|tab| tab.key != first).zip(&read.tabs);
            let hidden = new.filter(|(_, read_tab)| read.support.contains(&read_tab.name));
            support.extend(hidden.map(|(tab, _)| tab.file.clone()));
            file_in_front(view)
        });
        if made.is_some()
            && let Err(error) = Folio::open(root).and_then(|mut folio| {
                folio.support_sheets(|part| support.iter().any(|file| file == part.file()))
            })
        {
            return self.file_error(root, error, cx);
        }
        if let Some((id, file)) = made
            && self.open_sheet(root, &file, window, cx).is_some()
        {
            if let Some(book) = self.book(id).filter(|_| !read.pictures.is_empty()) {
                let view = book.view.clone();
                Self::show_pictures_of_sheets(&view, Some(root), cx);
            }
            self.status = read.notice;
        }
    }

    /// The fields that came with sheets, but for those that the folio has. An open document
    /// saves them with its own.
    fn add_fields(
        &mut self,
        mut folio: Folio,
        root: &Path,
        fields: &Fields,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        if let Some(tab) = self.documents_of(root, cx).into_iter().next() {
            tab.update(cx, |tab, cx| {
                let own = tab.field_values(cx).into_owned();
                let new = fields
                    .of_files()
                    .filter(|(name, _)| own.get(name).is_none());
                let new: Vec<_> = new
                    .map(|(name, field)| (name.into(), field.clone()))
                    .collect();
                tab.commit_fields(new, cx);
            });
            return Ok(());
        }
        let mut all = folio.fields().cloned().unwrap_or_default();
        if !all.add(fields) {
            return Ok(());
        }
        folio.write_fields(&all)?;
        if let Some(id) = self.book_at(root).map(OpenBook::id)
            && let Some(book) = self.book_mut(id)
        {
            book.links.documents.fields = all;
            self.give_documents(id, cx);
        }
        Ok(())
    }

    /// Pictures that came with cells of another workbook, by their paths.
    fn keep_pictures(
        &mut self,
        id: EntityId,
        pictures: &[(String, Arc<[u8]>)],
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book(id) else {
            return;
        };
        let (root, view) = (book.root().to_owned(), book.view.clone());
        let stored = Folio::open(&root).and_then(|mut folio| {
            let mut pictures = pictures.iter();
            pictures.try_for_each(|(path, bytes)| folio.store_asset(path, bytes).map(drop))
        });
        match stored {
            Ok(()) => Self::show_pictures_of_sheets(&view, Some(&root), cx),
            Err(error) => self.file_error(&root, error, cx),
        }
    }

    /// The sheets as they are in the folio, instead of the changes here.
    pub(crate) fn discard_sheet_changes(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.book(id).map(|book| book.root().to_owned()) else {
            return;
        };
        match Package::open(&root) {
            Ok(package) => {
                let book = self.book_mut(id).expect("an open book");
                book.take(package, window, cx);
                if let Err(error) = book.clear_draft() {
                    self.file_error(&root, error, cx);
                }
                self.reset_links(id, window, cx);
                self.follow_sheets(id, cx);
            }
            Err(error) => self.file_error(&root, error, cx),
        }
    }

    /// Writes the sheets for another program, where a person says.
    pub(crate) fn export_sheets(
        &mut self,
        excel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.active_book() else {
            return;
        };
        let view = book.view.clone();
        let extension = if excel { "xlsx" } else { "csv" };
        let folio = Folio::open(book.root()).ok();
        let support = folio.iter().flat_map(Folio::parts);
        let support = support.filter(|part| part.is_support());
        let support: Vec<_> = support.map(|part| part.file().to_owned()).collect();
        let (folder, file) = self.export_place(book, &book.name(), extension);
        let made = view.update(cx, |view, cx| {
            view.commit(window, cx);
            view.leave_texts(window, cx);
            match excel {
                true => Some(view.for_excel(&support)),
                false => view.as_csv(),
            }
        });
        let made = match made {
            Some(Ok(made)) => made,
            Some(Err(error)) => return self.file_error_detail(Path::new(&file), error, cx),
            None => return,
        };
        let path = choose_destination(window, cx, &folder, Some(&file), extension);
        cx.spawn_in(window, async move |workspace, cx| {
            let Ok(Some(path)) = path.await else {
                return;
            };
            if excel && !may_replace(&path, cx).await {
                return;
            }
            let started = Instant::now();
            let written = folio_package::write_file(&path, &made.bytes);
            let _ = workspace.update(cx, |workspace, cx| {
                match written {
                    Ok(()) => {
                        count_file("export", &path, started);
                        workspace.status = Some(made.notice(&path_name(&path)));
                    }
                    Err(error) => workspace.file_error(&path, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The folder that is proposed for something made from sheets, and a name for it.
    fn export_place(&self, book: &OpenBook, name: &str, extension: &str) -> (PathBuf, String) {
        let folder = match &book.staged {
            Some(stage) => stage
                .source_folder()
                .or_else(|| self.tree.as_ref().map(|tree| tree.root.as_path())),
            None => book.root().parent(),
        };
        let folder = document_dialog_directory(folder);
        (folder, format!("{name}.{extension}"))
    }

    /// The sheet in front with its name, to be laid out on pages.
    pub(crate) fn sheet_for_print(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, SheetPages)> {
        let book = self.active_book()?;
        let folio = book.folio();
        let (name, parts) = book.view.clone().update(cx, |view, cx| {
            let sheet = view.sheet();
            let mut tabs = view.book.doc().tabs.iter();
            let name = tabs.find(|tab| tab.key == sheet).map(|tab| &tab.name);
            let name = name.map(|name| SharedString::from(name.clone()));
            (name.unwrap_or_default(), view.for_print(window, cx))
        });
        Some((name, SheetPages { folio, parts }))
    }

    pub(crate) fn export_sheet_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, pages)) = self.sheet_for_print(window, cx) else {
            return;
        };
        let book = self.active_book().expect("its sheet is in front");
        let (folder, file) = self.export_place(book, &name, "pdf");
        let path = choose_destination(window, cx, &folder, Some(&file), "pdf");
        cx.spawn_in(window, async move |workspace, cx| {
            let Ok(Some(path)) = path.await else {
                return;
            };
            let started = Instant::now();
            let written = cx.background_spawn({
                let path = path.clone();
                async move {
                    let layout = pages.layout()?;
                    let bytes = layout.pdf_bytes().map_err(io::Error::other)?;
                    folio_package::write_file(&path, bytes)
                }
            });
            let written = written.await;
            let _ = workspace.update(cx, |workspace, cx| {
                match written {
                    Ok(()) => {
                        count_file("export", &path, started);
                        workspace.status = Some(tr("pdf-exported"));
                    }
                    Err(error) => workspace.file_error(&path, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What needs a person about the sheets in front, above them.
    pub(crate) fn sheet_notices(&self, p: Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(book) = self.active_book() else {
            return Vec::new();
        };
        let id = book.id();
        let mut rows = Vec::new();
        if book.conflict.is_some() {
            let keep = |name: &'static str, theirs: bool| {
                button(name, p, cx)
                    .label_text(tr(if theirs { "reload-disk" } else { "keep-mine" }), cx)
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.resolve_book(id, theirs, window, cx);
                    }))
            };
            rows.push(
                notice_row("sheets-conflict", tr("sheets-conflict"), p)
                    .child(keep("take-other-sheets", true))
                    .child(keep("keep-my-sheets", false))
                    .into_any_element(),
            );
        }
        if book.unlike_saved {
            let [text, label] = book.view.read(cx).differing(&book.name());
            let show = button("show-differences", p, cx)
                .label_text(label, cx)
                .on_click(cx.listener(|workspace, _, window, cx| {
                    workspace.show_panel(Panel::Checks, window, cx);
                }));
            let done = button("dismiss-differences", p, cx)
                .accessibility_label(tr("dismiss-notice"))
                .tooltip(tr("dismiss-notice"))
                .child(icon(regular::DISMISS, metrics::SMALL_ICON, p.muted))
                .on_click(cx.listener(move |workspace, _, _, cx| {
                    if let Some(book) = workspace.book_mut(id) {
                        book.unlike_saved = false;
                    }
                    cx.notify();
                }));
            rows.push(
                notice_row("results-differ", text, p)
                    .child(show)
                    .child(done)
                    .into_any_element(),
            );
        }
        rows
    }

    /// The selection of the page is a place that Back returns to.
    pub(crate) fn note_visit(&mut self, cx: &Context<Self>) {
        if let Some(visit) = self.active_visit(cx) {
            self.history.record(Some(visit.clone()), visit);
        }
    }

    pub(crate) fn return_to_sheet(
        &mut self,
        visit: &Visit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Visit::Sheet { book, sheet, place } = visit else {
            return;
        };
        let Some(view) = self.book(*book).map(|book| book.view.clone()) else {
            return;
        };
        view.update(cx, |view, cx| match place {
            Some((id, cells)) if view.book.doc().place(*id).is_some() => {
                view.go_to(*id, *cells, window, cx);
            }
            _ => view.show_sheet(*sheet, window, cx),
        });
        let sheet = view.read(cx).sheet();
        let tab = self.tabs.open_sheet(*book, sheet);
        self.bring_to_front(tab, window, cx);
    }
}

/// The sheet that is in a file.
fn sheet_of(view: &BookView, file: &str) -> Option<u32> {
    let tabs = &view.book.doc().tabs;
    tabs.iter().find(|tab| tab.file == file).map(|tab| tab.key)
}

fn file_in_front(view: &BookView) -> Option<String> {
    let (sheet, tabs) = (view.sheet(), &view.book.doc().tabs);
    tabs.iter()
        .find(|tab| tab.key == sheet)
        .map(|tab| tab.file.clone())
}
