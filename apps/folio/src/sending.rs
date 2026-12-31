//! The check before a folio leaves the machine: what is still wrong,
//! what goes with the copy, and what stays behind.
use std::io;

use fluent_bundle::FluentArgs;
use folio_format::{ClauseCounter, Resources, commands};
use folio_package::CommentThread;
use gpui_kit::{
    base::TestTextExt as _,
    component::{Disableable, Selectable, checkbox::Checkbox},
    prelude::*,
    *,
};
use shell::{palette::CommandFamily, panels::tools::segments, widgets::primary_button};

use crate::{
    chrome::{ButtonLabel, button, icon},
    documents::{DocumentResources, DocumentView, OutputSources, TextKind, parts_on_paper},
    file_commands::ExportFormat,
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    ui_assets::regular,
    workspace::{Overlay, Workspace},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Word,
    Pdf,
    Folio,
}

pub(crate) struct SendDialog {
    format: Format,
    comments: bool,
    changes: bool,
    report: Option<Result<Report, SharedString>>,
    scroll: ScrollHandle,
    _check: Task<()>,
}

/// What the check found in the live text of every document.
#[derive(Default)]
pub(crate) struct Report {
    pub problems: Vec<Problem>,
    pub comments: CommentCount,
    /// The name of the earlier version, while changes are tracked.
    pub tracked: Option<SharedString>,
    pub watermark: Option<SharedString>,
    pub support: Support,
}

/// What the export has of the Support of the folio.
#[derive(Default)]
pub(crate) enum Support {
    /// All that it has is also to be printed.
    #[default]
    Nothing,
    /// So many parts stay out.
    Out(usize),
    /// The name of the document that goes alone.
    Alone(SharedString),
}

/// The first place with this problem, and how many places share it.
pub(crate) struct Problem {
    pub message: SharedString,
    pub places: usize,
    /// Page setup has no place in the text.
    pub place: Option<Place>,
}

#[derive(Clone)]
pub(crate) struct Place {
    file: String,
    document: SharedString,
    line: usize,
    range: std::ops::Range<usize>,
    /// The offsets are in the editor's text, not in the stored bytes.
    open: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct CommentCount {
    pub sendable: usize,
    pub internal: usize,
    /// Shared, but resolved or no longer attached to any words.
    pub omitted: usize,
}

impl CommentCount {
    fn add(&mut self, threads: &[CommentThread], sendable: usize) {
        let shared = threads.iter().filter(|thread| thread.shared).count();
        self.sendable += sendable;
        self.internal += threads.len() - shared;
        self.omitted += shared - sendable;
    }
}

impl Report {
    fn check(
        source: &str,
        resources: &DocumentResources,
        output: &OutputSources,
        mut comments: CommentCount,
    ) -> io::Result<Self> {
        let layout = output.pdf_layout(source, resources, TextKind::Folio)?;
        let documents = output.parse(source, resources)?;
        let folio = resources.folio();
        let mut report = Self::default();
        let place = |file: Option<&str>, range: std::ops::Range<usize>| {
            let entry = folio?
                .documents()
                .iter()
                .find(|entry| Some(entry.file()) == file)?;
            let (_, document) = documents.iter().find(|(name, _)| name.as_deref() == file)?;
            let before = document.source().get(..range.start)?;
            Some(Place {
                file: entry.file().to_owned(),
                document: entry.name().to_owned().into(),
                line: before.matches('\n').count() + 1,
                range,
                open: output.open.contains_key(entry.file()),
            })
        };
        for diagnostic in layout.diagnostics() {
            let source = &diagnostic.source;
            report.add(
                crate::diagnostics::print_message(&diagnostic.kind),
                place(source.part.as_deref(), source.bytes.clone()),
            );
        }
        if let Some(fields) = resources.fields() {
            // The text's own blank fields are already listed.
            for name in fields.running_fields() {
                if fields.value(name).is_none()
                    && fields.get(name).and_then(|field| field.formula()).is_none()
                {
                    let kind = folio_print::DiagnosticKind::UnfilledField(name.to_owned());
                    report.add(crate::diagnostics::print_message(&kind), None);
                }
            }
            report.watermark = fields.watermark().map(|text| text.to_owned().into());

            let style = fields.numbering_style();
            let labels = crate::workspace::label_numbers(
                documents.iter().map(|(_, document)| document),
                resources.lists(),
                &style,
            );
            let mut counter = ClauseCounter::new(style);
            for (file, document) in &documents {
                if !resources.is_printed(file.as_deref()) {
                    document
                        .clauses()
                        .for_each(|clause| counter.advance(clause));
                    continue;
                }
                for issue in commands::numbering_issues_with(document, &counter, |label| {
                    labels.get(label).map(|(_, number)| number.clone())
                }) {
                    // The layout has already reported a missing target.
                    if issue.kind != commands::NumberingIssueKind::UnknownLabel {
                        report.add(
                            crate::find::numbering_message(issue.kind),
                            place(file.as_deref(), issue.range),
                        );
                    }
                }
                for clause in document.clauses() {
                    counter.advance(clause);
                }
            }
            let found = folio_format::terms(documents.iter().map(|(_, document)| document), fields);
            for term in &found.terms {
                if let Some(flag) = crate::terms::flag(term) {
                    // The second definition is the one to remove.
                    let definition = term.definitions.last().expect("a defined term");
                    let file = documents[definition.document].0.as_deref();
                    if !resources.is_printed(file) {
                        continue;
                    }
                    let mut args = FluentArgs::new();
                    args.set("term", term.name.as_str());
                    args.set("flag", flag);
                    report.add(
                        tr_args("send-term", &args),
                        place(file, definition.range.clone()),
                    );
                }
            }
        }
        if let Some(folio) = folio {
            for document in folio.documents() {
                if !output.open.contains_key(document.file()) {
                    let threads = folio.comments(document.id())?;
                    let text = folio.document_text(document.file())?;
                    let sendable = threads
                        .iter()
                        .filter(|thread| thread.is_sendable(&text))
                        .count();
                    comments.add(&threads, sendable);
                }
            }
            let out = parts_on_paper(resources);
            let out = out.filter(|part| part.is_support() && !part.is_printed());
            report.support = match resources.alone() {
                Some(alone) => {
                    let mut parts = folio.parts().iter();
                    let part = parts.find(|part| part.file() == alone);
                    let name = part.map_or(alone, |part| part.name());
                    Support::Alone(name.to_owned().into())
                }
                None => match out.count() {
                    0 => Support::Nothing,
                    count => Support::Out(count),
                },
            };
            report.tracked = folio
                .tracked()?
                .map(|version| version.label().to_owned().into());
        }
        report.comments = comments;
        Ok(report)
    }

    fn add(&mut self, message: SharedString, place: Option<Place>) {
        match self
            .problems
            .iter_mut()
            .find(|problem| problem.message == message)
        {
            Some(problem) => problem.places += 1,
            None => self.problems.push(Problem {
                message,
                places: 1,
                place,
            }),
        }
    }
}

impl SendDialog {
    fn has_changes(&self) -> bool {
        matches!(&self.report, Some(Ok(report)) if report.tracked.is_some())
    }

    fn sendable_comments(&self) -> usize {
        match &self.report {
            Some(Ok(report)) => report.comments.sendable,
            _ => 0,
        }
    }

    /// The export the current choices describe.
    fn export(&self) -> ExportFormat {
        let comments = self.comments;
        let changes = self.changes && self.has_changes();
        match self.format {
            Format::Pdf => ExportFormat::Pdf,
            Format::Word if changes => ExportFormat::WordChanges { comments },
            Format::Word => ExportFormat::Word { comments },
            Format::Folio => ExportFormat::Folio { comments, changes },
        }
    }

    /// What goes with the copy and what stays behind, under the current choices.
    fn notes(&self, report: &Report) -> Vec<(&'static str, CommandFamily, SharedString)> {
        let count = |message, count: usize| {
            let mut args = FluentArgs::new();
            args.set("count", count);
            tr_args(message, &args)
        };
        let name = |message, name: &SharedString| {
            let mut args = FluentArgs::new();
            args.set("name", name.as_ref());
            tr_args(message, &args)
        };
        let mut notes = Vec::new();
        let CommentCount {
            sendable,
            internal,
            omitted,
        } = report.comments;
        if internal > 0 {
            notes.push((
                regular::LOCK_CLOSED,
                CommandFamily::Orange,
                count(key("send-internal-comments"), internal),
            ));
        }
        if sendable > 0 {
            let included = self.comments && self.format != Format::Pdf;
            notes.push((
                regular::COMMENT,
                CommandFamily::Neutral,
                count(
                    if included {
                        key("send-shared-included")
                    } else {
                        key("send-shared-removed")
                    },
                    sendable,
                ),
            ));
        }
        if omitted > 0 {
            notes.push((
                regular::COMMENT,
                CommandFamily::Neutral,
                count(key("send-comments-omitted"), omitted),
            ));
        }
        if let Some(version) = &report.tracked {
            let message = match self.format {
                Format::Word if self.changes => key("send-changes-word"),
                Format::Folio if self.changes => key("send-changes-folio"),
                _ => key("send-changes-removed"),
            };
            notes.push((
                regular::DOCUMENT_EDIT,
                CommandFamily::Neutral,
                name(message, version),
            ));
        }
        if let Some(watermark) = &report.watermark {
            notes.push((
                regular::STAMP,
                CommandFamily::Neutral,
                name(key("send-watermark"), watermark),
            ));
        }
        notes
    }

    /// What is said of the Support of the folio.
    fn support(&self, report: &Report) -> Option<SharedString> {
        let mut args = FluentArgs::new();
        let message = match &report.support {
            Support::Nothing => return None,
            // The copy of a folio has all its documents.
            _ if self.format == Format::Folio => key("send-support-in-folio"),
            Support::Out(parts) => {
                args.set("count", *parts);
                key("send-support-out")
            }
            Support::Alone(document) => {
                args.set("name", document.as_ref());
                key("send-support-alone")
            }
        };
        Some(tr_args(message, &args))
    }

    /// `parts` are the choices of what goes in a PDF, where the folio has more than documents.
    pub(crate) fn render(&self, parts: Option<Div>, p: Palette, cx: &Context<Workspace>) -> Div {
        let label = |name| {
            div()
                .w(metrics::SEND_LABEL_WIDTH)
                .flex_shrink_0()
                .text_color(p.muted)
                .child(tr(name))
        };
        let formats = [
            (Format::Word, key("send-format-word")),
            (Format::Pdf, key("send-format-pdf")),
            (Format::Folio, key("send-format-folio")),
        ]
        .map(|(format, name)| {
            button(name, p, cx)
                .label_text(tr(name), cx)
                .selected(self.format == format)
                .toggled(self.format == format)
                .when(self.format == format, |button| button.bg(p.selection))
                .on_click(cx.listener(move |workspace, _, _, cx| {
                    workspace.change_send(|send| send.format = format, cx);
                }))
        });
        let pdf = self.format == Format::Pdf;
        let sendable = self.sendable_comments();
        let include = div()
            .flex()
            .flex_col()
            .gap(metrics::S8)
            .child(
                Checkbox::new("send-comments")
                    .label(tr("send-include-comments"))
                    .checked(self.comments && sendable > 0 && !pdf)
                    .disabled(sendable == 0 || pdf)
                    .on_change(cx.listener(|workspace, value: &bool, _, cx| {
                        workspace.change_send(|send| send.comments = *value, cx);
                    })),
            )
            .child(
                Checkbox::new("send-changes")
                    .label(tr("send-include-changes"))
                    .checked(self.changes && self.has_changes() && !pdf)
                    .disabled(!self.has_changes() || pdf)
                    .on_change(cx.listener(|workspace, value: &bool, _, cx| {
                        workspace.change_send(|send| send.changes = *value, cx);
                    })),
            );
        div()
            .flex()
            .flex_col()
            .gap(metrics::DIALOG_GAP)
            .p(metrics::DIALOG_PAD)
            .text_size(metrics::text(cx))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("send-title")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(label(key("send-format")))
                    .child(segments(p, formats).w(metrics::SEND_FORMATS_WIDTH)),
            )
            .child(div().flex().child(label(key("send-include"))).child(
                match parts.filter(|_| pdf) {
                    Some(parts) => parts.flex_1().min_w(Pixels::ZERO),
                    None => include,
                },
            ))
            .child(self.findings(p, cx))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(metrics::S8)
                    .child(
                        button("send-cancel", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.dismiss_overlay(window, cx)
                            })),
                    )
                    .child(
                        primary_button("send-export", p, cx)
                            .label_text(tr("send-export"), cx)
                            .disabled(!matches!(self.report, Some(Ok(_))))
                            .on_click(cx.listener(|workspace, _, window, cx| {
                                workspace.confirm_send(window, cx)
                            })),
                    ),
            )
    }

    fn findings(&self, p: Palette, cx: &Context<Workspace>) -> AnyElement {
        let row = |glyph, color: CommandFamily, text: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(metrics::S8)
                .px(metrics::S12)
                .py(metrics::S8)
                .child(icon(glyph, metrics::ICON, color.color(p)))
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .child(text.clone().test_text(text)),
                )
        };
        let report = match &self.report {
            None => {
                return row(
                    regular::HISTORY,
                    CommandFamily::Neutral,
                    tr("send-checking"),
                )
                .into_any_element();
            }
            Some(Err(error)) => {
                return row(regular::DISMISS_CIRCLE, CommandFamily::Red, error.clone())
                    .into_any_element();
            }
            Some(Ok(report)) => report,
        };
        let support = self.support(report).into_iter();
        let support = support.map(|text| row(regular::FOLDER, CommandFamily::Neutral, text));
        let mut rows: Vec<_> = support.map(IntoElement::into_any_element).collect();
        if report.problems.is_empty() {
            rows.push(
                row(
                    regular::CHECKMARK_CIRCLE,
                    CommandFamily::Green,
                    tr("send-no-problems"),
                )
                .into_any_element(),
            );
        }
        for (index, problem) in report.problems.iter().enumerate() {
            rows.push(
                row(
                    regular::DISMISS_CIRCLE,
                    CommandFamily::Orange,
                    problem.message.clone(),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(metrics::text_small(cx))
                        .text_color(p.muted)
                        .child(problem.location()),
                )
                .child(
                    button(("send-show", index), p, cx)
                        .label_text(tr("send-show"), cx)
                        .text_color(p.accent_ink)
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            workspace.show_send_problem(index, window, cx)
                        })),
                )
                .into_any_element(),
            );
        }
        rows.extend(
            self.notes(report)
                .into_iter()
                .map(|(glyph, color, text)| row(glyph, color, text).into_any_element()),
        );
        let list = div()
            .id("send-findings")
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .max_h(metrics::PICKER_RESULTS_MAX_HEIGHT)
            .overflow_y_scroll()
            .children(rows.into_iter().enumerate().map(|(index, row)| {
                div()
                    .flex_shrink_0()
                    .when(index > 0, |row| {
                        row.border_t(metrics::SEPARATOR).border_color(p.border)
                    })
                    .child(row)
            }));
        div()
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .rounded(metrics::RADIUS)
            .child(list)
            .into_any_element()
    }
}

impl Problem {
    fn location(&self) -> SharedString {
        let Some(place) = &self.place else {
            return tr("send-page-setup");
        };
        let mut args = FluentArgs::new();
        args.set("document", place.document.as_ref());
        args.set("line", place.line);
        args.set("more", self.places - 1);
        tr_args("send-place", &args)
    }
}

impl Workspace {
    /// The check over the live text of the active folio, ready to run anywhere.
    fn send_check(&self, cx: &App) -> Option<impl FnOnce() -> io::Result<Report> + Send + use<>> {
        let document = self.tabs.active()?.read(cx);
        let resources = document.resource_loader(cx);
        let source = document.editor.read(cx).snapshot().text();
        let output = self.output_sources(document, cx);
        let root = document.folio_path();
        let mut comments = CommentCount::default();
        for tab in self.tabs.entries() {
            let view = tab.read(cx);
            if root.is_some() && view.folio_path() == root {
                let editor = view.editor.read(cx);
                let raw = String::from_utf8(editor.bytes()).expect("UTF-8 editor");
                let sendable = view.comments.for_export(editor, &raw).len();
                comments.add(&view.comments.threads, sendable);
            }
        }
        Some(move || Report::check(&source, &resources()?, &output, comments))
    }

    /// Exports the pages. With sheets or presentations in the folio, what goes in is chosen first.
    pub(crate) fn export_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_text = |tab: &Entity<DocumentView>| tab.read(cx).text_kind() == TextKind::Folio;
        if self.tabs.active().is_some_and(is_text) && self.could_print_more(cx) {
            return self.open_send(Format::Pdf, window, cx);
        }
        self.export_document(ExportFormat::Pdf, window, cx);
    }

    fn start_send_check(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        let root = self.tabs.active()?.read(cx).folio_path();
        if let Some(root) = root {
            self.ready_for_paper(&root, window, cx);
        }
        let check = self.send_check(cx)?;
        let check = cx.background_spawn(async move { check() });
        Some(cx.spawn_in(window, async move |entity, cx| {
            let report = check.await;
            let _ = entity.update(cx, |workspace, cx| workspace.finish_send_check(report, cx));
        }))
    }

    /// Other parts go in the PDF than when it was checked.
    pub(crate) fn check_send_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(Overlay::Send(_)))
            && let Some(task) = self.start_send_check(window, cx)
        {
            self.change_send(
                |send| {
                    send.report = None;
                    send._check = task;
                },
                cx,
            );
        }
    }

    pub(crate) fn open_send(
        &mut self,
        format: Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(task) = self.start_send_check(window, cx) else {
            return;
        };
        self.remember_overlay_focus(window, cx);
        self.overlay = Some(Overlay::Send(SendDialog {
            format,
            comments: true,
            changes: false,
            report: None,
            scroll: ScrollHandle::new(),
            _check: task,
        }));
        self.overlay_focus.focus(window, cx);
        cx.notify();
    }

    fn change_send(&mut self, change: impl FnOnce(&mut SendDialog), cx: &mut Context<Self>) {
        if let Some(Overlay::Send(send)) = &mut self.overlay {
            change(send);
            cx.notify();
        }
    }

    fn finish_send_check(&mut self, report: io::Result<Report>, cx: &mut Context<Self>) {
        let report = report.map_err(|error| crate::diagnostics::file_diagnostic(&error).render());
        self.change_send(|send| send.report = Some(report), cx);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn stage_send_capture(
        &mut self,
        format: Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let report = self.send_check(cx).expect("capture document")();
        self.open_send(format, window, cx);
        self.finish_send_check(report, cx);
    }

    pub(crate) fn confirm_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Send(send)) = &self.overlay else {
            return;
        };
        let format = send.export();
        self.dismiss_overlay(window, cx);
        self.export_document(format, window, cx);
    }

    fn show_send_problem(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Send(send)) = &self.overlay else {
            return;
        };
        let Some(Ok(report)) = &send.report else {
            return;
        };
        let place = report.problems[index].place.clone();
        self.dismiss_overlay(window, cx);
        let Some(place) = place else {
            self.run(crate::commands::Command::Properties, window, cx);
            return;
        };
        let Some(root) = self.tabs.active().and_then(|tab| tab.read(cx).folio_path()) else {
            return;
        };
        self.show_range(&root, &place.file, place.range, place.open, window, cx);
    }

    #[cfg(test)]
    pub(crate) fn send_report(&self) -> Option<&Report> {
        match &self.overlay {
            Some(Overlay::Send(send)) => send.report.as_ref()?.as_ref().ok(),
            _ => None,
        }
    }
}
