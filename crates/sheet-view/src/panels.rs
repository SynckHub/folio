//! The panels of a sheet beside the page: what is in the book, the
//! comments, the answers, what is wrong, and what changed.
use gpui_kit::{prelude::*, *};
use sheet_core::Trouble;
use shell::{
    explorer::{TreeRow, indent, sibling_positions, tree_icon},
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    scrollbar::{FocusRow, PanelList},
    widgets::{ButtonLabel as _, button, icon},
};

use crate::{
    book_view::{BookView, Part},
    l10n::tr,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Outline,
    Comments,
    Answers,
    Checks,
    Review,
    Format,
    Report,
    Names,
}

/// What a panel shows, and the control that its header has.
pub fn panel(
    view: &Entity<BookView>,
    panel: Panel,
    width: f32,
    p: Palette,
    window: &mut Window,
    cx: &mut App,
) -> (AnyElement, Option<AnyElement>) {
    view.update(cx, |view, cx| match panel {
        Panel::Outline => (view.outline_panel(p, window, cx), None),
        Panel::Comments => {
            let body = view.comments_panel(width, p, cx);
            (body, Some(view.comment_filter(p, cx)))
        }
        Panel::Answers => (view.answers_panel(p, cx), None),
        Panel::Checks => (view.checks_panel(p, cx), None),
        Panel::Review => (view.review_panel(p, cx), None),
        Panel::Format => (view.format_panel(p, window, cx), None),
        Panel::Report => (view.report_panel(p, window, cx), None),
        Panel::Names => (view.names_panel(p, cx), None),
    })
}

impl BookView {
    /// The tabs of the book, with their sections and headings.
    fn outline_panel(&mut self, p: Palette, window: &Window, cx: &Context<Self>) -> AnyElement {
        let entries = self.outline();
        let here = self.outline_place(&entries, window, cx);
        let positions = sibling_positions(entries.iter().map(|entry| entry.depth));
        let mut list = div()
            .id("outline-list")
            .role(Role::Tree)
            .aria_label(tr("outline"))
            .px(metrics::S8)
            .py(metrics::S8);
        for (index, (entry, (position, siblings))) in entries.iter().zip(positions).enumerate() {
            let (glyph, family) = match entry.part {
                Part::Tab => (regular::DOCUMENT_TABLE, CommandFamily::Neutral),
                Part::Section(_, sort) => sort.sign(),
                Part::Text(_) => (regular::TEXT_T, CommandFamily::Neutral),
            };
            let is_tab = entry.part == Part::Tab;
            let ink = if family == CommandFamily::Neutral {
                p.muted
            } else {
                family.color(p)
            };
            let goes = entry.clone();
            let row = TreeRow {
                id: ("outline", index).into(),
                label: entry.label.clone(),
                inset: indent(entry.depth),
                depth: entry.depth,
                position,
                siblings,
                expanded: None,
                active: index == here,
                selected: false,
                focused: false,
                show_focus: false,
            }
            .render(p, cx)
            .when(is_tab && index > 0, |row| row.mt(metrics::S8))
            .child(tree_icon(glyph, ink))
            .child(
                div()
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .when(is_tab, |label| label.font_weight(FontWeight::SEMIBOLD))
                    .child(entry.label.clone()),
            );
            let row = div()
                .id(("outline-row", index))
                .rounded(metrics::RADIUS)
                .focus_visible(|row| row.bg(p.hover))
                .child(row)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.go_to_entry(&goes, window, cx);
                }));
            list = list.child(
                FocusRow::new(("outline-focus", index), row, &self.outline_scroll).tab_stop(),
            );
        }
        PanelList::new("outline", list)
            .tracked(&self.outline_scroll)
            .into_any_element()
    }

    /// What is wrong first, and then what is only good to know.
    fn checks_panel(&mut self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let findings = self.findings(cx);
        let spelling = self.spelling_rows(p, cx);
        if findings.is_empty() && spelling.is_none() {
            return shell::comments::empty(tr("checks-fine"), p);
        }
        let mut order: Vec<_> = findings.iter().enumerate().collect();
        order.sort_by_key(|(_, finding)| !finding.trouble.is_wrong());
        let mut list = div().id("checks-list").py(metrics::S4);
        let title = |name: SharedString, cx: &App| {
            div()
                .px(metrics::PANEL_PAD)
                .pt(metrics::S12)
                .pb(metrics::S4)
                .text_size(metrics::text_small(cx))
                .text_color(p.muted)
                .font_weight(FontWeight::SEMIBOLD)
                .child(name)
        };
        let mut was_wrong = None;
        for (index, finding) in order {
            let is_wrong = finding.trouble.is_wrong();
            if was_wrong.replace(is_wrong) != Some(is_wrong) {
                let name = if is_wrong {
                    tr("checks-wrong")
                } else {
                    tr("checks-notes")
                };
                list = list.child(title(name, cx));
            }
            let (glyph, color) = if is_wrong {
                (regular::WARNING, CommandFamily::Red.color(p))
            } else {
                (regular::EYE, p.muted)
            };
            let place = finding.place;
            let tab = finding.tab;
            // The size of a grid. A record out of count has its own cells.
            let accept = match place {
                Some((id, None)) if finding.trouble == Trouble::Miscounted => Some(
                    button(("accept-size", index), p, cx)
                        .bg(p.hover)
                        .label_text(tr("size-is-right"), cx)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.edit("step-accept-size", cx, |book| book.accept_size(id));
                        })),
                ),
                _ => None,
            };
            let row = div()
                .id(("check", index))
                .mx(metrics::S4)
                .px(metrics::S8)
                .py(metrics::S6)
                .rounded(metrics::RADIUS)
                .flex()
                .gap(metrics::S8)
                .cursor_pointer()
                .hover(|row| row.bg(p.hover))
                .focus_visible(|row| row.bg(p.hover))
                .role(Role::Button)
                .aria_label(format!("{}: {}", finding.name, finding.message))
                .child(
                    div()
                        .flex_none()
                        .pt(px(1.))
                        .child(icon(glyph, metrics::ICON, color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(finding.name.replacen('!', " ", 1)),
                        )
                        .child(
                            div()
                                .text_size(metrics::text_small(cx))
                                .text_color(p.muted)
                                .child(crate::book_view::sentence(&finding.message)),
                        )
                        .children(accept.map(|accept| div().flex().pt(metrics::S4).child(accept))),
                )
                .on_click(cx.listener(move |view, _, window, cx| match place {
                    Some((id, cells)) => {
                        let cells = cells.unwrap_or(sheet_format::Cells::cell(1, 1));
                        view.go_to(id, cells, window, cx);
                    }
                    None => view.show_tab(tab, window, cx),
                }));
            list = list
                .child(FocusRow::new(("check-focus", index), row, &self.checks_scroll).tab_stop());
        }
        if let Some((name, rows)) = spelling {
            list = list.child(title(name, cx)).children(rows);
        }
        PanelList::new("checks", list)
            .tracked(&self.checks_scroll)
            .into_any_element()
    }
}
