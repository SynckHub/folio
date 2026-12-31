//! What the row under the page says: a notice, what the selected cells add up to,
//! how far the answers are, and how many things are wrong.
use folio_format::NumberFormat;
use gpui_kit::{prelude::*, *};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{button, icon},
};

use crate::{
    answers_panel::progress,
    book_view::{BookEvent, BookView, cells_label},
    l10n::{tr, tr_args, tr_with},
};

/// A number as short as it can be read.
fn number(value: f64, numbers: NumberFormat) -> String {
    let text = format!("{:.2}", (value * 100.).round() / 100. + 0.);
    numbers.write(text.strip_suffix(".00").unwrap_or(&text))
}

/// Why the last thing could not be done, and what stands at the end of the row.
pub fn status(
    view: &Entity<BookView>,
    p: Palette,
    cx: &mut App,
) -> (Option<SharedString>, Vec<AnyElement>) {
    let controls = Palette {
        ink: p.status_ink,
        ..p
    };
    view.update(cx, |view, cx| {
        let sums = view.sums().into_iter();
        let sums = sums.map(|text| div().flex_shrink_0().child(text).into_any_element());
        let parts = sums
            .chain(view.answering(controls, cx))
            .chain(view.wrong(controls, cx));
        (view.notice.clone(), parts.collect())
    })
}

impl BookView {
    fn sums(&self) -> Vec<SharedString> {
        let Some((id, _)) = self.range() else {
            return Vec::new();
        };
        if !self.has_many() {
            return Vec::new();
        }
        let cells = self.selected_cells();
        let mut shown = Vec::new();
        if let [cells] = &cells[..] {
            let rows = cells.last_row - cells.row + 1;
            shown.push(cells_label(rows, cells.last_column - cells.column + 1));
        }
        let totals = self.book.totals(id, &cells);
        let one = |key, value: f64| tr_with(key, "value", number(value, self.book.numbers()));
        if totals.numbers > 0 {
            shown.push(one("sums-average", totals.sum / totals.numbers as f64));
            shown.push(one("sums-least", totals.least));
            shown.push(one("sums-most", totals.most));
        }
        if totals.filled > 0 {
            shown.push(one("sums-count", totals.filled as f64));
        }
        if totals.numbers > 0 {
            shown.push(one("sums-sum", totals.sum));
        }
        shown
    }

    /// How far the questions of the book are, which opens the answers.
    fn answering(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let run = self.asking.as_ref().filter(|run| run.is_going())?;
        let text = progress(run);
        let content = div()
            .flex()
            .items_center()
            .gap(metrics::S4)
            .child(icon(regular::QUESTION, metrics::ICON, p.ink))
            .child(text);
        let button = button("answering", p, cx)
            .h(metrics::control_mini())
            .child(content)
            .tooltip(tr("answers"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(BookEvent::ShowAnswers)));
        Some(button.into_any_element())
    }

    /// How many things are wrong, which opens the list of them.
    fn wrong(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let count = self.wrong_count();
        if count == 0 {
            return None;
        }
        let mut args = fluent_bundle::FluentArgs::new();
        args.set("count", count);
        let button = button("wrong", p, cx)
            .h(metrics::control_mini())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S4)
                    .child(icon(
                        regular::WARNING,
                        metrics::ICON,
                        CommandFamily::Red.color(p),
                    ))
                    .child(tr_args("wrong-count", &args)),
            )
            .tooltip(tr("checks"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(BookEvent::ShowChecks)));
        Some(button.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{NumberFormat, number};

    #[test]
    fn sums_are_short() {
        assert_eq!(number(1_234_567., NumberFormat::ENGLISH), "1,234,567");
        assert_eq!(number(-1234.5, NumberFormat::ENGLISH), "-1,234.50");
        assert_eq!(number(0.1 + 0.2, NumberFormat::ENGLISH), "0.30");
        assert_eq!(number(-0.001, NumberFormat::ENGLISH), "0");
    }
}
