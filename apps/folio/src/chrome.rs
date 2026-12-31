use fluent_bundle::FluentArgs;
use gpui_kit::{
    component::{
        Selectable,
        button::Button,
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};
use std::path::Path;

use shell::title_bar::{TabElement, TitleTab, title_action, title_button};
pub(crate) use shell::widgets::{
    ButtonLabel, CommandIcon, banner, button, color_item, focus_outline, icon, input,
    menu_icon_slot, primary_button, shows_focus, tooltip,
};
use shell::widgets::{MenuTrigger as _, picture_item};
use shell::workspace::{self, WindowTabs, path_items, path_text, status_bar};
pub(crate) use shell::workspace::{PathAction, reveal_label};

use shell::panels::SidebarSide;

use crate::{
    books::OpenBook,
    commands::Command,
    documents::{DocumentView, Location, Mode, path_stem},
    fields::tab_title,
    l10n::{tr, tr_args},
    metrics,
    output::Place,
    palette::{CommandFamily, Palette},
    preferences::{Settings, SettingsFile},
    tabs::TabId,
    ui_assets::{
        COLOR_DOCUMENT_TEXT, COLOR_FIELDS, COLOR_FOLIO, COLOR_IMAGE, COLOR_SLIDES, COLOR_TABLE,
        COLOR_TEMPLATE, regular,
    },
    workspace::Workspace,
    zoom::ZoomOf,
};

pub(crate) fn command_button(
    command: Command,
    glyph: Option<CommandIcon>,
    p: Palette,
    cx: &App,
) -> Button {
    command_control(command, p, cx)
        .when_some(glyph, |button, glyph| {
            button.child(glyph.render(metrics::ICON))
        })
        .when(glyph.is_none(), |button| {
            button.label_text(command.label(), cx)
        })
}

pub(crate) fn command_control(command: Command, p: Palette, cx: &App) -> Button {
    let action = command.action();
    let label = command.label();
    button(SharedString::from(action.name()), p, cx)
        .accessibility_label(label.clone())
        .tooltip_with_action(label, &*action, None)
        .on_click(move |_, window, cx| window.dispatch_action(command.action(), cx))
}

pub(crate) fn sheet_tab_id(name: &'static str, book: EntityId, sheet: u32) -> ElementId {
    let sheet = SharedString::from(sheet.to_string());
    (ElementId::from((name, book)), sheet).into()
}

/// Where a part of a folio is.
fn part_location(folio: &str, part: &str) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("folio", folio);
    args.set("document", part);
    tr_args("folio-document-location", &args)
}

/// What a new folio starts with.
fn new_folio_menu(menu: PopupMenu) -> PopupMenu {
    let item = |menu: PopupMenu, (glyph, command): (&'static str, Command)| {
        menu.item(picture_item(glyph, command.label()).action(command.action()))
    };
    let menu = [
        (COLOR_FOLIO, Command::NewFolio),
        (COLOR_TEMPLATE, Command::NewFromTemplate),
    ]
    .into_iter()
    .fold(menu, item);
    [
        (COLOR_DOCUMENT_TEXT, Command::NewDocument),
        (COLOR_TABLE, Command::NewSheet),
        (COLOR_SLIDES, Command::NewPresentation),
    ]
    .into_iter()
    .fold(menu.separator(), item)
}

fn rename_item(tab: TabId, workspace: &WeakEntity<Workspace>, p: Palette) -> PopupMenuItem {
    let workspace = workspace.clone();
    let command = Command::RenameExplorerDocument;
    PopupMenuItem::new(command.label())
        .when_some(command.icon(p), |item, icon| item.icon(icon.menu()))
        .on_click(move |_, window, cx| {
            let rename = |workspace: &mut Workspace, cx: &mut Context<Workspace>| {
                workspace.activate_tab(tab, window, cx);
                workspace.rename_in_tab(tab, window, cx);
            };
            workspace.update(cx, rename).ok();
        })
}

fn close_item(tab: TabId, workspace: &WeakEntity<Workspace>, p: Palette) -> PopupMenuItem {
    let workspace = workspace.clone();
    let command = Command::CloseTab;
    PopupMenuItem::new(command.label())
        .when_some(command.icon(p), |item, icon| item.icon(icon.menu()))
        .on_click(move |_, window, cx| {
            let close = |workspace: &mut Workspace, cx: &mut Context<Workspace>| {
                workspace.close_view_tab(tab, window, cx)
            };
            workspace.update(cx, close).ok();
        })
}

impl Workspace {
    pub(crate) fn titlebar(&self, p: Palette, cx: &Context<Self>) -> WindowTabs<TabId> {
        let tabs = self
            .tabs
            .order()
            .map(|tab_id| self.title_tab(tab_id, p, cx))
            .collect();
        let control = |command: Command, enabled| {
            title_action(
                SharedString::from(command.action().name()),
                command.label(),
                command.glyph().unwrap(),
                command.action(),
                enabled,
                p,
                cx,
            )
            .into_any_element()
        };
        let leading = [Command::Back, Command::Forward]
            .map(|command| control(command, self.can_navigate(command == Command::Forward)))
            .into();
        let focus = self.focus.clone();
        let new_folio = title_button("new-tab", p, cx)
            .size(metrics::control_small(cx))
            .p(Pixels::ZERO)
            .accessibility_label(tr("new-folio-with"))
            .tooltip(tr("new-folio-with"))
            .child(icon(regular::ADD, metrics::ICON, p.title_ink))
            .menu_trigger()
            .dropdown_menu(move |menu, _, _| new_folio_menu(menu.action_context(focus.clone())));
        let update = self.update_ready(cx).then(|| {
            workspace::restart_button(tr("update-ready-tooltip"), p, cx)
                .on_click(cx.listener(|workspace, _, window, cx| {
                    workspace.restart_to_update(window, cx);
                }))
                .into_any_element()
        });
        #[cfg(target_os = "windows")]
        let app_menu = Some(self.windows_menu(p, cx).into_any_element());
        #[cfg(not(target_os = "windows"))]
        let app_menu = None;
        WindowTabs {
            tabs,
            active: self.tabs.active_tab(),
            app_menu,
            leading,
            trailing: vec![new_folio.into_any_element()],
            update,
            close_action: Command::CloseTab.action(),
        }
    }

    /// The colour of what a tab has: sheets are green, slides orange and all
    /// else is blue, as in the icon of the app.
    fn tab_kind(&self, tab: TabId, cx: &App) -> CommandFamily {
        match tab {
            TabId::Sheet(..) => CommandFamily::Green,
            TabId::Document(id)
                if self
                    .tabs
                    .get(id)
                    .is_some_and(|tab| tab.read(cx).is_slides()) =>
            {
                CommandFamily::Orange
            }
            _ => CommandFamily::Blue,
        }
    }

    fn title_tab(&self, tab_id: TabId, p: Palette, cx: &Context<Self>) -> TitleTab<TabId> {
        let document = tab_id.document().and_then(|id| self.tabs.get(id));
        let document = document.map(|tab| tab.read(cx));
        let book = match tab_id {
            TabId::Sheet(id, _) => self.book(id),
            _ => None,
        };
        let is_document = matches!(tab_id, TabId::Document(_));
        let title = self.view_tab_title(tab_id, cx);
        let (element, close): (ElementId, ElementId) = match tab_id {
            TabId::Document(id) => (("tab", id).into(), ("close-tab", id).into()),
            TabId::Fields(id) => (("fields-tab", id).into(), ("close-fields-tab", id).into()),
            TabId::Properties(id) => (
                ("properties-view-tab", id).into(),
                ("close-properties-tab", id).into(),
            ),
            TabId::Image(_, key) => (
                ElementId::NamedInteger("image-tab".into(), key),
                ElementId::NamedInteger("close-image-tab".into(), key),
            ),
            TabId::Sheet(id, sheet) => (
                sheet_tab_id("sheet-tab", id, sheet),
                sheet_tab_id("close-sheet-tab", id, sheet),
            ),
        };
        let kind = self.tab_kind(tab_id, cx);
        // As the Explorer has it.
        let glyph = match tab_id {
            TabId::Sheet(..) => COLOR_TABLE,
            TabId::Fields(_) => COLOR_FIELDS,
            TabId::Image(..) => COLOR_IMAGE,
            TabId::Document(_) if kind == CommandFamily::Orange => COLOR_SLIDES,
            TabId::Document(_) => COLOR_DOCUMENT_TEXT,
            TabId::Properties(_) => regular::DOCUMENT_SETTINGS,
        };
        let is_tracking = is_document && document.is_some_and(|doc| doc.tracking.is_some());
        let path = document
            // One that was not saved yet is nowhere that somebody looks for it.
            .filter(|doc| is_document && doc.staged_folio.is_none())
            .and_then(|document| {
                document
                    .folio_path()
                    .or_else(|| document.path().map(Path::to_owned))
            })
            .or_else(|| {
                let book = book.filter(|book| book.staged.is_none())?;
                Some(book.root().to_owned())
            });
        let workspace = cx.weak_entity();
        let can_rename = self.named_by_tab(tab_id, cx).is_some();
        TitleTab {
            id: tab_id,
            element,
            close,
            tooltip: match (document, book) {
                (Some(document), _) => self.view_tab_tooltip(tab_id, document, &title, cx),
                (_, Some(book)) => {
                    let folio = match &book.staged {
                        Some(stage) => stage.name(),
                        None => self.folio_place(book.root()),
                    };
                    match book.name() == title {
                        true => folio,
                        false => part_location(&folio, &title),
                    }
                }
                _ => title.clone(),
            },
            title,
            dirty: document.is_some_and(|doc| doc.dirty)
                || book.is_some_and(|book| book.is_dirty(cx)),
            sign: CommandIcon::new(glyph, kind, p),
            badges: is_tracking
                .then_some(regular::DOCUMENT_EDIT)
                .into_iter()
                .collect(),
            file: self.named_folio(tab_id, cx),
            rename: self.tab_rename_control(tab_id, cx),
            contents: (self.tabs.active_tab() == Some(tab_id))
                .then(|| self.tab_contents(tab_id, cx))
                .flatten(),
            draggable: !self.is_renaming(tab_id),
            wrap: Some(Box::new(move |tab: TabElement| {
                tab.context_menu(move |menu, _, _| {
                    let menu = match can_rename {
                        true => menu.item(rename_item(tab_id, &workspace, p)).separator(),
                        false => menu,
                    };
                    let menu = match &path {
                        Some(path) => path_items(menu, path, p, &workspace).separator(),
                        None => menu,
                    };
                    menu.item(close_item(tab_id, &workspace, p))
                })
                .into_any_element()
            })),
        }
    }

    pub(crate) fn folio_name(document: &DocumentView) -> Option<SharedString> {
        if let Some(stage) = &document.staged_folio {
            return Some(stage.name());
        }
        if document.location.is_none() {
            return Some(tr("untitled"));
        }
        document
            .location
            .as_ref()
            .and_then(Location::package_path)
            .map(path_stem)
    }

    pub(crate) fn document_name<'a>(
        &self,
        document: &'a DocumentView,
        cx: &App,
    ) -> Option<&'a SharedString> {
        let root = document.folio_path()?;
        (self.part_count(&root, document.part_count, cx) > 1).then_some(&document.title)
    }

    /// How many documents and sheets a folio has.
    fn part_count(&self, root: &Path, known: usize, cx: &App) -> usize {
        let count = self.explorer.part_count(root).unwrap_or(known);
        // A sheet that was just added is only in its book.
        let book = self.books.iter().find(|book| book.root() == root);
        book.map_or(count, |book| count.max(book.part_count(cx)))
    }

    /// The name of the folio of a tab that has only the name of its part, while other folios are
    /// open too.
    fn named_folio(&self, tab: TabId, cx: &App) -> Option<SharedString> {
        let root = self.root_of(tab.part(), cx)?;
        let mut roots = (self.tabs.order()).filter_map(|tab| self.root_of(tab.part(), cx));
        if roots.all(|other| other == root) {
            return None;
        }
        let name = match tab {
            TabId::Sheet(id, _) => self.book(id)?.name(),
            TabId::Document(id) => Self::folio_name(self.tabs.get(id)?.read(cx))?,
            _ => return None,
        };
        (name != self.view_tab_title(tab, cx)).then_some(name)
    }

    pub(crate) fn is_only_sheet(&self, book: &OpenBook, cx: &App) -> bool {
        self.part_count(book.root(), book.part_count(cx), cx) < 2
    }

    /// A sheet by its name, or by its folio's where that has nothing else.
    fn sheet_title(&self, id: EntityId, sheet: u32, cx: &App) -> Option<SharedString> {
        let book = self.book(id)?;
        let (name, _) = book.sheet(sheet, cx)?;
        let alone = self.is_only_sheet(book, cx);
        Some(if alone { book.name() } else { name })
    }

    pub(crate) fn view_tab_title(&self, id: TabId, cx: &App) -> SharedString {
        let document = |id| self.tabs.get(id).unwrap().read(cx);
        let document_title = |document: &DocumentView| {
            self.document_name(document, cx)
                .cloned()
                .or_else(|| Self::folio_name(document))
                .unwrap_or_else(|| document.title.clone())
        };
        match id {
            TabId::Document(id) if self.tabs.is_unavailable(id) => {
                let mut args = FluentArgs::new();
                args.set("title", document(id).title.as_ref());
                tr_args("session-unavailable-tab", &args)
            }
            TabId::Document(id) => document_title(document(id)),
            TabId::Fields(id) => tab_title(
                &Self::folio_name(document(id)).unwrap_or_else(|| document(id).title.clone()),
                self.file_of_fields(id),
            ),
            TabId::Properties(id) => {
                let document = document(id);
                let name = Self::folio_name(document)
                    .or_else(|| document.path().map(path_stem))
                    .unwrap_or_else(|| document.title.clone());
                let mut args = FluentArgs::new();
                args.set("document", name.to_string());
                tr_args("properties-tab-title", &args)
            }
            TabId::Image(_, key) => self.tabs.image(key).unwrap().title(),
            TabId::Sheet(id, sheet) => self.sheet_title(id, sheet, cx).unwrap_or_default(),
        }
    }

    fn view_tab_tooltip(
        &self,
        id: TabId,
        document: &DocumentView,
        title: &SharedString,
        cx: &App,
    ) -> SharedString {
        if !matches!(id, TabId::Document(_)) {
            return title.clone();
        }
        if self.tabs.is_unavailable_tab(id) {
            return document.notice.clone().unwrap_or_else(|| title.clone());
        }
        let path = document
            .location
            .as_ref()
            .map(|location| location.package_path().unwrap_or_else(|| location.path()));
        let place = match (&document.staged_folio, path) {
            (Some(stage), _) => stage.name(),
            (None, Some(path)) => self.folio_place(path),
            (None, None) => return title.clone(),
        };
        match self.document_name(document, cx) {
            Some(name) => part_location(&place, name),
            None => place,
        }
    }

    /// Where a folio is. The file of a room is only for the app.
    fn folio_place(&self, root: &Path) -> SharedString {
        match self.room(root) {
            Some(room) => room.title(),
            None => path_text(root),
        }
    }

    /// What is about what is in front, at the end of the names of the ribbon.
    pub(crate) fn page_controls(&self, p: Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let share = self.room_to_share(cx).map(|_| share_button(p, cx));
        let is_plain = self.is_plain(cx);
        let switcher = is_plain.map(|is_plain| text_switcher(is_plain, p, cx));
        let output = is_plain.map(|_| {
            let is_on = (self.output_in_front(cx)).is_some_and(|(_, place)| place.is_some());
            output_button(is_on, p, cx)
        });
        let controls = [self.render_people(p, cx), share, switcher, output];
        controls.into_iter().flatten().collect()
    }

    /// Whether what is in front shows its plain text. None if there is only one way to write it.
    fn is_plain(&self, cx: &App) -> Option<bool> {
        if let Some(book) = self.active_book() {
            return Some(book.view.read(cx).is_plain());
        }
        let document = self.tabs.active().map(|tab| tab.read(cx))?;
        let is_written = !self.tabs.showing_auxiliary() && !document.is_plain_file();
        is_written.then_some(document.text_mode == Mode::PlainText)
    }

    /// The state and size of the text. Beside it, under the output, its size.
    pub(crate) fn statusbar(
        &self,
        sheet: Option<(Option<SharedString>, Vec<AnyElement>)>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (sheet_notice, sheet_parts) = match sheet {
            Some((notice, parts)) => (notice, Some(parts)),
            None => (None, None),
        };
        let document = self.tabs.active().map(|tab| tab.read(cx));
        let document_stats = document.filter(|_| !self.tabs.showing_auxiliary());
        let state = document_stats
            .and_then(|document| document.recovery_notice.clone())
            .or(sheet_notice)
            .or_else(|| SettingsFile::error(cx))
            .or_else(|| self.status.clone())
            .or_else(|| self.room_status(cx))
            .or_else(|| Some(self.active_book()?.state(cx)))
            .or_else(|| {
                document.map(|document| {
                    if let Some(notice) = &document.notice {
                        notice.clone()
                    } else if document.dirty {
                        tr("unsaved")
                    } else if document.location.is_none() || document.staged_folio.is_some() {
                        tr("draft")
                    } else {
                        tr("saved")
                    }
                })
            });
        let row = status_bar(p, state, cx).when_some(sheet_parts, |row, parts| {
            self.with_zooms(row.children(parts), p, window, cx)
        });
        row.when_some(document_stats, |row, document| {
            let mut position = FluentArgs::new();
            let editor = document.editor.read(cx);
            let offset = editor.selections()[0].head;
            let snapshot = editor.snapshot();
            let point = snapshot.offset_to_point(offset);
            let column: usize = snapshot
                .text_for_range(offset - point.column as usize..offset)
                .map(|chunk| chunk.chars().count())
                .sum();
            // The lines of headers and footers have no number.
            let line = document.syntax.lines.place(point.row as usize);
            position.set("line", line.unwrap_or_default());
            position.set("column", column + 1);
            row.when_some(
                document
                    .review
                    .as_ref()
                    .filter(|_| document.tracking.is_none()),
                |row, review| {
                    row.child(
                        div()
                            .min_w(Pixels::ZERO)
                            .max_w(metrics::STATUS_TEXT_MAX_WIDTH)
                            .truncate()
                            .child(review.status()),
                    )
                },
            )
            .map(|row| match document.slide_in_view() {
                Some((slide, count)) => {
                    let mut args = FluentArgs::new();
                    args.set("slide", slide.unwrap_or_default());
                    args.set("count", count);
                    row.child(match slide {
                        Some(_) => tr_args("slides-in-view", &args),
                        None => tr("slides-hidden"),
                    })
                }
                // It makes room for the size of the text, which one can change here.
                None => row.child(
                    div()
                        .flex()
                        .gap(metrics::S12)
                        .min_w(Pixels::ZERO)
                        .overflow_hidden()
                        .when(document.mode != Mode::Output, |row| {
                            row.child(match line {
                                Some(_) => tr_args("cursor-position", &position),
                                None => tr_args("cursor-in-header", &position),
                            })
                        })
                        .child(word_count(document, self.tabs.active().expect("a tab"), cx)),
                ),
            })
            .map(|row| self.with_zooms(row, p, window, cx))
        })
    }

    /// The size of each side that shows, under it.
    fn with_zooms(&self, row: Div, p: Palette, window: &Window, cx: &Context<Self>) -> Div {
        let place = self.output_in_front(cx).and_then(|(_, place)| place);
        let zoom = |of| self.zoom_control(of, p, cx);
        match place {
            None => row.child(zoom(ZoomOf::Text)),
            Some(Place::Window) => row.child(zoom(ZoomOf::Pages)),
            Some(Place::Beside) => row.child(zoom(ZoomOf::Text)).child(
                div()
                    .w(self.output_side(window, cx) - metrics::PANEL_PAD)
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .child(zoom(ZoomOf::Pages)),
            ),
        }
    }

    #[cfg(debug_assertions)]
    pub(crate) fn watch_restart_click(
        trigger: std::path::PathBuf,
        window: &Window,
        cx: &Context<Self>,
    ) {
        cx.spawn_in(window, async move |entity, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                if !matches!(
                    cx.update(|window, cx| {
                        let Ok(ready) =
                            entity.read_with(cx, |workspace, cx| workspace.update_ready(cx))
                        else {
                            return true;
                        };
                        if !ready || std::fs::remove_file(&trigger).is_err() {
                            return false;
                        }
                        let _ = entity.update(cx, |workspace, cx| {
                            workspace.restart_to_update(window, cx);
                        });
                        true
                    }),
                    Ok(false)
                ) {
                    break;
                }
            }
        })
        .detach();
    }

    #[cfg(target_os = "windows")]
    fn windows_menu(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        workspace::windows_menu(tr("app-name"), p, cx, move |menu, window, cx| {
            crate::commands::MENUS
                .iter()
                .fold(menu, |menu, (label, commands)| {
                    let focus = focus.clone();
                    menu.submenu(tr(label), window, cx, move |menu, window, cx| {
                        let menu = commands.iter().fold(
                            menu.action_context(focus.clone()),
                            |menu, command| {
                                menu.item(command.popup_item(command.label(), p).when(
                                    command.glyph().is_none(),
                                    |item| {
                                        item.icon(
                                            menu_icon_slot(gpui_kit::component::Icon::empty()),
                                        )
                                    },
                                ))
                            },
                        );
                        if *label == "view" {
                            menu.submenu_with_icon(
                                Some(menu_icon_slot(gpui_kit::component::Icon::empty())),
                                tr("reading-width"),
                                window,
                                cx,
                                move |menu, _, _| {
                                    Command::TEXT_WIDTHS
                                        .iter()
                                        .fold(menu, |menu, (command, _)| {
                                            menu.item(command.popup_item(command.label(), p))
                                        })
                                },
                            )
                        } else {
                            menu
                        }
                    })
                })
        })
    }
}

pub(crate) fn side_toggle(side: SidebarSide, p: Palette, cx: &App) -> Button {
    let panels = &cx.global::<Settings>().panels;
    let command = match side {
        SidebarSide::Left => Command::ShowFiles,
        SidebarSide::Right => Command::ToggleSidebar,
    };
    shell::panels::side_toggle(
        panels.columns().at(side),
        panels.can_open(side),
        command_control(command, p, cx),
        command.glyph().unwrap(),
        p,
        cx,
    )
}

/// Beside the people who are there.
fn share_button(p: Palette, cx: &App) -> AnyElement {
    primary_button("share", p, cx)
        .h(metrics::control_small(cx))
        .px(metrics::S12)
        .mr(metrics::S4)
        .label_text(Command::Share.label(), cx)
        .on_click(|_, window, cx| window.dispatch_action(Command::Share.action(), cx))
        .into_any_element()
}

/// How a text, a sheet or a presentation is written.
fn text_switcher(is_plain: bool, p: Palette, cx: &App) -> AnyElement {
    let modes = [
        (Command::ShowPlainText, is_plain),
        (Command::ShowRichText, !is_plain),
    ];
    let modes = modes.map(|(command, is_on)| {
        let control = command_control(command, p, cx);
        (control, command.glyph().unwrap(), is_on)
    });
    workspace::view_switcher(modes, p).into_any_element()
}

/// Whether what it comes out as shows.
fn output_button(is_on: bool, p: Palette, cx: &App) -> AnyElement {
    command_control(Command::ToggleOutput, p, cx)
        .size(metrics::control_small(cx))
        .p(Pixels::ZERO)
        .toggled(is_on)
        .when(is_on, |button| button.bg(p.rail_active).selected(true))
        .child(icon(
            Command::ToggleOutput.glyph().unwrap(),
            metrics::ICON,
            p.ink,
        ))
        .into_any_element()
}

#[cfg(test)]
thread_local! {
    pub(crate) static DISK_REVEALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reveal_on_disk(_: &Path) -> std::io::Result<()> {
    DISK_REVEALS.with(|count| count.set(count.get() + 1));
    Ok(())
}

#[cfg(not(test))]
pub(crate) use shell::fs::reveal_on_disk;

/// The words of the text, and of what is selected of it. The letters are there on hover.
fn word_count(document: &DocumentView, view: &Entity<DocumentView>, cx: &App) -> impl IntoElement {
    let chosen = document.count_chosen(cx);
    let mut args = FluentArgs::new();
    args.set("count", document.syntax.words);
    args.set("chosen", chosen.words);
    let words = match chosen.letters {
        0 => tr_args("word-count", &args),
        _ => tr_args("words-chosen", &args),
    };
    let view = view.downgrade();
    div()
        .id("word-count")
        .test_support()
        .child(words)
        .tooltip(move |window, cx| {
            let count = view.upgrade().map(|view| {
                let document = view.read(cx);
                match document.count_chosen(cx) {
                    crate::syntax::Count { letters: 0, .. } => document.count_all(cx),
                    chosen => chosen,
                }
            });
            let count = count.unwrap_or_default();
            let mut args = FluentArgs::new();
            args.set("count", count.letters + count.spaces);
            args.set("letters", count.letters);
            tooltip(tr_args("letters-count", &args), cx).build(window, cx)
        })
}

#[cfg(test)]
mod tests {
    use super::{TabId, Workspace};
    use crate::{
        explorer::document_id,
        tests::{open_workspace, update},
    };
    use folio_package::{Folio, FolioDocument};
    use gpui_kit::{AppContext, TestAppContext, test::TestWindowExt};

    #[gpui_kit::test]
    fn folio_tabs_use_the_container_or_document_name_and_show_its_location(
        cx: &mut TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let folder = dunce::canonicalize(directory.path()).unwrap();
        let single = folder.join("Mutual NDA.folio");
        Folio::create(&single, "NDA").unwrap();
        let multiple = folder.join("Services Agreement.folio");
        let mut folio = Folio::create(&multiple, "Agreement").unwrap();
        let mut agreement = folio.documents()[0].clone();
        agreement.rename("Agreement").unwrap();
        let schedule = FolioDocument::new("Schedule 1.FDOC".into()).unwrap();
        folio
            .write_documents(
                &[agreement, schedule],
                &[("Schedule 1.FDOC", b"Fees")],
                None,
            )
            .unwrap();

        let (window, workspace) = open_workspace(cx, &folder.join("data"));
        let (nda, agreement, schedule) = update(cx, window, &workspace, |workspace, window, cx| {
            // The initially collapsed Explorer has no metadata cache for these tabs.
            workspace.open_path(single.clone(), window, cx);
            let nda = workspace.tabs.active_id().unwrap();
            workspace.open_path(multiple.clone(), window, cx);
            let agreement = workspace.tabs.active_id().unwrap();
            let schedule = workspace
                .open_folio_document(&multiple, "Schedule 1.FDOC", window, cx)
                .unwrap();
            workspace.activate(schedule, window, cx);
            (nda, agreement, schedule)
        });

        cx.read(|cx| {
            let workspace: &Workspace = workspace.read(cx);
            let view = workspace.tabs.get(schedule).unwrap().read(cx);
            let id = TabId::Document(schedule);
            let title = workspace.view_tab_title(id, cx);
            assert_eq!(
                workspace.view_tab_tooltip(id, view, &title, cx).as_ref(),
                format!("{} › Schedule 1", multiple.display())
            );
        });
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.show_contents(window, cx)
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find(("tab", nda)).label(), Some("Mutual NDA"));
            assert_eq!(window.find(("tab", agreement)).label(), Some("Agreement"));
            assert_eq!(window.find(("tab", schedule)).label(), Some("Schedule 1"));
            assert_eq!(
                window
                    .find(document_id(&multiple, "Schedule 1.FDOC"))
                    .label(),
                Some("Schedule 1")
            );
        })
        .unwrap();
    }
}
