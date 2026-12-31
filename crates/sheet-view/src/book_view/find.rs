//! Finding and replacing what the cells show, what is written in them, and the words of the
//! texts.
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    time::{Duration, Instant},
};

use fluent_bundle::FluentArgs;
use gpui_kit::{prelude::*, *};
use regex::{NoExpand, Regex};
use sheet_core::{Block, Book, Id, Kind};
use sheet_format::Cells;
use shell::find::{Found, Wanted};

use super::{BookEvent, BookView, typing::write_cell};
use crate::{l10n::tr_args, typed};

/// More than this are not looked for: nobody goes through them.
const MOST: usize = 100_000;

/// It looks for so long at a time, and then lets others work.
const MOMENT: Duration = Duration::from_millis(6);
const BREATH: Duration = Duration::from_millis(1);

/// A row and a column.
type Cell = (u32, u32);
/// A tab, a block, a row and a column.
type Reading = (usize, usize, u32, u32);

#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Cell(Id, u32, u32),
    /// Words in a text: its tab and block, and where they are in it.
    Words(usize, usize, Range<usize>),
    /// Words in the text behind the page.
    Plain(Range<usize>),
}

pub(crate) struct Find {
    wanted: Wanted,
    /// Looks at what is written in the cells, and not at what they show.
    written: bool,
    hits: Vec<Hit>,
    now: Option<usize>,
    /// The cells of the hits, in the order of the page.
    cells: HashMap<Id, Vec<Cell>>,
    /// The state of the book that the hits are of, and the sheet.
    of: Option<(u64, usize)>,
    /// The rest of a long search.
    task: Option<Task<()>>,
}

impl Find {
    /// The hits of a section between two rows, and the one that one is at.
    pub(super) fn hits_in(
        &self,
        id: Id,
        rows: std::ops::RangeInclusive<u32>,
    ) -> (Vec<Cell>, Option<Cell>) {
        let cells = self.cells.get(&id).map_or(&[][..], Vec::as_slice);
        let first = cells.partition_point(|(row, _)| row < rows.start());
        let last = cells.partition_point(|(row, _)| row <= rows.end());
        let now = self.now.and_then(|now| match self.hits.get(now) {
            Some(Hit::Cell(of, row, column)) if *of == id => Some((*row, *column)),
            _ => None,
        });
        (cells[first..last.max(first)].to_vec(), now)
    }

    pub(super) fn plain_hits(&self) -> Vec<Range<usize>> {
        let hits = self.hits.iter().filter_map(|hit| match hit {
            Hit::Plain(range) => Some(range.clone()),
            _ => None,
        });
        hits.collect()
    }

    /// The words found in a text, and those that one is at.
    pub(super) fn words_in(&self, tab: usize, block: usize) -> Vec<Range<usize>> {
        let hits = self.hits.iter().filter_map(|hit| match hit {
            Hit::Words(t, b, range) if (*t, *b) == (tab, block) => Some(range.clone()),
            _ => None,
        });
        hits.collect()
    }
}

/// Where a search is in a tab: a block and a row.
#[derive(Clone, Copy)]
struct Search {
    tab: usize,
    block: usize,
    row: u32,
}

impl Search {
    fn of(tab: usize) -> Self {
        Self {
            tab,
            block: 0,
            row: 0,
        }
    }

    /// Looks on in the order in which one reads, for a moment. Says whether
    /// that was all.
    fn go_on(&mut self, book: &Book, matcher: &Regex, written: bool, hits: &mut Vec<Hit>) -> bool {
        let begun = Instant::now();
        let Some(tab) = book.doc().tabs.get(self.tab) else {
            return true;
        };
        while let Some(block) = tab.blocks.get(self.block) {
            let section = match block {
                Block::Space(text) | Block::Broken(text, _) => {
                    let found = matcher.find_iter(text);
                    hits.extend(found.map(|f| Hit::Words(self.tab, self.block, f.range())));
                    self.block += 1;
                    continue;
                }
                Block::Section(section) => section,
            };
            if let Some(words) = section.words() {
                let found = matcher.find_iter(words);
                hits.extend(found.map(|f| Hit::Words(self.tab, self.block, f.range())));
                self.block += 1;
                continue;
            }
            let id = section.id;
            let (rows, columns) = section.size();
            // Nothing can be written in an answer.
            if self.row >= rows || written && section.report().is_some() {
                (self.block, self.row) = (self.block + 1, 0);
                continue;
            }
            self.row += 1;
            let row = self.row;
            for column in 1..=columns {
                if !book.is_filled(id, row, column) {
                    continue;
                }
                let text = if written {
                    // The formula of a column is written once.
                    if row > 2 && book.column_formula(id, column).is_some() {
                        continue;
                    }
                    typed::text_to_edit(book, (id, row, column))
                } else {
                    book.shown_text(id, row, column)
                };
                if matcher.is_match(&text) {
                    hits.push(Hit::Cell(id, row, column));
                }
            }
            if hits.len() > MOST {
                return true;
            }
            if row.is_multiple_of(64) && begun.elapsed() > MOMENT {
                return false;
            }
        }
        true
    }
}

impl BookView {
    /// Shows where something is in the sheet, or nothing. `written` looks at
    /// what is written in the cells, and `goes` to the first place from where
    /// one is.
    pub fn look_for(
        &mut self,
        wanted: Option<Wanted>,
        written: bool,
        goes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.find.as_ref().map(|find| (&find.wanted, find.written));
        if known == wanted.as_ref().map(|wanted| (wanted, written)) {
            return;
        }
        self.find = wanted.map(|wanted| Find {
            wanted,
            written,
            hits: Vec::new(),
            now: None,
            cells: HashMap::new(),
            of: None,
            task: None,
        });
        if self.find.is_some() {
            self.search(goes, window, cx);
        } else {
            self.highlight_words(cx);
            cx.notify();
        }
    }

    pub fn found(&self) -> Found {
        self.find
            .as_ref()
            .map_or_else(Found::default, |find| Found {
                current: find.now.map_or(0, |now| now + 1),
                total: find.hits.len(),
                searching: find.task.is_some(),
            })
    }

    /// Asks for the place where one writes what to look for.
    pub(crate) fn open_find(
        &mut self,
        replaces: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.typing.is_none() || self.commit(window, cx) {
            cx.emit(BookEvent::Find(replaces));
        }
    }

    /// Looks again after something changed in the book.
    pub(super) fn refresh_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = (self.book.state(), self.tab);
        if self
            .find
            .as_ref()
            .is_some_and(|find| find.of != Some(state))
        {
            self.search(false, window, cx);
        }
    }

    /// Looks again in what is shown now: the page, or the text behind it.
    pub(super) fn look_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search(false, window, cx);
    }

    /// `goes` shows the first match from where one is.
    fn search(&mut self, goes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.reading_place();
        let Some(find) = &mut self.find else {
            return;
        };
        find.of = Some((self.book.state(), self.tab));
        find.hits.clear();
        find.cells.clear();
        find.now = None;
        find.task = None;
        let matcher = find.wanted.matcher();
        if let Some((text, caret)) = self.plain_text(cx) {
            if let (Some(matcher), Some(find)) = (matcher, &mut self.find) {
                let found = matcher.find_iter(&text).take(MOST);
                let ranges: Vec<_> = found.map(|found| found.range()).collect();
                let after = ranges.partition_point(|range| range.end < caret);
                find.now = (!ranges.is_empty()).then_some(after % ranges.len().max(1));
                find.hits = ranges.into_iter().map(Hit::Plain).collect();
            }
            self.highlight_words(cx);
            if goes {
                self.show_hit(window, cx);
            }
            cx.notify();
            return;
        }
        if let Some(matcher) = matcher {
            let mut search = Search::of(self.tab);
            if !self.search_on(&mut search, &matcher, here, goes, window, cx) {
                let task = cx.spawn_in(window, async move |view, cx| {
                    loop {
                        // What one does meanwhile goes first.
                        cx.background_executor().timer(BREATH).await;
                        let done = view.update_in(cx, |view, window, cx| {
                            view.search_on(&mut search, &matcher, here, goes, window, cx)
                        });
                        if done.unwrap_or(true) {
                            break;
                        }
                    }
                });
                if let Some(find) = &mut self.find {
                    find.task = Some(task);
                }
            }
        }
        self.highlight_words(cx);
        cx.notify();
    }

    fn search_on(
        &mut self,
        search: &mut Search,
        matcher: &Regex,
        here: Reading,
        goes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(find) = &mut self.find else {
            return true;
        };
        let known = find.hits.len();
        let done = search.go_on(&self.book, matcher, find.written, &mut find.hits);
        let doc = self.book.doc();
        let mut has_words = false;
        for (index, hit) in find.hits.iter().enumerate().skip(known) {
            let place = match hit {
                Hit::Cell(id, row, column) => {
                    find.cells.entry(*id).or_default().push((*row, *column));
                    let (tab, block) = doc.place(*id).unwrap_or_default();
                    (tab, block, *row, *column)
                }
                Hit::Words(tab, block, _) => {
                    has_words = true;
                    (*tab, *block, 0, 0)
                }
                Hit::Plain(_) => continue,
            };
            if find.now.is_none() && place >= here {
                find.now = Some(index);
            }
        }
        let is_first = find.now.is_some_and(|now| now >= known);
        // From the end, it goes on at the start.
        let is_over = done && find.now.is_none() && !find.hits.is_empty();
        if is_over {
            find.now = Some(0);
        }
        if done {
            find.task = None;
        }
        if has_words {
            self.highlight_words(cx);
        }
        if goes && (is_first || is_over) {
            self.show_hit(window, cx);
        }
        cx.notify();
        done
    }

    /// The tab, the block, the row and the column where one is.
    fn reading_place(&self) -> Reading {
        let place = self.active().and_then(|(id, row, column)| {
            let (tab, block) = self.book.doc().place(id)?;
            Some((tab, block, row, column))
        });
        place.unwrap_or((self.tab, 0, 0, 0))
    }

    pub fn find_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            self.open_find(false, window, cx);
            return;
        };
        let count = find.hits.len();
        if let Some(now) = find.now {
            let step = if forward { 1 } else { count - 1 };
            find.now = Some((now + step) % count);
            self.show_hit(window, cx);
        }
        cx.notify();
    }

    fn show_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hit = self
            .find
            .as_ref()
            .and_then(|find| find.hits.get(find.now?).cloned());
        let focused = window.focused(cx);
        match hit {
            Some(Hit::Cell(id, row, column)) => {
                let cells = Cells::cell(row, column);
                self.drop_words(window, cx);
                self.go_to(id, cells, window, cx);
            }
            Some(Hit::Words(tab, block, range)) => {
                self.show_tab(tab, window, cx);
                self.show_words(block, range, window, cx);
            }
            Some(Hit::Plain(range)) => self.go_to_words(range, window, cx),
            None => return,
        }
        // One goes on looking.
        if let Some(focused) = focused {
            focused.focus(window, cx);
        }
    }

    pub fn replace_one(&mut self, replacement: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let (Some(now), Some(matcher)) = (find.now, find.wanted.matcher()) else {
            return;
        };
        let hit = find.hits[now].clone();
        self.replace(&[hit], &matcher, replacement, cx);
        self.search(false, window, cx);
        if let Some(find) = &mut self.find {
            // What was replaced can match again.
            let count = find.hits.len();
            find.now = (count > 0).then_some(if now < count { now } else { 0 });
        }
        self.show_hit(window, cx);
    }

    pub fn replace_all(&mut self, replacement: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        let Some(matcher) = find.wanted.matcher() else {
            return;
        };
        if find.task.take().is_some() {
            // All of them, and not those found until now.
            find.hits.clear();
            let mut search = Search::of(self.tab);
            while !search.go_on(&self.book, &matcher, true, &mut find.hits) {}
        }
        let hits = find.hits.clone();
        if let Some((replaced, left)) = self.replace(&hits, &matcher, replacement, cx) {
            let mut args = FluentArgs::new();
            args.set("count", replaced);
            args.set("left", left);
            let key = if left > 0 {
                "replaced-some"
            } else {
                "replaced-all"
            };
            self.notice = Some(tr_args(key, &args));
        }
        self.search(false, window, cx);
    }

    /// Writes a word another way in some cells, as one step.
    pub(super) fn replace_word(
        &mut self,
        places: &[(Id, u32, u32)],
        word: &str,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        let wanted = Wanted {
            words: word.to_owned().into(),
            match_case: true,
            whole_words: true,
        };
        if let Some(matcher) = wanted.matcher() {
            let hits = places.iter();
            let hits = hits.map(|(id, row, column)| Hit::Cell(*id, *row, *column));
            self.replace(&hits.collect::<Vec<_>>(), &matcher, replacement, cx);
        }
    }

    /// Replaces what matches in some places, as one step. Says in how many it
    /// did, and how many it left because the new text does not fit there.
    fn replace(
        &mut self,
        hits: &[Hit],
        matcher: &Regex,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Option<(usize, usize)> {
        if let Some((mut text, _)) = self.plain_text(cx) {
            for hit in hits.iter().rev() {
                if let Hit::Plain(range) = hit {
                    text.replace_range(range.clone(), replacement);
                }
            }
            let tab = self.tab;
            self.edit("step-replace", cx, |book| book.set_tab_text(tab, &text))?;
            return Some((hits.len(), 0));
        }
        let mut inputs = Vec::new();
        // The words of a text are replaced from the last, so that the ones
        // before them stay where they are.
        let mut texts: BTreeMap<(usize, usize), Vec<Range<usize>>> = BTreeMap::new();
        for hit in hits {
            match hit {
                Hit::Cell(id, row, column) => {
                    let old = typed::text_to_edit(&self.book, (*id, *row, *column));
                    let new = matcher.replace_all(&old, NoExpand(replacement));
                    if new != old {
                        let is_name = *row == 1
                            && self
                                .book
                                .section(*id)
                                .is_ok_and(|section| !matches!(section.kind, Kind::Grid(_)));
                        let input = if is_name {
                            let name = sheet_format::Input::Text(new.into_owned());
                            (name, sheet_format::Emphasis::NONE)
                        } else {
                            self.read_typed(*id, *row, *column, &new)
                        };
                        inputs.push((*id, *row, *column, input));
                    }
                }
                Hit::Words(tab, block, range) => {
                    texts.entry((*tab, *block)).or_default().push(range.clone());
                }
                Hit::Plain(_) => {}
            }
        }
        self.edit("step-replace", cx, |book| {
            let (mut done, mut left) = (0, 0);
            for (id, row, column, input) in inputs {
                match write_cell(book, id, row, column, input) {
                    Ok(()) => done += 1,
                    Err(_) => left += 1,
                }
            }
            for ((tab, block), mut ranges) in texts.into_iter().rev() {
                let section = book.words_at(tab, block);
                let mut text = match section.and_then(|id| book.section(id).ok()?.words()) {
                    Some(words) => words.to_owned(),
                    None => book.block_text(tab, block)?.to_string(),
                };
                ranges.sort_by_key(|range| range.start);
                for range in ranges.iter().rev() {
                    text.replace_range(range.clone(), replacement);
                }
                done += ranges.len();
                match section {
                    Some(id) => book.write_words(id, text)?,
                    None => book.write_broken(tab, block, &text)?,
                }
            }
            Ok((done, left))
        })
    }
}
