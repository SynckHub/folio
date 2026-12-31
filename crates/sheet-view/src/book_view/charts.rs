//! The sections of charts on the page: new ones, and which cells they draw.
use gpui_kit::{component::menu::PopupMenuItem, *};
use sheet_core::{Book, Id};
use sheet_format::{self as format, Cells, ChartKind};
use shell::{metrics, palette::Palette, widgets::CommandIcon};

use super::BookView;
use crate::{l10n::tr, shape::Sort};

/// A new section for charts, before a block of a tab.
pub(super) fn add_charts(book: &mut Book, (tab, block): (usize, usize)) -> sheet_core::Result<Id> {
    let section = format::Section::Charts(format::Charts {
        name: tr("chart").to_string(),
        ..Default::default()
    });
    book.add_section(tab, block, section)
}

impl BookView {
    pub(super) fn is_charts(&self, id: Id) -> bool {
        self.sort_of(id) == Some(Sort::Charts)
    }

    /// The cells that a chart of what is selected draws: around one cell of a grid all that
    /// belongs together.
    pub(super) fn cells_to_draw(&self) -> Option<(Id, Cells)> {
        let (id, cells) = self.range()?;
        if !self
            .book
            .section(id)
            .is_ok_and(|section| section.has_cells())
        {
            return None;
        }
        let is_alone = self.is_one(id, cells) && self.sort_of(id) == Some(Sort::Grid);
        Some(match is_alone {
            true => (id, self.book.region(id, cells.row, cells.column)),
            false => (id, cells),
        })
    }

    /// A chart of what is selected, in a section of its own. Without a kind it is the one that
    /// shows it best.
    pub(super) fn insert_chart(
        &mut self,
        kind: Option<ChartKind>,
        block: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One cell is enough for a number.
        let from = match kind {
            Some(ChartKind::Number) => self.range(),
            _ => self.cells_to_draw(),
        };
        let from = from.filter(|(id, _)| {
            let section = self.book.section(*id);
            section.is_ok_and(|section| section.has_cells())
        });
        let Some(from) = from else {
            self.notice = Some(tr("chart-needs-cells"));
            cx.notify();
            return;
        };
        let place = (self.tab, block);
        let new = self.edit("step-insert", cx, |book| {
            let sections = book.doc().tabs[place.0].blocks.len();
            let chart = book.chart_of(place, from, &tr("report"), kind)?;
            // A report that came for it stands before it.
            let more = book.doc().tabs[place.0].blocks.len() - sections;
            let id = add_charts(book, (place.0, place.1 + more))?;
            Ok((id, book.add_thing(id, chart)?))
        });
        let Some((id, key)) = new else {
            return;
        };
        self.focus_view(window, cx);
        self.choose_things(id, vec![key], cx);
        self.pane.reveal = true;
        self.pane.added = self.block_with_caret(window, cx);
    }

    /// What one more chart of a section can draw: everything in the folio that has cells.
    pub(super) fn add_chart_menu(
        &mut self,
        id: Id,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = Palette::interface(cx);
        let sections = self.book.doc().sections().filter(|there| there.has_cells());
        let sections: Vec<_> = sections
            .filter_map(|there| {
                let sign = self.sort_of(there.id)?.sign();
                Some((there.id, SharedString::from(there.name.clone()), sign))
            })
            .collect();
        let view = cx.weak_entity();
        self.open_popup(at, window, cx, move |menu, _, _| {
            sections
                .into_iter()
                .fold(menu.max_h(px(420.)), |menu, (of, name, (glyph, family))| {
                    let view = view.clone();
                    let sign = CommandIcon::new(glyph, family, p).menu();
                    menu.item(
                        PopupMenuItem::new(name)
                            .icon(sign)
                            .on_click(move |_, window, cx| {
                                let _ =
                                    view.update(cx, |view, cx| view.add_chart(id, of, window, cx));
                            }),
                    )
                })
        });
    }

    fn add_chart(&mut self, id: Id, of: Id, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, columns) = self.book.used(of);
        let cells = Cells {
            last_row: rows.max(1),
            last_column: columns.max(1),
            ..Cells::cell(1, 1)
        };
        let Some(place) = self.book.doc().place(id) else {
            return;
        };
        let key = self.edit("step-insert", cx, |book| {
            let chart = book.chart_of(place, (of, cells), &tr("report"), None)?;
            book.add_thing(id, chart)
        });
        if let Some(key) = key {
            self.focus_view(window, cx);
            self.choose_things(id, vec![key], cx);
            self.pane.reveal = true;
        }
    }

    /// The button in the header of a section of charts.
    pub(super) fn add_chart_button(&self, id: Id, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::interface(cx);
        shell::widgets::button(("add-chart", id as usize), p, cx)
            .h(metrics::control_mini())
            .flex_shrink_0()
            .child(
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(p.accent_ink)
                    .child(tr("add-chart")),
            )
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                view.select_section(id, window, cx);
                view.add_chart_menu(id, event.position(), window, cx);
            }))
    }
}
