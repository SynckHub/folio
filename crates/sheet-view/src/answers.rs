//! What one sees of the answers of a book: the sign of each, where it comes
//! from, and going through those that a person has to look at.
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gpui_kit::*;
use sheet_core::{Answered, Book, Document, Id, Question, State};
use sheet_format::{Attribute, Cells};

use crate::{
    asking::{Asked, Place, Scope, Which, asked, whole},
    book_view::{BookEvent, BookView, sentence},
    commands::Command,
    comments,
    found::Records,
    l10n::{tr, tr_with},
};

/// A cell of the page.
type At = (Id, u32, u32);

/// The files are read in parts of about this time, and what is known is shown
/// after each.
const PART: Duration = Duration::from_millis(400);

/// How things are with a cell for an answer, as its sign says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Sign {
    /// The name of a column with a question.
    Question,
    /// The name of a column that names each record.
    Key,
    /// The name of a column that names the records of another table.
    Related,
    /// A document, with the icon of its kind.
    Document(&'static str),
    ToAsk,
    /// It waits for its turn.
    Waiting,
    /// It is with the assistant.
    AtWork,
    OutOfDate,
    NotFound,
    /// The answer does not say where it comes from.
    NoSource,
    Confirmed,
    /// A person typed it.
    Typed,
}

/// The sign of a column that has to do with other tables.
pub(crate) fn relation(book: &Book, id: Id, column: u32) -> Option<Sign> {
    let section = book
        .section(id)
        .ok()
        .filter(|section| section.table().is_some())?;
    let look = &section.columns().get(column as usize - 1)?.look;
    if look.has(Attribute::Key) {
        return Some(Sign::Key);
    }
    look.get(Attribute::In).map(|_| Sign::Related)
}

impl Sign {
    pub fn label(self) -> Option<SharedString> {
        Some(match self {
            Self::Question | Self::Key | Self::Related | Self::Document(_) => return None,
            Self::ToAsk => tr("answer-to-ask"),
            Self::Waiting => tr("answer-waiting"),
            Self::AtWork => tr("answer-at-work"),
            Self::OutOfDate => tr("answer-out-of-date"),
            Self::NotFound => tr("answer-not-found"),
            Self::NoSource => tr("answer-no-source"),
            Self::Confirmed => tr("answer-confirmed"),
            Self::Typed => tr("answer-typed"),
        })
    }
}

/// Why a person has to look at an answer, in the order in which one does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Check {
    OutOfDate,
    NoSource,
    NotFound,
    /// A text has numbers that are not in what it was made from.
    Numbers,
    Unconfirmed,
}

impl Check {
    pub const ALL: [Self; 5] = [
        Self::OutOfDate,
        Self::NoSource,
        Self::NotFound,
        Self::Numbers,
        Self::Unconfirmed,
    ];

    /// Those that a person confirmed or typed are not looked at again.
    fn of(question: &Question, there: &Answered) -> Option<Self> {
        let has_quote = there.source.is_some_and(|source| source.quote.is_some());
        Some(match there.state {
            State::OutOfDate => Self::OutOfDate,
            State::NotFound => Self::NotFound,
            State::Answered if !question.files.is_empty() && !has_quote => Self::NoSource,
            State::Answered => Self::Unconfirmed,
            State::ToAsk | State::ByPerson => return None,
        })
    }

    pub fn label(self) -> SharedString {
        match self {
            Self::OutOfDate => tr("answer-out-of-date"),
            Self::NoSource => tr("answer-no-source"),
            Self::NotFound => tr("answer-not-found"),
            Self::Numbers => tr("answer-other-numbers"),
            Self::Unconfirmed => tr("answer-unconfirmed"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Answers {
    kept: RefCell<Kept>,
    reading: Option<Task<()>>,
    pub scroll: ScrollHandle,
    /// Whether the records are listed that somebody left out.
    pub shows_left_out: bool,
}

/// What was worked out for one state of the book.
#[derive(Default)]
pub(crate) struct Kept {
    state: u64,
    questions: HashMap<Id, Rc<[Question]>>,
    signs: HashMap<At, Option<Sign>>,
    to_check: Option<Rc<[(Check, At)]>>,
    open: Option<Rc<Asked>>,
    pub records: HashMap<Id, Option<Rc<Records>>>,
}

/// The file that a path of a cell names, without its folders.
pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn file_glyph(path: &str) -> &'static str {
    use shell::icons::regular;
    let kind = Path::new(path).extension().unwrap_or_default();
    match kind.to_string_lossy().to_lowercase().as_str() {
        "pdf" => regular::DOCUMENT_PDF,
        "docx" => regular::DOCUMENT_WORD,
        "folio" | "fdoc" | "txt" | "md" => regular::DOCUMENT_TEXT,
        "csv" => regular::DOCUMENT_TABLE,
        _ => regular::DOCUMENT,
    }
}

impl BookView {
    /// What was asked, answered or read is not as it was.
    pub(crate) fn forget_signs(&self) {
        *self.answers.kept.borrow_mut() = Kept::default();
    }

    pub(crate) fn kept_answers(&self) -> std::cell::RefMut<'_, Kept> {
        let mut kept = self.answers.kept.borrow_mut();
        let state = self.book.state();
        if kept.state != state {
            *kept = Kept {
                state,
                ..Kept::default()
            };
        }
        kept
    }

    pub(crate) fn questions(&self, id: Id) -> Rc<[Question]> {
        if let Some(questions) = self.kept_answers().questions.get(&id) {
            return Rc::clone(questions);
        }
        let questions: Rc<[Question]> = self.book.questions(id).into();
        self.kept_answers()
            .questions
            .insert(id, Rc::clone(&questions));
        questions
    }

    /// The question of a column.
    pub(crate) fn question_of(&self, id: Id, column: u32) -> Option<Question> {
        let questions = self.questions(id);
        questions.iter().find(|q| q.column == column).cloned()
    }

    /// The question whose answer is in the active cell, or whose name is.
    pub(crate) fn question_here(&self) -> Option<(Question, u32)> {
        let (id, row, column) = self.active()?;
        Some((self.question_of(id, column)?, row))
    }

    /// The report with a text where one is.
    pub(crate) fn note_here(&self) -> Option<Id> {
        let (id, ..) = self.active()?;
        self.is_note(id).then_some(id)
    }

    /// Whether a table has questions, or a report a text to write.
    pub(crate) fn asks(&self, id: Id) -> bool {
        self.is_note(id) || !self.questions(id).is_empty()
    }

    /// Whether an AI answers or finds anything in a section.
    pub(crate) fn has_questions(&self, id: Id) -> bool {
        self.asks(id) || self.records_of(id).is_some()
    }

    /// The same as the sign of an answer, for the text of a report.
    fn sign_of_note(&self, id: Id) -> Option<Sign> {
        let run = self.asking.as_ref();
        match run.and_then(|run| run.turns.get(&whole(id))) {
            Some(true) => return Some(Sign::AtWork),
            Some(false) => return Some(Sign::Waiting),
            None => {}
        }
        let noted = self.book.noted(id)?;
        match noted.state {
            State::ToAsk => Some(Sign::ToAsk),
            State::OutOfDate => Some(Sign::OutOfDate),
            State::ByPerson if noted.source.is_some_and(|source| source.confirmed) => {
                Some(Sign::Confirmed)
            }
            State::ByPerson => Some(Sign::Typed),
            State::Answered | State::NotFound => None,
        }
    }

    pub(crate) fn holds_files(&self, id: Id, column: u32) -> bool {
        let section = self.book.section(id).ok();
        let columns = section.map(|section| section.columns());
        let column = columns.and_then(|columns| columns.get(column as usize - 1));
        column.is_some_and(|column| column.typed().is_file())
    }

    pub(crate) fn sign_at(&self, (id, row, column): At) -> Option<Sign> {
        if let Some(sign) = self.kept_answers().signs.get(&(id, row, column)) {
            return *sign;
        }
        let sign = self.find_sign((id, row, column));
        self.kept_answers().signs.insert((id, row, column), sign);
        sign
    }

    /// What the sign of an answer means, or why there is none.
    pub(crate) fn answer_note(&self, (id, row, column): At) -> Option<SharedString> {
        let sign = self.sign_at((id, row, column)).filter(|_| row > 1)?;
        match sign {
            Sign::OutOfDate | Sign::NoSource | Sign::Confirmed | Sign::Typed => sign.label(),
            Sign::NotFound => {
                let question = self.question_of(id, column)?;
                let source = self.book.answered(&question, row).source?;
                source.note.clone().map(Into::into)
            }
            _ => None,
        }
    }

    fn find_sign(&self, (id, row, column): At) -> Option<Sign> {
        if self.is_note(id) {
            return self.sign_of_note(id);
        }
        if row > 1 && self.holds_files(id, column) {
            let path = self.book.path_in(id, row, column)?;
            return Some(Sign::Document(file_glyph(&path)));
        }
        let question = self.question_of(id, column);
        if row == 1 {
            return match question {
                Some(_) => Some(Sign::Question),
                None => relation(&self.book, id, column),
            };
        }
        let Some(question) = question else {
            return self.is_typed_over(id, row, column).then_some(Sign::Typed);
        };
        let turns = self.asking.as_ref().map(|run| &run.turns);
        match turns.and_then(|turns| turns.get(&(id, row, question.key))) {
            Some(true) => return Some(Sign::AtWork),
            Some(false) => return Some(Sign::Waiting),
            None => {}
        }
        let there = self.book.answered(&question, row);
        let is_confirmed = there.source.is_some_and(|source| source.confirmed);
        match (there.state, Check::of(&question, &there)) {
            (State::ToAsk, _) => {
                let wanted = self.book.wanted(&question, row, false);
                (wanted != sheet_core::Wanted::No).then_some(Sign::ToAsk)
            }
            (State::ByPerson, _) if is_confirmed => Some(Sign::Confirmed),
            (State::ByPerson, _) => Some(Sign::Typed),
            (_, Some(Check::OutOfDate)) => Some(Sign::OutOfDate),
            (_, Some(Check::NoSource)) => Some(Sign::NoSource),
            (_, Some(Check::NotFound)) => Some(Sign::NotFound),
            // Only a text can have such numbers.
            (_, Some(Check::Numbers | Check::Unconfirmed) | None) => None,
        }
    }

    // To check ------------------------------------------------------------------

    /// The answers that a person has to look at, in the order to do so.
    pub(crate) fn to_check(&self) -> Rc<[(Check, At)]> {
        if let Some(list) = &self.kept_answers().to_check {
            return Rc::clone(list);
        }
        let mut list = Vec::new();
        for section in self.book.doc().sections() {
            let id = section.id;
            if section.note().is_some() {
                let state = self.book.noted(id).map(|noted| noted.state);
                let check = match state {
                    Some(State::OutOfDate) => Check::OutOfDate,
                    Some(State::Answered) if self.book.numbers_from_nowhere(id).is_some() => {
                        Check::Numbers
                    }
                    Some(State::Answered) => Check::Unconfirmed,
                    _ => continue,
                };
                list.push((check, (id, 1, 1)));
                continue;
            }
            let questions = self.questions(id);
            let first = self.first_found(id);
            if questions.is_empty() && first.is_none() {
                continue;
            }
            let hidden = self.book.rows_left_out(id);
            for row in (2..=section.size().0).filter(|row| !hidden.contains(row)) {
                // Those that something is suggested for stand for themselves.
                if let Some(column) = first
                    && self
                        .found_at(id, row, column)
                        .is_some_and(|there| !there.confirmed)
                {
                    list.push((Check::Unconfirmed, (id, row, column)));
                }
                for question in questions.iter() {
                    let there = self.book.answered(question, row);
                    if let Some(check) = Check::of(question, &there) {
                        list.push((check, (id, row, question.column)));
                    }
                }
            }
        }
        list.sort_by_key(|(check, _)| *check);
        let list: Rc<[_]> = list.into();
        self.kept_answers().to_check = Some(Rc::clone(&list));
        list
    }

    /// What is wanted in the whole book.
    pub(crate) fn wanted_answers(&self) -> Rc<Asked> {
        if let Some(open) = &self.kept_answers().open {
            return Rc::clone(open);
        }
        let open = Rc::new(asked(&self.book, &Scope::Book, Which::Open));
        self.kept_answers().open = Some(Rc::clone(&open));
        open
    }

    /// The answer to look at after the active one, or before it.
    pub(crate) fn next_to_check(&self, forward: bool, only: Option<Check>) -> Option<At> {
        let list = self.to_check();
        let list: Vec<_> = list
            .iter()
            .filter(|(check, _)| only.is_none_or(|only| only == *check))
            .collect();
        let count = list.len();
        let active = self.active();
        let here = list.iter().position(|(_, at)| Some(*at) == active);
        let next = match (here, forward) {
            (Some(here), true) => (here + 1) % count,
            (Some(here), false) => (here + count - 1) % count,
            // Those of the first kind go on from where one is.
            (None, _) => {
                let (first, _) = list.first()?;
                let order = |at: &At| (self.book.doc().place(at.0), at.1, at.2);
                let from = active.as_ref().map(order);
                let same = list.iter().take_while(|(check, _)| check == first);
                let after = |(_, at): &&&(Check, At)| Some(order(at)) > from;
                match forward {
                    true => same.clone().position(|there| after(&there)).unwrap_or(0),
                    false => {
                        let before = same.clone().filter(|there| !after(there)).count();
                        (before + count - 1) % count
                    }
                }
            }
        };
        list.get(next).map(|(_, at)| *at)
    }

    pub(crate) fn go_to_check(
        &mut self,
        forward: bool,
        only: Option<Check>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.next_to_check(forward, only) {
            Some((id, row, column)) => {
                cx.emit(BookEvent::ShowAnswers);
                self.go_to(id, Cells::cell(row, column), window, cx);
            }
            None => {
                self.notice = Some(tr("answers-all-checked"));
                cx.notify();
            }
        }
    }

    /// The selected cells that have the answer of a question.
    fn answers_here(&self) -> Vec<At> {
        let Some((id, _)) = self.range() else {
            return Vec::new();
        };
        if self.is_note(id) {
            let noted = self.book.noted(id);
            let has_text = noted.is_some_and(|noted| noted.state != State::ToAsk);
            return Vec::from_iter(has_text.then_some((id, 1, 1)));
        }
        let questions = self.questions(id);
        let rows = self.book.section(id).map_or(0, |section| section.size().0);
        let mut there = Vec::new();
        for cells in self.selected_cells() {
            if let Some(column) = self.first_found(id) {
                for row in cells.row.max(2)..=cells.last_row.min(rows) {
                    let mut columns = cells.column..=cells.last_column;
                    let is_found = columns.any(|of| self.found_at(id, row, of).is_some());
                    if is_found && !there.contains(&(id, row, column)) {
                        there.push((id, row, column));
                    }
                }
            }
            for question in questions.iter() {
                if !(cells.column..=cells.last_column).contains(&question.column) {
                    continue;
                }
                for row in cells.row.max(2)..=cells.last_row.min(rows) {
                    let answered = self.book.answered(question, row);
                    let at = (id, row, question.column);
                    if answered.state != State::ToAsk && !there.contains(&at) {
                        there.push(at);
                    }
                }
            }
        }
        there
    }

    /// Whether a person can say that an answer in the selection is right.
    pub(crate) fn can_confirm(&self) -> bool {
        self.answers_here().iter().any(|(id, row, column)| {
            match self.found_at(*id, *row, *column) {
                Some(there) => !there.confirmed,
                None => !matches!(
                    self.sign_at((*id, *row, *column)),
                    Some(Sign::Confirmed | Sign::Typed)
                ),
            }
        })
    }

    /// Says that the selected answers are right, and goes to the next one.
    pub(crate) fn confirm_answers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.answers_here();
        if here.is_empty() {
            self.notice = Some(tr("answers-none-here"));
            cx.notify();
            return;
        }
        let is_one = here.len() == 1;
        let next = self.next_to_check(true, None);
        let author = comments::author(cx);
        let done = self.edit("step-confirm", cx, |book| {
            here.iter()
                .try_for_each(|(id, row, column)| match book.section(*id)?.note() {
                    Some(_) => book.confirm_note(*id, &author),
                    None if book.question(*id, *column).is_none() => book.confirm_found(*id, *row),
                    None => book.confirm(*id, *row, *column, &author),
                })
        });
        if done.is_none() || !is_one {
            return;
        }
        match next.filter(|next| !here.contains(next)) {
            Some((id, row, column)) => self.go_to(id, Cells::cell(row, column), window, cx),
            None => self.notice = Some(tr("answers-all-checked")),
        }
    }

    /// Has the selected questions answered, also those that are already.
    pub(crate) fn ask_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.range() else { return };
        if self.is_note(id) {
            let noted = self.book.noted(id);
            if noted.is_some_and(|noted| noted.state == State::ByPerson) {
                // The button there says what is lost.
                self.notice = Some(tr("note-is-theirs"));
                cx.emit(BookEvent::ShowAnswers);
                cx.notify();
                return;
            }
            self.ask_questions(Scope::Table(id), Which::Answered, window, cx);
            return;
        }
        let cells = self.selected_cells();
        // What a person typed is asked again only where they say it of that cell.
        let which = match &cells[..] {
            [cells] if cells.is_single() => Which::All,
            _ => Which::Answered,
        };
        let scope = Scope::Cells(id, cells);
        if asked(&self.book, &scope, which).count() == 0 {
            self.notice = Some(tr("answers-none-to-ask"));
            cx.notify();
            return;
        }
        self.ask_questions(scope, which, window, cx);
    }

    // The files -----------------------------------------------------------------

    /// Reads the files that somebody asked for and that nobody read yet, or with
    /// `again` those that changed, away from the interface.
    pub fn read_documents(&mut self, again: bool, cx: &mut Context<Self>) {
        if self.answers.reading.is_some() {
            return;
        }
        let Some(mut reader) = self.book.reader(again) else {
            return;
        };
        self.answers.reading = Some(cx.spawn(async move |view, cx| {
            loop {
                let part = async move { reader.read(PART) };
                let (is_other, rest) = cx.background_executor().spawn(part).await;
                let next = view.update(cx, |view, cx| {
                    if is_other {
                        view.files_changed(cx);
                    }
                    let next = rest.or_else(|| view.book.reader(false));
                    if next.is_none() {
                        view.answers.reading = None;
                    }
                    next
                });
                match next {
                    Ok(Some(next)) => reader = next,
                    _ => return,
                }
            }
        }));
    }

    fn files_changed(&mut self, cx: &mut Context<Self>) {
        self.forget_signs();
        self.forget_findings();
        cx.notify();
    }

    /// The document of the active cell, or the one that its answer has the words
    /// from.
    pub(crate) fn document_here(&self) -> Option<String> {
        let (id, row, column) = self.active()?;
        if row == 1 {
            return None;
        }
        if self.holds_files(id, column) {
            return self.book.path_in(id, row, column);
        }
        let Some(question) = self.question_of(id, column) else {
            return Some(self.found_at(id, row, column)?.find.file.clone());
        };
        let answered = self.book.answered(&question, row);
        let source = answered.source.and_then(|source| source.file.clone());
        let mut files = question.files.iter();
        source.or_else(|| files.find_map(|column| self.book.path_in(id, row, *column)))
    }

    /// Opens a document in the app that has its kind.
    pub(crate) fn open_document(&mut self, path: &str, cx: &mut Context<Self>) {
        let document = self.book.document(path);
        if let Ok(Document::Part(file, _)) = document {
            cx.emit(BookEvent::OpenDocument(file));
            return;
        }
        let opened = file_to_open(path, document);
        match opened {
            Ok(file) => cx.open_with_system(&file),
            Err(why) => {
                self.notice = Some(sentence(&why).into());
                cx.notify();
            }
        }
    }

    /// Does what a command about questions says.
    pub(crate) fn run_answers(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            Command::ColumnQuestion => self.write_question(window, cx),
            Command::GetAnswers => self.choose_answers(window, cx),
            Command::FindRows => self.write_search(None, window, cx),
            Command::FindAgain => match self.search_here() {
                Some(id) => self.find_records(id, window, cx),
                None => self.write_search(None, window, cx),
            },
            Command::AddDocuments => self.add_documents(window, cx),
            Command::ChooseFile => self.choose_file(window, cx),
            Command::AskAgain => self.ask_again(window, cx),
            Command::ConfirmAnswer => self.confirm_answers(window, cx),
            Command::NextAnswer => self.go_to_check(true, None, window, cx),
            Command::PreviousAnswer => self.go_to_check(false, None, window, cx),
            Command::OpenDocument => match self.document_here() {
                Some(path) => self.open_document(&path, cx),
                None => {
                    self.notice = Some(tr("no-document-here"));
                    cx.notify();
                }
            },
            _ => {}
        }
    }

    /// The columns that the place of a run has, wherever they are now.
    pub(crate) fn place_now(&self, (id, row, key): Place) -> Option<At> {
        if row == crate::asking::PART {
            return self.book.section(id).is_ok().then_some((id, 1, 1));
        }
        if (id, row, key) == whole(id) {
            return self.is_note(id).then_some((id, 1, 1));
        }
        let questions = self.questions(id);
        let question = questions.iter().find(|question| question.key == key)?;
        Some((id, row, question.column))
    }

    /// Goes to the first of some places.
    pub(crate) fn go_to_places(
        &mut self,
        places: &[Place],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there: Vec<At> = places.iter().filter_map(|p| self.place_now(*p)).collect();
        let active = self.active();
        let here = there.iter().position(|at| Some(*at) == active);
        let next = here.map_or(0, |here| (here + 1) % there.len());
        if let Some((id, row, column)) = there.get(next) {
            self.go_to(*id, Cells::cell(*row, *column), window, cx);
        }
    }
}

/// The file to open for a path. What could run is not opened, since anybody can
/// have written the path.
fn file_to_open(path: &str, document: Result<Document, String>) -> Result<PathBuf, String> {
    let document = document?;
    let kind = Path::new(path).extension().unwrap_or_default();
    let kind = kind.to_string_lossy().to_lowercase();
    match document {
        // The folio opens its own.
        Document::Part(..) => Err(tr_with("not-a-document", "file", file_name(path)).into()),
        _ if !sheet_tools::DOCUMENTS.contains(&kind.as_str()) => {
            Err(tr_with("not-a-document", "file", file_name(path)).into())
        }
        Document::File(file) => {
            // A link can lead to another kind of file.
            match file
                .extension()
                .is_some_and(|other| other.eq_ignore_ascii_case(&kind))
            {
                true => Ok(file),
                false => Err(tr_with("not-a-document", "file", file_name(path)).into()),
            }
        }
        Document::Asset(bytes) => {
            let write = || {
                let folder = tempfile::Builder::new().prefix("Folio").tempdir()?.keep();
                let file = folder.join(file_name(path));
                std::fs::write(&file, &bytes)?;
                Ok::<_, std::io::Error>(file)
            };
            write().map_err(|error| error.to_string())
        }
    }
}

/// How many of the failed ones have the same reason, those with most first.
pub(crate) fn reasons(failed: &[(Place, String)]) -> Vec<(String, Vec<Place>)> {
    let mut seen = HashSet::new();
    let mut reasons: Vec<(String, Vec<Place>)> = Vec::new();
    for (place, why) in failed {
        match seen.insert(why.as_str()) {
            true => reasons.push((why.clone(), vec![*place])),
            false => {
                let there = reasons.iter_mut().find(|(known, _)| known == why);
                there.expect("it was seen").1.push(*place);
            }
        }
    }
    reasons.sort_by_key(|(_, places)| std::cmp::Reverse(places.len()));
    reasons
}
