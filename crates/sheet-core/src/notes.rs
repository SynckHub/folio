//! The texts that an AI writes from sections: what each reads, who wrote it and
//! whether it is out of date.

use folio_format::NumberFormat;
use std::{collections::HashSet, fmt::Write as _, sync::Arc};

use ironcalc_base::types::Cell;
use serde_json::json;
use sheet_format::{Answer, Input, Note, hash_of};

use crate::{
    answers::{NewAnswer, State, Wanted, in_brackets, list_of, rename_in},
    book::{Book, Result, error_of},
    check::Trouble,
    doc::{Block, Id, Kind, Section},
    formula::{quote, unquote},
    look::GENERAL,
    numbers::{Known, unknown_numbers},
    saved::time_now,
    view::formatted,
};

/// Where the answer of a report is among those of its section.
pub(crate) const WHOLE: (u32, u32) = (0, 0);

/// More numbers than these are only counted.
const NAMED: usize = 5;

/// How things are with the text of a report.
#[derive(Clone, Debug, PartialEq)]
pub struct Noted<'a> {
    pub question: &'a str,
    /// Folio Text. Empty until somebody writes it.
    pub text: &'a str,
    /// The sections that it reads, in the order in which it names them.
    pub reads: Vec<Id>,
    /// Why it cannot be asked.
    pub problem: Option<String>,
    pub state: State,
    /// Who wrote it, and when. A person can have changed it since.
    pub source: Option<&'a Answer>,
}

/// A question about a section that has another name now.
pub(crate) fn rename_section_in(question: &str, old: &str, new: &str) -> String {
    let renamed = rename_in(question, old, new);
    match quote(old) {
        quoted if quoted == old => renamed,
        quoted => rename_in(&renamed, &quoted, new),
    }
}

/// Text as a report keeps it.
fn cleaned(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let start = text
        .split_inclusive('\n')
        .take_while(|line| line.trim().is_empty());
    let start = start.map(str::len).sum();
    text[start..].trim_end().into()
}

impl Book {
    /// The reports whose text an AI writes, in the order of the workbook.
    pub fn notes(&self) -> Vec<Id> {
        let notes = self.doc.sections().filter(|s| s.note().is_some());
        notes.map(|section| section.id).collect()
    }

    /// The text of a report, if it is one that an AI writes. It goes over all
    /// that the text reads, so nobody should ask for it at every frame.
    pub fn noted(&self, id: Id) -> Option<Noted<'_>> {
        let section = self.section(id).ok()?;
        let note = section.note()?;
        let (reads, wrong) = self.reads_of_note(note);
        let source = section.answers.get(&WHOLE);
        let state = match source {
            _ if note.text.is_empty() => State::ToAsk,
            None => State::ByPerson,
            Some(source) if source.confirmed || source.value != hash_of(&note.text) => {
                State::ByPerson
            }
            Some(source) if source.basis == self.basis_of_note(note, &reads) => State::Answered,
            Some(_) => State::OutOfDate,
        };
        let problem = wrong.or_else(|| {
            let circle = self.circle_of_notes(id)?;
            Some(format!("the text needs itself: {}", circle.join(" → ")))
        });
        Some(Noted {
            question: &note.question,
            text: &note.text,
            reads,
            problem,
            state,
            source,
        })
    }

    /// The sections that a question names in brackets, and what is wrong with
    /// those names.
    fn reads_of_note(&self, note: &Note) -> (Vec<Id>, Option<String>) {
        let mut reads = Vec::new();
        let mut wrong = None;
        let there = || {
            let names: Vec<&str> = self.doc.sections().map(|s| s.name.as_str()).collect();
            list_of(&names)
        };
        let names = in_brackets(&note.question);
        let has_none = names.is_empty();
        for (_, inside) in names {
            match self.doc.named(&unquote(inside)) {
                Some(section) if reads.contains(&section.id) => {}
                Some(section) => reads.push(section.id),
                None if wrong.is_some() => {}
                None => {
                    let whole = inside.split_once('!');
                    let whole = whole.filter(|(name, _)| self.doc.named(&unquote(name)).is_some());
                    wrong = Some(match whole {
                        Some(_) => format!(
                            "`[{inside}]` is a part of a section, and a text reads whole ones: make a report with `= {inside}`, and name that one"
                        ),
                        None => format!(
                            "the question reads `[{inside}]`, and there is no section called so. There are: {}",
                            there()
                        ),
                    });
                }
            }
        }
        if has_none {
            wrong = Some(format!(
                "the question reads nothing: name in brackets the sections that the text is about, such as `[Payments]`. There are: {}",
                there()
            ));
        }
        (reads, wrong)
    }

    /// The names from a text back to itself, if it needs itself.
    fn circle_of_notes(&self, id: Id) -> Option<Vec<String>> {
        let read = |id: Id| {
            let note = self.doc.section(id).and_then(Section::note);
            note.map_or_else(Vec::new, |note| self.reads_of_note(note).0)
        };
        let mut paths = vec![vec![id]];
        let mut seen = HashSet::new();
        while let Some(path) = paths.pop() {
            for next in read(*path.last()?) {
                let mut path = path.clone();
                path.push(next);
                if next == id {
                    let names = path.iter().filter_map(|id| self.doc.section(*id));
                    return Some(names.map(|section| section.name.clone()).collect());
                }
                if seen.insert(next) {
                    paths.push(path);
                }
            }
        }
        None
    }

    /// The hash of a question and of what the sections show that it reads. The
    /// names of the sections can change.
    fn basis_of_note(&self, note: &Note, reads: &[Id]) -> String {
        let mut question = note.question.clone();
        for (range, inside) in in_brackets(&note.question).into_iter().rev() {
            let section = self.doc.named(&unquote(inside));
            let place = section.and_then(|s| reads.iter().position(|id| *id == s.id));
            if let Some(place) = place {
                question.replace_range(range, &(place + 1).to_string());
            }
        }
        let read = reads.iter().filter_map(|id| self.doc.section(*id));
        let read: Vec<_> = read.map(|section| self.hash_of_seen(section)).collect();
        hash_of(&json!([question, read]).to_string())
    }

    /// The hash of what a reader sees in a section. It is kept for the state that
    /// the book is in, since several ask for it and a section can be long.
    fn hash_of_seen(&self, section: &Section) -> String {
        let Some(now) = self.settled_state() else {
            return hash_of(&self.seen_in(section));
        };
        let mut kept = self.seen();
        let hash = kept.at(now).hashes.entry(section.id);
        hash.or_insert_with(|| hash_of(&self.seen_in(section)))
            .clone()
    }

    /// The cells of a section that have something, with what they show.
    fn shown_cells(&self, section: &Section, mut see: impl FnMut(u32, u32, &Input, &str)) {
        let (rows, columns) = section.size();
        // The formula of a column gives the values of all its records, and they
        // have its format.
        let formats: Vec<Option<String>> = match section.table() {
            Some(_) => {
                let columns = section.columns().iter();
                let formats = columns.map(|column| column.typed().format());
                formats.collect()
            }
            None => Vec::new(),
        };
        for (row, column, cell) in self.worksheet(section.id).sheet_data.cells() {
            let (row, column) = (row as u32, column as u32);
            if row > rows || column > columns {
                continue;
            }
            let value = self.value_of(&cell);
            if value == Input::Empty {
                continue;
            }
            let is_spilled = row > 1 && matches!(*cell, Cell::SpillCell { .. });
            let shown = match &value {
                Input::Number(number, format) => {
                    let format = match formats.get(column as usize - 1).filter(|_| is_spilled) {
                        Some(format) => format.as_deref(),
                        None => format.as_deref(),
                    };
                    match format.filter(|format| *format != GENERAL) {
                        Some(format) => formatted(&value, format, NumberFormat::ENGLISH).text,
                        // Nobody sees the last digits of a number without a
                        // format, and they can be others each time.
                        None if number.fract() != 0.0 => format!("{number:.8e}"),
                        None => number.to_string(),
                    }
                }
                Input::Text(text) => text.clone(),
                _ => formatted(&value, GENERAL, NumberFormat::ENGLISH).text,
            };
            see(row, column, &value, &shown);
        }
        for column in 1..=columns {
            if let Some((name, total)) =
                self.column_total(section.id, column, &Default::default(), self.numbers())
            {
                see(rows + 1, column, &Input::Text(name), &total);
            }
        }
    }

    /// All that a reader sees in a section, in one text.
    fn seen_in(&self, section: &Section) -> String {
        if let Some(text) = section.words() {
            return text.into();
        }
        let mut seen = String::new();
        self.shown_cells(section, |row, column, _, shown| {
            _ = writeln!(seen, "{row} {column} {shown}");
        });
        seen
    }

    /// Whether a text is to be written. With `all`, also if it is there, but
    /// never if a person wrote it.
    pub fn wanted_note(&self, id: Id, all: bool) -> Wanted {
        let Some(noted) = self.noted(id).filter(|noted| noted.problem.is_none()) else {
            return Wanted::No;
        };
        match noted.state {
            State::ByPerson => return Wanted::No,
            State::Answered | State::NotFound if !all => return Wanted::No,
            _ => {}
        }
        match self.wait_of_note(&noted.reads) {
            Ok(waits) if waits.is_empty() => Wanted::Now,
            Ok(_) => Wanted::Later,
            Err(why) => Wanted::Blocked(why),
        }
    }

    /// The tables and texts that have to be answered before a text, because it
    /// reads them, or something that is made from them.
    pub fn before_note(&self, id: Id) -> Vec<Id> {
        let note = self.section(id).ok().and_then(Section::note);
        let reads = note.map(|note| self.reads_of_note(note).0);
        reads
            .and_then(|reads| self.wait_of_note(&reads).ok())
            .unwrap_or_default()
    }

    fn wait_of_note(&self, reads: &[Id]) -> Result<Vec<Id>> {
        let mut waits = Vec::new();
        let mut seen: HashSet<Id> = reads.iter().copied().collect();
        let mut wait = reads.to_vec();
        while let Some(read) = wait.pop() {
            let Some(section) = self.doc.section(read) else {
                continue;
            };
            if let Some(problem) = section.report().and_then(|r| r.problem.as_ref()) {
                let name = &section.name;
                return Err(format!("`{name}` has no answer: {problem}"));
            }
            let is_open = |wanted| matches!(wanted, Wanted::Now | Wanted::Later);
            let is_waited_for = match section.note() {
                Some(_) => is_open(self.wanted_note(read, false)),
                None => self.questions(read).iter().any(|question| {
                    let mut rows = 2..=section.size().0;
                    rows.any(|row| is_open(self.wanted(question, row, false)))
                }),
            };
            if is_waited_for {
                waits.push(read);
            }
            let next = match section.note() {
                Some(note) => self.reads_of_note(note).0.into_iter().collect(),
                None => self.sections_read_by(section).0,
            };
            let next = next.into_iter();
            wait.extend(next.filter(|next| seen.insert(*next)));
        }
        Ok(waits)
    }

    /// Puts a text in a report that was written in a copy of the workbook, with
    /// all that is known of it. `replace` is for one of a person.
    pub fn take_note(&mut self, id: Id, text: &str, answer: Answer, replace: bool) -> Result<()> {
        let noted = self.noted(id).ok_or("the text is not there any more")?;
        if noted.state == State::ByPerson && !replace {
            return Err("a person wrote the text meanwhile".into());
        }
        let note = self.section(id)?.note().expect("it was just there");
        if answer.basis != self.basis_of_note(note, &noted.reads) {
            return Err("what the text was made from has changed".into());
        }
        self.put_text(id, text.into(), Some(answer))
    }

    /// Empties a text, so that it is asked again.
    pub fn forget_note(&mut self, id: Id) -> Result<()> {
        self.write_words(id, String::new())?;
        self.answers_mut(id)?.remove(&WHOLE);
        Ok(())
    }

    /// Puts what an AI wrote in a report, with where it comes from.
    pub fn put_note(&mut self, id: Id, new: NewAnswer) -> Result<()> {
        // What it reads can be of the same change.
        self.settle();
        let name = quote(&self.section(id)?.name);
        let noted = self
            .noted(id)
            .ok_or_else(|| format!("`{name}` is not a report with a text that an AI writes"))?;
        if let Some(problem) = noted.problem {
            return Err(problem);
        }
        if noted.state == State::ByPerson && !new.replace {
            let what = match noted.source.is_some_and(|source| source.confirmed) {
                true => "confirmed",
                false => "wrote",
            };
            return Err(format!(
                "a person {what} the text of {name}. Leave it so, and only if the person asks for another one add `\"replace\": true`"
            ));
        }
        let text = cleaned(&new.value.unwrap_or_default());
        if text.is_empty() {
            return Err(format!(
                "{name} has no text in `to`. If what it reads does not say it, the text says that"
            ));
        }
        let note = self.section(id)?.note().expect("it was just there");
        let answer = Answer {
            value: hash_of(&text),
            by: new.by,
            at: time_now(),
            basis: self.basis_of_note(note, &self.reads_of_note(note).0),
            note: new.note,
            ..Default::default()
        };
        self.put_text(id, text, Some(answer))
    }

    /// A person says that the text is right.
    pub fn confirm_note(&mut self, id: Id, by: &str) -> Result<()> {
        let noted = self.noted(id).ok_or("it has no text that an AI writes")?;
        let answer = match (noted.state, noted.source) {
            (State::ToAsk, _) => {
                let name = quote(&self.section(id)?.name);
                return Err(format!("{name} has no text to confirm yet"));
            }
            (_, Some(source)) if source.value == hash_of(noted.text) => source.clone(),
            _ => Answer {
                value: hash_of(noted.text),
                by: by.into(),
                at: time_now(),
                ..Default::default()
            },
        };
        let text = noted.text.to_owned();
        let answer = Answer {
            confirmed: true,
            ..answer
        };
        self.put_text(id, text, Some(answer))
    }

    fn put_text(&mut self, id: Id, mut text: String, answer: Option<Answer>) -> Result<()> {
        // It has one kind of line end, and the file has its own.
        if text.contains('\r') {
            text = text.replace("\r\n", "\n").replace('\r', "\n");
        }
        let section = self.doc_mut().section_mut(id);
        let section = section.ok_or("the section is not there any more")?;
        *section.words_mut().ok_or("there is no text there")? = text;
        if let Some(answer) = answer {
            Arc::make_mut(&mut section.answers).insert(WHOLE, answer);
        }
        section.forget_text();
        Ok(())
    }

    /// A text as a person has it now.
    pub fn write_words(&mut self, id: Id, text: String) -> Result<()> {
        self.put_text(id, text, None)
    }

    /// Someone types in a text. No formula reads it, so nothing is
    /// calculated. While they go on, it is all one step.
    pub fn type_words(&mut self, label: &str, id: Id, text: &str, goes_on: bool) -> Result<()> {
        let there = self.section(id)?.words().ok_or("there is no text there")?;
        if there == text {
            return Ok(());
        }
        let place = self.doc.place(id).ok_or("it is not there")?;
        self.begin_typing(label, place, goes_on);
        self.put_text(id, text.into(), None)
    }

    /// Makes a report one with a text, or not one any more. Another question
    /// keeps the text that is there.
    pub(crate) fn set_note(&mut self, id: Id, mut new: Option<Note>) {
        let old = self.doc.section(id).and_then(Section::note).cloned();
        if old.is_none() && new.is_none() {
            return;
        }
        if old.is_none() {
            // Nothing is left of its answer.
            self.set_answer_columns(id, &Default::default());
            self.worksheet_mut(id).sheet_data = Default::default();
        }
        if let Some(new) = new.as_mut().filter(|new| new.text.is_empty()) {
            new.text = old.map_or_else(String::new, |old| old.text);
        }
        let is_there = new.is_some();
        if let Some(section) = self.doc_mut().section_mut(id) {
            if !is_there {
                section.answers = Default::default();
            }
            if let Kind::Report(report) = &mut section.kind {
                report.note = new;
                report.records = 0;
                report.problem = None;
            }
        }
        self.mark_note(id, is_there);
    }

    /// A formula that reads a text as if it had cells finds an error in it.
    pub(crate) fn mark_note(&mut self, id: Id, is_there: bool) {
        let cell = Cell::new_error(error_of("#VALUE!"), 0);
        let cells = &mut self.worksheet_mut(id).sheet_data;
        match is_there {
            true => _ = cells.set_cell(1, 1, cell),
            false => _ = cells.remove_cell(1, 1),
        }
    }

    // What is said of them -------------------------------------------------------------

    pub(crate) fn check_note(&self, section: &Section, add: &mut dyn FnMut(Trouble, String)) {
        let Some(noted) = self.noted(section.id) else {
            return;
        };
        if let Kind::Report(report) = &section.kind {
            let across = report.across.iter().map(|name| format!("across {name}"));
            let looks = report.looks.iter().map(|(name, _)| name.clone());
            for line in across.chain(report.totals.line()).chain(looks) {
                let message = format!("the line `{line}` does nothing in a text that an AI writes");
                add(Trouble::Unknown, message);
            }
        }
        if let Some(problem) = noted.problem {
            add(Trouble::Question, problem);
            return;
        }
        match noted.state {
            State::ToAsk => add(
                Trouble::Answers,
                "the text is still to write; `ask` has the question".into(),
            ),
            State::OutOfDate => add(
                Trouble::Answers,
                "the text is out of date, because the question or what it read has changed. `ask` gives it again"
                    .into(),
            ),
            State::Answered => {
                if let Some(numbers) = self.numbers_from_nowhere(section.id) {
                    add(Trouble::Answers, numbers);
                }
                if !self.keeps_sources() {
                    let message = "who wrote the text is kept only in a `.folio` file, and this is a `.fsheet`";
                    add(Trouble::Answers, message.into());
                }
            }
            State::ByPerson | State::NotFound => {}
        }
    }

    /// What there is to say of the numbers of a text that are not in what it
    /// was made from.
    pub fn numbers_from_nowhere(&self, id: Id) -> Option<String> {
        let note = self.section(id).ok()?.note()?;
        let mut known = Known::default();
        known.add_text(&note.question);
        // Most often there is no other number, and nothing to look for.
        if unknown_numbers(&note.text, &known).is_empty() {
            return None;
        }
        for read in self.reads_of_note(note).0 {
            self.add_known(read, &mut known);
        }
        let numbers = unknown_numbers(&note.text, &known);
        let (last, first) = numbers.split_last()?;
        Some(match first {
            [] => format!("`{last}` is not in what the text was made from"),
            _ if numbers.len() > NAMED => format!(
                "`{}` and {} more numbers are not in what the text was made from",
                numbers[..NAMED].join("`, `"),
                numbers.len() - NAMED
            ),
            first => format!(
                "`{}` and `{last}` are not in what the text was made from",
                first.join("`, `")
            ),
        })
    }

    fn add_known(&self, id: Id, known: &mut Known) {
        let Some(section) = self.doc.section(id) else {
            return;
        };
        known.add_text(&section.name);
        if let Some(text) = section.words() {
            known.add_text(text);
            return;
        }
        let (rows, _) = section.size();
        // How many there are is easily said.
        known.add(f64::from(rows));
        known.add(f64::from(rows.saturating_sub(1)));
        let mut totals = vec![0.; section.columns().len()];
        self.shown_cells(section, |_, column, value, shown| {
            if let Input::Number(number, _) = value {
                known.add(*number);
                if let Some(total) = totals.get_mut(column as usize - 1) {
                    *total += number;
                }
            }
            // A date, or a number in thousands, is shown otherwise.
            known.add_text(shown);
        });
        // A text can say what all of a column is together, and it is right.
        for total in totals {
            known.add(total);
        }
    }

    /// Why a section cannot be read as cells, if it is a text.
    pub(crate) fn is_text_only(&self, name: &str) -> Option<String> {
        let section = self.doc.named(name)?;
        let what = match section.kind {
            Kind::Charts(_) => "charts",
            Kind::Buttons(_) => "buttons",
            _ => "a text",
        };
        (!section.has_cells()).then(|| format!("`{name}` is {what}, and has no cells to read"))
    }

    /// The section with a text that is at a place of a tab.
    pub fn words_at(&self, tab: usize, block: usize) -> Option<Id> {
        match self.doc.tabs.get(tab)?.blocks.get(block)? {
            Block::Section(section) => section.words().map(|_| section.id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::book;

    const TEXT: &str = "::: table Payments
Client
Amount {number format=\"£#,##0\" total=sum}
Risk ? How risky is [Client]?

| Alder | 1500
| Birch | 480
:::

::: report Open by client
Amount {format=\"£#,##0\"}

select Client, sum(Amount) as Amount from Payments group by 1
:::

::: report Note
? Say who owes, from [Open by client].
:::

::: report Letter
? Write to Alder with [Note] and [Payments].
:::
";

    fn saying(text: &str) -> NewAnswer {
        NewAnswer {
            value: Some(text.into()),
            by: "Haiku".into(),
            ..Default::default()
        }
    }

    fn id(book: &Book, name: &str) -> Id {
        book.doc().named(name).unwrap().id
    }

    fn state(book: &Book, name: &str) -> State {
        book.noted(id(book, name)).unwrap().state
    }

    fn said(book: &Book, name: &str) -> Vec<String> {
        let findings = book.findings().into_iter();
        let findings = findings.filter(|finding| finding.name == name);
        findings.map(|finding| finding.message).collect()
    }

    fn answer(book: &mut Book, name: &str, new: NewAnswer) -> Result<()> {
        let id = id(book, name);
        book.change("Answer", |book| book.put_note(id, new))
    }

    fn typed(book: &mut Book, row: u32, column: u32, input: Input) {
        let payments = id(book, "Payments");
        book.change("Type", |book| book.set_input(payments, row, column, input))
            .unwrap();
    }

    #[test]
    fn a_text_is_as_good_as_what_it_read() {
        use State::*;
        let mut book = book(TEXT);
        let (note, letter) = (id(&book, "Note"), id(&book, "Letter"));
        assert_eq!(state(&book, "Note"), ToAsk);
        // First the answers in what it reads, and then the texts.
        assert_eq!(book.wanted_note(note, false), Wanted::Later);
        for row in [2, 3] {
            let payments = id(&book, "Payments");
            book.change("", |book| book.put_answer(payments, row, 3, saying("Low")))
                .unwrap();
        }
        assert_eq!(book.wanted_note(note, false), Wanted::Now);
        assert_eq!(book.wanted_note(letter, false), Wanted::Later);
        answer(
            &mut book,
            "Note",
            saying("\n\nAlder owes £1,500.\r\n\n::: x\n"),
        )
        .unwrap();
        let text = TEXT.replace("1500\n", "1500 | Low\n");
        let text = text.replace("480\n", "480 | Low\n").replace(
            "client].\n:::",
            "client].\n---\nAlder owes £1,500.\n\n\\::: x\n:::",
        );
        assert_eq!(book.text(0).unwrap(), text);
        assert_eq!(
            book.noted(note).unwrap().text,
            "Alder owes £1,500.\n\n::: x"
        );
        assert_eq!(state(&book, "Note"), Answered);
        assert_eq!(book.wanted_note(note, false), Wanted::No);
        assert_eq!(book.wanted_note(note, true), Wanted::Now);
        assert_eq!(book.wanted_note(letter, false), Wanted::Now);
        assert_eq!(said(&book, "Note"), Vec::<String>::new());

        // Its source is in the file, with the section alone.
        let files = book.files().unwrap();
        let entry = files[0].answers.of_cells.first().unwrap();
        assert_eq!((entry.section.as_str(), entry.cell), ("Note", None));
        let again = Book::open(&files);
        assert_eq!(state(&again, "Note"), Answered);

        // Other names change nothing. A number that looks the same neither.
        let open = id(&book, "Open by client");
        book.change("", |book| book.rename_section(open, "Who owes"))
            .unwrap();
        assert!(
            book.text(0)
                .unwrap()
                .contains("? Say who owes, from [Who owes].\n---\n")
        );
        assert_eq!(state(&book, "Note"), Answered);
        typed(&mut book, 2, 2, Input::Number(1500.0000015, None));
        assert_eq!(state(&book, "Note"), Answered);
        typed(&mut book, 2, 2, Input::Number(1501., None));
        assert_eq!(state(&book, "Note"), OutOfDate);
        assert!(said(&book, "Note")[0].contains("out of date"));
        book.undo();
        assert_eq!(state(&book, "Note"), Answered);

        // What a person writes stays, unless they ask for another one.
        book.type_words("Typing", note, "Alder o", false).unwrap();
        book.type_words("Typing", note, "Alder owes a lot.", true)
            .unwrap();
        assert_eq!(state(&book, "Note"), ByPerson);
        assert!(
            book.text(0)
                .unwrap()
                .contains("---\nAlder owes a lot.\n:::\n")
        );
        let error = answer(&mut book, "Note", saying("Birch.")).unwrap_err();
        assert!(error.contains("a person wrote the text of Note"), "{error}");
        let replace = NewAnswer {
            replace: true,
            ..saying("Birch.")
        };
        answer(&mut book, "Note", replace).unwrap();
        assert_eq!(state(&book, "Note"), Answered);
        book.undo();
        assert_eq!(book.noted(note).unwrap().text, "Alder owes a lot.");
        book.undo();
        assert_eq!(state(&book, "Note"), Answered);
        book.change("", |book| book.confirm_note(note, "Jo"))
            .unwrap();
        assert_eq!(state(&book, "Note"), ByPerson);
        assert_eq!(book.noted(note).unwrap().source.unwrap().by, "Haiku");
        let error = answer(&mut book, "Note", saying("Birch.")).unwrap_err();
        assert!(error.contains("a person confirmed"), "{error}");

        // Another question keeps the text, and a query has none.
        let old = book.text(0).unwrap();
        book.change("", |book| {
            book.set_question(note, "? Who pays, from [Payments]?")
        })
        .unwrap();
        assert!(book.noted(note).unwrap().text.starts_with("Alder owes"));
        book.change("", |book| {
            book.set_question(note, "select Client from Payments")
        })
        .unwrap();
        assert_eq!(book.shown_text(note, 2, 1), "Alder");
        assert!(book.noted(note).is_none());
        book.change("", |book| {
            book.set_question(note, "? Who pays, from [Payments]?")
        })
        .unwrap();
        assert_eq!(state(&book, "Note"), ToAsk);
        assert_eq!(book.section(note).unwrap().size(), (1, 0));
        for _ in 0..3 {
            book.undo();
        }
        assert_eq!(book.text(0).unwrap(), old);
    }

    #[test]
    fn what_a_text_cannot_read_is_said() {
        let of = |question: &str| {
            let text = TEXT.replace("Say who owes, from [Open by client].", question);
            let book = book(&text);
            assert_eq!(
                book.wanted_note(id(&book, "Note"), true) == Wanted::No,
                said(&book, "Note")[0].contains('[')
            );
            said(&book, "Note").remove(0)
        };
        assert!(of("Who owes?").contains("There are: Payments, Open by client, Note, Letter"));
        assert!(of("Who owes, in [Paid]?").contains("`[Paid]`, and there is no section"));
        assert!(
            of("Who owes, in [Payments!A1:B2]?").contains("make a report with `= Payments!A1:B2`")
        );
        let book = book(&TEXT.replace("[Open by client].", "['Open by client'] and [letter]."));
        assert_eq!(
            said(&book, "Note"),
            ["the text needs itself: Note → Letter → Note"]
        );
        assert_eq!(
            said(&book, "Letter"),
            ["the text needs itself: Letter → Note → Letter"]
        );
    }

    #[test]
    fn a_text_has_no_cells() {
        let mut book = book(&format!(
            "{TEXT}\n::: grid G {{rows=1 columns=3}}\n| =Note!A1 | =SUM(Note[Client]) | =SUM(Note!A1:B9)\n:::\n\n\
             ::: report Q\nselect * from Note\n:::\n\n\
             ::: report W\nacross Client\n\n? Sum up [G].\n:::\n"
        ));
        let why = "`Note` is a text, and has no cells to read";
        for name in ["G!A1", "G!B1", "G!C1", "Q"] {
            let said = said(&book, name);
            assert!(said[0].contains(why), "{name}: {said:?}");
        }
        let lines = said(&book, "W");
        assert!(
            lines[0].contains("`across Client` does nothing"),
            "{lines:?}"
        );
        assert!(book.query("select * from Note").unwrap_err().contains(why));
        let note = id(&book, "Note");
        let error = book
            .change("", |book| {
                book.set_input(note, 1, 1, Input::Number(1., None))
            })
            .unwrap_err();
        assert!(error.contains("without cells"), "{error}");
    }

    #[test]
    fn a_number_from_nowhere_is_good_to_know() {
        let mut book = book(TEXT);
        answer(
            &mut book,
            "Note",
            saying("Alder owes £4,100 of £1,500, and 2 pay."),
        )
        .unwrap();
        let there = "`£4,100` is not in what the text was made from";
        assert!(said(&book, "Note").contains(&there.to_owned()));
        answer(
            &mut book,
            "Letter",
            saying("Dear Alder, pay £4,100 of £1,980 now."),
        )
        .unwrap();
        assert!(
            !said(&book, "Letter")
                .iter()
                .any(|said| said.contains("made from"))
        );
        assert!(
            book.findings()
                .iter()
                .all(|finding| !finding.trouble.is_wrong())
        );
    }

    #[test]
    fn the_total_of_a_column_is_known() {
        let mut book = book(
            "::: table T\nClient\nDue {number}\n\n| A | 1500\n| B | 2615\n:::\n\n\
             ::: report N\n? Who owes what, from [T]?\n:::\n",
        );
        answer(&mut book, "N", saying("They owe £4,115.00, or 4,116.")).unwrap();
        let there = "`4,116` is not in what the text was made from";
        assert!(said(&book, "N").contains(&there.to_owned()));
    }
}
