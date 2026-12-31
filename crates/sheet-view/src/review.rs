//! What changed in the sheets since another version of them: a list beside the
//! page, from which one goes to each place.
use std::{rc::Rc, time::Duration};

use fluent_bundle::FluentArgs;
use gpui_kit::{prelude::*, *};
use sheet_core::{Change, Changed, Spot, compare};
use sheet_format::{Cells, Package, cell_name};
use shell::{
    changes::change_card,
    icons::regular,
    metrics,
    palette::Palette,
    scrollbar::{FocusRow, PanelList},
    widgets::{button, icon},
};

use crate::{
    book_view::BookView,
    l10n::{tr, tr_args, tr_count},
};

/// The list follows what one writes after this pause.
const PAUSE: Duration = Duration::from_millis(500);

/// Of what came or went, or of a text, so much is shown.
const SHOWN: usize = 400;

pub(crate) struct Review {
    name: SharedString,
    other: Package,
    /// The other version is the later one, that somebody proposes.
    is_proposal: bool,
    /// The state of the book that the changes are of.
    of: Option<u64>,
    changes: Rc<[Change]>,
    /// The one that somebody went to.
    current: Option<usize>,
    task: Option<(u64, Task<()>)>,
    scroll: ScrollHandle,
}

impl BookView {
    /// Shows what is not the same in another version of these sheets.
    pub fn review(
        &mut self,
        name: SharedString,
        other: Package,
        is_proposal: bool,
        cx: &mut Context<Self>,
    ) {
        self.review = Some(Review {
            name,
            other,
            is_proposal,
            of: None,
            changes: Rc::new([]),
            current: None,
            task: None,
            scroll: ScrollHandle::new(),
        });
        self.compare(Duration::ZERO, cx);
        cx.notify();
    }

    pub fn stop_review(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        cx.notify();
    }

    /// Compares what is in the book now, on another thread.
    fn compare(&mut self, pause: Duration, cx: &mut Context<Self>) {
        let state = self.book.state();
        let Some(review) = &mut self.review else {
            return;
        };
        let waits = review.task.as_ref().is_some_and(|(of, _)| *of == state);
        if waits || review.of == Some(state) {
            return;
        }
        let task = cx.spawn(async move |view, cx| {
            cx.background_executor().timer(pause).await;
            let read = view.update(cx, |view, _| {
                let review = view.review.as_ref()?;
                let mut now = Package::default();
                now.tabs = view.book.files().ok()?;
                now.assets = view.book.assets();
                let path = view.book.path().map(ToOwned::to_owned);
                Some((review.other.clone(), now, path, review.is_proposal))
            });
            let Ok(Some((other, now, path, is_proposal))) = read else {
                return;
            };
            let compared = cx.background_executor().spawn(async move {
                let changes = compare(&other, &now, path.as_deref());
                match is_proposal {
                    true => changes.into_iter().map(Change::turned).collect(),
                    false => changes,
                }
            });
            let changes = compared.await;
            let _ = view.update(cx, |view, cx| {
                if let Some(review) = &mut view.review {
                    review.current = None;
                    review.changes = changes.into();
                    review.of = Some(state);
                    review.task = None;
                    cx.notify();
                }
            });
        });
        review.task = Some((state, task));
    }

    /// Shows a place that another copy of the book has too. Says whether it is
    /// here.
    pub fn go_to_spot(&mut self, spot: &Spot, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let doc = self.book.doc();
        match spot {
            Spot::Sheet(file) => {
                let is_here = doc.tabs.iter().any(|tab| *tab.file == **file);
                self.show_file(file, window, cx);
                self.focus_view(window, cx);
                is_here
            }
            Spot::Cells(name, cells) => {
                let Some(section) = doc.named(name) else {
                    return false;
                };
                let (id, (rows, columns)) = (section.id, section.size());
                let (rows, columns) = (rows.max(1), columns.max(1));
                let is_here = cells.last_row <= rows && cells.last_column <= columns;
                let cells = Cells {
                    row: cells.row.min(rows),
                    column: cells.column.min(columns),
                    last_row: cells.last_row.min(rows),
                    last_column: cells.last_column.min(columns),
                };
                self.go_to(id, cells, window, cx);
                is_here
            }
            Spot::Text(file, block, range) => {
                let Some(tab) = doc.tabs.iter().position(|tab| *tab.file == **file) else {
                    return false;
                };
                let (block, range) = (*block, range.clone());
                self.show_tab(tab, window, cx);
                if self.is_plain() {
                    self.go_to_block(block, window, cx);
                } else {
                    self.show_words(block, range, window, cx);
                }
                true
            }
        }
    }

    pub(crate) fn review_panel(&mut self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        self.compare(PAUSE, cx);
        let Some(review) = &self.review else {
            return shell::comments::empty(tr("no-review"), p);
        };
        let of = |follows: bool| {
            let changes = review.changes.iter().enumerate();
            changes.filter(move |(_, change)| change.follows == follows)
        };
        let count: usize = of(false)
            .map(|(_, change)| match change.part {
                Changed::More(count) => count,
                _ => 1,
            })
            .sum();
        let mut args = FluentArgs::new();
        args.set("name", review.name.to_string());
        args.set("changes", tr_count("review-count", count).to_string());
        let status = match (review.of, review.is_proposal) {
            (None, _) => tr("review-comparing"),
            (_, true) => tr_args("review-proposal-status", &args),
            (_, false) => tr_args("review-baseline-status", &args),
        };
        let stop = button("review-stop", p, cx)
            .size(metrics::control_small(cx))
            .p(Pixels::ZERO)
            .accessibility_label(tr("review-stop"))
            .tooltip(tr("review-stop"))
            .child(icon(regular::DISMISS, metrics::ICON, p.muted))
            .on_click(cx.listener(|view, _, _, cx| view.stop_review(cx)));
        let head = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap(metrics::S4)
            .px(metrics::S12)
            .py(metrics::S8)
            .child(
                div()
                    .id("review-status")
                    .min_w(Pixels::ZERO)
                    .text_size(metrics::text_small(cx))
                    .text_color(p.muted)
                    .child(status),
            )
            .child(stop);
        let mut list = div()
            .id("review-list")
            .flex()
            .flex_col()
            .gap(metrics::S8)
            .px(metrics::S12)
            .pb(metrics::S12);
        for (index, change) in of(false) {
            list = list.child(self.change_row(index, change, review, p, cx));
        }
        if of(true).next().is_some() {
            list = list.child(
                div()
                    .pt(metrics::S8)
                    .text_size(metrics::text_small(cx))
                    .text_color(p.muted)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("review-followed")),
            );
        }
        for (index, change) in of(true) {
            list = list.child(self.change_row(index, change, review, p, cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(Pixels::ZERO)
            .child(head)
            .child(PanelList::new("review", list).tracked(&review.scroll))
            .into_any_element()
    }

    fn change_row(
        &self,
        index: usize,
        change: &Change,
        review: &Review,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        if let Changed::More(count) = change.part {
            return div()
                .text_size(metrics::text_small(cx))
                .text_color(p.muted)
                .child(tr_count("review-more", count))
                .into_any_element();
        }
        let (place, about) = self.words_of_change(change);
        let title = div()
            .flex()
            .flex_wrap()
            .gap_x(metrics::S6)
            .px(metrics::S4)
            .child(div().font_weight(FontWeight::MEDIUM).child(place.clone()))
            .children((!about.is_empty()).then(|| div().text_color(p.muted).child(about.clone())));
        let (was, is) = change.formulas.clone().unwrap_or_default();
        let has_same = change.before == change.after;
        let side = |shown: &str, formula: String| {
            let shown = if has_same { "" } else { shown };
            let formula = Some(formula).filter(|text| text.starts_with('='));
            if shown.is_empty() && formula.is_none() {
                return None;
            }
            let cut = shown.char_indices().nth(SHOWN).map(|(at, _)| at);
            let shown = match cut {
                Some(at) => format!("{}…", &shown[..at]),
                None => shown.to_owned(),
            };
            let lines = shown.lines().map(|line| div().child(line.to_owned()));
            let text = div().flex().flex_col().children(lines);
            let text = text.children(formula.map(|formula| {
                let small = div().text_size(metrics::text_caption(cx));
                small.child(formula)
            }));
            Some(text.into_any_element())
        };
        let (before, after) = (side(&change.before, was), side(&change.after, is));
        let spot = change.spot.clone();
        let card = change_card(("review-row", index), title, before, after, p, cx)
            .w_full()
            .cursor_pointer()
            .hover(|card| card.bg(p.hover))
            .focus_visible(|card| card.border_color(p.accent))
            .when(review.current == Some(index), |card| {
                card.border_color(p.accent)
            })
            .role(Role::Button)
            .aria_label(format!("{place} {about}"))
            .on_click(cx.listener(move |view, _, window, cx| {
                if let Some(review) = &mut view.review {
                    review.current = Some(index);
                }
                view.go_to_spot(&spot, window, cx);
                cx.notify();
            }));
        FocusRow::new(("review-focus", index), card, &review.scroll)
            .tab_stop()
            .into_any_element()
    }

    /// Where a change is, and what it is about.
    fn words_of_change(&self, change: &Change) -> (SharedString, SharedString) {
        let sheet = |file: &str| {
            let mut tabs = self.book.doc().tabs.iter();
            let tab = tabs.find(|tab| tab.file == file);
            tab.map_or(SharedString::default(), |tab| tab.name.clone().into())
        };
        let is_cell = matches!(change.part, Changed::Cell | Changed::Result);
        let place = match &change.spot {
            Spot::Sheet(file) | Spot::Text(file, ..) => sheet(file),
            Spot::Cells(name, cells) if is_cell => {
                format!("{name} {}", cell_name(cells.row, cells.column)).into()
            }
            Spot::Cells(name, _) => name.to_string().into(),
        };
        let came = |key: [&'static str; 3]| {
            tr(match (change.before.is_empty(), change.after.is_empty()) {
                (true, false) => key[0],
                (false, true) => key[1],
                _ => key[2],
            })
        };
        let counted = |key: [&'static str; 2], count: u32| {
            let key = if change.before.is_empty() {
                key[0]
            } else {
                key[1]
            };
            tr_count(key, count as usize)
        };
        let of_column = |word: SharedString| match change.about.is_empty() {
            true => word,
            false => format!("{} · {word}", change.about).into(),
        };
        let about = match change.part {
            Changed::Cell | Changed::Result => change.about.clone().into(),
            Changed::Sheet => came([
                "review-sheet-new",
                "review-sheet-gone",
                "review-sheet-named",
            ]),
            Changed::Section => came(["review-new", "review-gone", "review-named"]),
            Changed::Place => tr("review-moved"),
            Changed::Rows(count) => counted(["review-rows-new", "review-rows-gone"], count),
            Changed::Columns(count) => {
                counted(["review-columns-new", "review-columns-gone"], count)
            }
            Changed::Column => tr("review-column-named"),
            Changed::Formula => of_column(tr("review-formula")),
            Changed::Question => of_column(tr("review-question")),
            Changed::Name => tr("review-name"),
            Changed::Check => tr("review-check"),
            Changed::Text => tr("review-text"),
            Changed::Look => tr("review-look"),
            Changed::Records => tr("review-records"),
            Changed::More(_) => SharedString::default(),
        };
        (place, about)
    }
}
