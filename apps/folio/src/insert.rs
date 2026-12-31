//! What Insert writes in the text: a field, a date, a symbol or a checkbox.
use chrono::NaiveDate;
use folio_format::{
    LengthUnit,
    commands::{CHECKBOX, insert_checkboxes},
};
use gpui_kit::{Context, Focusable as _, SharedString, Window};
use shell::picker::fuzzy_score;

use crate::{
    commands::Command,
    fields::text_for,
    l10n::{key, tr},
    workspace::{Overlay, PickerKind, Workspace},
};

/// Text to write at the caret, as the picker lists it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Insert {
    pub label: SharedString,
    pub hint: Option<SharedString>,
    pub text: SharedString,
}

impl Insert {
    /// How well a query in lower case fits, the lower the better.
    pub fn score(&self, query: &str) -> Option<usize> {
        fuzzy_score(query, &self.label.to_lowercase()).or_else(|| {
            let hint = self.hint.as_ref()?.to_lowercase();
            fuzzy_score(query, &hint).map(|score| score + 100)
        })
    }

    /// A value or a table of a sheet, by the name that a document gives it.
    pub fn source(source: &str, hint: Option<SharedString>) -> Self {
        Self {
            label: source.to_owned().into(),
            hint,
            text: source.to_owned().into(),
        }
    }

    fn symbol(symbol: &str, name: &str) -> Self {
        Self {
            label: name.to_owned().into(),
            hint: None,
            text: symbol.to_owned().into(),
        }
    }
}

const SYMBOLS: &[(&str, &str)] = &[
    ("§", key("symbol-section")),
    ("¶", key("symbol-paragraph")),
    ("©", key("symbol-copyright")),
    ("®", key("symbol-registered")),
    ("™", key("symbol-trademark")),
    ("€", key("symbol-euro")),
    ("£", key("symbol-pound")),
    ("¥", key("symbol-yen")),
    ("¢", key("symbol-cent")),
    ("–", key("symbol-en-dash")),
    ("—", key("symbol-em-dash")),
    ("…", key("symbol-ellipsis")),
    ("•", key("symbol-bullet")),
    ("·", key("symbol-middle-dot")),
    ("°", key("symbol-degree")),
    ("º", key("symbol-ordinal-o")),
    ("ª", key("symbol-ordinal-a")),
    ("№", key("symbol-numero")),
    ("±", key("symbol-plus-minus")),
    ("×", key("symbol-times")),
    ("÷", key("symbol-divided")),
    ("≈", key("symbol-about")),
    ("≠", key("symbol-not-equal")),
    ("≤", key("symbol-at-most")),
    ("≥", key("symbol-at-least")),
    ("½", key("symbol-half")),
    ("¼", key("symbol-quarter")),
    ("¾", key("symbol-three-quarters")),
    ("‰", key("symbol-per-mille")),
    ("†", key("symbol-dagger")),
    ("‡", key("symbol-double-dagger")),
    ("→", key("symbol-arrow-right")),
    ("←", key("symbol-arrow-left")),
    ("✓", key("symbol-check")),
    ("“", key("symbol-quote-open")),
    ("”", key("symbol-quote-close")),
    ("«", key("symbol-guillemet-open")),
    ("»", key("symbol-guillemet-close")),
    ("µ", key("symbol-micro")),
];

/// The symbol whose Unicode code is searched for, such as 00A7 or U+00A7.
pub(crate) fn typed_symbol(query: &str) -> Option<Insert> {
    let code = query.trim().trim_start_matches("u+");
    let symbol = (4..=6)
        .contains(&code.len())
        .then(|| u32::from_str_radix(code, 16).ok().and_then(char::from_u32))
        .flatten()
        // The signs of a keyboard are typed, and some of them are formatting.
        .filter(|symbol| !symbol.is_ascii() && !symbol.is_control() && !symbol.is_whitespace())?;
    let name = format!("U+{}", code.to_uppercase());
    Some(Insert::symbol(&symbol.to_string(), &name))
}

/// A day as it is written, first in the way that goes with the paper.
fn written_dates(day: NaiveDate, unit: LengthUnit) -> Vec<String> {
    let mut forms = ["%-d %B %Y", "%B %-d, %Y", "%A, %-d %B %Y", "%A, %B %-d, %Y"];
    let mut short = ["%d/%m/%Y", "%m/%d/%Y"];
    if unit == LengthUnit::Inches {
        forms = [forms[1], forms[0], forms[3], forms[2]];
        short.reverse();
    }
    let forms = forms.into_iter().chain(short).chain(["%Y-%m-%d"]);
    forms.map(|form| day.format(form).to_string()).collect()
}

impl Workspace {
    pub(crate) fn open_insert(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if command == Command::InsertSymbol {
            let symbols = SYMBOLS.iter();
            let symbols = symbols.map(|(symbol, name)| Insert::symbol(symbol, &tr(name)));
            return self.open_inserts(PickerKind::Symbols, symbols.collect(), window, cx);
        }
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let (kind, inserts) = match command {
            Command::InsertCheckbox => return self.insert_checkbox(window, cx),
            Command::InsertField => {
                let values = tab.read(cx).field_values(cx);
                let fields = self.fields_to_insert(tab.entity_id(), cx).into_iter();
                let fields = fields.map(|(name, value)| Insert {
                    text: text_for(&name, values.get(&name)).into(),
                    label: name.into(),
                    hint: Some(value.map_or_else(|| tr("fields-empty"), Into::into)),
                });
                (PickerKind::Fields, fields.collect())
            }
            Command::InsertFromSheet => {
                let sources = self.sources_to_insert(window, cx);
                if sources.is_empty() {
                    self.status = Some(tr("no-sheets-to-insert"));
                    return cx.notify();
                }
                (PickerKind::Sheets, sources)
            }
            Command::InsertRepeat => {
                let tables = self.tables_to_repeat(window, cx);
                if tables.is_empty() {
                    self.status = Some(tr("no-tables-to-repeat"));
                    return cx.notify();
                }
                (PickerKind::Records, tables)
            }
            _ => {
                let today = chrono::Local::now().date_naive();
                let unit = tab.read(cx).field_values(cx).length_unit();
                let dates = written_dates(today, unit).into_iter().map(|date| Insert {
                    label: date.clone().into(),
                    hint: None,
                    text: date.into(),
                });
                (PickerKind::Dates, dates.collect())
            }
        };
        self.open_inserts(kind, inserts, window, cx);
    }

    fn open_inserts(
        &mut self,
        kind: PickerKind,
        inserts: Vec<Insert>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_picker(kind, window, cx);
        if let Some(Overlay::Picker(picker)) = &mut self.overlay {
            picker.inserts = inserts;
        }
    }

    /// Write at the caret of the document, or of its open footnote, or in a sheet.
    pub(crate) fn insert_text(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.active_sheet().is_some()
            && let Some(view) = self.active_view()
        {
            view.update(cx, |view, cx| view.insert_text(text, window, cx));
            return;
        }
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let editor = tab.read(cx).text_target().1.clone();
        editor.update(cx, |editor, cx| {
            editor.insert(text, window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
    }

    fn insert_checkbox(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let view = tab.read(cx);
        let selections = view.format_selections(cx);
        if selections.iter().all(|one| one.anchor == one.head) {
            self.insert_text(CHECKBOX, window, cx);
        } else {
            let change = insert_checkboxes(view.text_target().0, &selections);
            tab.update(cx, |view, cx| view.apply_format_change(change, window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_written_first_as_the_paper_suggests() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        assert_eq!(
            written_dates(day, LengthUnit::Centimeters),
            [
                "3 December 2026",
                "December 3, 2026",
                "Thursday, 3 December 2026",
                "Thursday, December 3, 2026",
                "03/12/2026",
                "12/03/2026",
                "2026-12-03"
            ]
        );
        assert_eq!(
            written_dates(day, LengthUnit::Inches)[0],
            "December 3, 2026"
        );
        assert_eq!(written_dates(day, LengthUnit::Inches)[4], "12/03/2026");
    }

    #[test]
    fn a_symbol_is_found_by_its_code() {
        let text = |query| typed_symbol(query).map(|symbol| symbol.text.to_string());
        assert_eq!(text("00a7").as_deref(), Some("§"));
        assert_eq!(text("u+2117").as_deref(), Some("℗"));
        for other in ["005b", "000a", "00a0", "a7", "d800", "euro", "section"] {
            assert_eq!(text(other), None, "{other}");
        }
    }
}
