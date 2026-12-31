//! What the cells show.

use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use folio_format::{DateWords, NumberFormat};
use ironcalc_base::{
    colors::get_number_format_color,
    formatter::format::{Mark, format_number, format_text},
    locale::{Locale, get_default_locale},
    types::{Cell, DateSystem},
};
use sheet_format::{Attribute, Emphasis, Input, Kind, Look, Marked, ONLY_MARKS, typed_text};

use crate::{
    book::{Book, has_words, is_error},
    doc::Id,
    look::GENERAL,
};

/// A cell as it is drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub text: String,
    /// Where the text gives way to the width of the cell, by byte.
    pub marks: Vec<(usize, Mark)>,
    /// The color that the number format asks for, as in `[Red]`.
    pub color: Option<String>,
    pub kind: ShownKind,
    /// Number of its style, the same for cells with the same look.
    pub style: i32,
    /// What its value adds to its look.
    pub by_value: Option<Arc<Look>>,
    /// Which of its words stand out.
    pub marked: Option<Arc<Marked>>,
    /// It is a box, ticked or not, and its text only says which.
    pub is_ticked: Option<bool>,
}

impl Shown {
    /// In order, which of its words stand out.
    pub fn runs(&self) -> &[(Range<usize>, Emphasis)] {
        let marked = self.marked.as_ref();
        let marked = marked.filter(|marked| marked.text() == self.text);
        marked.map_or(&[], |marked| marked.runs())
    }

    /// The same with all its words.
    pub fn words(&self) -> Vec<(&str, Emphasis)> {
        let mut words = Vec::new();
        let mut at = 0;
        for (range, emphasis) in self.runs() {
            words.push((&self.text[at..range.start], Emphasis::NONE));
            words.push((&self.text[range.clone()], *emphasis));
            at = range.end;
        }
        words.push((&self.text[at..], Emphasis::NONE));
        words.retain(|(text, _)| !text.is_empty());
        words
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShownKind {
    #[default]
    Empty,
    Text,
    Number,
    YesNo,
    Error,
}

/// The numbers and the names of a language. Beside a day a month can have another form.
fn locale(numbers: NumberFormat, has_day: bool) -> &'static Locale {
    type Known = HashMap<(NumberFormat, bool), &'static Locale>;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);
    if numbers == NumberFormat::ENGLISH {
        return get_default_locale();
    }
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    known.entry((numbers, has_day)).or_insert_with(|| {
        let mut locale = get_default_locale().clone();
        locale.numbers.symbols.group = numbers.group.into();
        locale.numbers.symbols.decimal = numbers.decimal.into();
        if numbers.words != DateWords::ENGLISH {
            let names = numbers.words.names();
            let months = if has_day {
                &names.months
            } else {
                &names.months_alone
            };
            let dates = &mut locale.dates;
            dates.months.clone_from(months);
            dates.months_short.clone_from(&names.months_short);
            dates.day_names.clone_from(&names.days);
            dates.day_names_short.clone_from(&names.days_short);
            let letters = names.months_alone.iter();
            let letters = letters.map(|name| name.chars().take(1).flat_map(char::to_uppercase));
            dates.months_letter = letters.map(Iterator::collect).collect();
        }
        // There are few of them, and they are needed as long as the app runs.
        Box::leak(Box::new(locale))
    })
}

/// A value with its number format, in a folio with these numbers.
pub fn formatted(value: &Input, format: &str, numbers: NumberFormat) -> Shown {
    // What stands between quotes is no part of the date.
    let mut parts = format.split('"').step_by(2);
    let locale = locale(numbers, parts.any(|part| part.contains(['d', 'D'])));
    let date_system = DateSystem::Excel1900;
    match value {
        Input::Empty | Input::Formula(_) => Shown::default(),
        Input::Boolean(value) => Shown {
            text: if *value { "TRUE" } else { "FALSE" }.into(),
            kind: ShownKind::YesNo,
            ..Shown::default()
        },
        Input::Error(error) => Shown {
            text: error.clone(),
            kind: ShownKind::Error,
            ..Shown::default()
        },
        Input::Number(number, _) => {
            let formatted = format_number(*number, format, locale, date_system);
            Shown {
                text: formatted
                    .error
                    .map_or(formatted.text, |_| "########".into()),
                marks: formatted.marks,
                color: formatted.color.and_then(get_number_format_color),
                kind: ShownKind::Number,
                ..Shown::default()
            }
        }
        Input::Text(_) | Input::Marked(_) => {
            let text = value.as_text().unwrap_or_default();
            let formatted = format_text(text, format);
            Shown {
                text: formatted.text,
                marks: formatted.marks,
                color: formatted.color.and_then(get_number_format_color),
                kind: ShownKind::Text,
                ..Shown::default()
            }
        }
    }
}

impl Book {
    /// How the folio writes its numbers: as it says, or else as the one who reads it is used to.
    pub fn numbers(&self) -> NumberFormat {
        let fields = &self.home.documents().fields;
        let own = fields.numbers();
        let chosen = fields.value("number_format");
        match self.usual_numbers {
            Some(usual) if chosen.is_none_or(|own| !NumberFormat::CHOICES.contains(&own)) => {
                NumberFormat {
                    words: own.words,
                    ..usual
                }
            }
            _ => own,
        }
    }

    /// Whether numbers look different now.
    pub fn set_usual_numbers(&mut self, numbers: Option<NumberFormat>) -> bool {
        let before = self.numbers();
        self.usual_numbers = numbers;
        if self.numbers() == before {
            return false;
        }
        self.seen().clear();
        self.write_as_usual();
        true
    }

    pub fn shown(&self, id: Id, row: u32, column: u32) -> Shown {
        self.shown_with(id, row, column, self.numbers())
    }

    /// The same with other numbers, for who writes them back as a file has them.
    pub fn shown_with(&self, id: Id, row: u32, column: u32, numbers: NumberFormat) -> Shown {
        let mut shown = self.shown_plain(id, row, column, numbers);
        // Where nothing says that a cell of a grid holds a yes or no, it is TRUE, as in Excel.
        if shown.kind == ShownKind::YesNo {
            let (holds, is_box) = self.kind_of_style(shown.style);
            if holds == Kind::YesNo || !self.is_free(id) {
                let is_yes = self.value(id, row, column) == Input::Boolean(true);
                shown.text = numbers.words.yes_no(is_yes).into();
                shown.is_ticked = is_box.then_some(is_yes);
            }
        }
        // A record without an answer has a box to tick too.
        if shown.kind == ShownKind::Empty
            && self.is_record(id, row)
            && row <= self.section(id).map_or(0, |section| section.size().0)
            && self
                .section(id)
                .ok()
                .and_then(|section| section.columns().get(column as usize - 1))
                .is_some_and(|column| column.look.is_box())
        {
            shown.is_ticked = Some(false);
        }
        let by_value = self.look_over(id, row, column);
        if by_value.is_none() {
            return shown;
        }
        let format = by_value
            .as_ref()
            .and_then(|look| look.get(Attribute::Format));
        match format {
            Some(format) => Shown {
                style: shown.style,
                by_value: by_value.clone(),
                ..formatted(
                    &self.value(id, row, column),
                    if format == "none" { GENERAL } else { format },
                    numbers,
                )
            },
            None => Shown { by_value, ..shown },
        }
    }

    fn shown_plain(&self, id: Id, row: u32, column: u32, numbers: NumberFormat) -> Shown {
        let sheet = self.worksheet(id);
        match sheet.cell(row as i32, column as i32) {
            // The formula of another record gave this value.
            Some(cell) if matches!(*cell, Cell::SpillCell { .. }) && self.is_record(id, row) => {
                let columns = self
                    .section(id)
                    .map_or(&[][..], |section| section.columns());
                let column = columns.get(column as usize - 1);
                let format = column.and_then(|column| self.format_of(&column.look));
                let format = format.as_deref().unwrap_or(GENERAL);
                let is_box = column.is_some_and(|column| column.look.is_box());
                let value = self.value_of(&cell);
                Shown {
                    is_ticked: match value {
                        Input::Boolean(is_yes) if is_box => Some(is_yes),
                        _ => None,
                    },
                    ..formatted(&value, format, numbers)
                }
            }
            Some(cell) => self.show_cell(&cell, numbers),
            None => Shown {
                style: sheet.get_style(row as i32, column as i32),
                ..Shown::default()
            },
        }
    }

    /// The number format of a column, or the usual one of what it holds.
    pub(crate) fn format_of(&self, look: &Look) -> Option<String> {
        let own = look.get(Attribute::Format).map(str::to_owned);
        own.or_else(|| self.usual().format(look.kind()))
    }

    fn is_free(&self, id: Id) -> bool {
        self.section(id)
            .is_ok_and(|section| section.grid().is_some())
    }

    fn is_record(&self, id: Id, row: u32) -> bool {
        row > 1
            && self
                .section(id)
                .is_ok_and(|section| section.table().is_some())
    }

    pub(crate) fn show_cell(&self, cell: &Cell, numbers: NumberFormat) -> Shown {
        let style = cell.get_style();
        let format = self.number_format(style);
        let format = format.as_deref().unwrap_or(GENERAL);
        // With the numbers of files go their dates, which nobody reads in another order.
        let of_files = (numbers != self.numbers())
            .then(|| self.usual_format(style))
            .flatten();
        let format = of_files.as_deref().unwrap_or(format);
        let shown = formatted(&self.value_of(cell), format, numbers);
        // A format can put other words around them.
        let marked = self.marked(cell);
        let marked = marked.filter(|marked| marked.text() == shown.text);
        Shown {
            style,
            marked: marked.cloned(),
            ..shown
        }
    }

    pub fn shown_text(&self, id: Id, row: u32, column: u32) -> String {
        self.shown(id, row, column).text
    }

    /// The value of a cell, without its format.
    pub fn value(&self, id: Id, row: u32, column: u32) -> Input {
        let cell = self.worksheet(id).cell(row as i32, column as i32);
        cell.map_or(Input::Empty, |cell| self.value_of(&cell))
    }

    /// The look of a style that a cell shows.
    pub fn look_of_style(&self, style: i32) -> Look {
        self.look_at(style)
    }

    /// What a person types again to change a cell: numbers with all their
    /// digits, dates and percentages as they are read.
    pub fn text_to_edit(&self, id: Id, row: u32, column: u32) -> String {
        let input = self.input(id, row, column);
        // Those that no button takes away are seen in the text.
        let look = self.look_at(self.worksheet(id).get_style(row as i32, column as i32));
        let around = match has_words(&input) {
            true => look.marks() & ONLY_MARKS,
            false => Emphasis::NONE,
        };
        if let Input::Number(number, Some(format)) = &input
            && format.contains('%')
        {
            let percent = format!("{:.10}", number * 100.0);
            let percent = percent.trim_end_matches('0').trim_end_matches('.');
            return around.around(&format!("{percent}%"));
        }
        if let Input::Text(text) = &input {
            let is_table = self
                .section(id)
                .is_ok_and(|section| section.table().is_some());
            let text = match is_table || around.has(Emphasis::CODE) {
                true => text.clone(),
                false => input.write(),
            };
            return typed_text(&text, around);
        }
        if matches!(input, Input::Boolean(_)) && (!self.is_free(id) || look.kind() == Kind::YesNo) {
            return around.around(&self.shown_text(id, row, column));
        }
        match &input {
            Input::Formula(_) => input.write(),
            Input::Marked(marked) => marked.write_within(around),
            _ => around.around(&input.write()),
        }
    }

    /// The message of an error in a cell, from the engine.
    pub fn error_message(&self, id: Id, row: u32, column: u32) -> Option<String> {
        use ironcalc_base::types::FormulaValue;
        let cell = self.worksheet(id).cell(row as i32, column as i32)?;
        is_error(&cell)?;
        match &*cell {
            Cell::CellFormula {
                v: FormulaValue::Error { d, .. },
                ..
            }
            | Cell::ArrayFormula {
                v: FormulaValue::Error { d, .. },
                ..
            } => Some(d.m.clone()).filter(|message| !message.is_empty()),
            _ => None,
        }
    }

    /// What a cell holds: what it is for, or else what the format of its number says.
    pub fn kind(&self, id: Id, row: u32, column: u32) -> Kind {
        let look = self.look(id, row, column);
        match (look.kind(), look.get(Attribute::Format)) {
            (Kind::Text, Some(format)) => Kind::of_format(format),
            (kind, _) => kind,
        }
    }

    /// Whether a value of a table fits its column, or one of a grid what its cell is for.
    pub fn fits(&self, id: Id, row: u32, column: u32) -> bool {
        let Ok(section) = self.section(id) else {
            return true;
        };
        if section.grid().is_some() {
            return self.fits_cell(id, row, column);
        }
        if section.table().is_none() || row == 1 {
            return true;
        }
        let Some(of) = section.columns().get(column as usize - 1) else {
            return true;
        };
        let value = self.value(id, row, column);
        if matches!(value, Input::Error(_)) {
            return true;
        }
        if of.is_calculated() {
            return true;
        }
        of.typed().fits(&value) && self.is_choice(id, row, column, &value)
    }

    /// The same for a cell of a grid.
    pub(crate) fn fits_cell(&self, id: Id, row: u32, column: u32) -> bool {
        let sheet = self.worksheet(id);
        let Some(cell) = sheet.cell(row as i32, column as i32) else {
            return true;
        };
        let holds = self.kind_of_style(cell.get_style()).0;
        if holds == Kind::Text || cell.has_formula() || matches!(*cell, Cell::SpillCell { .. }) {
            return true;
        }
        let fits = |value: &Input| match (holds, value) {
            (_, Input::Empty | Input::Error(_)) => true,
            (Kind::YesNo, value) => matches!(value, Input::Boolean(_)),
            (kind, Input::Number(..)) => {
                let format = self.number_format(cell.get_style());
                !format.is_some_and(|format| kind.is_other(&format))
            }
            _ => false,
        };
        let value = self.value_of(&cell);
        if fits(&value) {
            return true;
        }
        // Above the values of a whole column there can be its heading.
        let mut lines = sheet.cols.iter();
        let is_whole = lines.any(|line| {
            (line.min..=line.max).contains(&(column as i32))
                && line
                    .style
                    .is_some_and(|style| self.kind_of_style(style).0 == holds)
        });
        is_whole
            && value.as_text().is_some()
            && (1..row).all(|above| {
                let value = self.value(id, above, column);
                value == Input::Empty || value.as_text().is_some()
            })
    }

    /// Whether a value is in the list of its cell, if it has one.
    pub(crate) fn is_choice(&self, id: Id, row: u32, column: u32, value: &Input) -> bool {
        if *value == Input::Empty {
            return true;
        }
        self.choices(id, row, column)
            .is_none_or(|choices| is_among(value, &choices))
    }

    /// The records whose value does not fit a column of a table.
    pub(crate) fn misfits(&self, id: Id, column: u32) -> Vec<u32> {
        let Some((section, of)) = self.section(id).ok().and_then(|section| {
            let of = section.columns().get(column as usize - 1)?;
            Some((section, of))
        }) else {
            return Vec::new();
        };
        let typed = of.typed();
        // Names of records that are not there are said apart.
        let choices = match self.related(id, column) {
            Some(_) => None,
            None => self.choices(id, 2, column),
        };
        // The same few words, in a long list.
        let mut known: HashMap<String, bool> = HashMap::new();
        let mut fits = |row: u32| {
            let value = self.value(id, row, column);
            if matches!(value, Input::Error(_) | Input::Empty) {
                return true;
            }
            let Some(choices) = &choices else {
                return typed.fits(&value);
            };
            match &value {
                Input::Text(text) => match known.get(text) {
                    Some(fits) => *fits,
                    None => {
                        let fits = typed.fits(&value) && is_among(&value, choices);
                        known.insert(text.clone(), fits);
                        fits
                    }
                },
                _ => typed.fits(&value) && is_among(&value, choices),
            }
        };
        let rows = 2..=section.size().0;
        rows.filter(|row| !fits(*row)).collect()
    }

    /// How the text of a column stands when nothing says it.
    pub fn is_right(look: &Look, kind: ShownKind) -> bool {
        match look.get(Attribute::Align) {
            Some("right") => true,
            Some(_) => false,
            None => kind == ShownKind::Number,
        }
    }
}

fn is_among(value: &Input, choices: &[String]) -> bool {
    let text = match value {
        Input::Text(text) => text,
        value => &value.write(),
    };
    choices.iter().any(|choice| {
        choice.eq_ignore_ascii_case(text)
            || matches!((Input::parse(choice), value), (Input::Number(a, _), Input::Number(b, _)) if a == *b)
    })
}
