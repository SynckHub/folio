//! What the commands do to the book, with where one was before and after each.
use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::{Duration, Instant},
};

use folio_format::NumberFormat;
use gpui_kit::{
    component::{
        input::{InputEvent, InputState},
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};
use sheet_core::{Block, Book, Edge, Finding, Id, Limit, LimitKind, Paste, Which};
use sheet_format::{
    self as format, Area, Attribute, Cells, ChartKind, Fit, Input, Look, cell_name, column_name,
};
use shell::palette::{CommandFamily, Palette};

use super::{BookEvent, BookView, Brush, Selected, ask::Question, text::Key};
use crate::{
    cells::USUAL_POINTS,
    commands::Command,
    formats,
    l10n::{tr, tr_args, tr_with},
    paint::Mark,
    shape::Sort,
    typed::{self, Habits},
};

const SIZES: [u32; 14] = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72];
/// So many steps can be undone, and one place is kept for each.
const PLACES: usize = 400;

/// The next size of a text that is larger than this one, or smaller.
pub(super) fn next_size(now: u32, larger: bool) -> Option<u32> {
    let mut sizes = SIZES.iter().copied();
    match larger {
        true => sizes.find(|size| *size > now),
        false => sizes.rfind(|size| *size < now),
    }
}

/// What was worked out for one state of the book.
#[derive(Default)]
pub(super) struct Kept {
    /// Where one was in each state, so that undo goes back there.
    places: BTreeMap<u64, (usize, Option<Selected>)>,
    findings: Option<(u64, Rc<[Finding]>)>,
    /// The findings are found again in a pause, if that takes long.
    is_slow: bool,
    later: Option<(u64, Task<()>)>,
    /// The state of the book and that of the findings, and their signs.
    marks: Option<((u64, u64), Marks)>,
}

/// Longer than this would be felt while one writes.
const SLOW: Duration = Duration::from_millis(8);
const PAUSE: Duration = Duration::from_millis(300);

/// What a line of a menu does.
type Act = Box<dyn Fn(&mut BookView, &mut Window, &mut Context<BookView>)>;

type Marks = Rc<HashMap<Id, HashMap<(u32, u32), Mark>>>;

impl BookView {
    // One step --------------------------------------------------------------

    /// Changes the book as one step, or says why it cannot be.
    pub fn edit<T>(
        &mut self,
        label: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Book) -> sheet_core::Result<T>,
    ) -> Option<T> {
        self.remember_place();
        let state = self.book.state();
        self.typed_at = None;
        let was = self.fixed.is_some().then(|| self.book.now());
        match self.book.change(&tr(label), change) {
            Ok(done) => {
                if let Some((fixed, was)) = self.fixed.clone().zip(was)
                    && !self.book.is_at(&was)
                    && !(fixed.comments && self.book.difference(&was).is_comments())
                {
                    self.book.forget_step();
                    self.notice = Some(fixed.why);
                    cx.notify();
                    return None;
                }
                self.notice = None;
                if self.book.state() != state {
                    self.changed.clear();
                    self.refresh(cx);
                    self.remember_place();
                }
                Some(done)
            }
            Err(error) => {
                self.notice = Some(sentence(&error).into());
                cx.notify();
                None
            }
        }
    }

    /// A change to the selected cells. A grid grows to hold those after its end.
    pub(super) fn edit_here<T>(
        &mut self,
        label: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Book) -> sheet_core::Result<T>,
    ) -> Option<T> {
        let here = self.selected.as_ref().map(|selected| selected.id);
        let cells = self.selected_cells();
        if let Some(id) = here {
            self.unfold_section(id);
        }
        self.edit(label, cx, |book| {
            if let Some(id) = here
                && book.section(id)?.grid().is_some()
            {
                for cells in cells {
                    book.grow(id, cells.last_row, cells.last_column)?;
                }
            }
            change(book)
        })
    }

    pub(crate) fn remember_place(&mut self) {
        let place = (self.tab, self.selected.clone());
        self.kept.places.insert(self.book.state(), place);
        if self.kept.places.len() > PLACES {
            self.kept.places.pop_first();
        }
    }

    pub(crate) fn undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.is_some() {
            self.cancel_typing(window, cx);
            return;
        }
        self.finish_words(window, cx);
        self.take_plain(cx);
        let done = if redo {
            self.book.redo()
        } else {
            self.book.undo()
        };
        if done.is_none() {
            return;
        }
        self.typed_at = None;
        self.changed.clear();
        self.notice = None;
        let place = self.kept.places.get(&self.book.state()).cloned();
        self.refresh(cx);
        if let Some((tab, selected)) = place {
            self.show_tab(tab, window, cx);
            if self.selected != selected && selected.is_some() {
                self.selected = selected;
                self.keep_selection();
                self.forget_shapes();
            }
            self.pane.reveal = self.focused_text(window, cx).is_none();
        }
        cx.emit(BookEvent::Selected);
    }

    /// The tabs of the same file after another program wrote it, as one step.
    /// What it changed is marked until the next edit.
    pub fn take_files(
        &mut self,
        files: Vec<format::TabFile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_typing(window, cx);
        self.remember_place();
        let state = self.book.state();
        if let Err(error) = self.book.set_files(&tr("step-file"), files) {
            self.notice = Some(sentence(&error).into());
        }
        if self.book.state() != state {
            self.mark_changes();
            self.changed_outside(cx);
        }
    }

    /// Marks what the last step wrote, and not the results that follow from it.
    /// A section that is all new needs no marks. Says how many cells it wrote.
    pub(crate) fn mark_changes(&mut self) -> usize {
        self.changed.clear();
        let written = self.book.just_written();
        let mut is_new: HashMap<Id, bool> = HashMap::new();
        for &(id, row, column) in &written {
            if *is_new.entry(id).or_insert_with(|| self.book.was_empty(id)) {
                continue;
            }
            match self.changed.last_mut() {
                Some((of, cells))
                    if *of == id && cells.last_row == row && cells.last_column + 1 == column =>
                {
                    cells.last_column = column;
                }
                _ => self.changed.push((id, Cells::cell(row, column))),
            }
        }
        written.len()
    }

    /// Someone else changed the book while it was open.
    pub(crate) fn changed_outside(&mut self, cx: &mut Context<Self>) {
        self.typed_at = None;
        self.notice = None;
        self.refresh(cx);
        self.remember_place();
    }

    /// What is wrong in the book, worked out once for each state.
    pub(crate) fn findings(&mut self, cx: &Context<Self>) -> Rc<[Finding]> {
        let state = self.book.state();
        if let Some((of, findings)) = &self.kept.findings {
            if *of == state {
                return Rc::clone(findings);
            }
            if self.kept.is_slow {
                let waits = self.kept.later.as_ref();
                if waits.is_none_or(|(of, _)| *of != state) {
                    let task = cx.spawn(async |view, cx| {
                        cx.background_executor().timer(PAUSE).await;
                        let _ = view.update(cx, |view, cx| {
                            view.find_troubles();
                            cx.notify();
                        });
                    });
                    self.kept.later = Some((state, task));
                }
                return Rc::clone(findings);
            }
        }
        self.find_troubles()
    }

    /// The files that it depends on are not as they were.
    pub(crate) fn forget_findings(&mut self) {
        (self.kept.findings, self.kept.marks) = (None, None);
    }

    fn find_troubles(&mut self) -> Rc<[Finding]> {
        let begun = Instant::now();
        let mut findings = self.book.findings();
        // What there is to ask and to check of a whole table has its own panel.
        findings.retain(|finding| {
            finding.trouble != sheet_core::Trouble::Answers
                || finding.place.is_none_or(|(_, cells)| cells.is_some())
        });
        let findings: Rc<[Finding]> = findings.into();
        self.kept.is_slow = begun.elapsed() > SLOW;
        self.kept.findings = Some((self.book.state(), Rc::clone(&findings)));
        findings
    }

    /// What is known to be wrong with a cell, as of the last time it was drawn.
    pub(crate) fn findings_at(
        &self,
        id: Id,
        (row, column): (u32, u32),
    ) -> impl Iterator<Item = &Finding> {
        let findings = self.kept.findings.iter().flat_map(|(_, all)| all.iter());
        findings.filter(move |finding| {
            let place = finding.place;
            !matches!(finding.trouble, sheet_core::Trouble::Changing)
                && place.is_some_and(|(of, cells)| {
                    of == id && cells.is_some_and(|cells| cells.contains(row, column))
                })
        })
    }

    /// How many things are wrong, as of the last time it was drawn.
    pub(crate) fn wrong_count(&self) -> usize {
        let findings = self.kept.findings.as_ref();
        findings.map_or(0, |(_, findings)| {
            findings
                .iter()
                .filter(|finding| finding.trouble.is_wrong())
                .count()
        })
    }

    /// Prepares the small signs in the corners of cells.
    pub(super) fn sync_marks(&mut self, cx: &Context<Self>) {
        let findings = self.findings(cx);
        let of = self.kept.findings.as_ref().map_or(0, |(of, _)| *of);
        let state = (self.book.state(), of);
        if self.kept.marks.as_ref().is_some_and(|(of, _)| *of == state) {
            return;
        }
        let mut marks: HashMap<Id, HashMap<(u32, u32), Mark>> = HashMap::new();
        for finding in findings.iter() {
            if let Some((id, Some(cells))) = finding.place {
                let mark = match finding.trouble.is_wrong() {
                    true => Mark::Wrong,
                    false => Mark::Warning,
                };
                if matches!(finding.trouble, sheet_core::Trouble::Changing) {
                    continue;
                }
                for cell in cells.iter().take(1000) {
                    marks.entry(id).or_default().insert(cell, mark);
                }
            }
        }
        for tab in &self.book.doc().tabs {
            for thread in tab.threads.iter().filter(|thread| !thread.resolved) {
                if let Some((id, cells)) = self.book.thread_cells(thread) {
                    marks
                        .entry(id)
                        .or_default()
                        .insert((cells.row, cells.last_column), Mark::Comment);
                }
            }
        }
        self.kept.marks = Some((state, Rc::new(marks)));
    }

    pub(super) fn marks(&self, id: Id) -> HashMap<(u32, u32), Mark> {
        let marks = self.kept.marks.as_ref();
        marks
            .and_then(|(_, marks)| marks.get(&id).cloned())
            .unwrap_or_default()
    }

    // Commands --------------------------------------------------------------

    /// Does what a command says, if it is about the book.
    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        shell::statistics::count(&["command", "sheet", command.name()]);
        let state = self.book.state();
        self.run_command(command, window, cx);
        // What it changed in the selected cells is seen.
        if self.book.state() != state
            && self.focused_text(window, cx).is_none()
            && let Some(selected) = &self.selected
        {
            self.unfold_section(selected.id);
        }
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Undo | Command::Redo => {
                self.undo(command == Command::Redo, window, cx);
                return;
            }
            Command::NextSheet | Command::PreviousSheet => {
                let count = self.sheets.len();
                if count > 0 {
                    let step = if command == Command::NextSheet {
                        1
                    } else {
                        count - 1
                    };
                    self.show_tab((self.tab + step) % count, window, cx);
                }
                return;
            }
            Command::GoTo => {
                cx.emit(BookEvent::GoTo);
                return;
            }
            Command::InsertFunction => {
                self.find_function(window, cx);
                return;
            }
            Command::ExpandFormulaBar => {
                let lines = match cx.global::<crate::Look>().bar_lines {
                    1 => 5,
                    _ => 1,
                };
                cx.emit(BookEvent::BarLines(lines));
                return;
            }
            Command::SplitView => {
                self.split(window, cx);
                return;
            }
            Command::ShowFind | Command::Replace => {
                self.open_find(command == Command::Replace, window, cx);
                return;
            }
            Command::FindNext | Command::FindPrevious => {
                self.find_step(command == Command::FindNext, window, cx);
                return;
            }
            Command::ShowPage | Command::ShowPlainText => {
                self.show_plain(command == Command::ShowPlainText, window, cx);
                return;
            }
            Command::Fold | Command::Unfold | Command::FoldAll | Command::UnfoldAll => {
                self.run_fold(command, window, cx);
                return;
            }
            _ => {}
        }
        if let Some(writing) = &self.things.writing
            && self.is_in_words(window, cx)
        {
            if let Some(action) = command.in_text() {
                let editor = writing.editor.focus_handle(cx);
                window.defer(cx, move |window, cx| {
                    editor.dispatch_action(&*action, window, cx);
                });
                return;
            }
            if self.format_text(command, window, cx) {
                return;
            }
        }
        let is_text = self.is_plain() || self.focused_text(window, cx).is_some();
        if is_text && let Some(action) = command.in_text() {
            let editor = match self.focused_text(window, cx) {
                Some(editor) => editor.focus_handle(cx),
                None => self.focus_handle(cx),
            };
            // After this, since the editor reads the book again.
            window.defer(cx, move |window, cx| {
                editor.dispatch_action(&*action, window, cx);
            });
            return;
        }
        if self.is_plain() {
            // It has no cells to do something to.
            return;
        }
        if self.focused_text(window, cx).is_some() && self.format_text(command, window, cx) {
            return;
        }
        if self.style_typing(command, window, cx) {
            return;
        }
        if self.typing.is_some() && !self.commit(window, cx) {
            return;
        }
        self.leave_texts(window, cx);
        if self.run_on_things(command, window, cx) {
            return;
        }
        match command {
            Command::InsertText
            | Command::InsertGrid
            | Command::InsertTable
            | Command::InsertReport
            | Command::InsertChart
            | Command::InsertTimeline
            | Command::InsertNumber
            | Command::InsertButtons => {
                let block = self.block_here(window, cx);
                self.insert_block(command, block, window, cx);
                return;
            }
            Command::ShowOnSlide => return self.show_on_slide(cx),
            _ => {}
        }
        // A sheet that has nothing yet gets the cells that one pastes into.
        let is_empty = self.book.doc().tabs.get(self.tab);
        let is_empty = is_empty.is_some_and(|tab| tab.sections().next().is_none());
        if (command.paste().is_some() || command == Command::PasteSpecial) && is_empty {
            let block = self.block_here(window, cx);
            self.insert_block(Command::InsertGrid, block, window, cx);
        }
        let Some((id, cells)) = self.range() else {
            return;
        };
        let sort = self.sort_of(id);
        let flag = |attribute| (attribute, "yes", "no");
        let toggle = match command {
            Command::Bold => Some(flag(Attribute::Bold)),
            Command::Italic => Some(flag(Attribute::Italic)),
            Command::Underline => Some(flag(Attribute::Underline)),
            Command::Strike => Some(flag(Attribute::Strike)),
            Command::Wrap => Some(flag(Attribute::Wrap)),
            Command::LockCells => Some(flag(Attribute::Lock)),
            Command::AlignLeft => Some((Attribute::Align, "left", "none")),
            Command::AlignCenter => Some((Attribute::Align, "center", "none")),
            Command::AlignRight => Some((Attribute::Align, "right", "none")),
            Command::Justify => Some((Attribute::Align, "justify", "none")),
            Command::AlignTop => Some((Attribute::Vertical, "top", "none")),
            Command::TurnUp => Some((Attribute::Turn, "-90", "none")),
            Command::TurnDown => Some((Attribute::Turn, "90", "none")),
            Command::SlantUp => Some((Attribute::Turn, "-45", "none")),
            Command::SlantDown => Some((Attribute::Turn, "45", "none")),
            Command::AlignMiddle => Some((Attribute::Vertical, "middle", "none")),
            Command::AlignBottom => Some((Attribute::Vertical, "bottom", "none")),
            _ => None,
        };
        if let Some((attribute, on, off)) = toggle {
            let is_on = self.active_look().get(attribute) == Some(on);
            self.set_look(attribute, if is_on { off } else { on }, cx);
            return;
        }
        let edge = match command {
            Command::BorderAll => Some((Edge::All, self.pen.line(None))),
            Command::BorderOutside => Some((Edge::Outside, self.pen.line(None))),
            Command::BorderTop => Some((Edge::Top, self.pen.line(None))),
            Command::BorderBottom => Some((Edge::Bottom, self.pen.line(None))),
            Command::BorderLeft => Some((Edge::Left, self.pen.line(None))),
            Command::BorderRight => Some((Edge::Right, self.pen.line(None))),
            Command::BorderThick => Some((Edge::Outside, self.pen.line(Some("medium")))),
            Command::BorderNone => Some((Edge::All, "none".into())),
            _ => None,
        };
        if let Some((edge, value)) = edge {
            self.edit_here("step-look", cx, |book| {
                book.set_border(id, cells, edge, &value)
            });
            return;
        }
        if let Command::AsYesNo | Command::AsTickBox = command {
            self.set_yes_no(command == Command::AsTickBox, cx);
            return;
        }
        if let Some(format) = command.number_format(Habits::of(&self.book)) {
            self.set_format(&format, cx);
            return;
        }
        match command {
            Command::BorderTotal => {
                let lines = ["thin", "double"].map(|style| self.pen.line(Some(style)));
                self.edit_here("step-look", cx, |book| {
                    book.set_border(id, cells, Edge::Top, &lines[0])?;
                    book.set_border(id, cells, Edge::Bottom, &lines[1])
                });
            }
            _ if let Some(look) = command.ready_look() => {
                let areas = self.areas();
                let lines = match command {
                    Command::LookTotal => ["thin", "double"],
                    _ => ["none", "none"],
                };
                self.edit_here("step-look", cx, |book| {
                    let (rows, columns) = book.section(id)?.size();
                    // Of a table there are no borders of one row.
                    let is_grid = book.section(id)?.grid().is_some();
                    for area in areas {
                        book.set_look(id, area, &look)?;
                        if let Some(cells) = area.within(rows, columns).filter(|_| is_grid) {
                            book.set_border(id, cells, Edge::Top, lines[0])?;
                            book.set_border(id, cells, Edge::Bottom, lines[1])?;
                        }
                    }
                    Ok(())
                });
            }
            Command::Cut | Command::Copy => self.copy(command == Command::Cut, cx),
            Command::PasteSpecial => self.ask_paste(window, cx),
            _ if let Some(how) = command.paste() => self.paste(how, cx),
            Command::PaintLook if self.brush != Brush::Down => self.brush = Brush::Down,
            Command::PaintLook => self.take_brush(false, cx),
            Command::CopyLook => {
                self.copy_looks(cx);
            }
            Command::PasteLook => self.paste_looks(cx),
            Command::ClearCells => self.clear_cells(cx),
            Command::ClearAll | Command::ClearFormatting => {
                // After the end there are no looks to clear.
                let (rows, columns) = self.book.section(id).map_or((0, 0), |s| s.size());
                let mut areas = self.areas();
                areas.retain(|area| area.within(rows, columns).is_some());
                let all = command == Command::ClearAll;
                let step = if all { "step-clear" } else { "step-look" };
                self.edit(step, cx, |book| {
                    for area in areas {
                        if all && let Some(cells) = area.within(rows, columns) {
                            book.clear(id, cells)?;
                        }
                        if !all || book.section(id)?.grid().is_some() {
                            book.clear_looks(id, area)?;
                        }
                    }
                    Ok(())
                });
            }
            Command::SelectAll => self.select_all(cx),
            Command::FillDown | Command::FillRight => self.fill_from_start(command, cx),
            Command::EditCell => self.type_in(None, window, cx),
            Command::InsertLink => self.ask_link(window, cx),
            Command::OpenLink => {
                if let Some(at) = self.active() {
                    self.open_link(at, window, cx);
                }
            }
            Command::OpenRecord => {
                if let Some(at) = self.active() {
                    self.open_record(at, window, cx);
                }
            }
            Command::Indent | Command::Outdent => {
                let now = self.active_look().number(Attribute::Indent).unwrap_or(0.) as u32;
                let new = match command {
                    Command::Indent => (now + 1).min(15),
                    _ => now.saturating_sub(1),
                };
                self.set_look(Attribute::Indent, &new.to_string(), cx);
            }
            Command::LargerText | Command::SmallerText => {
                let now = self
                    .active_look()
                    .number(Attribute::Size)
                    .unwrap_or(USUAL_POINTS) as u32;
                if let Some(size) = next_size(now, command == Command::LargerText) {
                    self.set_look(Attribute::Size, &size.to_string(), cx);
                }
            }
            Command::FormatCells => cx.emit(BookEvent::ShowFormat),
            Command::MoreDecimals | Command::FewerDecimals => {
                let (id, row, column) = self.active().expect("something is selected");
                let english = NumberFormat::ENGLISH;
                let shown = self.book.shown_with(id, row, column, english).text;
                let more = command == Command::MoreDecimals;
                let new = formats::with_decimals(&self.active_format(), more, &shown);
                self.set_format(&new, cx);
            }
            Command::Merge => {
                let is_joined = self
                    .book
                    .merges(id)
                    .iter()
                    .any(|merge| merge.intersects(&cells));
                if is_joined {
                    self.edit("step-merge", cx, |book| book.unmerge(id, cells));
                } else if !cells.is_single() {
                    // Its text stands in the middle, unless it has a side already.
                    let has_side = self.active_look().get(Attribute::Align).is_some();
                    let center = (!has_side).then(|| {
                        let mut look = Look::default();
                        look.set(Attribute::Align, "center");
                        look
                    });
                    self.edit("step-merge", cx, |book| {
                        book.merge(id, cells)?;
                        let first = Area::Cells(Cells::cell(cells.row, cells.column));
                        center.map_or(Ok(()), |look| book.set_look(id, first, &look))
                    });
                }
            }
            Command::InsertRowAbove | Command::InsertRowBelow => {
                self.insert_rows(command == Command::InsertRowBelow, cx);
            }
            Command::InsertColumnLeft | Command::InsertColumnRight => {
                self.insert_columns(command == Command::InsertColumnRight, cx);
            }
            Command::DeleteRows => {
                let count = cells.last_row - cells.row + 1;
                let names = self.book.names_of_records(id, cells.row..=cells.last_row);
                let done = self.edit("step-delete", cx, |book| match sort {
                    Some(Sort::Grid) => book.delete_rows(id, cells.row, count),
                    _ => book.delete_records(id, cells.row, count),
                });
                if done.is_some() {
                    let uses = self.book.uses_of_gone(id, &names);
                    self.notice_uses(&uses, cx);
                }
            }
            Command::DeleteColumns => {
                let count = cells.last_column - cells.column + 1;
                self.edit("step-delete", cx, |book| match sort {
                    Some(Sort::Grid) => book.delete_columns(id, cells.column, count),
                    _ => (0..count).try_for_each(|_| book.delete_column(id, cells.column)),
                });
            }
            Command::InsertCellsDown | Command::InsertCellsRight => {
                let down = command == Command::InsertCellsDown;
                self.edit_here("step-insert", cx, |book| book.insert_cells(id, cells, down));
            }
            Command::DeleteCellsUp | Command::DeleteCellsLeft => {
                let up = command == Command::DeleteCellsUp;
                self.edit("step-delete", cx, |book| book.delete_cells(id, cells, up));
            }
            Command::FillSeries => self.ask_series(window, cx),
            Command::FillFromExample => self.fill_from_example(cx),
            Command::SelectEmpty => self.select_those(Which::Empty, cx),
            Command::SelectFormulas => self.select_those(Which::Formulas, cx),
            Command::SelectTyped => self.select_those(Which::Typed, cx),
            Command::SelectErrors => self.select_those(Which::Errors, cx),
            Command::SelectVisible => self.select_those(Which::Visible, cx),
            Command::NewComment => {
                self.new_comment(window, cx);
                cx.emit(BookEvent::ShowComments);
            }
            Command::PreviousComment => self.move_comment(false, window, cx),
            Command::NextComment => self.move_comment(true, window, cx),
            Command::InsertDate | Command::InsertTime => self.insert_now(command, cx),
            Command::AutoSum => self.auto_sum("SUM", window, cx),
            Command::AutoAverage => self.auto_sum("AVERAGE", window, cx),
            Command::AutoCount => self.auto_sum("COUNT", window, cx),
            Command::AutoMost => self.auto_sum("MAX", window, cx),
            Command::AutoLeast => self.auto_sum("MIN", window, cx),
            Command::LineInCell => self.chart_in_cells("", cx),
            Command::ColumnsInCell => self.chart_in_cells(",\"column\"", cx),
            Command::WinsInCell => self.chart_in_cells(",\"winloss\"", cx),
            Command::NameCells => self.ask_name(window, cx),
            Command::ShowNames => cx.emit(BookEvent::ShowNames),
            Command::Trace => {
                self.traced = !self.traced;
                cx.notify();
            }
            Command::TracePrecedents => self.trace_precedents(cx),
            Command::TraceDependents => self.trace_dependents(cx),
            Command::RemoveArrows => self.remove_arrows(cx),
            Command::GoToPrecedents => {
                if !self.go_to_precedents(window, cx) {
                    self.notice = Some(tr("no-precedents"));
                    cx.notify();
                }
            }
            Command::GoToDependents => {
                if !self.go_to_dependents(window, cx) {
                    self.notice = Some(tr("no-dependents"));
                    cx.notify();
                }
            }
            Command::ShowFormulas => {
                self.shows_formulas = !self.shows_formulas;
                cx.notify();
            }
            Command::PrintLines => cx.emit(BookEvent::PrintLines),
            Command::EvaluateFormula => self.evaluate_formula(window, cx),
            Command::LockFormulas => {
                let formulas = self.book.formulas(id);
                let formulas = formulas
                    .into_iter()
                    .map(|(row, column, _)| ((row, column), ()));
                let areas = sheet_format::rectangles(formulas.collect());
                if areas.is_empty() || sort != Some(Sort::Grid) {
                    self.notice = Some(tr("lock-no-formulas"));
                    cx.notify();
                    return;
                }
                let mut look = Look::default();
                look.set(Attribute::Lock, "yes");
                self.edit("step-lock", cx, |book| {
                    let mut areas = areas.iter();
                    areas.try_for_each(|(cells, ())| book.set_look(id, Area::Cells(*cells), &look))
                });
            }
            Command::MarkLoop => {
                let marked = self.book.loops(id);
                let is_marked = marked.iter().any(|loops| loops.intersects(&cells));
                self.edit_here("step-loop", cx, |book| book.set_loop(id, cells, !is_marked));
            }
            Command::Vary => self.ask_vary(window, cx),
            Command::GoalSeek => self.ask_goal(window, cx),
            Command::SortUp | Command::SortDown => self.sort(command == Command::SortUp, cx),
            Command::Filter => {
                let cell = self.active().expect("something is selected");
                self.open_filter(cell, self.beside_selection(), window, cx);
            }
            Command::ClearFilters => {
                let sections: Vec<Id> = self.book.doc().tabs[self.tab]
                    .sections()
                    .map(|section| section.id)
                    .collect();
                self.edit("step-filter", cx, |book| {
                    let mut sections = sections.into_iter();
                    sections.try_for_each(|id| book.clear_filters(id))
                });
            }
            Command::SortBy => self.ask_sort(window, cx),
            Command::RemoveDuplicates => self.ask_duplicates(window, cx),
            Command::SplitText => self.ask_split(window, cx),
            Command::Limit => self.ask_limit(window, cx),
            Command::Choices => self.ask_choices(window, cx),
            Command::ConditionalFormatting => self.open_conditions(window, cx),
            Command::Freeze | Command::FreezeRow | Command::FreezeColumn | Command::Unfreeze => {
                self.freeze(command, cx)
            }
            Command::FitWidth
            | Command::FitPage
            | Command::Portrait
            | Command::Landscape
            | Command::PrintCells
            | Command::PrintAll
            | Command::StartPage
            | Command::ClearPages
            | Command::PrintLetters => self.set_paper(command, cx),
            Command::ToggleLines => {
                let is_plain = self
                    .book
                    .section(id)
                    .is_ok_and(|section| section.grid().is_some_and(|grid| grid.plain));
                self.edit("step-lines", cx, |book| book.set_plain(id, !is_plain));
            }
            Command::Hide | Command::Unhide => {
                let hidden = command == Command::Hide;
                for area in self.lines_here(!hidden) {
                    self.edit_here("step-hide", cx, |book| book.hide(id, area, hidden));
                }
            }
            Command::Group | Command::Ungroup => {
                let deeper = command == Command::Group;
                for area in self.lines_here(false) {
                    self.edit_here("step-group", cx, |book| book.group(id, area, deeper));
                }
            }
            Command::TurnNone => self.set_look(Attribute::Turn, "none", cx),
            Command::TurnOther => self.ask_turn(window, cx),
            Command::ColumnWidth => self.ask_size(true, window, cx),
            Command::RowHeight => self.ask_size(false, window, cx),
            Command::FitColumns => self.fit_columns(id, cells.column, window, cx),
            Command::FitRows => self.fit_rows(id, cells.row, cx),
            Command::TableFromCells => self.table_from_cells(cx),
            Command::TableToCells => self.table_to_cells(window, cx),
            Command::EditQuestion => self.edit_report(id, cx),
            Command::ShowBehind => {
                if !self.show_behind((id, cells.row, cells.column), window, cx) {
                    self.notice = Some(tr("behind-needs-number"));
                    cx.notify();
                }
            }
            Command::TotalsBelow | Command::TotalsGroups | Command::TotalsRight => {
                self.turn_totals(id, command, cx);
            }
            _ => self.run_answers(command, window, cx),
        }
    }

    /// Whether it does something now, for its control.
    pub fn is_enabled(&self, command: Command) -> bool {
        match command {
            Command::Undo => self.book.steps().0.is_some(),
            Command::Redo => self.book.steps().1.is_some(),
            _ => !self.is_plain() || command.is_for_text(),
        }
    }

    /// Whether what a command does is so already.
    pub fn is_on(&self, command: Command, cx: &App) -> bool {
        match command {
            Command::SplitView => return self.is_split(),
            Command::PrintLines => return cx.global::<crate::Look>().print_lines,
            _ => {}
        }
        let look = || self.active_look();
        let is = |attribute, value| look().get(attribute) == Some(value);
        let Some((id, cells)) = self.range() else {
            return false;
        };
        match command {
            Command::PaintLook => self.brush != Brush::Down,
            Command::ChartNumbers => self.has_chart_numbers(),
            Command::TotalsBelow | Command::TotalsGroups | Command::TotalsRight => {
                self.has_totals(id, command)
            }
            Command::Bold => look().has(Attribute::Bold),
            Command::Italic => look().has(Attribute::Italic),
            Command::Underline => look().has(Attribute::Underline),
            Command::Strike => look().has(Attribute::Strike),
            Command::Wrap => look().has(Attribute::Wrap),
            Command::LockCells => look().has(Attribute::Lock),
            Command::AlignLeft => is(Attribute::Align, "left"),
            Command::AlignCenter => is(Attribute::Align, "center"),
            Command::AlignRight => is(Attribute::Align, "right"),
            Command::Justify => is(Attribute::Align, "justify"),
            Command::AlignTop => is(Attribute::Vertical, "top"),
            Command::TurnUp => is(Attribute::Turn, "-90"),
            Command::TurnDown => is(Attribute::Turn, "90"),
            Command::SlantUp => is(Attribute::Turn, "-45"),
            Command::SlantDown => is(Attribute::Turn, "45"),
            Command::TurnNone => !look().has(Attribute::Turn),
            Command::AlignMiddle => is(Attribute::Vertical, "middle"),
            Command::AlignBottom => is(Attribute::Vertical, "bottom"),
            Command::Merge => self.book.merges(id).iter().any(|m| m.intersects(&cells)),
            Command::Freeze | Command::FreezeRow | Command::FreezeColumn | Command::Unfreeze => {
                let grid = self.book.section(id).ok().and_then(|s| s.grid());
                let frozen = grid.and_then(|grid| grid.freeze);
                match command {
                    Command::FreezeRow => frozen == Some((2, 1)),
                    Command::FreezeColumn => frozen == Some((1, 2)),
                    Command::Unfreeze => frozen.is_none(),
                    _ => frozen.is_some_and(|cell| cell != (2, 1) && cell != (1, 2)),
                }
            }
            Command::FitWidth
            | Command::FitPage
            | Command::Portrait
            | Command::Landscape
            | Command::PrintCells
            | Command::PrintAll
            | Command::StartPage
            | Command::ClearPages
            | Command::PrintLetters => {
                let grid = self.book.section(id).ok().and_then(|s| s.grid());
                let Some(paper) = grid.map(|grid| &grid.paper) else {
                    return false;
                };
                match command {
                    Command::FitWidth => paper.fit == Some(Fit::Width),
                    Command::FitPage => paper.fit == Some(Fit::Page),
                    Command::Portrait => paper.is_landscape == Some(false),
                    Command::Landscape => paper.is_landscape == Some(true),
                    Command::PrintCells => paper.area == Some(self.printed_area(cells)),
                    Command::PrintAll => paper.area.is_none(),
                    Command::PrintLetters => paper.letters,
                    Command::StartPage => match self.page_start() {
                        Some((true, row)) => paper.rows.contains(&row),
                        Some((false, column)) => paper.columns.contains(&column),
                        None => false,
                    },
                    _ => false,
                }
            }
            Command::ToggleLines => self
                .book
                .section(id)
                .is_ok_and(|section| section.grid().is_some_and(|grid| !grid.plain)),
            Command::Trace => self.traced,
            Command::ShowFormulas => self.shows_formulas,
            Command::MarkLoop => self.book.loops(id).iter().any(|l| l.intersects(&cells)),
            Command::Filter => !self.book.filters(id).is_empty(),
            _ => false,
        }
    }

    pub(crate) fn active_look(&self) -> Look {
        if let Some(look) = self.look_of_things() {
            return look;
        }
        self.active()
            .map(|(id, row, column)| self.book.look(id, row, column))
            .unwrap_or_default()
    }

    /// The selected areas, whole columns and rows as such.
    pub(super) fn areas(&self) -> Vec<Area> {
        self.selected
            .as_ref()
            .map(|selected| selected.areas.clone())
            .unwrap_or_default()
    }

    pub(crate) fn set_look(&mut self, attribute: Attribute, value: &str, cx: &mut Context<Self>) {
        if self.set_look_of_things(attribute, value, cx) {
            return;
        }
        let Some((id, _)) = self.range() else {
            return;
        };
        let mut look = Look::default();
        if let Err(error) = look.try_set(attribute, value) {
            self.notice = Some(sentence(&error).into());
            cx.notify();
            return;
        }
        let areas = self.areas();
        self.edit_here("step-look", cx, |book| {
            for area in areas {
                book.set_look(id, area, &look)?;
            }
            Ok(())
        });
    }

    /// Asks for a colour that is not in the lists.
    pub(crate) fn ask_color(
        &mut self,
        attribute: Attribute,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.active_look().get(attribute).unwrap_or("").to_owned();
        self.ask(
            tr("other-color"),
            tr("color-about"),
            vec![Question::line("color", now, "color-example")],
            window,
            cx,
            move |view, answers, _, cx| {
                let value = answers[0].trim().trim_start_matches('#').to_lowercase();
                if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                    view.notice = Some(tr("color-about"));
                    cx.notify();
                    return false;
                }
                view.set_look(attribute, &format!("#{value}"), cx);
                true
            },
        );
    }

    /// The number format of the active cell, also if it only comes from what the cell holds.
    pub(crate) fn active_format(&self) -> String {
        let look = self.active_look();
        let own = look.get(Attribute::Format).map(str::to_owned);
        let usual = || self.book.usual().format(look.kind());
        own.or_else(usual).unwrap_or_default()
    }

    /// Writes the numbers of the selected cells in this way, and says what they are where that
    /// is right of all that is there.
    pub(super) fn set_format(&mut self, format: &str, cx: &mut Context<Self>) {
        use sheet_format::Kind;
        let format = match format.eq_ignore_ascii_case("general") {
            true => "none",
            false => format,
        };
        let kind = Kind::of_format(format);
        let mut look = Look::default();
        if let Err(error) = look.try_set(Attribute::Format, format) {
            self.notice = Some(sentence(&error).into());
            cx.notify();
            return;
        }
        let Some((id, _)) = self.range() else {
            return;
        };
        let is_grid = self.sort_of(id) == Some(Sort::Grid);
        let areas = self.areas();
        self.edit_here("step-look", cx, |book| {
            for area in areas {
                // In a grid a format says as much of a plain number.
                let has_kind = match kind {
                    Kind::Text => false,
                    Kind::Number => !is_grid,
                    _ => !is_grid || holds_only_numbers(book, id, &area),
                };
                let mut look = look.clone();
                look.set_kind(if has_kind { kind } else { Kind::Text });
                // A column of a table without a type is text already.
                if has_kind && book.usual().format(kind).as_deref() == Some(format)
                    || format == "@" && !is_grid
                {
                    look.set(Attribute::Format, "none");
                }
                book.set_look(id, area, &look)?;
            }
            Ok(())
        });
    }

    /// The selected cells hold a yes or no, as a word or as a box to tick.
    pub(super) fn set_yes_no(&mut self, is_box: bool, cx: &mut Context<Self>) {
        let Some((id, _)) = self.range() else {
            return;
        };
        let mut look = super::questions::of_kind(sheet_format::Kind::YesNo);
        if is_box {
            look.set_box();
        }
        let is_grid = self.sort_of(id) == Some(Sort::Grid);
        let areas = self.areas();
        self.edit_here("step-look", cx, |book| {
            for area in areas {
                book.set_look(id, area, &look)?;
                // The boxes are there from the start.
                if let (Area::Cells(cells), true) = (&area, is_box && is_grid) {
                    for (row, column) in cells.iter() {
                        if book.input(id, row, column) == Input::Empty {
                            book.set_input(id, row, column, Input::Boolean(false))?;
                        }
                    }
                }
            }
            Ok(())
        });
    }

    // Fill --------------------------------------------------------------------

    pub(super) fn clear_cells(&mut self, cx: &mut Context<Self>) {
        let Some((id, _)) = self.range() else {
            return;
        };
        let Ok(section) = self.book.section(id) else {
            return;
        };
        let (rows, columns) = section.size();
        let areas: Vec<_> = self
            .selected_cells()
            .into_iter()
            .filter_map(|cells| Area::Cells(cells).within(rows, columns))
            .collect();
        self.edit("step-clear", cx, |book| {
            for cells in areas {
                book.clear(id, cells)?;
            }
            Ok(())
        });
    }

    // Rows and columns --------------------------------------------------------

    fn insert_rows(&mut self, below: bool, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let is_grid = self.sort_of(id) == Some(Sort::Grid);
        let count = cells.last_row - cells.row + 1;
        let at = if below { cells.last_row + 1 } else { cells.row };
        let at = if is_grid { at } else { at.max(2) };
        let done = self.edit_here("step-insert-rows", cx, |book| {
            book.insert_rows(id, at, count)
        });
        if done.is_some() {
            self.keep_shape_selected(id, true, at, count, cx);
        }
    }

    /// Adds whole columns or rows before one, and selects them.
    pub(super) fn add_lines(
        &mut self,
        id: Id,
        column: bool,
        before: u32,
        count: u32,
        cx: &mut Context<Self>,
    ) {
        let (step, last) = (
            if column {
                "step-insert-columns"
            } else {
                "step-insert-rows"
            },
            before + count - 1,
        );
        let done = self.edit(step, cx, |book| match column {
            true => book.insert_columns(id, before, count),
            false => book.insert_rows(id, before, count),
        });
        if done.is_some() {
            let area = match column {
                true => Area::Columns {
                    first: before,
                    last,
                },
                false => Area::Rows {
                    first: before,
                    last,
                },
            };
            self.select_area(id, area, false, false, cx);
            self.pane.reveal = false;
        }
    }

    fn insert_columns(&mut self, right: bool, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let is_grid = self.sort_of(id) == Some(Sort::Grid);
        let count = cells.last_column - cells.column + 1;
        let at = if right {
            cells.last_column + 1
        } else {
            cells.column
        };
        let done = self.edit_here("step-insert-columns", cx, |book| match is_grid {
            true => book.insert_columns(id, at, count),
            false => (0..count).try_for_each(|_| book.add_column(id, at, None)),
        });
        if done.is_some() {
            self.keep_shape_selected(id, false, at, count, cx);
        }
    }

    /// The new rows or columns are selected as the old ones were.
    fn keep_shape_selected(
        &mut self,
        id: Id,
        rows: bool,
        at: u32,
        count: u32,
        cx: &mut Context<Self>,
    ) {
        let (whole_columns, whole_rows) = self.whole();
        let last = at + count - 1;
        if rows && whole_rows {
            self.select_area(id, Area::Rows { first: at, last }, false, false, cx);
        } else if !rows && whole_columns {
            self.select_area(id, Area::Columns { first: at, last }, false, false, cx);
        } else if let Some((_, mut cells)) = self.range() {
            if rows {
                (cells.row, cells.last_row) = (at, last);
            } else {
                (cells.column, cells.last_column) = (at, last);
            }
            self.select_cells(id, cells, cx);
        }
    }

    /// Whole rows or columns: the selected ones, or the rows of the cells. To
    /// bring back hidden ones, both.
    fn lines_here(&self, both: bool) -> Vec<Area> {
        let Some((_, cells)) = self.range() else {
            return Vec::new();
        };
        let rows = Area::Rows {
            first: cells.row,
            last: cells.last_row,
        };
        let columns = Area::Columns {
            first: cells.column,
            last: cells.last_column,
        };
        match self.whole() {
            (true, _) => vec![columns],
            (_, true) => vec![rows],
            _ if both => vec![rows, columns],
            _ => vec![rows],
        }
    }

    pub(super) fn fit_columns(
        &mut self,
        id: Id,
        column: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut columns = vec![(column, column)];
        if self.range().is_some_and(|(of, _)| of == id) {
            let selected = self.selected_cells();
            let holds = |cells: &Cells| (cells.column..=cells.last_column).contains(&column);
            if selected.iter().any(holds) {
                columns = selected.iter().map(|c| (c.column, c.last_column)).collect();
            }
        }
        let Some(shape) = self.shape(id, window) else {
            return;
        };
        let (rows, count) = shape.real;
        let merges = self.book.merges(id);
        let zoom = self.zoom;
        let mut widths = Vec::new();
        for (first, last) in columns {
            for column in first..=last.min(count) {
                let mut widest = px(24. * zoom);
                // The widest is among the longest, so not all need measuring.
                let mut longest: Vec<(usize, u32)> = (1..=rows)
                    .filter(|row| self.book.is_filled(id, *row, column))
                    .filter(|row| {
                        !merges.iter().any(|merge| {
                            merge.contains(*row, column) && merge.last_column > merge.column
                        })
                    })
                    .map(|row| (self.book.shown_text(id, row, column).chars().count(), row))
                    .collect();
                longest.sort_unstable_by(|a, b| b.cmp(a));
                longest.truncate(60);
                for (_, row) in longest {
                    let place = (id, row, column);
                    let needed = self.painter.needed_width(&self.book, place, window);
                    widest = widest.max(needed);
                }
                if shape.sort != Sort::Grid {
                    widest = widest.max(px(56. * zoom));
                }
                widths.push((column, f64::from(widest / zoom).ceil().min(600.)));
            }
        }
        self.edit("step-size", cx, |book| {
            for (column, width) in widths {
                book.set_width(id, column, column, Some(width))?;
            }
            Ok(())
        });
    }

    /// Rows are as tall as what they hold unless someone set another height.
    pub(super) fn fit_rows(&mut self, id: Id, row: u32, cx: &mut Context<Self>) {
        let mut rows = (row, row);
        if let Some((of, cells)) = self.range()
            && of == id
            && (cells.row..=cells.last_row).contains(&row)
        {
            rows = (cells.row, cells.last_row);
        }
        self.edit("step-size", cx, |book| {
            book.set_height(id, rows.0, rows.1, None)
        });
    }

    /// These cells, or the whole rows or columns.
    fn printed_area(&self, cells: Cells) -> Area {
        match self.whole() {
            (true, false) => Area::Columns {
                first: cells.column,
                last: cells.last_column,
            },
            (false, true) => Area::Rows {
                first: cells.row,
                last: cells.last_row,
            },
            _ => Area::Cells(cells),
        }
    }

    /// The row, or else the column, that would start a page.
    fn page_start(&self) -> Option<(bool, u32)> {
        let (_, cells) = self.range()?;
        match self.whole() {
            (true, false) => Some((false, cells.column)),
            _ => Some((true, cells.row)),
        }
    }

    /// Says how the cells go on paper, or takes back what it says already.
    fn set_paper(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let is_on = self.is_on(command, cx);
        let grid = self.book.section(id).ok().and_then(|s| s.grid());
        // Tables say nothing of paper. The step says why.
        let mut paper = grid.map(|grid| grid.paper.clone()).unwrap_or_default();
        match command {
            Command::FitWidth => paper.fit = (!is_on).then_some(Fit::Width),
            Command::FitPage => paper.fit = (!is_on).then_some(Fit::Page),
            Command::Portrait => paper.is_landscape = (!is_on).then_some(false),
            Command::Landscape => paper.is_landscape = (!is_on).then_some(true),
            Command::PrintCells => {
                let area = self.printed_area(cells);
                paper.area = (!is_on).then_some(area);
            }
            Command::PrintAll => paper.area = None,
            Command::PrintLetters => paper.letters = !is_on,
            Command::StartPage => {
                let Some((is_row, line)) = self.page_start().filter(|(_, line)| *line > 1) else {
                    return;
                };
                let lines = match is_row {
                    true => &mut paper.rows,
                    false => &mut paper.columns,
                };
                if !lines.remove(&line) {
                    lines.insert(line);
                }
            }
            _ => {
                paper.rows.clear();
                paper.columns.clear();
            }
        }
        self.edit_here("step-paper", cx, |book| book.set_paper(id, paper));
    }

    /// What stays in view: the first row, the first column, or all that is above
    /// and before the cell.
    fn freeze(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some((id, row, column)) = self.active() else {
            return;
        };
        let new = match command {
            Command::Unfreeze => None,
            Command::FreezeRow => Some((2, 1)),
            Command::FreezeColumn => Some((1, 2)),
            _ => match self.whole() {
                (true, _) => Some((1, column)),
                (_, true) => Some((row, 1)),
                _ => Some((row, column)),
            },
        };
        self.edit_here("step-freeze", cx, |book| book.set_freeze(id, new));
    }

    /// The columns or the rows of what is selected.
    fn spans(&self, columns: bool) -> Vec<(u32, u32)> {
        let selected = self.selected_cells().into_iter();
        selected
            .map(|cells| match columns {
                true => (cells.column, cells.last_column),
                false => (cells.row, cells.last_row),
            })
            .collect()
    }

    /// Gives columns or rows one size, or hides them if it is none.
    pub(super) fn set_sizes(
        &mut self,
        id: Id,
        column: bool,
        spans: &[(u32, u32)],
        size: f64,
        cx: &mut Context<Self>,
    ) {
        self.edit("step-size", cx, |book| {
            if book.section(id)?.grid().is_some() {
                let last = spans.iter().map(|(_, last)| *last).max().unwrap_or(1);
                let (row, column) = if column { (1, last) } else { (last, 1) };
                book.grow(id, row, column)?;
            }
            for &(first, last) in spans {
                if size == 0. {
                    let area = match column {
                        true => Area::Columns { first, last },
                        false => Area::Rows { first, last },
                    };
                    book.hide(id, area, true)?;
                } else if column {
                    book.set_width(id, first, last, Some(size))?;
                } else {
                    book.set_height(id, first, last, Some(size))?;
                }
            }
            Ok(())
        });
    }

    /// The width of the column and the height of the row where one types.
    pub(crate) fn active_size(&self) -> Option<(f64, f64)> {
        let (id, row, column) = self.active()?;
        let shape = self.pane.shapes.get(&id)?;
        let zoom = f64::from(self.zoom);
        let size = |size: f64| (size / zoom).round();
        Some((size(shape.columns.size(column)), size(shape.rows.size(row))))
    }

    fn ask_size(&mut self, column: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((id, _)), Some((width, height))) = (self.range(), self.active_size()) else {
            return;
        };
        let (title, about, now, most) = match column {
            true => ("column-width", "column-width-about", width, 2000.),
            false => ("row-height", "row-height-about", height, 1000.),
        };
        let spans = self.spans(column);
        self.ask(
            tr(title),
            tr(about),
            vec![Question::line(
                "size-of-lines",
                now.to_string(),
                "size-of-lines",
            )],
            window,
            cx,
            move |view, answers, _, cx| {
                let size = answers[0].replace(',', ".").parse::<f64>().ok();
                let Some(size) = size.filter(|size| *size >= 0. && *size <= most) else {
                    view.notice = Some(tr_with("size-wrong", "most", most.to_string()));
                    cx.notify();
                    return false;
                };
                view.set_sizes(id, column, &spans, size.round(), cx);
                view.notice.is_none()
            },
        );
    }

    /// It is asked as in Excel, where more degrees go further up.
    fn ask_turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.active_look().number(Attribute::Turn).unwrap_or(0.);
        self.ask(
            tr("turn-text"),
            tr("turn-about"),
            vec![Question::line(
                "turn-degrees",
                (0. - now).to_string(),
                "turn-degrees",
            )],
            window,
            cx,
            |view, answers, _, cx| {
                let degrees = answers[0].trim_end_matches('°').trim().parse::<i32>().ok();
                let Some(degrees) = degrees.filter(|degrees| (-90..=90).contains(degrees)) else {
                    view.notice = Some(tr("turn-wrong"));
                    cx.notify();
                    return false;
                };
                let value = match degrees {
                    0 => "none".to_owned(),
                    _ => (-degrees).to_string(),
                };
                view.set_look(Attribute::Turn, &value, cx);
                view.notice.is_none()
            },
        );
    }

    /// Writes the start of a function: into the formula that one writes, or into
    /// the cell.
    pub(crate) fn start_function(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_formula = self
            .typing
            .as_ref()
            .is_some_and(|typing| typing.is_formula(cx));
        if in_formula {
            self.type_function(name, window, cx);
        } else if self.typing.is_none() || self.commit(window, cx) {
            self.leave_texts(window, cx);
            self.type_in(Some(&format!("={name}(")), window, cx);
        }
    }

    // Values ----------------------------------------------------------------

    fn fill_from_start(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let down = command == Command::FillDown;
        let mut from = cells;
        let mut to = cells;
        // From the first of the selected ones, or from the one before.
        if down {
            if cells.row == cells.last_row {
                if cells.row == 1 {
                    return;
                }
                to.row -= 1;
            }
            (from.row, from.last_row) = (to.row, to.row);
        } else {
            if cells.column == cells.last_column {
                if cells.column == 1 {
                    return;
                }
                to.column -= 1;
            }
            (from.column, from.last_column) = (to.column, to.column);
        }
        // The same again, and not a series.
        self.edit_here("step-fill", cx, |book| {
            let clip = book.copy(id, from)?;
            let rest = if down {
                Cells {
                    row: from.row + 1,
                    ..to
                }
            } else {
                Cells {
                    column: from.column + 1,
                    ..to
                }
            };
            book.paste(id, rest, &clip, Paste::default())
        });
    }

    fn insert_now(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some((id, row, column)) = self.active() else {
            return;
        };
        let now = typed::now();
        let input = match command {
            Command::InsertDate => Input::Number(
                now.trunc(),
                Some(Habits::of(&self.book).order.format().into()),
            ),
            _ => Input::Number(now.fract(), Some("hh:mm".into())),
        };
        self.edit("step-typing", cx, |book| {
            book.set_input(id, row, column, input)
        });
    }

    /// Adds up what is above or on the left, or under each selected column.
    fn auto_sum(&mut self, function: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        if self.sort_of(id) != Some(Sort::Grid) {
            self.set_total(function, cx);
            return;
        }
        let reference = |cells: Cells| match cells.is_single() {
            true => format!("{function}({})", cells),
            false => format!("{function}({cells})"),
        };
        if self.is_one(id, cells) {
            let is_number = |row: u32, column: u32| {
                matches!(self.book.value(id, row, column), Input::Number(..))
            };
            let (row, column) = (cells.row, cells.column);
            let above = (1..row).rev().take_while(|r| is_number(*r, column)).last();
            let left = (1..column).rev().take_while(|c| is_number(row, *c)).last();
            let found = match (above, left) {
                (Some(first), _) => Some(Cells {
                    row: first,
                    column,
                    last_row: row - 1,
                    last_column: column,
                }),
                (None, Some(first)) => Some(Cells {
                    row,
                    column: first,
                    last_row: row,
                    last_column: column - 1,
                }),
                (None, None) => None,
            };
            // One sees what will be added, and Enter accepts it.
            let text = match found {
                Some(found) => format!("={}", reference(found)),
                None => format!("={function}("),
            };
            self.type_in(Some(&text), window, cx);
            return;
        }
        // The last row or column of the selection if it is empty, or the next.
        let is_empty = |cells: Cells| {
            cells
                .iter()
                .all(|(row, column)| !self.book.is_filled(id, row, column))
        };
        let last_row = Cells {
            row: cells.last_row,
            ..cells
        };
        let last_column = Cells {
            column: cells.last_column,
            ..cells
        };
        let across = cells.row == cells.last_row
            || (is_empty(last_column) && !is_empty(last_row) && cells.column < cells.last_column);
        let mut results = Vec::new();
        if across {
            let has_place = is_empty(last_column);
            let to = cells.last_column + u32::from(!has_place);
            for row in cells.row..=cells.last_row {
                let of = Cells {
                    row,
                    last_row: row,
                    column: cells.column,
                    last_column: to - 1,
                };
                results.push((row, to, reference(of)));
            }
        } else {
            let has_place = is_empty(last_row);
            let to = cells.last_row + u32::from(!has_place);
            for column in cells.column..=cells.last_column {
                let of = Cells {
                    column,
                    last_column: column,
                    row: cells.row,
                    last_row: to - 1,
                };
                results.push((to, column, reference(of)));
            }
        }
        self.edit("step-typing", cx, |book| {
            for (row, column, formula) in results {
                book.set_input(id, row, column, Input::Formula(formula))?;
            }
            Ok(())
        });
    }

    /// A small chart of each selected row beside it, or of a column under it.
    fn chart_in_cells(&mut self, kind: &str, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let is_number = |(row, column): (u32, u32)| {
            matches!(self.book.value(id, row, column), Input::Number(..))
        };
        if self.sort_of(id) != Some(Sort::Grid) || !cells.iter().any(is_number) {
            self.notice = Some(tr("chart-in-cells-needs-numbers"));
            cx.notify();
            return;
        }
        let is_across = cells.column < cells.last_column;
        let parts: Vec<Cells> = match is_across {
            true => (cells.row..=cells.last_row)
                .map(|row| Cells {
                    row,
                    last_row: row,
                    ..cells
                })
                .filter(|part| part.iter().any(is_number))
                .collect(),
            false => vec![cells],
        };
        // The first place where nothing is written.
        let at = |part: &Cells, by: u32| match is_across {
            true => (part.row, part.last_column + by),
            false => (part.last_row + by, part.column),
        };
        let is_free = |by: &u32| {
            let mut parts = parts.iter().map(|part| at(part, *by));
            parts.all(|(row, column)| !self.book.is_filled(id, row, column))
        };
        let Some(by) = (1..1000).find(is_free) else {
            return;
        };
        self.edit("step-chart-in-cells", cx, |book| {
            for part in &parts {
                let (row, column) = at(part, by);
                let formula = Input::Formula(format!("SPARKLINE({part}{kind})"));
                book.set_input(id, row, column, formula)?;
            }
            Ok(())
        });
    }

    /// The columns of a table can show their total under the last record.
    fn set_total(&mut self, function: &str, cx: &mut Context<Self>) {
        let value = match function {
            "SUM" => "sum",
            "AVERAGE" => "average",
            "COUNT" => "count",
            "MAX" => "max",
            "MIN" => "min",
            _ => "none",
        };
        let now = self.active_look();
        let is_on = now.get(Attribute::Total) == Some(value);
        self.set_look(Attribute::Total, if is_on { "none" } else { value }, cx);
    }

    fn sort(&mut self, up: bool, cx: &mut Context<Self>) {
        let (Some((_, _, column)), Some((id, cells, _))) = (self.active(), self.rows_here()) else {
            return;
        };
        self.edit("step-sort", cx, |book| {
            book.sort(id, cells, &[(column, !up)])
        });
    }

    /// The rows that are put in order here, and whether the one above them has the
    /// names of the columns.
    pub(super) fn rows_here(&self) -> Option<(Id, Cells, bool)> {
        let (id, row, column) = self.active()?;
        let (_, mut cells) = self.range()?;
        if self.sort_of(id) == Some(Sort::Grid) {
            let region = self.book.region(id, row, column);
            if cells.row == cells.last_row {
                cells = region;
                // A total stays under what it adds up.
                let mut last = cells.column..=cells.last_column;
                if cells.last_row > cells.row
                    && last.any(|column| self.book.total_in(id, cells.last_row, column).is_some())
                {
                    cells.last_row -= 1;
                }
            } else if cells.column == cells.last_column {
                // What is beside a value goes with it.
                (cells.column, cells.last_column) = (region.column, region.last_column);
            }
            // Names of columns stay on top.
            let mut names = (cells.column..=cells.last_column).map(|column| {
                let [name, first] =
                    [cells.row, cells.row + 1].map(|row| self.book.value(id, row, column));
                (name, first)
            });
            let has_names = cells.last_row > cells.row
                && names
                    .clone()
                    .all(|(name, _)| matches!(name, Input::Text(_) | Input::Empty))
                && names.any(|(name, first)| {
                    matches!(name, Input::Text(_))
                        && !matches!(first, Input::Text(_) | Input::Empty)
                });
            cells.row += u32::from(has_names);
            return Some((id, cells, has_names));
        }
        let section = self.book.section(id).ok()?;
        section.table()?;
        let (rows, columns) = section.size();
        let cells = Cells {
            row: 2,
            column: 1,
            last_row: rows,
            last_column: columns,
        };
        Some((id, cells, true))
    }

    /// What people call these columns.
    fn column_names(&self, id: Id, cells: Cells, has_names: bool) -> Vec<SharedString> {
        let name = |column: u32| {
            let name = match has_names {
                true => self.book.shown_text(id, cells.row - 1, column),
                false => String::new(),
            };
            match name.trim() {
                "" => tr_with("column-letter", "column", column_name(column)),
                name => name.to_owned().into(),
            }
        };
        (cells.column..=cells.last_column).map(name).collect()
    }

    fn ask_sort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((_, _, column)), Some((id, cells, has_names))) =
            (self.active(), self.rows_here())
        else {
            return;
        };
        let names = self.column_names(id, cells, has_names);
        let now = column.saturating_sub(cells.column) as usize;
        let field = Question::order("sort-by", names, vec![(now, false)]);
        self.ask(
            tr("sort-by"),
            tr("sort-by-about"),
            vec![field],
            window,
            cx,
            move |view, answers, _, cx| {
                let keys = answers[0].split(',').filter_map(|key| {
                    let index: u32 = key.trim_start_matches('-').parse().ok()?;
                    Some((cells.column + index, key.starts_with('-')))
                });
                let keys: Vec<_> = keys.collect();
                view.edit("step-sort", cx, |book| book.sort(id, cells, &keys))
                    .is_some()
            },
        );
    }

    fn ask_duplicates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, cells, has_names)) = self.rows_here() else {
            return;
        };
        let names = self.column_names(id, cells, has_names);
        let field = Question::some("remove-duplicates", names);
        self.ask(
            tr("remove-duplicates"),
            tr("duplicates-about"),
            vec![field],
            window,
            cx,
            move |view, answers, _, cx| {
                let columns = answers[0].split(',').filter_map(|index| index.parse().ok());
                let columns: Vec<u32> = columns.map(|index: u32| cells.column + index).collect();
                if columns.is_empty() {
                    view.notice = Some(tr("duplicates-need-column"));
                    return false;
                }
                let gone = view.edit("step-duplicates", cx, |book| {
                    book.remove_duplicates(id, cells, &columns)
                });
                if let Some(count) = gone {
                    let mut args = fluent_bundle::FluentArgs::new();
                    args.set("count", count);
                    view.notice = Some(tr_args("duplicates-removed", &args));
                }
                gone.is_some()
            },
        );
    }

    fn ask_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const SEPARATORS: [(&str, &str); 5] = [
            (",", "separator-comma"),
            (";", "separator-semicolon"),
            (" ", "separator-space"),
            ("\t", "separator-tab"),
            ("-", "separator-dash"),
        ];
        let Some((id, _, column)) = self.active() else {
            return;
        };
        // The selected cells of the column, or all that it has.
        let Some((_, mut cells)) = self.range() else {
            return;
        };
        if self.is_one(id, cells) || self.sort_of(id) == Some(Sort::Table) {
            let Some((_, rows, _)) = self.rows_here() else {
                return;
            };
            cells = rows;
        }
        (cells.column, cells.last_column) = (column, column);
        // What most of the first texts have.
        let texts: Vec<_> = (cells.row..=cells.last_row)
            .take(50)
            .map(|row| self.book.shown_text(id, row, column))
            .collect();
        let count = |sign: &str| {
            texts
                .iter()
                .filter(|text| text.trim().contains(sign))
                .count()
        };
        let most = (0..SEPARATORS.len()).rev();
        let most = most.max_by_key(|index| count(SEPARATORS[*index].0));
        let names = SEPARATORS.iter().map(|(_, name)| tr(name)).collect();
        let fields = vec![
            Question::one("split-at", names, most.unwrap_or(0)),
            Question::line("split-at-other", "", "split-at-example"),
        ];
        self.ask(
            tr("split-text"),
            tr("split-about"),
            fields,
            window,
            cx,
            move |view, answers, _, cx| {
                let index: usize = answers[0].parse().unwrap_or(0);
                let separator = match answers[1].as_str() {
                    "" => SEPARATORS[index].0,
                    other => other,
                };
                let made = view.edit("step-split", cx, |book| {
                    book.split_text(id, cells, separator)
                });
                if made == Some(1) {
                    view.notice = Some(tr("split-nothing"));
                }
                made.is_some_and(|count| count > 1)
            },
        );
    }

    /// Which numbers, dates or texts can be typed in the selected cells.
    fn ask_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const KINDS: [(Option<LimitKind>, &str); 5] = [
            (None, "limit-none"),
            (Some(LimitKind::Number), "limit-number"),
            (Some(LimitKind::Whole), "limit-whole"),
            (Some(LimitKind::Date), "limit-date"),
            (Some(LimitKind::Length), "limit-length"),
        ];
        let Some((id, _)) = self.range() else {
            return;
        };
        let areas = self.areas();
        let now = areas.first().and_then(|area| self.book.limit(id, *area));
        let kind = now.as_ref().map(|limit| limit.kind);
        // One asks for it to set one.
        let kind = kind.or(Some(LimitKind::Number));
        let chosen = KINDS.iter().position(|(of, _)| *of == kind);
        let (from, to) = now.map(|limit| (limit.from, limit.to)).unwrap_or_default();
        let names = KINDS.iter().map(|(_, name)| tr(name)).collect();
        let fields = vec![
            Question::one("limit-kind", names, chosen.unwrap_or(0)),
            Question::line("limit-from", from, "limit-from-example"),
            Question::line("limit-to", to, "limit-to-example"),
        ];
        self.ask(
            tr("limit"),
            tr("limit-about"),
            fields,
            window,
            cx,
            move |view, answers, _, cx| {
                let limit = KINDS[answers[0].parse::<usize>().unwrap_or(0)].0;
                let limit = limit.map(|kind| Limit {
                    kind,
                    from: answers[1].clone(),
                    to: answers[2].clone(),
                });
                let areas = areas.clone();
                view.edit_here("step-limit", cx, |book| {
                    let mut areas = areas.into_iter();
                    areas.try_for_each(|area| book.set_limit(id, area, limit.as_ref()))
                })
                .is_some()
            },
        );
    }

    pub(super) fn toggle_yes_no(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((id, row, column)) = self.active() else {
            return false;
        };
        let new = match self.book.input(id, row, column) {
            Input::Boolean(value) => !value,
            Input::Empty if self.book.kind(id, row, column) == sheet_format::Kind::YesNo => true,
            _ => return false,
        };
        self.edit("step-typing", cx, |book| {
            book.set_input(id, row, column, Input::Boolean(new))
        });
        true
    }

    fn table_from_cells(&mut self, cx: &mut Context<Self>) {
        let Some((id, row, column)) = self.active() else {
            return;
        };
        let Some((_, mut cells)) = self.range() else {
            return;
        };
        if self.is_one(id, cells) {
            cells = self.book.region(id, row, column);
        }
        let name = tr("table").to_string();
        let made = self.edit("step-table", cx, |book| book.table_from(id, cells, &name));
        if let Some(id) = made {
            self.select_cells(id, Cells::cell(1, 1), cx);
        }
    }

    fn table_to_cells(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, row, column)) = self.active() else {
            return;
        };
        let Some(shape) = self.shape(id, window) else {
            return;
        };
        let zoom = f64::from(self.zoom);
        let made = self.edit("step-to-cells", cx, |book| {
            let new = book.cells_from_table(id)?;
            // A table has room for its longest text, for which a grid has to say its widths.
            for column in 1..=shape.real.1 {
                let width = shape.columns.size(column) / zoom;
                if width > sheet_core::over::COLUMN {
                    book.set_width(new, column, column, Some(width))?;
                }
            }
            Ok(new)
        });
        if let Some(id) = made {
            self.select_cells(id, Cells::cell(row, column), cx);
        }
    }

    /// What is behind the names of the table that is in use, and behind every second record.
    pub(crate) fn table_colors(&self) -> (Option<String>, Option<String>) {
        let active = self
            .active()
            .and_then(|(id, ..)| self.book.section(id).ok());
        let look = active
            .and_then(|section| section.table())
            .map(|table| &table.look);
        let of = |attribute| look?.get(attribute).map(ToOwned::to_owned);
        (of(Attribute::Head), of(Attribute::Bands))
    }

    pub(crate) fn set_table_look(
        &mut self,
        changes: impl Iterator<Item = (Attribute, Option<String>)>,
        cx: &mut Context<Self>,
    ) {
        let Some((id, ..)) = self.active() else {
            return;
        };
        let look = self
            .book
            .section(id)
            .ok()
            .and_then(|section| section.table());
        let Some(mut look) = look.map(|table| table.look.clone()) else {
            return;
        };
        for (attribute, value) in changes {
            match value {
                Some(value) => look.set(attribute, &value),
                None => _ = look.remove(attribute),
            }
        }
        self.edit("step-look", cx, |book| book.set_table_look(id, look));
    }

    // Boxes -------------------------------------------------------------------

    fn ask_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.range() else {
            return;
        };
        let now = self
            .active()
            .and_then(|(id, row, column)| self.book.choices(id, row.max(2), column))
            .unwrap_or_default()
            .join(", ");
        let now = self
            .active_look()
            .get(Attribute::Choice)
            .map_or(now, ToOwned::to_owned);
        let field = Question::line("choices", now, "choices-example");
        let areas = self.areas();
        let about = tr("choices-about");
        self.ask(
            tr("choices"),
            about,
            vec![field],
            window,
            cx,
            move |view, answers, _, cx| {
                let text = answers[0].clone();
                let areas = areas.clone();
                view.edit_here("step-choices", cx, |book| {
                    for area in areas {
                        book.set_choice(id, area, (!text.is_empty()).then_some(&*text))?;
                    }
                    Ok(())
                })
                .is_some()
            },
        );
    }

    fn ask_vary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let fields = vec![
            Question::line("vary-across", "", "vary-example"),
            Question::line("vary-down", "", "vary-example"),
        ];
        let about = tr("vary-about");
        self.ask(
            tr("vary"),
            about,
            fields,
            window,
            cx,
            move |view, answers, _, cx| {
                let part = |index: usize| {
                    let text = answers[index].trim_start_matches('=');
                    (!text.is_empty()).then_some(text)
                };
                // With the values above and on the left selected too, the results
                // go under and beside them.
                let mut inner = cells;
                if cells.last_row > cells.row && cells.last_column > cells.column {
                    (inner.row, inner.column) = (cells.row + 1, cells.column + 1);
                }
                view.edit_here("step-vary", cx, |book| {
                    book.set_vary(id, inner, part(0), part(1))
                })
                .is_some()
            },
        );
    }

    /// Which result somebody wants of the formula here, and what may change for it.
    fn ask_goal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.active() else {
            return;
        };
        let fields = vec![
            Question::line("goal-result", "", "goal-result-example"),
            Question::line("goal-input", "", "goal-input-example"),
        ];
        self.ask(
            tr("goal-seek"),
            tr_with("goal-about", "cell", cell_name(at.1, at.2)),
            fields,
            window,
            cx,
            move |view, answers, _, cx| {
                let Input::Number(target, _) = typed::read(&answers[0], Habits::of(&view.book))
                else {
                    view.notice = Some(tr("goal-no-number"));
                    cx.notify();
                    return false;
                };
                let input = answers[1].trim_start_matches('=');
                view.edit("step-goal", cx, |book| book.seek(at, target, input))
                    .is_some()
            },
        );
    }

    fn ask_checks(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.book.checks(id).join("\n");
        let field = Question::lines("section-checks", now, "checks-example");
        let about = tr("checks-about");
        self.ask(
            tr("section-checks"),
            about,
            vec![field],
            window,
            cx,
            move |view, answers, _, cx| {
                let checks: Vec<String> = answers[0]
                    .lines()
                    .map(|line| line.trim().trim_start_matches('=').to_owned())
                    .filter(|line| !line.is_empty())
                    .collect();
                view.edit("step-checks", cx, |book| book.set_checks(id, &checks))
                    .is_some()
            },
        );
    }

    // Sections -------------------------------------------------------------------

    /// Where something new goes: after what one is in.
    pub(super) fn block_here(&self, window: &Window, cx: &App) -> usize {
        let _ = (window, cx);
        self.selected
            .as_ref()
            .and_then(|selected| self.book.doc().place(selected.id))
            .filter(|(tab, _)| *tab == self.tab)
            .map_or(self.blocks().len(), |(_, block)| block + 1)
    }

    pub(crate) fn insert_block(
        &mut self,
        command: Command,
        block: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.typing.is_some() && !self.commit(window, cx) {
            return;
        }
        let tab = self.tab;
        let section = match command {
            Command::InsertChart | Command::InsertTimeline | Command::InsertNumber => {
                let kind = match command {
                    Command::InsertTimeline => Some(ChartKind::Timeline),
                    Command::InsertNumber => Some(ChartKind::Number),
                    _ => None,
                };
                self.insert_chart(kind, block, window, cx);
                return;
            }
            Command::InsertText => format::Section::Text(format::Text {
                name: tr("text").to_string(),
                ..Default::default()
            }),
            Command::InsertGrid => format::Section::Grid(format::Grid {
                name: tr("grid").to_string(),
                rows: 20,
                columns: 8,
                ..Default::default()
            }),
            Command::InsertTable => {
                let column = |number: u32| format::Column {
                    name: format!("{} {number}", tr("column")),
                    ..Default::default()
                };
                format::Section::Table(format::Table {
                    name: tr("table").to_string(),
                    columns: (1..=3).map(column).collect(),
                    ..Default::default()
                })
            }
            Command::InsertButtons => {
                let Some(new) = self.new_buttons(block) else {
                    self.notice = Some(tr("buttons-need-table"));
                    cx.notify();
                    return;
                };
                new
            }
            _ => {
                let question = self.source_near(block, None).and_then(|from| {
                    self.book
                        .first_question(from, None, &tr("value-count"))
                        .ok()
                });
                let Some(question) = question else {
                    self.notice = Some(tr("report-needs-table"));
                    cx.notify();
                    return;
                };
                format::Section::Report(format::Report {
                    name: tr("report").to_string(),
                    sql: question.write(),
                    ..Default::default()
                })
            }
        };
        let id = self.edit("step-insert", cx, |book| {
            book.add_section(tab, block, section)
        });
        let Some(id) = id else {
            return;
        };
        self.focus_view(window, cx);
        self.select_cells(id, Cells::cell(1, 1), cx);
        self.pane.added = self.block_with_caret(window, cx);
        if command == Command::InsertText {
            self.write_in(Key::Section(id), window, cx);
        }
        if command == Command::InsertReport {
            self.edit_report(id, cx);
        }
    }

    pub(super) fn rename_section(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(section) = self.book.section(id) else {
            return;
        };
        let name = section.name.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        let events = cx.subscribe_in(&input, window, move |view, input, event, window, cx| {
            if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                return;
            }
            let Some((id, _, _)) = view.renaming.take() else {
                return;
            };
            let name = input.read(cx).value().trim().to_owned();
            if !name.is_empty() {
                view.edit("step-rename", cx, |book| book.rename_section(id, &name));
            }
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.focus_view(window, cx);
            }
            cx.notify();
        });
        self.renaming = Some((id, input, events));
        cx.notify();
    }

    /// What can be done with a whole section.
    pub(super) fn block_menu(
        &mut self,
        block: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use shell::icons::regular;
        let p = Palette::interface(cx);
        let view = cx.weak_entity();
        let id = match self.blocks().get(block) {
            Some(Block::Section(section)) => Some(section.id),
            _ => None,
        };
        let sort = id.and_then(|id| self.sort_of(id));
        let is_folded = self.is_folded(block);
        let (up, down) = self.places_beside(block);
        let goes_on_slide = match sort {
            Some(Sort::Charts) => id.is_some_and(|id| self.book.things(id).len() == 1),
            _ => !matches!(sort, Some(Sort::Text | Sort::Buttons)),
        };
        self.open_popup(at, window, cx, move |menu, _, _| {
            let item = |label: &str, glyph, family| {
                PopupMenuItem::new(tr(label))
                    .icon(shell::widgets::CommandIcon::new(glyph, family, p).menu())
            };
            let does = |item: PopupMenuItem, act: Act| {
                let view = view.clone();
                item.on_click(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| act(view, window, cx));
                })
            };
            let plain = CommandFamily::Neutral;
            let (label, glyph) = match is_folded {
                true => ("unfold", regular::CHEVRON_DOWN),
                false => ("fold", regular::CHEVRON_RIGHT),
            };
            let mut menu = menu.item(does(
                item(label, glyph, plain),
                Box::new(move |view, window, cx| {
                    view.set_folded(block, !is_folded, window, cx);
                }),
            ));
            if let Some(id) = id {
                menu = menu.item(does(
                    item("rename-section", regular::EDIT, plain),
                    Box::new(move |view, window, cx| view.rename_section(id, window, cx)),
                ));
                let more = match sort {
                    Some(Sort::Text | Sort::Charts | Sort::Buttons) => None,
                    Some(Sort::Report) => Some(does(
                        item("edit-question", regular::DATA_BAR, CommandFamily::Green),
                        Box::new(move |view, window, cx| {
                            view.select_section(id, window, cx);
                            view.edit_report(id, cx);
                        }),
                    )),
                    _ => Some(does(
                        item("section-checks", regular::CHECKMARK_CIRCLE, plain),
                        Box::new(move |view, window, cx| view.ask_checks(id, window, cx)),
                    )),
                };
                menu = more.into_iter().fold(menu, PopupMenu::item);
                if goes_on_slide {
                    menu = menu.item(does(
                        item("show-on-slide", regular::SLIDE_ADD, CommandFamily::Green),
                        Box::new(move |view, _, cx| {
                            view.select_cells(id, Cells::cell(1, 1), cx);
                            view.show_on_slide(cx);
                        }),
                    ));
                }
                menu = menu.item(does(
                    item("duplicate-section", regular::COPY, plain),
                    Box::new(move |view, _, cx| {
                        let new = view.edit("step-insert", cx, |book| book.duplicate_section(id));
                        if let Some(new) = new {
                            view.select_cells(new, Cells::cell(1, 1), cx);
                        }
                    }),
                ));
            }
            menu = menu.separator();
            for (label, glyph, to) in [
                ("move-up", regular::ARROW_UP, up),
                ("move-down", regular::ARROW_DOWN, down),
            ] {
                if let Some(to) = to {
                    menu = menu.item(does(
                        item(label, glyph, plain),
                        Box::new(move |view, _, cx| view.move_block(block, to, cx)),
                    ));
                }
            }
            let (label, step) = match id {
                Some(_) => ("delete-section", "step-delete"),
                None => ("delete-text", "step-delete"),
            };
            menu.item(does(
                item(label, regular::DELETE, CommandFamily::Red),
                Box::new(move |view, _, cx| {
                    let tab = view.tab;
                    view.edit(step, cx, |book| match id {
                        Some(id) => book.delete_section(id),
                        None => book.delete_broken(tab, block),
                    });
                }),
            ))
        });
    }

    /// Where a block goes that moves up or down past the next one that is seen.
    fn places_beside(&self, block: usize) -> (Option<usize>, Option<usize>) {
        let is_seen = |other: &usize| !matches!(&self.blocks()[*other], Block::Space(_));
        let up = (0..block).rev().find(is_seen);
        let down = (block + 1..self.blocks().len()).find(is_seen);
        (up, down.map(|down| down + 1))
    }

    /// Takes a section to before another block, or to the end.
    pub(super) fn move_block(&mut self, block: usize, to: usize, cx: &mut Context<Self>) {
        let tab = self.tab;
        self.edit("step-move", cx, |book| {
            book.move_block((tab, block), (tab, to))
        });
        self.pane.reveal = false;
    }

    // Menus on cells --------------------------------------------------------------

    pub(super) fn cell_menu(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = Palette::interface(cx);
        let Some((id, row, _)) = self.active() else {
            return;
        };
        let sort = self.sort_of(id);
        let (columns, rows) = self.whole();
        let is_grid = sort == Some(Sort::Grid);
        let is_report = sort == Some(Sort::Report);
        let answers = self.answer_items(p, cx);
        let has_link = self.has_link();
        let names_record = self.names_record();
        self.open_popup(at, window, cx, move |mut menu, window, cx| {
            let add = move |menu: PopupMenu, commands: &[Command]| {
                commands
                    .iter()
                    .fold(menu, |menu, command| menu.item(command.menu_item(p)))
            };
            if is_report {
                if has_link {
                    menu = menu.item(Command::OpenLink.menu_item(p)).separator();
                }
                return add(
                    menu,
                    &[
                        Command::Copy,
                        Command::EditQuestion,
                        Command::ShowOnSlide,
                        Command::NewComment,
                    ],
                );
            }
            menu = answers(menu);
            if names_record {
                menu = menu.item(Command::OpenRecord.menu_item(p)).separator();
            }
            if has_link {
                menu = Self::link_items(menu, p).separator();
            }
            menu = add(menu, &[Command::Cut, Command::Copy, Command::Paste]);
            menu = menu.submenu(tr("paste-ways"), window, cx, move |menu, _, _| {
                let groups = Command::PASTES.iter().enumerate();
                groups.fold(menu, |menu, (index, group)| {
                    add(if index > 0 { menu.separator() } else { menu }, group)
                })
            });
            menu = add(menu, &[Command::CopyLook, Command::PasteLook]);
            menu = menu.separator();
            let rows_items = [
                Command::InsertRowAbove,
                Command::InsertRowBelow,
                Command::DeleteRows,
            ];
            let column_items = [
                Command::InsertColumnLeft,
                Command::InsertColumnRight,
                Command::DeleteColumns,
            ];
            // Whole columns or rows have what is done to them in sight.
            if columns || rows {
                menu = add(menu, if columns { &column_items } else { &rows_items });
                menu = menu.separator();
                if columns {
                    menu = add(menu, &[Command::ColumnWidth, Command::FitColumns]);
                } else if is_grid {
                    menu = add(menu, &[Command::RowHeight, Command::FitRows]);
                }
                if is_grid || columns {
                    menu = add(menu, &[Command::Hide, Command::Unhide]);
                }
                if is_grid {
                    menu = add(menu, &[Command::Group, Command::Ungroup]);
                }
                menu = menu.separator();
                if columns {
                    menu = add(menu, &[Command::SortUp, Command::SortDown]);
                }
                return add(menu, &[Command::ClearCells, Command::FormatCells]);
            }
            menu = menu.submenu(tr("insert"), window, cx, move |menu, _, _| {
                let menu = add(add(menu, &rows_items[..2]).separator(), &column_items[..2]);
                let cells = [Command::InsertCellsDown, Command::InsertCellsRight];
                if is_grid {
                    add(menu.separator(), &cells)
                } else {
                    menu
                }
            });
            menu = menu.submenu(tr("delete"), window, cx, move |menu, _, _| {
                let menu = add(menu, &[rows_items[2], column_items[2]]);
                let cells = [Command::DeleteCellsUp, Command::DeleteCellsLeft];
                if is_grid {
                    add(menu.separator(), &cells)
                } else {
                    menu
                }
            });
            menu = menu.submenu(tr("clear"), window, cx, move |menu, _, _| {
                add(
                    menu,
                    &[
                        Command::ClearAll,
                        Command::ClearCells,
                        Command::ClearFormatting,
                    ],
                )
            });
            menu = menu.submenu(tr("lines-size"), window, cx, move |menu, _, _| {
                let menu = add(menu, &[Command::ColumnWidth, Command::FitColumns]);
                match is_grid {
                    true => add(menu.separator(), &[Command::RowHeight, Command::FitRows]),
                    false => menu,
                }
            });
            menu = menu.separator();
            menu = menu.submenu(tr("sort"), window, cx, move |menu, _, _| {
                add(menu, &[Command::SortUp, Command::SortDown, Command::SortBy])
            });
            menu = add(menu, &[Command::Filter]);
            menu = menu.separator();
            if is_grid {
                menu = add(menu, &[Command::NameCells, Command::TableFromCells]);
            } else if sort == Some(Sort::Table) {
                menu = add(menu, &[Command::TableToCells]);
            }
            if is_grid || row > 1 {
                menu = add(menu, &[Command::Choices, Command::Limit]);
                if !has_link {
                    menu = add(menu, &[Command::InsertLink]);
                }
            }
            menu = add(menu, &[Command::FormatCells]).separator();
            menu = menu.submenu(tr("trace-menu"), window, cx, move |menu, _, _| {
                let groups = Command::LINKS.iter().enumerate();
                groups.fold(menu, |menu, (index, group)| {
                    add(if index > 0 { menu.separator() } else { menu }, group)
                })
            });
            add(menu, &[Command::ShowOnSlide, Command::NewComment])
        });
    }

    /// Asks for a slide with the chosen cells, or with the whole section if that is one cell.
    fn show_on_slide(&mut self, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            self.notice = Some(tr("show-on-slide-needs-cells"));
            return cx.notify();
        };
        let Ok(section) = self.book.section(id) else {
            return;
        };
        let (rows, columns) = section.size();
        let is_all = self.is_one(id, cells)
            || (cells.row, cells.column) == (1, 1)
                && cells.last_row >= rows
                && cells.last_column >= columns;
        let is_grid = section.grid().is_some();
        let mut wanted = folio_format::Window {
            from: section.name.clone(),
            ..Default::default()
        };
        if is_grid && !is_all {
            wanted.from = format!("{}!{cells}", sheet_core::quote(&section.name));
        } else if !is_grid && !cells.is_single() && cells.last_column - cells.column + 1 < columns {
            let chosen = cells.column..=cells.last_column;
            wanted.columns = chosen
                .map(|column| self.book.shown_text(id, 1, column))
                .collect();
        }
        cx.emit(BookEvent::ShowOnSlide(wanted));
    }

    /// Under the sign beside the name of a column.
    pub(super) fn column_menu(
        &mut self,
        id: Id,
        column: u32,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = Area::Columns {
            first: column,
            last: column,
        };
        self.select_area(id, area, false, false, cx);
        self.pane.reveal = false;
        let p = Palette::interface(cx);
        let view = cx.weak_entity();
        let look = self.active_look();
        let is_report = self.sort_of(id) == Some(Sort::Report);
        let is_calculated = self.book.column_formula(id, column).is_some();
        let holds_files = self.holds_files(id, column);
        let has_question = self.question_of(id, column).is_some();
        let questions = self.question_items(id, column, p, cx);
        let relations = self.relation_items(id, column, cx);
        self.open_popup(at, window, cx, move |mut menu, window, cx| {
            if is_report {
                return menu
                    .item(Command::Filter.menu_item(p))
                    .item(Command::FitColumns.menu_item(p));
            }
            for command in [Command::SortUp, Command::SortDown, Command::Filter] {
                menu = menu.item(command.menu_item(p));
            }
            menu = questions(menu.separator()).separator();
            let rename = view.clone();
            menu = menu.item(
                PopupMenuItem::new(tr("rename-column"))
                    .icon(Command::EditCell.icon(p).expect("it has one").menu())
                    .on_click(move |_, window, cx| {
                        let _ = rename.update(cx, |view, cx| {
                            view.select(Selected::cell(id, 1, column), cx);
                            view.type_in(None, window, cx);
                        });
                    }),
            );
            if !is_calculated {
                let now = (look.kind(), look.is_box());
                let view = view.clone();
                menu = menu.submenu(tr("column-holds"), window, cx, move |mut menu, _, _| {
                    for (label, of) in super::questions::kinds(now.0) {
                        let view = view.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tr(label))
                                .checked(now == (of.kind(), of.is_box()) && !holds_files)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |view, cx| {
                                        view.edit("step-kind", cx, |book| {
                                            book.set_column_look(id, column, &of)
                                        });
                                    });
                                }),
                        );
                    }
                    if !has_question {
                        let view = view.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tr("kind-documents"))
                                .checked(holds_files)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |view, cx| {
                                        view.edit("step-kind", cx, |book| {
                                            let look = super::questions::of_files();
                                            book.set_column_look(id, column, &look)
                                        });
                                    });
                                }),
                        );
                    }
                    menu
                });
            }
            menu = relations(menu, window, cx);
            let total = look.get(Attribute::Total).unwrap_or("none").to_owned();
            let totals = view.clone();
            menu = menu.submenu(tr("column-total"), window, cx, move |menu, _, _| {
                crate::ribbon::TOTALS
                    .into_iter()
                    .fold(menu, |menu, (value, label)| {
                        let view = totals.clone();
                        let item = PopupMenuItem::new(tr(label)).checked(total == value);
                        menu.item(item.on_click(move |_, _, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.set_look(Attribute::Total, value, cx);
                            });
                        }))
                    })
            });
            for command in [Command::Choices, Command::Limit, Command::SplitText] {
                menu = menu.item(command.menu_item(p));
            }
            menu = menu.separator();
            for command in [
                Command::InsertColumnLeft,
                Command::InsertColumnRight,
                Command::ColumnWidth,
                Command::FitColumns,
                Command::Hide,
                Command::DeleteColumns,
            ] {
                menu = menu.item(command.menu_item(p));
            }
            menu
        });
    }
}

/// Whether nothing in these cells is a word or an answer.
fn holds_only_numbers(book: &Book, id: Id, area: &Area) -> bool {
    let (rows, columns) = book.used(id);
    let cells = area.within(rows, columns);
    cells.is_none_or(|cells| {
        cells.iter().all(|(row, column)| {
            let value = book.value(id, row, column);
            !matches!(value, Input::Text(_) | Input::Marked(_) | Input::Boolean(_))
        })
    })
}

/// The cells with another content, by the names of the sections. Next to each
/// other in a row they are one range.
/// The reasons of the engine start in small letters.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let end = if text.ends_with(['.', '?', '!']) {
        ""
    } else {
        "."
    };
    let said = format!("{}{}{end}", first.to_uppercase(), chars.as_str());
    // What is between backticks for an agent is between quotes for a person.
    let mut opens = false;
    said.chars()
        .map(|c| match c {
            '`' => {
                opens = !opens;
                if opens { '“' } else { '”' }
            }
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use sheet_format::Input;

    use super::{super::paste::clip_of, Habits, sentence};
    use folio_format::DateOrder;

    #[test]
    fn cells_of_another_program_are_read() {
        let usual = Habits {
            order: DateOrder::Day,
            numbers: Default::default(),
        };
        let clip = clip_of(
            "Name\tAmount\r\n\"a \"\"b\"\"\nc\"\t1.5\r\n5\" tube\t\r\n",
            usual,
        );
        let inputs: Vec<Vec<_>> = clip
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.input.clone()).collect())
            .collect();
        let text = |text: &str| Input::Text(text.into());
        assert_eq!(
            inputs,
            [
                [text("Name"), text("Amount")],
                [text("a \"b\"\nc"), Input::Number(1.5, None)],
                [text("5\" tube"), Input::Empty],
            ]
        );
    }

    #[test]
    fn a_reason_is_a_sentence() {
        assert_eq!(
            sentence("this works only in a grid"),
            "This works only in a grid."
        );
        assert_eq!(sentence(""), "");
    }
}
