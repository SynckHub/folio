//! The box in which one says what to find in which documents.
use gpui_kit::{
    component::input::{InputEvent, InputState, Textarea, TextareaState},
    prelude::*,
    *,
};
use sheet_core::{Block, Id, Kind, names_read};
use sheet_format::{self as format, Cells};
use shell::{
    agent::Assistants,
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{ButtonLabel as _, button, icon, input, primary_button},
};

use super::{
    BookEvent, BookView,
    questions::{label, surface},
};
use crate::{
    answers::{file_glyph, file_name},
    asking::{Made, Scope, Which},
    commands::Command,
    found::{unnamed_column, with_sources, without_sources},
    l10n::tr,
};

/// Something that can be read for the records.
struct Source {
    /// As the question names it.
    name: String,
    glyph: &'static str,
    is_on: bool,
}

/// Says what to find, where, and which columns it has.
pub(super) struct FindBox {
    view: WeakEntity<BookView>,
    /// The table that gets the records, or a new one.
    table: Option<Id>,
    text: Entity<TextareaState>,
    sources: Vec<Source>,
    columns: Entity<InputState>,
    problem: Option<SharedString>,
    _events: Vec<Subscription>,
}

impl BookView {
    /// Asks what to find. With a table it is for that one, and without it for the
    /// active one, or for a new one if there is none.
    pub(crate) fn write_search(
        &mut self,
        table: Option<Id>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.commit(window, cx) {
            return;
        }
        if !self.book.keeps_sources() {
            self.notice = Some(tr("answers-need-folio"));
            cx.notify();
            return;
        }
        let is_table = |id: &Id| self.book.section(*id).is_ok_and(|s| s.table().is_some());
        let files_of = |id: Id| {
            let columns = self.book.section(id).map_or(&[][..], |s| s.columns());
            columns.iter().any(|column| column.typed().is_file())
        };
        let active = self.range().map(|(id, _)| id).filter(is_table);
        // A table of documents is what is read, and not where the records go.
        let active_files = active.filter(|id| files_of(*id) && self.records_of(*id).is_none());
        let table = table.or(active.filter(|_| active_files.is_none()));
        let question = table.and_then(|id| self.records_of(id));
        let question = question.map(|there| there.sought.text.clone());
        let (text, named) = question.as_deref().map(without_sources).unwrap_or_default();
        let is_new = question.is_none();
        let documents = &self.book.documents().list;
        let mut sources: Vec<Source> = documents
            .iter()
            .map(|document| Source {
                name: document.name.clone(),
                glyph: regular::DOCUMENT_TEXT,
                is_on: is_new && active_files.is_none(),
            })
            .collect();
        for section in self.book.doc().sections() {
            if matches!(section.kind, Kind::Table(_))
                && Some(section.id) != table
                && files_of(section.id)
            {
                sources.push(Source {
                    name: section.name.clone(),
                    glyph: regular::TABLE,
                    is_on: active_files == Some(section.id),
                });
            }
        }
        for name in named {
            let is_it = |source: &&mut Source| source.name.eq_ignore_ascii_case(&name);
            match sources.iter_mut().find(is_it) {
                Some(source) => source.is_on = true,
                None => sources.push(Source {
                    glyph: file_glyph(&name),
                    name,
                    is_on: true,
                }),
            }
        }
        let view = cx.weak_entity();
        let content = cx.new(|cx| {
            let words = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx)
                    .auto_grow(2, 8)
                    .submit_on_enter(true)
                    .placeholder(tr("find-what-example"));
                state.set_value(text, window, cx);
                state
            });
            let columns =
                cx.new(|cx| InputState::new(window, cx).placeholder(tr("find-columns-example")));
            let events = vec![
                cx.subscribe_in(
                    &words,
                    window,
                    |this: &mut FindBox, _, event, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            this.find(window, cx);
                        }
                    },
                ),
                cx.subscribe_in(&columns, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.find(window, cx);
                    }
                }),
            ];
            words.update(cx, |words, cx| words.focus(window, cx));
            FindBox {
                view,
                table,
                text: words,
                sources,
                columns,
                problem: None,
                _events: events,
            }
        });
        self.show_box(content.into(), cx);
    }

    /// Whether nothing is in a grid that somebody could miss.
    fn is_blank(&self, id: Id) -> bool {
        let Ok(section) = self.book.section(id) else {
            return false;
        };
        let (rows, columns) = section.size();
        section.grid().is_some()
            && self.book.things(id).is_empty()
            && (1..=rows)
                .all(|row| (1..=columns).all(|column| !self.book.is_filled(id, row, column)))
    }

    /// Gives a table its question, or makes one for it, and finds the records.
    fn begin_find(
        &mut self,
        table: Option<Id>,
        question: &str,
        columns: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        let (tab, block) = (self.tab, self.block_here(window, cx));
        // The empty grid of a new sheet gives its place to the table.
        let blank = match self.blocks() {
            [Block::Section(only)] if self.is_blank(only.id) => Some(only.id),
            _ => None,
        };
        let question = question.to_owned();
        let done = self.edit("step-find", cx, |book| match table {
            Some(id) => {
                let there = book
                    .section(id)?
                    .table()
                    .and_then(|table| table.question.clone());
                if there.as_deref() != Some(&*question) {
                    book.set_table_question(id, Some(&question))?;
                }
                Ok(id)
            }
            None => {
                let columns = match columns.is_empty() {
                    true => vec![unnamed_column()],
                    false => columns,
                };
                let columns = columns.iter().map(|line| format::Column::parse(line));
                let new = format::Section::Table(format::Table {
                    name: tr("find-table").to_string(),
                    question: Some(question),
                    columns: columns.collect::<Result<_, _>>()?,
                    ..Default::default()
                });
                let id = book.add_section(tab, block, new)?;
                if let Some(blank) = blank {
                    book.delete_section(blank)?;
                }
                Ok(id)
            }
        });
        let Some(id) = done else {
            return Err(self.notice.take().unwrap_or_default());
        };
        if table.is_none() {
            self.select_cells(id, Cells::cell(1, 1), cx);
        }
        cx.emit(BookEvent::ShowAnswers);
        let made = Made {
            choose: self.has_no_columns(id),
            state: table.is_none().then(|| self.book.state()),
        };
        self.ask_questions(Scope::Records(id, made), Which::Open, window, cx);
        Ok(())
    }
}

impl FindBox {
    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view.clone();
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| view.close_popup(window, cx));
        });
    }

    /// Files that somebody added, by their paths from the folio.
    pub(super) fn add_files(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        for path in paths {
            match self.sources.iter_mut().find(|source| source.name == path) {
                Some(source) => source.is_on = true,
                None => self.sources.push(Source {
                    glyph: file_glyph(&path),
                    name: path,
                    is_on: true,
                }),
            }
        }
        cx.notify();
    }

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = text.trim_start_matches('?').trim();
        let named: Vec<String> = names_read(text)
            .into_iter()
            .map(|(_, name)| name.to_lowercase())
            .collect();
        let chosen = self.sources.iter().filter(|source| source.is_on);
        let chosen = chosen.map(|source| source.name.as_str());
        let chosen: Vec<&str> = chosen
            .filter(|name| !named.contains(&name.to_lowercase()))
            .collect();
        self.problem = match (text.is_empty(), chosen.is_empty() && named.is_empty()) {
            (true, _) => Some(tr("find-is-empty")),
            (_, true) => Some(tr("find-needs-documents")),
            _ => None,
        };
        cx.notify();
        if self.problem.is_some() {
            return;
        }
        let question = with_sources(text, &chosen);
        let columns = self.columns.read(cx).value();
        let columns = columns
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let columns: Vec<String> = columns.map(str::to_owned).collect();
        let table = self.table;
        let done = self.view.update(cx, |view, cx| {
            view.begin_find(table, &question, columns, window, cx)
        });
        match done {
            Ok(Ok(())) => self.close(window, cx),
            Ok(Err(why)) => self.problem = Some(why),
            Err(_) => {}
        }
    }
}

impl Render for FindBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let small = metrics::text_small(cx);
        let chip = |id: ElementId, name: SharedString| {
            div()
                .id(id)
                .aria_label(name.clone())
                .flex()
                .items_center()
                .gap(metrics::S4)
                .px(metrics::S6)
                .h(px(24.))
                .max_w_full()
                .rounded(metrics::RADIUS)
                .border_1()
                .border_color(p.border)
                .cursor_pointer()
                .hover(|chip| chip.bg(p.hover))
                .text_size(small)
                .child(div().min_w(Pixels::ZERO).truncate().child(name))
        };
        let sources = self.sources.iter().enumerate().map(|(index, source)| {
            let name: SharedString = file_name(&source.name).to_owned().into();
            let is_on = source.is_on;
            let (glyph, ink) = match is_on {
                true => (regular::CHECKMARK, p.accent_ink),
                false => (source.glyph, p.muted),
            };
            div().max_w_full().child(
                chip(("find-source", index).into(), name)
                    .role(Role::CheckBox)
                    .aria_toggled(is_on.into())
                    .flex_row_reverse()
                    .when(is_on, |chip| {
                        chip.bg(p.selection).border_color(p.accent.opacity(0.5))
                    })
                    .child(
                        div()
                            .flex_none()
                            .child(icon(glyph, metrics::SMALL_ICON, ink)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sources[index].is_on ^= true;
                        cx.notify();
                    })),
            )
        });
        let sources: Vec<_> = sources.collect();
        let add = chip("find-add".into(), Command::AddDocuments.label())
            .role(Role::Button)
            .on_click(cx.listener(|this, _, window, cx| {
                let to = cx.weak_entity();
                let view = this.view.clone();
                window.defer(cx, move |window, cx| {
                    let _ = view.update(cx, |view, cx| view.choose_documents(to, window, cx));
                });
            }));
        let field = |name: &str, field: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(metrics::S4)
                .child(label(tr(name), p, cx))
                .child(field)
        };
        let columns = match self.table {
            None => input(&self.columns, cx)
                .aria_label(tr("find-columns"))
                .into_any_element(),
            // The table has its own.
            Some(id) => {
                let view = self.view.upgrade();
                let names = view.map(|view| view.read(cx).columns_to_find(id));
                div().child(names.unwrap_or_default()).into_any_element()
            }
        };
        let preferences = &cx.global::<crate::Look>().assistants;
        let is_ready = cx.global::<Assistants>().used(preferences).is_some();
        surface("find-box", tr("find-rows-title"), 500., p, cx)
            .child(field(
                "find-what",
                Textarea::new(&self.text)
                    .aria_label(tr("find-what"))
                    .text_size(metrics::text(cx))
                    .into_any_element(),
            ))
            .child(field(
                "find-in",
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(metrics::S6)
                    .children(sources)
                    .child(add)
                    .into_any_element(),
            ))
            .child(field("find-columns", columns))
            .children(self.problem.clone().map(|problem| {
                div()
                    .text_size(small)
                    .text_color(CommandFamily::Red.color(p))
                    .child(problem)
            }))
            .child(
                div()
                    .flex()
                    .gap(metrics::S8)
                    .child(div().flex_1())
                    .child(
                        button("find-cancel", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        primary_button("find-find", p, cx)
                            .label_text(
                                match is_ready {
                                    true => tr("find-rows-now"),
                                    false => tr("ask-set-up"),
                                },
                                cx,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.find(window, cx))),
                    ),
            )
    }
}

impl BookView {
    /// The names of the columns that a document fills.
    fn columns_to_find(&self, id: Id) -> SharedString {
        let columns = self.book.section(id).map_or(&[][..], |s| s.columns());
        let there = self.records_of(id);
        let is_found = |number: u32| {
            there
                .as_ref()
                .is_none_or(|there| there.sought.columns.contains(&number))
        };
        let names = (1u32..).zip(columns).filter(|(number, column)| {
            is_found(*number)
                && !column.is_calculated()
                && column.question.is_none()
                && !column.typed().is_file()
        });
        let names: Vec<&str> = names.map(|(_, column)| column.name.as_str()).collect();
        names.join(", ").into()
    }
}
