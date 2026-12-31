//! What there is in the book: its tabs, the sections in each, and the headings of its texts.
use std::rc::Rc;

use folio_format::Fields;
use gpui_kit::{App, Context, SharedString, Window};
use sheet_core::{Block, Id};
use sheet_format::Cells;

use super::BookView;
use crate::shape::Sort;

/// The first line of what cannot be read is not longer than this here.
const LONGEST: usize = 80;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    Tab,
    Section(Id, Sort),
    /// Where a heading, or the first words, are in the text of a block.
    Text(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub part: Part,
    pub tab: usize,
    pub block: usize,
    pub label: SharedString,
    pub depth: usize,
}

fn first_words(text: &str) -> Option<(usize, String)> {
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    let at = line.as_ptr() as usize - text.as_ptr() as usize;
    let words = line.trim().chars().take(LONGEST).collect();
    Some((at, words))
}

impl BookView {
    pub(crate) fn outline(&mut self) -> Rc<[Entry]> {
        let state = self.book.state();
        if let Some((of, entries)) = &self.kept_outline
            && *of == state
        {
            return Rc::clone(entries);
        }
        let mut entries = Vec::new();
        for (tab, sheet) in self.book.doc().tabs.iter().enumerate() {
            entries.push(Entry {
                part: Part::Tab,
                tab,
                block: 0,
                label: sheet.name.clone().into(),
                depth: 0,
            });
            // What follows a heading is under it.
            let mut level = 0;
            for (block, there) in sheet.blocks.iter().enumerate() {
                let mut add = |part, label: String, depth| {
                    entries.push(Entry {
                        part,
                        tab,
                        block,
                        label: label.into(),
                        depth,
                    });
                };
                let section = match there {
                    Block::Section(section) => section,
                    Block::Broken(text, _) => {
                        if let Some((at, words)) = first_words(text) {
                            add(Part::Text(at), words, level + 1);
                        }
                        continue;
                    }
                    Block::Space(_) => continue,
                };
                let sort = match &section.kind {
                    sheet_core::Kind::Text(text) => {
                        let document = folio_format::parse(text);
                        let mut has_headings = false;
                        for heading in document.headings() {
                            has_headings = true;
                            level = usize::from(heading.level);
                            let title = heading.node.title_text(&Fields::default(), None);
                            add(Part::Text(heading.node.span().start), title, level);
                        }
                        if has_headings {
                            continue;
                        }
                        Sort::Text
                    }
                    sheet_core::Kind::Grid(_) => Sort::Grid,
                    sheet_core::Kind::Table(_) => Sort::Table,
                    sheet_core::Kind::Report(_) => Sort::Report,
                    sheet_core::Kind::Charts(_) => Sort::Charts,
                    sheet_core::Kind::Buttons(_) => Sort::Buttons,
                };
                let part = Part::Section(section.id, sort);
                add(part, section.name.clone(), level + 1);
            }
        }
        let entries: Rc<[Entry]> = entries.into();
        self.kept_outline = Some((state, Rc::clone(&entries)));
        entries
    }

    /// The entry of the outline where one is.
    pub(crate) fn outline_place(&self, entries: &[Entry], window: &Window, cx: &App) -> usize {
        let first = entries
            .iter()
            .position(|entry| entry.tab == self.tab)
            .unwrap_or_default();
        let Some(block) = self.block_with_caret(window, cx) else {
            return first;
        };
        let of_block = entries
            .iter()
            .rposition(|entry| entry.tab == self.tab && entry.block <= block);
        let place = of_block.unwrap_or(first);
        // The first heading of a text, and not the last.
        let entry = &entries[place];
        let is_same = |other: &Entry| (other.tab, other.block) == (entry.tab, entry.block);
        entries
            .iter()
            .position(|other| other.part != Part::Tab && is_same(other))
            .unwrap_or(place)
    }

    /// Goes to a part of the book, and shows it from its beginning.
    pub(crate) fn go_to_entry(
        &mut self,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_tab(entry.tab, window, cx);
        match entry.part {
            Part::Tab => {
                self.focus_view(window, cx);
                return;
            }
            Part::Section(id, _) => self.go_to(id, Cells::cell(1, 1), window, cx),
            Part::Text(_) if self.plain.is_some() => self.go_to_block(entry.block, window, cx),
            Part::Text(at) => self.show_words(entry.block, at..at, window, cx),
        }
        self.pane.to_top = Some(entry.block);
        cx.notify();
    }
}
