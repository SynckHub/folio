use std::path::Path;

use fluent_bundle::FluentArgs;
use gpui_kit::{component::ElementExt as _, prelude::*, *};
use sheet_format::Package;
use sheet_view::BookView;
use shell::{
    agent::wide_button,
    changes::{change_card, decision_buttons},
    scrollbar::{FocusRow, PanelList},
};

use crate::{
    agent_ui::change_text,
    chrome::{CommandIcon, command_button},
    commands::Command,
    diagnostics::word_loss,
    documents::{DocumentView, path_name},
    file_commands::choose_paths,
    file_review::clash_tag,
    l10n::{tr, tr_args},
    metrics,
    palette::{CommandFamily, Palette},
    review::{PackageChanges, Review, ReviewFile, ReviewNotes, ReviewTarget},
    workspace::{Overlay, Panel, Ribbon, Workspace},
};

pub(crate) fn compare_commands() -> impl Iterator<Item = Command> {
    [
        Command::CompareLastSave,
        Command::CompareHead,
        Command::CompareFile,
        Command::StopComparing,
    ]
    .into_iter()
}

impl Workspace {
    pub fn run_review(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        if self.active_file_review(cx).is_some() {
            match command {
                NextChange | PreviousChange => {
                    self.move_in_file_review(command == NextChange, window, cx)
                }
                AcceptChange | RejectChange => {
                    self.decide_file_review(command == AcceptChange, false, window, cx)
                }
                AcceptAllChanges | RejectAllChanges => {
                    self.decide_file_review(command == AcceptAllChanges, true, window, cx)
                }
                _ => {
                    self.status = Some(tr("file-review-finish-to-compare"));
                    cx.notify();
                }
            }
            return;
        }
        if let Some((id, _)) = self.tabs.active_sheet() {
            return self.run_sheet_review(id, command, window, cx);
        }
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        if tab.read(cx).tracking.is_some()
            && matches!(
                command,
                Compare | CompareLastSave | CompareHead | CompareFile | StopComparing
            )
        {
            self.status = Some(tr("tracking-stop-to-compare"));
            cx.notify();
            return;
        }
        match command {
            Compare => {
                self.remember_overlay_focus(window, cx);
                self.overlay = Some(Overlay::Compare);
                self.overlay_focus.focus(window, cx);
            }
            CompareLastSave | CompareHead | CompareFile | StopComparing => {
                self.review_task = None;
                if matches!(self.overlay, Some(Overlay::Compare)) {
                    self.dismiss_overlay(window, cx);
                }
                match command {
                    CompareLastSave => {
                        let view = tab.read(cx);
                        if let Some(bytes) = &view.last_saved {
                            // The saved bytes belong to this editor's member,
                            // regardless of the folio order or its display names.
                            let review = Review::new(tr("review-last-save"), false, bytes);
                            let root = view.folio_path();
                            let package = PackageChanges {
                                fields: view.has_unsaved_fields(cx),
                                documents: root.is_some()
                                    && self.tabs.entries().iter().any(|other| {
                                        let sibling = other.read(cx);
                                        other != &tab
                                            && sibling.folio_path() == root
                                            && sibling.last_saved.as_ref().is_some_and(|saved| {
                                                !sibling.editor.read(cx).matches_bytes(saved)
                                            })
                                    }),
                                ..PackageChanges::default()
                            };
                            self.begin_review(&tab, Some(review), package, window, cx);
                        } else {
                            self.status = Some(tr("review-no-last-save"));
                        }
                    }
                    CompareHead => self.compare_head(&tab, window, cx),
                    CompareFile => self.compare_file(&tab, window, cx),
                    StopComparing => {
                        self.status = None;
                        tab.update(cx, DocumentView::stop_review);
                    }
                    _ => unreachable!(),
                }
            }
            NextChange | PreviousChange => {
                tab.update(cx, |document, cx| {
                    document.move_review(command == NextChange, window, cx)
                });
            }
            AcceptChange | RejectChange | AcceptAllChanges | RejectAllChanges => {
                let accept = matches!(command, AcceptChange | AcceptAllChanges);
                let all = matches!(command, AcceptAllChanges | RejectAllChanges);
                self.decide_tracking_text(&tab, accept, all, None, window, cx);
            }
            _ => unreachable!(),
        }
    }

    fn run_sheet_review(
        &mut self,
        id: EntityId,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(book) = self.book(id) else {
            return;
        };
        let (view, root) = (book.view.clone(), book.root().to_owned());
        if command == Command::Compare {
            self.remember_overlay_focus(window, cx);
            self.overlay = Some(Overlay::Compare);
            self.overlay_focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.review_task = None;
        self.status = None;
        if matches!(self.overlay, Some(Overlay::Compare)) {
            self.dismiss_overlay(window, cx);
        }
        match command {
            Command::CompareLastSave => {
                if let Some(package) = self.saved_sheets(id) {
                    self.review_sheets(id, tr("review-last-save"), package, false, window, cx);
                }
            }
            Command::CompareHead => {
                let head = cx.background_spawn(async move {
                    let bytes = crate::review::git_head(&root)?;
                    bytes.map(|bytes| Package::from_bytes(&bytes)).transpose()
                });
                self.review_task = Some(cx.spawn_in(window, async move |entity, cx| {
                    let head = head.await;
                    let _ = entity.update_in(cx, |workspace, window, cx| match head {
                        Ok(Some(package)) => {
                            let name = tr("review-head");
                            workspace.review_sheets(id, name, package, false, window, cx);
                        }
                        Ok(None) => {
                            workspace.status = Some(tr("review-no-head"));
                            cx.notify();
                        }
                        Err(error) => workspace.review_error(
                            "review-git-error",
                            crate::diagnostics::file_diagnostic(&error).render(),
                            cx,
                        ),
                    });
                }));
            }
            Command::CompareFile => self.compare_sheet_file(id, window, cx),
            Command::StopComparing => view.update(cx, BookView::stop_review),
            _ => {}
        }
        cx.notify();
    }

    /// Compares with the sheets of a folio, or of a file of another program.
    fn compare_sheet_file(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let paths = choose_paths(
            cx,
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(tr("compare-file")),
            },
        );
        self.review_task = Some(cx.spawn_in(window, async move |entity, cx| {
            let path = match paths.await {
                Ok(paths) => paths.into_iter().next(),
                Err(error) => {
                    let _ = entity.update(cx, |workspace, cx| {
                        workspace.file_error_detail(Path::new(""), error.to_string(), cx);
                    });
                    return;
                }
            };
            let Some(path) = path else {
                return;
            };
            let from = path.clone();
            let read = cx.background_executor().spawn(async move {
                if crate::documents::is_package(&from) {
                    return Package::open(&from).map_err(|error| error.to_string());
                }
                let read = sheet_view::read_sheets(&from, &|_| false)?;
                let mut package = Package::default();
                package.tabs = read.tabs;
                package.assets = read.pictures;
                let added = package.add_fields(&read.fields);
                added.map_err(|error| error.to_string())?;
                Ok(package)
            });
            let package = match read.await {
                Ok(package) => package,
                Err(error) => {
                    let _ = entity.update(cx, |workspace, cx| {
                        workspace.file_error_detail(&path, error, cx);
                    });
                    return;
                }
            };
            let name = path_name(&path);
            let prompt = cx.update(|window, cx| direction_prompt(&name, &[], window, cx));
            let Ok(prompt) = prompt else {
                return;
            };
            let Some(direction @ (0 | 1)) = prompt.await else {
                return;
            };
            let _ = entity.update_in(cx, |workspace, window, cx| {
                workspace.review_sheets(id, name, package, direction == 0, window, cx);
            });
        }));
    }

    /// Shows what is not the same in another version of the sheets in front.
    pub(crate) fn review_sheets(
        &mut self,
        id: EntityId,
        name: SharedString,
        package: Package,
        proposal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.active_sheet().is_none_or(|(book, _)| book != id) {
            return;
        }
        let Some(view) = self.active_view().cloned() else {
            return;
        };
        view.update(cx, |view, cx| view.review(name, package, proposal, cx));
        self.show_panel(Panel::Review, window, cx);
        self.ribbon = Ribbon::Review;
        cx.notify();
    }

    fn begin_review(
        &mut self,
        tab: &Entity<DocumentView>,
        review: Option<Result<Review, std::str::Utf8Error>>,
        package: PackageChanges,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab.read(cx).tracking.is_some() {
            return;
        }
        let review = match review.transpose() {
            Ok(review) => review,
            Err(error) => return self.review_error("review-source-error", error.to_string(), cx),
        };
        self.status = None;
        tab.update(cx, |document, cx| {
            let missing_member = review.is_none();
            if let Some(review) = review {
                document.start_review(review, window, cx);
            } else {
                document.stop_review(cx);
            }
            document.review_notes = ReviewNotes {
                missing_member,
                package,
            };
        });
        self.show_panel(Panel::Review, window, cx);
        self.ribbon = Ribbon::Review;
        cx.notify();
    }

    pub(crate) fn review_target(&self, view: &DocumentView, cx: &App) -> Option<ReviewTarget> {
        let root = view.folio_path()?;
        let id = view.folio_document_id.clone()?;
        let siblings = self
            .tabs
            .entries()
            .iter()
            .filter_map(|tab| {
                let sibling = tab.read(cx);
                let sibling_id = sibling.folio_document_id.as_ref()?;
                (sibling_id != &id && sibling.folio_path().as_ref() == Some(&root))
                    .then(|| (sibling_id.clone(), sibling.editor.read(cx).bytes()))
            })
            .collect();
        Some(ReviewTarget {
            root,
            id,
            fields: view
                .editor
                .read(cx)
                .package_fields()
                .cloned()
                .unwrap_or_default(),
            siblings,
        })
    }

    fn review_error(&mut self, key: &str, detail: impl Into<SharedString>, cx: &mut Context<Self>) {
        let mut args = FluentArgs::new();
        args.set("error", detail.into().to_string());
        self.status = Some(tr_args(key, &args));
        cx.notify();
    }

    fn compare_head(
        &mut self,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = tab.read(cx);
        let Some(location) = view.location.clone() else {
            self.status = Some(tr("review-no-head"));
            return;
        };
        let path = location.path().to_owned();
        let target = self.review_target(view, cx);
        let id = view.folio_document_id.clone();
        let read = cx.background_spawn(async move { ReviewFile::head(&path, target.as_ref()) });
        let entity = cx.entity().downgrade();
        let tab = tab.clone();
        self.review_task = Some(window.spawn(cx, async move |cx| {
            let result = read.await;
            let _ = cx.update(|window, cx| {
                let _ = entity.update(cx, |workspace, cx| {
                    if workspace.tabs.active_id() != Some(tab.entity_id())
                        || tab.read(cx).location.as_ref() != Some(&location)
                        || tab.read(cx).folio_document_id != id
                    {
                        return;
                    }
                    match result {
                        Ok(Some(file)) => workspace.review_file(&tab, file, false, window, cx),
                        Ok(None) => workspace.status = Some(tr("review-no-head")),
                        Err(error) => workspace.review_error(
                            "review-git-error",
                            crate::diagnostics::file_diagnostic(&error).render(),
                            cx,
                        ),
                    }
                    cx.notify();
                });
            });
        }));
    }

    fn compare_file(
        &mut self,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = choose_paths(
            cx,
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(tr("compare-file")),
            },
        );
        let background = cx.background_executor().clone();
        let entity = cx.entity().downgrade();
        let view = tab.read(cx);
        let location = view.location.clone();
        let id = view.folio_document_id.clone();
        let target = self.review_target(view, cx);
        let tab = tab.clone();
        self.review_task = Some(window.spawn(cx, async move |cx| {
            let path = match paths.await {
                Ok(paths) => match paths.into_iter().next() {
                    Some(path) => path,
                    None => return,
                },
                Err(error) => {
                    let _ = cx.update(|_, cx| {
                        let _ = entity.update(cx, |workspace, cx| {
                            workspace.file_error_detail(Path::new(""), error.to_string(), cx)
                        });
                    });
                    return;
                }
            };
            let result = background
                .spawn({
                    let path = path.clone();
                    async move { ReviewFile::open(&path, target.as_ref()) }
                })
                .await;
            let _ = cx.update(|window, cx| {
                let _ = entity.update(cx, |workspace, cx| {
                    if workspace.tabs.active_id() == Some(tab.entity_id())
                        && tab.read(cx).location == location
                        && tab.read(cx).folio_document_id == id
                    {
                        match result {
                            Ok(file) => workspace.compare_loaded_file(&tab, file, window, cx),
                            Err(error) => workspace.file_error(&path, error, cx),
                        }
                    }
                });
            });
        }));
    }

    pub(crate) fn compare_loaded_file(
        &mut self,
        tab: &Entity<DocumentView>,
        file: ReviewFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if file.source.is_none() {
            self.review_file(tab, file, false, window, cx);
            return;
        }
        let prompt = direction_prompt(&file.name, &file.losses, window, cx);
        let tab = tab.clone();
        let location = tab.read(cx).location.clone();
        let id = tab.read(cx).folio_document_id.clone();
        self.review_task = Some(cx.spawn_in(window, async move |entity, cx| {
            let Some(direction @ (0 | 1)) = prompt.await else {
                return;
            };
            let _ = cx.update(|window, cx| {
                let _ = entity.update(cx, |workspace, cx| {
                    if workspace.tabs.active_id() == Some(tab.entity_id())
                        && tab.read(cx).location == location
                        && tab.read(cx).folio_document_id == id
                    {
                        workspace.review_file(&tab, file, direction == 0, window, cx);
                    }
                });
            });
        }));
    }

    fn review_file(
        &mut self,
        tab: &Entity<DocumentView>,
        file: ReviewFile,
        proposal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let review = file
            .source
            .map(|bytes| Review::new(file.name, proposal, &bytes));
        self.begin_review(tab, review, file.package, window, cx);
    }

    pub fn compare_menu(&self, p: Palette, cx: &App) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap(metrics::S4)
            .p(metrics::S12)
            .children(compare_commands().map(|command| command_button(command, None, p, cx)))
    }

    /// A change in the text of a document, to go to and to decide about.
    pub(crate) fn text_card(
        &self,
        tab: &Entity<DocumentView>,
        index: usize,
        is_current: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let review = tab.read(cx).review.as_ref().expect("a review of its text");
        let item = &review.items[index];
        let is_current = is_current && index == review.current;
        let editor = tab.read(cx).editor.read(cx);
        let plain = !tab.read(cx).is_document();
        let select = tab.clone();
        let title = wide_button(("review-select", index), item.title.clone(), p, cx)
            .px(metrics::S4)
            .on_click(move |_, window, cx| {
                select.update(cx, |document, cx| document.select_review(index, window, cx));
            });
        let text = |source: &Option<String>, live: bool, family| {
            let source = source.as_ref()?;
            let shown = start_of(source);
            let text = if plain {
                shown.to_owned().into_any_element()
            } else {
                let start = item.range.start;
                let preview = live
                    .then(|| editor.review_preview(start..start + shown.len()))
                    .flatten();
                change_text(editor, preview, shown, family, cx)
            };
            let cut = shown.len() < source.len();
            Some(
                div()
                    .child(text)
                    .children(cut.then_some("…"))
                    .into_any_element(),
            )
        };
        let title = div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S4)
                    .child(div().flex_1().min_w(Pixels::ZERO).child(title))
                    .children(item.is_clash.then(|| clash_tag(p, cx))),
            )
            .children(tab.read(cx).change_by(index).map(|by| {
                let line = div().id(("review-by", index)).test_support();
                line.px(metrics::S4).text_color(p.muted).child(by)
            }));
        let live_is_before = review.live_is_before();
        change_card(
            ("review-row", index),
            title,
            text(&item.before, live_is_before, CommandFamily::Red),
            text(&item.after, !live_is_before, CommandFamily::Green),
            p,
            cx,
        )
        .when(is_current, |card| card.border_color(p.accent))
        .child(decision_buttons(Some(index), true, true, p, cx, {
            let (workspace, tab) = (cx.weak_entity(), tab.clone());
            move |accept, window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.decide_tracking_text(&tab, *accept, false, Some(index), window, cx);
                });
            }
        }))
    }

    pub fn review_panel(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let active = self.tabs.active();
        let view = active.map(|tab| tab.read(cx));
        let review = view.and_then(|view| view.review.as_ref());
        let notes = view.map(|view| &view.review_notes);
        let missing = notes.is_some_and(|notes| notes.missing_member);
        let labels = notes
            .into_iter()
            .flat_map(|notes| notes.package.labels())
            .collect::<Vec<_>>();
        let tracking = view.and_then(|view| view.tracking.as_ref());
        let resources = view
            .and_then(|view| {
                Some(
                    view.tracking
                        .as_ref()?
                        .resource_changes(&view.field_values(cx)),
                )
            })
            .unwrap_or_default();
        // Colour in this panel is for what a change takes away and brings.
        let neutral = |command: Command| {
            (command.glyph()).map(|glyph| CommandIcon::new(glyph, CommandFamily::Neutral, p))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(Pixels::ZERO)
            .when(review.is_none(), |panel| {
                let message = if missing {
                    crate::l10n::key("review-missing-member")
                } else {
                    crate::l10n::key("no-review")
                };
                panel.child(
                    div()
                        .id(message)
                        .p(metrics::S12)
                        .text_size(metrics::text_small(cx))
                        .text_color(p.muted)
                        .child(tr(message))
                        .test_support(),
                )
            })
            .when(!labels.is_empty(), |panel| {
                panel.child(
                    div()
                        .id("review-package-changes")
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .gap(metrics::S4)
                        .px(metrics::S12)
                        .py(metrics::S8)
                        .border_b(metrics::SEPARATOR)
                        .border_color(p.border)
                        .text_size(metrics::text_small(cx))
                        .text_color(p.muted)
                        .children(labels.into_iter().map(|label| div().child(label)))
                        .test_support(),
                )
            })
            .when_some(review, |panel, review| {
                let tab = active.expect("review tab");
                panel
                    .child(
                        div()
                            .px(metrics::S12)
                            .py(metrics::S8)
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(metrics::text_small(cx))
                                    .text_color(p.muted)
                                    .child(crate::review::change_count(
                                        review.items.len() + resources.len(),
                                        review.renumbered(),
                                    )),
                            )
                            .child(div().flex().gap(metrics::S4).children([
                                command_button(
                                    Command::PreviousChange,
                                    neutral(Command::PreviousChange),
                                    p,
                                    cx,
                                ),
                                command_button(
                                    Command::NextChange,
                                    neutral(Command::NextChange),
                                    p,
                                    cx,
                                ),
                            ])),
                    )
                    .child(
                        div()
                            .id("review-items")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(Pixels::ZERO)
                            .gap(metrics::S12)
                            .px(metrics::S12)
                            .pb(metrics::S12)
                            .line_height(metrics::text(cx) + metrics::S6)
                            .children((0..review.items.len()).map(|index| {
                                if index != review.current
                                    && let Some(height) = out_of_sight(&review.scroll, index)
                                {
                                    return div().h(height).flex_shrink_0().into_any_element();
                                }
                                let is_current = index == review.current;
                                let card = self.text_card(tab, index, is_current, p, cx);
                                FocusRow::new(("review-focus", index), card, &review.scroll)
                                    .into_any_element()
                            }))
                            .children(resources.into_iter().enumerate().map(|(index, change)| {
                                let [before, after] = change
                                    .values()
                                    .map(|value| value.map(IntoElement::into_any_element));
                                let card = change_card(
                                    ("review-resource", index),
                                    div().px(metrics::S4).child(change.title()),
                                    before,
                                    after,
                                    p,
                                    cx,
                                )
                                .child(decision_buttons(Some(index), true, true, p, cx, {
                                    let (workspace, tab) = (cx.weak_entity(), tab.clone());
                                    move |accept, window, cx| {
                                        let _ = workspace.update(cx, |workspace, cx| {
                                            workspace.decide_tracking_resource(
                                                &tab, &change, *accept, window, cx,
                                            );
                                        });
                                    }
                                }));
                                FocusRow::new(
                                    ("review-resource-focus", index),
                                    card,
                                    &review.scroll,
                                )
                            }))
                            // Going to a change moves the list after its cards are chosen.
                            .on_prepaint({
                                let scroll = review.scroll.clone();
                                let drawn = scroll.offset();
                                move |_, window, _| {
                                    if scroll.offset() != drawn {
                                        window.request_animation_frame();
                                    }
                                }
                            })
                            .map(|list| {
                                PanelList::new("review-scroll", list).tracked(&review.scroll)
                            }),
                    )
                    .when(tracking.is_some(), |panel| {
                        panel.child(
                            div()
                                .flex()
                                .flex_shrink_0()
                                .flex_wrap()
                                .justify_end()
                                .gap(metrics::S4)
                                .p(metrics::S8)
                                .border_t(metrics::SEPARATOR)
                                .border_color(p.border)
                                .children(
                                    [Command::RejectAllChanges, Command::AcceptAllChanges]
                                        .map(|command| command_button(command, None, p, cx)),
                                ),
                        )
                    })
            })
    }
}

/// The height of a card more than a panel's height from view. Hundreds of
/// changes are too many to draw each time, so only its room is kept.
pub(crate) fn out_of_sight(scroll: &ScrollHandle, index: usize) -> Option<Pixels> {
    let room = scroll.bounds();
    let card = scroll.bounds_for_item(index)?;
    let top = card.top() + scroll.offset().y;
    let near = top < room.bottom() + room.size.height
        && top + card.size.height > room.top() - room.size.height;
    (!near).then_some(card.size.height)
}

/// As much of a change as its card shows, in whole lines if there are several.
/// All of it is in the text.
pub(crate) fn start_of(text: &str) -> &str {
    let Some((end, _)) = text.char_indices().nth(400) else {
        return text;
    };
    let end = match text[..end].trim_end().rfind('\n') {
        Some(line) if !text[..line].trim().is_empty() => line,
        _ => text[..end].rfind(' ').unwrap_or(end),
    };
    &text[..end]
}

fn direction_prompt(
    name: &SharedString,
    losses: &[folio_docx::Loss],
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = Option<usize>> + use<> {
    let mut args = FluentArgs::new();
    args.set("name", name.to_string());
    let mut detail = tr("review-direction-detail").to_string();
    if !losses.is_empty() {
        detail.extend(['\n', '\n']);
        detail.push_str(&tr("review-import-losses"));
        for loss in losses {
            detail.push('\n');
            detail.push_str(&word_loss(loss));
        }
    }
    let answer = window.prompt(
        if losses.is_empty() {
            PromptLevel::Info
        } else {
            PromptLevel::Warning
        },
        &tr_args("review-direction-title", &args),
        Some(&detail),
        &[
            PromptButton::ok(tr("review-direction-proposal")),
            PromptButton::new(tr("review-direction-baseline")),
            PromptButton::cancel(tr("cancel")),
        ],
        cx,
    );
    async move { answer.await.ok() }
}
