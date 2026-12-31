//! Mail merge: one copy of a document for each row of a sheet of its folio.
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use folio_format::{Evaluation, Fields, Resources as _};
use gpui_kit::{
    base::TestTextExt as _,
    component::{
        Disableable,
        menu::{DropdownMenu, PopupMenuItem},
        scroll::ScrollableElement,
    },
    prelude::*,
    *,
};
use sheet_core::Book;
use sheet_links::letters::{self, Rows};
use sheet_view::BookView;
use shell::{
    palette::CommandFamily,
    panels::tools::segments,
    widgets::{MenuTrigger as _, primary_button},
};

use crate::{
    chrome::{ButtonLabel, button, icon},
    documents::{DocumentResources, DocumentView, OutputSources, TextKind},
    file_commands::{ExchangeNotice, ExportFormat, choose_destination, choose_paths},
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    preferences::document_dialog_directory,
    rooms::clean_name,
    ui_assets::regular,
    workspace::{Overlay, Workspace},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    OnePdf,
    Pdfs,
    Words,
    Print,
}

pub(crate) struct LetterDialog {
    tab: Entity<DocumentView>,
    view: Option<Entity<BookView>>,
    /// All that the sheets have rows of, and which of it was chosen.
    sources: Vec<Rows>,
    source: usize,
    /// The fields of the document, with the column that fills each.
    fields: Vec<(String, Option<usize>)>,
    documents: usize,
    format: Format,
    /// The column that names the files.
    named: usize,
    /// The row whose values are shown.
    row: usize,
    /// The rows that leave a field blank.
    blanks: Vec<usize>,
}

/// One copy: the name of its file and its fields.
struct Letter {
    name: String,
    fields: Fields,
}

impl LetterDialog {
    fn rows(&self) -> &Rows {
        &self.sources[self.source]
    }

    fn is_ready(&self) -> bool {
        !self.sources.is_empty() && !self.fields.is_empty()
    }

    fn chosen(&self) -> Vec<(String, usize)> {
        let fields = self.fields.iter();
        fields
            .filter_map(|(name, column)| Some((name.clone(), (*column)?)))
            .collect()
    }

    fn values<'a>(&self, cx: &'a App) -> std::borrow::Cow<'a, Fields> {
        self.tab.read(cx).field_values(cx)
    }

    fn book<'a>(&self, cx: &'a App) -> &'a Book {
        &self.view.as_ref().expect("a book with rows").read(cx).book
    }

    /// Finds the columns for the fields of a source that was just chosen.
    fn match_columns(&mut self, cx: &App) {
        if !self.is_ready() {
            return;
        }
        let values = self.values(cx);
        let rows = &self.sources[self.source];
        for (name, column) in &mut self.fields {
            *column = rows.column_for(name, values.get(name));
        }
        (self.row, self.named) = (0, 0);
    }

    fn find_blanks(&mut self, cx: &App) {
        self.blanks.clear();
        if !self.is_ready() {
            return;
        }
        let (book, values, chosen) = (self.book(cx), self.values(cx), self.chosen());
        let rows = self.rows();
        let blanks = (0..rows.rows.len()).filter(|&row| {
            let filled = rows.fill(book, row, &values, &chosen).0;
            let mut chosen = chosen.iter();
            chosen.any(|(name, _)| filled.value(name).is_none())
        });
        self.blanks = blanks.collect();
    }

    /// Every copy, and what the rows cannot give.
    fn letters(&self, title: &str, cx: &App) -> (Vec<Letter>, BTreeSet<String>) {
        let (book, values, chosen) = (self.book(cx), self.values(cx), self.chosen());
        let rows = self.rows();
        let mut problems = BTreeSet::new();
        let letters = (0..rows.rows.len()).map(|row| {
            let (fields, wrong) = rows.fill(book, row, &values, &chosen);
            problems.extend(wrong);
            let mut text = rows.text(book, row, self.named);
            if text.is_empty() {
                text = (row + 1).to_string();
            }
            let name = format!("{} - {}", clean_name(title), clean_name(&text));
            Letter { name, fields }
        });
        (letters.collect(), problems)
    }

    /// What a field says in the row that is shown.
    fn shown(&self, cx: &App) -> Vec<Result<SharedString, SharedString>> {
        let (book, values) = (self.book(cx), self.values(cx));
        let (filled, _) = self.rows().fill(book, self.row, &values, &self.chosen());
        let mut evaluation = Evaluation::new(&filled);
        let blank = || Err(tr("letters-blank"));
        let shown = self.fields.iter().map(|(name, column)| {
            if let Some(column) = column {
                let kind = values.get(name).cloned().unwrap_or_default();
                let rows = self.rows();
                if let Err(problem) = rows.value(book, self.row, *column, kind.kind()) {
                    return Err(problem.into());
                }
            }
            let value = evaluation.field(name);
            value
                .display()
                .map_or_else(blank, |text| Ok(text.to_owned().into()))
        });
        shown.collect()
    }

    pub(crate) fn render(&self, p: Palette, cx: &Context<Workspace>) -> Div {
        let form = div()
            .flex()
            .flex_col()
            .gap(metrics::DIALOG_GAP)
            .p(metrics::DIALOG_PAD)
            .text_size(metrics::text(cx))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("letters-title")),
            );
        let cancel = |label| {
            button("letters-cancel", p, cx)
                .label_text(tr(label), cx)
                .on_click(cx.listener(|workspace, _, window, cx| {
                    workspace.dismiss_overlay(window, cx);
                }))
        };
        let actions = div().flex().justify_end().gap(metrics::S8);
        if !self.is_ready() {
            let missing = if self.sources.is_empty() {
                key("letters-no-rows")
            } else {
                key("letters-no-fields")
            };
            return form
                .child(div().text_color(p.muted).child(tr(missing)))
                .child(actions.child(cancel(key("letters-close"))));
        }
        let rows = self.rows();
        let count = rows.rows.len();
        let line = |label, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .w(metrics::SEND_LABEL_WIDTH)
                        .flex_shrink_0()
                        .text_color(p.muted)
                        .child(tr(label)),
                )
                .child(control)
        };
        let sources = self.sources.iter().map(|rows| rows.name.clone().into());
        let source = select(
            "letters-source".into(),
            tr("letters-source"),
            sources.collect(),
            Some(self.source),
            |dialog, source, cx| {
                dialog.source = source;
                dialog.match_columns(cx);
            },
            p,
            cx,
        );
        let number = |message, count: usize| {
            let mut args = FluentArgs::new();
            args.set("count", count);
            tr_args(message, &args)
        };
        let source = div()
            .flex()
            .items_center()
            .gap(metrics::S8)
            .child(source)
            .child(
                div()
                    .text_color(p.muted)
                    .child(number(key("letters-rows"), count)),
            );
        let formats = [
            (Format::OnePdf, key("letters-one-pdf")),
            (Format::Pdfs, key("letters-pdfs")),
            (Format::Words, key("letters-words")),
            (Format::Print, key("letters-print")),
        ]
        .map(|(format, name)| {
            use gpui_kit::component::Selectable;
            button(name, p, cx)
                .label_text(tr(name), cx)
                .selected(self.format == format)
                .toggled(self.format == format)
                .when(self.format == format, |button| button.bg(p.selection))
                .on_click(cx.listener(move |workspace, _, _, cx| {
                    workspace.change_letters(|dialog, _| dialog.format = format, cx);
                }))
        });
        let headings: Vec<SharedString> = {
            let columns = rows.columns.iter();
            columns.map(|column| column.name.clone().into()).collect()
        };
        let is_files = matches!(self.format, Format::Pdfs | Format::Words);
        let named = is_files.then(|| {
            let control = select(
                "letters-named".into(),
                tr("letters-named"),
                headings.clone(),
                Some(self.named),
                |dialog, column, _| dialog.named = column,
                p,
                cx,
            );
            line(key("letters-named"), control.into_any_element())
        });
        let step = |id, glyph, label, to: Option<usize>| {
            button(id, p, cx)
                .accessibility_label(tr(label))
                .tooltip(tr(label))
                .child(icon(glyph, metrics::ICON, p.muted))
                .disabled(to.is_none())
                .on_click(cx.listener(move |workspace, _, _, cx| {
                    if let Some(row) = to {
                        workspace.change_letters(|dialog, _| dialog.row = row, cx);
                    }
                }))
        };
        let mut place = FluentArgs::new();
        place.set("row", self.row + 1);
        place.set("count", count);
        let next = Some(self.row + 1).filter(|row| *row < count);
        let steps = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_color(p.muted)
                    .child(tr("letters-fields").test_text(tr("letters-fields"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .child(step(
                        "letters-previous",
                        regular::CHEVRON_LEFT,
                        key("letters-previous"),
                        self.row.checked_sub(1),
                    ))
                    .child(tr_args("letters-place", &place))
                    .child(step(
                        "letters-next",
                        regular::CHEVRON_RIGHT,
                        key("letters-next"),
                        next,
                    )),
            );
        let mut choices = vec![tr("letters-own")];
        choices.extend(headings);
        let shown = self.shown(cx);
        let fields = self.fields.iter().zip(shown).enumerate();
        let fields = fields.map(|(index, ((name, column), shown))| {
            let (color, text) = match shown {
                Ok(text) => (p.ink, text),
                Err(problem) => (CommandFamily::Orange.color(p), problem),
            };
            let control = select(
                ("letters-field", index).into(),
                name.clone().into(),
                choices.clone(),
                Some(column.map_or(0, |column| column + 1)),
                move |dialog, choice, _| dialog.fields[index].1 = choice.checked_sub(1),
                p,
                cx,
            );
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(metrics::S8)
                .px(metrics::S12)
                .py(metrics::S4)
                .when(index > 0, |row| {
                    row.border_t(metrics::SEPARATOR).border_color(p.border)
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .child(name.clone()),
                )
                .child(control)
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .text_color(color)
                        .child(text.clone().test_text(text)),
                )
        });
        let fields = div()
            .id("letters-fields")
            .max_h(metrics::PICKER_RESULTS_MAX_HEIGHT)
            .flex()
            .flex_col()
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .rounded(metrics::RADIUS)
            .overflow_y_scrollbar()
            .children(fields);
        let blank = self.blanks.iter().find(|row| **row > self.row);
        let blank = blank.or(self.blanks.first()).copied().map(|row| {
            div()
                .flex()
                .items_center()
                .gap(metrics::S8)
                .child(icon(
                    regular::WARNING,
                    metrics::ICON,
                    CommandFamily::Orange.color(p),
                ))
                .child(
                    div()
                        .flex_1()
                        .child(number(key("letters-blanks"), self.blanks.len())),
                )
                .child(
                    button("letters-show", p, cx)
                        .label_text(tr("send-show"), cx)
                        .text_color(p.accent_ink)
                        .on_click(cx.listener(move |workspace, _, _, cx| {
                            workspace.change_letters(|dialog, _| dialog.row = row, cx);
                        })),
                )
        });
        let whole = (self.documents > 1).then(|| {
            div()
                .text_color(p.muted)
                .child(number(key("letters-documents"), self.documents))
        });
        let make = if self.format == Format::Print {
            key("letters-print-all")
        } else {
            key("letters-make")
        };
        form.child(line(key("letters-source"), source.into_any_element()))
            .child(line(
                key("letters-format"),
                segments(p, formats).flex_1().into_any_element(),
            ))
            .children(named)
            .child(steps)
            .child(fields)
            .children(blank)
            .children(whole)
            .child(
                actions.child(cancel(key("cancel"))).child(
                    primary_button("letters-make", p, cx)
                        .label_text(number(make, count), cx)
                        .disabled(self.chosen().is_empty())
                        .on_click(cx.listener(|workspace, _, window, cx| {
                            workspace.make_letters(window, cx);
                        })),
                ),
            )
    }
}

/// A box that shows what is chosen and opens the choices.
fn select(
    id: ElementId,
    label: SharedString,
    options: Vec<SharedString>,
    current: Option<usize>,
    set: impl Fn(&mut LetterDialog, usize, &App) + Copy + 'static,
    p: Palette,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let workspace = cx.weak_entity();
    let shown = current.and_then(|current| options.get(current).cloned());
    button(id, p, cx)
        .w(metrics::SETTINGS_SELECT_WIDTH)
        .flex_shrink_0()
        .border(metrics::SEPARATOR)
        .border_color(p.border)
        .accessibility_label(label)
        .child(
            div()
                .flex()
                .items_center()
                .w_full()
                .gap(metrics::ICON_GAP)
                .text_size(metrics::text(cx))
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .child(shown.unwrap_or_default()),
                )
                .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted)),
        )
        .menu_trigger()
        .dropdown_menu(move |menu, window, _| {
            let menu = shell::widgets::tall_menu(menu, window);
            options
                .iter()
                .enumerate()
                .fold(menu, |menu, (index, label)| {
                    let workspace = workspace.clone();
                    let item = PopupMenuItem::new(label.clone()).checked(current == Some(index));
                    menu.item(item.on_click(move |_, _, cx| {
                        let change = |workspace: &mut Workspace, cx: &mut Context<Workspace>| {
                            workspace.change_letters(|dialog, cx| set(dialog, index, cx), cx);
                        };
                        workspace.update(cx, change).ok();
                    }))
                })
        })
}

/// The path of a file that is not there yet, and that is none of the `taken`.
fn free_path(folder: &Path, name: &str, extension: &str, taken: &mut BTreeSet<String>) -> PathBuf {
    let more = (2..).map(|number| format!("{name} {number}"));
    let mut names = [name.to_owned()].into_iter().chain(more);
    names
        .find_map(|name| {
            let file = format!("{name}.{extension}");
            let path = folder.join(&file);
            // The names of files on a Mac and on Windows have no case.
            (!path.exists() && taken.insert(file.to_lowercase())).then_some(path)
        })
        .expect("one is free")
}

/// What is made of the copies, without the window.
struct Work {
    letters: Vec<Letter>,
    source: String,
    output: OutputSources,
}

impl Work {
    fn layouts(
        self,
        mut resources: DocumentResources,
    ) -> io::Result<Vec<folio_print::PrintLayout>> {
        let mut layouts = Vec::with_capacity(self.letters.len());
        for letter in self.letters {
            resources = resources.with_fields(Some(Arc::new(letter.fields)));
            let mut layout = self
                .output
                .pdf_layout(&self.source, &resources, TextKind::Folio)?;
            // The next copy does not start on the back of this one.
            if resources.fields().is_some_and(Fields::two_sided) {
                layout.end_on_back();
            }
            layouts.push(layout);
        }
        Ok(layouts)
    }

    fn one_pdf(self, resources: DocumentResources, path: &Path) -> io::Result<()> {
        let layouts = self.layouts(resources)?;
        let pdf = folio_print::pdf_of(&layouts).map_err(io::Error::other)?;
        folio_package::write_file(path, &pdf)
    }

    fn files(
        self,
        mut resources: DocumentResources,
        folder: &Path,
        format: ExportFormat,
    ) -> io::Result<()> {
        let mut taken = BTreeSet::new();
        for letter in self.letters {
            let path = free_path(folder, &letter.name, format.extension(), &mut taken);
            resources = resources.with_fields(Some(Arc::new(letter.fields)));
            format.write(
                &path,
                &self.source,
                &resources,
                &self.output,
                TextKind::Folio,
                &[],
                "",
            )?;
        }
        Ok(())
    }
}

impl Workspace {
    pub(crate) fn open_letters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let id = tab.entity_id();
        if tab.read(cx).text_kind() != TextKind::Folio {
            return;
        }
        let book = self.sheets_beside(id, window, cx);
        let view = book.and_then(|book| Some(self.book(book)?.view.clone()));
        if let Some(book) = book {
            self.forget_unshown_book(book, window, cx);
        }
        let sources = view.as_ref().map_or_else(Vec::new, |view| {
            let view = view.read(cx);
            letters::rows(&view.book, |id| view.book.rows_left_out(id).clone())
        });
        let names = self.fields_to_fill(id, cx);
        let output = self.output_sources(tab.read(cx), cx);
        let resources = tab.read(cx).resource_loader(cx)().ok();
        let documents = resources
            .as_ref()
            .and_then(DocumentResources::folio)
            .map_or(1, |folio| folio.documents().len().max(output.open.len()));
        let mut dialog = LetterDialog {
            tab,
            view,
            sources,
            source: 0,
            fields: names.into_iter().map(|name| (name, None)).collect(),
            documents,
            format: Format::OnePdf,
            named: 0,
            row: 0,
            blanks: Vec::new(),
        };
        // The one whose columns fill the most.
        let filled = |dialog: &mut LetterDialog, source| {
            dialog.source = source;
            dialog.match_columns(cx);
            dialog.chosen().len()
        };
        let sources = (0..dialog.sources.len()).rev();
        let best = sources.max_by_key(|source| filled(&mut dialog, *source));
        filled(&mut dialog, best.unwrap_or_default());
        dialog.find_blanks(cx);
        self.remember_overlay_focus(window, cx);
        self.overlay = Some(Overlay::Letters(dialog));
        self.overlay_focus.focus(window, cx);
        cx.notify();
    }

    fn change_letters(
        &mut self,
        change: impl FnOnce(&mut LetterDialog, &App),
        cx: &mut Context<Self>,
    ) {
        if let Some(Overlay::Letters(dialog)) = &mut self.overlay {
            change(dialog, cx);
            dialog.find_blanks(cx);
            cx.notify();
        }
    }

    fn make_letters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Letters(dialog)) = &self.overlay else {
            return;
        };
        let tab = dialog.tab.clone();
        let document = tab.read(cx);
        let title = Self::folio_name(document).unwrap_or_else(|| document.title.clone());
        let (letters, problems) = dialog.letters(&title, cx);
        let format = dialog.format;
        let count = letters.len();
        let resources = document.resource_loader(cx);
        let work = Work {
            letters,
            source: document.editor.read(cx).snapshot().text(),
            output: self.collect_output_sources(document, format == Format::Words, cx),
        };
        let directory = document
            .path()
            .filter(|_| document.staged_folio.is_none())
            .and_then(Path::parent);
        let tree = self.tree.as_ref().map(|tree| tree.root.as_path());
        let directory = document_dialog_directory(directory.or(tree));
        self.dismiss_overlay(window, cx);
        let format = match format {
            Format::Print => {
                let layouts = move || work.layouts(resources()?);
                return self.print(title, layouts, window, cx);
            }
            Format::OnePdf => None,
            Format::Pdfs => Some(ExportFormat::Pdf),
            Format::Words => Some(ExportFormat::Word { comments: false }),
        };
        let file = format!("{title}.pdf");
        let file = format
            .is_none()
            .then(|| choose_destination(window, cx, &directory, Some(&file), "pdf"));
        let folder = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("letters-folder")),
        };
        let folder = format.map(|_| choose_paths(cx, folder));
        cx.spawn_in(window, async move |entity, cx| {
            let path = match (file, folder) {
                (Some(file), _) => file.await,
                (_, Some(folder)) => folder.await.map(|paths| paths.into_iter().next()),
                (None, None) => return,
            };
            let path = match path {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(error) => {
                    let show = |workspace: &mut Self, cx: &mut Context<Self>| {
                        workspace.file_error_detail(&directory, error.to_string(), cx);
                    };
                    entity.update(cx, show).ok();
                    return;
                }
            };
            let to = path.clone();
            let made = cx.background_spawn(async move {
                let resources = resources()?;
                match format {
                    Some(format) => work.files(resources, &to, format),
                    None => work.one_pdf(resources, &to),
                }
            });
            let made = made.await;
            entity
                .update(cx, |workspace, cx| match made {
                    Ok(()) => tab.update(cx, |document, cx| {
                        let mut args = FluentArgs::new();
                        args.set("count", count);
                        args.set("path", path.to_string_lossy());
                        let mut messages = vec![tr_args("letters-made-in", &args)];
                        messages.extend(problems.into_iter().map(SharedString::from));
                        document.exchange_notice =
                            Some(ExchangeNotice::new(key("letters-made"), messages));
                        cx.notify();
                    }),
                    Err(error) => workspace.file_error(&path, error, cx),
                })
                .ok();
        })
        .detach();
    }
}
