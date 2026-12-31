use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::AppContext;
use serde::{Deserialize, Serialize};
use shell::session::{self, End, Folder, SessionWorkspace};

use super::{
    App, Context, DocumentView, Entity, EntityId, FileTree, FluentArgs, HashMap, HashSet, Location,
    Mode, Selection, SharedString, StagedFolio, TabId, Window, Workspace, tr, tr_args,
};

#[derive(Default, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct Session {
    folder: Option<Folder>,
    expanded_packages: HashSet<PathBuf>,
    expanded_assets: HashSet<PathBuf>,
    expanded_support: HashSet<PathBuf>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    /// A review that only the version after the restart can open.
    review: Option<PathBuf>,
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
enum Tab {
    Document(Document),
    Sheet { folio: PathBuf, file: String },
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
struct Document {
    location: Option<Location>,
    record: Option<PathBuf>,
    title: String,
    mode: Mode,
    // Directed offsets in the editor's LF-normalized UTF-8 buffer.
    selections: Vec<[usize; 2]>,
}

impl Document {
    fn capture(view: &DocumentView, title: SharedString, recovery: &Path, cx: &App) -> Self {
        let record = view.needs_recovery().then(|| {
            view.recovery_record()
                .strip_prefix(recovery)
                .unwrap()
                .to_owned()
        });
        Self {
            location: view.recovery_location(),
            record,
            title: title.to_string(),
            mode: view.mode,
            selections: view
                .editor
                .read(cx)
                .selections()
                .into_iter()
                .map(|s| [s.anchor, s.head])
                .collect(),
        }
    }

    fn apply(&self, tab: &Entity<DocumentView>, window: &mut Window, cx: &mut App) {
        tab.update(cx, |view, cx| {
            view.mode = self.mode;
            view.configure_editor(cx);
            view.editor.update(cx, |editor, cx| {
                editor.set_selections(
                    self.selections
                        .iter()
                        .map(|&[anchor, head]| Selection { anchor, head })
                        .collect(),
                    window,
                    cx,
                );
            });
            cx.notify();
        });
    }
}

#[derive(Default)]
pub(super) struct Persistence {
    store: session::Persistence<Session>,
    // Keep the original offsets until recovery can apply them to the draft
    // text. The on-disk document may have a different length.
    retained: HashMap<EntityId, Document>,
    unavailable_folder: Option<(Folder, SharedString)>,
    review: Option<PathBuf>,
}

fn location_message(location: &Location, error: &io::Error) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("path", location.path().to_string_lossy().into_owned());
    args.set(
        "error",
        crate::diagnostics::file_diagnostic(error)
            .render()
            .to_string(),
    );
    let file = location.document_file();
    if let Some(file) = &file {
        args.set("document", file.as_str());
    }
    let key = match (error.kind(), file.as_deref()) {
        (io::ErrorKind::NotFound, Some(_)) if location.path().try_exists().unwrap_or(true) => {
            crate::l10n::key("session-missing-member")
        }
        (io::ErrorKind::NotFound, _) => crate::l10n::key("session-missing-path"),
        (_, Some(_)) => crate::l10n::key("session-unavailable-member"),
        (_, None) => crate::l10n::key("file-error"),
    };
    tr_args(key, &args)
}

impl SessionWorkspace for Workspace {
    type Snapshot = Session;

    fn session(&mut self) -> &mut session::Persistence<Session> {
        &mut self.session.store
    }

    fn session_path(&self) -> PathBuf {
        self.directory.join("session.json")
    }

    fn session_error(&mut self, path: &Path, error: io::Error, cx: &mut Context<Self>) {
        self.file_error(path, error, cx);
    }

    fn session_snapshot(&self, end: Option<End>, cx: &App) -> Session {
        let recovery = self.recovery_directory();
        let in_front = self.tabs.session_active();
        let mut active = None;
        let mut tabs = Vec::new();
        let open = match end {
            Some(End::Quit) => &[],
            _ => self.tabs.main_order(),
        };
        for &open in open {
            let Some(tab) = self.session_tab(open, end, &recovery, cx) else {
                continue;
            };
            if in_front == Some(open) {
                active = Some(tabs.len());
            }
            tabs.push(tab);
        }
        let sheets = self.books.iter().filter_map(|book| book.staged.as_ref());
        let documents = self.tabs.entries().iter().filter_map(|tab| {
            let stage = tab.read(cx).staged_folio.as_ref()?;
            stage.template_directory().is_none().then_some(stage)
        });
        let temporary: HashSet<_> = sheets.chain(documents).map(|stage| stage.path()).collect();
        let is_there_again = |folio: &PathBuf| match end {
            None => !temporary.contains(folio),
            Some(End::Quit) => !folio.starts_with(&recovery),
            Some(End::Restart) => true,
        };
        let [expanded_packages, expanded_assets, expanded_support] =
            (self.explorer.expanded_packages()).map(|folios| {
                folios
                    .iter()
                    .filter(|it| is_there_again(it))
                    .cloned()
                    .collect()
            });
        Session {
            folder: self
                .tree
                .as_ref()
                .map(|tree| Folder {
                    root: tree.root.clone(),
                    expanded: tree.expanded_folders(),
                })
                .or_else(|| {
                    self.session
                        .unavailable_folder
                        .as_ref()
                        .map(|(folder, _)| folder.clone())
                }),
            expanded_packages,
            expanded_assets,
            expanded_support,
            tabs,
            active,
            review: self.session.review.clone(),
        }
    }
}

impl Workspace {
    /// How a tab is kept. After a crash the sheets of a folio that was never saved
    /// are there as a draft only.
    fn session_tab(&self, tab: TabId, end: Option<End>, recovery: &Path, cx: &App) -> Option<Tab> {
        if let TabId::Sheet(id, sheet) = tab {
            let book = self.book(id)?;
            if book.staged.is_some() && end != Some(End::Restart) {
                return None;
            }
            return Some(Tab::Sheet {
                folio: book.root().to_owned(),
                file: book.sheet(sheet, cx)?.1,
            });
        }
        let id = tab.document()?;
        if self.is_contents(id, cx) {
            return None;
        }
        if let Some(saved) = self.session.retained.get(&id) {
            return Some(Tab::Document(saved.clone()));
        }
        let title = self.view_tab_title(tab, cx);
        let view = self.tabs.get(id)?.read(cx);
        Some(Tab::Document(Document::capture(view, title, recovery, cx)))
    }

    /// The folio at that place, if it is one that is nowhere yet.
    fn stage_at(&self, root: &Path, cx: &App) -> Option<Arc<StagedFolio>> {
        self.staging_for(root, cx).or_else(|| {
            if !self.is_stage(root) || !root.is_file() {
                return None;
            }
            let stage = StagedFolio::from_recovery(root.to_owned());
            Some(Arc::new(stage.with_number(self.next_untitled_number(cx))))
        })
    }

    fn is_stage(&self, root: &Path) -> bool {
        root.parent().is_some_and(|directory| {
            directory.parent() == Some(&self.recovery_directory())
                && StagedFolio::is_stage_directory(directory)
        })
    }

    fn restore_sheet(
        &mut self,
        folio: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<TabId> {
        let staged = self.stage_at(folio, cx);
        let id = self.open_book_of(folio, staged, window, cx)?;
        let sheet = self.book(id).and_then(|book| book.sheet_in(file, cx));
        match sheet {
            Some(sheet) => Ok(self.tabs.open_sheet(id, sheet)),
            None => {
                self.forget_unshown_book(id, window, cx);
                Err(io::ErrorKind::NotFound.into())
            }
        }
    }

    /// The app ends. If it starts again by itself, folios that are nowhere yet stay for that.
    pub(super) fn end_session(&mut self, end: End, cx: &mut Context<Self>) -> io::Result<()> {
        if end == End::Restart {
            self.stages(cx).try_for_each(|stage| stage.keep(true))?;
        }
        session::end(self, end, cx);
        Ok(())
    }

    /// The app could not start again, and stays.
    pub(super) fn go_on(&mut self, cx: &App) {
        self.session.store.go_on();
        for stage in self.stages(cx) {
            let _ = stage.keep(false);
        }
    }

    pub(crate) fn open_review_after_restart(&mut self, request: PathBuf) {
        self.session.review = Some(request);
    }

    pub(crate) fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        session::watch(self, cx);
        let path = self.session_path();
        let saved: Session = match session::load(&path) {
            Ok(Some(saved)) => saved,
            Ok(None) => return,
            Err(error) => return self.file_error(&path, error, cx),
        };
        if let Some(folder) = &saved.folder {
            match FileTree::new(folder.root.clone()) {
                Ok(mut tree) => {
                    tree.restore_expanded_folders(&folder.expanded);
                    self.tree = Some(tree);
                }
                Err(error) => {
                    let mut args = FluentArgs::new();
                    args.set("path", folder.root.to_string_lossy().into_owned());
                    args.set(
                        "error",
                        crate::diagnostics::file_diagnostic(&error)
                            .render()
                            .to_string(),
                    );
                    let key = if error.kind() == io::ErrorKind::NotFound {
                        crate::l10n::key("session-missing-folder")
                    } else {
                        crate::l10n::key("file-error")
                    };
                    self.session.unavailable_folder = Some((folder.clone(), tr_args(key, &args)));
                }
            }
        }
        self.explorer.restore_expanded_packages([
            saved.expanded_packages.clone(),
            saved.expanded_assets.clone(),
            saved.expanded_support.clone(),
        ]);
        let recovery = self.recovery_directory();
        let mut active = None;
        let mut missing = None;
        for (index, tab) in saved.tabs.iter().enumerate() {
            let document = match tab {
                Tab::Document(document) => document,
                Tab::Sheet { folio, file } => {
                    self.enter_room_of(folio, window, cx);
                    match self.restore_sheet(folio, file, window, cx) {
                        Ok(tab) if saved.active == Some(index) => active = Some(tab),
                        Ok(_) => {}
                        Err(error) => {
                            let location = Location::folio_document(folio.clone(), file);
                            missing = Some(location_message(&location, &error));
                        }
                    }
                    continue;
                }
            };
            let record = document.record.as_ref().map(|record| recovery.join(record));
            let root = document.location.as_ref().and_then(Location::package_path);
            let root = root.filter(|root| self.is_stage(root));
            let pending = record.is_some_and(|record| {
                let is_own = record.parent() == Some(&recovery)
                    || root.is_some_and(|root| record.parent() == root.parent());
                is_own && record.is_file()
            });
            let id = if pending && root.is_some() {
                self.unavailable_tab(document, tr("session-awaiting-recovery"), window, cx)
            } else if let Some(location) = &document.location {
                self.enter_room_of(location.path(), window, cx);
                match DocumentView::open(location.clone(), &recovery, window, cx) {
                    Ok(tab) => {
                        let id = tab.entity_id();
                        if let Some(stage) = root.and_then(|root| self.stage_at(root, cx)) {
                            tab.update(cx, |view, cx| view.set_staging(Some(stage), cx));
                        }
                        document.apply(&tab, window, cx);
                        self.register_tab(tab, window, cx);
                        id
                    }
                    Err(error) => self.unavailable_tab(
                        document,
                        location_message(location, &error),
                        window,
                        cx,
                    ),
                }
            } else {
                let tab = cx.new(|cx| DocumentView::untitled(&recovery, window, cx));
                let id = tab.entity_id();
                self.register_tab(tab.clone(), window, cx);
                document.apply(&tab, window, cx);
                id
            };
            if pending {
                self.session.retained.insert(id, document.clone());
            }
            if saved.active == Some(index) {
                active = Some(TabId::Document(id));
            }
        }
        if let Some(tab) = active.or_else(|| self.tabs.session_active()) {
            self.activate_tab(tab, window, cx);
        }
        if missing.is_some() {
            self.status = missing;
        }
        self.refresh_explorer(false, cx);
        let review = saved.review.clone();
        self.session.store.accept(saved);
        if let Some(review) = review.filter(|path| crate::file_review::is_waiting(path)) {
            self.open_path(review, window, cx);
        }
        cx.notify();
    }

    fn unavailable_tab(
        &mut self,
        document: &Document,
        message: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let recovery = self.recovery_directory();
        let tab = cx.new(|cx| {
            let mut view = DocumentView::untitled(&recovery, window, cx);
            view.title = document.title.clone().into();
            view.notice = Some(message);
            view
        });
        let id = tab.entity_id();
        self.tabs.push_unavailable(tab);
        self.session.retained.insert(id, document.clone());
        id
    }

    pub(super) fn session_draft(
        &self,
        record: &Path,
        location: Option<&Location>,
        cx: &App,
    ) -> Option<EntityId> {
        if !self.session.store.enabled() {
            return None;
        }
        let relative = record.strip_prefix(self.recovery_directory()).ok()?;
        self.session
            .retained
            .iter()
            .find_map(|(&id, tab)| (tab.record.as_deref() == Some(relative)).then_some(id))
            .or_else(|| {
                let location = location?;
                self.unavailable_location(location)
                    .or_else(|| self.open_location(location, cx))
            })
    }

    pub(super) fn replace_saved_tab(
        &mut self,
        id: EntityId,
        tab: Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self.session.retained.get(&id).cloned().unwrap_or_else(|| {
            Document::capture(
                self.tabs.get(id).unwrap().read(cx),
                self.view_tab_title(TabId::Document(id), cx),
                &self.recovery_directory(),
                cx,
            )
        });
        saved.apply(&tab, window, cx);
        self.replace_session_tab(id, window, cx, move |workspace, window, cx| {
            let id = tab.entity_id();
            workspace.register_tab(tab, window, cx);
            id
        });
    }

    pub(crate) fn register_open_document(
        &mut self,
        tab: Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = tab.entity_id();
        let unavailable = tab
            .read(cx)
            .location
            .as_ref()
            .and_then(|location| self.unavailable_location(location));
        if let Some(old) = unavailable {
            let saved = self.session.retained[&old].clone();
            self.replace_saved_tab(old, tab, window, cx);
            if saved
                .record
                .as_ref()
                .is_some_and(|record| self.recovery_directory().join(record).is_file())
            {
                self.session.retained.insert(id, saved);
            }
        } else {
            self.register_tab(tab, window, cx);
        }
    }

    pub(super) fn discard_document_changes(
        &mut self,
        id: EntityId,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recovery = self.recovery_directory();
        let saved = Document::capture(
            self.tabs.get(id).unwrap().read(cx),
            self.view_tab_title(TabId::Document(id), cx),
            &recovery,
            cx,
        );
        let loaded = DocumentView::open(location.clone(), &recovery, window, cx);
        self.replace_session_tab(id, window, cx, move |workspace, window, cx| match loaded {
            Ok(tab) => {
                let id = tab.entity_id();
                saved.apply(&tab, window, cx);
                workspace.register_document(tab, false, window, cx);
                id
            }
            Err(error) => {
                workspace.unavailable_tab(&saved, location_message(&location, &error), window, cx)
            }
        });
    }

    fn replace_session_tab(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
        insert: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> EntityId,
    ) {
        let active = self.tabs.active_tab().and_then(TabId::document) == Some(id);
        let next = self
            .tabs
            .main_order()
            .iter()
            .copied()
            .skip_while(|tab| *tab != TabId::Document(id))
            .nth(1);
        self.forget_tab(id, window, cx);
        let replacement = insert(self, window, cx);
        if let Some(next) = next {
            self.tabs.move_to(TabId::Document(replacement), next);
        }
        if active {
            self.activate(replacement, window, cx);
        }
    }

    pub(super) fn discard_session_draft(
        &mut self,
        id: EntityId,
        template: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if template {
            self.forget_tab(id, window, cx);
        } else if !self.tabs.is_unavailable(id) {
            self.session.retained.remove(&id);
        }
    }

    pub(super) fn forget_session_tab(&mut self, id: EntityId) {
        self.session.retained.remove(&id);
    }

    fn unavailable_location(&self, location: &Location) -> Option<EntityId> {
        self.session.retained.iter().find_map(|(&id, tab)| {
            (self.tabs.is_unavailable(id) && tab.location.as_ref() == Some(location)).then_some(id)
        })
    }

    pub(super) fn clear_session_folder_notice(&mut self) {
        self.session.unavailable_folder = None;
    }

    pub(super) fn session_folder_notice(&self) -> Option<SharedString> {
        self.session
            .unavailable_folder
            .as_ref()
            .map(|(_, notice)| notice.clone())
    }
}
