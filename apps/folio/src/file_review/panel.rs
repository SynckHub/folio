//! The Review panel of a file that two people changed: all that the other one did, part by part.

use fluent_bundle::FluentArgs;
use folio_merge::{Item, PartName, Side};
use gpui_kit::{
    component::{Disableable as _, ElementExt as _},
    prelude::*,
    *,
};
use shell::{
    agent::wide_button,
    changes::{change_card, decision_buttons},
    scrollbar::{FocusRow, PanelList},
    widgets::{ButtonLabel, button, primary_button},
};

use super::{FileReview, Left, Row};
use crate::{
    chrome::{CommandIcon, command_button},
    commands::Command,
    l10n::{key, tr, tr_args},
    metrics,
    palette::{CommandFamily, Palette},
    review_ui::{out_of_sight, start_of},
    workspace::Workspace,
};

/// "2 clashes · 5 changes".
fn count(left: Left) -> SharedString {
    let some = |key, count: usize| {
        let mut args = FluentArgs::new();
        args.set("count", count);
        (count > 0).then(|| tr_args(key, &args).to_string())
    };
    let clashes = some("file-review-clashes", left.clashes);
    let others = some("review-count", left.others);
    let all: Vec<_> = clashes.into_iter().chain(others).collect();
    match all.is_empty() {
        true => tr("file-review-all-decided"),
        false => all.join(" · ").into(),
    }
}

/// What kind of thing an item is about.
fn what(item: &Item) -> SharedString {
    tr(match item.case.what.as_str() {
        "cell" => key("file-review-cell"),
        "row" => key("file-review-row"),
        "column" => key("file-review-column"),
        "section" => key("file-review-section"),
        "part" => key("file-review-part"),
        "pages" => key("file-review-pages"),
        "field" => key("file-review-field"),
        "file" => key("file-review-file"),
        "comment" => key("file-review-comment"),
        "name" => key("file-review-name"),
        "slide" => key("file-review-slide"),
        "object" => key("file-review-object"),
        "order" => key("file-review-order"),
        "look" | "size" | "merge" | "rule" => key("file-review-look"),
        "link" | "choice" | "check" | "loop" | "what-if" => key("file-review-data"),
        _ => key("file-review-text"),
    })
}

/// Says that both changed something.
pub(crate) fn clash_tag(p: Palette, cx: &App) -> impl IntoElement {
    let color = CommandFamily::Orange.color(p);
    div()
        .id("review-clash")
        .flex_shrink_0()
        .px(metrics::S6)
        .rounded(metrics::RADIUS)
        .bg(color.opacity(0.14))
        .text_color(color)
        .text_size(metrics::text_caption(cx))
        .child(tr("file-review-clash"))
        .test_support()
}

fn part_row(part: &folio_merge::Part, index: usize, cx: &App) -> AnyElement {
    let name: SharedString = match part.kind {
        PartName::Folio => tr("file-review-folio"),
        _ => part.name.clone().into(),
    };
    div()
        .id(("file-review-part", index))
        .flex_shrink_0()
        .pt(metrics::S8)
        .px(metrics::S4)
        .truncate()
        .text_size(metrics::text_small(cx))
        .font_weight(FontWeight::SEMIBOLD)
        .child(name)
        .test_support()
        .into_any_element()
}

impl Workspace {
    pub(crate) fn file_review_panel(
        &self,
        review: &FileReview,
        p: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let rows = self.rows(review, cx);
        let is_empty = rows.is_empty();
        let left = self.left_in_file_review(review, cx);
        let list = rows.into_iter().enumerate().map(|(index, row)| {
            let is_current = match &row {
                Row::Item(item) => {
                    review.current.as_ref() == Some(&review.resolved.items[*item].case.id)
                }
                _ => false,
            };
            if !is_current && let Some(height) = out_of_sight(&review.scroll, index) {
                return div().h(height).flex_shrink_0().into_any_element();
            }
            match row {
                Row::Part(part) => part_row(&part, index, cx),
                Row::Item(item) => {
                    let card = self.item_card(review, item, p, cx);
                    FocusRow::new(("file-review-focus", index), card, &review.scroll)
                        .into_any_element()
                }
                Row::Text(item) => {
                    let tab = self.tabs.active().expect("its document is in front");
                    let is_current = review.current.is_none();
                    let card = self.text_card(tab, item, is_current, p, cx);
                    FocusRow::new(("file-review-focus", index), card, &review.scroll)
                        .into_any_element()
                }
                Row::Document { id, left } => self.document_row(review, id, left, p, cx),
            }
        });
        let by = review.by.as_ref().map(|by| {
            let mut args = FluentArgs::new();
            args.set("name", by.clone());
            tr_args("file-review-by", &args)
        });
        let neutral = |command: Command| {
            (command.glyph()).map(|glyph| CommandIcon::new(glyph, CommandFamily::Neutral, p))
        };
        let steps = [Command::PreviousChange, Command::NextChange].map(|command| {
            command_button(command, neutral(command), p, cx).on_click(cx.listener(
                move |workspace, _, window, cx| {
                    let forward = command == Command::NextChange;
                    workspace.move_in_file_review(forward, window, cx);
                },
            ))
        });
        let header = div()
            .px(metrics::S12)
            .py(metrics::S8)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .child(
                div()
                    .min_w(Pixels::ZERO)
                    .text_size(metrics::text_small(cx))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(by.unwrap_or_else(|| tr("file-review-changes"))),
                    )
                    .child(
                        div()
                            .id("file-review-left")
                            .text_color(p.muted)
                            .child(count(left))
                            .test_support(),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(metrics::S4)
                    .children(steps),
            );
        let all = |command: Command, accept: bool| {
            button(command.name(), p, cx)
                .label_text(command.label(), cx)
                .disabled(left.all() == 0)
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    workspace.decide_file_review(accept, true, window, cx);
                }))
        };
        let footer = div()
            .flex()
            .flex_shrink_0()
            .flex_wrap()
            .justify_end()
            .gap(metrics::S4)
            .p(metrics::S8)
            .border_t(metrics::SEPARATOR)
            .border_color(p.border)
            .child(all(Command::RejectAllChanges, false))
            .child(all(Command::AcceptAllChanges, true))
            .child(
                primary_button("file-review-finish", p, cx)
                    .label_text(tr("file-review-finish"), cx)
                    .on_click(cx.listener(|workspace, _, window, cx| {
                        workspace.finish_file_review(window, cx);
                    })),
            );
        let scroll = review.scroll.clone();
        let drawn = scroll.offset();
        let list = div()
            .id("file-review-items")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(Pixels::ZERO)
            .gap(metrics::S8)
            .px(metrics::S12)
            .pb(metrics::S12)
            .line_height(metrics::text(cx) + metrics::S6)
            .children(list)
            .when(is_empty, |list| {
                list.child(
                    div()
                        .text_size(metrics::text_small(cx))
                        .text_color(p.muted)
                        .child(tr("file-review-nothing")),
                )
            })
            // Going to a change moves the list after its cards are chosen.
            .on_prepaint(move |_, window, _| {
                if scroll.offset() != drawn {
                    window.request_animation_frame();
                }
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(Pixels::ZERO)
            .child(header)
            .child(PanelList::new("file-review-scroll", list).tracked(&review.scroll))
            .child(footer)
    }

    /// A document that is not in front, by which one goes there.
    fn document_row(
        &self,
        review: &FileReview,
        id: String,
        left: Left,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let root = review.root.clone();
        let button_id = SharedString::from(format!("file-review-document-{id}"));
        wide_button(button_id, count(left), p, cx)
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .on_click(cx.listener(move |workspace, _, window, cx| {
                workspace.go_to_document(&root, &id, false, false, window, cx);
            }))
            .into_any_element()
    }

    fn item_card(
        &self,
        review: &FileReview,
        index: usize,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let item = &review.resolved.items[index];
        let case = &item.case;
        let (root, id) = (review.root.clone(), case.id.clone());
        let is_decided = !FileReview::is_undecided(item);
        let place = match case.place.is_empty() {
            true => what(item),
            false => format!("{} · {}", case.place, what(item)).into(),
        };
        let go = wide_button(("file-review-item", index), place, p, cx)
            .px(metrics::S4)
            .on_click(cx.listener({
                let (root, id) = (root.clone(), id.clone());
                move |workspace, _, window, cx| workspace.go_to_item(&root, &id, window, cx)
            }));
        let title = div()
            .flex()
            .items_center()
            .gap(metrics::S4)
            .child(div().flex_1().min_w(Pixels::ZERO).child(go))
            .children(item.is_clash.then(|| clash_tag(p, cx)));
        // What only moved or looks different has nothing to say on both sides.
        let is_said = case.mine != case.theirs;
        let text = |said: &Option<String>| {
            let said = said.as_ref().filter(|_| is_said)?;
            let shown = match said.trim() {
                "" => tr("review-whitespace"),
                _ => {
                    let start = start_of(said);
                    let more = if start.len() < said.len() { "…" } else { "" };
                    format!("{start}{more}").into()
                }
            };
            Some(shown.into_any_element())
        };
        let (mine, theirs) = (text(&case.mine), text(&case.theirs));
        let card = change_card(("file-review-row", index), title, mine, theirs, p, cx);
        let card = card.when(review.current.as_ref() == Some(&case.id), |card| {
            card.border_color(p.accent)
        });
        if is_decided {
            let said = match case.in_result {
                Side::Theirs => key("file-review-accepted"),
                Side::Mine => key("file-review-rejected"),
            };
            return card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(metrics::S4)
                    .child(div().text_color(p.muted).child(tr(said)))
                    .child(
                        button(("file-review-undo", index), p, cx)
                            .label_text(tr("undo"), cx)
                            .h(metrics::control_small(cx))
                            .on_click(cx.listener(move |workspace, _, window, cx| {
                                let again = [(id.clone(), None)];
                                workspace.choose_in_file_review(&root, &again, window, cx);
                            })),
                    ),
            );
        }
        card.child(decision_buttons(Some(index), true, true, p, cx, {
            let workspace = cx.weak_entity();
            move |accept, window, cx| {
                let side = if *accept { Side::Theirs } else { Side::Mine };
                let choice = [(id.clone(), Some(side))];
                _ = workspace.update(cx, |workspace, cx| {
                    workspace.choose_in_file_review(&root, &choice, window, cx);
                });
            }
        }))
    }
}
