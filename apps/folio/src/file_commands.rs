use std::{
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};

use fluent_bundle::FluentArgs;
use folio_package::{CommentThread, FolioDocument, PartKind};

use gpui_kit::{component::scroll::ScrollableElement, prelude::*, *};
use sheet_format::TabFile;
use shell::{
    statistics,
    templates::{Template, Templates},
};

use crate::{
    chrome::{ButtonLabel, banner, button},
    diagnostics::{
        damage, powerpoint_export_key, powerpoint_export_loss, powerpoint_import_key,
        powerpoint_import_loss, word_loss, word_loss_key,
    },
    documents::{DocumentView, Location, StagedFolio, TextKind},
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    preferences::document_dialog_directory,
    ui_assets::regular,
    workspace::{Overlay, Workspace},
};

pub(crate) fn choose_paths(
    cx: &App,
    options: PathPromptOptions,
) -> impl Future<Output = gpui_kit::Result<Vec<PathBuf>>> + use<> {
    let paths = cx.prompt_for_paths(options);
    async move { Ok(paths.await.ok().transpose()?.flatten().unwrap_or_default()) }
}

pub(crate) fn choose_destination(
    window: &Window,
    cx: &App,
    directory: &Path,
    name: Option<&str>,
    extension: &'static str,
) -> impl Future<Output = gpui_kit::Result<Option<PathBuf>>> + use<> {
    let path = prompt_for_new_path(window, cx, directory, name, extension);
    async move {
        Ok(path.await?.map(|mut path| {
            if path.extension().is_none() {
                path.set_extension(extension);
            }
            path
        }))
    }
}

#[cfg(any(test, not(target_os = "windows")))]
fn prompt_for_new_path(
    _: &Window,
    cx: &App,
    directory: &Path,
    name: Option<&str>,
    _: &'static str,
) -> impl Future<Output = gpui_kit::Result<Option<PathBuf>>> + use<> {
    let path = cx.prompt_for_new_path(directory, name);
    async move { Ok(path.await.ok().transpose()?.flatten()) }
}

/// GPUI's own window offers only "All files" on Windows. The tests answer that one.
#[cfg(all(target_os = "windows", not(test)))]
fn prompt_for_new_path(
    window: &Window,
    _: &App,
    directory: &Path,
    name: Option<&str>,
    extension: &'static str,
) -> impl Future<Output = gpui_kit::Result<Option<PathBuf>>> + use<> {
    let kind = tr(match extension {
        "folio" => key("save-type-folio"),
        "pdf" => key("save-type-pdf"),
        "docx" => key("save-type-word"),
        "md" => key("save-type-markdown"),
        "xlsx" => key("save-type-excel"),
        "pptx" => key("save-type-powerpoint"),
        "csv" => key("save-type-csv"),
        _ => key("save-type-text"),
    });
    let file = rfd::AsyncFileDialog::new()
        .set_parent(window)
        .set_directory(directory)
        .set_file_name(name.unwrap_or_default())
        .add_filter(kind, &[extension])
        .save_file();
    async move { Ok(file.await.map(|file| file.path().to_owned())) }
}

/// The kind of a file in the statistics, which never have its name.
pub(crate) fn kind_of(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|ext| ext.to_str());
    let kinds = [
        "folio", "fdoc", "fsheet", "fslides", "md", "txt", "xlsx", "xlsm", "csv", "pdf",
    ];
    match kinds
        .into_iter()
        .find(|kind| extension.is_some_and(|ext| ext.eq_ignore_ascii_case(kind)))
    {
        Some(kind) => kind,
        None if is_word_path(path) => "docx",
        None if is_powerpoint_path(path) => "pptx",
        None => "other",
    }
}

/// Counts a file that was opened, saved or exported since `started`.
pub(crate) fn count_file(what: &'static str, path: &Path, started: Instant) {
    let bytes = path.metadata().ok().map(|file| file.len());
    statistics::count_file(what, kind_of(path), bytes, started.elapsed());
}

/// Files that open as a folio of their own.
pub(crate) fn is_import(path: &Path) -> bool {
    is_word_path(path)
        || is_powerpoint_path(path)
        || crate::documents::is_document_file(path)
        || sheet_view::is_sheet_file(path)
}

pub(crate) fn read_word(path: &Path) -> io::Result<folio_docx::Import> {
    folio_docx::import(&fs::read(path)?).map_err(io::Error::other)
}

pub(crate) fn is_word_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        // The same package, as a template or with macros, which stay behind.
        ["docx", "docm", "dotx", "dotm"]
            .iter()
            .any(|word| ext.eq_ignore_ascii_case(word))
    })
}

pub(crate) fn is_powerpoint_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["pptx", "pptm", "potx", "potm", "ppsx", "ppsm"]
            .iter()
            .any(|own| ext.eq_ignore_ascii_case(own))
    })
}

pub(crate) fn read_powerpoint(
    path: &Path,
    is_taken: &dyn Fn(&str) -> bool,
) -> io::Result<slide_powerpoint::Import> {
    slide_powerpoint::import(&fs::read(path)?, is_taken).map_err(io::Error::other)
}

/// What is not as it was. None if everything is.
pub(crate) fn powerpoint_notice(import: &slide_powerpoint::Import) -> Option<ExchangeNotice> {
    for loss in &import.losses {
        statistics::count(&["lost", "pptx", "import", powerpoint_import_key(loss)]);
    }
    let messages: Vec<_> = import.losses.iter().map(powerpoint_import_loss).collect();
    (!messages.is_empty()).then(|| ExchangeNotice::new(key("powerpoint-imported"), messages))
}

fn word_notice(import: &folio_docx::Import) -> Option<ExchangeNotice> {
    for loss in &import.losses {
        statistics::count(&["lost", "docx", "import", word_loss_key(loss)]);
    }
    let messages: Vec<_> = import.losses.iter().map(word_loss).collect();
    (!messages.is_empty()).then(|| ExchangeNotice::new(key("word-imported"), messages))
}

/// What an Office file has that Folio did not take from it, and that is gone
/// when another file takes its place.
fn not_taken(path: &Path) -> Vec<SharedString> {
    let words = if is_word_path(path) {
        read_word(path).map(|import| import.losses.iter().map(word_loss).collect())
    } else if is_powerpoint_path(path) {
        read_powerpoint(path, &|_| false)
            .map(|import| import.losses.iter().map(powerpoint_import_loss).collect())
    } else {
        Ok(sheet_view::not_taken(path))
    };
    words.unwrap_or_default()
}

/// Asks before the place of an Office file is taken that has something Folio
/// does not have. The window of the system has asked already about any other.
pub(crate) async fn may_replace(path: &Path, cx: &mut AsyncWindowContext) -> bool {
    const SHOWN: usize = 6;
    let lost = cx.background_spawn({
        let path = path.to_owned();
        async move { not_taken(&path) }
    });
    let lost = lost.await;
    if lost.is_empty() {
        return true;
    }
    let mut detail = vec![tr("replace-loses").to_string()];
    detail.extend(lost.iter().take(SHOWN).map(|one| format!("• {one}")));
    if lost.len() > SHOWN {
        let mut args = FluentArgs::new();
        args.set("count", lost.len() - SHOWN);
        detail.push(tr_args("replace-loses-more", &args).to_string());
    }
    let mut args = FluentArgs::new();
    args.set("name", crate::documents::path_name(path).to_string());
    let answer = cx.update(|window, cx| {
        window.prompt(
            PromptLevel::Warning,
            &tr_args("replace-title", &args),
            Some(&detail.join("\n")),
            &[
                PromptButton::ok(tr("replace-anyway")),
                PromptButton::cancel(tr("cancel")),
            ],
            cx,
        )
    });
    match answer {
        Ok(answer) => answer.await == Ok(0),
        Err(_) => false,
    }
}

pub(crate) struct ExchangeNotice {
    title: SharedString,
    pub messages: Vec<SharedString>,
}

impl ExchangeNotice {
    pub fn new(title: &str, messages: Vec<SharedString>) -> Self {
        Self {
            title: tr(title),
            messages,
        }
    }

    pub fn render(
        &self,
        p: Palette,
        cx: &Context<crate::document_view::DocumentView>,
    ) -> impl IntoElement {
        banner(p)
            .id("exchange-notice")
            .flex_nowrap()
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .flex()
                    .flex_col()
                    .gap(metrics::S4)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .id("exchange-messages")
                            .max_h(metrics::NOTICE_MAX_HEIGHT)
                            .overflow_y_scrollbar()
                            .scroll_bounce(true)
                            .text_color(p.muted)
                            .text_size(metrics::text_small(cx))
                            .children(
                                self.messages
                                    .iter()
                                    .cloned()
                                    .map(|message| div().child(message)),
                            ),
                    ),
            )
            .child(
                button("dismiss-exchange-notice", p, cx)
                    .label_text(tr("dismiss-notice"), cx)
                    .on_click(cx.listener(|document, _, _, cx| {
                        document.exchange_notice = None;
                        cx.notify();
                    })),
            )
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ExportFormat {
    Pdf,
    Word {
        comments: bool,
    },
    /// Word revisions from the tracked version to the current text.
    WordChanges {
        comments: bool,
    },
    PowerPoint,
    /// A copy without internal comments or anything the folio no longer uses.
    Folio {
        comments: bool,
        changes: bool,
    },
}

impl ExportFormat {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Word { .. } | Self::WordChanges { .. } => "docx",
            Self::PowerPoint => "pptx",
            Self::Folio { .. } => "folio",
        }
    }

    pub(crate) fn write(
        self,
        path: &Path,
        source: &str,
        resources: &crate::documents::DocumentResources,
        output: &crate::documents::OutputSources,
        text: TextKind,
        comments: &[CommentThread],
        author: &str,
    ) -> io::Result<ExchangeNotice> {
        require_extension(path, self.extension())?;
        if let Self::Folio { comments, changes } = self {
            let folio = resources.folio().ok_or(io::ErrorKind::NotFound)?;
            let fields =
                folio_format::Resources::fields(resources).ok_or(io::ErrorKind::NotFound)?;
            let threads = folio
                .documents()
                .iter()
                .map(|document| document.id().to_owned())
                .zip(output.comments(resources, comments)?)
                .collect();
            let authors = output.authors(folio);
            folio.write_sendable_copy(path, &output.open, fields, &threads, &authors, changes)?;
            return Ok(ExchangeNotice::new(key("folio-copy-exported"), Vec::new()));
        }
        let (bytes, messages, title) = match self {
            Self::Pdf => {
                let layout = output.pdf_layout(source, resources, text)?;
                (
                    layout.pdf().map_err(io::Error::other)?,
                    layout
                        .diagnostics()
                        .iter()
                        .map(crate::diagnostics::print_notice)
                        .collect(),
                    key("pdf-exported"),
                )
            }
            Self::PowerPoint => {
                let deck = slide_format::Deck::parse(source);
                let exported = output.with_windows(resources, |from| {
                    slide_powerpoint::export(&deck, from, comments)
                });
                let exported = exported.map_err(io::Error::other)?;
                for loss in &exported.losses {
                    statistics::count(&["lost", "pptx", "export", powerpoint_export_key(loss)]);
                }
                let losses = exported.losses.iter().map(powerpoint_export_loss);
                (exported.bytes, losses.collect(), key("powerpoint-exported"))
            }
            Self::Word { comments } | Self::WordChanges { comments } => {
                let documents = output.parse(source, resources)?;
                let input: Vec<_> = documents
                    .iter()
                    .map(|(file, document)| (file.as_deref(), document))
                    .collect();
                let threads = output.comments(resources, comments)?;
                let (exported, title) = if matches!(self, Self::Word { .. }) {
                    (
                        folio_docx::export_with_comments(&input, resources, &threads),
                        key("word-exported"),
                    )
                } else {
                    let tracked = resources
                        .folio()
                        .map(folio_package::Folio::tracked)
                        .transpose()?
                        .flatten()
                        .ok_or(io::ErrorKind::NotFound)?;
                    let earlier = tracked
                        .documents()
                        .iter()
                        .filter_map(|entry| {
                            let text = tracked.document_text(entry.id()).transpose()?;
                            Some((entry.file(), text))
                        })
                        .map(|(file, text)| Ok((Some(file), folio_format::parse(&text?))))
                        .collect::<io::Result<Vec<_>>>()?;
                    let mut removed = vec![Vec::new(); earlier.len()];
                    let mut added = vec![Vec::new(); documents.len()];
                    for (own, (file, document)) in added.iter_mut().zip(&documents) {
                        let folio = resources.folio().ok_or(io::ErrorKind::NotFound)?;
                        let file = file.as_deref();
                        let mut entries = folio.documents().iter();
                        let Some(entry) = entries.find(|entry| Some(entry.file()) == file) else {
                            continue;
                        };
                        let names = match output.open_authors.get(entry.file()) {
                            Some(names) => Some(names.clone()),
                            None => folio.change_authors(entry.id())?,
                        };
                        let Some(names) = names else { continue };
                        // The earlier version has its own file for the same document.
                        let mut before = tracked.documents().iter();
                        let before = before.find(|before| before.id() == entry.id());
                        let before = before.and_then(|before| {
                            let mut files = earlier.iter().map(|(file, _)| *file);
                            files.position(|file| file == Some(before.file()))
                        });
                        let text = before.map_or("", |at| earlier[at].1.source());
                        let [out, new] = names.whole_words(text, document.source());
                        *own = new;
                        if let Some(at) = before {
                            removed[at] = out;
                        }
                    }
                    let original = folio_docx::Original {
                        documents: &earlier
                            .iter()
                            .map(|(file, document)| (*file, document))
                            .collect::<Vec<_>>(),
                        resources: &tracked,
                        added: &added,
                        removed: &removed,
                        author,
                        date: &chrono::Utc::now()
                            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    };
                    (
                        folio_docx::export_redline(&input, resources, &threads, &original),
                        key("word-changes-exported"),
                    )
                };
                let exported = exported.map_err(io::Error::other)?;
                for loss in &exported.losses {
                    statistics::count(&["lost", "docx", "export", word_loss_key(loss)]);
                }
                (
                    exported.bytes,
                    exported.losses.iter().map(word_loss).collect(),
                    title,
                )
            }
            Self::Folio { .. } => unreachable!("written above"),
        };
        folio_package::write_file(path, &bytes)?;
        Ok(ExchangeNotice::new(title, messages))
    }
}

pub(crate) fn require_extension(path: &Path, extension: &str) -> io::Result<()> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
    {
        Ok(())
    } else {
        let mut args = FluentArgs::new();
        args.set("extension", extension);
        Err(io::Error::other(
            tr_args("file-extension-required", &args).to_string(),
        ))
    }
}

const TEMPLATES: &[(&str, Option<&str>, &[u8])] =
    include!(concat!(env!("OUT_DIR"), "/templates.rs"));

/// What a new folio can start from.
#[derive(Clone)]
pub(crate) enum Start {
    Document(PathBuf),
    Sheet(Rc<TabFile>),
}

fn starts() -> Vec<Template<Start>> {
    fn of<T>(template: Template<T>, start: fn(T) -> Start) -> Template<Start> {
        Template {
            name: template.name,
            description: template.description,
            glyph: template.glyph,
            value: start(template.value),
        }
    }
    let documents = templates().into_iter().map(|row| of(row, Start::Document));
    let sheets = sheet_view::templates().into_iter();
    documents
        .chain(sheets.map(|row| of(row, Start::Sheet)))
        .collect()
}

pub(crate) fn templates() -> Vec<Template<PathBuf>> {
    TEMPLATES
        .iter()
        .map(|(name, description, _)| Template {
            name: name.trim_end_matches(".folio").into(),
            description: description.map(SharedString::from),
            glyph: regular::DOCUMENT_TEXT,
            value: PathBuf::from(name),
        })
        .collect()
}

pub(crate) fn template_bytes(path: &Path) -> io::Result<&'static [u8]> {
    TEMPLATES
        .iter()
        .find(|(name, _, _)| Path::new(name) == path)
        .map(|&(_, _, bytes)| bytes)
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

impl Workspace {
    pub(crate) fn open_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_overlay_focus(window, cx);
        self.overlay = Some(Overlay::Templates(Templates::new(starts())));
        self.overlay_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn template_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(Overlay::Templates(templates)) = &mut self.overlay else {
            return false;
        };
        match key {
            "escape" => self.dismiss_overlay(window, cx),
            "enter" => {
                if let Some(template) = templates.selected() {
                    self.start_from(&template.value, window, cx);
                }
            }
            "up" | "down" => {
                templates.step(key == "down");
                cx.notify();
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn start_from(
        &mut self,
        start: &Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match start {
            Start::Document(path) => self.create_from_template(path.clone(), window, cx),
            Start::Sheet(sheet) => {
                self.dismiss_overlay(window, cx);
                self.new_from_sheet(sheet, window, cx);
            }
        }
    }

    pub(crate) fn create_from_template(
        &mut self,
        template: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlay(window, cx);
        let mut own = TEMPLATES.iter().map(|(name, _, _)| *name);
        if let Some(name) = own.find(|name| Path::new(name) == template) {
            statistics::count(&["template", name.trim_end_matches(".folio")]);
        }
        self.stage_folio(template, StagedFolio::from_template, window, cx);
    }

    /// Start a folio from a file, which stays as it is.
    pub(crate) fn stage_folio(
        &mut self,
        path: PathBuf,
        stage: fn(&Path, &Path) -> io::Result<StagedFolio>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recovery = self.recovery_directory();
        cx.spawn_in(window, async move |entity, cx| {
            let result = cx
                .background_spawn({
                    let path = path.clone();
                    async move { stage(&path, &recovery) }
                })
                .await;
            let _ = cx.update(|window, cx| {
                entity.update(cx, |workspace, cx| {
                    let before: Vec<_> = workspace.tabs.order().collect();
                    match result
                        .and_then(|stage| workspace.open_staged_folio(stage, None, window, cx))
                    {
                        Ok(()) => {
                            workspace.peek_at_new(&before);
                        }
                        Err(error) => workspace.file_error(&path, error, cx),
                    }
                })
            });
        })
        .detach();
    }

    pub(crate) fn open_staged_folio(
        &mut self,
        staging: StagedFolio,
        file: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let root = staging.path();
        let folio = folio_package::Folio::open(&root)?;
        let kind_of = |part: &FolioDocument| part.kind();
        let mut parts = folio.parts().iter();
        let is_sheet = match file {
            Some(file) => parts.any(|part| part.file() == file && kind_of(part) == PartKind::Sheet),
            None => {
                parts.all(|part| !matches!(kind_of(part), PartKind::Document | PartKind::Slides))
            }
        };
        if is_sheet {
            return self.open_staged_sheets(staging, file, window, cx);
        }
        // Not its cover, but the text.
        let file = file.unwrap_or(crate::documents::MAIN);
        let entry = (folio.parts().iter())
            .find(|entry| entry.file() == file)
            .or(folio.documents().first())
            .unwrap_or(&folio.parts()[0]);
        let location = Location::folio_document(root.clone(), entry.file());
        let tab = DocumentView::open(location, &self.recovery_directory(), window, cx)?;
        let staging = staging.with_number(self.next_untitled_number(cx));
        tab.update(cx, |view, cx| view.set_staging(Some(staging.into()), cx));
        self.expand_package(&root, cx);
        self.add_tab(tab, window, cx);
        Ok(())
    }

    /// A folio with one document, one sheet and one presentation.
    pub(crate) fn new_folio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stage = StagedFolio::with_one_of_each(&self.recovery_directory());
        self.open_new(stage, window, cx);
    }

    pub(crate) fn new_presentation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let recovery = self.recovery_directory();
        let stage = StagedFolio::with_slides(slide_format::NEW.as_bytes(), &recovery, None);
        self.open_new(stage, window, cx);
    }

    fn open_new(
        &mut self,
        stage: io::Result<StagedFolio>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = stage.and_then(|stage| self.open_staged_folio(stage, None, window, cx));
        if let Err(error) = shown {
            self.file_error(&self.recovery_directory(), error, cx);
        }
    }

    /// A Word or PowerPoint file as a new folio, with what is not as it was.
    pub(crate) fn open_office_path(&self, path: PathBuf, window: &Window, cx: &Context<Self>) {
        let recovery = self.recovery_directory();
        let started = Instant::now();
        cx.spawn_in(window, async move |entity, cx| {
            let result = cx
                .background_spawn({
                    let path = path.clone();
                    async move {
                        if is_word_path(&path) {
                            let import = read_word(&path)?;
                            let stage = StagedFolio::from_word(&import, &path, &recovery)?;
                            return Ok((stage, word_notice(&import)));
                        }
                        let import = read_powerpoint(&path, &|_| false)?;
                        let stage = StagedFolio::from_powerpoint(&import, &path, &recovery)?;
                        Ok((stage, powerpoint_notice(&import)))
                    }
                })
                .await;
            let _ = cx.update(|window, cx| {
                entity.update(cx, |workspace, cx| {
                    let shown = result.and_then(|(stage, notice)| {
                        workspace.open_staged_folio(stage, None, window, cx)?;
                        workspace.show_exchange_notice(notice, cx);
                        count_file("open", &path, started);
                        Ok(())
                    });
                    if let Err(error) = shown {
                        workspace.file_error(&path, error, cx);
                    }
                })
            });
        })
        .detach();
    }

    /// Says why a file does not open, and offers what can be read of a damaged folio.
    pub(crate) fn open_failed(
        &mut self,
        path: &Path,
        error: io::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_damaged = matches!(
            error.kind(),
            io::ErrorKind::InvalidData | io::ErrorKind::NotFound
        );
        self.file_error(path, error, cx);
        if !is_damaged || !crate::documents::is_package(path) {
            return;
        }
        let recovery = self.recovery_directory();
        let path = path.to_owned();
        cx.spawn_in(window, async move |entity, cx| {
            let repair = cx
                .background_spawn({
                    let path = path.clone();
                    async move { folio_package::repair(&std::fs::read(path)?) }
                })
                .await;
            // Without a repair, why it does not open is all there is to say.
            let Ok(Some(repair)) = repair else {
                return;
            };
            let answer = cx.update(|window, cx| {
                let mut args = FluentArgs::new();
                args.set("name", crate::documents::path_stem(&path).to_string());
                window.prompt(
                    PromptLevel::Warning,
                    &tr_args("repair-damaged", &args),
                    Some(&tr("repair-offer")),
                    &[
                        PromptButton::ok(tr("repair-open")),
                        PromptButton::cancel(tr("cancel")),
                    ],
                    cx,
                )
            });
            let Ok(answer) = answer else {
                return;
            };
            if answer.await != Ok(0) {
                return;
            }
            let _ = cx.update(|window, cx| {
                entity.update(cx, |workspace, cx| {
                    let opened = StagedFolio::from_repair(&repair, &path, &recovery)
                        .and_then(|stage| workspace.open_staged_folio(stage, None, window, cx));
                    match opened {
                        Ok(()) => workspace.show_repair(&repair, cx),
                        Err(error) => workspace.file_error(&path, error, cx),
                    }
                })
            });
        })
        .detach();
    }

    fn show_repair(&mut self, repair: &folio_package::Repair, cx: &mut Context<Self>) {
        let messages: Vec<_> = repair.found.iter().map(damage).collect();
        let notice = match messages.is_empty() {
            true => ExchangeNotice::new("repair-whole", messages),
            false => ExchangeNotice::new("repair-repaired", messages),
        };
        // Sheets have no place for a list.
        self.status = match self.tabs.active() {
            Some(_) => None,
            None => {
                let mut all = vec![notice.title.to_string()];
                all.extend(notice.messages.iter().map(ToString::to_string));
                Some(all.join(" ").into())
            }
        };
        self.show_exchange_notice(Some(notice), cx);
        cx.notify();
    }

    /// Above the document in front.
    pub(crate) fn show_exchange_notice(
        &self,
        notice: Option<ExchangeNotice>,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.active().filter(|_| notice.is_some()) {
            tab.update(cx, |document, cx| {
                document.exchange_notice = notice;
                cx.notify();
            });
        }
    }

    pub(crate) fn export_document(
        &mut self,
        format: ExportFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_book().is_some() {
            return self.export_sheet_pdf(window, cx);
        }
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let document = tab.read(cx);
        let text = document.text_kind();
        let can = match format {
            ExportFormat::Pdf => true,
            ExportFormat::PowerPoint => text == TextKind::Slides,
            _ => text == TextKind::Folio,
        };
        if !can || matches!(format, ExportFormat::WordChanges { .. }) && document.tracking.is_none()
        {
            return;
        }
        let folio_path = document
            .staged_folio
            .is_none()
            .then(|| document.folio_path())
            .flatten();
        let source_path = folio_path
            .as_deref()
            .or_else(|| document.path().filter(|_| document.staged_folio.is_none()));
        let directory = document_dialog_directory(
            source_path
                .and_then(Path::parent)
                .or_else(|| document.staged_folio.as_ref()?.source_folder())
                .or_else(|| self.tree.as_ref().map(|tree| tree.root.as_path())),
        );
        // One that is not saved yet has the name on its tab.
        let fallback = match &document.staged_folio {
            Some(staged) => staged.filename(),
            None => tr("untitled-filename"),
        };
        let filename = source_path
            .and_then(Path::file_name)
            .map(Path::new)
            .unwrap_or_else(|| Path::new(fallback.as_ref()))
            .with_extension(format.extension());
        // Keep the marked copy apart from a clean one.
        let filename = match filename.file_stem().and_then(|stem| stem.to_str()) {
            Some(stem)
                if matches!(
                    format,
                    ExportFormat::WordChanges { .. } | ExportFormat::Folio { .. }
                ) =>
            {
                let mut args = FluentArgs::new();
                args.set("name", stem);
                let name = if matches!(format, ExportFormat::Folio { .. }) {
                    key("folio-copy-filename")
                } else {
                    key("word-changes-filename")
                };
                PathBuf::from(tr_args(name, &args).as_ref()).with_extension(format.extension())
            }
            _ => filename,
        };
        let selection = choose_destination(
            window,
            cx,
            &directory,
            filename.to_str(),
            format.extension(),
        );
        cx.spawn_in(window, async move |entity, cx| {
            let path = match selection.await {
                Ok(Some(path)) => path,
                Err(error) => {
                    let _ = cx.update(|_, cx| {
                        entity.update(cx, |workspace, cx| {
                            workspace.file_error_detail(&directory, error.to_string(), cx);
                        })
                    });
                    return;
                }
                Ok(None) => return,
            };
            let is_office = !matches!(format, ExportFormat::Pdf | ExportFormat::Folio { .. });
            if is_office && !may_replace(&path, cx).await {
                return;
            }
            let Ok(Ok((resources, source, output, threads, author))) = cx.update(|_, cx| {
                entity.update(cx, |workspace, cx| {
                    let document = tab.read(cx);
                    (
                        document.resource_loader(cx),
                        document.editor.read(cx).snapshot().text(),
                        workspace.collect_output_sources(
                            document,
                            !matches!(format, ExportFormat::Pdf),
                            cx,
                        ),
                        document.comments.threads.clone(),
                        cx.global::<shell::settings::Interface>().comment_author(),
                    )
                })
            }) else {
                return;
            };
            let started = Instant::now();
            let result = cx
                .background_spawn({
                    let path = path.clone();
                    async move {
                        let resources = resources()?;
                        format.write(&path, &source, &resources, &output, text, &threads, &author)
                    }
                })
                .await;
            let _ = cx.update(|_, cx| {
                entity.update(cx, |workspace, cx| match result {
                    Ok(notice) => {
                        count_file("export", &path, started);
                        tab.update(cx, |document, cx| {
                            document.exchange_notice = Some(notice);
                            cx.notify();
                        })
                    }
                    Err(error) => workspace.file_error(&path, error, cx),
                })
            });
        })
        .detach();
    }
}
