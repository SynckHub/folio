use std::{collections::BTreeSet, ops::Range, rc::Rc};

use crate::buffer::{Buffer, BufferSnapshot, Edit};
use folio_format::{Document, Kind};
use gpui_kit::*;

use crate::{
    Affinity, Editor, Selection,
    layout::{Scroll, Viewport},
    projection::is_block,
};

/// Labels and dimensions supplied by the application's catalogue and design system.
pub struct FoldControls {
    pub icon_size: Pixels,
    pub gap: Pixels,
    pub radius: Pixels,
    pub fold: SharedString,
    pub unfold: SharedString,
    pub hidden_lines: fn(usize) -> SharedString,
}

#[derive(Clone, Copy)]
pub enum FoldCommand {
    Fold,
    Unfold,
    FoldAllHeadings,
    UnfoldAll,
}

#[derive(Clone)]
pub(crate) struct Fold {
    pub start: usize,
    pub body: Range<usize>,
    heading: bool,
    pub lines: usize,
}

#[derive(Default)]
pub(crate) struct Folds {
    pub enabled: bool,
    groups: Vec<Fold>,
    closed: BTreeSet<usize>,
    pub visible: Rc<[Fold]>,
}

impl Folds {
    pub fn rebuild(&mut self, document: &Document) {
        self.groups = groups(document);
        let groups = &self.groups;
        self.closed.retain(|start| {
            groups
                .binary_search_by_key(start, |group| group.start)
                .is_ok()
        });
        self.refresh();
    }

    pub fn group(&self, start: usize) -> Option<&Fold> {
        self.groups
            .binary_search_by_key(&start, |fold| fold.start)
            .ok()
            .map(|i| &self.groups[i])
    }

    pub fn is_closed(&self, start: usize) -> bool {
        self.closed.contains(&start)
    }

    pub fn starts(&self) -> impl Iterator<Item = usize> + '_ {
        self.closed.iter().copied()
    }

    pub fn restore(&mut self, starts: impl IntoIterator<Item = usize>) {
        self.closed = starts
            .into_iter()
            .filter(|&start| self.group(start).is_some())
            .collect();
        self.refresh();
    }

    fn refresh(&mut self) {
        self.visible = visible_groups(&self.groups, self.starts());
    }

    pub fn edited(&mut self, edits: &[Edit]) {
        self.closed = self
            .starts()
            .filter_map(|start| {
                let group = self.group(start)?;
                let mut delta = 0;
                for edit in edits {
                    if edit.old.start >= group.body.end {
                        break;
                    }
                    if edit.old.end > start || edit.old.start == start {
                        return None;
                    }
                    delta = edit.new.end as isize - edit.old.end as isize;
                }
                Some(start.saturating_add_signed(delta))
            })
            .collect();
    }

    pub fn reveal(&mut self, selections: &[Selection], buffer: &Buffer) -> bool {
        let groups = &self.groups;
        let old = self.closed.len();
        self.closed.retain(|start| {
            let index = groups
                .binary_search_by_key(start, |group| group.start)
                .unwrap();
            let fold = &groups[index];
            !selections.iter().any(|selection| {
                fold.body.contains(&selection.anchor) || fold.body.contains(&selection.head)
                    // An unterminated EOF caret is on the last hidden line.
                    || selection.anchor == selection.head
                        && selection.head == fold.body.end
                        && fold.body.end == buffer.len()
                        && buffer.max_point().column > 0
            })
        });
        if old != self.closed.len() {
            self.refresh();
            true
        } else {
            false
        }
    }
}

pub(crate) fn groups(document: &Document) -> Vec<Fold> {
    let source = document.source();
    let mut groups: Vec<Fold> = Vec::new();
    let mut headings: Vec<(u8, usize)> = Vec::new();
    let nodes = document.blocks().flat_map(|root| {
        let descendants = matches!(root.kind(), Kind::Clause | Kind::Bullet)
            .then(|| root.descendants())
            .into_iter()
            .flatten();
        std::iter::once(root).chain(descendants)
    });
    for node in nodes {
        let span = node.span();
        let kind = node.kind();
        let end = match kind {
            Kind::Heading(level) => {
                while let Some(&(outer, index)) = headings.last() {
                    if outer < level {
                        break;
                    }
                    groups[index].body.end = span.start;
                    headings.pop();
                }
                headings.push((level, groups.len()));
                source.len()
            }
            Kind::Clause | Kind::Bullet if node.children().any(|child| is_block(child.kind())) => {
                span.end
            }
            _ => continue,
        };
        let start = source[span.clone()]
            .find('\n')
            .map_or(span.end, |i| span.start + i + 1);
        groups.push(Fold {
            start: span.start,
            body: start..end,
            heading: matches!(kind, Kind::Heading(_)),
            lines: 0,
        });
    }
    groups.retain(|fold| !fold.body.is_empty());
    for fold in &mut groups {
        fold.lines = source[fold.body.clone()].lines().count();
    }
    groups
}

pub(crate) fn visible_groups(
    groups: &[Fold],
    starts: impl IntoIterator<Item = usize>,
) -> Rc<[Fold]> {
    let mut visible: Vec<Fold> = Vec::new();
    for start in starts {
        if visible
            .last()
            .is_some_and(|fold| fold.body.contains(&start))
        {
            continue;
        }
        if let Ok(index) = groups.binary_search_by_key(&start, |fold| fold.start) {
            visible.push(groups[index].clone());
        }
    }
    visible.into()
}

impl Editor {
    pub fn set_fold_controls(&mut self, controls: FoldControls) {
        self.fold_controls = Some(Rc::new(controls));
        self.enable_folding();
    }

    pub(crate) fn enable_folding(&mut self) {
        if !self.folds.enabled {
            self.ensure_projection();
            self.folds.enabled = true;
            self.folds
                .rebuild(&self.projection.as_ref().unwrap().borrow().syntax);
        }
    }

    pub fn fold(&mut self, command: FoldCommand, window: &mut Window, cx: &mut Context<Self>) {
        if !self.folds.enabled {
            return;
        }
        let caret = self.document.primary().head;
        match command {
            FoldCommand::Fold | FoldCommand::Unfold => {
                let close = matches!(command, FoldCommand::Fold);
                let repeat = self.projection.as_ref().and_then(|projection| {
                    let projection = projection.borrow();
                    let start = projection.repeat_at(caret)?;
                    (projection.shows_results(start)? == close).then_some(start)
                });
                if let Some(start) = repeat {
                    return self.toggle_results(start, cx);
                }
                let Some(group) = self.folds.groups.iter().rev().find(|group| {
                    (group.start..group.body.end).contains(&caret)
                        && self.folds.is_closed(group.start) != close
                }) else {
                    return;
                };
                self.toggle_fold(group.start, window, cx);
            }
            FoldCommand::FoldAllHeadings => {
                self.folds.closed.extend(
                    self.folds
                        .groups
                        .iter()
                        .filter(|fold| fold.heading)
                        .map(|fold| fold.start),
                );
                self.finish_folding(window, cx);
            }
            FoldCommand::UnfoldAll => {
                self.folds.closed.clear();
                self.finish_folding(window, cx);
            }
        }
    }

    pub(crate) fn toggle_fold(
        &mut self,
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folds.group(start).is_some() {
            if !self.folds.closed.remove(&start) {
                self.folds.closed.insert(start);
            }
            self.finish_folding(window, cx);
        }
    }

    fn finish_folding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.folds.refresh();
        self.folds_changed();
        let buffer = &self.document.buffer;
        if let Some(fold) = hidden_at(
            &self.folds.visible,
            buffer,
            self.scroll.anchor.to_offset(buffer),
        ) {
            self.scroll = Scroll::at(buffer, fold.start, px(0.));
        }
        let snap = |offset| {
            hidden_at(&self.folds.visible, buffer, offset).map_or(offset, |fold| fold.start)
        };
        let selections = self.selections();
        let visible: Vec<_> = selections
            .iter()
            .map(|selection| Selection {
                anchor: snap(selection.anchor),
                head: snap(selection.head),
            })
            .collect();
        if visible != selections {
            self.select(visible, Affinity::After, true, window, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn folds_changed(&mut self) {
        self.viewport_dirty = true;
        self.scroll_heights = Default::default();
    }

    pub(crate) fn fold_gutter_extra(&self) -> Pixels {
        self.fold_controls
            .as_ref()
            .filter(|_| !self.appearance.line_numbers)
            .map_or(px(0.), |controls| controls.icon_size)
    }

    pub(crate) fn fold_button_at(&self, view: &Viewport, position: Point<Pixels>) -> Option<usize> {
        let controls = self.fold_controls.as_ref()?;
        let row = view.row_at_y(position.y);
        let start = row.drag_start();
        (row.is_first()
            && self.folds.group(start).is_some()
            && view.fold_button(row, controls).contains(&position))
        .then_some(start)
    }
}

pub(crate) fn hidden_at<'a>(
    folds: &'a [Fold],
    buffer: &BufferSnapshot,
    offset: usize,
) -> Option<&'a Fold> {
    let index = folds
        .partition_point(|fold| fold.body.start <= offset)
        .checked_sub(1)?;
    let fold = &folds[index];
    (fold.body.contains(&offset)
        || offset == fold.body.end && offset == buffer.len() && buffer.max_point().column > 0)
        .then_some(fold)
}
