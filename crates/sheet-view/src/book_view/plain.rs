//! The text behind a tab, as it is in the file. What one writes there goes to
//! the book at once: a section that cannot be read stays as it was written.
use std::{ops::Range, sync::Arc, time::Duration};

use folio_editor::{
    Editor, EditorAppearance, EditorEvent, Selection, SourceStyle, SpellingOptions,
};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};
use sheet_core::{Block, Kind};
use sheet_format::Cells;
use shell::{
    icons::regular,
    local_ai, metrics,
    palette::{CommandFamily, Palette},
    widgets::{CommandIcon, banner},
};

use super::{BookView, text::show_text};
use crate::l10n::{tr, tr_args};

const SIZE: f32 = 13.;
const LINE: f32 = 1.55;
/// To read a long tab again takes a while, so it waits for a pause.
const LONG: usize = 60_000;
const PAUSE: Duration = Duration::from_millis(400);
/// More bytes than this have one colour.
const MOST_COLORED: usize = 1_500_000;

pub(super) struct Plain {
    pub editor: Entity<Editor>,
    /// The sheet and the state of the book that it shows.
    of: Option<(u32, u64)>,
    /// Where each block of the tab begins.
    starts: Vec<usize>,
    dark: bool,
    /// What was written has still to go to the book.
    waits: Option<Task<()>>,
    problem: Option<SharedString>,
    _events: Subscription,
}

impl Plain {
    /// The block with the caret.
    pub fn block(&self, cx: &App) -> Option<usize> {
        let at = self.editor.read(cx).selections()[0].head;
        self.starts
            .partition_point(|start| *start <= at)
            .checked_sub(1)
    }
}

/// The colours of a tab: the lines that begin and end a section, what one says
/// about cells, and the formulas.
fn colors(text: &str, p: Palette) -> Vec<(Range<usize>, SourceStyle)> {
    let mut styles = Vec::new();
    if text.len() > MOST_COLORED {
        return styles;
    }
    let ink = |color: Hsla| SourceStyle {
        color: Some(color),
        ..SourceStyle::default()
    };
    let strong = SourceStyle {
        bold: true,
        ..ink(p.accent_ink)
    };
    let mut start = 0;
    let mut is_inside = false;
    for line in text.split_inclusive('\n') {
        let range = start..start + line.trim_end().len();
        start += line.len();
        let words = &text[range.clone()];
        if words.is_empty() {
            continue;
        }
        if words.starts_with(":::") {
            is_inside = !words.trim_matches(':').is_empty();
            styles.push((range, strong));
        } else if !is_inside {
            if words.starts_with('#') {
                styles.push((range, strong));
            }
        } else if words.starts_with('|') {
            let mut at = range.start;
            for cell in words.split_inclusive('|') {
                let body = cell.trim_end_matches('|');
                let head = body.len() - body.trim_start().len();
                let there = at + head..at + body.trim_end().len();
                if body.trim_start().starts_with('=') && !there.is_empty() {
                    styles.push((there, ink(CommandFamily::Blue.color(p))));
                }
                if body.len() < cell.len() {
                    styles.push((at + body.len()..at + cell.len(), ink(p.muted)));
                }
                at += cell.len();
            }
        } else {
            styles.push((range, ink(p.muted)));
        }
    }
    styles
}

/// Which row of a section, and which column in it, this place in its text is in.
fn row_and_column(section: &str, at: usize) -> Option<(u32, u32)> {
    let line = section[..at].rfind('\n').map_or(0, |end| end + 1);
    if !section[line..].starts_with('|') {
        return None;
    }
    let before = section[..line].lines().filter(|row| row.starts_with('|'));
    let mut is_escaped = false;
    let pipes = section[line..at].chars().filter(|&sign| {
        let is_pipe = sign == '|' && !is_escaped;
        is_escaped = sign == '\\' && !is_escaped;
        is_pipe
    });
    Some((before.count() as u32 + 1, (pipes.count() as u32).max(1)))
}

/// What the right-click menu of the text has below Cut, Copy and Paste.
fn plain_menu(
    menu: PopupMenu,
    selected: bool,
    page: &WeakEntity<BookView>,
    p: Palette,
) -> PopupMenu {
    let item = |label, glyph| {
        let icon = CommandIcon::new(glyph, CommandFamily::Neutral, p);
        PopupMenuItem::new(tr(label)).icon(icon.menu())
    };
    let shows = page.clone();
    let menu = menu
        .item(
            PopupMenuItem::new(tr("select-all")).action(Box::new(folio_editor::command::SelectAll)),
        )
        .separator()
        .item(
            item("show-in-sheet", regular::TABLE).on_click(move |_, window, cx| {
                let _ = shows.update(cx, |view, cx| view.show_in_sheet(window, cx));
            }),
        );
    if !local_ai::is_ready() {
        return menu;
    }
    let actions = [
        ("summarise-selection", local_ai::Action::Summarise),
        ("rewrite-selection", local_ai::Action::Rewrite),
    ];
    actions
        .into_iter()
        .fold(menu.separator(), |menu, (label, action)| {
            let page = page.clone();
            let item = item(label, regular::CHAT_SPARKLE).disabled(!selected);
            menu.item(item.on_click(move |_, _, cx| {
                let _ = page.update(cx, |_, cx| cx.emit(super::BookEvent::LocalAi(action)));
            }))
        })
}

impl BookView {
    /// The text of the sheet, while it is shown.
    pub fn plain_editor(&self) -> Option<&Entity<Editor>> {
        self.plain.as_ref().map(|plain| &plain.editor)
    }

    pub fn is_plain(&self) -> bool {
        self.plain.is_some()
    }

    /// The page, or the text of the tab, wherever one works now.
    pub fn focus_view(&self, window: &mut Window, cx: &mut App) {
        match &self.plain {
            Some(plain) => plain.editor.focus_handle(cx).focus(window, cx),
            None => self.focus.focus(window, cx),
        }
    }

    /// Shows the text behind the page, or the page again, at the same section.
    pub(crate) fn show_plain(&mut self, shows: bool, window: &mut Window, cx: &mut Context<Self>) {
        if shows == self.plain.is_some() {
            self.focus_view(window, cx);
            return;
        }
        if shows {
            if self.typing.is_some() && !self.commit(window, cx) {
                return;
            }
            let block = self.block_with_caret(window, cx);
            self.leave_texts(window, cx);
            let editor = cx.new(|cx| Editor::from_bytes(b"", cx).expect("text"));
            let page = cx.weak_entity();
            let options = cx.global::<crate::Look>().spelling.clone();
            editor.update(cx, |editor, cx| {
                editor.set_menu_items(move |menu, selected, _, _, cx| {
                    plain_menu(menu, selected, &page, Palette::interface(cx))
                });
                if let Some(options) = options {
                    let check = false;
                    editor.set_spelling(SpellingOptions { check, ..options }, cx);
                }
            });
            let events = cx.subscribe_in(&editor, window, |view, _, event, _, cx| match event {
                EditorEvent::Edited { .. } => view.plain_edited(cx),
                EditorEvent::SelectionChanged => {
                    cx.emit(super::BookEvent::Selected);
                    cx.notify();
                }
                _ => {}
            });
            self.plain = Some(Plain {
                editor,
                of: None,
                starts: Vec::new(),
                dark: Palette::interface(cx).dark,
                waits: None,
                problem: None,
                _events: events,
            });
            self.sync_plain(window, cx);
            self.go_to_block(block.unwrap_or_default(), window, cx);
        } else {
            self.take_plain(cx);
            let block = self.block_with_caret(window, cx);
            self.plain = None;
            self.focus.focus(window, cx);
            let section = block.and_then(|block| match self.blocks().get(block)? {
                Block::Section(section) => Some(section.id),
                _ => None,
            });
            if let Some(id) = section
                && self.selected.as_ref().is_none_or(|there| there.id != id)
            {
                self.select_cells(id, sheet_format::Cells::cell(1, 1), cx);
            }
            self.pane.reveal = self.selected.is_some();
        }
        // The hits are other ones.
        self.look_again(window, cx);
        cx.emit(super::BookEvent::Selected);
        cx.notify();
    }

    /// The page again, at the cell with the caret of the text.
    pub(crate) fn show_in_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plain) = &self.plain else {
            return;
        };
        let editor = plain.editor.read(cx);
        let at = editor.selections()[0].head;
        let block = plain.block(cx);
        let start = block.map_or(0, |block| plain.starts[block]);
        let place = row_and_column(&editor.snapshot().text()[start..], at - start);
        self.show_plain(false, window, cx);
        let (Some(block), Some((row, column))) = (block, place) else {
            return;
        };
        let Some(Block::Section(section)) = self.blocks().get(block) else {
            return;
        };
        if !section.has_cells() {
            return;
        }
        let (rows, columns) = section.size();
        // The names of the columns are the first row of a table.
        let row = row + u32::from(matches!(section.kind, Kind::Table(_)));
        let id = section.id;
        if row <= rows {
            self.select_cells(id, Cells::cell(row, column.min(columns)), cx);
            self.pane.reveal = true;
        }
    }

    /// Puts the caret where a block begins in the text.
    pub(crate) fn go_to_block(
        &mut self,
        block: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_plain(window, cx);
        let Some(plain) = &self.plain else {
            return;
        };
        let at = plain.starts.get(block).copied().unwrap_or_default();
        self.go_to_words(at..at, window, cx);
        self.focus_view(window, cx);
    }

    pub(crate) fn go_to_words(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(plain) = &self.plain {
            plain.editor.update(cx, |editor, cx| {
                let selection = Selection {
                    anchor: range.start,
                    head: range.end,
                };
                editor.jump_to(selection, window, cx);
            });
        }
    }

    /// The text that is shown, and where the caret is in it.
    pub(crate) fn plain_text(&self, cx: &App) -> Option<(String, usize)> {
        let editor = self.plain.as_ref()?.editor.read(cx);
        Some((editor.snapshot().text(), editor.selections()[0].head))
    }

    #[cfg(test)]
    pub(crate) fn plain_problem(&self) -> Option<SharedString> {
        self.plain.as_ref()?.problem.clone()
    }

    pub(super) fn highlight_plain(&self, ranges: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if let Some(plain) = &self.plain {
            let ranges: Arc<[Range<usize>]> = ranges.into();
            plain
                .editor
                .update(cx, |editor, cx| editor.set_highlights(ranges, cx));
        }
    }

    /// The editor shows what the book says.
    pub(super) fn sync_plain(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = (self.sheet(), self.book.state());
        let p = Palette::interface(cx);
        let Some(plain) = &mut self.plain else {
            return;
        };
        let is_same_look = plain.dark == p.dark;
        if plain.waits.is_some() || plain.of == Some(now) && is_same_look {
            return;
        }
        let Ok((text, starts)) = self.book.text_and_starts(self.tab) else {
            return;
        };
        let blocks = &self.book.doc().tabs[self.tab].blocks;
        plain.problem = blocks.iter().zip(&starts).find_map(|(block, start)| {
            let Block::Broken(_, problem) = block else {
                return None;
            };
            let first = text[..*start].matches('\n').count();
            let mut args = fluent_bundle::FluentArgs::new();
            // A problem from an edit counts from the start of its block.
            args.set("line", problem.line.max(first + 1));
            args.set("problem", problem.message.clone());
            Some(tr_args("problem-in-line", &args))
        });
        let is_other = plain.of.is_none_or(|(sheet, _)| sheet != now.0);
        plain.of = Some(now);
        plain.dark = p.dark;
        if self.takes && !is_other {
            show_text(&plain.editor, &text, true, window, cx);
        }
        plain.editor.update(cx, |editor, cx| {
            if !editor.matches_bytes(text.as_bytes()) {
                let top = is_other.then(|| vec![Selection::caret(0)]);
                let _ = editor.reload_bytes(text.as_bytes(), top, window, cx);
            }
            // The editor has one kind of line end.
            let offsets = editor.source_offsets(&text);
            let starts = starts.iter().map(|at| offsets.to_buffer(*at));
            plain.starts = starts.map(Option::unwrap_or_default).collect();
            let shown = editor.snapshot().text();
            editor.update_styles(0..usize::MAX, usize::MAX, colors(&shown, p), cx);
        });
    }

    fn plain_edited(&mut self, cx: &mut Context<Self>) {
        let sheet = self.sheet();
        let Some(plain) = &mut self.plain else {
            return;
        };
        let editor = plain.editor.read(cx);
        // The book itself put the text there.
        if plain.of == Some((sheet, self.book.state()))
            && self
                .book
                .text(self.tab)
                .is_ok_and(|text| editor.matches_bytes(text.as_bytes()))
        {
            return;
        }
        let is_long = editor.snapshot().len() > LONG;
        plain.waits = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = view.update(cx, |view, cx| view.take_plain(cx));
        }));
        if !is_long {
            self.take_plain(cx);
        }
        cx.emit(super::BookEvent::Changed);
        cx.notify();
    }

    /// Whether something was written that the book does not have yet.
    pub fn has_plain_waiting(&self) -> bool {
        self.plain
            .as_ref()
            .is_some_and(|plain| plain.waits.is_some())
    }

    /// What was written in the text goes to the book.
    pub fn take_plain(&mut self, cx: &mut Context<Self>) {
        let Some(plain) = &mut self.plain else {
            return;
        };
        if plain.waits.take().is_none() {
            return;
        }
        let text = String::from_utf8(plain.editor.read(cx).bytes()).expect("text");
        let tab = self.tab;
        self.write_text(cx, |book| book.set_tab_text(tab, &text));
    }

    pub(super) fn plain_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.sync_plain(window, cx);
        self.refresh_find(window, cx);
        let p = Palette::interface(cx);
        let plain = self.plain.as_ref()?;
        plain.editor.update(cx, |editor, cx| {
            let appearance = EditorAppearance {
                gutter_font: font(super::FAMILY),
                gutter_size: metrics::text_small(cx) * self.zoom,
                line_numbers: true,
                page: None,
                boxed: None,
            };
            editor.set_appearance(appearance, cx);
        });
        let size = px(SIZE * self.zoom);
        // As in Folio, the page runs off the top and the bottom.
        let page = div()
            .size_full()
            .pl(folio_editor::PAGE_INSET)
            .flex()
            .flex_col()
            .children(plain.problem.clone().map(|problem| {
                banner(p)
                    .flex_none()
                    .text_color(CommandFamily::Red.color(p))
                    .child(div().truncate().child(problem))
            }))
            .child(
                div()
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .bg(p.paper)
                    .font_family("JetBrains Mono")
                    .text_size(size)
                    .line_height(size * LINE)
                    .text_color(p.document_ink)
                    .child(plain.editor.clone()),
            );
        Some(page.into_any_element())
    }
}
