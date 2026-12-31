//! What one sees and does with the records that an AI found in documents.
use std::rc::Rc;

use fluent_bundle::FluentArgs;
use gpui_kit::*;
use sheet_core::{Id, Searched, Section, Sought, names_read};
use sheet_format::{Cells, Find, Found, FoundRow};

use crate::{
    answers::Sign,
    asking::{Made, Scope, Which},
    book_view::BookView,
    l10n::{tr, tr_args},
};

/// How things are with the question of a table for its records.
pub(crate) struct Records {
    pub sought: Sought,
    pub state: Searched,
}

/// What a person does with a suggestion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Add,
    LeaveOut,
    Change,
    Keep,
    Delete,
}

impl BookView {
    /// The question of a table for its records, worked out once for each state
    /// of the book.
    pub(crate) fn records_of(&self, id: Id) -> Option<Rc<Records>> {
        if let Some(there) = self.kept_answers().records.get(&id) {
            return there.clone();
        }
        let there = self.book.sought(id).map(|sought| {
            let state = self.book.searched(&sought);
            Rc::new(Records { sought, state })
        });
        self.kept_answers().records.insert(id, there.clone());
        there
    }

    pub(crate) fn found_of(&self, id: Id) -> Option<&Found> {
        self.book.section(id).ok().and_then(Section::found)
    }

    /// The table with such a question where one is, or the first one.
    pub(crate) fn search_here(&self) -> Option<Id> {
        let asks = |id: &Id| self.records_of(*id).is_some();
        let active = self.range().map(|(id, _)| id).filter(asks);
        active.or_else(|| {
            let mut tables = self.book.doc().sections().map(|section| section.id);
            tables.find(asks)
        })
    }

    /// The first column that a document fills, which stands for the record when
    /// one goes from one to the next.
    pub(crate) fn first_found(&self, id: Id) -> Option<u32> {
        self.records_of(id)?.sought.columns.first().copied()
    }

    /// The record that was found where one is, if a person can say that it is
    /// right.
    pub(crate) fn found_at(&self, id: Id, row: u32, column: u32) -> Option<&FoundRow> {
        if row < 2 || self.question_of(id, column).is_some() {
            return None;
        }
        self.book.found_in(id, row).filter(|there| !there.is_open())
    }

    pub(crate) fn found_here(&self) -> Option<(Id, u32, &FoundRow)> {
        let (id, row, column) = self.active()?;
        Some((id, row, self.found_at(id, row, column)?))
    }

    /// What stands beside the number of a record.
    pub(crate) fn row_sign(&self, id: Id, row: u32) -> Option<Sign> {
        match self.book.found_in(id, row)? {
            there if there.is_open() => Some(Sign::OutOfDate),
            there if there.confirmed => Some(Sign::Confirmed),
            _ => None,
        }
    }

    /// Whether a person typed something else than what was found.
    pub(crate) fn is_typed_over(&self, id: Id, row: u32, column: u32) -> bool {
        let there = self.book.found_in(id, row).filter(|there| !there.is_open());
        there.is_some_and(|there| self.book.unlike(id, row, &there.find).contains(&column))
    }

    /// Finds the records of a table, or finds them again.
    pub(crate) fn find_records(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let made = Made {
            choose: self.has_no_columns(id),
            state: None,
        };
        self.ask_questions(Scope::Records(id, made), Which::Open, window, cx);
    }

    /// Whether a table has only the column that it got when it was made.
    pub(crate) fn has_no_columns(&self, id: Id) -> bool {
        self.book.section(id).is_ok_and(|section| {
            section.size() == (1, 1) && section.columns()[0].name == unnamed_column()
        })
    }

    /// Does what a person decided of a record that is suggested, which has a row
    /// if it is about one of the table.
    pub(crate) fn decide(
        &mut self,
        id: Id,
        (row, find): (Option<u32>, Find),
        decision: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.commit(window, cx) {
            return;
        }
        let row = match (decision, row) {
            (Decision::Add, _) => {
                self.add_found(id, find, cx);
                return;
            }
            (Decision::LeaveOut, _) => {
                self.edit("step-leave-out", cx, |book| book.leave_out(id, &find));
                return;
            }
            (_, Some(row)) => row,
            (_, None) => return,
        };
        match decision {
            Decision::Change => {
                self.edit("step-change-found", cx, |book| {
                    book.change_to_found(id, row)
                });
            }
            Decision::Keep => {
                self.edit("step-keep-found", cx, |book| book.keep_found(id, row));
            }
            _ => {
                self.edit("step-delete", cx, |book| book.delete_records(id, row, 1));
            }
        }
    }

    /// Puts a record in the table where its document has it. The document is
    /// read away from the interface.
    fn add_found(&mut self, id: Id, find: Find, cx: &mut Context<Self>) {
        let Some(found) = self.found_of(id).cloned() else {
            return;
        };
        let (papers, last) = (self.book.papers(), self.last_row(id));
        let there = find.clone();
        let place = async move { sheet_tools::row_for(&papers, &found, &there, last) };
        let place = cx.background_executor().spawn(place);
        cx.spawn(async move |view, cx| {
            let row = place.await;
            let _ = view.update(cx, |view, cx| {
                let row = row.min(view.last_row(id) + 1);
                let done = view.edit("step-add-found", cx, |book| book.add_found(id, &find, row));
                if done.is_some() {
                    let column = view.first_found(id).unwrap_or(1);
                    view.select_cells(id, Cells::cell(row, column), cx);
                }
            });
        })
        .detach();
    }

    fn last_row(&self, id: Id) -> u32 {
        self.book.section(id).map_or(1, |section| section.size().0)
    }
}

/// The name of the only column of a table until an AI chose its columns.
pub(crate) fn unnamed_column() -> String {
    format!("{} 1", tr("column"))
}

/// "Every obligation, in [Agreement], [Fees]"
pub(crate) fn with_sources(text: &str, sources: &[&str]) -> String {
    if sources.is_empty() {
        return text.to_owned();
    }
    let names: Vec<String> = sources.iter().map(|name| format!("[{name}]")).collect();
    let mut args = FluentArgs::new();
    args.set(
        "question",
        text.trim_end_matches(['.', ',', ' ']).to_owned(),
    );
    args.set("documents", names.join(", "));
    tr_args("find-in-documents", &args).into()
}

/// A question without the documents that stand after it, and those that it names.
pub(crate) fn without_sources(question: &str) -> (String, Vec<String>) {
    let names: Vec<String> = names_read(question)
        .into_iter()
        .map(|(_, name)| name.to_owned())
        .collect();
    for from in 0..names.len() {
        let sources: Vec<&str> = names[from..].iter().map(String::as_str).collect();
        let end = with_sources("", &sources);
        if let Some(text) = question.strip_suffix(&end) {
            return (text.to_owned(), names);
        }
    }
    (question.to_owned(), names)
}

#[cfg(test)]
mod tests {
    use super::{with_sources, without_sources};

    #[test]
    fn a_question_is_shown_without_the_documents_after_it() {
        for (text, sources) in [
            ("Every duty", vec!["Agreement", "Fees 1"]),
            ("Every duty in [Loan]: who, what", vec!["Agreement"]),
        ] {
            let whole = with_sources(text, &sources);
            let (shown, names) = without_sources(&whole);
            assert_eq!(shown, text, "{whole}");
            assert!(names.ends_with(&sources.iter().map(|s| (*s).into()).collect::<Vec<String>>()));
        }
        let other = "What [Agreement] says of money";
        assert_eq!(
            without_sources(other),
            (other.into(), vec!["Agreement".into()])
        );
    }
}
