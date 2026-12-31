use std::{
    cell::RefCell,
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use fluent_bundle::FluentArgs;
use folio_editor::{
    Editor, EditorAppearance, EditorEvent, FoldControls, FormattedOptions, PageStyle, RepeatHead,
    Selection, SpellingOptions,
};
use folio_format::{
    Cover, FieldValue, Fields, HouseStyle, Kind, OwnPages, PageFont, Resources, RunningPages,
};
use folio_package::{FileStamp, Folio, FolioDocument};
use gpui_kit::{
    component::{
        ActiveTheme,
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};

use crate::{
    agent::{Decision as AgentDecision, Proposals},
    chrome::{ButtonLabel, banner, button},
    commands::Command,
    comments::Comments,
    documents::StagedFolio,
    documents::{DocumentResources, Location, Mode, TextKind, path_name},
    find::Find,
    l10n::{key, tr, tr_args},
    metrics,
    output::{Output, Place, render_output},
    palette::Palette,
    preferences::{PIXELS_PER_POINT, ReadingWidth, Settings},
    recovery::{self, Draft},
    review::{Decision, Review, ReviewNotes},
    slides::Slides,
    syntax::{Count, Syntax},
    tables,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DiskStamp {
    #[default]
    Unchecked,
    Missing,
    Present(FileStamp),
}

impl DiskStamp {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        Ok(FileStamp::read(path)?.map_or(Self::Missing, Self::Present))
    }

    /// Puts a file that is ready in the place of this one, unless it is another one now.
    pub(crate) fn place(self, ready: &Path, path: &Path) -> io::Result<Option<Self>> {
        let expected = match self {
            Self::Unchecked => return Ok(None),
            Self::Missing => None,
            Self::Present(stamp) => Some(stamp),
        };
        let placed = publish::replace_observed(path, ready, expected)?;
        Ok(placed.map(Self::Present))
    }
}

pub(crate) struct DiskContent {
    bytes: Vec<u8>,
    fields: Option<Arc<Fields>>,
    resources: Option<DocumentResources>,
    comments: Option<io::Result<Vec<folio_package::CommentThread>>>,
}

pub(crate) struct DocumentView {
    pub editor: Entity<Editor>,
    pub syntax: Syntax,
    /// How many footnotes the document has.
    pub footnotes: usize,
    pub stuck_moves: RefCell<Option<crate::structure::StuckMoves>>,
    /// The alt text of the selected picture in the Format panel.
    pub picture_alt: Option<shell::panels::tools::TextField>,
    pub location: Option<Location>,
    pub staged_folio: Option<Arc<StagedFolio>>,
    pub file_drop_line: Option<Bounds<Pixels>>,
    pub title: SharedString,
    pub part_count: usize,
    pub folio_document_id: Option<String>,
    /// Prints on sideways pages.
    pub own_pages: OwnPages,
    pub cover: Option<Cover>,
    pub output_sources: crate::documents::OutputSources,
    /// The tables that the text repeats for.
    pub record_sources: BTreeSet<String>,
    pub dirty: bool,
    pub mode: Mode,
    /// The view to edit in, also while the output fills the window.
    pub text_mode: Mode,
    pub show_markup: bool,
    pub notice: Option<SharedString>,
    pub recovery_notice: Option<SharedString>,
    pub conflict: Option<DiskContent>,
    pub find: Option<Find>,
    pub review: Option<Review>,
    pub review_notes: ReviewNotes,
    /// What an assistant suggests here.
    pub suggestions: Proposals,
    /// The request whose suggestions it shows, which may be of another part.
    pub agent_holder: Weak<()>,
    pub comments: Comments,
    pub tracking: Option<crate::tracking::Tracking>,
    pub exchange_notice: Option<crate::file_commands::ExchangeNotice>,
    pub cleaning: Option<crate::cleaning::Cleaning>,
    pub footnote: Option<crate::footnote::FootnoteBox>,
    /// What is selected next gets the format that was copied.
    pub brush: bool,
    /// The slides that the text says, if it is a presentation.
    pub slides: Option<Box<Slides>>,
    /// Where the bar to dictate with stands.
    pub dictation_bar: shell::dictation::Stand,
    /// What somebody may do in the room of the folio, if it is in one. Then the room has what is
    /// done here, and there is nothing to save or to recover.
    pub role: Option<folio_room::Role>,
    /// Their name in that room.
    pub name: Option<SharedString>,
    pub output: Output,
    pub(crate) output_focus: FocusHandle,
    saved: Arc<[u8]>,
    pub last_saved: Option<Arc<[u8]>>,
    saved_fields: Option<Arc<Fields>>,
    disk: DiskStamp,
    restored: bool,
    recovery_path: PathBuf,
    recovery_task: Option<RecoveryTask>,
    _editor_subscription: Subscription,
}

struct RecoveryTask {
    write: Arc<RecoveryWrite>,
    task: Task<()>,
}

#[derive(Default)]
struct RecoveryWrite {
    latest: Mutex<Option<PendingRecovery>>,
    publishing: Mutex<()>,
}

type RecoverySnapshot = Box<dyn FnOnce() -> Draft + Send>;

struct PendingRecovery {
    snapshot: RecoverySnapshot,
    deadline: Instant,
}

impl RecoveryTask {
    fn cancel(self) {
        let _publishing = self.write.publishing.lock().unwrap();
        self.write.latest.lock().unwrap().take();
    }
}

fn recovery_executor(cx: &App) -> BackgroundExecutor {
    #[cfg(all(test, target_os = "macos"))]
    if let Some(probe) = cx.try_global::<crate::tests::save_recovery::RecoveryProbe>() {
        return probe.executor.clone();
    }
    cx.background_executor().clone()
}

impl DocumentView {
    pub fn open(
        location: Location,
        recovery: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> io::Result<Entity<Self>> {
        let (bytes, resources, stamp) = location.load()?;
        Ok(cx.new(|cx| {
            let mut document = Self::new(
                Some(location),
                &bytes,
                Some(resources),
                recovery,
                window,
                cx,
            );
            document.remember_save(bytes);
            document.disk = DiskStamp::Present(stamp);
            document
        }))
    }

    pub fn untitled(recovery: &Path, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(None, b"", None, recovery, window, cx)
    }

    pub fn restore(
        draft: &Draft,
        record: PathBuf,
        staging: Option<Arc<StagedFolio>>,
        window: &mut Window,
        cx: &mut App,
    ) -> io::Result<Entity<Self>> {
        let location = draft.location.clone().filter(|location| {
            if matches!(
                location,
                Location::FolioDocument { .. } | Location::Contents(_)
            ) {
                return true;
            }
            Location::destination(location.path().to_owned())
                .as_ref()
                .ok()
                == Some(location)
        });
        let mut disk = DiskStamp::default();
        let mut bytes = None;
        let mut resources = None;
        let mut notice = None;
        let location = location.and_then(|location| {
            match location.load() {
                Ok((loaded, loaded_resources, stamp)) => {
                    disk = DiskStamp::Present(stamp);
                    bytes = Some(loaded);
                    resources = Some(loaded_resources);
                    Some(location)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound && staging.is_none() => {
                    disk = DiskStamp::Missing;
                    Some(location)
                }
                Err(error) => {
                    // The draft has its own source. A removed member or a
                    // damaged archive must not prevent opening that text.
                    notice = Some(crate::diagnostics::file_error(
                        location.path(),
                        crate::diagnostics::file_diagnostic(&error).render(),
                    ));
                    None
                }
            }
        });
        let staging = staging.filter(|_| location.is_some());
        let recovered_fields = draft
            .fields
            .as_ref()
            .map(|files| {
                let files = files
                    .iter()
                    .map(|(entry, text)| (&**entry, text.as_bytes()));
                let fields = Fields::from_entries(files).map(Arc::new);
                fields.map_err(|(_, error)| io::Error::other(error))
            })
            .transpose()?;
        Ok(cx.new(|cx| {
            let mut document = Self::new(
                location,
                draft.source.as_bytes(),
                resources,
                record.parent().unwrap(),
                window,
                cx,
            );
            document.recovery_path = record;
            document.staged_folio = staging;
            document.sync_clipboard_folio(cx);
            document.disk = disk;
            if let Some(bytes) = bytes {
                let disk_fields = document.saved_fields.clone();
                let text_changed =
                    recovery::hash(&bytes) != draft.saved_hash && bytes != draft.source.as_bytes();
                let fields_changed = draft.saved_fields_hash.as_ref().is_some_and(|saved| {
                    disk_fields
                        .as_ref()
                        .is_some_and(|fields| recovery::hash(&fields.to_json()) != *saved)
                        && recovered_fields != disk_fields
                });
                let comments_changed = draft.saved_comments_hash.as_ref().is_some_and(|saved| {
                    &document.comments.saved_hash() != saved
                        && draft.comments.as_ref() != Some(&document.comments.saved)
                });
                if text_changed || fields_changed || comments_changed {
                    let comments = if document.comments.unreadable {
                        Err(io::Error::other(tr("comments-unreadable").to_string()))
                    } else {
                        Ok(document.comments.saved.clone())
                    };
                    document.conflict = Some(DiskContent {
                        bytes,
                        fields: disk_fields,
                        resources: None,
                        comments: Some(comments),
                    });
                } else {
                    document.remember_save(bytes);
                }
            } else if let Some(notice) = notice {
                document.notice = Some(notice);
            } else if disk == DiskStamp::Missing {
                document.notice = Some(tr("disk-deleted"));
            }
            if recovered_fields.is_some() {
                document.editor.update(cx, |editor, cx| {
                    editor.set_package_fields(recovered_fields, cx)
                });
            }
            if let Some(threads) = &draft.comments {
                document.comments.threads.clone_from(threads);
                document.comments.bind(&document.editor, cx);
            }
            document.restored = true;
            document.dirty = true;
            document
        }))
    }

    fn new(
        location: Option<Location>,
        bytes: &[u8],
        resources: Option<DocumentResources>,
        recovery: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (title, part_count, folio_document_id, own_pages, cover) =
            location.as_ref().map_or_else(
                || (tr("untitled"), 0, None, OwnPages::default(), None),
                |location| Self::document_details(location, resources.as_ref()),
            );
        let plain = matches!(location, Some(Location::File(_)));
        let is_slides = location
            .as_ref()
            .and_then(Location::document_file)
            .is_some_and(|file| crate::documents::is_slides(&file));
        // Only a document is Folio Text from its first line to its last.
        let is_document = !plain && !is_slides;
        let mode = if plain {
            Mode::PlainText
        } else {
            Mode::RichText
        };
        let editor = cx.new(|cx| {
            let mut editor = Editor::from_bytes(bytes, cx).expect("validated UTF-8");
            editor.set_accessible_names(
                tr("accessibility-plain-editor"),
                tr("accessibility-rich-editor"),
            );
            editor.set_accessible_structure(is_document, cx);
            editor
        });
        let saved_fields = resources
            .as_ref()
            .and_then(Resources::fields)
            .cloned()
            .map(Arc::new)
            .or_else(|| location.as_ref()?.package_path().map(|_| Arc::default()));
        let mut comments = Comments::default();
        comments.reset(
            Comments::load(location.as_ref(), resources.as_ref()),
            &editor,
            cx,
        );
        editor.update(cx, |editor, cx| {
            if is_document {
                editor.set_fold_controls(FoldControls {
                    icon_size: metrics::ICON,
                    gap: metrics::S4,
                    radius: metrics::RADIUS,
                    fold: tr("fold"),
                    unfold: tr("unfold"),
                    hidden_lines: |count| {
                        let mut args = FluentArgs::new();
                        args.set("count", count as i64);
                        tr_args("fold-hidden-lines", &args)
                    },
                });
            }
            editor.set_clipboard_folio(
                location
                    .as_ref()
                    .and_then(Location::package_path)
                    .map(Path::to_owned),
            );
            editor.set_drag_line_count_label(|count| {
                let mut args = FluentArgs::new();
                args.set("count", count as i64);
                tr_args("drag-card-more-lines", &args)
            });
            editor.set_missing_reference_label(crate::diagnostics::missing_reference);
            if let Some(resources) = resources {
                editor.set_resources(Some(Rc::new(resources)), cx);
            }
            if saved_fields.is_some() {
                editor.set_package_fields(saved_fields.clone(), cx);
            }
        });
        let source = editor.read(cx).snapshot().text();
        let mut syntax = Syntax::new(
            if is_document { &source } else { "" },
            cx.theme().is_dark(),
            &editor,
            cx,
        );
        if !is_document {
            syntax.words = source.split_whitespace().count();
        }
        let slides = is_slides.then(|| {
            let generation = editor.read(cx).snapshot().generation();
            Box::new(Slides::new(&source, generation, cx))
        });
        let footnotes = syntax.document.footnotes().count();
        let subscription = cx.subscribe_in(&editor, window, |view, editor, event, window, cx| {
            if let EditorEvent::Edited {
                edits,
                snapshot,
                is_received,
            } = event
            {
                if !view.is_document() {
                    view.syntax.words = snapshot.text().split_whitespace().count();
                    view.slides_edited(window, cx);
                } else {
                    let mut old_end = 0;
                    let mut new_end = 0;
                    for edit in edits {
                        let start = new_end + (edit.old.start - old_end);
                        let end = start + edit.old.len();
                        let replacement: String =
                            snapshot.text_for_range(edit.new.clone()).collect();
                        view.syntax.edit(start..end, &replacement, editor, cx);
                        old_end = edit.old.end;
                        new_end = edit.new.end;
                    }
                    view.footnotes = view.syntax.document.footnotes().count();
                    cx.emit(FolioSyntaxChanged);
                    view.see_records(cx);
                }
                view.refresh_dirty(cx);
                view.schedule_recovery(cx);
                view.search(false, window, cx);
                if view.role.is_none() {
                    view.follow_authors(edits, || snapshot.text(), cx);
                }
                if *is_received {
                    view.follow_footnote(edits, snapshot, window, cx);
                }
                view.refresh_review(cx);
                view.refresh_tracking_assets(false, cx);
            } else if matches!(event, EditorEvent::PointerSelected) {
                view.paint_look(window, cx);
            } else if matches!(event, EditorEvent::SelectionChanged) {
                view.show_found(window, cx);
            } else if let EditorEvent::TableRefused(reason) = event {
                view.notice = Some(tr(match reason {
                    folio_editor::TableRefusal::Boundaries => key("table-boundary-change"),
                    folio_editor::TableRefusal::Blocks => key("table-blocks"),
                }));
                cx.notify();
            } else if matches!(event, EditorEvent::FieldValuesChanged { .. }) {
                view.syntax.fields_changed();
                view.refresh_dirty(cx);
                if view.needs_recovery() {
                    if let Err(error) = view.checkpoint_recovery(cx) {
                        view.recovery_error(error, cx);
                        view.schedule_recovery(cx);
                    }
                } else {
                    view.schedule_recovery(cx);
                }
            } else if let EditorEvent::ReviewHistory {
                decision,
                redo,
                text_changed,
            } = event
            {
                if let Some(decision) = decision.downcast_ref::<Decision>()
                    && view
                        .review
                        .as_mut()
                        .is_some_and(|review| review.restore(decision, *redo))
                    && !text_changed
                {
                    view.refresh_review(cx);
                }
                if let Some(decision) = decision.downcast_ref::<AgentDecision>()
                    && view.suggestions.restore(decision, *redo)
                    && !text_changed
                {
                    view.refresh_review_marks(cx);
                }
            }
            cx.notify();
        });
        let view = cx.weak_entity();
        editor.update(cx, |editor, _| {
            editor.set_menu_items(move |menu, selected, table, window, cx| {
                let p = Palette::interface(cx);
                let item = |command: Command, enabled: bool| {
                    command.popup_item(command.label(), p).disabled(!enabled)
                };
                let of_ai = |menu: PopupMenu| {
                    menu.separator()
                        .item(item(Command::SummariseSelection, selected))
                        .item(item(Command::RewriteSelection, selected))
                };
                if !is_document {
                    let menu = menu.item(
                        PopupMenuItem::new(tr("select-all"))
                            .action(Box::new(folio_editor::command::SelectAll)),
                    );
                    let slides = view.upgrade().filter(|view| view.read(cx).is_slides());
                    let Some(slides) = slides else { return menu };
                    let can_comment = selected && slides.read(cx).comments_enabled();
                    let menu = menu
                        .separator()
                        .item(item(Command::RevealOnSlide, true))
                        .item(item(Command::NewComment, can_comment));
                    return match shell::local_ai::is_ready() {
                        true => of_ai(menu),
                        false => menu,
                    };
                }
                // Whether the link at the caret can change, and whether a picture is chosen.
                let (link, has_picture) = view.upgrade().map_or((None, false), |view| {
                    let view = view.read(cx);
                    let link = view.address(cx).map(|_| view.link_to_change(cx).is_some());
                    (link, view.editor.read(cx).has_selected_picture())
                });
                if has_picture {
                    let commands = [
                        Command::CropPicture,
                        Command::ResetPictureSize,
                        Command::EditPictureAlt,
                    ];
                    let menu = commands
                        .into_iter()
                        .fold(menu.separator(), |menu, command| {
                            menu.item(item(command, true))
                        });
                    let sides = [
                        Command::AlignLeft,
                        Command::AlignCenter,
                        Command::AlignRight,
                    ];
                    return sides
                        .into_iter()
                        .fold(menu.separator(), |menu, command| {
                            menu.item(item(command, true))
                        })
                        .separator()
                        .item(item(Command::NewComment, true));
                }
                let menu = match table {
                    Some(table) => tables::table_menu(menu, table, &view, p, window, cx),
                    None => menu,
                };
                let menu = menu
                    .separator()
                    .item(item(Command::CopyLook, true))
                    .item(item(Command::PasteLook, true))
                    .when(selected && table.is_none(), |menu| {
                        menu.item(item(Command::TextToTable, true))
                    })
                    .separator()
                    .item(item(Command::NewComment, selected));
                let menu = match link {
                    Some(true) => menu
                        .item(item(Command::OpenLink, true))
                        .item(Command::InsertLink.popup_item(tr("edit-link"), p))
                        .item(item(Command::RemoveLink, true)),
                    Some(false) => menu.item(item(Command::OpenLink, true)),
                    None => menu.item(item(Command::InsertLink, true)),
                };
                let menu = menu.item(item(Command::GoToDefinition, true));
                match shell::local_ai::is_ready() {
                    true => of_ai(menu),
                    false => menu,
                }
            });
        });
        static NEXT_DRAFT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let timestamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let sequence = NEXT_DRAFT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            editor,
            syntax,
            footnotes,
            stuck_moves: RefCell::default(),
            picture_alt: None,
            location,
            staged_folio: None,
            file_drop_line: None,
            title,
            part_count,
            folio_document_id,
            own_pages,
            cover,
            output_sources: Default::default(),
            record_sources: Default::default(),
            dirty: false,
            mode,
            text_mode: mode,
            show_markup: false,
            notice: comments.unreadable.then(|| tr("comments-unreadable")),
            recovery_notice: None,
            conflict: None,
            find: None,
            review: None,
            review_notes: ReviewNotes::default(),
            suggestions: Proposals::default(),
            agent_holder: Weak::new(),
            comments,
            tracking: None,
            exchange_notice: None,
            cleaning: None,
            footnote: None,
            brush: false,
            slides,
            dictation_bar: Default::default(),
            role: None,
            name: None,
            output: Output::default(),
            output_focus: cx.focus_handle().tab_stop(true),
            saved: Arc::from([]),
            last_saved: None,
            saved_fields,
            disk: DiskStamp::default(),
            restored: false,
            recovery_path: recovery.join(format!(
                "{timestamp}-{}-{sequence}.json",
                std::process::id()
            )),
            recovery_task: None,
            _editor_subscription: subscription,
        }
    }

    fn remember_save(&mut self, bytes: Vec<u8>) {
        self.saved = bytes.into();
        self.last_saved = Some(self.saved.clone());
    }

    pub fn start_review(&mut self, review: Review, window: &mut Window, cx: &mut Context<Self>) {
        self.review_notes = ReviewNotes::default();
        self.review = Some(review);
        self.refresh_review(cx);
        self.select_review(0, window, cx);
    }

    pub fn stop_review(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        self.review_notes = ReviewNotes::default();
        self.refresh_review_marks(cx);
        cx.notify();
    }

    pub(crate) fn refresh_review(&mut self, cx: &mut Context<Self>) {
        let plain = !self.is_document();
        if let Some(review) = &mut self.review {
            let editor = self.editor.read(cx);
            let source = plain.then(|| folio_format::parse(&editor.snapshot().text()));
            review.refresh(source.as_ref().unwrap_or(&self.syntax.document), editor);
            review.scroll.scroll_to_item(review.current);
        }
        if self.review.is_some() || self.suggestions.has_any() {
            self.refresh_review_marks(cx);
        }
    }

    pub(crate) fn refresh_review_marks(&mut self, cx: &mut Context<Self>) {
        let mut marks = self.suggestions.marks(self.editor.read(cx));
        if let Some(review) = &self.review {
            let comparison = review.items.iter().map(|item| &item.mark);
            if marks.is_empty() {
                marks.extend(comparison.cloned());
            } else {
                // Inline review takes disjoint ranges. Keep comparison decisions
                // available in Review, with agent proposals on top where they meet.
                let comparison = comparison
                    .filter(|item| {
                        let first = marks.partition_point(|mark| mark.range.end < item.range.start);
                        marks
                            .get(first)
                            .is_none_or(|mark| item.range.end < mark.range.start)
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                marks.extend(comparison);
                marks.sort_by_key(|mark| mark.range.start);
            }
        }
        self.editor
            .update(cx, |editor, cx| editor.set_review_marks(marks, cx));
    }

    pub fn select_review(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = &mut self.review
            && let Some(item) = review.items.get(index)
        {
            review.current = index;
            review.scroll.scroll_to_item(index);
            let range = item.range.clone();
            self.editor.update(cx, |editor, cx| {
                editor.set_selections(
                    vec![Selection {
                        anchor: range.start,
                        head: range.end,
                    }],
                    window,
                    cx,
                );
                editor.focus_handle(cx).focus(window, cx);
            });
        }
        cx.notify();
    }

    /// The change where the reader is, if there is one. The current one comes first where two meet.
    pub(crate) fn change_at_caret(&self, cx: &App) -> Option<usize> {
        let review = self.review.as_ref()?;
        let place = self.editor.read(cx).selections()[0].range();
        let is_here = |index: &usize| {
            review
                .items
                .get(*index)
                .is_some_and(|item| item.range.start <= place.end && place.start <= item.range.end)
        };
        let mut items = std::iter::once(review.current).chain(0..review.items.len());
        items.find(is_here)
    }

    pub fn move_review(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = &self.review
            && !review.items.is_empty()
        {
            let count = review.items.len();
            let index = (review.current + if forward { 1 } else { count - 1 }) % count;
            self.select_review(index, window, cx);
        }
    }

    pub fn decide_review(
        &mut self,
        accept: bool,
        all: bool,
        item: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode == Mode::Output {
            return;
        }
        let plain = !self.is_document();
        let Some(review) = &mut self.review else {
            return;
        };
        if let Some(index) = item {
            if index >= review.items.len() {
                return;
            }
            review.current = index;
        }
        let editor = self.editor.read(cx);
        let source = plain.then(|| folio_format::parse(&editor.snapshot().text()));
        if let Some((decision, edits)) = review.prepare(
            accept,
            all,
            source.as_ref().unwrap_or(&self.syntax.document),
            editor,
        ) {
            review.restore(&decision, true);
            let text_changed = !edits.is_empty();
            self.editor.update(cx, |editor, cx| {
                editor.apply_review_decision(edits, Rc::new(decision), window, cx);
                editor.focus_handle(cx).focus(window, cx);
            });
            if !text_changed {
                self.refresh_review(cx);
            }
            cx.notify();
        }
    }

    fn review_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tracking.is_some() {
            return;
        }
        let Some(conflict) = &self.conflict else {
            return;
        };
        match Review::new(tr("review-disk-version"), true, &conflict.bytes) {
            Ok(review) => {
                self.resolve_disk(false, window, cx);
                self.start_review(review, window, cx);
                cx.emit(DiskProposalOpened);
            }
            Err(error) => {
                let mut args = FluentArgs::new();
                args.set("error", error.to_string());
                self.notice = Some(tr_args("review-source-error", &args));
                cx.notify();
            }
        }
    }

    pub(crate) fn comments_for_save(&self, cx: &App) -> Option<Vec<folio_package::CommentThread>> {
        let editor = self.editor.read(cx);
        (!self.comments.unreadable).then(|| {
            self.comments
                .for_save(editor, !editor.matches_bytes(&self.saved))
        })
    }

    pub(crate) fn has_unsaved_fields(&self, cx: &App) -> bool {
        self.editor.read(cx).package_fields() != self.saved_fields.as_ref()
    }

    pub(crate) fn refresh_dirty(&mut self, cx: &App) {
        if self.role.is_some() {
            self.dirty = false;
            return;
        }
        let editor = self.editor.read(cx);
        self.dirty = self.restored
            || self.disk == DiskStamp::Missing
            || !editor.matches_bytes(&self.saved)
            || self.has_unsaved_fields(cx)
            || self.comments.dirty();
    }

    fn document_details(
        location: &Location,
        resources: Option<&DocumentResources>,
    ) -> (SharedString, usize, Option<String>, OwnPages, Option<Cover>) {
        let folio = resources.and_then(DocumentResources::folio);
        let file = location.document_file();
        let entry = folio
            .zip(file.as_deref())
            .and_then(|(folio, file)| folio.parts().iter().find(|entry| entry.file() == file));
        let name = match (entry, file) {
            (Some(entry), _) => entry.name().to_owned().into(),
            (None, Some(file)) => crate::documents::path_stem(Path::new(&file)),
            (None, None) => path_name(location.path()),
        };
        (
            name,
            folio.map_or(0, |folio| folio.parts().len()),
            entry.map(|entry| entry.id().to_owned()),
            entry.map(FolioDocument::pages).unwrap_or_default(),
            entry.and_then(FolioDocument::cover),
        )
    }

    fn sync_clipboard_folio(&self, cx: &mut App) {
        let path = self.folio_path();
        self.editor
            .update(cx, |editor, _| editor.set_clipboard_folio(path));
    }

    /// The page setup as it is for this document: the folio's, and what it has of its own.
    pub(crate) fn page_fields(&self, cx: &App) -> Fields {
        let mut fields = self.field_values(cx).into_owned();
        let own = [
            ("paper", self.own_pages.paper.map(|own| own.to_string())),
            ("margins", self.own_pages.margins.map(|own| own.to_string())),
        ];
        for (name, own) in own {
            if let Some(own) = own {
                fields
                    .set_field(name, FieldValue::text(&own))
                    .expect("a valid name");
            }
        }
        fields
    }

    /// Whether a document before this one has a header, or a footer, that goes on into it.
    pub(crate) fn has_running_before(&self, kind: Kind) -> bool {
        let file = self.document_file();
        let Some(folio) = self.folio_path().and_then(|path| Folio::open(&path).ok()) else {
            return false;
        };
        let documents = folio.documents().iter();
        let mut before = documents.take_while(|entry| Some(entry.file()) != file.as_deref());
        self.cover.is_none()
            && before.any(|entry| {
                let text = folio.document_text(entry.file()).unwrap_or_default();
                entry.cover().is_none()
                    && folio_format::parse(&text).blocks().any(|block| {
                        block.kind() == kind && block.running_pages() == RunningPages::All
                    })
            })
    }

    pub(crate) fn folio_path(&self) -> Option<PathBuf> {
        self.staged_folio
            .as_ref()
            .map(|staging| staging.path())
            .or_else(|| self.location.as_ref()?.package_path().map(Path::to_owned))
    }

    pub(crate) fn document_file(&self) -> Option<String> {
        self.location.as_ref().map_or_else(
            || {
                self.staged_folio
                    .as_ref()
                    .map(|_| crate::documents::MAIN.to_owned())
            },
            Location::document_file,
        )
    }

    pub(crate) fn stage_folio(&mut self, number: usize, cx: &mut App) -> io::Result<()> {
        if self.staged_folio.is_some() {
            return Ok(());
        }
        let (staging, folio) = StagedFolio::new(self.recovery_directory())?;
        self.title = folio.documents()[0].name().to_owned().into();
        self.part_count = folio.parts().len();
        self.folio_document_id = Some(folio.documents()[0].id().to_owned());
        self.staged_folio = Some(Arc::new(staging.with_number(number)));
        let clipboard_folio = self.folio_path();
        self.editor.update(cx, |editor, cx| {
            editor.set_clipboard_folio(clipboard_folio);
            let fields = editor
                .package_fields()
                .cloned()
                .unwrap_or_else(|| Arc::new(folio.fields().cloned().unwrap_or_default()));
            self.saved_fields = Some(fields.clone());
            editor.set_package_fields(Some(fields.clone()), cx);
            editor.set_resources(
                Some(Rc::new(
                    DocumentResources::of(folio).with_fields(Some(fields)),
                )),
                cx,
            );
        });
        Ok(())
    }

    pub(crate) fn template_stage(&self) -> Option<&StagedFolio> {
        self.staged_folio
            .as_deref()
            .filter(|stage| stage.template_directory().is_some())
    }

    pub(crate) fn has_unsaved_folio_changes(&self) -> bool {
        self.template_stage().is_some()
    }

    pub(crate) fn set_staging(
        &mut self,
        staging: Option<Arc<StagedFolio>>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.staged_folio.is_none() && staging.is_some();
        self.staged_folio = staging;
        self.sync_clipboard_folio(cx);
        if changed && let Err(error) = self.checkpoint_recovery(cx) {
            self.recovery_error(error, cx);
            self.schedule_recovery(cx);
        }
    }

    pub(crate) fn adopt_saved_folio(
        &mut self,
        location: Location,
        expected: FileStamp,
        cx: &mut App,
    ) -> io::Result<()> {
        let (bytes, resources, stamp) = location.load()?;
        if stamp != expected {
            return Err(folio_package::PackageError::ChangedOnDisk.into());
        }
        let fields = resources.fields().cloned().map(Arc::new);
        let comments = Comments::load(Some(&location), Some(&resources));
        if let Ok(threads) = comments {
            self.comments.saved(threads);
        }
        self.disk = DiskStamp::Present(stamp);
        self.remember_save(bytes);
        self.saved_fields = fields.clone();
        (
            self.title,
            self.part_count,
            self.folio_document_id,
            self.own_pages,
            self.cover,
        ) = Self::document_details(&location, Some(&resources));
        self.editor.update(cx, |editor, cx| {
            editor.set_package_fields(fields, cx);
            editor.set_resources(Some(Rc::new(resources)), cx);
        });
        self.location = Some(location);
        self.restored = false;
        self.conflict = None;
        self.notice = None;
        self.refresh_dirty(cx);
        self.output.refresh();
        let result = self.finish_recovery();
        self.staged_folio = None;
        self.sync_clipboard_folio(cx);
        result
    }

    pub(crate) fn finish_field_rename(
        &mut self,
        bytes: Vec<u8>,
        fields: Arc<Fields>,
        disk: DiskStamp,
        cx: &mut Context<Self>,
    ) {
        self.remember_save(bytes);
        self.saved_fields = Some(fields);
        self.disk = disk;
        self.restored = false;
        self.notice = None;
        self.refresh_dirty(cx);
        self.output.refresh();
        if self.has_unsaved_folio_changes() {
            self.schedule_recovery(cx);
        } else if let Err(error) = self.clear_recovery() {
            self.recovery_error(error, cx);
        }
        cx.notify();
    }

    pub(crate) fn text_kind(&self) -> TextKind {
        if self.is_plain_file() {
            TextKind::Plain
        } else if self.is_slides() {
            TextKind::Slides
        } else {
            TextKind::Folio
        }
    }

    /// Whether all of it is Folio Text.
    pub(crate) fn is_document(&self) -> bool {
        !self.is_plain_file() && !self.is_slides()
    }

    /// Whether it is no text, but the fields and the settings of a folio that has none.
    pub(crate) fn is_contents(&self) -> bool {
        matches!(self.location, Some(Location::Contents(_)))
    }

    pub(crate) fn is_plain_file(&self) -> bool {
        matches!(self.location, Some(Location::File(_)))
    }

    pub fn path(&self) -> Option<&Path> {
        self.location.as_ref().map(Location::path)
    }

    pub fn save(&mut self, new_path: Option<PathBuf>, cx: &mut App) -> io::Result<()> {
        let mut location = new_path
            .map(Location::destination)
            .transpose()?
            .or_else(|| self.location.clone())
            .expect("save destination");
        let moved = self.location.as_ref() != Some(&location);
        let journal = recovery::publish_directory(self.recovery_directory());
        let publisher = publish::Publisher::new(&journal);
        let publication;
        let editor = self.editor.read(cx);
        let mut fields = editor.package_fields().cloned();
        let write_fields = moved || self.disk == DiskStamp::Missing || fields != self.saved_fields;
        let text_changed = self.disk == DiskStamp::Missing || !editor.matches_bytes(&self.saved);
        let comments = (location.package_path().is_some() && !self.comments.unreadable)
            .then(|| self.comments.for_save(editor, text_changed));
        if moved {
            let bytes = editor.bytes();
            if matches!(location, Location::File(_)) != self.is_plain_file() {
                return Err(io::Error::other(tr("unsupported-path").to_string()));
            }
            if location.package_path().is_some() && fields.is_none() {
                fields = Some(Arc::default());
            }
            let saved = location.write_copy(
                self.location.as_ref(),
                &bytes,
                fields.as_deref(),
                comments.as_deref(),
                self.change_authors(&bytes),
                publisher,
            )?;
            if let Some(root) = location.package_path()
                && let Some(file) = self.document_file()
            {
                location = Location::folio_document(root.to_owned(), &file);
            }
            let (_, resources, stamp) = location.load()?;
            if stamp != saved.stamp {
                return Err(folio_package::PackageError::ChangedOnDisk.into());
            }
            (
                self.title,
                self.part_count,
                self.folio_document_id,
                self.own_pages,
                self.cover,
            ) = Self::document_details(&location, Some(&resources));
            self.editor.update(cx, |editor, cx| {
                editor.set_package_fields(fields.clone(), cx);
                editor.set_resources(Some(Rc::new(resources)), cx);
            });
            self.staged_folio = None;
            self.output.refresh();
            self.remember_save(bytes);
            self.disk = DiskStamp::Present(saved.stamp);
            publication = Some(saved);
        } else {
            let bytes = text_changed.then(|| editor.bytes());
            let updated_fields = if write_fields {
                fields.as_deref()
            } else {
                None
            };
            let expected = match self.disk {
                DiskStamp::Present(stamp) => Some(stamp),
                DiskStamp::Missing => None,
                DiskStamp::Unchecked => {
                    return Err(folio_package::PackageError::ChangedOnDisk.into());
                }
            };
            publication = location.write(
                bytes.as_deref(),
                updated_fields,
                comments.as_deref(),
                self.change_authors(bytes.as_deref().unwrap_or(&self.saved)),
                expected,
                publisher,
            )?;
            if let Some(saved) = &publication {
                self.disk = DiskStamp::Present(saved.stamp);
            }
            if let Some(bytes) = bytes {
                self.remember_save(bytes);
            }
        }
        if let Some(comments) = comments {
            self.comments.saved(comments);
        }
        self.saved_fields = fields;
        self.notice = publication.and_then(|saved| {
            recovery::publish_notice(
                location.path(),
                saved.conflict.as_deref(),
                saved.cleanup_error,
            )
        });
        self.location = Some(location);
        self.sync_clipboard_folio(cx);
        self.last_saved = Some(self.saved.clone());
        self.restored = false;
        self.dirty = false;
        self.conflict = None;
        self.finish_recovery()
    }

    pub fn check_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let before = self.disk;
        if self.role.is_some() {
            return false;
        }
        if let Err(error) = self.read_disk(window, cx) {
            let path = self
                .location
                .as_ref()
                .expect("checked document location")
                .path();
            self.notice = Some(crate::diagnostics::file_error(
                path,
                crate::diagnostics::file_diagnostic(&error).render(),
            ));
            cx.notify();
        }
        self.disk != before
    }

    pub fn read_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> io::Result<()> {
        self.update_disk(false, window, cx)
    }

    pub(crate) fn update_disk(
        &mut self,
        local_write: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        self.read_disk_generation(local_write, false, window, cx)
    }

    pub(crate) fn read_save_conflict(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        self.read_disk_generation(false, true, window, cx)
    }

    fn read_disk_generation(
        &mut self,
        local_write: bool,
        save_conflict: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let location = self.location.as_ref().filter(|_| self.role.is_none());
        let Some(location) = location else {
            return Ok(());
        };
        let stamp = DiskStamp::read(location.path())?;
        if stamp == self.disk && !save_conflict {
            return Ok(());
        }
        if stamp == DiskStamp::Missing {
            self.output.refresh();
            self.disk = stamp;
            self.dirty = true;
            self.conflict = None;
            self.notice = Some(tr("disk-deleted"));
            self.schedule_recovery(cx);
            cx.notify();
            return Ok(());
        }
        let (bytes, resources, stamp) = location.load()?;
        let stamp = DiskStamp::Present(stamp);
        let fields = resources.fields().cloned().map(Arc::new);
        let comments = Comments::load(Some(location), Some(&resources));
        let editor = self.editor.read(cx);
        if save_conflict
            || !self.is_plain_file() && (self.conflict.is_some() || !local_write && self.dirty)
        {
            self.conflict = Some(DiskContent {
                bytes,
                fields,
                resources: Some(resources),
                comments: Some(comments),
            });
            self.disk = stamp;
            cx.notify();
            return Ok(());
        }
        (
            self.title,
            self.part_count,
            self.folio_document_id,
            self.own_pages,
            self.cover,
        ) = Self::document_details(location, Some(&resources));
        let text_changed = bytes.as_slice() != self.saved.as_ref();
        let fields_changed = fields != self.saved_fields;
        let text_conflict = text_changed
            && !editor.matches_bytes(&bytes)
            && (self.restored || !editor.matches_bytes(&self.saved));
        let fields_conflict = fields_changed
            && editor.package_fields() != fields.as_ref()
            && (self.restored || editor.package_fields() != self.saved_fields.as_ref());
        self.editor.update(cx, |editor, cx| {
            editor.set_resources(Some(Rc::new(resources)), cx);
        });
        self.output.refresh();
        if text_changed && !text_conflict {
            self.reload_text(&bytes, window, cx)?;
            self.remember_save(bytes.clone());
        }
        if fields_changed && !fields_conflict {
            self.reload_fields(fields.clone(), cx);
        }
        if !fields_conflict {
            self.saved_fields = fields.clone();
        }
        let comments_changed = self.comments.disk_changed(&comments);
        let comments_conflict = comments_changed && self.comments.dirty();
        let comments = if !text_conflict
            && !comments_conflict
            && !self.comments.dirty()
            && (comments_changed || text_changed)
        {
            self.comments.reset(comments, &self.editor, cx);
            None
        } else {
            (comments_changed || text_conflict).then_some(comments)
        };
        self.conflict =
            (text_conflict || fields_conflict || comments_conflict).then_some(DiskContent {
                bytes,
                fields,
                resources: None,
                comments,
            });
        self.disk = stamp;
        self.refresh_dirty(cx);
        if self.conflict.is_none() {
            if text_changed || fields_changed || comments_changed {
                self.notice = Some(tr("disk-reloaded"));
            } else if self.notice.as_ref() == Some(&tr("disk-deleted")) {
                self.notice = None;
            }
            if !self.dirty {
                self.clear_recovery()?;
            }
        }
        if self.conflict.is_none()
            && self.folio_path().is_some()
            && !local_write
            && let Err(error) = self.load_tracking(cx)
        {
            self.tracking_error(&error);
        }
        cx.notify();
        Ok(())
    }

    /// The file that follows the room has something else than words now. Those are here already.
    pub(crate) fn follow_room_file(&mut self, cx: &mut Context<Self>) {
        let Some(location) = &self.location else {
            return;
        };
        // One that is gone from it goes from the window too.
        let Ok((_, resources, stamp)) = location.load() else {
            return;
        };
        (
            self.title,
            self.part_count,
            self.folio_document_id,
            self.own_pages,
            self.cover,
        ) = Self::document_details(location, Some(&resources));
        self.disk = DiskStamp::Present(stamp);
        self.editor.update(cx, |editor, cx| {
            editor.set_resources(Some(Rc::new(resources)), cx);
        });
        self.sync_clipboard_folio(cx);
        self.output.refresh();
        if let Err(error) = self.load_tracking(cx) {
            self.tracking_error(&error);
        }
        self.refresh_fixed(cx);
        cx.notify();
    }

    fn reload_text(
        &mut self,
        bytes: &[u8],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        self.editor
            .update(cx, |editor, cx| {
                editor.reload_bytes(bytes, None, window, cx)
            })
            .map_err(io::Error::other)
    }

    fn reload_fields(&mut self, fields: Option<Arc<Fields>>, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            let before = editor.package_fields().cloned();
            if before != fields {
                editor.set_package_fields(fields, cx);
                if let Some(before) = before {
                    editor.record_field_edit(before);
                }
            }
        });
    }

    pub fn resolve_disk(&mut self, reload: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(content) = self.conflict.take() {
            if reload {
                if let Err(error) = self.reload_text(&content.bytes, window, cx) {
                    let mut args = FluentArgs::new();
                    args.set(
                        "error",
                        crate::diagnostics::file_diagnostic(&error)
                            .render()
                            .to_string(),
                    );
                    self.notice = Some(tr_args("disk-reload-error", &args));
                    self.conflict = Some(content);
                    cx.notify();
                    return;
                }
                self.reload_fields(content.fields.clone(), cx);
                self.remember_save(content.bytes);
                self.notice = Some(tr("disk-reloaded"));
            } else {
                if self.editor.read(cx).package_fields() == self.saved_fields.as_ref() {
                    self.reload_fields(content.fields.clone(), cx);
                }
                self.saved = content.bytes.into();
                self.notice = None;
            }
            if let Some(resources) = content.resources {
                if let Some(location) = &self.location {
                    (
                        self.title,
                        self.part_count,
                        self.folio_document_id,
                        self.own_pages,
                        self.cover,
                    ) = Self::document_details(location, Some(&resources));
                }
                self.editor.update(cx, |editor, cx| {
                    editor.set_resources(Some(Rc::new(resources)), cx)
                });
                self.output.refresh();
            }
            if let Some(comments) = content.comments {
                if reload || (!self.comments.dirty() && self.comments.disk_changed(&comments)) {
                    self.comments.reset(comments, &self.editor, cx);
                } else if let Ok(threads) = comments {
                    self.comments.saved = threads;
                }
            } else if reload {
                self.comments.bind(&self.editor, cx);
            }
            self.saved_fields = content.fields;
            self.restored = false;
            self.refresh_dirty(cx);
            self.schedule_recovery(cx);
            if self.folio_path().is_some()
                && let Err(error) = self.load_tracking(cx)
            {
                self.tracking_error(&error);
            }
            cx.notify();
        }
    }

    pub fn clear_recovery(&mut self) -> io::Result<()> {
        if let Some(task) = self.recovery_task.take() {
            task.cancel();
        }
        recovery::remove(&self.recovery_record())?;
        self.recovery_notice = None;
        Ok(())
    }

    fn finish_recovery(&mut self) -> io::Result<()> {
        self.clear_recovery()?;
        self.recovery_path = self
            .recovery_directory()
            .join(self.recovery_path.file_name().unwrap());
        Ok(())
    }

    pub(crate) fn recovery_record(&self) -> PathBuf {
        self.staged_folio.as_ref().map_or_else(
            || self.recovery_path.clone(),
            |stage| {
                stage
                    .recovery_directory()
                    .join(self.recovery_path.file_name().unwrap())
            },
        )
    }

    pub(crate) fn recovery_directory(&self) -> &Path {
        let parent = self.recovery_path.parent().unwrap();
        if StagedFolio::is_stage_directory(parent) {
            parent.parent().unwrap()
        } else {
            parent
        }
    }

    pub(crate) fn recovery_location(&self) -> Option<Location> {
        self.location
            .clone()
            .or_else(|| Some(Location::Folio(self.staged_folio.as_ref()?.path())))
    }

    pub(crate) fn needs_recovery(&self) -> bool {
        self.dirty || self.template_stage().is_some()
    }

    fn recovery_snapshot(&self, cx: &App) -> impl FnOnce() -> Draft + Send + use<> {
        let editor = self.editor.read(cx);
        let source = editor.byte_snapshot();
        let location = self.recovery_location();
        let saved = self.saved.clone();
        let fields = editor.package_fields().cloned();
        let saved_fields = self.saved_fields.clone();
        let comments = (self.comments.dirty() || !self.comments.threads.is_empty()).then(|| {
            (
                self.comments.for_save(editor, true),
                self.comments.saved_hash(),
            )
        });
        move || {
            let mut draft = Draft::new(location, &saved, source());
            if let Some(fields) = fields {
                let entries = fields.entries().map(|(entry, bytes)| {
                    let text = String::from_utf8(bytes.into_owned()).expect("UTF-8 fields");
                    (entry, text)
                });
                draft.fields = Some(entries.collect());
                draft.saved_fields_hash = saved_fields
                    .as_ref()
                    .map(|fields| recovery::hash(&fields.to_json()));
            }
            if let Some((threads, hash)) = comments {
                draft.comments = Some(threads);
                draft.saved_comments_hash = Some(hash);
            }
            draft
        }
    }

    pub(crate) fn checkpoint_recovery(&mut self, cx: &App) -> io::Result<()> {
        if let Some(task) = self.recovery_task.take() {
            task.cancel();
        }
        let record = self.recovery_record();
        self.recovery_snapshot(cx)().replace(&record, &self.recovery_path)?;
        self.recovery_path = record;
        self.recovery_notice = None;
        Ok(())
    }

    pub(crate) fn schedule_recovery(&mut self, cx: &mut Context<Self>) {
        if self.role.is_some() {
            return;
        }
        if !self.needs_recovery() {
            if let Err(error) = self.clear_recovery() {
                self.recovery_error(error, cx);
            }
            return;
        }
        let snapshot: RecoverySnapshot = Box::new(self.recovery_snapshot(cx));
        let deadline = recovery_executor(cx).now() + Duration::from_millis(500);
        if let Some(task) = &self.recovery_task {
            let mut latest = task.write.latest.lock().unwrap();
            if let Some(latest) = latest.as_mut() {
                latest.snapshot = snapshot;
            } else {
                *latest = Some(PendingRecovery { snapshot, deadline });
            }
            return;
        }
        self.start_recovery(PendingRecovery { snapshot, deadline }, cx);
    }

    fn start_recovery(&mut self, recovery: PendingRecovery, cx: &mut Context<Self>) {
        let executor = recovery_executor(cx);
        let timer = executor.timer(recovery.deadline.saturating_duration_since(executor.now()));
        let write = Arc::new(RecoveryWrite::default());
        *write.latest.lock().unwrap() = Some(recovery);
        let pending = write.clone();
        let previous = self.recovery_path.clone();
        let record = self.recovery_record();
        let staging = self.staged_folio.clone();
        #[cfg(all(test, target_os = "macos"))]
        let probe = cx
            .try_global::<crate::tests::save_recovery::RecoveryProbe>()
            .cloned();
        let publish = executor.spawn(async move {
            timer.await;
            // Keep the staged package alive until its checkpoint is durable.
            let _staging = staging;
            let _publishing = pending.publishing.lock().unwrap();
            let recovery = pending.latest.lock().unwrap().take()?;
            let write = || {
                (recovery.snapshot)()
                    .replace(&record, &previous)
                    .map(|()| record)
            };
            #[cfg(all(test, target_os = "macos"))]
            if let Some(probe) = probe {
                return Some(probe.publish(write));
            }
            Some(write())
        });
        let task = cx.spawn(async move |entity, cx| {
            let Some(result) = publish.await else { return };
            let _ = entity.update(cx, |view, cx| {
                let task = view.recovery_task.take().unwrap();
                let newer = task.write.latest.lock().unwrap().take();
                task.task.detach();
                match result {
                    Ok(record) => {
                        view.recovery_path = record;
                        if view.recovery_notice.take().is_some() {
                            cx.notify();
                        }
                        if let Some(newer) = newer {
                            view.start_recovery(newer, cx);
                        }
                    }
                    Err(error) => {
                        view.recovery_error(error, cx);
                        view.schedule_recovery(cx);
                    }
                }
            });
        });
        self.recovery_task = Some(RecoveryTask { write, task });
    }

    pub(crate) fn recovery_error(&mut self, error: io::Error, cx: &mut Context<Self>) {
        let mut args = FluentArgs::new();
        let record = self.recovery_record();
        args.set("path", record.parent().unwrap().display().to_string());
        args.set(
            "error",
            crate::diagnostics::file_diagnostic(&error)
                .render()
                .to_string(),
        );
        let notice = tr_args("recovery-error", &args);
        if self.recovery_notice.as_ref() != Some(&notice) {
            self.recovery_notice = Some(notice);
            cx.notify();
        }
    }

    fn disk_bar(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(metrics::S8)
            .when(
                self.conflict
                    .as_ref()
                    .is_some_and(|disk| disk.bytes.as_slice() != self.saved.as_ref())
                    && self.tracking.is_none(),
                |bar| {
                    bar.child(
                        button("review-disk", p, cx)
                            .label_text(tr("review-disk-changes"), cx)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.review_disk(window, cx)),
                            ),
                    )
                },
            )
            .child(
                button("disk-save-as", p, cx)
                    .label_text(tr("save-as"), cx)
                    .on_click(|_, window, cx| window.dispatch_action(Command::SaveAs.action(), cx)),
            )
            .child(
                button("reload-disk", p, cx)
                    .label_text(tr("reload-disk"), cx)
                    .on_click(
                        cx.listener(|view, _, window, cx| view.resolve_disk(true, window, cx)),
                    ),
            )
            .child(
                button("keep-mine", p, cx)
                    .label_text(tr("keep-mine"), cx)
                    .on_click(
                        cx.listener(|view, _, window, cx| view.resolve_disk(false, window, cx)),
                    ),
            );
        banner(p)
            .id("disk-change-bar")
            .justify_between()
            .bg(p.selection)
            .child(tr("disk-conflict"))
            .child(actions)
    }
}

impl DocumentView {
    /// Printed pages have no room for the markup.
    pub(crate) fn shows_markup(&self) -> bool {
        self.show_markup && self.mode == Mode::RichText
    }

    pub fn configure_editor(&self, cx: &mut App) {
        let dark = cx.theme().is_dark();
        let p = Palette::shade(dark, cx);
        self.editor.update(cx, |editor, cx| {
            let settings = cx.global::<Settings>();
            let zoom = settings.text_scale();
            // The numbers of small text are small too, to fit its lines.
            let gutter_size = 12.
                * zoom
                * match (self.mode, editor.package_fields()) {
                    (Mode::RichText, Some(fields)) => (fields.house_style().size / 12.).min(1.),
                    _ => 1.,
                };
            let default = Fields::default();
            let inset = settings.page_margins.pixels(|margins| {
                let fields = editor.package_fields().map_or(&default, Arc::as_ref);
                Some(margins.inset(fields, self.own_pages))
            });
            let inset = inset.unwrap_or_default();
            let highlight_occurrences = settings.editor.highlight_occurrences;
            editor.set_smart_typing(settings.editor.smart_typing);
            editor.set_appearance(
                EditorAppearance {
                    gutter_font: font(settings.interface.interface_font.family()),
                    gutter_size: px(gutter_size),
                    line_numbers: settings.formatted.line_numbers,
                    page: Some(PageStyle {
                        margin: metrics::S24,
                        desk: metrics::S8,
                        text_inset: px(inset * zoom),
                        radius: metrics::RADIUS_CARD,
                        background: p.paper,
                        trailing: self.output_place(cx) == Some(Place::Beside),
                    }),
                    boxed: None,
                },
                cx,
            );
            editor.set_occurrence_highlight(highlight_occurrences.then_some(p.occurrence), cx);
            editor.set_spelling(spelling_options(cx), cx);
            editor.set_formatted(
                (self.mode != Mode::PlainText && !self.is_slides())
                    .then(|| formatted_options(dark, self.shows_markup())),
                cx,
            )
        });
    }

    /// The font, the size and the line height of the text being edited.
    pub(crate) fn text_look(&self, window: &Window, cx: &App) -> (SharedString, Pixels, Pixels) {
        let settings = cx.global::<Settings>();
        let zoom = settings.text_scale();
        match self.mode {
            Mode::RichText => {
                let default = Fields::default();
                let fields = self.editor.read(cx).package_fields();
                let page = fields.map_or(&default, Arc::as_ref).house_style();
                let page = HouseStyle {
                    size: settings
                        .rich_text_size
                        .map_or(page.size, |size| size as f32),
                    ..page
                };
                folio_editor::prepare_font(page.font, window);
                let family = settings.editor_font.family(page.font);
                let size = px(page.size * PIXELS_PER_POINT * zoom);
                // Another font is as large to the eye as the page's: its small
                // letters are as high.
                let text = window.text_system();
                let letters = |family| text.x_height(text.resolve_font(&font(family)), size);
                let page_family = folio_editor::font_family(page.font);
                let size = size * (letters(page_family) / letters(family));
                let height = settings.rich_text_line_spacing.map_or_else(
                    || px(folio_print::line_height(page) * PIXELS_PER_POINT * zoom),
                    |spacing| size * spacing as f32,
                );
                (family.into(), size, height)
            }
            Mode::PlainText => {
                let size = px(settings.plain_text_size as f32 * PIXELS_PER_POINT * zoom);
                let family = settings.plain_text_font.family(PageFont::default());
                (
                    family.into(),
                    size,
                    size * settings.plain_text_line_spacing as f32,
                )
            }
            Mode::Output => unreachable!(),
        }
    }

    fn render_editor(
        &self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        self.configure_editor(cx);
        let settings = cx.global::<Settings>();
        let default = Fields::default();
        let fields = self
            .editor
            .read(cx)
            .package_fields()
            .map_or(&default, Arc::as_ref);
        let zoom = settings.text_scale();
        let (family, text_size, line_height) = self.text_look(window, cx);
        let max_width = if settings.reading_width == ReadingWidth::Page {
            let measure = ReadingWidth::page_measure(fields, self.own_pages, zoom);
            Some(self.editor.read(cx).width_for_measure(px(measure), window))
        } else {
            settings
                .reading_width
                .pixels(ReadingWidth::width)
                .map(|width| px(width * zoom))
        };
        // The page runs off the top and bottom of the window while it scrolls,
        // as in Word; only the desk at its sides stays.
        // The editor spans the column; the page is drawn at the reading width
        // inside it, so the scrollbar sits on the desk at the window's edge.
        self.editor.read(cx).page_width().set(max_width);
        div().size_full().pl(folio_editor::PAGE_INSET).child(
            self.picture_drop_target(p, cx)
                .size_full()
                .font_family(family)
                .text_color(p.document_ink)
                .text_size(text_size)
                .line_height(line_height)
                .test_support(),
        )
    }
}

impl DocumentView {
    /// What the reader should know about this document, above both its sides.
    pub(crate) fn notices(&self, p: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let spelling = self
            .editor
            .read(cx)
            .unavailable_spelling_language()
            .map(|language| {
                let mut args = FluentArgs::new();
                args.set("language", language);
                let message = tr_args("spelling-language-unavailable", &args);
                banner(p)
                    .id("spelling-language-notice")
                    .role(Role::Alert)
                    .test_support()
                    .aria_label(message.clone())
                    .text_color(p.muted)
                    .child(message)
                    .into_any_element()
            });
        let conflict = self
            .conflict
            .is_some()
            .then(|| self.disk_bar(p, cx).into_any_element());
        let exchange = self
            .exchange_notice
            .as_ref()
            .map(|notice| notice.render(p, cx).into_any_element());
        let cleaning = self.cleaning_bar(p, cx);
        [spelling, conflict, exchange, cleaning]
            .into_iter()
            .flatten()
            .collect()
    }
}

impl Render for DocumentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        let p = Palette::shade(dark, cx);
        self.syntax.set_theme(dark, &self.editor, cx);
        self.sync_footnote(window, cx);
        let footnote = self.render_footnote(p, window, cx);
        let body = if self.mode == Mode::Output {
            render_output(self, Place::Window, window, cx)
        } else if self.shows_slides() {
            self.configure_editor(cx);
            self.render_slides(p, window, cx)
        } else {
            self.render_editor(p, window, cx).into_any_element()
        };
        div()
            .size_full()
            .overflow_hidden()
            .relative()
            .bg(p.surround)
            .child(body)
            .children(footnote)
    }
}

impl DocumentView {
    /// The text that is selected.
    pub(crate) fn count_chosen(&self, cx: &App) -> Count {
        let editor = self.editor.read(cx);
        let ranges = editor.selections().into_iter().map(|one| one.range());
        let ranges = ranges.filter(|range| !range.is_empty());
        ranges.map(|range| self.count(range, cx)).sum()
    }

    pub(crate) fn count_all(&self, cx: &App) -> Count {
        self.count(0..self.editor.read(cx).snapshot().len(), cx)
    }

    fn count(&self, range: std::ops::Range<usize>, cx: &App) -> Count {
        if self.is_document() {
            return self.syntax.count(range);
        }
        let snapshot = self.editor.read(cx).snapshot();
        let text: String = snapshot.text_for_range(range).collect();
        Count::of_text(&text)
    }
}

pub(crate) fn spelling_options(cx: &App) -> SpellingOptions {
    SpellingOptions {
        check: cx.global::<Settings>().spelling.check,
        ignore: tr("spelling-ignore"),
        learn: tr("spelling-learn"),
        cut: tr("cut"),
        copy: tr("copy"),
        paste: tr("paste"),
    }
}

fn repeat_label(head: &RepeatHead) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("name", head.name.as_str());
    args.set("table", head.from.as_str());
    let Some(count) = head.count else {
        return tr_args("repeat-label", &args);
    };
    args.set("count", count);
    tr_args("repeat-label-count", &args)
}

pub(crate) fn formatted_options(dark: bool, show_markup: bool) -> FormattedOptions {
    FormattedOptions {
        dark,
        show_markup,
        page_break: tr("page-break-label"),
        repeat: folio_editor::RepeatLabel(repeat_label),
        repeat_end: tr("repeat-end-label"),
        header: tr("header-label"),
        footer: tr("footer-label"),
        text_box: tr("text-box-label"),
        line: tr("line-label"),
        contents: tr("contents-label"),
        repeated_contents: tr("contents-repeated-label"),
        start_tag: tr("start-tag"),
        unchecked_tag: Some(tr("unchecked-tag")),
        figure_width_unit: tr("figure-width-unit"),
        drag_table: tr("table-drag"),
        drag_table_row: tr("table-row-drag"),
    }
}

/// Those of a text on a slide, whose lines have to break where the slide breaks them: a tag would
/// take room there. The ribbon says the language.
pub(crate) fn options_on_slide(dark: bool) -> FormattedOptions {
    FormattedOptions {
        unchecked_tag: None,
        ..formatted_options(dark, false)
    }
}

pub(crate) struct DiskProposalOpened;
impl EventEmitter<DiskProposalOpened> for DocumentView {}

pub(crate) struct FolioSyntaxChanged;
impl EventEmitter<FolioSyntaxChanged> for DocumentView {}
