//! The names of the cells and formulas of the book: one is given, changed or taken away.
use fluent_bundle::FluentArgs;
use gpui_kit::{prelude::*, *};
use sheet_core::Id;
use shell::{
    icons::regular,
    metrics,
    palette::Palette,
    scrollbar::{FocusRow, PanelList},
    widgets::{button, icon},
};

use super::{BookView, Question};
use crate::l10n::{tr, tr_args};

/// A name with the grid that it belongs to and what it stands for.
#[derive(Clone)]
struct Named {
    id: Id,
    name: String,
    stands_for: String,
}

impl BookView {
    /// Every name of the book, in the order of its grids.
    fn all_names(&self) -> Vec<Named> {
        let sections = self.book.doc().sections().map(|section| section.id);
        let names = sections.flat_map(|id| {
            let names = self.book.names(id).into_iter();
            names.map(move |(name, stands_for)| Named {
                id,
                name,
                stands_for,
            })
        });
        names.collect()
    }

    pub(crate) fn names_panel(&mut self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let names = self.all_names();
        if names.is_empty() {
            return shell::comments::empty(tr("names-none"), p);
        }
        let mut list = div().id("names-list").py(metrics::S4);
        for (index, named) in names.into_iter().enumerate() {
            let section = self.book.section(named.id);
            let section = section.map_or_else(|_| String::new(), |section| section.name.clone());
            let about = format!("{section} · {}", named.stands_for);
            let tool = |key: &'static str, glyph, label| {
                button((key, index), p, cx)
                    .size(metrics::control_mini())
                    .p(px(0.))
                    .child(icon(glyph, metrics::ICON, p.muted))
                    .tooltip(tr(label))
            };
            let (change, delete) = (named.clone(), named.clone());
            let row = div()
                .id(("name", index))
                .mx(metrics::S4)
                .px(metrics::S8)
                .py(metrics::S6)
                .rounded(metrics::RADIUS)
                .flex()
                .items_center()
                .gap(metrics::S4)
                .cursor_pointer()
                .hover(|row| row.bg(p.hover))
                .focus_visible(|row| row.bg(p.hover))
                .role(Role::Button)
                .aria_label(format!("{}: {about}", named.name))
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(named.name.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(metrics::text_small(cx))
                                .text_color(p.muted)
                                .child(about),
                        ),
                )
                .child(
                    tool("name-change", regular::EDIT, "name-change").on_click(cx.listener(
                        move |view, _, window, cx| {
                            cx.stop_propagation();
                            view.change_name(change.clone(), window, cx);
                        },
                    )),
                )
                .child(
                    tool("name-delete", regular::DELETE, "name-delete").on_click(cx.listener(
                        move |view, _, _, cx| {
                            cx.stop_propagation();
                            let Named { id, name, .. } = &delete;
                            view.edit("step-name", cx, |book| book.set_name(*id, name, ""));
                        },
                    )),
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    // A formula has no place of its own.
                    match view.name_cells(named.id, &named.name) {
                        Some((id, cells)) => view.go_to(id, cells, window, cx),
                        None => view.change_name(named.clone(), window, cx),
                    }
                }));
            list = list
                .child(FocusRow::new(("name-focus", index), row, &self.names_scroll).tab_stop());
        }
        PanelList::new("names", list)
            .tracked(&self.names_scroll)
            .into_any_element()
    }

    /// Asks how a name is written and what it stands for.
    fn change_name(&mut self, named: Named, window: &mut Window, cx: &mut Context<Self>) {
        let Named {
            id,
            name,
            stands_for,
        } = named;
        let fields = vec![
            Question::line("name", name.clone(), "name-example"),
            Question::line("name-stands-for", stands_for, "name-stands-for-example"),
        ];
        let done =
            move |view: &mut Self, answers: Vec<String>, _: &mut _, cx: &mut Context<Self>| {
                let (new, stands_for) = (&answers[0], &answers[1]);
                if stands_for.trim().trim_start_matches('=').trim().is_empty() {
                    view.notice = Some(tr("name-needs-cells"));
                    cx.notify();
                    return false;
                }
                let changed = view.edit("step-name", cx, |book| {
                    if *new != name {
                        book.rename_name(id, &name, new)?;
                    }
                    book.set_name(id, new, stands_for)
                });
                changed.is_some()
            };
        self.ask(
            tr("name-change"),
            tr("name-change-about"),
            fields,
            window,
            cx,
            done,
        );
    }

    /// Asks for the name of the cells that are selected.
    pub(super) fn ask_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let old = self
            .book
            .names(id)
            .into_iter()
            .find(|(name, _)| self.name_cells(id, name) == Some((id, cells)));
        let old = old.map(|(name, _)| name);
        let field = Question::line("name", old.clone().unwrap_or_default(), "name-example");
        let mut args = FluentArgs::new();
        args.set("cells", cells.to_string());
        let about = tr_args(
            if old.is_some() {
                "name-about-old"
            } else {
                "name-about"
            },
            &args,
        );
        self.ask(
            tr("name-cells"),
            about,
            vec![field],
            window,
            cx,
            move |view, answers, _, cx| {
                let name = &answers[0];
                let old = old.clone();
                view.edit_here("step-name", cx, |book| match (old, name.is_empty()) {
                    (Some(old), true) => book.set_name(id, &old, ""),
                    (None, true) => Ok(()),
                    (Some(old), false) if old != *name => book.rename_name(id, &old, name),
                    _ => book.set_name(id, name, &cells.to_string()),
                })
                .is_some()
            },
        );
    }
}
