mod local_ai;
mod member_edit;
mod references;
mod session;

use fluent_bundle::FluentArgs;
use folio_editor::{EditorEvent, Selection};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::*,
    *,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use shell::{
    agent::{ChatWorkspace as _, Chats},
    dictation::Dictation,
    panels::{Column, SidebarSide, tools::PictureTool},
    session::End,
    settings_view::SettingsView,
    statistics, updates,
};

use crate::{
    agent_chats::Subject,
    commands::{self, Command, Keymaps},
    comments::Commented,
    document_view::{DiskProposalOpened, FolioSyntaxChanged},
    documents::{
        DocumentView, FileTree, Location, Mode, StagedFolio, index_documents, is_package, path_name,
    },
    explorer::Explorer,
    file_commands::count_file,
    file_review::FileReview,
    footnote::{FootnoteLink, FootnoteReference},
    history_ui::{HistoryMessage, HistoryPane},
    images::DroppedFiles,
    l10n::{tr, tr_args},
    navigation::{History, Visit},
    output::OutputJump,
    pages::FolioPages,
    preferences::{Recent, Settings, SettingsFile, document_dialog_directory, read_optional},
    recovery::{self, Draft},
    restart::{Installation, Update},
    rooms::OpenRoom,
    slides::{
        ChangedSlides, DrewShape, GoToNumbers, PastedPictures, SeeSheets, ShowFormat, ShowRemark,
    },
    tabs::{TabId, TabSet},
    terms::{FolioTerms, TermsPane},
    workspace_search::{Scope, WorkspaceSearch},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Panel {
    Explorer,
    Search,
    Outline,
    Review,
    History,
    Agent,
    Comments,
    Terms,
    /// Of sheets: what was asked, and what is wrong.
    Answers,
    Checks,
    /// What a report is made of.
    Report,
    /// What cells and formulas are called.
    Names,
    /// Of slides: how what is chosen looks, and what it does.
    Format,
    Animations,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ribbon {
    Home,
    File,
    Insert,
    Format,
    /// What moves on a slide, and how slides follow each other.
    Animate,
    Review,
    /// How the text looks while it is edited, in every document.
    View,
    Table,
    /// How the chosen thing of a slide or of a sheet looks and where it is.
    Shape,
    Report,
    Chart,
    Fields,
    Picture,
    /// Of a sheet.
    Formulas,
    Data,
    /// The tools of the output, which is no tab.
    Output,
}

#[derive(Clone, Copy)]
pub(crate) enum PickerKind {
    Commands,
    Documents,
    References,
    Fields,
    Dates,
    Symbols,
    /// What a document can have from the sheets of its folio.
    Sheets,
    /// The tables that lines can repeat for.
    Records,
    /// The sections and names of the sheets.
    Places,
    /// The presentations of the folio, to show a part of a sheet in one.
    Presentations,
}

use crate::books::OpenBook;
use crate::dictation::Spoken;
use crate::insert::Insert;
pub(crate) use references::{ReferenceTarget, label_numbers};

pub(crate) struct Picker {
    pub kind: PickerKind,
    pub input: Entity<InputState>,
    pub documents: Vec<PathBuf>,
    pub targets: Vec<ReferenceTarget>,
    pub inserts: Vec<Insert>,
    /// The commands of a sheet are among those to choose from.
    pub of_sheet: bool,
    pub can_share: bool,
    pub places: Option<(
        Vec<shell::quick_pick::PickItem<sheet_view::Place>>,
        sheet_view::Places,
    )>,
    pub loading: bool,
    pub selected: usize,
    pub scroll: ScrollHandle,
    _subscription: Subscription,
}

pub(crate) enum Overlay {
    Fields(crate::fields::FieldDialog),
    Picker(Picker),
    Link {
        /// Whether there is no link yet.
        is_new: bool,
        input: Entity<InputState>,
        tab: Entity<DocumentView>,
        invalid: bool,
        _subscription: Subscription,
    },
    NumberStart {
        input: Entity<InputState>,
        tab: Entity<DocumentView>,
        typed: bool,
        invalid: bool,
        _subscription: Subscription,
    },
    Custom {
        custom: crate::custom::Custom,
        input: Entity<InputState>,
        tab: Option<Entity<DocumentView>>,
        /// The settings it was opened from, shown again afterwards.
        settings: Option<SettingsView>,
        invalid: bool,
        _subscription: Subscription,
    },
    History(HistoryMessage),
    Templates(shell::templates::Templates<crate::file_commands::Start>),
    Compare,
    Settings(SettingsView),
    Send(crate::sending::SendDialog),
    Letters(crate::letters::LetterDialog),
    Recovery(Vec<(PathBuf, Draft)>),
}

pub(crate) enum CloseTarget {
    Tab(EntityId),
    Group(CloseGroup),
    Window,
    Quit,
    Restart,
}

pub(crate) struct CloseGroup {
    root: PathBuf,
    folder: bool,
    title: SharedString,
    tabs: Vec<EntityId>,
}

pub(crate) struct Workspace {
    pub tabs: TabSet<DocumentView>,
    /// The sheets of the folios that are open.
    pub(crate) books: Vec<OpenBook>,
    pub(crate) dictation: Entity<Dictation>,
    /// The text that takes what is said.
    pub(crate) dictated: Option<Spoken>,
    local_ai: Option<local_ai::SelectionAction>,
    pub tree: Option<FileTree>,
    pub explorer: Explorer,
    pub(crate) numbering_panel: bool,
    pub search: Option<WorkspaceSearch>,
    pub review_task: Option<Task<()>>,
    pub(crate) history_pane: HistoryPane,
    /// The conversations with the assistant.
    pub(crate) chats: Chats<Subject>,
    /// What assistants left to the person about the parts of folios.
    pub(crate) waiting_parts: Vec<crate::agent_parts::Waiting>,
    // Keep the document selection while an auxiliary tab is active.
    pub ribbon: Ribbon,
    /// Where one was before the tab of a shape, which is there only while one is chosen.
    pub ribbon_before: Ribbon,
    pub auxiliary_ribbon: Ribbon,
    pub ribbon_hover: Option<Ribbon>,
    /// How many ribbon tab names fit, measured on the previous frame.
    pub ribbon_tabs_fit: std::rc::Rc<std::cell::Cell<usize>>,
    pub status: Option<SharedString>,
    pub(crate) printing: bool,
    pub update: Option<Update>,
    #[cfg(test)]
    pub restart_mock: Option<Box<dyn FnOnce()>>,
    pub(crate) size_box: Option<crate::ribbon::SizeBox>,
    pub overlay: Option<Overlay>,
    /// A part of the sheets that waits for its presentation.
    pub(crate) for_slide: Option<(PathBuf, folio_format::Window)>,
    pub(crate) overlay_focus: FocusHandle,
    overlay_return_focus: Option<WeakFocusHandle>,
    pub(crate) recovery_restore_focus: FocusHandle,
    pub(crate) recovery_scroll: ScrollHandle,
    pub focus: FocusHandle,
    pub outline_focus: FocusHandle,
    pub(crate) outline_scroll: ScrollHandle,
    pub(crate) numbering_scroll: ScrollHandle,
    pub(crate) auxiliary_focus: FocusHandle,
    /// The left and the right sidebar.
    sidebar_focus: [FocusHandle; 2],
    apart_focus: FocusHandle,
    pub(crate) sidebar_resize: Option<(Column, u16)>,
    /// The window has no room for all columns that are open.
    pub(crate) crowded: bool,
    /// The conversation in its own column was asked for after the panel beside
    /// it.
    pub(crate) apart_last: bool,
    /// The output's share of the room while its edge is dragged.
    pub(crate) output_resize: Option<u8>,
    /// The zoom that two fingers reached, between two whole percents.
    pub(crate) pinched: Option<f32>,
    pub(crate) history: History,
    folio_members: HashMap<PathBuf, references::FolioMembers>,
    pub(crate) terms: HashMap<PathBuf, FolioTerms>,
    pub(crate) pages: HashMap<PathBuf, FolioPages>,
    pub(crate) on_paper: crate::whole_folio::FoliosOnPaper,
    /// The folio whose sheets were last opened to be printed.
    pub(crate) unread_sheets: Option<PathBuf>,
    pub(crate) terms_pane: TermsPane,
    pub(crate) directory: PathBuf,
    keymaps: Keymaps,
    session: session::Persistence,
    /// The folios that others edit too.
    pub(crate) rooms: Vec<OpenRoom>,
    /// Rooms that are closed, and still save.
    pub(crate) left: Vec<folio_join::Holds>,
    /// Since when the app waits for the rooms before it ends.
    pub(crate) leaving: Option<Instant>,
    /// What others did in files that were changed here too.
    pub(crate) file_reviews: Vec<FileReview>,
    pub(crate) closing: bool,
    /// Waits for what somebody opens in the window of SynckHub Desktop.
    pub(crate) opening_from_synckhub: Option<Task<()>>,
    pub(crate) sharing: Option<Task<()>>,
}

impl Workspace {
    pub(crate) fn new(directory: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Recent::initialize(&directory, cx);
        let mut workspace = Self {
            dictation: Dictation::new(window, cx),
            dictated: None,
            local_ai: None,
            size_box: None,
            tabs: TabSet::default(),
            books: Vec::new(),
            tree: None,
            explorer: Explorer::new(cx),
            numbering_panel: false,
            search: None,
            review_task: None,
            history_pane: HistoryPane::default(),
            chats: Chats::default(),
            waiting_parts: Vec::new(),
            ribbon: Ribbon::Home,
            ribbon_before: Ribbon::Home,
            auxiliary_ribbon: Ribbon::File,
            ribbon_hover: None,
            ribbon_tabs_fit: std::rc::Rc::new(std::cell::Cell::new(usize::MAX)),
            status: None,
            printing: false,
            update: None,
            #[cfg(test)]
            restart_mock: None,
            overlay: None,
            for_slide: None,
            overlay_focus: cx.focus_handle(),
            overlay_return_focus: None,
            recovery_restore_focus: cx.focus_handle().tab_stop(true),
            recovery_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            outline_focus: cx.focus_handle().tab_stop(true),
            outline_scroll: ScrollHandle::new(),
            numbering_scroll: ScrollHandle::new(),
            auxiliary_focus: cx.focus_handle(),
            sidebar_focus: [cx.focus_handle(), cx.focus_handle()],
            apart_focus: cx.focus_handle(),
            sidebar_resize: None,
            crowded: false,
            apart_last: false,
            output_resize: None,
            pinched: None,
            history: History::default(),
            folio_members: HashMap::new(),
            terms: HashMap::new(),
            pages: HashMap::new(),
            on_paper: HashMap::new(),
            unread_sheets: None,
            terms_pane: TermsPane::default(),
            directory,
            keymaps: commands::keymaps(cx),
            session: session::Persistence::default(),
            rooms: Vec::new(),
            left: Vec::new(),
            leaving: None,
            file_reviews: Vec::new(),
            closing: false,
            opening_from_synckhub: None,
            sharing: None,
        };
        workspace.see_dictation(cx);
        SettingsFile::initialize(&workspace.settings_path(), cx);
        crate::synckhub::look_for(cx);
        let keymap_path = workspace.keymap_path();
        let keys = read_optional(&keymap_path).map_err(|error| error.to_string());
        workspace.keymaps.reload(None, cx).expect("default keymap");
        workspace.reload_keymap(&keys, cx);
        SettingsFile::observe_appearance(window).detach();
        crate::books::follow_settings(cx);
        cx.observe_global::<Settings>(|_, cx| crate::books::follow_settings(cx))
            .detach();
        cx.observe_window_activation(window, |workspace, window, cx| {
            if window.is_window_active() {
                workspace.check_documents(window, cx);
                workspace.look_for_assistants(true, cx);
                crate::synckhub::look_for(cx);
                shell::account::Account::look(cx);
                workspace.try_rooms();
            }
            cx.notify();
        })
        .detach();
        for letters in shell::ribbon_keys::listen(window, cx, Self::ribbon_keys) {
            letters.detach();
        }
        shell::agent::Assistants::initialize(cx);
        cx.observe_global::<shell::agent::Assistants>(|_, cx| cx.notify())
            .detach();
        cx.observe_global::<crate::other_agents::OtherAgents>(|_, cx| cx.notify())
            .detach();
        workspace.start_talk(window, cx);
        workspace.follow_assistant(window, cx);
        shell::workspace::keep_focus(&workspace.focus, Self::focus_document, window, cx);
        workspace.focus_document(window, cx);
        workspace
    }

    pub(crate) fn recovery_directory(&self) -> PathBuf {
        self.directory.join("Recovery")
    }

    pub(crate) fn prompt_for_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.recovery_directory();
        let notices = recovery::restore_publishes(&directory);
        match recovery::load(&directory) {
            Ok(drafts) => {
                if let Some((path, error)) = drafts.error {
                    self.file_error(&path, error, cx);
                }
                if !drafts.records.is_empty() {
                    self.remember_overlay_focus(window, cx);
                    self.overlay = Some(Overlay::Recovery(drafts.records));
                    self.recovery_scroll.set_offset(Point::default());
                    self.recovery_restore_focus.focus(window, cx);
                    cx.notify();
                }
            }
            Err(error) => self.file_error(&directory, error, cx),
        }
        if !notices.is_empty() {
            self.status = Some(
                notices
                    .iter()
                    .map(AsRef::<str>::as_ref)
                    .collect::<Vec<_>>()
                    .join(" ")
                    .into(),
            );
            cx.notify();
        }
    }

    pub(crate) fn resolve_draft(
        &mut self,
        index: usize,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Overlay::Recovery(drafts)) = &self.overlay else {
            return;
        };
        let Some((record, draft)) = drafts.get(index) else {
            return;
        };
        let record = record.clone();
        let session_tab = self.session_draft(&record, draft.location.as_ref(), cx);
        let stage_directory = record
            .parent()
            .filter(|path| *path != self.recovery_directory());
        if restore {
            let existing = session_tab.or_else(|| {
                draft
                    .location
                    .as_ref()
                    .and_then(|location| self.open_location(location, cx))
            });
            if existing
                .and_then(|id| self.tabs.get(id))
                .is_some_and(|tab| tab.read(cx).dirty)
            {
                self.status = Some(tr("path-already-open"));
                cx.notify();
                return;
            }
            let staging = if let Some(directory) = stage_directory {
                let Some(root) = draft
                    .location
                    .as_ref()
                    .and_then(Location::package_path)
                    .filter(|root| root.parent() == Some(directory) && is_package(root))
                else {
                    return self.file_error_detail(&record, tr("unsupported-path"), cx);
                };
                Some(self.staging_for(root, cx).unwrap_or_else(|| {
                    StagedFolio::from_recovery(root.to_owned())
                        .with_number(self.next_untitled_number(cx))
                        .into()
                }))
            } else {
                None
            };
            if draft.sheets.is_some() {
                let Some(Overlay::Recovery(mut drafts)) = self.overlay.take() else {
                    return;
                };
                let (path, draft) = drafts.remove(index);
                let restored = self.restore_book(&draft, record.clone(), staging, window, cx);
                if let Err(error) = &restored {
                    drafts.insert(index, (path, draft));
                    if error.kind() != std::io::ErrorKind::AlreadyExists {
                        self.file_error(&record, std::io::Error::other(error.to_string()), cx);
                    }
                }
                self.show_drafts(drafts, window, cx);
                return;
            }
            match DocumentView::restore(draft, record.clone(), staging, window, cx) {
                Ok(tab) => {
                    if let Some(id) = session_tab {
                        self.replace_saved_tab(id, tab, window, cx);
                    } else {
                        if let Some(root) =
                            tab.read(cx).staged_folio.as_ref().map(|stage| stage.path())
                        {
                            self.expand_package(&root, cx);
                        }
                        if let Some(id) = existing {
                            self.forget_tab(id, window, cx);
                        }
                        self.add_tab(tab, window, cx);
                    }
                }
                Err(error) => return self.file_error(&record, error, cx),
            }
        } else {
            if let Err(error) = recovery::remove(&record) {
                return self.file_error(&record, error, cx);
            }
            if let Some(id) = session_tab {
                self.discard_session_draft(id, stage_directory.is_some(), window, cx);
            }
            if let Some(directory) = stage_directory
                && !self
                    .stages(cx)
                    .any(|stage| stage.recovery_directory() == directory)
            {
                StagedFolio::remove_if_no_drafts(directory);
            }
        }
        let Some(Overlay::Recovery(mut drafts)) = self.overlay.take() else {
            return;
        };
        drafts.remove(index);
        self.show_drafts(drafts, window, cx);
    }

    fn show_drafts(
        &mut self,
        drafts: Vec<(PathBuf, Draft)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drafts.is_empty() {
            self.overlay = None;
            self.overlay_return_focus = None;
            self.focus_document(window, cx);
        } else {
            self.overlay = Some(Overlay::Recovery(drafts));
            self.recovery_scroll.set_offset(Point::default());
            self.recovery_restore_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn add_tab(
        &mut self,
        tab: Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = tab.entity_id();
        self.register_tab(tab, window, cx);
        self.activate(id, window, cx);
    }

    pub(crate) fn register_tab(
        &mut self,
        tab: Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.register_document(tab, true, window, cx);
    }

    fn register_document(
        &mut self,
        tab: Entity<DocumentView>,
        inherit_fields: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab.read(cx).location.is_none() && !tab.read(cx).dirty {
            let number = self.next_untitled_number(cx);
            match tab.update(cx, |document, cx| document.stage_folio(number, cx)) {
                Ok(()) => {
                    if let Some(root) = tab.read(cx).folio_path() {
                        self.expand_package(&root, cx);
                    }
                }
                Err(error) => self.file_error(&self.recovery_directory(), error, cx),
            }
        }
        let id = tab.entity_id();
        if inherit_fields
            && let Some(root) = tab.read(cx).folio_path()
            && let Some(fields) = self.tabs.entries().iter().find_map(|other| {
                let view = other.read(cx);
                (other.entity_id() != id
                    && view.folio_path().as_ref() == Some(&root)
                    && view.has_unsaved_fields(cx))
                .then(|| view.editor.read(cx).package_fields().cloned())
                .flatten()
            })
        {
            let editor = tab.read(cx).editor.clone();
            if editor.read(cx).package_fields() != Some(&fields) {
                editor.update(cx, |editor, cx| editor.set_package_fields(Some(fields), cx));
            }
        }
        self.reload_tracking_tab(&tab, cx);
        self.share_view(&tab, window, cx);
        self.show_file_review_in(&tab, cx);
        self.link_opened(&tab, window, cx);
        cx.observe(&tab, |workspace, tab, cx| {
            if tab.read(cx).dirty {
                workspace.tabs.keep_changed(tab.entity_id());
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            |workspace, tab, drop: &DroppedFiles, window, cx| {
                workspace.receive_paths(tab.entity_id(), &drop.paths, drop.boundary, window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            |workspace, tab, pasted: &PastedPictures, window, cx| {
                workspace.paste_assets(tab.entity_id(), &pasted.0, window, cx);
            },
        )
        .detach();
        cx.subscribe_in(&tab, window, |workspace, tab, _: &Commented, window, cx| {
            workspace.tell_comments(tab, window, cx);
        })
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            |workspace, tab, _: &ChangedSlides, window, cx| {
                workspace.tell_slides(tab, window, cx);
            },
        )
        .detach();
        cx.subscribe_in(&tab, window, |workspace, _, _: &ShowRemark, window, cx| {
            workspace.show_panel(Panel::Comments, window, cx);
        })
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            move |workspace, _, _: &SeeSheets, window, cx| {
                workspace.link_again(id, window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            move |workspace, _, go: &GoToNumbers, window, cx| {
                workspace.go_to_numbers(id, go, window, cx);
            },
        )
        .detach();
        cx.subscribe_in(&tab, window, |workspace, _, _: &DrewShape, _, cx| {
            workspace.open_ribbon(Ribbon::Shape, cx);
        })
        .detach();
        cx.subscribe_in(&tab, window, |workspace, _, _: &ShowFormat, window, cx| {
            workspace.show_panel(Panel::Format, window, cx);
        })
        .detach();
        cx.subscribe_in(
            &tab.read(cx).editor.clone(),
            window,
            move |workspace, editor, event, window, cx| {
                if let Some(tab) = workspace.tabs.get(id).cloned() {
                    workspace.tell_edit(&tab, event, window, cx);
                }
                if let EditorEvent::LinkedHistory { group, redo } = event {
                    workspace.member_history(id, group, *redo, window, cx);
                } else if matches!(event, EditorEvent::FollowAgain) {
                    workspace.link_again(id, window, cx);
                } else if let &EditorEvent::FieldValuesChanged { whole_folio } = event {
                    if let Some(root) = workspace
                        .tabs
                        .get(id)
                        .and_then(|tab| tab.read(cx).folio_path())
                        && let Some(fields) = editor.read(cx).package_fields().cloned()
                    {
                        for tab in workspace.tabs.entries() {
                            let view = tab.read(cx);
                            if whole_folio
                                && tab.entity_id() != id
                                && view.folio_path().as_ref() == Some(&root)
                                && view.editor.read(cx).package_fields() != Some(&fields)
                            {
                                view.editor.clone().update(cx, |editor, cx| {
                                    editor.set_package_fields(Some(fields.clone()), cx);
                                });
                            }
                        }
                        workspace.follow_fields(&root, &fields, cx);
                        workspace.refresh_folio_projections(&root, cx);
                    }
                } else if workspace.tabs.active_id() == Some(id) {
                    match event {
                        EditorEvent::SelectionChanged
                        | EditorEvent::PointerSelected
                        | EditorEvent::Edited { .. } => {
                            if let Some(tab) = workspace.tabs.get(id).cloned() {
                                let in_comment =
                                    tab.update(cx, |view, cx| view.comment_selection_changed(cx));
                                // The panel makes the page narrower, which would move the text
                                // below a pointer that still selects.
                                if in_comment
                                    && !matches!(event, EditorEvent::Edited { .. })
                                    && !tab.read(cx).editor.read(cx).is_selecting()
                                    && !workspace.panel_visible(Panel::Comments, cx)
                                {
                                    workspace.show_panel(Panel::Comments, window, cx);
                                }
                            }
                            workspace.update_table_ribbon(cx);
                            cx.notify();
                        }
                        EditorEvent::MoveRows(change) => {
                            if let Some(change) = change.borrow_mut().take()
                                && let Some(tab) = workspace.tabs.get(id).cloned()
                            {
                                workspace.apply_numbering_change(tab, change, window, cx);
                            }
                        }
                        EditorEvent::FollowReference { file, label } => {
                            workspace.browse(window, cx, |workspace, window, cx| {
                                workspace.follow_reference(id, file, label, window, cx);
                            });
                        }
                        EditorEvent::FollowContents(entry) => {
                            workspace.follow_contents(id, *entry, window, cx);
                        }
                        EditorEvent::OpenLink(address) => {
                            workspace.open_address(address, cx);
                        }
                        EditorEvent::FollowTerm(offset) => {
                            workspace.go_to_definition(Some(*offset), window, cx);
                        }
                        EditorEvent::OpenFootnote(place) => {
                            if let Some(tab) = workspace.tabs.get(id) {
                                let place = place.clone();
                                tab.update(cx, |view, cx| view.open_footnote(place, window, cx));
                            }
                        }
                        EditorEvent::OpenNumberStart => workspace.open_number_start(window, cx),
                        EditorEvent::OpenPicture => {
                            workspace.show_panel(Panel::Format, window, cx);
                        }
                        EditorEvent::OpenFields(offset) => {
                            workspace.show_fields(Some(*offset), window, cx);
                        }
                        EditorEvent::FollowRecord { from, row } => {
                            workspace.go_to_record(id, from, *row, window, cx);
                        }
                        EditorEvent::PasteAssets(item) => {
                            workspace.paste_assets(id, item, window, cx);
                        }
                        EditorEvent::PasteFolio(paste) => {
                            workspace.paste_folio_text(id, paste, window, cx);
                        }
                        EditorEvent::Jumped { before, after } => {
                            let mode = workspace.tabs.get(id).unwrap().read(cx).mode;
                            workspace.history.record(
                                Some(Visit::Document {
                                    tab: id,
                                    mode,
                                    selections: before.clone(),
                                }),
                                Visit::Document {
                                    tab: id,
                                    mode,
                                    selections: after.clone(),
                                },
                            );
                        }
                        _ => {}
                    }
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            |workspace, tab, _: &DiskProposalOpened, window, cx| {
                if workspace.tabs.active_id() == Some(tab.entity_id()) {
                    workspace.review_task = None;
                    workspace.show_panel(Panel::Review, window, cx);
                    workspace.ribbon = Ribbon::Review;
                    workspace.status = None;
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            |workspace, tab, jump: &OutputJump, window, cx| {
                if workspace.tabs.active_id() == Some(tab.entity_id()) {
                    if let Some(slide) = tab.read(cx).printed_slide(jump.page) {
                        let mode = tab.read(cx).text_mode;
                        workspace.visit_view(tab.entity_id(), mode, window, cx);
                        workspace.show_slide(tab, slide, window, cx);
                        return;
                    }
                    let root = tab.read(cx).folio_path();
                    let mode = tab.read(cx).text_mode;
                    let file = jump.file.as_deref();
                    if let Some((root, file)) = root.as_deref().zip(file)
                        && workspace.known_parts(root).is_some_and(|mut parts| {
                            parts.any(|part| {
                                part.file() == file
                                    && part.kind() != folio_package::PartKind::Document
                            })
                        })
                    {
                        workspace.show_part(root, file, window, cx);
                        return;
                    }
                    let id = match (root, file) {
                        (Some(root), Some(file)) => {
                            workspace.open_folio_document(&root, file, window, cx)
                        }
                        _ => Some(tab.entity_id()),
                    };
                    if let Some(id) = id {
                        let caret = Selection::caret(jump.offset);
                        workspace.jump_to_tab(id, mode, caret, window, cx);
                        workspace.focus_document(window, cx);
                        if let Some(tab) = workspace.tabs.get(id) {
                            tab.update(cx, |tab, _| tab.output.hold());
                        }
                    }
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            |workspace, tab, reference: &FootnoteReference, window, cx| {
                workspace.follow_note_reference(tab, reference, window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &tab,
            window,
            |workspace, _, FootnoteLink(address), _, cx| {
                workspace.open_address(address, cx);
            },
        )
        .detach();
        cx.subscribe(&tab, |workspace, tab, _: &FolioSyntaxChanged, cx| {
            if let Some(root) = tab.read(cx).folio_path() {
                workspace.refresh_folio_projections(&root, cx);
            }
        })
        .detach();
        let root = tab.read(cx).folio_path();
        self.retire_active_editor_accessibility(cx);
        match tab.read(cx).is_contents() {
            true => self.tabs.push_without_tab(tab),
            false => self.tabs.push(tab),
        }
        if let Some(root) = root {
            self.sync_folio_projections(&root, cx);
        }
    }

    pub(crate) fn next_untitled_number(&self, cx: &App) -> usize {
        let untitled = self.stages(cx).filter(|stage| stage.is_untitled());
        let used: HashSet<_> = untitled.map(|stage| stage.number()).collect();
        (1..).find(|number| !used.contains(number)).unwrap()
    }

    /// The open folios that were never saved, once for each of their parts.
    pub(crate) fn stages<'a>(
        &'a self,
        cx: &'a App,
    ) -> impl Iterator<Item = &'a std::sync::Arc<StagedFolio>> {
        let documents = self.tabs.entries().iter();
        documents
            .filter_map(|tab| tab.read(cx).staged_folio.as_ref())
            .chain(self.books.iter().filter_map(|book| book.staged.as_ref()))
    }

    pub(crate) fn check_documents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed_folios = HashSet::new();
        let mut history_changed = false;
        for tab in self.tabs.entries() {
            if tab.update(cx, |document, cx| document.check_disk(window, cx)) {
                let view = tab.read(cx);
                history_changed |= view
                    .path()
                    .is_some_and(|path| self.history_pane.shows(path));
                if let Some(root) = view.folio_path() {
                    changed_folios.insert(root);
                }
            }
        }
        for root in changed_folios {
            self.sync_folio_projections(&root, cx);
        }
        self.check_books(window, cx);
        if history_changed && self.panel_visible(Panel::History, cx) {
            self.refresh_history_pane(window, cx);
        }
        self.refresh_explorer(false, cx);
    }

    pub(crate) fn sync_folio(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        // What was written there is in the views by this.
        self.read_room_file(root, window, cx);
        for tab in self.documents_of(root, cx) {
            if let Err(error) =
                tab.update(cx, |document, cx| document.update_disk(true, window, cx))
            {
                self.file_error(root, error, cx);
            }
            self.refresh_properties(tab.entity_id(), cx);
        }
        if let Some(id) = self.book_at(root).map(OpenBook::id) {
            self.read_book(id, false, window, cx);
        }
        self.sync_folio_projections(root, cx);
    }

    pub(crate) fn start_watching(&self, window: &Window, cx: &mut Context<Self>) {
        SettingsFile::watch(self.settings_path(), cx);
        cx.spawn_in(window, async move |entity, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let updated = cx.update(|window, cx| {
                    entity.update(cx, |workspace, cx| {
                        if window.is_window_active() {
                            workspace.check_documents(window, cx);
                        }
                    })
                });
                if !matches!(updated, Ok(Ok(()))) {
                    break;
                }
            }
        })
        .detach();
        let keymap_path = self.keymap_path();
        cx.spawn_in(window, async move |entity, cx| {
            let mut last_keymap = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(650))
                    .await;
                let keymap_path = keymap_path.clone();
                let keymap = cx
                    .background_executor()
                    .spawn(async move { read_optional(&keymap_path).map_err(|e| e.to_string()) })
                    .await;
                let updated = cx.update(|_, cx| {
                    entity.update(cx, |workspace, cx| {
                        if last_keymap.as_ref() != Some(&keymap) {
                            workspace.reload_keymap(&keymap, cx);
                            last_keymap = Some(keymap);
                        }
                    })
                });
                if !matches!(updated, Ok(Ok(()))) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn watch_for_update(
        &self,
        installation: Installation,
        window: &Window,
        cx: &Context<Self>,
    ) {
        shell::restart::watch(installation, window, cx, |workspace, update, cx| {
            if workspace.update != update {
                workspace.update = update;
                cx.notify();
            }
        });
    }

    /// Show the released app's own updates (`shell::updates`).
    pub(crate) fn watch_releases(&self, window: &mut Window, cx: &mut Context<Self>) {
        updates::watch(window, cx);
        if let Some(status) = updates::status(cx) {
            updates::show(&status, |workspace: &mut Self| &mut workspace.status, cx);
        }
    }

    fn check_for_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.update_ready(cx) {
            self.restart_to_update(window, cx);
        } else if updates::status(cx).is_some() {
            updates::check(cx);
        } else {
            self.status = Some(tr("update-not-released"));
        }
    }

    fn reload_keymap(&mut self, snapshot: &Result<Option<String>, String>, cx: &mut Context<Self>) {
        let keys = snapshot
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|text| self.keymaps.reload(text.as_deref(), cx));
        match keys {
            Ok(()) => {
                #[cfg(target_os = "macos")]
                commands::install_menus(cx);
            }
            Err(error) => self.config_error("keymap-load-error", error, cx),
        }
    }

    fn config_error(&mut self, key: &str, error: String, cx: &mut Context<Self>) {
        let mut args = FluentArgs::new();
        args.set("error", error);
        self.status = Some(tr_args(key, &args));
        cx.notify();
    }

    pub(crate) fn change_settings(
        &mut self,
        change: impl FnOnce(&mut Settings),
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let path = self.settings_path();
        match SettingsFile::change(&path, change, window, cx) {
            Ok(()) => {
                self.status = None;
                cx.notify();
            }
            Err(error) => self.file_error(&path, error, cx),
        }
    }

    pub(crate) fn keymap_path(&self) -> PathBuf {
        self.directory.join("keymap.json")
    }

    pub(crate) fn settings_path(&self) -> PathBuf {
        self.directory.join("settings.json")
    }

    pub(crate) fn shows_plain_text(&self, cx: &App) -> bool {
        self.tabs
            .active()
            .is_some_and(|tab| tab.read(cx).mode == Mode::PlainText)
    }

    pub(crate) fn file_error(
        &mut self,
        path: &Path,
        error: std::io::Error,
        cx: &mut Context<Self>,
    ) {
        let message = crate::diagnostics::file_diagnostic(&error);
        if error.get_ref().is_some() {
            statistics::count(&["failed", "file", message.key]);
        } else {
            statistics::count_error("file", error.kind());
        }
        self.file_error_detail(path, message.render(), cx);
    }

    pub(crate) fn file_error_detail(
        &mut self,
        path: &Path,
        detail: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.status = Some(crate::diagnostics::file_error(path, detail));
        cx.notify();
    }

    pub(crate) fn note_recent(&mut self, path: PathBuf, folder: bool, cx: &mut Context<Self>) {
        if crate::file_review::is_working_copy(&path) {
            return;
        }
        let profile = self.directory.join("recent.json");
        match Recent::record(path, folder, cx) {
            Ok(Some(result)) => {
                cx.spawn(async move |workspace, cx| {
                    if let Some(Err(error)) = result.await {
                        let _ = workspace.update(cx, |workspace, cx| {
                            workspace.file_error(&profile, error, cx);
                        });
                    }
                })
                .detach();
            }
            Ok(None) => {}
            Err(error) => self.file_error(&profile, error, cx),
        }
    }

    pub(crate) fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(link) = path.to_str().filter(|path| path.starts_with("folio:")) {
            return self.open_url(link, window, cx);
        }
        let path = match dunce::canonicalize(&path) {
            Ok(path) => path,
            Err(error) => return self.file_error(&path, error, cx),
        };
        let before: Vec<_> = self.tabs.order().collect();
        if crate::file_review::is_request(&path) && path.is_file() {
            self.open_request(&path, window, cx);
        } else if path.is_file() && is_package(&path) {
            if !self.ask_synckhub(&path, window, cx) {
                self.open_folio(path, window, cx);
            }
            return;
        } else if sheet_view::is_sheet_file(&path) && path.is_file() {
            self.open_sheet_file(&path, window, cx);
        } else if let Some(location) = Location::from_path(path.clone()) {
            self.open_document(location, window, cx);
        } else if (crate::file_commands::is_word_path(&path)
            || crate::file_commands::is_powerpoint_path(&path))
            && path.is_file()
        {
            self.open_office_path(path, window, cx);
        } else if crate::documents::is_document_file(&path) && path.is_file() {
            self.stage_folio(path, StagedFolio::from_document, window, cx);
        } else if path.to_str().is_some_and(crate::documents::is_slides) && path.is_file() {
            self.stage_folio(path, StagedFolio::from_slides, window, cx);
        } else if path.is_dir() {
            match FileTree::new(path.clone()) {
                Ok(tree) => {
                    self.tree = Some(tree);
                    self.clear_session_folder_notice();
                    self.explorer.clear_selection();
                    self.show_explorer(window, cx);
                    self.note_recent(path, true, cx);
                    self.search_files(window, cx);
                    cx.notify();
                }
                Err(error) => self.file_error(&path, error, cx),
            }
        } else {
            self.status = Some(tr("unsupported-path"));
            cx.notify();
        }
        self.peek_at_new(&before);
    }

    /// Opens the file of a folio that is on this computer.
    pub(crate) fn open_folio(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before: Vec<_> = self.tabs.order().collect();
        let started = Instant::now();
        self.enter_room_of(&path, window, cx);
        if self.show_folio(&path, window, cx) {
            count_file("open", &path, started);
            if self.file_review(&path).is_none() {
                self.note_recent(path, false, cx);
            }
        }
        self.peek_at_new(&before);
    }

    pub(crate) fn open_document(
        &mut self,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recent = (!matches!(location, Location::FolioDocument { .. }))
            .then(|| location.path().to_owned());
        let started = Instant::now();
        if let Some(id) = self.load_document(location, window, cx) {
            self.activate(id, window, cx);
            if let Some(path) = recent {
                count_file("open", &path, started);
                self.note_recent(path, false, cx);
            }
        }
    }

    pub(crate) fn load_document(
        &mut self,
        location: Location,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let path = location.path().to_owned();
        if let Some(id) = self.open_location(&location, cx) {
            return Some(id);
        }
        self.enter_room_of(&path, window, cx);
        match DocumentView::open(location, &self.recovery_directory(), window, cx) {
            Ok(tab) => {
                let id = tab.entity_id();
                self.register_open_document(tab, window, cx);
                Some(id)
            }
            Err(error) => {
                self.open_failed(&path, error, window, cx);
                None
            }
        }
    }

    pub(crate) fn open_tab_at(&self, path: &Path, cx: &App) -> Option<EntityId> {
        self.tabs
            .entries()
            .iter()
            .find(|tab| {
                tab.read(cx)
                    .location
                    .as_ref()
                    .is_some_and(|location| location.path() == path)
            })
            .map(Entity::entity_id)
    }

    pub(crate) fn open_location(&self, location: &Location, cx: &App) -> Option<EntityId> {
        self.tabs
            .entries()
            .iter()
            .find(|tab| tab.read(cx).location.as_ref() == Some(location))
            .map(Entity::entity_id)
    }

    /// Drop the active document's printed pages, or hand them to the next
    /// document where it is part of the same folio and shows them too.
    fn leave_output(&self, next: Option<&Entity<DocumentView>>, window: &mut Window, cx: &mut App) {
        if let Some(book) = self.active_book() {
            book.output.update(cx, |output, _| output.clear(window));
        }
        let Some(tab) = self.tabs.active().filter(|&tab| next != Some(tab)) else {
            return;
        };
        let root = tab.read(cx).folio_path();
        let was_document = tab.read(cx).is_document();
        let mut output = tab.update(cx, |document, _| std::mem::take(&mut document.output));
        match next.map(|next| (next, next.read(cx))) {
            Some((next, document))
                if root.is_some()
                    && was_document
                    && document.is_document()
                    && document.folio_path() == root
                    && document.output_place(cx).is_some() =>
            {
                next.update(cx, |document, _| document.output = output.handed_over())
            }
            _ => output.clear(window),
        }
    }

    /// Lay the active output out again when another document of its folio
    /// changed, or for a change to the folio itself.
    pub(crate) fn refresh_output(&self, folio_changed: bool, cx: &mut App) {
        if let Some(book) = self.active_book().filter(|_| folio_changed) {
            book.output.update(cx, |output, cx| output.refresh(cx));
        }
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let view = tab.read(cx);
        if view.output_place(cx).is_none() {
            return;
        }
        let mut output = self.output_sources(view, cx);
        if let Some(file) = view.document_file() {
            output.open.remove(&file);
            output.open_slides.remove(&file);
        }
        let is_same = view.output_sources.open == output.open
            && view.output_sources.open_slides == output.open_slides;
        if folio_changed || !is_same {
            tab.update(cx, |document, cx| {
                document.output_sources = output;
                document.output.refresh();
                cx.notify();
            });
        }
    }

    fn retire_active_editor_accessibility(&self, cx: &mut App) {
        if let Some(tab) = self.tabs.active() {
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| editor.retire_accessibility(cx));
        }
    }

    pub(crate) fn activate(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_unavailable(id) {
            if let Some(previous) = self.tabs.active_id() {
                self.commit_tab_draft(previous, window, cx);
            }
            self.leave_output(None, window, cx);
            self.retire_active_editor_accessibility(cx);
            self.tabs.activate(TabId::Document(id));
            self.focus_document(window, cx);
            self.explorer.clear_selection();
            self.status = None;
            cx.notify();
            return;
        }
        if let Some(tab) = self.tabs.get(id) {
            let mode = tab.read(cx).mode;
            self.visit_view(id, mode, window, cx);
        }
    }

    pub(crate) fn activate_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        match tab {
            TabId::Document(id) => self.activate(id, window, cx),
            TabId::Sheet(id, sheet) => self.show_sheet(id, sheet, window, cx),
            _ => self.bring_to_front(tab, window, cx),
        }
    }

    /// Shows a tab that is not a document.
    pub(crate) fn bring_to_front(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.active_tab() != Some(tab) {
            if let Some(id) = self.tabs.active_id() {
                self.commit_tab_draft(id, window, cx);
            }
            self.leave_output(None, window, cx);
            self.retire_active_editor_accessibility(cx);
            if matches!(tab, TabId::Fields(_)) {
                self.auxiliary_ribbon = Ribbon::Fields;
            }
        }
        if self.tabs.activate(tab) {
            // The documents may show more of the sheets by now.
            if let TabId::Sheet(book, _) = tab {
                self.follow_links(book, window, cx);
            }
            if !self
                .ribbon_tabs(cx)
                .iter()
                .any(|&(ribbon, _)| ribbon == self.auxiliary_ribbon)
            {
                self.auxiliary_ribbon = Ribbon::File;
            }
            self.focus_document(window, cx);
            self.explorer.clear_selection();
            self.status = None;
            cx.notify();
        }
    }

    pub(crate) fn active_visit(&self, cx: &App) -> Option<Visit> {
        match self.active_view() {
            Some(view) => Some(Visit::of_sheet(view, cx)),
            None => self.tabs.active().map(|tab| Visit::current(tab, cx)),
        }
    }

    fn visit_view(
        &mut self,
        id: EntityId,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.active_visit(cx);
        if let Some(tab) = self.show_view(id, mode, window, cx) {
            self.history.record(before, Visit::current(&tab, cx));
        }
    }

    fn show_view(
        &mut self,
        id: EntityId,
        mode: Mode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<DocumentView>> {
        let tab = self.tabs.get(id)?.clone();
        if tab.read(cx).is_contents() {
            match self.tabs.first_of(id) {
                Some(tab) => self.bring_to_front(tab, window, cx),
                None => self.show_fields_in(id, None, window, cx),
            }
            return Some(tab);
        }
        let mode = if tab.read(cx).is_plain_file() {
            Mode::PlainText
        } else {
            mode
        };
        if let Some(previous) = self.tabs.active_id() {
            self.commit_tab_draft(previous, window, cx);
        }
        let entered = self.tabs.active_tab() != Some(TabId::Document(id));
        if entered || mode != tab.read(cx).mode {
            self.retire_active_editor_accessibility(cx);
        }
        let changed = tab.update(cx, |document, cx| {
            if document.mode != mode {
                document.finish_writing(window, cx);
            }
            std::mem::replace(&mut document.mode, mode) != mode
        });
        self.leave_output(Some(&tab), window, cx);
        self.tabs.activate(TabId::Document(id));
        self.auxiliary_ribbon = Ribbon::File;
        tab.update(cx, |document, cx| {
            if document.output_place(cx).is_none() {
                document.output.clear(window);
            }
            if mode != Mode::Output {
                document.text_mode = mode;
                document.configure_editor(cx);
            }
            if changed {
                document.search(false, window, cx);
            }
            cx.notify();
        });
        self.refresh_output(entered, cx);
        self.focus_document(window, cx);
        self.explorer.clear_selection();
        self.status = None;
        self.refresh_explorer(false, cx);
        cx.notify();
        Some(tab)
    }

    /// The document in front, unless something else of it is, such as its
    /// fields.
    pub(crate) fn document_tab(&self) -> Option<&Entity<DocumentView>> {
        self.tabs
            .active()
            .filter(|_| !self.tabs.showing_auxiliary())
    }

    /// Show the output beside the text, or close it wherever it is.
    fn toggle_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(book) = self.active_book() {
            let output = book.output.clone();
            let open = output.read(cx).place(cx).is_none();
            self.change_settings(|settings| settings.output.open = open, window, cx);
            output.update(cx, |output, _| {
                output.fills = false;
                if !open {
                    output.clear(window);
                }
            });
            return self.focus_document(window, cx);
        }
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let view = tab.read(cx);
        let (id, mode) = (tab.entity_id(), view.text_mode);
        let open = view.output_place(cx).is_none();
        self.change_settings(|settings| settings.output.open = open, window, cx);
        self.visit_view(id, mode, window, cx);
    }

    pub(crate) fn jump_to_tab(
        &mut self,
        id: EntityId,
        mode: Mode,
        selection: Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.active_visit(cx);
        let tab = if self.tabs.active_tab() == Some(TabId::Document(id))
            && matches!(&before, Some(Visit::Document { mode: now, .. }) if *now == mode)
        {
            self.tabs.get(id).cloned()
        } else {
            self.show_view(id, mode, window, cx)
        };
        if let Some(tab) = tab {
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![selection], window, cx)
            });
            self.history.record(before, Visit::current(&tab, cx));
        }
    }

    fn navigate(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.history.retain(
            |visit| !matches!(visit, Visit::Left { location, .. } if !location.path().exists()),
        );
        let Some(visit) = self
            .active_visit(cx)
            .and_then(|current| self.history.navigate(forward, current))
        else {
            return;
        };
        match &visit {
            Visit::Document {
                tab,
                mode,
                selections,
            } => {
                if let Some(tab) = self.show_view(*tab, *mode, window, cx) {
                    let editor = tab.read(cx).editor.clone();
                    editor.update(cx, |editor, cx| {
                        editor.restore_selections(selections, window, cx)
                    });
                }
            }
            Visit::Sheet { .. } => self.return_to_sheet(&visit, window, cx),
            Visit::Left { .. } => self.return_to_left(&visit, window, cx),
        }
    }

    pub(crate) fn can_navigate(&self, forward: bool) -> bool {
        let shown = self.tabs.active().is_some() || self.tabs.active_sheet().is_some();
        shown && self.history.can_navigate(forward)
    }

    pub(crate) fn reveal(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let result = (|| {
            if self
                .tree
                .as_ref()
                .is_none_or(|tree| !path.starts_with(&tree.root))
            {
                let root = if path.is_dir() {
                    &path
                } else {
                    path.parent().unwrap_or(&path)
                };
                self.tree = Some(FileTree::new(root.to_owned())?);
                self.clear_session_folder_notice();
            }
            let tree = self.tree.as_mut().expect("workspace root");
            tree.reveal(&path)
        })();
        match result {
            Ok(()) => self.reveal_explorer_path(path, window, cx),
            Err(error) => self.file_error(&path, error, cx),
        }
    }

    pub(crate) fn toggle_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(tree) = self.tree.as_mut()
            && let Err(error) = tree.toggle(path)
        {
            self.file_error(path, error, cx);
        }
        cx.notify();
    }

    pub(crate) fn forget_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(book) = self.book(id) {
            // The documents have what the folio has, not what is thrown away.
            if book.staged.is_none() && book.is_dirty(cx) {
                self.discard_sheet_changes(id, window, cx);
            }
            if self.is_on_slides(id, cx) {
                return self.close_sheets(id, window, cx);
            }
            return self.forget_book(id, window, cx);
        }
        self.follow_topics(cx);
        let was_active = self.tabs.active_tab().and_then(TabId::document) == Some(id);
        let Some(tab) = self.tabs.remove(id) else {
            return;
        };
        self.forget_session_tab(id);
        let cleanup = tab.update(cx, |document, _| {
            document.output.clear(window);
            document.clear_recovery()
        });
        if let Some(root) = tab.read(cx).folio_path() {
            self.sync_folio_projections(&root, cx);
            // It could be the last that showed the sheets, or printed them.
            if let Some(book) = self.book_at(&root).map(OpenBook::id) {
                self.forget_unshown_book(book, window, cx);
            }
        }
        self.history.remove(Some(TabId::Document(id)));
        if was_active && let Some(active) = self.active_visit(cx) {
            match &active {
                Visit::Document { tab, mode, .. } => {
                    self.show_view(*tab, *mode, window, cx);
                }
                _ => self.return_to_sheet(&active, window, cx),
            }
            self.history.record(Some(active.clone()), active);
        } else {
            self.focus_document(window, cx);
        }
        self.status = None;
        if let Err(error) = cleanup {
            self.file_error(&self.recovery_directory(), error, cx);
        }
        cx.notify();
    }

    pub(crate) fn close_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close(CloseTarget::Tab(id), window, cx);
    }

    pub(crate) fn close_explorer_root(
        &mut self,
        root: PathBuf,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing || (folder && self.tree.as_ref().is_none_or(|tree| tree.root != root)) {
            return;
        }
        let mut title = path_name(&root);
        let tabs = self
            .tabs
            .entries()
            .iter()
            .filter_map(|tab| {
                let view = tab.read(cx);
                let folio = view.folio_path();
                if folder {
                    if view.staged_folio.is_some()
                        || !folio.as_deref().or_else(|| view.path())?.starts_with(&root)
                    {
                        return None;
                    }
                } else {
                    if folio.as_deref() != Some(&root) {
                        return None;
                    }
                    if let Some(stage) = &view.staged_folio {
                        title = stage.name();
                    }
                }
                Some(tab.entity_id())
            })
            .collect::<Vec<_>>();
        let books = self.books.iter().filter(|book| match folder {
            true => book.staged.is_none() && book.root().starts_with(&root),
            false => book.root() == root,
        });
        let books: Vec<_> = books.map(OpenBook::id).collect();
        if !folder && let Some(book) = self.book_at(&root).filter(|book| book.staged.is_some()) {
            title = book.name();
        }
        let tabs = tabs.into_iter().chain(books).collect();
        self.commit_root_rename(&root, folder, window, cx);
        self.request_close(
            CloseTarget::Group(CloseGroup {
                root,
                folder,
                title,
                tabs,
            }),
            window,
            cx,
        );
    }

    fn forget_group(&mut self, group: CloseGroup, window: &mut Window, cx: &mut Context<Self>) {
        if !group.folder {
            self.forget_explorer_folio(&group.root);
        }
        for id in group.tabs {
            if let Some(root) = self.root_of(id, cx) {
                self.forget_explorer_folio(&root);
            }
            self.forget_tab(id, window, cx);
        }
        self.explorer.clear_selection();
        if group.folder
            && self
                .tree
                .as_ref()
                .is_some_and(|tree| tree.root == group.root)
        {
            self.tree = None;
            self.search_files(window, cx);
        }
        cx.notify();
    }

    fn save_group(&mut self, group: CloseGroup, window: &mut Window, cx: &mut Context<Self>) {
        for &id in &group.tabs {
            if let Some(book) = self.book(id) {
                if !book.is_unsaved(cx) {
                    continue;
                }
                if book.staged.is_some() {
                    self.save(id, false, Some(CloseTarget::Group(group)), window, cx);
                    return;
                }
                if !self.save_book(id, window, cx) {
                    return;
                }
                continue;
            }
            let Some(view) = self.tabs.get(id).map(|tab| tab.read(cx)) else {
                continue;
            };
            if !view.dirty && !view.has_unsaved_folio_changes() {
                continue;
            }
            if view.staged_folio.is_some() || view.location.is_none() {
                self.save(id, false, Some(CloseTarget::Group(group)), window, cx);
                return;
            }
            if !self.finish_save(id, None, None, window, cx) {
                return;
            }
        }
        self.forget_group(group, window, cx);
    }

    /// A newer version waits: a release, or a build installed over this one.
    pub(crate) fn update_ready(&self, cx: &App) -> bool {
        self.update.is_some() || updates::ready(cx)
    }

    pub(crate) fn restart_to_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.update_ready(cx) {
            self.request_close(CloseTarget::Restart, window, cx);
        }
    }

    fn restart_after_close(&mut self, cx: &mut Context<Self>) {
        if updates::ready(cx) {
            // Deferred: installing ends the app, and this window is in use.
            cx.defer(updates::install);
            return;
        }
        // Consume the notice before handing off so repeated clicks cannot queue another launch.
        let Some(update) = self.update.take().filter(Update::still_installed) else {
            self.go_on(cx);
            self.status = Some(tr("update-unavailable"));
            cx.notify();
            return;
        };
        cx.notify();
        #[cfg(test)]
        if let Some(mock) = self.restart_mock.take() {
            mock();
            cx.quit();
            return;
        }
        #[cfg(target_os = "macos")]
        match crate::restart::relaunch(&update.path) {
            Ok(()) => cx.quit(),
            Err(error) => {
                self.go_on(cx);
                self.file_error(&update.path, error, cx);
                self.update = Some(update);
            }
        }
        #[cfg(target_os = "windows")]
        {
            cx.set_restart_path(update.path);
            cx.restart();
        }
    }

    pub(crate) fn close_view_tab(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match tab {
            TabId::Document(id) => self.close_tab(id, window, cx),
            TabId::Sheet(id, sheet) => self.close_sheet(id, sheet, window, cx),
            _ => {
                let active = self.tabs.active_tab() == Some(tab);
                let id = tab.document().expect("it belongs to a document");
                if self.tabs.is_last_of(tab).is_some() {
                    return self.close_tab(id, window, cx);
                }
                self.commit_tab_draft(id, window, cx);
                self.tabs.close_auxiliary(tab);
                if active {
                    self.activate(id, window, cx);
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn attach_window_close(window: &Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |workspace, cx| {
                workspace.request_close(CloseTarget::Window, window, cx);
            })
            .ok();
            false
        });
    }

    pub(crate) fn commit_tab_draft(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(view) = self.book(id).map(|book| book.view.clone()) {
            view.update(cx, |view, cx| {
                if view.is_typing() && !view.commit(window, cx) {
                    view.cancel_typing(window, cx);
                }
                view.take_plain(cx);
            });
            return false;
        }
        let fields = self.commit_fields_draft(id, window, cx);
        let properties = self.commit_properties_draft(id, window, cx);
        let composed = self.tabs.get(id).is_some_and(|tab| {
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| editor.finish_composition(window, cx))
        });
        fields || properties || composed
    }

    /// Quits once every unsaved document is saved or given up.
    pub(crate) fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close(CloseTarget::Quit, window, cx);
    }

    /// Whether the system can end the app now. If not, asks about what is not
    /// saved, and then quits.
    #[cfg(target_os = "macos")]
    pub(crate) fn may_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let target = CloseTarget::Quit;
        if !self.closing && !self.commit_drafts(&target, window, cx) {
            self.keep_file_reviews(window, cx);
            if self.unsaved_for(&target, cx).is_none() && self.may_leave_rooms(window, cx) {
                return self.wind_up(End::Quit, cx);
            }
        }
        window.activate_window();
        // Let the edit event of a draft update what is not saved.
        cx.defer_in(window, Self::quit);
        false
    }

    /// Writes what is still written in a field or a cell into its document.
    fn commit_drafts(
        &mut self,
        target: &CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match target {
            CloseTarget::Group(group) => {
                let mut committed = false;
                for &id in &group.tabs {
                    committed |= self.commit_tab_draft(id, window, cx);
                }
                committed
            }
            CloseTarget::Tab(id) => self.commit_tab_draft(*id, window, cx),
            _ => {
                let books: Vec<_> = self.books.iter().map(OpenBook::id).collect();
                for id in books {
                    self.commit_tab_draft(id, window, cx);
                }
                self.tabs
                    .active_id()
                    .is_some_and(|id| self.commit_tab_draft(id, window, cx))
            }
        }
    }

    /// Whether something else of its folio is open.
    fn has_others(&self, id: EntityId, cx: &App) -> bool {
        let root = self.root_of(id, cx);
        // Sheets without a tab go with the last one that shows them.
        let stays = |part| {
            self.book(part)
                .is_none_or(|book| book.is_dirty(cx) || self.tabs.sheets_of(part).next().is_some())
        };
        let mut others = self.parts().filter(|other| *other != id && stays(*other));
        root.is_some() && others.any(|other| self.root_of(other, cx) == root)
    }

    /// Whether it is the last that is open of a folio from a template or an Office file,
    /// which is nowhere yet.
    pub(crate) fn is_last_of_new(&self, id: EntityId, cx: &App) -> bool {
        let stage = self.stage_and_source(id, cx).and_then(|(stage, _)| stage);
        stage.is_some_and(|stage| stage.template_directory().is_some()) && !self.has_others(id, cx)
    }

    /// The first of what closes that has something to lose.
    pub(crate) fn unsaved_for(&self, target: &CloseTarget, cx: &App) -> Option<EntityId> {
        let dirty = |id: &EntityId| {
            let (dirty, unsaved) = match (self.tabs.get(*id), self.book(*id)) {
                (Some(tab), _) => {
                    let view = tab.read(cx);
                    (view.dirty, view.has_unsaved_folio_changes())
                }
                (_, Some(book)) => (book.is_dirty(cx), book.is_unsaved(cx)),
                _ => return false,
            };
            dirty
                || unsaved
                    && !self.is_as_opened(*id, cx)
                    // A folio that is nowhere yet is asked about with its last part.
                    && (!matches!(target, CloseTarget::Tab(_)) || !self.has_others(*id, cx))
        };
        match target {
            CloseTarget::Tab(id) => Some(*id).filter(dirty),
            CloseTarget::Group(group) => group.tabs.iter().copied().find(dirty),
            _ => self.parts().find(dirty),
        }
    }

    /// Whether it is of a folio that has nothing but what is in the file that it
    /// was made of.
    fn is_as_opened(&self, id: EntityId, cx: &App) -> bool {
        let stage = self.stage_and_source(id, cx).and_then(|(stage, _)| stage);
        stage.is_some_and(|stage| stage.is_as_opened())
    }

    /// The last things before the app ends with everything saved.
    fn wind_up(&mut self, end: End, cx: &mut Context<Self>) -> bool {
        self.leaving = None;
        let documents = self.tabs.entries().iter();
        let cleared = documents
            .map(|tab| tab.update(cx, |document, _| document.clear_recovery()))
            .chain(self.books.iter_mut().map(OpenBook::clear_draft))
            .collect::<std::io::Result<()>>()
            .and_then(|()| self.keep_rooms())
            .and_then(|()| self.end_session(end, cx));
        if let Err(error) = cleared {
            self.file_error(&self.recovery_directory(), error, cx);
            return false;
        }
        true
    }

    fn wait_for_rooms(&mut self, target: CloseTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.closing = true;
        self.status = Some(tr("room-saving"));
        cx.notify();
        cx.spawn_in(window, async move |workspace, cx| {
            loop {
                let pause = Duration::from_millis(50);
                cx.background_executor().timer(pause).await;
                let may = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.may_leave_rooms(window, cx)
                });
                match may {
                    Ok(false) => {}
                    Ok(true) => break,
                    Err(_) => return,
                }
            }
            let closes = workspace.update_in(cx, |workspace, window, cx| {
                (workspace.closing, workspace.status) = (false, None);
                workspace.request_close(target, window, cx);
            });
            closes.ok();
        })
        .detach();
    }

    fn request_close(&mut self, target: CloseTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        if self.commit_drafts(&target, window, cx) {
            // Let the edit event update the tab's dirty state before closing.
            cx.defer_in(window, move |workspace, window, cx| {
                workspace.request_close(target, window, cx)
            });
            return;
        }
        self.keep_file_reviews(window, cx);
        let Some(id) = self.unsaved_for(&target, cx) else {
            match target {
                CloseTarget::Tab(id) => self.forget_tab(id, window, cx),
                CloseTarget::Group(group) => self.forget_group(group, window, cx),
                CloseTarget::Window | CloseTarget::Quit | CloseTarget::Restart => {
                    if !self.may_leave_rooms(window, cx) {
                        return self.wait_for_rooms(target, window, cx);
                    }
                    let end = match target {
                        CloseTarget::Restart => End::Restart,
                        _ => End::Quit,
                    };
                    if end == End::Quit {
                        // Their file is still there, and they are nowhere else.
                        let parts = self.parts();
                        let read: Vec<_> =
                            parts.filter(|part| self.is_as_opened(*part, cx)).collect();
                        for part in read {
                            self.forget_tab(part, window, cx);
                        }
                    }
                    if !self.wind_up(end, cx) {
                        return;
                    }
                    match target {
                        CloseTarget::Window => window.remove_window(),
                        CloseTarget::Quit => cx.quit(),
                        CloseTarget::Restart => self.restart_after_close(cx),
                        CloseTarget::Tab(_) | CloseTarget::Group(_) => unreachable!(),
                    }
                }
            }
            return;
        };
        let mut args = FluentArgs::new();
        let title = match &target {
            CloseTarget::Group(group) => group.title.clone(),
            _ => match self.book(id) {
                Some(book) => book.name(),
                None => self.view_tab_title(TabId::Document(id), cx),
            },
        };
        args.set("title", title.to_string());
        self.closing = true;
        let prompt = window.prompt(
            PromptLevel::Warning,
            &tr_args("close-dirty", &args),
            Some(&tr("close-dirty-detail")),
            &[
                PromptButton::ok(tr("save")),
                PromptButton::new(tr("discard")),
                PromptButton::cancel(tr("cancel")),
            ],
            cx,
        );
        window
            .spawn(cx, {
                let entity = cx.entity().downgrade();
                async move |cx| {
                    let answer = prompt.await.ok();
                    cx.update(|window, cx| {
                        entity
                            .update(cx, |workspace, cx| {
                                workspace.closing = false;
                                match (answer, target) {
                                    (Some(0), CloseTarget::Group(group)) => {
                                        workspace.save_group(group, window, cx);
                                    }
                                    (Some(1), CloseTarget::Group(group)) => {
                                        workspace.forget_group(group, window, cx);
                                    }
                                    (Some(0), target) => {
                                        workspace.save(id, false, Some(target), window, cx)
                                    }
                                    (Some(1), target) => {
                                        // A new folio goes with all its parts.
                                        let staged = workspace.is_new_folio(id, cx);
                                        if staged && !matches!(target, CloseTarget::Tab(_)) {
                                            let root = workspace.root_of(id, cx);
                                            let siblings: Vec<_> = workspace
                                                .parts()
                                                .filter(|part| *part != id)
                                                .filter(|part| workspace.root_of(*part, cx) == root)
                                                .collect();
                                            for sibling in siblings {
                                                workspace.forget_tab(sibling, window, cx);
                                            }
                                        }
                                        workspace.discard_for_close(id, target, window, cx);
                                    }
                                    _ => {}
                                }
                            })
                            .ok();
                    })
                    .ok();
                }
            })
            .detach();
    }

    pub(crate) fn finish_close(
        &mut self,
        id: EntityId,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let CloseTarget::Group(group) = target {
            self.save_group(group, window, cx);
            return;
        }
        if matches!(target, CloseTarget::Tab(_)) {
            self.forget_tab(id, window, cx);
        } else {
            self.request_close(target, window, cx);
        }
    }

    fn discard_for_close(
        &mut self,
        id: EntityId,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(target, CloseTarget::Tab(_)) {
            self.finish_close(id, target, window, cx);
            return;
        }
        if self.book(id).is_some_and(|book| book.staged.is_none()) {
            self.discard_sheet_changes(id, window, cx);
            // A folio that cannot be read has nothing to go back to.
            if self.book(id).is_some_and(|book| book.is_dirty(cx)) {
                self.forget_book(id, window, cx);
            }
        } else if let Some(view) = self.tabs.get(id).map(|tab| tab.read(cx))
            && view.staged_folio.is_none()
            && let Some(location) = view.location.clone()
        {
            self.discard_document_changes(id, location, window, cx);
        } else {
            self.forget_tab(id, window, cx);
        }
        self.request_close(target, window, cx);
    }

    /// The folio that is nowhere yet, or else the file that it is saved in.
    pub(crate) fn stage_and_source(
        &self,
        id: EntityId,
        cx: &App,
    ) -> Option<(Option<Arc<StagedFolio>>, Option<PathBuf>)> {
        let (stage, source) = if let Some(tab) = self.tabs.get(id) {
            let view = tab.read(cx);
            let path = view.folio_path();
            (
                view.staged_folio.clone(),
                path.or_else(|| view.path().map(Path::to_owned)),
            )
        } else {
            let book = self.book(id)?;
            (book.staged.clone(), Some(book.root().to_owned()))
        };
        let source = source.filter(|_| stage.is_none());
        Some((stage, source))
    }

    pub(crate) fn save(
        &mut self,
        id: EntityId,
        save_as: bool,
        close: Option<CloseTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_document_rename(window, cx);
        if self.commit_tab_draft(id, window, cx) {
            cx.defer_in(window, move |workspace, window, cx| {
                workspace.save(id, save_as, close, window, cx)
            });
            return;
        }
        let Some((stage, source)) = self.stage_and_source(id, cx) else {
            return;
        };
        if !save_as && source.is_some() {
            // Saving is of the whole folio. Closing a part is about that part.
            if close.is_some() {
                self.finish_save(id, None, close, window, cx);
            } else {
                self.save_parts(id, window, cx);
            }
            return;
        }
        let folio = self
            .root_of(id, cx)
            .filter(|root| crate::documents::is_package(root));
        match folio {
            // What was made of a file goes beside it first.
            Some(root)
                if crate::synckhub::is_installed(cx)
                    && (save_as || stage.is_none_or(|stage| stage.source_folder().is_none())) =>
            {
                self.save_in_synckhub(id, &root, close, window, cx);
            }
            _ => self.save_on_computer(id, close, window, cx),
        }
    }

    /// Saves in a place that the window of the system asks for.
    pub(crate) fn save_on_computer(
        &mut self,
        id: EntityId,
        close: Option<CloseTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((stage, source)) = self.stage_and_source(id, cx) else {
            return;
        };
        let is_plain_file = self
            .tabs
            .get(id)
            .is_some_and(|tab| tab.read(cx).is_plain_file());
        self.closing = true;
        let directory = source
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| stage.as_ref()?.source_folder())
            .map(Path::to_owned)
            .unwrap_or_else(|| {
                document_dialog_directory(self.tree.as_ref().map(|tree| tree.root.as_path()))
            });
        let filename = source
            .as_deref()
            .map(path_name)
            .or_else(|| stage.as_ref().map(|stage| stage.filename()))
            .unwrap_or_else(|| tr("untitled-filename"));
        let extension = if is_plain_file {
            if source
                .as_deref()
                .and_then(Path::extension)
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                "md"
            } else {
                "txt"
            }
        } else {
            "folio"
        };
        let path = crate::file_commands::choose_destination(
            window,
            cx,
            &directory,
            Some(&filename),
            extension,
        );
        window
            .spawn(cx, {
                let entity = cx.entity().downgrade();
                async move |cx| {
                    let result = path.await;
                    cx.update(|window, cx| {
                        entity
                            .update(cx, |workspace, cx| {
                                workspace.closing = false;
                                match result {
                                    Ok(Some(path)) => {
                                        // Resolve an existing target or its parent before checking open tabs.
                                        let path = dunce::canonicalize(&path)
                                            .ok()
                                            .or_else(|| {
                                                Some(
                                                    dunce::canonicalize(path.parent()?)
                                                        .ok()?
                                                        .join(path.file_name()?),
                                                )
                                            })
                                            .unwrap_or(path);
                                        workspace.finish_save(id, Some(path), close, window, cx);
                                    }
                                    Err(error) => workspace.file_error_detail(
                                        &directory,
                                        error.to_string(),
                                        cx,
                                    ),
                                    Ok(None) => {}
                                }
                            })
                            .ok();
                    })
                    .ok();
                }
            })
            .detach();
    }

    pub(crate) fn save_document(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.finish_save(id, None, None, window, cx)
    }

    /// The documents and the sheets that are open.
    pub(crate) fn parts(&self) -> impl Iterator<Item = EntityId> {
        let documents = self.tabs.entries().iter().map(Entity::entity_id);
        documents.chain(self.books.iter().map(OpenBook::id))
    }

    /// The folio that a document or the sheets are in.
    pub(crate) fn root_of(&self, id: EntityId, cx: &App) -> Option<PathBuf> {
        match self.book(id) {
            Some(book) => Some(book.root().to_owned()),
            None => self.tabs.get(id)?.read(cx).folio_path(),
        }
    }

    /// Whether it is in a folio from a template or another file, which is
    /// nowhere yet.
    fn is_new_folio(&self, id: EntityId, cx: &App) -> bool {
        match self.book(id) {
            Some(book) => book.staged.is_some(),
            None => self
                .tabs
                .get(id)
                .is_some_and(|tab| tab.read(cx).template_stage().is_some()),
        }
    }

    /// Saves this part of a folio, and the others that have changes. The sheets
    /// are first, since documents say what is in them. It stops at the first one
    /// that cannot be saved.
    fn save_parts(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root_of(id, cx);
        let is_beside = |part| root.is_some() && self.root_of(part, cx) == root;
        let parts = self.parts();
        let parts = parts.filter(|part| *part == id || is_beside(*part));
        self.save_these(parts.collect(), Some(id), window, cx);
    }

    /// Saves what is open of a folio.
    pub(crate) fn save_folio(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let parts = self.parts();
        let parts = parts.filter(|part| self.root_of(*part, cx).as_deref() == Some(root));
        self.save_these(parts.collect(), None, window, cx)
    }

    /// Saves the parts that have something to save, and `always`.
    fn save_these(
        &mut self,
        mut parts: Vec<EntityId>,
        always: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        parts.sort_by_key(|part| self.book(*part).is_none());
        for part in parts {
            self.commit_tab_draft(part, window, cx);
            let dirty = match self.book(part) {
                Some(book) => book.is_dirty(cx),
                None => {
                    let tab = self.tabs.get(part).unwrap().clone();
                    tab.update(cx, |view, cx| {
                        view.refresh_dirty(cx);
                        view.dirty
                    })
                }
            };
            let is_due = dirty || always == Some(part);
            if is_due && !self.finish_save(part, None, None, window, cx) {
                return false;
            }
        }
        true
    }

    fn finish_save(
        &mut self,
        id: EntityId,
        new_path: Option<PathBuf>,
        close: Option<CloseTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.say_language(id, cx);
        if let Some(root) = self.root_of(id, cx)
            && self.room(&root).is_some()
        {
            // The room has it. This is about the file.
            let copy = new_path.filter(|path| *path != root);
            let is_done = match copy {
                Some(copy) => self.save_room_copy(&root, &copy, window, cx),
                None => self.flush_room(&root, window, cx),
            };
            if is_done && let Some(target) = close {
                self.finish_close(id, target, window, cx);
            }
            return is_done;
        }
        if self.book(id).is_some() {
            return self.finish_sheets_save(id, new_path, close, window, cx);
        }
        let Some(tab) = self.tabs.get(id).cloned() else {
            return false;
        };
        if new_path
            .as_ref()
            .filter(|path| tab.read(cx).path() != Some(path.as_path()))
            .and_then(|path| self.open_tab_at(path, cx))
            .is_some_and(|open| open != id)
        {
            self.status = Some(tr("path-already-open"));
            cx.notify();
            return false;
        }
        let view = tab.read(cx);
        let root = view.folio_path();
        let staged = view.staged_folio.is_some();
        let path = new_path
            .clone()
            .or_else(|| root.clone().or_else(|| view.path().map(Path::to_owned)));
        let replaces_open_source = new_path
            .as_ref()
            .is_none_or(|path| root.as_ref() == Some(path) || view.path() == Some(path));
        if !staged
            && view.needs_recovery()
            && let Err(error) = tab.update(cx, |document, cx| document.checkpoint_recovery(cx))
        {
            tab.update(cx, |document, cx| {
                document.recovery_error(error, cx);
                document.schedule_recovery(cx);
            });
            return false;
        }
        if replaces_open_source {
            if let Err(error) = tab.update(cx, |document, cx| document.read_disk(window, cx)) {
                self.file_error(path.as_deref().unwrap_or(Path::new("")), error, cx);
                return false;
            }
            if tab.read(cx).conflict.is_some() {
                return false;
            }
            #[cfg(test)]
            crate::tests::save_recovery::after_save_preflight();
        }
        let started = Instant::now();
        let result = (|| {
            if let Some(destination) = new_path.as_deref()
                && let Some(root) = &root
                && root != destination
                && is_package(destination)
            {
                return self.save_folio_as(root, destination, window, cx);
            }
            tab.update(cx, |document, cx| {
                let result = document.save(if replaces_open_source { None } else { new_path }, cx);
                cx.notify();
                result
            })
        })();
        match result {
            Ok(()) => {
                self.status = None;
                if let Some(path) = &path {
                    count_file("save", path, started);
                }
                let saved_root = tab.read(cx).folio_path();
                if let Some(root) = &saved_root {
                    self.sync_folio(root, window, cx);
                }
                if saved_root != root {
                    if let Some(root) = &root {
                        self.sync_folio_projections(root, cx);
                    }
                    if let Some(saved_root) = saved_root {
                        self.reload_tracking_folio(&saved_root, cx);
                    } else {
                        self.reload_tracking_tab(&tab, cx);
                    }
                }
                if let Some(path) = path {
                    if let Some(tree) = self.tree.as_mut() {
                        let _ = tree.reveal(&path);
                    }
                    if staged
                        || !matches!(tab.read(cx).location, Some(Location::FolioDocument { .. }))
                    {
                        self.note_recent(path, false, cx);
                    }
                }
                if let Some(target) = close {
                    self.finish_close(id, target, window, cx);
                }
                self.refresh_properties(id, cx);
                self.refresh_explorer(true, cx);
                if self.panel_visible(Panel::History, cx) {
                    self.refresh_history_pane(window, cx);
                }
                cx.notify();
                true
            }
            Err(error) => {
                if replaces_open_source
                    && matches!(
                        error.get_ref().and_then(|error| error.downcast_ref()),
                        Some(
                            folio_package::PackageError::ChangedOnDisk
                                | folio_package::PackageError::StaleArchive
                        )
                    )
                    && let Err(error) =
                        tab.update(cx, |document, cx| document.read_save_conflict(window, cx))
                {
                    self.file_error(path.as_deref().unwrap_or(Path::new("")), error, cx);
                    return false;
                }
                self.file_error(path.as_deref().unwrap_or(Path::new("")), error, cx);
                false
            }
        }
    }

    fn finish_sheets_save(
        &mut self,
        id: EntityId,
        new_path: Option<PathBuf>,
        close: Option<CloseTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(root) = self.root_of(id, cx) else {
            return false;
        };
        let started = Instant::now();
        let saved = match new_path.filter(|path| *path != root) {
            None => {
                let is_saved = self.save_book(id, window, cx);
                if is_saved {
                    count_file("save", &root, started);
                }
                is_saved
            }
            Some(path)
                if self
                    .parts()
                    .any(|part| self.root_of(part, cx) == Some(path.clone())) =>
            {
                self.status = Some(tr("path-already-open"));
                false
            }
            Some(path) => match self.save_folio_as(&root, &path, window, cx) {
                Ok(()) => {
                    count_file("save", &path, started);
                    self.status = None;
                    self.sync_folio(&path, window, cx);
                    self.sync_folio_projections(&root, cx);
                    self.reload_tracking_folio(&path, cx);
                    if let Some(tree) = self.tree.as_mut() {
                        let _ = tree.reveal(&path);
                    }
                    self.note_recent(path, false, cx);
                    self.refresh_explorer(true, cx);
                    true
                }
                Err(error) => {
                    self.file_error(&path, error, cx);
                    false
                }
            },
        };
        if saved && let Some(target) = close {
            self.finish_close(id, target, window, cx);
        }
        cx.notify();
        saved
    }

    fn open_dialog(&self, folders: bool, window: &mut Window, cx: &Context<Self>) {
        let prompt = if folders {
            tr("open-folder")
        } else {
            tr("open-file")
        };
        let paths = crate::file_commands::choose_paths(
            cx,
            PathPromptOptions {
                files: !folders,
                directories: folders,
                multiple: !folders,
                prompt: Some(prompt),
            },
        );
        window
            .spawn(cx, {
                let entity = cx.entity().downgrade();
                async move |cx| {
                    let result = paths.await;
                    cx.update(|window, cx| {
                        entity
                            .update(cx, |workspace, cx| match result {
                                Ok(paths) => {
                                    for path in paths {
                                        workspace.open_path(path, window, cx);
                                    }
                                }
                                Err(error) => workspace.file_error_detail(
                                    Path::new(""),
                                    error.to_string(),
                                    cx,
                                ),
                            })
                            .ok();
                    })
                    .ok();
                }
            })
            .detach();
    }

    pub(crate) fn open_picker(
        &mut self,
        kind: PickerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = match kind {
            PickerKind::Commands => tr("search-commands"),
            PickerKind::Documents => tr("search-documents"),
            PickerKind::References => tr("search-cross-references"),
            PickerKind::Fields => tr("search-insert-field"),
            PickerKind::Sheets => tr("search-insert-from-sheet"),
            PickerKind::Records => tr("search-tables"),
            PickerKind::Dates => tr("search-insert-date"),
            PickerKind::Symbols => tr("search-insert-symbol"),
            PickerKind::Places => tr("go-to-example"),
            PickerKind::Presentations => tr("search-presentations"),
        };
        let places = match (kind, self.active_view()) {
            (PickerKind::Places, Some(view)) => Some(view.read(cx).places_to_go()),
            _ => None,
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let id = input.entity_id();
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |workspace, _, event, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(Overlay::Picker(picker)) = &mut workspace.overlay {
                            picker.selected = 0;
                            picker.scroll.set_offset(Point::default());
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter { .. } => workspace.confirm_picker(window, cx),
                    _ => {}
                },
            );
        let loading = matches!(kind, PickerKind::Documents);
        self.remember_overlay_focus(window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.overlay = Some(Overlay::Picker(Picker {
            kind,
            input,
            documents: Vec::new(),
            targets: Vec::new(),
            inserts: Vec::new(),
            of_sheet: self.tabs.active_sheet().is_some(),
            can_share: self.room_to_share(cx).is_some(),
            places,
            loading,
            selected: 0,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        }));
        if loading {
            let root = self.tree.as_ref().map(|tree| tree.root.clone());
            let recent = cx.global::<Recent>().documents.clone();
            let index = cx.background_spawn(async move { index_documents(root, recent, || false) });
            cx.spawn(async move |entity, cx| {
                let documents = index.await;
                entity
                    .update(cx, |workspace, cx| {
                        if let Some(Overlay::Picker(picker)) = &mut workspace.overlay
                            && picker.input.entity_id() == id
                        {
                            picker.documents = documents;
                            picker.loading = false;
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn remember_overlay_focus(&mut self, window: &Window, cx: &App) {
        if self.overlay.is_none() {
            self.overlay_return_focus = window.focused(cx).map(|focus| focus.downgrade());
        }
    }

    pub(crate) fn dismiss_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay::Custom {
            settings: Some(view),
            ..
        }) = self.overlay.take()
        {
            view.refocus(window, cx);
            self.overlay = Some(Overlay::Settings(view));
            cx.notify();
            return;
        }
        if let Some(focus) = self
            .overlay_return_focus
            .take()
            .and_then(|focus| focus.upgrade())
            && self.focus.contains(&focus, window)
        {
            focus.focus(window, cx);
        } else {
            self.focus_document(window, cx);
        }
        cx.notify();
    }

    fn open_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        tab.update(cx, |tab, cx| tab.write_for_link(window, cx));
        let address = tab.read(cx).link_to_change(cx);
        let is_new = address.is_none();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("link-destination"))
                .default_value(address.unwrap_or_default())
        });
        let subscription = cx.subscribe_in(&input, window, |workspace, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                workspace.confirm_link(window, cx);
            }
        });
        self.remember_overlay_focus(window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.overlay = Some(Overlay::Link {
            input,
            tab,
            is_new,
            invalid: false,
            _subscription: subscription,
        });
    }

    /// Opens a web or email address in the program that the computer has for it.
    pub(crate) fn open_address(&mut self, address: &str, cx: &mut Context<Self>) {
        if !sheet_format::is_address(address) {
            self.status = Some(tr("blocked-link"));
            cx.notify();
            return;
        }
        cx.open_url(address);
    }

    pub(crate) fn confirm_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Link {
            input,
            tab,
            is_new,
            invalid,
            ..
        }) = &mut self.overlay
        else {
            return;
        };
        let target = input.read(cx).value();
        let target = target.trim();
        let is_new = *is_new;
        if tab.update(cx, |document, cx| match (is_new, target.is_empty()) {
            (true, _) => document.insert_link(target, window, cx),
            (false, true) => document.change_link(None, window, cx),
            (false, false) => document.change_link(Some(target), window, cx),
        }) {
            self.dismiss_overlay(window, cx);
        } else {
            *invalid = true;
            cx.notify();
        }
    }

    fn open_number_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let document = tab.read(cx);
        let selections = document.format_selections(cx);
        let Some((start, typed)) =
            folio_format::commands::start_state(&document.syntax.document, &selections)
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(tr("start-numbering-example"));
            if let Some(start) = start {
                input.set_value(start.to_string(), window, cx);
            }
            input
        });
        let subscription = cx.subscribe_in(&input, window, |workspace, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                workspace.confirm_number_start(window, cx);
            }
        });
        self.remember_overlay_focus(window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.overlay = Some(Overlay::NumberStart {
            input,
            tab,
            typed,
            invalid: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(crate) fn confirm_number_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::NumberStart {
            input,
            tab,
            invalid,
            ..
        }) = &mut self.overlay
        else {
            return;
        };
        let value = input.read(cx).value();
        let value = value.trim();
        let start = if value.is_empty() {
            None
        } else if let Some(start) = value
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| value.parse().ok())
            .flatten()
        {
            Some(start)
        } else {
            *invalid = true;
            cx.notify();
            return;
        };
        tab.update(cx, |document, cx| document.set_start(start, window, cx));
        self.dismiss_overlay(window, cx);
    }

    pub(crate) fn table_context(&self, cx: &App) -> Option<folio_editor::TableContext> {
        if self.tabs.showing_auxiliary() {
            return None;
        }
        let document = self.tabs.active()?.read(cx);
        if document.mode != Mode::RichText || !document.is_document() {
            return None;
        }
        document.editor.read(cx).table_context()
    }

    /// Whether the caret or the selection is in one table of the text.
    pub(crate) fn is_in_table(&self, cx: &App) -> bool {
        let tab = self
            .tabs
            .active()
            .filter(|_| !self.tabs.showing_auxiliary());
        tab.is_some_and(|tab| {
            let view = tab.read(cx);
            view.mode == Mode::RichText
                && view.is_document()
                && view.editor.read(cx).cell_look().is_some()
        })
    }

    fn update_table_ribbon(&mut self, cx: &App) {
        if self.ribbon == Ribbon::Table
            && !self.tabs.showing_auxiliary()
            && !self
                .ribbon_tabs(cx)
                .iter()
                .any(|(tab, _)| *tab == Ribbon::Table)
        {
            self.ribbon = Ribbon::Home;
        }
    }

    /// Has a sheet do what a menu or a shortcut asks of a document, where it can.
    fn run_for_sheet(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.active_view().cloned() else {
            return false;
        };
        if let Some(command) = command.of_sheet() {
            view.update(cx, |view, cx| view.run(command, window, cx));
            // The output alone gives way to how the sheet is written.
            if matches!(
                command,
                sheet_view::Command::ShowPage | sheet_view::Command::ShowPlainText
            ) && let Some(book) = self.active_book()
            {
                book.output.update(cx, |output, _| output.fills = false);
                self.focus_document(window, cx);
            }
            return true;
        }
        match command {
            Command::ExpandOutput => {
                let output = self.active_book().expect("its view").output.clone();
                output.update(cx, |output, _| output.fills = !output.fills);
                self.focus_document(window, cx);
            }
            Command::InsertSymbol => self.open_insert(command, window, cx),
            Command::ShowComments => self.click_panel(Panel::Comments, window, cx),
            Command::ShowAgent => self.show_agent(window, cx),
            Command::ShowFormat => self.click_panel(Panel::Format, window, cx),
            Command::SummariseSelection => {
                self.start_local_ai(shell::local_ai::Action::Summarise, window, cx)
            }
            Command::RewriteSelection => {
                self.start_local_ai(shell::local_ai::Action::Rewrite, window, cx)
            }
            Command::Compare
            | Command::CompareLastSave
            | Command::CompareHead
            | Command::CompareFile
            | Command::StopComparing => self.run_review(command, window, cx),
            // What is left of comments and of the text is for a document.
            command => return command.is_comment() || command.requires_editor(),
        }
        true
    }

    pub(crate) fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        statistics::count(&["command", command.name()]);
        #[cfg(test)]
        if cx.has_global::<crate::tests::ribbon::Dispatched>() {
            cx.global_mut::<crate::tests::ribbon::Dispatched>()
                .0
                .push(command);
            return;
        }
        if matches!(self.overlay, Some(Overlay::Recovery(_)))
            && !matches!(command, Quit | CheckForUpdates)
        {
            return;
        }
        // Settings covers the document, so a command never changes the text
        // behind it: Close Tab closes Settings, and any other command shows
        // the window it works on.
        if matches!(self.overlay, Some(Overlay::Settings(_))) {
            match command {
                Settings | CheckForUpdates => {}
                CloseTab => return self.dismiss_overlay(window, cx),
                _ => self.dismiss_overlay(window, cx),
            }
        }
        if self.tabs.active_sheet().is_some() && self.run_for_sheet(command, window, cx) {
            cx.notify();
            return;
        }
        // Undo drops what is being composed. Any other command works on it.
        if !matches!(command, Undo | Redo)
            && let Some(tab) = self.tabs.active()
        {
            let editor = tab.read(cx).text_target().1.clone();
            editor.update(cx, |editor, cx| {
                editor.finish_composition(window, cx);
            });
        }
        if (command.requires_editor() || command.is_comment())
            && !command.in_footnote()
            && let Some(tab) = self.tabs.active()
        {
            tab.update(cx, |view, cx| view.close_footnote(window, cx));
        }
        if command.is_comment() {
            if !self.tabs.showing_auxiliary() {
                self.run_comment(command, window, cx);
                cx.notify();
            }
            return;
        }
        if self
            .tabs
            .active()
            .is_some_and(|tab| tab.read(cx).is_plain_file())
            && !command.in_plain_file()
        {
            return;
        }
        if command == RevealOnSlide {
            let tab = self.document_tab().cloned();
            if let Some(tab) = tab.filter(|tab| tab.read(cx).is_slides()) {
                let at = tab.read(cx).editor.read(cx).selections()[0].range().start;
                self.visit_view(tab.entity_id(), Mode::RichText, window, cx);
                tab.update(cx, |view, cx| view.go_to_thing_at(at, true, window, cx));
            }
            return;
        }
        if command.of_slides()
            || matches!(
                command,
                InsertTable | CropPicture | ResetPictureSize | EditPictureAlt
            )
            || command.table_command().is_some()
        {
            let slides = self.tabs.active().filter(|tab| tab.read(cx).shows_slides());
            if let Some(tab) = slides.filter(|_| !self.tabs.showing_auxiliary()) {
                if command == ShowAnimations {
                    self.click_panel(Panel::Animations, window, cx);
                    return;
                }
                if command == ReplacePicture {
                    self.choose_pictures(true, window, cx);
                    return;
                }
                if command == SlideThumbnails {
                    self.change_settings(
                        |settings| settings.slide_thumbnails = !settings.slide_thumbnails,
                        window,
                        cx,
                    );
                    return;
                }
                if matches!(command, SlideGuides | SlideGridlines) {
                    let change = |settings: &mut crate::preferences::Settings| {
                        let is_on = match command {
                            SlideGuides => &mut settings.slide_guides,
                            _ => &mut settings.slide_gridlines,
                        };
                        *is_on = !*is_on;
                    };
                    self.change_settings(change, window, cx);
                    return;
                }
                if command == SlideNotes {
                    let tab = tab.clone();
                    let is_shown = !cx.global::<crate::preferences::Settings>().slide_notes;
                    self.change_settings(|settings| settings.slide_notes = is_shown, window, cx);
                    if is_shown {
                        tab.update(cx, |view, cx| view.go_to_notes(window, cx));
                    }
                    return;
                }
                let tab = tab.clone();
                tab.update(cx, |view, cx| view.run_for_slides(command, window, cx));
                if matches!(command, AddUprightGuide | AddLevelGuide) {
                    // One that is added is seen.
                    self.change_settings(|settings| settings.slide_guides = true, window, cx);
                }
                cx.notify();
                return;
            }
            if command.of_slides() {
                return;
            }
        }
        if self
            .tabs
            .active()
            .is_some_and(|tab| tab.read(cx).is_slides())
            && !command.in_slides()
        {
            return;
        }
        if command.requires_editor() {
            if self.tabs.showing_auxiliary() {
                if matches!(self.tabs.active_tab(), Some(TabId::Image(..)))
                    || !matches!(command, Undo | Redo)
                {
                    return;
                }
            } else if self
                .tabs
                .active()
                .is_some_and(|tab| tab.read(cx).mode == Mode::Output)
            {
                return;
            }
        }
        match command {
            NewFolio => self.new_folio(window, cx),
            NewDocument => {
                let tab =
                    cx.new(|cx| DocumentView::untitled(&self.recovery_directory(), window, cx));
                self.add_tab(tab, window, cx);
            }
            NewSheet => self.new_sheet_folio(window, cx),
            NewPresentation => self.new_presentation(window, cx),
            AddSheet => match self.active_root(cx) {
                Some(root) => {
                    self.new_explorer_sheet(&root, window, cx);
                }
                None => self.new_sheet_folio(window, cx),
            },
            NewFromTemplate => self.open_templates(window, cx),
            OpenTour => self.create_from_template("Tour of Folio.folio".into(), window, cx),
            OpenFile | OpenFolder => self.open_dialog(command == OpenFolder, window, cx),
            OpenShared => self.open_custom(crate::custom::Custom::Room, window, cx),
            OpenFromSynckHub => self.open_from_synckhub(window, cx),
            Share => self.share(window, cx),
            ExportExcel | ExportCsv => self.export_sheets(command == ExportExcel, window, cx),
            ExportPdf => self.export_pdf(window, cx),
            ExportWord => {
                let format = crate::file_commands::ExportFormat::Word { comments: true };
                self.export_document(format, window, cx)
            }
            ExportWordChanges => {
                let format = crate::file_commands::ExportFormat::WordChanges { comments: true };
                self.export_document(format, window, cx)
            }
            ExportPowerPoint => {
                let format = crate::file_commands::ExportFormat::PowerPoint;
                self.export_document(format, window, cx)
            }
            ReadyToSend => self.open_send(crate::sending::Format::Word, window, cx),
            MailMerge => self.open_letters(window, cx),
            Save | SaveAs => {
                let book = self.active_book().map(OpenBook::id);
                if let Some(id) = book.or(self.tabs.active_id()).filter(|_| !self.closing) {
                    self.commit_tab_draft(id, window, cx);
                    self.save(id, command == SaveAs, None, window, cx);
                }
            }
            Properties => self.show_properties(window, cx),
            PageSettings => self.show_output_settings(window, cx),
            CloseTab => {
                if let Some(tab) = self.tabs.active_tab() {
                    self.close_view_tab(tab, window, cx);
                }
            }
            PreviousTab | NextTab => {
                if let Some(tab) = self.tabs.neighbor(command == NextTab) {
                    self.activate_tab(tab, window, cx);
                }
            }
            Back | Forward => self.navigate(command == Forward, window, cx),
            Print => self.print_document(window, cx),
            ShowRichText | ShowPlainText | ExpandOutput => {
                let mode = match command {
                    ShowRichText => Mode::RichText,
                    ShowPlainText => Mode::PlainText,
                    _ => Mode::Output,
                };
                if let Some(tab) = self.tabs.active() {
                    let view = tab.read(cx);
                    // The output alone gives way to the text it came from.
                    let mode = if mode == Mode::Output && view.mode == mode {
                        view.text_mode
                    } else {
                        mode
                    };
                    self.visit_view(tab.entity_id(), mode, window, cx);
                }
            }
            ToggleOutput => self.toggle_output(window, cx),
            ScrollTogether => {
                self.change_settings(
                    |settings| settings.output.linked = !settings.output.linked,
                    window,
                    cx,
                );
                if let Some(tab) = self.tabs.active() {
                    tab.update(cx, |view, cx| {
                        view.output.line_up();
                        cx.notify();
                    });
                }
            }
            Fold | Unfold | FoldAllHeadings | UnfoldAll => {
                if let Some(tab) = self.tabs.active() {
                    use folio_editor::FoldCommand;
                    let command = match command {
                        Fold => FoldCommand::Fold,
                        Unfold => FoldCommand::Unfold,
                        FoldAllHeadings => FoldCommand::FoldAllHeadings,
                        _ => FoldCommand::UnfoldAll,
                    };
                    tab.read(cx).editor.clone().update(cx, |editor, cx| {
                        editor.fold(command, window, cx);
                    });
                }
            }
            ToggleMarkup => {
                if let Some(tab) = self.tabs.active() {
                    tab.update(cx, |document, cx| {
                        document.show_markup = !document.show_markup;
                        document.search(false, window, cx);
                        cx.notify();
                    });
                }
            }
            ToggleSpelling => self.change_settings(
                |settings| settings.spelling.check = !settings.spelling.check,
                window,
                cx,
            ),
            ToggleOccurrences => self.change_settings(
                |settings| {
                    settings.editor.highlight_occurrences = !settings.editor.highlight_occurrences
                },
                window,
                cx,
            ),
            TextWidthPage | TextWidthNarrow | TextWidthStandard | TextWidthWide
            | TextWidthFitWindow => {
                let width = Command::TEXT_WIDTHS
                    .iter()
                    .find(|(choice, _)| *choice == command)
                    .unwrap()
                    .1;
                self.change_settings(|settings| settings.reading_width = width.into(), window, cx);
            }
            LineSpacingPage => {
                self.change_settings(|s| s.rich_text_line_spacing = None, window, cx);
            }
            LineSpacing100 | LineSpacing115 | LineSpacingCompact | LineSpacingStandard
            | LineSpacing150 | LineSpacingRoomy | LineSpacing200 => {
                let spacing = Command::LINE_SPACINGS
                    .iter()
                    .find(|(choice, _)| *choice == command)
                    .unwrap()
                    .1;
                let plain_text = self.shows_plain_text(cx);
                self.change_settings(
                    |settings| {
                        if plain_text {
                            settings.plain_text_line_spacing = spacing;
                        } else {
                            settings.rich_text_line_spacing = Some(spacing);
                        }
                    },
                    window,
                    cx,
                );
            }
            ToggleDictationBar => self.change_settings(
                |settings| settings.dictation_bar = !settings.dictation_bar,
                window,
                cx,
            ),
            ToggleLineNumbers => self.change_settings(
                |settings| settings.formatted.line_numbers = !settings.formatted.line_numbers,
                window,
                cx,
            ),
            Bold | Italic | Underline | Strike | Superscript | Subscript | Highlight | Normal
            | Heading1 | Heading2 | Heading3 | Quote | BulletList | NumberedList
            | NumberHeadings | AlignLeft | AlignCenter | AlignRight | Indent | Outdent
            | ClearFormatting | ChangeCase | SentenceCase | LowerCase | UpperCase | WordsCase
            | InsertPageBreak | InsertHorizontalLine | InsertBox | DesignHeader | DesignFooter
            | DesignLetterhead | DesignFirstFooter => {
                if let Some(tab) = self.tabs.active() {
                    tab.update(cx, |document, cx| document.format(command, window, cx));
                }
            }
            // Only slides have it.
            Justify => {
                let tab = self.tabs.active();
                if let Some(tab) = tab.filter(|tab| tab.read(cx).shows_slides()) {
                    tab.update(cx, |document, cx| document.format(command, window, cx));
                }
            }
            CleanUpFormatting => self.clean_up_formatting(window, cx),
            PaintLook | CopyLook | PasteLook => {
                if let Some(tab) = self.tabs.active() {
                    tab.update(cx, |document, cx| document.run_look(command, window, cx));
                }
            }
            TextToTable | TableToText => {
                if let Some(tab) = self.tabs.active() {
                    tab.update(cx, |document, cx| {
                        document.convert_table(command == TextToTable, window, cx);
                    });
                }
            }
            InsertContents => self.insert_contents(window, cx),
            InsertCoverPage => self.insert_cover_page(window, cx),
            InsertContentsPage => self.insert_contents_page(window, cx),
            MoveClauseUp | MoveClauseDown | PromoteClause | DemoteClause | Renumber
            | FreezeNumbers | MakeNumbersAutomatic => {
                self.edit_structure(command, window, cx);
            }
            CheckNumbering => {
                if self.tabs.active().is_some() {
                    // Numbering comes in the place of the search, and is not kept.
                    self.numbering_panel = true;
                    let side = self.panel_side(Panel::Search, cx);
                    if !cx
                        .global::<crate::preferences::Settings>()
                        .panels
                        .open(side)
                    {
                        self.toggle_sidebar(side, window, cx);
                    }
                    self.apart_last = false;
                    self.panel_focus(Panel::Search, cx).focus(window, cx);
                }
            }
            SummariseSelection => {
                self.start_local_ai(shell::local_ai::Action::Summarise, window, cx)
            }
            RewriteSelection => self.start_local_ai(shell::local_ai::Action::Rewrite, window, cx),
            InsertPicture => self.choose_pictures(false, window, cx),
            CropPicture | ResetPictureSize => {
                let tool = match command {
                    CropPicture => PictureTool::Crop,
                    _ => PictureTool::ResetSize,
                };
                if let Some(tab) = self.tabs.active().cloned() {
                    tab.update(cx, |view, cx| view.run_picture_tool(tool, window, cx));
                }
            }
            EditPictureAlt => {
                if let Some(tab) = self.tabs.active().cloned() {
                    self.show_panel(Panel::Format, window, cx);
                    tab.update(cx, |view, cx| view.write_picture_alt(window, cx));
                }
            }
            StartNumberingAt => self.open_number_start(window, cx),
            InsertLink => self.open_link(window, cx),
            OpenLink => {
                let address = self.tabs.active().and_then(|tab| tab.read(cx).address(cx));
                match address {
                    Some(address) => self.open_address(&address, cx),
                    None => self.status = Some(tr("no-link")),
                }
            }
            RemoveLink => {
                if let Some(tab) = self.tabs.active() {
                    tab.update(cx, |view, cx| view.change_link(None, window, cx));
                }
            }
            InsertCrossReference => self.open_cross_reference(window, cx),
            InsertField | InsertFromSheet | InsertRepeat | InsertDate | InsertSymbol
            | InsertCheckbox => self.open_insert(command, window, cx),
            EditHeader | EditFooter => {
                let (kind, design, field) = match command {
                    EditHeader => (folio_format::Kind::Header, DesignHeader, "header"),
                    _ => (folio_format::Kind::Footer, DesignFooter, "footer"),
                };
                // One in the text stands in the place of the field.
                let tab = self.tabs.active().cloned().filter(|tab| {
                    let view = tab.read(cx);
                    let mut blocks = view.syntax.document.blocks();
                    let all = folio_format::RunningPages::All;
                    blocks.any(|block| block.kind() == kind && block.running_pages() == all)
                        || view.has_running_before(kind)
                });
                match tab {
                    Some(tab) => tab.update(cx, |document, cx| {
                        document.format(design, window, cx);
                    }),
                    None => self.open_custom(crate::custom::Custom::Page(field), window, cx),
                }
            }
            InsertFootnote => {
                if let Some(tab) = self.tabs.active()
                    && !tab.update(cx, |view, cx| view.insert_footnote(window, cx))
                {
                    self.status = Some(tr("footnote-needs-text"));
                }
            }
            Compare | CompareLastSave | CompareHead | CompareFile | StopComparing | NextChange
            | PreviousChange | AcceptChange | RejectChange | AcceptAllChanges
            | RejectAllChanges => self.run_review(command, window, cx),
            TrackChanges => self.toggle_tracking(window, cx),
            ToggleSidebar => self.toggle_sidebar(SidebarSide::Right, window, cx),
            ToggleReview => self.click_panel(Panel::Review, window, cx),
            ShowTerms => self.click_panel(Panel::Terms, window, cx),
            ShowAnswers => self.click_panel(Panel::Answers, window, cx),
            ShowChecks => self.click_panel(Panel::Checks, window, cx),
            ShowFormat => self.click_panel(Panel::Format, window, cx),
            ShowReport => self.click_panel(Panel::Report, window, cx),
            ShowNames => self.click_panel(Panel::Names, window, cx),
            ShowAnimations => self.click_panel(Panel::Animations, window, cx),
            GoToDefinition => self.go_to_definition(None, window, cx),
            ShowHistory => {
                self.show_panel(Panel::History, window, cx);
                self.panel_focus(Panel::History, cx).focus(window, cx);
            }
            ToggleRibbon => self.change_settings(
                |settings| settings.ribbon_collapsed = !settings.ribbon_collapsed,
                window,
                cx,
            ),
            Undo | Redo => {
                if let Some(TabId::Fields(id)) = self.tabs.active_tab() {
                    self.field_history(id, command == Redo, window, cx);
                    return;
                }
                self.cancel_properties_draft(window, cx);
                if let Some(tab) = self.tabs.active() {
                    let undone = tab.update(cx, |view, cx| {
                        view.undo_writing(command == Redo, window, cx)
                    });
                    if undone {
                        cx.notify();
                        return;
                    }
                    let editor = tab.read(cx).text_target().1.clone();
                    editor.update(cx, |editor, cx| {
                        editor.undo_or_redo(command == Redo, window, cx);
                    });
                }
            }
            ShowFind | Replace => {
                self.open_search(Some(Scope::Here), command == Replace, window, cx);
            }
            FindNext | FindPrevious => self.find_step(command == FindNext, window, cx),
            ShowFiles => self.toggle_sidebar(SidebarSide::Left, window, cx),
            ShowExplorer => self.show_explorer(window, cx),
            ExplorerContextMenu | RenameExplorerDocument => {
                self.explorer_command(command, window, cx)
            }
            SearchWorkspace => self.open_search(Some(Scope::Files), false, window, cx),
            ShowContents => self.show_contents(window, cx),
            ShowFields => self.show_fields(None, window, cx),
            ShowAgent => self.show_agent(window, cx),
            ShowOutline => {
                self.show_panel(Panel::Outline, window, cx);
                if self.tabs.active().is_some() {
                    self.focus_outline(window, cx);
                }
            }
            ShowFileRibbon | ShowHomeRibbon | ShowInsertRibbon | ShowFormatRibbon
            | ShowAnimateRibbon | ShowReviewRibbon | ShowViewRibbon | ShowTableRibbon
            | ShowShapeRibbon | ShowFieldsRibbon | ShowPictureRibbon | ShowFormulasRibbon
            | ShowDataRibbon | ShowReportRibbon | ShowChartRibbon => {
                self.select_ribbon(command, window, cx)
            }
            NewField => self.add_field(window, cx),
            NewFieldGroup => self.new_field_dialog(true, window, cx),
            RenameField => self.show_field_rename(window, cx),
            DeleteField => self.delete_fields(window, cx),
            ShowFieldUses => self.show_field_uses(window, cx),
            ToggleUnfilledFields => self.toggle_unfilled_fields(window, cx),
            OpenImageInDefaultApp => self.open_active_image_in_default_app(cx),
            CopyImage => self.copy_active_image(cx),
            InsertTable => {
                if let Some(tab) = self.tabs.active() {
                    tab.update(cx, |view, cx| view.insert_new_table(3, 3, window, cx));
                }
            }
            command if command.table_command().is_some() => {
                if let Some(tab) = self.tabs.active() {
                    let editor = tab.read(cx).editor.clone();
                    editor.update(cx, |editor, cx| {
                        editor.focus_handle(cx).focus(window, cx);
                        editor.run_table_command(command.table_command().unwrap(), window, cx);
                    });
                }
            }
            ZoomIn | ZoomOut | ActualSize => {
                if let Some(TabId::Image(_, key)) = self.tabs.active_tab() {
                    self.tabs
                        .image_mut(key)
                        .unwrap()
                        .zoom(command, window.scale_factor());
                } else {
                    self.change_zoom(self.zoom_in_use(window, cx), command, window, cx);
                }
            }
            Palette => self.open_picker(PickerKind::Commands, window, cx),
            QuickOpen => self.open_picker(PickerKind::Documents, window, cx),
            Settings => self.open_settings(window, cx),
            CheckForUpdates => self.check_for_updates(window, cx),
            Quit => self.quit(window, cx),
            _ => self.status = Some(tr("not-available")),
        }

        cx.notify();
    }
}

impl Workspace {
    pub(crate) fn panel_side(&self, panel: Panel, cx: &App) -> SidebarSide {
        cx.global::<Settings>().panels.side(panel)
    }

    pub(crate) fn column_focus(&self, column: Column) -> &FocusHandle {
        match column {
            Column::Side(side) => &self.sidebar_focus[side as usize],
            Column::Apart => &self.apart_focus,
        }
    }

    fn panel_column(&self, panel: Panel, cx: &App) -> Column {
        let side = self.panel_side(panel, cx);
        match cx.global::<Settings>().panels.is_apart(panel) {
            true => Column::Apart,
            false => Column::Side(side),
        }
    }

    /// The sidebar that holds a panel.
    pub(crate) fn panel_focus(&self, panel: Panel, cx: &App) -> &FocusHandle {
        self.column_focus(self.panel_column(panel, cx))
    }

    /// What an open side shows. The numbering check stands in for the search.
    pub(crate) fn panel_on(&self, side: SidebarSide, cx: &App) -> Option<Panel> {
        let panels = &cx.global::<Settings>().panels;
        let columns = self.columns(cx);
        let is_open = match side {
            SidebarSide::Left => columns.left,
            SidebarSide::Right => columns.right,
        };
        if !is_open {
            None
        } else if self.numbering_panel && panels.side(Panel::Search) == side {
            Some(Panel::Search)
        } else {
            panels.shown(side)
        }
    }

    pub(crate) fn panel_visible(&self, panel: Panel, cx: &App) -> bool {
        match self.panel_column(panel, cx) {
            Column::Side(side) => self.panel_on(side, cx) == Some(panel),
            Column::Apart => self.columns(cx).apart,
        }
    }

    pub(crate) fn click_panel(
        &mut self,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.numbering_panel && panel == Panel::Search {
            self.close_numbering_panel(window, cx);
            return;
        }
        if self.panel_visible(panel, cx) {
            if self.panel_focus(panel, cx).contains_focused(window, cx) {
                self.focus_document(window, cx);
            }
            self.change_settings(|settings| settings.panels.hide(panel), window, cx);
            cx.notify();
            return;
        }
        match panel {
            Panel::Explorer => self.show_explorer(window, cx),
            Panel::Search => self.open_search(None, false, window, cx),
            Panel::Outline => self.run(Command::ShowOutline, window, cx),
            Panel::History => self.run(Command::ShowHistory, window, cx),
            Panel::Agent => self.show_agent(window, cx),
            _ => {
                self.show_panel(panel, window, cx);
                self.panel_focus(panel, cx).focus(window, cx);
            }
        }
    }

    pub(crate) fn show_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let was_visible = self.panel_visible(panel, cx);
        let numbering = std::mem::take(&mut self.numbering_panel);
        self.apart_last = cx.global::<Settings>().panels.is_apart(panel);
        if !was_visible || numbering && panel == Panel::Search {
            if self.panel_focus(panel, cx).contains_focused(window, cx) {
                self.focus_document(window, cx);
            }
            if !cx.global::<Settings>().panels.visible(panel) {
                self.change_settings(|settings| settings.panels.show(panel), window, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn close_numbering_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.numbering_panel = false;
        self.focus_document(window, cx);
        cx.notify();
    }

    pub(crate) fn toggle_sidebar(
        &mut self,
        side: SidebarSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_settings(|settings| settings.panels.toggle(side), window, cx);
        let is_open = cx.global::<Settings>().panels.columns().at(side);
        let mut closed = [Column::Side(side), Column::Apart].into_iter();
        if is_open {
            self.refresh_explorer(false, cx);
        } else if closed.any(|column| {
            column.side() == side && self.column_focus(column).contains_focused(window, cx)
        }) {
            self.focus_document(window, cx);
        }
    }
}

impl shell::workspace::Workspace for Workspace {
    type Tab = TabId;

    fn activate_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_tab(tab, window, cx);
    }

    fn close_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_view_tab(tab, window, cx);
    }

    fn move_tab(&mut self, from: TabId, to: TabId, cx: &mut Context<Self>) {
        if self.tabs.move_to(from, to) {
            self.keep_tab(from, cx);
            cx.notify();
        }
    }

    fn double_click_tab(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_tab(tab, cx);
        self.rename_in_tab(tab, window, cx);
    }

    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_path(path, window, cx);
    }

    fn reveal_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal(path, window, cx);
    }

    fn reveal_in_workspace_label() -> SharedString {
        tr("reveal-workspace-explorer")
    }

    fn reveal_path_on_disk(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Err(error) = crate::chrome::reveal_on_disk(path) {
            self.file_error(path, error, cx);
        }
    }

    fn cancel_resize(&mut self) {
        self.sidebar_resize = None;
    }

    fn resize_sidebar(
        &mut self,
        column: Column,
        x: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.resize_sidebar(column, x, window, cx);
    }

    fn finish_sidebar_resize(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.finish_sidebar_resize(window, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.see_room(window, cx);
        self.sync_local_ai(cx);
        self.sync_dictation(cx);
        self.look_for_assistants(false, cx);
        self.update_table_ribbon(cx);
        self.sync_history_pane(window, cx);
        if self.panel_visible(Panel::Search, cx) {
            self.init_search(window, cx);
        }
        self.follow_search(window, cx);
        self.sync_paper(window, cx);
        if let Some(tab) = self.tabs.active().cloned() {
            let is_shown =
                self.ribbon == Ribbon::Animate || self.panel_visible(Panel::Animations, cx);
            tab.update(cx, |view, cx| view.show_turns(is_shown, cx));
        }
        let palette = shell::workspace::window_palette(window, cx);
        let sheet_status = self
            .active_view()
            .cloned()
            .map(|view| sheet_view::status(&view, palette, cx));
        let [apart, left, right] = [
            Column::Apart,
            Column::Side(SidebarSide::Left),
            Column::Side(SidebarSide::Right),
        ]
        .map(|column| self.sidebar(column, palette, window, cx));
        let output = self.output_pane(palette, window, cx);
        let notices = self.document_tab().cloned().map_or_else(Vec::new, |tab| {
            tab.update(cx, |view, cx| view.notices(palette, cx))
        });
        let notices = match self.tabs.active_sheet() {
            Some(_) => self.sheet_notices(palette, cx),
            None => notices,
        };
        let overlay = self.render_overlay(palette, window, cx);
        let body = shell::workspace::WindowFrame {
            focus: &self.focus,
            key_context: match self.tabs.active_sheet() {
                Some(_) => "Folio Sheet",
                None => "Folio",
            },
            title: self.titlebar(palette, cx),
            notice: self.session_folder_notice(),
            widths: self.sidebar_widths(window, cx),
            app: shell::title_bar::AppTitle {
                name: tr("app-name"),
                glyph: crate::ui_assets::COLOR_FOLIO,
            },
            left: (apart.is_some() || left.is_some()).then(|| shell::workspace::Side {
                rail: self.rail(SidebarSide::Left, palette, cx),
                apart,
                sidebar: left,
            }),
            right: right.map(|sidebar| shell::workspace::Side {
                rail: self.rail(SidebarSide::Right, palette, cx),
                apart: None,
                sidebar: Some(sidebar),
            }),
            body: shell::workspace::Body {
                beside: output,
                ..self.workspace_body(notices, palette, window, cx)
            },
            status: self
                .statusbar(sheet_status, palette, window, cx)
                .into_any_element(),
            overlay,
            update: Box::new(commands::CheckForUpdates),
        }
        .render(palette, window, cx)
        .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && let Some(tab) = workspace.tabs.active().filter(|tab| tab.read(cx).brush)
            {
                tab.update(cx, |document, cx| document.put_brush_down(cx));
                cx.stop_propagation();
                return;
            }
            if event.keystroke.key == "escape"
                && workspace.overlay.is_none()
                && workspace.shows_found(cx)
            {
                workspace.close_search(window, cx);
                cx.stop_propagation();
            }
        }));
        let body = commands::listen(body, cx);
        match self.active_view() {
            Some(view) => sheet_view::listen(body, view),
            None => body,
        }
    }
}
