//! Tables that are related: a column with the names of the records, and those of other tables that
//! name them.
use fluent_bundle::FluentArgs;
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    *,
};
use sheet_core::{Id, RecordUse};
use sheet_format::{Attribute, Cells, Input};

use super::BookView;
use crate::l10n::{tr, tr_args};

/// How many values of a record are shown beside its name.
const VALUES: usize = 6;

/// Where some names of records are, for a sentence.
fn said_of(uses: &[RecordUse], name: &str) -> FluentArgs<'static> {
    let places: Vec<&str> = uses.iter().map(|one| &*one.place).collect();
    let mut args = FluentArgs::new();
    args.set(
        "count",
        uses.iter().map(|one| one.rows.len()).sum::<usize>(),
    );
    args.set("places", places.join(", "));
    args.set("name", name.to_owned());
    args
}

impl BookView {
    pub(crate) fn names_record(&self) -> bool {
        self.active()
            .is_some_and(|(id, row, column)| self.book.record_of(id, row, column).is_some())
    }

    pub(super) fn open_record(
        &mut self,
        (id, row, column): (Id, u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((there, row, column)) = self.book.record_of(id, row, column) {
            self.go_to(there, Cells::cell(row, column), window, cx);
        }
    }

    /// What the record says that a cell names: its table, and its columns with their values.
    pub(crate) fn record_note(
        &self,
        id: Id,
        (row, column): (u32, u32),
    ) -> Option<(SharedString, Vec<(SharedString, SharedString)>)> {
        let (there, row, key) = self.book.record_of(id, row, column)?;
        let section = self.book.section(there).ok()?;
        let columns = (1u32..).zip(section.columns());
        let values = columns.filter(|(column, _)| *column != key);
        let values = values.map(|(column, of)| {
            let value = self.book.shown_text(there, row, column);
            (of.name.clone().into(), value.into())
        });
        let values = values.filter(|(_, value): &(_, SharedString)| !value.is_empty());
        Some((section.name.clone().into(), values.take(VALUES).collect()))
    }

    /// What the sign beside the name of a column stands for.
    pub(crate) fn relation_note(&self, id: Id, column: u32) -> Option<SharedString> {
        let look = &self
            .book
            .section(id)
            .ok()?
            .columns()
            .get(column as usize - 1)?
            .look;
        if look.has(Attribute::Key) {
            return Some(tr("column-is-key"));
        }
        let mut args = FluentArgs::new();
        args.set("name", look.get(Attribute::In)?.to_owned());
        Some(tr_args("column-names-record", &args))
    }

    /// The name of a record before it is typed over.
    pub(super) fn record_name(&self, id: Id, row: u32, column: u32) -> Option<Input> {
        let is_name = row > 1 && self.book.key_column(id) == Some(column);
        is_name.then(|| self.book.value(id, row, column))
    }

    /// Other tables may still name a record as it was called before.
    pub(super) fn offer_rename(
        &mut self,
        (id, row, column): (Id, u32, u32),
        was: Input,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.book.value(id, row, column);
        let uses = self.book.uses_of_gone(id, std::slice::from_ref(&was));
        if uses.is_empty() || now == Input::Empty {
            self.notice_uses(&uses, cx);
            return;
        }
        let args = said_of(&uses, &was.write());
        let choice = window.prompt(
            PromptLevel::Info,
            &tr_args("rename-record", &args),
            Some(&tr_args("rename-record-where", &args)),
            &[
                PromptButton::ok(tr("rename-record-too")),
                PromptButton::cancel(tr("rename-record-leave")),
            ],
            cx,
        );
        cx.spawn(async move |view, cx| {
            if choice.await == Ok(0) {
                let _ = view.update(cx, |view, cx| {
                    view.edit("step-rename-record", cx, |book| {
                        // Someone else can have done something since.
                        let uses = book.uses_of_gone(id, &[was]);
                        book.rename_uses(&uses, &now)
                    });
                });
            }
        })
        .detach();
    }

    /// Says where the names are of records that went away.
    pub(super) fn notice_uses(&mut self, uses: &[RecordUse], cx: &mut Context<Self>) {
        if !uses.is_empty() {
            self.notice = Some(tr_args("records-still-named", &said_of(uses, "")));
            cx.notify();
        }
    }

    /// What a column can be in a table that has to do with others.
    pub(super) fn relation_items(
        &self,
        id: Id,
        column: u32,
        cx: &Context<Self>,
    ) -> impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        let is_key = self.book.key_column(id) == Some(column);
        let look = self.book.section(id).ok().and_then(|section| {
            let column = section.columns().get(column as usize - 1)?;
            column.look.get(Attribute::In).map(str::to_lowercase)
        });
        let tables = self.book.doc().sections().filter(|section| {
            section.table().is_some()
                && (section.id != id || self.book.key_column(id).is_some_and(|key| key != column))
        });
        let tables: Vec<(Id, SharedString, bool)> = tables
            .map(|section| {
                let is_it = look.as_ref() == Some(&section.name.to_lowercase());
                (section.id, section.name.clone().into(), is_it)
            })
            .collect();
        let view = cx.weak_entity();
        move |menu, window, cx| {
            let named = view.clone();
            let menu = menu.item(
                PopupMenuItem::new(tr("names-each-record"))
                    .checked(is_key)
                    .on_click(move |_, _, cx| {
                        let _ = named.update(cx, |view, cx| {
                            let key = (!is_key).then_some(column);
                            view.edit("step-kind", cx, |book| book.set_key(id, key));
                        });
                    }),
            );
            if tables.is_empty() {
                return menu;
            }
            menu.submenu(tr("is-record-of"), window, cx, move |mut menu, _, _| {
                let none = !tables.iter().any(|(_, _, is_it)| *is_it);
                let first = (None, tr("record-of-none"), none);
                let all = tables.iter().cloned();
                let all = all.map(|(table, name, is_it)| (Some(table), name, is_it));
                for (table, name, is_it) in std::iter::once(first).chain(all) {
                    let view = view.clone();
                    let item = PopupMenuItem::new(name).checked(is_it);
                    menu = menu.item(item.on_click(move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.edit("step-kind", cx, |book| book.relate(id, column, table));
                        });
                    }));
                }
                menu
            })
        }
    }
}
