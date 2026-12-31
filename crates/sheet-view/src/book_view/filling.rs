//! Filling cells from those beside them: another way after the pointer did it, a series with its
//! own step, and from an example.
use fluent_bundle::FluentArgs;
use gpui_kit::{component::menu::PopupMenuItem, prelude::*, *};
use sheet_core::{By, Filling, Id, Series};
use sheet_format::{Attribute, Cells, Input};
use shell::{
    icons::regular,
    metrics,
    palette::Palette,
    widgets::{button, icon},
};

use super::{BookView, Question};
use crate::{
    l10n::{tr, tr_args},
    typed::{self, Habits},
};

/// What the pointer filled last, until something else is changed.
pub(super) struct LastFill {
    /// Of the book after it.
    state: u64,
    id: Id,
    from: Cells,
    to: Cells,
    how: Filling,
}

impl BookView {
    pub(crate) fn fill(
        &mut self,
        id: Id,
        from: Cells,
        to: Cells,
        how: Filling,
        cx: &mut Context<Self>,
    ) {
        let filled = self.edit("step-fill", cx, |book| book.fill(id, from, to, how));
        self.select_cells(id, to, cx);
        self.last_fill = filled.map(|()| LastFill {
            state: self.book.state(),
            id,
            from,
            to,
            how,
        });
    }

    fn just_filled(&self) -> Option<&LastFill> {
        let last = self.last_fill.as_ref();
        last.filter(|last| last.state == self.book.state() && self.typing.is_none())
    }

    /// A small button at the end of what was just filled, to fill it another way.
    pub(super) fn fill_button(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let last = self.just_filled()?;
        let at = self.place_after((last.id, last.to), 3.)?;
        let size = metrics::control_mini();
        let options = button("fill-options", p, cx)
            .size(size)
            .p(px(0.))
            .child(icon(regular::ARROW_DOWN, metrics::ICON, p.ink))
            .tooltip(tr("fill-options"))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_fill_options(at + point(Pixels::ZERO, size + px(4.)), window, cx);
            }));
        let content = shell::interaction::floating_surface(p)
            .occlude()
            .child(options);
        let content = anchored().position(at).child(content);
        Some(content.into_any_element())
    }

    fn open_fill_options(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.just_filled() else {
            return;
        };
        let (id, from, to, now) = (last.id, last.from, last.to, last.how);
        let look = self.book.look(id, from.row, from.column);
        let format = look.get(Attribute::Format);
        let is_date = from.is_single() && format.is_some_and(sheet_format::is_date_format);
        let by = |by| {
            Filling::Series(Series {
                by,
                step: 1.,
                until: None,
            })
        };
        let mut ways = vec![
            ("fill-copy", Filling::Copy),
            ("fill-go-on", Filling::GoOn),
            ("fill-looks", Filling::Looks),
            ("fill-contents", Filling::Contents),
        ];
        if is_date {
            ways.extend([
                ("fill-workdays", by(By::Workdays)),
                ("fill-months", by(By::Months)),
                ("fill-years", by(By::Years)),
            ]);
        }
        let view = cx.weak_entity();
        self.open_popup(at, window, cx, move |menu, _, _| {
            ways.into_iter().fold(menu, |menu, (label, how)| {
                let view = view.clone();
                let item = PopupMenuItem::new(tr(label)).checked(how == now);
                menu.item(item.on_click(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.undo(false, window, cx);
                        view.fill(id, from, to, how, cx);
                    });
                }))
            })
        });
    }

    /// Asks for the step of a series, which goes along the longer side of what is selected.
    pub(super) fn ask_series(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const WAYS: [(By, &str); 5] = [
            (By::Add, "series-add"),
            (By::Multiply, "series-multiply"),
            (By::Workdays, "series-workdays"),
            (By::Months, "series-months"),
            (By::Years, "series-years"),
        ];
        let Some((id, cells)) = self.range() else {
            return;
        };
        let fields = vec![
            Question::line("series-step", "1", "series-step-example"),
            Question::line("series-until", "", "series-until-example"),
            Question::one("series-by", WAYS.map(|(_, label)| tr(label)).into(), 0),
            Question::one(
                "series-goes",
                vec![tr("series-down"), tr("series-across")],
                usize::from(cells.columns() > cells.rows()),
            ),
        ];
        let done =
            move |view: &mut Self, answers: Vec<String>, _: &mut _, cx: &mut Context<Self>| {
                let habits = Habits::of(&view.book);
                let number = |text: &str| match typed::read(text, habits) {
                    Input::Number(number, _) => Some(number),
                    _ => None,
                };
                let until = match answers[1].is_empty() {
                    true => Some(None),
                    false => number(&answers[1]).map(Some),
                };
                let Some((step, until)) = number(&answers[0]).zip(until) else {
                    view.notice = Some(tr("series-needs-numbers"));
                    cx.notify();
                    return false;
                };
                let by = WAYS[answers[2].parse().unwrap_or(0)].0;
                let series = Series { by, step, until };
                let down = answers[3] == "0";
                let to = view.edit("step-fill", cx, |book| {
                    book.fill_series(id, cells, down, series)
                });
                if let Some(to) = to {
                    view.select_cells(id, to, cx);
                }
                to.is_some()
            };
        let about = tr("series-about");
        self.ask(tr("fill-series"), about, fields, window, cx, done);
    }

    /// Fills the empty cells of the column in the way of those that are written.
    pub(super) fn fill_from_example(&mut self, cx: &mut Context<Self>) {
        let (Some((_, _, column)), Some((id, cells, _))) = (self.active(), self.rows_here()) else {
            return;
        };
        let filled = self.edit("step-fill", cx, |book| {
            book.fill_from_example(id, cells, column)
        });
        if let Some(count) = filled {
            let mut args = FluentArgs::new();
            args.set("count", count);
            self.notice = Some(tr_args("example-filled", &args));
        }
    }
}
