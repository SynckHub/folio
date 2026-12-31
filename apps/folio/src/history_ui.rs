use std::{
    io,
    path::{Path, PathBuf},
};

use chrono::{Datelike, Local};
use fluent_bundle::FluentArgs;
use gpui_kit::{
    base::Disableable as _,
    component::{
        input::{InputEvent, InputState},
        menu::{DropdownMenu as _, PopupMenuItem},
    },
    prelude::*,
    *,
};

use sheet_format::Package;

use crate::{
    chrome::{ButtonLabel, button, icon, input},
    documents::{Location, StagedFolio},
    history::{self, Listing, Repository, Revision, Version},
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    review::ReviewFile,
    scrollbar::{FocusRow, PanelList},
    ui_assets::regular,
    workspace::{Overlay, Panel, Workspace},
};

#[derive(Default)]
pub(crate) struct HistoryPane {
    scroll: ScrollHandle,
    path: Option<PathBuf>,
    listing: Option<Listing>,
    load: Option<Task<()>>,
    action: Option<Task<()>>,
    error: Option<SharedString>,
}

impl HistoryPane {
    pub(crate) fn shows(&self, path: &Path) -> bool {
        self.path.as_deref() == Some(path)
    }
}

#[derive(Clone, Copy)]
enum WriteVersion {
    Commit(Repository),
    Name(u64),
}

pub(crate) struct HistoryMessage {
    tab: EntityId,
    location: Location,
    write: WriteVersion,
    input: Entity<InputState>,
    major: bool,
    _subscription: Subscription,
}

impl HistoryMessage {
    pub(crate) fn title(&self) -> &'static str {
        match self.write {
            WriteVersion::Commit(_) => key("history-save"),
            WriteVersion::Name(_) => key("history-name"),
        }
    }

    pub(crate) fn render(&self, p: Palette, cx: &Context<Workspace>) -> impl IntoElement {
        let title = tr(self.title());
        let placeholder = tr(match self.write {
            WriteVersion::Commit(_) => key("history-message"),
            WriteVersion::Name(_) => key("history-checkpoint-name"),
        });
        div()
            .flex()
            .flex_col()
            .gap(metrics::DIALOG_GAP)
            .p(metrics::DIALOG_PAD)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
            .child(
                input(&self.input, cx)
                    .id("history-message")
                    .aria_label(placeholder),
            )
            .when(matches!(self.write, WriteVersion::Name(_)), |content| {
                content.child(
                    div().child(
                        button("history-major", p, cx)
                            .label_text(tr("history-major"), cx)
                            .toggled(self.major)
                            .when(self.major, |button| button.bg(p.selection))
                            .on_click(cx.listener(|workspace, _, _, cx| {
                                if let Some(Overlay::History(message)) = &mut workspace.overlay {
                                    message.major = !message.major;
                                    cx.notify();
                                }
                            })),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(metrics::S4)
                    .child(
                        button("cancel-history-message", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.dismiss_overlay(window, cx);
                            })),
                    )
                    .child(
                        button("confirm-history-message", p, cx)
                            .label_text(title, cx)
                            .disabled(self.input.read(cx).value().trim().is_empty())
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.confirm_history_message(window, cx);
                            })),
                    ),
            )
    }
}

impl Workspace {
    /// What is in front, if its file can have versions. Sheets are known by
    /// their book.
    fn history_target(&self, cx: &App) -> Option<(EntityId, Location)> {
        if let Some((id, sheet)) = self.tabs.active_sheet() {
            let book = self.book(id).filter(|book| book.staged.is_none())?;
            let (_, file) = book.sheet(sheet, cx)?;
            return Some((id, Location::folio_document(book.root().to_owned(), &file)));
        }
        let tab = self.tabs.active()?;
        let view = tab.read(cx);
        let location = view
            .location
            .clone()
            .filter(|_| view.staged_folio.is_none())?;
        Some((tab.entity_id(), location))
    }

    fn history_location(&self, cx: &App) -> Option<Location> {
        self.history_target(cx).map(|(_, location)| location)
    }

    pub(crate) fn sync_history_pane(&mut self, window: &Window, cx: &mut Context<Self>) {
        let path = if self.panel_visible(Panel::History, cx) {
            self.history_location(cx)
                .map(|location| location.path().to_owned())
        } else {
            None
        };
        if path != self.history_pane.path {
            self.history_pane.path = path;
            self.history_pane.listing = None;
            self.history_pane.load = None;
            self.history_pane.error = None;
            self.refresh_history_pane(window, cx);
        }
    }

    pub(crate) fn refresh_history_pane(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(path) = self.history_pane.path.clone() else {
            return;
        };
        self.history_pane.error = None;
        let read = cx.background_spawn(async move { history::list(&path) });
        self.history_pane.load = Some(cx.spawn_in(window, async move |entity, cx| {
            let result = read.await;
            let _ = entity.update(cx, |workspace, cx| {
                workspace.finish_history_load(result, cx)
            });
        }));
        cx.notify();
    }

    fn finish_history_load(&mut self, result: io::Result<Listing>, cx: &mut Context<Self>) {
        self.history_pane.load = None;
        match result {
            Ok(listing) => self.history_pane.listing = Some(listing),
            Err(error) => {
                self.history_pane.listing = None;
                self.history_error(error, cx);
            }
        }
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn stage_history_capture(&mut self, cx: &mut Context<Self>) {
        let Some(location) = self.history_location(cx) else {
            return;
        };
        // An accessory capture window may paint only once. Prepare the real
        // repository listing on the background executor before that frame.
        let path = location.path().to_owned();
        self.history_pane.path = Some(path.clone());
        let read = cx.background_spawn(async move { history::list(&path) });
        let listing = cx.foreground_executor().block_on(read);
        self.finish_history_load(listing, cx);
    }

    fn history_error(&mut self, error: io::Error, cx: &mut Context<Self>) {
        self.history_pane.error = Some(crate::diagnostics::file_diagnostic(&error).render());
        cx.notify();
    }

    fn run_history_action<T: Send + 'static>(
        &mut self,
        location: Location,
        window: &Window,
        cx: &mut Context<Self>,
        writes_history: bool,
        work: impl FnOnce(&Path) -> io::Result<T> + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) -> io::Result<()> + 'static,
    ) {
        if self.history_pane.action.is_some() {
            return;
        }
        let Some((tab, _)) = self.history_target(cx) else {
            return;
        };
        self.history_pane.error = None;
        let path = location.path().to_owned();
        let work = cx.background_spawn(async move { work(&path) });
        self.history_pane.action = Some(cx.spawn_in(window, async move |entity, cx| {
            let result = work.await;
            let _ = cx.update(|window, cx| {
                let _ = entity.update(cx, |workspace, cx| {
                    workspace.history_pane.action = None;
                    let current = workspace.history_target(cx);
                    let same_target = current.is_some_and(|(id, current)| {
                        if writes_history {
                            current.path() == location.path()
                        } else {
                            id == tab && current == location
                        }
                    });
                    if same_target
                        && workspace.panel_visible(Panel::History, cx)
                        && let Err(error) =
                            result.and_then(|value| finish(workspace, value, window, cx))
                    {
                        workspace.history_error(error, cx);
                    }
                    cx.notify();
                });
            });
        }));
        cx.notify();
    }

    fn open_history_revision(
        &mut self,
        revision: Revision,
        name: SharedString,
        copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(location) = self.history_location(cx) else {
            return;
        };
        let file = location.document_file();
        if copy {
            let recovery = self.recovery_directory();
            let package = location.package_path().is_some();
            self.run_history_action(
                location,
                window,
                cx,
                false,
                move |path| StagedFolio::from_version(&revision.bytes(path)?, package, &recovery),
                move |workspace, staging, window, cx| {
                    workspace.open_staged_folio(staging, file.as_deref(), window, cx)
                },
            );
        } else if let Some((id, _)) = self.tabs.active_sheet() {
            self.run_history_action(
                location,
                window,
                cx,
                false,
                move |path| Package::from_bytes(&revision.bytes(path)?),
                move |workspace, package, window, cx| {
                    workspace.review_sheets(id, name, package, false, window, cx);
                    Ok(())
                },
            );
        } else {
            let Some(tab) = self.tabs.active().cloned() else {
                return;
            };
            if tab.read(cx).tracking.is_some() {
                self.history_pane.error = Some(tr("tracking-stop-to-compare"));
                cx.notify();
                return;
            }
            let target = self.review_target(tab.read(cx), cx);
            let id = tab.read(cx).folio_document_id.clone();
            self.run_history_action(
                location,
                window,
                cx,
                false,
                move |path| ReviewFile::version(name, path, revision.bytes(path)?, target.as_ref()),
                move |workspace, file, window, cx| {
                    if tab.read(cx).folio_document_id == id {
                        workspace.compare_loaded_file(&tab, file, window, cx);
                    }
                    Ok(())
                },
            );
        }
    }

    fn save_history_version(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listing = self.history_pane.listing.as_ref();
        let Some(repository) = listing.and_then(|listing| listing.repository) else {
            return;
        };
        let Some((id, location)) = self.history_target(cx) else {
            return;
        };
        if !self.history_pane.shows(location.path()) || self.history_pane.action.is_some() {
            return;
        }
        self.commit_document_rename(window, cx);
        if self.history_location(cx).as_ref() != Some(&location) {
            return;
        }
        if self.commit_tab_draft(id, window, cx) {
            cx.defer_in(window, move |workspace, window, cx| {
                if workspace.history_target(cx) == Some((id, location)) {
                    workspace.save_history_version(window, cx);
                }
            });
            return;
        }
        let saved = match self.book(id) {
            Some(_) => self.save_book(id, window, cx),
            None => self.save_document(id, window, cx),
        };
        if saved {
            self.history_pane.error = None;
            self.open_history_message(WriteVersion::Commit(repository), window, cx);
        } else {
            self.history_pane.error = Some(
                self.status
                    .clone()
                    .unwrap_or_else(|| tr("history-save-failed")),
            );
            cx.notify();
        }
    }

    fn open_history_message(
        &mut self,
        write: WriteVersion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((tab, location)) = self.history_target(cx) else {
            return;
        };
        let placeholder = tr(match write {
            WriteVersion::Commit(_) => key("history-message"),
            WriteVersion::Name(_) => key("history-checkpoint-name"),
        });
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(&input, window, |workspace, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                workspace.confirm_history_message(window, cx);
            }
            cx.notify();
        });
        self.remember_overlay_focus(window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.overlay = Some(Overlay::History(HistoryMessage {
            tab,
            location,
            write,
            input,
            major: false,
            _subscription: subscription,
        }));
        cx.notify();
    }

    pub(crate) fn confirm_history_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::History(form)) = &self.overlay else {
            return;
        };
        let message = form.input.read(cx).value();
        let message = message.trim().to_owned();
        if message.is_empty() {
            return;
        }
        let HistoryMessage {
            tab,
            location,
            write,
            major,
            ..
        } = form;
        let (tab, location, write, major) = (*tab, location.clone(), *write, *major);
        self.dismiss_overlay(window, cx);
        if self.history_target(cx) != Some((tab, location.clone())) {
            return;
        }
        self.run_history_action(
            location,
            window,
            cx,
            true,
            move |path| match write {
                WriteVersion::Commit(repository) => repository.commit(path, &message),
                WriteVersion::Name(sequence) => {
                    history::name_version(path, sequence, &message, major).map(|()| true)
                }
            },
            |workspace, changed, window, cx| {
                if changed {
                    workspace.refresh_history_pane(window, cx);
                } else {
                    workspace.history_pane.error = Some(tr("history-no-changes"));
                }
                Ok(())
            },
        );
    }

    pub(crate) fn history_panel(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let pane = &self.history_pane;
        let source = pane.listing.as_ref().and_then(|listing| listing.repository);
        let busy = pane.load.is_some() || pane.action.is_some();
        let dirty = match self.active_book() {
            Some(book) => book.is_dirty(cx),
            None => self.tabs.active().is_some_and(|tab| tab.read(cx).dirty),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(Pixels::ZERO)
            .when(pane.path.is_some(), |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(metrics::S4)
                        .px(metrics::PANEL_PAD)
                        .py(metrics::S4)
                        .when(source.is_some(), |bar| {
                            bar.child(
                                button("history-save-version", p, cx)
                                    .label_text(tr("history-save"), cx)
                                    .disabled(busy)
                                    .on_click(cx.listener(|workspace, _, window, cx| {
                                        workspace.save_history_version(window, cx);
                                    })),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            button("history-refresh", p, cx)
                                .size(metrics::control_small(cx))
                                .p(Pixels::ZERO)
                                .accessibility_label(tr("history-refresh"))
                                .tooltip(tr("history-refresh"))
                                .child(icon(regular::ARROW_COUNTERCLOCKWISE, metrics::ICON, p.ink))
                                .disabled(busy)
                                .on_click(cx.listener(|workspace, _, window, cx| {
                                    workspace.refresh_history_pane(window, cx);
                                })),
                        ),
                )
            })
            .when_some(pane.error.clone(), |panel, error| {
                panel.child(history_note(error, p.markup, cx))
            })
            .when(pane.path.is_none(), |panel| {
                panel.child(history_note(tr("history-no-file"), p.muted, cx))
            })
            .when(
                pane.path.is_some() && pane.listing.is_none() && pane.load.is_some(),
                |panel| panel.child(history_note(tr("history-loading"), p.muted, cx)),
            )
            .when_some(
                pane.path.as_ref().zip(pane.listing.as_ref()),
                |panel, (path, listing)| {
                    let Some(source) = source else {
                        return panel.child(history_note(tr("history-unversioned"), p.muted, cx));
                    };
                    let current = tr(match (dirty, listing.uncommitted) {
                        (true, true) => key("history-unsaved-uncommitted"),
                        (true, false) => key("history-unsaved"),
                        (false, true) => key("history-uncommitted"),
                        (false, false) => key("history-clean"),
                    });
                    panel
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .mx(metrics::S4)
                                .px(metrics::ROW_INSET)
                                .h(metrics::row_double(cx))
                                .flex_shrink_0()
                                .border_b(metrics::SEPARATOR)
                                .border_color(p.border)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w(Pixels::ZERO)
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(tr("history-current")),
                                        )
                                        .child(
                                            div()
                                                .text_size(metrics::text_caption(cx))
                                                .text_color(p.muted)
                                                .truncate()
                                                .child(current),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(metrics::text_caption(cx))
                                        .text_color(p.muted)
                                        .child(tr(match source {
                                            Repository::Git => key("history-git"),
                                            Repository::Synck => key("history-synck"),
                                        })),
                                ),
                        )
                        .when(listing.versions.is_empty(), |panel| {
                            panel.child(history_note(tr("history-empty"), p.muted, cx))
                        })
                        .child(
                            PanelList::new(
                                "history-list",
                                div()
                                    .id("history-rows")
                                    .flex()
                                    .flex_col()
                                    .p(metrics::S4)
                                    .children(listing.versions.iter().enumerate().map(
                                        |(index, version)| {
                                            FocusRow::new(
                                                ("history-focus", index),
                                                history_row(index, version, path, busy, p, cx),
                                                &pane.scroll,
                                            )
                                        },
                                    )),
                            )
                            .tracked(&pane.scroll),
                        )
                },
            )
    }
}

fn history_note(text: SharedString, color: Hsla, cx: &App) -> Div {
    div()
        .px(metrics::PANEL_PAD)
        .py(metrics::S8)
        .text_size(metrics::text_small(cx))
        .text_color(color)
        .child(text)
}

fn history_row(
    index: usize,
    version: &Version,
    path: &Path,
    busy: bool,
    p: Palette,
    cx: &Context<Workspace>,
) -> Stateful<Div> {
    let name = if version.message.is_empty() {
        tr("history-no-message")
    } else {
        SharedString::from(version.message.clone())
    };
    let mut args = FluentArgs::new();
    args.set("author", version.author.as_str());
    let time = version.time.with_timezone(&Local);
    args.set(
        "date",
        crate::l10n::short_date(
            format!("{:02}", time.day()),
            time.month(),
            time.format("%Y").to_string(),
        )
        .to_string(),
    );
    args.set("time", time.format("%H:%M").to_string());
    let byline = tr_args("history-byline", &args);
    let revision = version.revision.clone();
    let can_name = match revision {
        Revision::Synck { sequence, .. } if version.checkpoint.is_none() => Some(sequence),
        _ => None,
    };
    let workspace = cx.weak_entity();
    let path = path.to_owned();
    let mut detail = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(Pixels::ZERO)
        .child(div().truncate().child(name.clone()))
        .child(
            div()
                .truncate()
                .text_size(metrics::text_caption(cx))
                .text_color(p.muted)
                .child(byline),
        );
    if let Some(checkpoint) = &version.checkpoint {
        let major = checkpoint.major();
        detail = detail.child(
            div()
                .flex()
                .items_center()
                .gap(metrics::S4)
                .text_size(metrics::text_caption(cx))
                .child(
                    div()
                        .px(metrics::S4)
                        .rounded(metrics::RADIUS)
                        .bg(if major { p.selection } else { p.hover })
                        .text_color(if major { p.accent_ink } else { p.muted })
                        .when(major, |label| label.font_weight(FontWeight::SEMIBOLD))
                        .child(checkpoint.label.clone()),
                )
                .when_some(checkpoint.description.clone(), |row, description| {
                    row.child(
                        div()
                            .min_w(Pixels::ZERO)
                            .truncate()
                            .text_color(p.muted)
                            .child(description),
                    )
                }),
        );
    }
    div()
        .id(("history-version", index))
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(metrics::S4)
        .min_h(metrics::row_double(cx))
        .px(metrics::S4)
        .py(metrics::S4)
        .rounded(metrics::RADIUS)
        .hover(|style| style.bg(p.hover))
        .child(detail)
        .child(
            button(("history-version-actions", index), p, cx)
                .size(metrics::control_small(cx))
                .p(Pixels::ZERO)
                .flex_shrink_0()
                .accessibility_label(tr("history-actions"))
                .tooltip(tr("history-actions"))
                .child(icon(regular::MORE_HORIZONTAL, metrics::ICON, p.muted))
                .disabled(busy)
                .dropdown_menu(move |menu, _, _| {
                    let mut menu = [(false, key("history-compare")), (true, key("history-copy"))]
                        .into_iter()
                        .fold(menu, |menu, (copy, title)| {
                            let (workspace, revision, name, path) = (
                                workspace.clone(),
                                revision.clone(),
                                name.clone(),
                                path.clone(),
                            );
                            menu.item(PopupMenuItem::new(tr(title)).on_click(
                                move |_, window, cx| {
                                    let _ = workspace.update(cx, |workspace, cx| {
                                        if workspace
                                            .history_location(cx)
                                            .is_some_and(|location| location.path() == path)
                                        {
                                            workspace.open_history_revision(
                                                revision.clone(),
                                                name.clone(),
                                                copy,
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                },
                            ))
                        });
                    if let Some(sequence) = can_name {
                        let (workspace, path) = (workspace.clone(), path.clone());
                        menu = menu.item(PopupMenuItem::new(tr("history-name")).on_click(
                            move |_, window, cx| {
                                let _ = workspace.update(cx, |workspace, cx| {
                                    if workspace
                                        .history_location(cx)
                                        .is_some_and(|location| location.path() == path)
                                    {
                                        workspace.open_history_message(
                                            WriteVersion::Name(sequence),
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            },
                        ));
                    }
                    menu
                }),
        )
}

#[cfg(test)]
mod tests {
    use std::{fs, io, path::Path, process::Command as Process};

    use folio_format::compare::ChangeKind;
    use folio_package::Folio;
    use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, test::TestWindowExt};

    use super::WriteVersion;

    use crate::{
        commands,
        history::{self, Repository},
        l10n::tr,
        tests::{open_workspace, update},
        workspace::{Overlay, Panel, Workspace},
    };

    fn cli(program: &str, directory: &Path, args: &[&str]) -> String {
        let output = Process::new(program)
            .current_dir(directory)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn set_message(
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        workspace: &Entity<Workspace>,
        message: &str,
    ) {
        update(cx, window, workspace, |workspace, window, cx| {
            let Some(Overlay::History(form)) = &workspace.overlay else {
                panic!("expected the history message form");
            };
            form.input
                .update(cx, |input, cx| input.set_value(message, window, cx));
            workspace.confirm_history_message(window, cx);
        });
        cx.run_until_parked();
    }

    fn check_history(cx: &mut TestAppContext, repository: Repository) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        let nested = root.join("Drafts");
        fs::create_dir_all(&nested).unwrap();
        match repository {
            Repository::Git => {
                cli("git", &root, &["init", "--quiet"]);
                cli("git", &root, &["config", "user.name", "Test"]);
                cli("git", &root, &["config", "user.email", "test@example.test"]);
            }
            Repository::Synck => {
                cli("synck", &root, &["init", ".", "--author", "Test"]);
            }
        }
        let path = nested.join("Agreement [draft].folio");
        let unrelated = nested.join("Notes.txt");
        let first = "The term is one year.\n";
        let second = "The term is two years.\n";
        let third = "The term is six months.\n";
        let main = "Main agreement.\n";
        let mut package = Folio::create(&path, main).unwrap();
        let annex = package.add_document("Annex", first.as_bytes()).unwrap();
        let first_bytes = fs::read(&path).unwrap();
        let initial = history::list(&path).unwrap();
        assert!(initial.repository == Some(repository));
        assert!(initial.versions.is_empty());
        assert!(initial.uncommitted);
        assert!(repository.commit(&path, "Initial draft").unwrap());
        let mut documents = package.documents().to_vec();
        documents[1].rename("Term Schedule").unwrap();
        documents.swap(0, 1);
        package
            .write_documents(&documents, &[(&annex, second.as_bytes())], None)
            .unwrap();
        assert!(repository.commit(&path, "Revise term").unwrap());
        fs::write(&unrelated, "Local notes\n").unwrap();
        if repository == Repository::Git {
            cli("git", &nested, &["add", "--", "Notes.txt"]);
        }

        let (window, workspace) = open_workspace(cx, &temp.path().join("settings"));
        update(cx, window, &workspace, |workspace, window, cx| {
            let id = workspace
                .open_folio_document(&path, &annex, window, cx)
                .unwrap();
            workspace.activate(id, window, cx);
            workspace.run(commands::Command::ShowHistory, window, cx);
            workspace.sync_history_pane(window, cx);
        });
        cx.run_until_parked();
        let id = cx.read(|cx| {
            let workspace = workspace.read(cx);
            let listing = workspace.history_pane.listing.as_ref().unwrap_or_else(|| {
                panic!("history did not load: {:?}", workspace.history_pane.error)
            });
            assert!(listing.repository == Some(repository));
            assert!(
                !listing.uncommitted,
                "changes to Notes.txt are outside this file"
            );
            assert_eq!(listing.versions.len(), 2);
            assert_eq!(listing.versions[0].message, "Revise term");
            assert_eq!(listing.versions[1].message, "Initial draft");
            workspace.tabs.active_id().unwrap()
        });

        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("history-version-actions", 1_usize), cx);
            window.render_frame(cx);
            let mut menu = window.within("popup-menu");
            let item = menu
                .find_by_label(&tr("history-compare"))
                .path()
                .last()
                .unwrap()
                .clone();
            menu.click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer(&tr("review-direction-baseline"));
        cx.run_until_parked();
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert!(workspace.panel_visible(Panel::Review, cx));
            let view = workspace.tabs.get(id).unwrap().read(cx);
            let review = view.review.as_ref().unwrap();
            assert_eq!(review.items.len(), 1);
            assert_eq!(review.items[0].mark.kind, ChangeKind::Replace);
            assert!(review.items[0].before.as_ref().unwrap().contains("one"));
            assert!(review.items[0].after.as_ref().unwrap().contains("two"));
            assert_eq!(view.editor.read(cx).bytes(), second.as_bytes());
            assert!(view.review_notes.package.order);
            assert!(view.review_notes.package.names);
            assert!(!view.review_notes.package.documents);
        });

        update(cx, window, &workspace, |workspace, window, cx| {
            let tab = workspace.tabs.get(id).unwrap().clone();
            tab.read(cx).editor.clone().update(cx, |editor, cx| {
                let text = editor.snapshot().text();
                let start = text.find("two years").unwrap();
                assert!(editor.replace_source_range(
                    start..start + "two years".len(),
                    "six months",
                    window,
                    cx
                ));
            });
            workspace.run(commands::Command::ShowHistory, window, cx);
            workspace.sync_history_pane(window, cx);
        });
        cx.run_until_parked();
        if repository == Repository::Synck {
            update(cx, window, &workspace, |workspace, window, cx| {
                workspace.open_history_message(WriteVersion::Name(2), window, cx);
                let Some(Overlay::History(form)) = &mut workspace.overlay else {
                    panic!("expected checkpoint form");
                };
                form.major = true;
            });
            set_message(cx, window, &workspace, "Ready for review");
            cx.read(|cx| {
                let workspace = workspace.read(cx);
                let versions = &workspace.history_pane.listing.as_ref().unwrap().versions;
                let named = versions[0].checkpoint.as_ref().unwrap();
                assert!(named.major());
                assert_eq!(named.description.as_deref(), Some("Ready for review"));
            });
        }
        let count = || match repository {
            Repository::Git => cli("git", &root, &["rev-list", "--count", "HEAD"])
                .trim()
                .parse::<usize>()
                .unwrap(),
            Repository::Synck => {
                serde_json::from_str::<serde_json::Value>(&cli("synck", &root, &["info", "--json"]))
                    .unwrap()["head"]["repo_seq"]
                    .as_u64()
                    .unwrap() as usize
            }
        };
        let before = count();

        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("history-save-version", cx);
        })
        .unwrap();
        let saved = Folio::open(&path).unwrap();
        assert_eq!(saved.document_text(&annex).unwrap(), third);
        assert_eq!(saved.document_text("text.fdoc").unwrap(), main);
        assert_eq!(
            count(),
            before,
            "the message must be submitted before committing"
        );
        set_message(cx, window, &workspace, "Save revised term");
        assert_eq!(count(), before + 1);
        match repository {
            Repository::Git => {
                assert_eq!(
                    cli(
                        "git",
                        &root,
                        &["diff-tree", "--no-commit-id", "--name-only", "-r", "HEAD"]
                    )
                    .trim(),
                    "Drafts/Agreement [draft].folio"
                );
                assert_eq!(
                    cli("git", &root, &["diff", "--cached", "--name-only"]).trim(),
                    "Drafts/Notes.txt"
                );
            }
            Repository::Synck => {
                let shown: serde_json::Value =
                    serde_json::from_str(&cli("synck", &root, &["show", "HEAD", "--json"]))
                        .unwrap();
                let changes = shown["commit"]["changes"].as_array().unwrap();
                assert_eq!(changes.len(), 1);
                assert_eq!(changes[0]["path"], "Drafts/Agreement [draft].folio");
            }
        }
        let live_bytes = fs::read(&path).unwrap();

        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("history-version-actions", 2_usize), cx);
            window.render_frame(cx);
            let mut menu = window.within("popup-menu");
            let item = menu
                .find_by_label(&tr("history-copy"))
                .path()
                .last()
                .unwrap()
                .clone();
            menu.click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            let copy = workspace.tabs.active().unwrap();
            assert_ne!(copy.entity_id(), id);
            let copy = copy.read(cx);
            assert_eq!(copy.editor.read(cx).bytes(), first.as_bytes());
            let stage = copy.staged_folio.as_ref().unwrap();
            assert_eq!(fs::read(stage.path()).unwrap(), first_bytes);
        });
        assert_eq!(fs::read(&path).unwrap(), live_bytes);
    }

    #[gpui_kit::test]
    fn a_sheet_has_versions_to_compare_and_to_open(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cli("git", temp.path(), &["init", "--quiet"]);
        cli("git", temp.path(), &["config", "user.name", "Test"]);
        cli(
            "git",
            temp.path(),
            &["config", "user.email", "test@example.test"],
        );
        let path = temp.path().join("Deal.folio");
        let mut package = sheet_format::Package::default();
        let text = "::: grid Terms\n\n| Profit | 200\n| Price | =B1*4\n:::\n";
        package.tabs = vec![sheet_format::TabFile {
            file: "Terms.fsheet".into(),
            name: "Terms".into(),
            text: text.into(),
            ..Default::default()
        }];
        let publisher = publish::Publisher::default();
        package.save_as(&path, false, publisher).unwrap();
        assert!(Repository::Git.commit(&path, "First offer").unwrap());

        let (window, workspace) = open_workspace(cx, &temp.path().join("settings"));
        let sheet = |workspace: &Workspace, cx: &mut gpui_kit::Context<Workspace>| {
            let view = workspace.active_view().unwrap().clone();
            view.update(cx, |view, _| view.book.files().unwrap()[0].text.clone())
        };
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace
                .open_sheet(&path, "Terms.fsheet", window, cx)
                .unwrap();
            let view = workspace.active_view().unwrap().clone();
            view.update(cx, |view, _| {
                let id = view.book.doc().named("Terms").unwrap().id;
                let input = sheet_format::Input::Number(210., None);
                let typed = view.book.change("", |book| book.set_input(id, 1, 2, input));
                typed.unwrap();
            });
            workspace.run(commands::Command::ShowHistory, window, cx);
            workspace.sync_history_pane(window, cx);
        });
        cx.run_until_parked();
        // Another version of what is open, which saves it.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("history-save-version", cx);
        })
        .unwrap();
        set_message(cx, window, &workspace, "Second offer");
        cx.read(|cx| {
            let pane = &workspace.read(cx).history_pane;
            assert_eq!(pane.error, None);
            let listing = pane.listing.as_ref().unwrap();
            let messages: Vec<_> = listing.versions.iter().map(|v| &*v.message).collect();
            assert_eq!(messages, ["Second offer", "First offer"]);
            assert!(!listing.uncommitted);
        });

        let open = |cx: &mut TestAppContext, copy: bool| {
            update(cx, window, &workspace, |workspace, window, cx| {
                let listing = workspace.history_pane.listing.as_ref().unwrap();
                let revision = listing.versions[1].revision.clone();
                workspace.open_history_revision(revision, "First offer".into(), copy, window, cx);
            });
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(1));
            cx.run_until_parked();
        };
        open(cx, false);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(workspace.read(cx).panel_visible(Panel::Review, cx));
            // The profit, and the price that followed.
            window.click(("review-row", 1_usize), cx);
        })
        .unwrap();
        update(cx, window, &workspace, |workspace, _, cx| {
            let view = workspace.active_view().unwrap().read(cx);
            assert_eq!(view.book.place_name(view.active().unwrap()), "Terms!B2");
        });

        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(commands::Command::ShowHistory, window, cx);
            workspace.sync_history_pane(window, cx);
        });
        cx.run_until_parked();
        open(cx, true);
        update(cx, window, &workspace, |workspace, _, cx| {
            assert!(workspace.active_book().unwrap().staged.is_some());
            assert_eq!(sheet(workspace, cx), text);
        });
    }

    #[gpui_kit::test]
    fn git_history_isolated_commit_and_review(cx: &mut TestAppContext) {
        check_history(cx, Repository::Git);
    }

    #[gpui_kit::test]
    fn synck_history_isolated_commit_and_review(cx: &mut TestAppContext) {
        match Process::new("synck").arg("--version").output() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                eprintln!("Skipping Synck history integration test: synck is not on PATH");
            }
            Ok(output) if output.status.success() => check_history(cx, Repository::Synck),
            result => panic!("synck --version failed: {result:?}"),
        }
    }
}
