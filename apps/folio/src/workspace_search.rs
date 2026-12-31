//! The one place where one looks for something: in what is in front, in its
//! folio, or in all files.
use std::{
    collections::HashMap,
    ops::{ControlFlow, Range},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use async_channel::Sender;
use folio_editor::{Selection, normalized_source, visit_visible_lines};
use folio_format::{Document, Fields, VisibleText, parse};
use folio_package::{FileStamp, Folio, FolioDocument, PartKind};
use gpui_kit::{
    component::{
        Disableable,
        button::Button,
        input::{InputEvent, InputState, MoveDown},
    },
    prelude::*,
    *,
};
use sha2::{Digest, Sha256};
use sheet_core::{Book, Passage, Spot};
use sheet_format::Package;
use shell::{
    find::{
        Found, Wanted,
        panel::{self, option, progress},
    },
    icons::COLOR_FOLIO,
    panels::tools::segments,
};

use crate::{
    chrome::{ButtonLabel, button, input},
    documents::{Location, Mode, index_documents, path_name, path_stem},
    explorer::file_glyph,
    l10n::{key, tr},
    metrics,
    palette::Palette,
    workspace::{Panel, Workspace},
};

const LIMIT: usize = 1_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Scope {
    /// The document, the sheet or the slides in front.
    Here,
    /// All of its folio.
    Folio,
    /// The files of the open folder, and the others that are open.
    Files,
}

pub(crate) struct WorkspaceSearch {
    input: Entity<InputState>,
    replacement: Entity<InputState>,
    pub(crate) focus: FocusHandle,
    results_focus: FocusHandle,
    pub(crate) scope: Scope,
    /// What is looked for, which a window that is drawn meanwhile follows.
    asked: Wanted,
    match_case: bool,
    whole_words: bool,
    /// Looks at the names of files and of what is in them, and at no text.
    names_only: bool,
    /// Looks at what is written in cells, and not at what they show.
    written: bool,
    replaces: bool,
    /// The panel that this one came in the place of, or a closed side.
    over: Option<Panel>,
    /// The folio that the results are from, if they are from one.
    of: Option<PathBuf>,
    scroll: ScrollHandle,
    groups: Vec<Group>,
    running: bool,
    more: bool,
    stale: bool,
    task: Option<Task<()>>,
    sheets: ReadSheets,
    _subscriptions: [Subscription; 2],
}

/// What was found in a file, and in its name.
struct Group {
    path: PathBuf,
    named: Option<Range<usize>>,
    parts: Vec<Matches>,
}

/// What was found in a part of a folio or in a file, and in its name.
struct Matches {
    location: Location,
    name: SharedString,
    named: Option<Range<usize>>,
    /// Of the text that the places of a document are in.
    fingerprint: [u8; 32],
    hits: Vec<Hit>,
}

#[derive(Clone)]
enum Place {
    Source(Range<usize>),
    /// In a sheet.
    Spot(Spot),
}

struct Hit {
    at: Place,
    excerpt: SharedString,
    highlight: Range<usize>,
}

enum Update {
    /// A file with a name that matches.
    File(PathBuf, Range<usize>),
    Matches(Matches),
    Limit,
}

/// What one can read in the sheets of a folio, by their files.
type SheetTexts = Arc<Vec<(String, Vec<Passage>)>>;

/// The sheets of the folios that were searched. They are calculated to know what
/// they show, so this is kept until the file changes.
type ReadSheets = Arc<Mutex<HashMap<PathBuf, (FileStamp, SheetTexts)>>>;

struct Sheets {
    read: ReadSheets,
    /// Those with changes that are not saved.
    open: HashMap<PathBuf, Package>,
}

impl Sheets {
    fn texts(&self, path: &Path) -> Option<SheetTexts> {
        let texts = |package: &Package| {
            let mut book = Book::open(&package.tabs);
            book.set_home_of(Some(path), package);
            Arc::new(book.passages())
        };
        if let Some(package) = self.open.get(path) {
            return Some(texts(package));
        }
        let stamp = FileStamp::read(path).ok()??;
        let known = self.read.lock().ok()?.get(path).cloned();
        if let Some((_, texts)) = known.filter(|(of, _)| *of == stamp) {
            return Some(texts);
        }
        let texts = texts(&Package::open(path).ok()?);
        let read = (stamp, Arc::clone(&texts));
        self.read.lock().ok()?.insert(path.to_owned(), read);
        Some(texts)
    }
}

impl Workspace {
    pub(crate) fn init_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.get_or_insert_with(|| {
            let line = |key, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(tr(key)))
            };
            let input = line("search", window, cx);
            let replacement = line("replace-with", window, cx);
            let subscriptions = [
                cx.subscribe_in(&input, window, |workspace, _, event, window, cx| {
                    let is_here = workspace.searches(Scope::Here);
                    match event {
                        InputEvent::Change => workspace.search_anew(window, cx),
                        InputEvent::PressEnter { shift, .. } if is_here => {
                            workspace.find_step(!shift, window, cx);
                        }
                        _ => {}
                    }
                }),
                cx.subscribe_in(&replacement, window, |workspace, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        workspace.replace_found(false, window, cx);
                    }
                }),
            ];
            WorkspaceSearch {
                input,
                replacement,
                focus: cx.focus_handle(),
                results_focus: cx.focus_handle(),
                scope: match self.tabs.active_tab() {
                    Some(_) => Scope::Here,
                    None => Scope::Files,
                },
                asked: Wanted::default(),
                match_case: false,
                whole_words: false,
                names_only: false,
                written: false,
                replaces: false,
                over: None,
                of: None,
                scroll: ScrollHandle::new(),
                groups: Vec::new(),
                running: false,
                more: false,
                stale: false,
                task: None,
                sheets: ReadSheets::default(),
                _subscriptions: subscriptions,
            }
        });
    }

    fn searches(&self, scope: Scope) -> bool {
        self.search
            .as_ref()
            .is_some_and(|search| search.scope == scope)
    }

    /// Opens the panel where one looks for something: in `scope`, or where one
    /// did before.
    pub(crate) fn open_search(
        &mut self,
        scope: Option<Scope>,
        replaces: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.init_search(window, cx);
        let over = match self.panel_visible(Panel::Search, cx) {
            true => self.search.as_ref().unwrap().over,
            false => self.panel_on(self.panel_side(Panel::Search, cx), cx),
        };
        self.show_panel(Panel::Search, window, cx);
        let search = self.search.as_mut().unwrap();
        search.over = over;
        search.replaces |= replaces;
        let input = search.input.clone();
        if let Some(scope) = scope.filter(|scope| *scope != search.scope) {
            self.search_in(scope, window, cx);
        }
        input.update(cx, |input, cx| {
            input.focus_handle(cx).focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn search_in(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = &mut self.search {
            search.scope = scope;
            self.search_anew(window, cx);
        }
    }

    /// Goes back to the document, and to the panel that was there before.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let over = self.search.as_mut().and_then(|search| search.over.take());
        let side = self.panel_side(Panel::Search, cx);
        self.focus_document(window, cx);
        match over.filter(|panel| self.panel_side(*panel, cx) == side) {
            Some(panel) => self.show_panel(panel, window, cx),
            None => {
                self.change_settings(|settings| settings.panels.hide(Panel::Search), window, cx)
            }
        }
        cx.notify();
    }

    /// Looks for what is wanted now, and goes to the first place of what is in
    /// front.
    fn search_anew(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        search.asked = Wanted {
            words: search.input.read(cx).value(),
            match_case: search.match_case,
            whole_words: search.whole_words,
        };
        self.look_here(true, window, cx);
        if self.searches(Scope::Here) {
            let search = self.search.as_mut().unwrap();
            search.task = None;
            search.groups.clear();
        } else {
            self.search_files(window, cx);
        }
        cx.notify();
    }

    /// What is in front follows what is wanted, and so do the results of its
    /// folio.
    pub(crate) fn follow_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.look_here(false, window, cx);
        let root = self.active_root(cx);
        let search = self.search.as_ref();
        if self.panel_visible(Panel::Search, cx)
            && search.is_some_and(|search| search.scope == Scope::Folio && search.of != root)
        {
            self.search_files(window, cx);
        }
    }

    fn look_here(&mut self, goes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let is_open = !self.numbering_panel && self.panel_visible(Panel::Search, cx);
        let search = self.search.as_ref().filter(|_| is_open);
        let search = search.filter(|search| search.scope == Scope::Here);
        let wanted = search.map(|search| search.asked.clone());
        let wanted = wanted.filter(|wanted| !wanted.words.is_empty());
        let written = search.is_some_and(|search| search.written || search.replaces);
        if let Some(view) = self.active_view().cloned() {
            view.update(cx, |view, cx| {
                view.look_for(wanted, written, goes, window, cx);
            });
        } else if let Some(tab) = self.tabs.active().cloned() {
            tab.update(cx, |view, cx| view.look_for(wanted, goes, window, cx));
        }
    }

    /// Whether there is something in front to look in.
    fn has_text_in_front(&self, cx: &App) -> bool {
        self.active_view().is_some()
            || self.tabs.active().is_some_and(|tab| {
                tab.read(cx).mode != Mode::Output && !self.tabs.showing_auxiliary()
            })
    }

    /// Whether what is in front shows where something is in it.
    pub(crate) fn shows_found(&self, cx: &App) -> bool {
        !self.numbering_panel
            && self.panel_visible(Panel::Search, cx)
            && self.searches(Scope::Here)
            && self
                .search
                .as_ref()
                .is_some_and(|search| !search.asked.words.is_empty())
    }

    fn found_here(&self, cx: &App) -> Found {
        match (self.active_view(), self.tabs.active()) {
            (Some(view), _) => view.read(cx).found(),
            (None, Some(tab)) => tab.read(cx).found(),
            (None, None) => Found::default(),
        }
    }

    pub(crate) fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_visible(Panel::Search, cx) || !self.searches(Scope::Here) {
            self.open_search(Some(Scope::Here), false, window, cx);
        } else if let Some(view) = self.active_view().cloned() {
            view.update(cx, |view, cx| view.find_step(forward, window, cx));
        } else if let Some(tab) = self.tabs.active().cloned() {
            tab.update(cx, |view, cx| view.next_match(forward, window, cx));
        }
    }

    fn replace_found(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = &self.search else {
            return;
        };
        let replacement = search.replacement.read(cx).value();
        if let Some(view) = self.active_view().cloned() {
            view.update(cx, |view, cx| match all {
                true => view.replace_all(&replacement, window, cx),
                false => view.replace_one(&replacement, window, cx),
            });
        } else if let Some(tab) = self.tabs.active().cloned() {
            tab.update(cx, |view, cx| {
                view.replace_matches(all, &replacement, window, cx);
            });
        }
    }

    fn focus_search_results(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        if search.groups.is_empty() || !search.input.focus_handle(cx).is_focused(window) {
            return false;
        }
        search.results_focus.focus(window, cx);
        window.focus_next(cx);
        true
    }

    /// From the results one goes back to the words, and from there to the
    /// document.
    fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.search.as_ref().unwrap();
        if search.results_focus.contains_focused(window, cx) {
            search.input.focus_handle(cx).focus(window, cx);
        } else {
            self.close_search(window, cx);
        }
    }

    /// Writes what to look for and what to put there, as somebody does.
    #[cfg(any(debug_assertions, all(test, target_os = "macos")))]
    pub(crate) fn search_for(
        &mut self,
        words: &str,
        replacement: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.init_search(window, cx);
        let search = self.search.as_ref().unwrap();
        for (input, text) in [
            (&search.input, Some(words)),
            (&search.replacement, replacement),
        ] {
            if let Some(text) = text {
                let text = text.to_owned();
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        self.search_anew(window, cx);
    }

    /// Looks again in the folio or in all files.
    pub(crate) fn search_files(&mut self, window: &Window, cx: &mut Context<Self>) {
        let folio = self.active_root(cx);
        let search = self.search.as_mut();
        let Some(search) = search.filter(|search| search.scope != Scope::Here) else {
            return;
        };
        search.task = None;
        search.groups.clear();
        search.more = false;
        search.running = false;
        search.stale = false;
        search.scroll.set_offset(Point::default());
        let of_folio = search.scope == Scope::Folio;
        search.of = folio.clone().filter(|_| of_folio);
        cx.notify();
        let Some(matcher) = search.asked.matcher() else {
            return;
        };
        let names_only = search.names_only;
        let open: Vec<_> = self
            .tabs
            .entries()
            .iter()
            .filter_map(|tab| {
                let view = tab.read(cx);
                let location = view.location.clone()?;
                let editor = view.editor.read(cx);
                Some((
                    location,
                    (editor.snapshot().clone(), editor.package_fields().cloned()),
                ))
            })
            .collect();
        let (root, files) = match of_folio {
            true => (None, Vec::from_iter(folio)),
            false => {
                let documents = open.iter().map(|(location, _)| location.path());
                let books = self.books.iter().map(|book| book.root());
                let mut files: Vec<PathBuf> = Vec::new();
                for path in documents.chain(books) {
                    if !files.iter().any(|known| known == path) {
                        files.push(path.to_owned());
                    }
                }
                (self.tree.as_ref().map(|tree| tree.root.clone()), files)
            }
        };
        let mut sheets = Sheets {
            read: Arc::clone(&search.sheets),
            open: HashMap::new(),
        };
        for book in &self.books {
            if !book.is_dirty(cx) {
                continue;
            }
            let package = book.view.update(cx, |view, _| {
                let mut package = Package::default();
                package.tabs = view.book.files().ok()?;
                package.assets = view.book.assets();
                Some(package)
            });
            if let Some(package) = package {
                sheets.open.insert(book.root().to_owned(), package);
            }
        }
        let (sender, receiver) = async_channel::bounded(4);
        search.running = true;
        let worker = cx.background_spawn(async move {
            let mut open: HashMap<_, _> = open.into_iter().collect();
            scan(
                index_documents(root, files, || sender.is_closed()),
                &matcher,
                names_only,
                |location| {
                    open.remove(location)
                        .map(|(snapshot, fields)| (snapshot.text(), fields))
                },
                &sheets,
                &sender,
            )
            .await;
        });
        search.task = Some(cx.spawn_in(window, async move |entity, cx| {
            while let Ok(update) = receiver.recv().await {
                if entity
                    .update(cx, |workspace, cx| {
                        let Some(search) = &mut workspace.search else {
                            return;
                        };
                        match update {
                            Update::Limit => search.more = true,
                            Update::File(path, named) => search.groups.push(Group {
                                path,
                                named: Some(named),
                                parts: Vec::new(),
                            }),
                            Update::Matches(matches) => {
                                let path = matches
                                    .location
                                    .package_path()
                                    .unwrap_or_else(|| matches.location.path());
                                if let Some(group) =
                                    search.groups.last_mut().filter(|group| group.path == path)
                                {
                                    group.parts.push(matches);
                                } else {
                                    search.groups.push(Group {
                                        path: path.to_owned(),
                                        named: None,
                                        parts: vec![matches],
                                    });
                                }
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            worker.await;
            let _ = entity.update(cx, |workspace, cx| {
                if let Some(search) = &mut workspace.search {
                    search.running = false;
                    cx.notify();
                }
            });
        }));
    }

    fn go_to_match(
        &mut self,
        location: Location,
        fingerprint: [u8; 32],
        at: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = match at {
            Place::Source(range) => range,
            Place::Spot(spot) => {
                let file = location.document_file().unwrap_or_default();
                let shown = self.open_sheet(location.path(), &file, window, cx);
                let view = shown.and_then(|_| self.active_view().cloned());
                let is_there =
                    view.map(|view| view.update(cx, |view, cx| view.go_to_spot(&spot, window, cx)));
                if is_there == Some(false) {
                    self.search_files(window, cx);
                    self.search.as_mut().unwrap().stale = true;
                }
                return;
            }
        };
        let Some(id) = self.load_document(location.clone(), window, cx) else {
            return;
        };
        let Some(tab) = self
            .tabs
            .get(id)
            .filter(|tab| tab.read(cx).location.as_ref() == Some(&location))
        else {
            return;
        };
        let view = tab.read(cx);
        let source = view.editor.read(cx).snapshot().text();
        if <[u8; 32]>::from(Sha256::digest(source.as_bytes())) != fingerprint {
            self.search_files(window, cx);
            self.search.as_mut().unwrap().stale = true;
            return;
        }
        let mode = view.text_mode;
        self.jump_to_tab(
            id,
            mode,
            Selection {
                anchor: range.start,
                head: range.end,
            },
            window,
            cx,
        );
        self.focus_document(window, cx);
        if !matches!(location, Location::FolioDocument { .. }) {
            self.note_recent(location.path().to_owned(), false, cx);
        }
    }

    fn open_match(&mut self, location: &Location, window: &mut Window, cx: &mut Context<Self>) {
        self.browse(window, cx, |workspace, window, cx| {
            workspace.show_location(location, window, cx);
        });
        self.focus_document(window, cx);
    }

    /// How much was found, once the search is over.
    pub(crate) fn search_count(&self, cx: &App) -> Option<usize> {
        let search = self.search.as_ref()?;
        if search.asked.words.is_empty() {
            return None;
        }
        if search.scope == Scope::Here {
            let found = self.found_here(cx);
            return (self.has_text_in_front(cx) && !found.searching).then_some(found.total);
        }
        let named = |name: &Option<Range<usize>>| usize::from(name.is_some());
        let parts = |part: &Matches| named(&part.named) + part.hits.len();
        let groups = search.groups.iter();
        let count =
            groups.map(|one| named(&one.named) + one.parts.iter().map(parts).sum::<usize>());
        (!search.running).then(|| count.sum())
    }

    pub(crate) fn search_panel(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let search = self.search.as_ref().unwrap();
        let has_words = !search.asked.words.is_empty();
        let is_here = search.scope == Scope::Here;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(Pixels::ZERO)
            .track_focus(&search.focus)
            .capture_action(cx.listener(|workspace, _: &MoveDown, window, cx| {
                if workspace.focus_search_results(window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    workspace.leave_search(window, cx);
                    cx.stop_propagation();
                    window.prevent_default();
                }
            }))
            .child(self.search_controls(search, p, cx))
            .when(is_here, |panel| {
                panel.child(self.search_here(search, has_words, p, cx))
            })
            .when(!is_here && has_words, |panel| {
                panel.child(self.search_results(search, p, cx))
            })
            .into_any_element()
    }

    fn search_controls(
        &self,
        search: &WorkspaceSearch,
        p: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let sheet = self.active_view().is_some();
        let slides = |tab: &Entity<_>| crate::documents::DocumentView::is_slides(tab.read(cx));
        let here = match (sheet, self.tabs.active()) {
            (true, _) => key("search-in-sheet"),
            (false, Some(tab)) if slides(tab) => key("search-in-slides"),
            _ => key("search-in-document"),
        };
        let folio = self.active_root(cx).is_some();
        let scopes = [
            ("search-here", Scope::Here, here, true),
            ("search-folio", Scope::Folio, key("search-in-folio"), folio),
            ("search-files", Scope::Files, key("search-in-files"), true),
        ]
        .map(|(id, scope, label, enabled)| {
            option(id, tr(label), search.scope == scope, p, cx)
                .h(metrics::control_small(cx))
                .disabled(!enabled)
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    workspace.search_in(scope, window, cx);
                }))
        });
        let is_here = search.scope == Scope::Here;
        type Turn = fn(&mut WorkspaceSearch);
        let options: [(_, bool, bool, Turn); 5] = [
            (key("find-match-case"), true, search.match_case, |search| {
                search.match_case = !search.match_case;
            }),
            (key("find-whole-word"), true, search.whole_words, |search| {
                search.whole_words = !search.whole_words;
            }),
            (key("search-names"), !is_here, search.names_only, |search| {
                search.names_only = !search.names_only;
            }),
            // What is written is what is replaced.
            (
                key("search-formulas"),
                is_here && sheet && !search.replaces,
                search.written,
                |search| search.written = !search.written,
            ),
            (key("replace"), is_here, search.replaces, |search| {
                search.replaces = !search.replaces;
            }),
        ];
        let options =
            options
                .into_iter()
                .filter(|(_, shown, ..)| *shown)
                .map(|(id, _, is_on, turn)| {
                    option(id, tr(id), is_on, p, cx).on_click(cx.listener(
                        move |workspace, _, window, cx| {
                            if let Some(search) = &mut workspace.search {
                                turn(search);
                            }
                            workspace.search_anew(window, cx);
                        },
                    ))
                });
        panel::controls(&search.input, segments(p, scopes), options, cx)
    }

    /// How far one is in what is in front, and what to put there.
    fn search_here(
        &self,
        search: &WorkspaceSearch,
        has_words: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let panel = div()
            .flex_shrink_0()
            .px(metrics::CONTROL_PAD)
            .flex()
            .flex_col();
        if !self.has_text_in_front(cx) {
            return panel.child(panel::note(tr("search-nothing-in-front"), p, cx));
        }
        let found = self.found_here(cx);
        let is_none = found.total == 0 && !found.searching;
        let replace = |id, label, all| {
            button(id, p, cx)
                .label_text(tr(label), cx)
                .disabled(is_none)
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    workspace.replace_found(all, window, cx);
                }))
        };
        let row = || div().flex().h(metrics::BAR).items_center().gap(metrics::S4);
        panel
            .when(search.replaces, |panel| {
                panel
                    .child(row().child(input(&search.replacement, cx).id("replace-input")))
                    .child(
                        row()
                            .child(replace("replace-match", "replace", false))
                            .child(replace("replace-all-matches", "replace-all", true)),
                    )
            })
            .when(has_words, |panel| {
                panel.child(progress(found, Self::find_step, p, cx))
            })
    }

    fn search_results(
        &self,
        search: &WorkspaceSearch,
        p: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let root = self.tree.as_ref().map(|tree| tree.root.as_path());
        let nowhere = match search.scope {
            Scope::Folio => search.of.is_none(),
            _ => root.is_none() && self.tabs.active_tab().is_none(),
        };
        let note = if nowhere {
            Some("search-nowhere")
        } else if search.running {
            Some("search-running")
        } else if search.more {
            Some("search-more")
        } else if search.groups.is_empty() {
            Some("search-none")
        } else {
            None
        };
        let groups = search.groups.iter().enumerate().map(|(index, group)| {
            let path = root.and_then(|root| group.path.strip_prefix(root).ok());
            let label = path.map_or_else(
                || path_name(&group.path),
                |path| path.to_string_lossy().into_owned().into(),
            );
            let start = label.len() - path_name(&group.path).len();
            let named = group.named.clone();
            let named = named.map(|named| named.start + start..named.end + start);
            let path = group.path.clone();
            let id = SharedString::from(format!("search-file-{index}"));
            let glyph = match crate::documents::is_package(&group.path) {
                true => COLOR_FOLIO,
                false => file_glyph(&path_name(&group.path)),
            };
            let file = panel::row(id.clone(), Some(glyph), label, named, p, cx)
                .font_weight(FontWeight::SEMIBOLD)
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    workspace.open_path(path.clone(), window, cx);
                    workspace.focus_document(window, cx);
                }));
            let parts = group.parts.iter().enumerate();
            let parts = parts.flat_map(|(at, part)| self.found_in_part((index, at), part, p, cx));
            std::iter::once((id, file)).chain(parts).collect()
        });
        let notes = [search.stale.then_some("search-updated"), note];
        panel::results(
            groups,
            notes.into_iter().flatten().map(tr),
            &search.input,
            &search.results_focus,
            &search.scroll,
            p,
            cx,
        )
    }

    /// The name of a part of a folio, and what was found in it.
    fn found_in_part(
        &self,
        (group, index): (usize, usize),
        part: &Matches,
        p: Palette,
        cx: &Context<Self>,
    ) -> Vec<(SharedString, Button)> {
        let mut rows = Vec::new();
        if part.location.package_path().is_some() {
            let location = part.location.clone();
            let id = SharedString::from(format!("search-part-{group}-{index}"));
            let file = location.document_file().unwrap_or_default();
            let glyph = file_glyph(&file);
            let (name, named) = (part.name.clone(), part.named.clone());
            rows.push((
                id.clone(),
                panel::row(id, Some(glyph), name, named, p, cx)
                    .text_color(p.muted)
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.open_match(&location, window, cx);
                    })),
            ));
        }
        rows.extend(part.hits.iter().enumerate().map(|(at, hit)| {
            let location = part.location.clone();
            let place = hit.at.clone();
            let fingerprint = part.fingerprint;
            let id = SharedString::from(format!("search-hit-{group}-{index}-{at}"));
            let words = Some(hit.highlight.clone());
            let row = panel::row(id.clone(), None, hit.excerpt.clone(), words, p, cx).on_click(
                cx.listener(move |workspace, _, window, cx| {
                    let place = place.clone();
                    workspace.browse(window, cx, |workspace, window, cx| {
                        workspace.go_to_match(location.clone(), fingerprint, place, window, cx);
                    });
                }),
            );
            (id, row)
        }));
        rows
    }
}

async fn scan(
    files: Vec<PathBuf>,
    matcher: &regex::Regex,
    names_only: bool,
    mut open: impl FnMut(&Location) -> Option<(String, Option<Arc<Fields>>)>,
    sheets: &Sheets,
    sender: &Sender<Update>,
) {
    let mut budget = LIMIT;
    for path in files {
        if sender.is_closed() {
            return;
        }
        let Some(location) = Location::from_path(path.clone()) else {
            continue;
        };
        let in_name = |name: &str| matcher.find(name).map(|found| found.range());
        if let Some(named) = in_name(&path_stem(&path)) {
            let _ = sender.send(Update::File(path.clone(), named)).await;
        }
        let package = Folio::open(&path).ok();
        let disk_fields = package
            .as_ref()
            .and_then(Folio::fields)
            .cloned()
            .map(Arc::new);
        let part = |part: &FolioDocument| {
            let is_sheet = part.kind() == PartKind::Sheet;
            (
                Location::folio_document(path.clone(), part.file()),
                SharedString::from(part.name().to_owned()),
                is_sheet,
            )
        };
        let is_read = |part: &&FolioDocument| part.kind() != PartKind::Other;
        let parts = package.as_ref().map(Folio::parts).unwrap_or_default();
        let mut locations: Vec<_> = match parts.is_empty() {
            true => vec![(location, SharedString::default(), false)],
            false => parts.iter().filter(is_read).map(part).collect(),
        };
        // Sheets that are not saved yet.
        for tab in sheets.open.get(&path).iter().flat_map(|open| &open.tabs) {
            if parts.iter().all(|part| part.file() != tab.file) {
                let location = Location::folio_document(path.clone(), &tab.file);
                locations.push((location, tab.name.clone().into(), true));
            }
        }
        let mut texts = None;
        for (location, name, is_sheet) in locations {
            if sender.is_closed() {
                return;
            }
            let mut matches = Matches {
                location: location.clone(),
                named: in_name(&name),
                name,
                fingerprint: [0; 32],
                hits: Vec::new(),
            };
            if names_only {
                if !send_matches(sender, matches, ControlFlow::Continue(())).await {
                    return;
                }
                continue;
            }
            if is_sheet {
                let texts = texts.get_or_insert_with(|| sheets.texts(&path));
                let file = location.document_file();
                let passages = texts.iter().flat_map(|texts| texts.iter());
                let passages = passages.filter(|(of, _)| Some(of) == file.as_ref());
                let passages = passages.flat_map(|(_, passages)| passages);
                let (hits, end) =
                    search_sheet(passages, matcher, &mut budget, || sender.is_closed());
                matches.hits = hits;
                if !send_matches(sender, matches, end).await {
                    return;
                }
                continue;
            }
            let source = open(&location).or_else(|| {
                let package = package.as_ref()?;
                let source = match location.document_file() {
                    Some(file) => package.document_text(&file).ok()?,
                    None => package.main_text().ok()?,
                };
                normalized_source(source.as_bytes())
                    .ok()
                    .map(|source| (source.into_owned(), disk_fields.clone()))
            });
            let Some((source, fields)) = source else {
                if !send_matches(sender, matches, ControlFlow::Continue(())).await {
                    return;
                }
                continue;
            };
            let is_slides = location
                .document_file()
                .is_some_and(|file| crate::documents::is_slides(&file));
            let words = location.package_path().map(|_| match is_slides {
                true => Words::Slides(VisibleText::of(&parse(&source))),
                false => Words::Document(parse(&source), fields),
            });
            let (hits, end) =
                search_part(&source, words, matcher, &mut budget, || sender.is_closed());
            matches.fingerprint = Sha256::digest(source.as_bytes()).into();
            matches.hits = hits;
            if !send_matches(sender, matches, end).await {
                return;
            }
        }
    }
}

/// Whether the search goes on after these.
async fn send_matches(sender: &Sender<Update>, matches: Matches, end: ControlFlow<bool>) -> bool {
    let is_some = matches.named.is_some() || !matches.hits.is_empty();
    if is_some && sender.send(Update::Matches(matches)).await.is_err() {
        return false;
    }
    if end == ControlFlow::Break(true) {
        let _ = sender.send(Update::Limit).await;
    }
    end.is_continue()
}

/// The words around a match, and where it is in them.
fn excerpt(text: &str, range: &Range<usize>) -> (SharedString, Range<usize>) {
    let indent = text.len() - text.trim_start().len();
    let start = text.ceil_char_boundary(range.start.saturating_sub(20));
    let start = start.max(indent.min(range.start));
    let end = text.floor_char_boundary(
        text.len()
            .min(range.end.saturating_add(90))
            .min(start + 180),
    );
    let prefix = if start > indent { "…" } else { "" };
    let suffix = if end < text.len() { "…" } else { "" };
    (
        format!("{prefix}{}{suffix}", &text[start..end]).into(),
        prefix.len() + range.start - start..prefix.len() + range.end.min(end) - start,
    )
}

/// Each cell that has the words is one place, and is shown in its row.
fn search_sheet<'a>(
    passages: impl Iterator<Item = &'a Passage>,
    matcher: &regex::Regex,
    budget: &mut usize,
    cancelled: impl Fn() -> bool,
) -> (Vec<Hit>, ControlFlow<bool>) {
    let mut hits = Vec::new();
    for passage in passages {
        if cancelled() {
            return (hits, ControlFlow::Break(false));
        }
        for (range, spot) in &passage.spots {
            let Some(found) = matcher.find(&passage.text[range.clone()]) else {
                continue;
            };
            if *budget == 0 {
                return (hits, ControlFlow::Break(true));
            }
            *budget -= 1;
            let at = match spot {
                Spot::Text(file, block, line) => {
                    let words = line.start + found.start()..line.start + found.end();
                    Spot::Text(Arc::clone(file), *block, words)
                }
                spot => spot.clone(),
            };
            let words = range.start + found.start()..range.start + found.end();
            let (excerpt, highlight) = excerpt(&passage.text, &words);
            hits.push(Hit {
                at: Place::Spot(at),
                excerpt,
                highlight,
            });
        }
    }
    (hits, ControlFlow::Continue(()))
}

/// What one reads in a part of a folio.
enum Words {
    Document(Document, Option<Arc<Fields>>),
    Slides(VisibleText),
}

fn search_part(
    source: &str,
    words: Option<Words>,
    matcher: &regex::Regex,
    budget: &mut usize,
    cancelled: impl Fn() -> bool,
) -> (Vec<Hit>, ControlFlow<bool>) {
    let mut hits = Vec::new();
    let mut line = |text: &str, map: &dyn Fn(Range<usize>) -> Range<usize>| {
        if cancelled() {
            return ControlFlow::Break(false);
        }
        for found in matcher.find_iter(text) {
            if cancelled() {
                return ControlFlow::Break(false);
            }
            if *budget == 0 {
                return ControlFlow::Break(true);
            }
            *budget -= 1;
            let range = found.range();
            let (excerpt, highlight) = excerpt(text, &range);
            hits.push(Hit {
                at: Place::Source(map(range)),
                excerpt,
                highlight,
            });
        }
        ControlFlow::Continue(())
    };
    let mut lines = |text: &str, map: &dyn Fn(Range<usize>) -> Range<usize>| {
        let mut start = 0;
        text.split_inclusive('\n').try_for_each(|text| {
            let base = start;
            start += text.len();
            line(text.strip_suffix('\n').unwrap_or(text), &|range| {
                map(base + range.start..base + range.end)
            })
        })
    };
    let end = match words {
        Some(Words::Slides(visible)) => lines(visible.text(), &|range| visible.source(range)),
        None => lines(source, &|range| range),
        Some(Words::Document(document, fields)) => {
            visit_visible_lines(document, fields, |visible| {
                line(visible.text(), &|range| visible.source_range(range))
            })
        }
    };
    (hits, end)
}

#[cfg(test)]
mod tests {
    use std::{
        cell::Cell,
        future::Future,
        pin::pin,
        task::{Context as TaskContext, Poll, Waker},
    };

    use super::*;

    fn source_of(hit: &Hit) -> Range<usize> {
        match &hit.at {
            Place::Source(range) => range.clone(),
            Place::Spot(spot) => panic!("{spot:?} is in a sheet"),
        }
    }

    fn no_sheets() -> Sheets {
        Sheets {
            read: ReadSheets::default(),
            open: HashMap::new(),
        }
    }

    #[::core::prelude::v1::test]
    fn sheets_are_searched_as_they_show_their_cells() {
        let mut package = Package::default();
        package.tabs = vec![sheet_format::TabFile {
            file: "Terms.fsheet".into(),
            name: "Terms".into(),
            text: "::: text About\nThe price.\n:::\n\n::: grid Terms\nB2 {format=\"£#,##0\"}\n\n| Profit | 450\n| Price | =B1*2000\n:::\n".into(),
            ..Default::default()
        }];
        let sheets = Sheets {
            open: [(PathBuf::from("A.folio"), package)].into(),
            ..no_sheets()
        };
        let texts = sheets.texts(Path::new("A.folio")).unwrap();
        let find = |query: &str| {
            let matcher = shell::find::matcher(query, false, false).unwrap();
            let (hits, _) = search_sheet(texts[0].1.iter(), &matcher, &mut 10, || false);
            let hits = hits.into_iter().map(|hit| {
                let Place::Spot(spot) = hit.at else {
                    panic!("not in a sheet");
                };
                (spot, hit.excerpt.to_string())
            });
            hits.collect::<Vec<_>>()
        };
        let cell =
            |row, column| Spot::Cells("Terms".into(), sheet_format::Cells::cell(row, column));
        assert_eq!(find("900,000"), [(cell(2, 2), "Price · £900,000".into())]);
        assert_eq!(
            find("price"),
            [
                (
                    Spot::Text("Terms.fsheet".into(), 0, 4..9),
                    "The price.".into()
                ),
                (cell(2, 1), "Price · £900,000".into()),
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn visible_matches_map_across_markup_and_keep_the_original_case() {
        let source = "**Pay**ment payments payment. {{deal.buyer}}\n[Payment](https://payment.test)\n\n|= Pay**ment** |= More |\n";
        let search = |case, word| {
            let matcher = shell::find::matcher("payment", case, word).unwrap();
            let mut budget = LIMIT;
            let (hits, end) = search_part(
                source,
                Some(Words::Document(parse(source), None)),
                &matcher,
                &mut budget,
                || false,
            );
            assert!(end.is_continue());
            hits.into_iter()
                .map(|hit| {
                    (
                        source[source_of(&hit)].to_owned(),
                        hit.excerpt[hit.highlight].to_owned(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let pairs = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(source, visible)| (source.to_string(), visible.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            search(false, true),
            pairs(&[
                ("Pay**ment", "Payment"),
                ("payment", "payment"),
                ("Payment", "Payment"),
                ("Pay**ment", "Payment"),
            ])
        );
        assert_eq!(search(true, true), pairs(&[("payment", "payment")]));
        assert_eq!(search(false, false).len(), 5);
        let matcher = shell::find::matcher("Acme", false, false).unwrap();
        let fields = Fields::from_json(br#"{"deal.buyer": "Acme"}"#).unwrap();
        let (hits, _) = search_part(
            source,
            Some(Words::Document(parse(source), Some(Arc::new(fields)))),
            &matcher,
            &mut 1,
            || false,
        );
        assert_eq!(&source[source_of(&hits[0])], "{{deal.buyer}}");
        assert_eq!(hits[0].excerpt[hits[0].highlight.clone()], *"Acme");

        let matcher = shell::find::matcher("payment", false, true).unwrap();
        let (hits, _) = search_part(source, None, &matcher, &mut 10, || false);
        assert_eq!(hits.len(), 3); // raw text also matches the link destination
    }

    #[::core::prelude::v1::test]
    fn cancellation_and_cap_stop_the_current_document() {
        let matcher = shell::find::matcher("payment", false, true).unwrap();
        let source = "Payment payment.\n".repeat(LIMIT);
        let mut budget = LIMIT;
        let (hits, end) = search_part(&source, None, &matcher, &mut budget, || false);
        assert_eq!(hits.len(), LIMIT);
        assert_eq!(end, ControlFlow::Break(true));

        let (hits, end) = search_part("payment", None, &matcher, &mut 1, || false);
        assert_eq!(hits.len(), 1);
        assert!(end.is_continue());

        let checks = Cell::new(0);
        let mut budget = LIMIT;
        let (hits, end) = search_part(
            &source,
            Some(Words::Document(parse(&source), None)),
            &matcher,
            &mut budget,
            || {
                checks.set(checks.get() + 1);
                checks.get() == 5
            },
        );
        assert_eq!(hits.len(), 2);
        assert_eq!(end, ControlFlow::Break(false));
    }

    #[::core::prelude::v1::test]
    fn scanner_groups_ordered_documents_and_releases_a_cancelled_stream() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Contract.folio");
        let mut package = Folio::create(&path, "Payment").unwrap();
        let mut entries = package.documents().to_vec();
        for file in ["terms.fdoc", "schedule.fdoc"] {
            entries.push(folio_package::FolioDocument::new(file.into()).unwrap());
        }
        package
            .write_documents(
                &entries,
                &[
                    ("terms.fdoc", b"**pay**ment"),
                    ("schedule.fdoc", b"Payment Schedule"),
                ],
                None,
            )
            .unwrap();
        let copy = directory.path().join("Copy.folio");
        package.save_copy(&copy, None).unwrap();
        let matcher = shell::find::matcher("payment", false, true).unwrap();
        let (sender, receiver) = async_channel::unbounded();
        let mut cx = TaskContext::from_waker(Waker::noop());
        let files = index_documents(Some(directory.path().to_owned()), Vec::new(), || false);
        assert_eq!(
            pin!(scan(
                files.clone(),
                &matcher,
                false,
                |_| None,
                &no_sheets(),
                &sender
            ))
            .poll(&mut cx),
            Poll::Ready(()),
        );
        let locations = std::iter::from_fn(|| receiver.try_recv().ok())
            .map(|update| {
                let Update::Matches(matches) = update else {
                    panic!("unexpected cap")
                };
                assert_eq!(matches.hits.len(), 1);
                matches.location
            })
            .collect::<Vec<_>>();
        assert_eq!(locations.len(), 6);
        for (root, found) in [(path, &locations[..3]), (copy, &locations[3..])] {
            assert!(
                found
                    == [
                        Location::Folio(root.clone()),
                        Location::folio_document(root.clone(), "terms.fdoc"),
                        Location::folio_document(root, "schedule.fdoc"),
                    ]
            );
        }
        // A sheet that somebody added is found before the folio is saved.
        let mut added = Package::default();
        added.tabs = vec![sheet_format::TabFile {
            file: "New.fsheet".into(),
            name: "New".into(),
            text: "::: text About\nA payment.\n:::\n".into(),
            ..Default::default()
        }];
        let sheets = Sheets {
            open: [(files[0].clone(), added)].into(),
            ..no_sheets()
        };
        let (sender, receiver) = async_channel::unbounded();
        let mut scan_one = pin!(scan(
            files[..1].to_vec(),
            &matcher,
            false,
            |_| None,
            &sheets,
            &sender
        ));
        assert_eq!(scan_one.as_mut().poll(&mut cx), Poll::Ready(()));
        let found = std::iter::from_fn(|| receiver.try_recv().ok());
        assert!(found.into_iter().any(|update| matches!(
            update,
            Update::Matches(matches) if matches.name == "New" && matches.hits.len() == 1
        )));

        let (sender, receiver) = async_channel::bounded(1);
        let sheets = no_sheets();
        let mut scan = pin!(scan(files, &matcher, false, |_| None, &sheets, &sender));
        assert_eq!(scan.as_mut().poll(&mut cx), Poll::Pending);
        assert!(matches!(receiver.try_recv(), Ok(Update::Matches(_))));
        drop(receiver);
        assert_eq!(scan.poll(&mut cx), Poll::Ready(()));
        assert!(sender.is_closed());
    }
}
