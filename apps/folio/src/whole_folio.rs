//! Which parts of a folio its table of contents lists, and which ones go on paper together: all
//! of them, only the documents, or those that somebody chose.
use std::{collections::HashMap, io, path::Path, sync::Arc};

use folio_format::Window as Shown;
use folio_package::{Folio, FolioDocument, PartKind};
use gpui_kit::{
    base::TestTextExt as _,
    component::{
        Selectable,
        checkbox::Checkbox,
        menu::{DropdownMenu as _, PopupMenuItem},
        popover::Popover,
    },
    prelude::*,
    *,
};
use sheet_links::windows::{self, Windows};
use shell::{explorer::tree_icon, widgets::MenuTrigger as _};

use crate::{
    books::OpenBook,
    chrome::{ButtonLabel, button, icon},
    documents::{DocumentView, SheetsOnPaper},
    explorer::file_glyph,
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    ui_assets::regular,
    workspace::Workspace,
};

/// What the choice of parts is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Contents,
    Paper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Included {
    WholeFolio,
    OnlyDocuments,
    Chosen,
}

impl Included {
    fn of(parts: &[Part], has_all: bool) -> Self {
        // Support is no part of either, until it is chosen.
        let is_in = |part: &Part| part.is_ticked != part.is_support;
        if has_all && parts.iter().all(is_in) {
            return Self::WholeFolio;
        }
        let mut documents = parts.iter().filter(|part| part.is_document());
        match !has_all && documents.all(is_in) {
            true => Self::OnlyDocuments,
            false => Self::Chosen,
        }
    }

    fn name(self) -> SharedString {
        tr(match self {
            Self::WholeFolio => key("include-whole-folio"),
            Self::OnlyDocuments => key("include-only-documents"),
            Self::Chosen => key("include-chosen"),
        })
    }
}

/// A part of the folio, and whether it is in.
#[derive(Clone)]
pub(crate) struct Part {
    pub file: String,
    pub name: SharedString,
    pub kind: PartKind,
    pub is_support: bool,
    pub is_ticked: bool,
}

impl Part {
    fn is_document(&self) -> bool {
        self.kind == PartKind::Document
    }
}

/// The sheets of a folio that prints them with its documents, as of a state of its book.
pub(crate) struct OnPaper {
    book: EntityId,
    state: u64,
    asked: Vec<Shown>,
    pub sheets: Arc<SheetsOnPaper>,
    pub windows: Arc<Windows>,
}

pub(crate) type FoliosOnPaper = HashMap<std::path::PathBuf, OnPaper>;

fn is_all(purpose: Purpose, view: &DocumentView, cx: &App) -> bool {
    let editor = view.editor.read(cx);
    match purpose {
        Purpose::Contents => editor
            .picked_contents()
            .is_none_or(|(_, look)| !look.only_documents),
        Purpose::Paper => editor
            .package_fields()
            .is_some_and(|fields| fields.prints_everything()),
    }
}

impl Workspace {
    /// The parts to choose from. None where the folio has nothing but documents, and one alone.
    pub(crate) fn included_parts(
        &self,
        purpose: Purpose,
        cx: &App,
    ) -> Option<(Included, Vec<Part>)> {
        let view = self.tabs.active()?.read(cx);
        let root = view.folio_path()?;
        let has_all = is_all(purpose, view, cx);
        let parts = self.known_parts(&root)?;
        let parts = parts.filter(|part| part.kind() != PartKind::Other);
        let parts: Vec<_> = parts
            .map(|part| {
                let is_marked = match purpose {
                    Purpose::Contents => part.is_listed(),
                    Purpose::Paper => part.is_printed(),
                };
                Part {
                    file: part.file().to_owned(),
                    name: part.name().to_owned().into(),
                    kind: part.kind(),
                    is_support: part.is_support(),
                    is_ticked: is_marked && (has_all || part.kind() == PartKind::Document),
                }
            })
            .collect();
        (parts.len() > 1).then(|| (Included::of(&parts, has_all), parts))
    }

    /// Has sheets or presentations that could go in the same PDF as the documents, or a Support.
    pub(crate) fn could_print_more(&self, cx: &App) -> bool {
        let parts = self.included_parts(Purpose::Paper, cx);
        parts.is_some_and(|(_, parts)| {
            let mut parts = parts.iter();
            parts.any(|part| !part.is_document() || part.is_support)
        })
    }

    pub(crate) fn include(
        &mut self,
        purpose: Purpose,
        included: Included,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_all = included == Included::WholeFolio;
        self.set_included(purpose, has_all, |part| !part.is_support(), window, cx);
    }

    /// Takes a part in or out. The others stay as they are.
    pub(crate) fn toggle_part(
        &mut self,
        purpose: Purpose,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, parts)) = self.included_parts(purpose, cx) else {
            return;
        };
        let is_ticked = |of: &FolioDocument| {
            let part = parts.iter().find(|part| part.file == of.file());
            part.is_none_or(|part| part.is_ticked != (of.file() == file))
        };
        self.set_included(purpose, true, is_ticked, window, cx);
    }

    /// Other parts of the folio of this document go on its pages now.
    pub(crate) fn paper_changed(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.tabs.get(id).cloned();
        let Some(root) = tab.and_then(|tab| tab.read(cx).folio_path()) else {
            return;
        };
        self.ready_for_paper(&root, window, cx);
        self.schedule_pages(&root, cx);
        self.refresh_output(true, cx);
        self.check_send_again(window, cx);
    }

    fn set_included(
        &mut self,
        purpose: Purpose,
        has_all: bool,
        is_in: impl Fn(&FolioDocument) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let Some(root) = tab.read(cx).folio_path() else {
            return;
        };
        if is_all(purpose, tab.read(cx), cx) != has_all {
            match purpose {
                Purpose::Contents => {
                    let editor = tab.read(cx).editor.clone();
                    let only = (!has_all).then(|| "documents".into());
                    editor.update(cx, |editor, cx| {
                        editor.set_contents_words(&[("only", only)], window, cx);
                    });
                }
                Purpose::Paper => {
                    let value = if has_all { "everything" } else { "" };
                    tab.update(cx, |tab, cx| tab.commit_field("print", value, cx));
                }
            }
        }
        let result: io::Result<()> = (|| {
            let mut folio = Folio::open(&root)?;
            let mut parts = folio.parts().to_vec();
            for part in &mut parts {
                let is_in = is_in(part);
                match purpose {
                    Purpose::Contents => part.set_listed(is_in),
                    Purpose::Paper => part.set_printed(is_in),
                }
            }
            if parts != folio.parts() {
                folio.write_parts(&parts)?;
                self.changed_folio(&root, &folio, window, cx);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.file_error(&root, error, cx);
        }
        if purpose == Purpose::Paper {
            self.paper_changed(tab.entity_id(), window, cx);
        }
        cx.notify();
    }

    /// Whether the folio goes on paper with its sheets, which are then kept ready for it.
    pub(crate) fn prints_sheets(&self, root: &Path, cx: &App) -> bool {
        let is_sheet = |part: &FolioDocument| part.kind() == PartKind::Sheet;
        self.documents_of(root, cx)
            .iter()
            .any(|tab| is_all(Purpose::Paper, tab.read(cx), cx))
            && self
                .known_parts(root)
                .is_some_and(|mut parts| parts.any(is_sheet))
    }

    /// Reads the sheets for a folio that prints them, and what its slides show of them.
    pub(crate) fn ready_for_paper(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prints_sheets(root, cx) {
            self.on_paper.remove(root);
            return;
        }
        let book = match self.open_book(root, window, cx) {
            Ok(book) => book,
            Err(error) => return self.file_error(root, error, cx),
        };
        self.follow_paper(root, book, window, cx);
    }

    fn follow_paper(
        &mut self,
        root: &Path,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.book(id).map(|book| book.view.clone()) else {
            return false;
        };
        let state = view.read(cx).book.state();
        let decks = self.decks(root, cx).into_iter();
        let asked: Vec<_> = decks.flat_map(|(_, deck)| deck.windows()).collect();
        let known = self.on_paper.get(root).filter(|known| known.book == id);
        let sheets = known.filter(|known| known.state == state);
        if sheets.is_some_and(|known| known.asked == asked) {
            return false;
        }
        let sheets = match sheets {
            Some(known) => known.sheets.clone(),
            None => Arc::new(view.update(cx, |view, _| view.all_for_print(window))),
        };
        let book = &view.read(cx).book;
        let decks = self.decks(root, cx).into_iter();
        let seen = decks.flat_map(|(_, deck)| windows::windows(book, deck, sheet_view::CHARTS));
        let on_paper = OnPaper {
            book: id,
            state,
            asked,
            sheets,
            windows: Arc::new(seen.collect()),
        };
        self.on_paper.insert(root.to_owned(), on_paper);
        true
    }

    /// Keeps the pages of the folio in front as its sheets are.
    pub(crate) fn sync_paper(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.tabs.active().and_then(|tab| tab.read(cx).folio_path()) else {
            return;
        };
        if !self.prints_sheets(&root, cx) {
            self.on_paper.remove(&root);
            return;
        }
        if let Some(book) = self.book_at(&root).map(OpenBook::id) {
            if self.follow_paper(&root, book, window, cx) {
                self.schedule_pages(&root, cx);
                self.refresh_output(true, cx);
            }
        } else if self.unread_sheets.as_ref() != Some(&root) {
            // One that cannot be read says so once.
            self.unread_sheets = Some(root.clone());
            cx.defer_in(window, move |workspace, window, cx| {
                workspace.ready_for_paper(&root, window, cx);
                workspace.schedule_pages(&root, cx);
                workspace.refresh_output(true, cx);
            });
        }
    }

    /// The levels and the parts that the table of contents has, beside it.
    pub(crate) fn contents_controls(
        &self,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<(Entity<folio_editor::Editor>, Vec<AnyElement>)> {
        let editor = self.tabs.active()?.read(cx).editor.clone();
        let (_, look) = editor.read(cx).picked_contents()?;
        let mut controls = Vec::new();
        let mut args = fluent_bundle::FluentArgs::new();
        args.set("levels", u32::from(look.levels));
        let levels = small_control("contents-levels", tr_args("contents-levels", &args), p, cx);
        let of = editor.clone();
        let levels = levels.menu_trigger().dropdown_menu(move |menu, _, _| {
            (1..=folio_format::ContentsLook::default().levels).fold(menu, |menu, levels| {
                let mut args = fluent_bundle::FluentArgs::new();
                args.set("levels", u32::from(levels));
                let editor = of.clone();
                let item = PopupMenuItem::new(tr_args("contents-levels", &args));
                let item = item.checked(levels == look.levels);
                menu.item(item.on_click(move |_, window, cx| {
                    // All of them need no word.
                    let all = folio_format::ContentsLook::default().levels;
                    let word = (levels != all).then(|| levels.to_string());
                    editor.update(cx, |editor, cx| {
                        editor.set_contents_words(&[("levels", word)], window, cx);
                    });
                }))
            })
        });
        controls.push(levels.into_any_element());
        if let Some((included, _)) = self.included_parts(Purpose::Contents, cx) {
            let mut args = fluent_bundle::FluentArgs::new();
            args.set("parts", included.name().to_string());
            let label = tr_args("contents-include", &args);
            let workspace = cx.weak_entity();
            let parts = Popover::new("contents-include")
                .p(Pixels::ZERO)
                .anchor(Anchor::TopLeft)
                .trigger(small_control("contents-include-choose", label, p, cx).menu_trigger())
                .content(move |_, _, cx| {
                    let choices = workspace.upgrade().and_then(|workspace| {
                        let read = workspace.read(cx);
                        read.include_choices(Purpose::Contents, workspace.downgrade(), p, cx)
                    });
                    div()
                        .w(metrics::INCLUDE_WIDTH)
                        .p(metrics::S8)
                        .children(choices)
                });
            #[cfg(debug_assertions)]
            let parts = parts.when(
                cx.try_global::<shell::ribbon::CaptureMenu>()
                    .is_some_and(|menu| menu.0 == "contents-include"),
                |parts| parts.open(true).overlay_closable(false),
            );
            controls.push(parts.into_any_element());
        }
        Some((editor, controls))
    }

    /// The whole folio, only the documents, or the parts that are ticked.
    pub(crate) fn include_choices(
        &self,
        purpose: Purpose,
        workspace: WeakEntity<Self>,
        p: Palette,
        cx: &App,
    ) -> Option<Div> {
        let (included, parts) = self.included_parts(purpose, cx)?;
        let presets = [
            (key("include-whole-folio"), Included::WholeFolio),
            (key("include-only-documents"), Included::OnlyDocuments),
        ];
        let presets = presets.map(|(name, choice)| {
            let workspace = workspace.clone();
            button(name, p, cx)
                .label_text(tr(name), cx)
                .selected(included == choice)
                .toggled(included == choice)
                .when(included == choice, |button| button.bg(p.selection))
                .on_click(move |_, window, cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.include(purpose, choice, window, cx);
                    });
                })
        });
        let rows = parts.into_iter().enumerate().map(|(index, part)| {
            let workspace = workspace.clone();
            let file = part.file.clone();
            let check = Checkbox::new(("include-part", index))
                .label(part.name.clone())
                .checked(part.is_ticked)
                .on_change(move |_: &bool, window, cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.toggle_part(purpose, &file, window, cx);
                    });
                });
            div()
                .flex()
                .items_center()
                .gap(metrics::S8)
                .child(tree_icon(file_glyph(&part.file), p.ink))
                .child(div().flex_1().min_w(Pixels::ZERO).child(check))
                .when(part.is_support, |row| {
                    let name = tr("explorer-support");
                    let small = div()
                        .text_size(metrics::text_small(cx))
                        .line_height(relative(1.));
                    row.child(small.text_color(p.muted).child(name))
                })
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(metrics::S8)
                .text_size(metrics::text(cx))
                .child(shell::panels::tools::segments(p, presets))
                .child(
                    div()
                        .id("include-parts")
                        .flex()
                        .flex_col()
                        .gap(metrics::S8)
                        .max_h(metrics::INCLUDE_HEIGHT)
                        .overflow_y_scroll()
                        .children(rows),
                ),
        )
    }
}

fn small_control(
    id: &'static str,
    label: SharedString,
    p: Palette,
    cx: &App,
) -> component::button::Button {
    button(id, p, cx)
        .h(metrics::control_small(cx))
        .px(metrics::S8)
        .accessibility_label(label.clone())
        .child(
            div()
                .flex()
                .items_center()
                .gap(metrics::S4)
                .child(label.clone().test_text(label))
                .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted)),
        )
}
