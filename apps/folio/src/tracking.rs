use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::Path,
    rc::Rc,
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use folio_format::{Fields, Resources, compare::compare, parse};
use folio_package::{
    Author, ChangeAuthors, Folio, FolioDocument, TrackedVersion, VersionSource, asset_references,
};
use gpui_kit::{prelude::*, *};
use shell::comments::CommentTime;

use crate::{
    chrome::{ButtonLabel, banner, button},
    documents::{DocumentResources, DocumentView, Mode},
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    review::{Review, change_count},
    workspace::{Panel, Workspace},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ResourceChange {
    Field {
        name: String,
        before: Option<folio_format::FieldValue>,
        after: Option<folio_format::FieldValue>,
    },
    Asset(String),
}

impl ResourceChange {
    pub(crate) fn title(&self) -> SharedString {
        let (kind, name) = match self {
            Self::Field { name, .. } => (tr("tracking-field"), name.as_str()),
            Self::Asset(path) => (
                tr("tracking-asset"),
                path.strip_prefix("assets/").unwrap_or(path),
            ),
        };
        format!("{kind} · {name}").into()
    }

    /// The value of a field before and after.
    pub(crate) fn values(&self) -> [Option<String>; 2] {
        let Self::Field { before, after, .. } = self else {
            return [None, None];
        };
        [before, after].map(|field| Some(field.as_ref()?.display()?.to_owned()))
    }
}

pub(crate) struct Tracking {
    entry: FolioDocument,
    baseline: String,
    names: Names,
    version: TrackedVersion,
    assets: Vec<ResourceChange>,
    references: BTreeSet<String>,
    baseline_references: BTreeSet<String>,
}

/// Who made the changes of the text, followed while it is edited.
struct Names {
    text: String,
    authors: ChangeAuthors,
    /// By a hash of the text, what it was before changes of others went, for when that is undone.
    before: Vec<(u64, ChangeAuthors)>,
}

/// So many are kept.
const BEFORE: usize = 200;

impl Names {
    fn edit(&mut self, baseline: &str, edits: &[folio_editor::Edit], new: String, name: &str) {
        if self.text == new {
            return;
        }
        let author = Author::now(name);
        let old = (hash(&self.text), self.authors.clone());
        let others = self.authors.of_others(name);
        let edits: Option<Vec<_>> = edits
            .iter()
            .map(|edit| {
                self.text.get(edit.old.clone())?;
                Some((edit.old.clone(), new.get(edit.new.clone())?.to_owned()))
            })
            .collect();
        let edits = edits.unwrap_or_default();
        let authors = &mut self.authors;
        authors.edit(baseline, &mut self.text, &edits, author.as_ref());
        // If the edits were of another text than this.
        authors.follow(baseline, &mut self.text, &new, author.as_ref());
        if !self.before.is_empty() {
            let now = hash(&new);
            if let Some((_, known)) = self.before.iter().rev().find(|(text, _)| *text == now) {
                self.authors = known.clone();
                return;
            }
        }
        if self.authors.of_others(name) < others {
            if self.before.len() == BEFORE {
                self.before.remove(0);
            }
            self.before.push(old);
        }
    }
}

fn hash(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl Tracking {
    pub(crate) fn resource_changes(&self, fields: &Fields) -> Vec<ResourceChange> {
        field_changes(self.version.fields(), fields)
            .chain(self.assets.iter().cloned())
            .collect()
    }

    pub(crate) fn strip(
        &self,
        view: &DocumentView,
        p: Palette,
        cx: &Context<Workspace>,
    ) -> impl IntoElement {
        let changes = field_changes(self.version.fields(), &view.field_values(cx)).count()
            + self.assets.len()
            + view.review.as_ref().map_or(0, |review| review.items.len());
        let mut args = FluentArgs::new();
        args.set("date", short_date(self.version.created()));
        let renumbered = view.review.as_ref().map_or(0, Review::renumbered);
        args.set("changes", change_count(changes, renumbered).to_string());
        args.set("label", self.version.label());
        let text = match self.version.source() {
            VersionSource::Tracking => "tracking-strip",
            VersionSource::Word => "tracking-strip-word",
        };
        banner(p)
            .id("tracking-banner")
            .test_support()
            .flex_nowrap()
            .justify_between()
            .bg(p.selection)
            .child(
                div()
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .text_color(p.accent_ink)
                    .text_size(metrics::text_small(cx))
                    .child(tr_args(text, &args)),
            )
            .child(
                div().flex().gap(metrics::S4).flex_shrink_0().children([
                    button("tracking-review", p, cx)
                        .label_text(tr("review"), cx)
                        .on_click(cx.listener(|workspace, _, window, cx| {
                            workspace.show_panel(Panel::Review, window, cx);
                        })),
                    button("tracking-stop", p, cx)
                        .label_text(tr("tracking-stop-button"), cx)
                        .on_click(cx.listener(|workspace, _, window, cx| {
                            workspace.toggle_tracking(window, cx);
                        })),
                ]),
            )
    }
}

fn field_changes<'a>(
    baseline: &'a Fields,
    live: &'a Fields,
) -> impl Iterator<Item = ResourceChange> + 'a {
    let before: BTreeMap<_, _> = baseline.iter().collect();
    let after: BTreeMap<_, _> = live.iter().collect();
    let keys: BTreeSet<_> = before.keys().chain(after.keys()).copied().collect();
    keys.into_iter().filter_map(move |name| {
        let old = before.get(name);
        let new = after.get(name);
        // Folio says the language itself where nobody did. That is no change of a person.
        let is_told = *name == *"language" && old.is_none();
        (old != new && !is_told).then(|| ResourceChange::Field {
            name: name.to_owned(),
            before: old.map(|value| (*value).to_owned()),
            after: new.map(|value| (*value).to_owned()),
        })
    })
}

fn optional_asset(resources: &impl Resources, path: &str) -> io::Result<Option<Vec<u8>>> {
    match resources.asset(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn asset_changes(
    folio: &Folio,
    version: &TrackedVersion,
    references: &BTreeSet<String>,
) -> io::Result<Vec<ResourceChange>> {
    let mut changes = Vec::new();
    for path in references {
        if optional_asset(folio, path)? != optional_asset(version, path)? {
            changes.push(ResourceChange::Asset(path.clone()));
        }
    }
    Ok(changes)
}

fn set_field(
    fields: &mut Fields,
    name: &str,
    value: Option<&folio_format::FieldValue>,
) -> io::Result<()> {
    match value {
        Some(value) => {
            fields
                .set_field(name, value.clone())
                .map_err(io::Error::other)?;
        }
        None => {
            fields.remove(name);
        }
    }
    Ok(())
}

impl DocumentView {
    pub(crate) fn load_tracking(&mut self, cx: &mut Context<Self>) -> io::Result<()> {
        let Some((root, file)) = self.folio_path().zip(self.document_file()) else {
            if self.tracking.take().is_some() {
                self.stop_review(cx);
            }
            return Ok(());
        };
        let folio = Folio::open(&root)?;
        let Some(version) = folio.tracked()? else {
            if self.tracking.take().is_some() {
                self.stop_review(cx);
            }
            return Ok(());
        };
        let Some(entry) = folio
            .documents()
            .iter()
            .find(|doc| doc.file() == file)
            .cloned()
        else {
            return Ok(());
        };
        let baseline = version.document_text(entry.id())?.unwrap_or_default();
        let is_tracked = self.tracking.is_some();
        let live = self.editor.read(cx).snapshot().text();
        let previous = self.tracking.take().map(|previous| previous.names);
        let names = match previous {
            Some(names) if names.text == live && names.authors.is_about(&baseline, &live) => names,
            _ => {
                let mut text = folio.document_text(&file)?;
                let authors = folio.change_authors(entry.id())?;
                let mut names = Names {
                    authors: authors.unwrap_or_default(),
                    text: String::new(),
                    before: Vec::new(),
                };
                let author = Author::now(&author_here(cx));
                names
                    .authors
                    .follow(&baseline, &mut text, &live, author.as_ref());
                names.text = text;
                names
            }
        };
        let mut review = Review::new(
            version.label().to_owned().into(),
            false,
            baseline.as_bytes(),
        )
        .map_err(io::Error::other)?;
        if let Some(previous) = &self.review
            && is_tracked
        {
            review.current = previous.current;
            review.scroll = previous.scroll.clone();
        }
        self.tracking = Some(Tracking {
            entry,
            baseline_references: asset_references(&parse(&baseline)).collect(),
            baseline,
            names,
            version,
            assets: Vec::new(),
            references: BTreeSet::new(),
        });
        self.review = Some(review);
        self.review_notes = Default::default();
        self.refresh_review(cx);
        self.refresh_tracking_assets(true, cx);
        cx.notify();
        Ok(())
    }

    /// Follows who made the changes, after an edit.
    pub(crate) fn follow_authors(
        &mut self,
        edits: &[folio_editor::Edit],
        new: impl FnOnce() -> String,
        cx: &App,
    ) {
        if let Some(tracking) = &mut self.tracking {
            let Tracking {
                names, baseline, ..
            } = tracking;
            names.edit(baseline, edits, new(), &author_here(cx));
        }
    }

    /// In a room everybody has the same names.
    pub(crate) fn follow_names(&mut self, authors: Option<&ChangeAuthors>, cx: &App) {
        if let Some(tracking) = &mut self.tracking {
            tracking.names = Names {
                text: self.editor.read(cx).snapshot().text(),
                authors: authors.cloned().unwrap_or_default(),
                before: Vec::new(),
            };
        }
    }

    /// Who made the changes of this text, if it is tracked.
    pub(crate) fn change_authors(&self, text: &[u8]) -> Option<&ChangeAuthors> {
        let names = &self.tracking.as_ref()?.names;
        (names.text.as_bytes() == text).then_some(&names.authors)
    }

    /// "Ana, Ben · 2 hours ago", for a change of the tracked text.
    pub(crate) fn change_by(&self, item: usize) -> Option<SharedString> {
        let change = self.review.as_ref()?.change(item)?;
        let names = &self.tracking.as_ref()?.names;
        let authors = names.authors.of(&change.old, &change.new);
        let last = authors.iter().map(Author::time).max()?;
        let authors: Vec<_> = authors.iter().map(Author::name).collect();
        let mut args = FluentArgs::new();
        args.set("author", authors.join(", "));
        let now = chrono::Utc::now();
        args.set("date", CommentTime::Date(last).label(now).to_string());
        Some(tr_args("tracking-by", &args))
    }

    pub(crate) fn refresh_tracking_assets(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(root) = self.folio_path() else {
            return;
        };
        let Some(tracking) = self.tracking.as_mut() else {
            return;
        };
        let mut references = tracking.baseline_references.clone();
        references.extend(asset_references(&self.syntax.document));
        if !force && references == tracking.references {
            return;
        }
        match Folio::open(&root)
            .and_then(|folio| asset_changes(&folio, &tracking.version, &references))
        {
            Ok(assets) => {
                tracking.references = references;
                tracking.assets = assets;
            }
            Err(error) => self.tracking_error(&error),
        }
        cx.notify();
    }

    pub(crate) fn tracking_error(&mut self, error: &io::Error) {
        let mut args = FluentArgs::new();
        args.set(
            "error",
            crate::diagnostics::file_diagnostic(error)
                .render()
                .to_string(),
        );
        self.notice = Some(tr_args("tracking-error", &args));
    }

    pub(crate) fn accept_tracked_text(
        &mut self,
        item: Option<usize>,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let Some((tracking, review)) = self.tracking.as_mut().zip(self.review.as_ref()) else {
            return Ok(());
        };
        let live = self.editor.read(cx).bytes();
        let live = std::str::from_utf8(&live).expect("editor supplies UTF-8");
        let Some(edits) =
            review.accept_tracked(item.unwrap_or(review.current), &tracking.baseline, live)
        else {
            return Ok(());
        };
        let mut updated = tracking.baseline.clone();
        let mut authors = tracking.names.authors.clone();
        authors.accept(&mut updated, &edits, live);
        let entry = tracking.entry.clone();
        let mut folio = Folio::open(&self.folio_path().unwrap())?;
        folio.write_tracked_text(&entry, updated.as_bytes())?;
        if let Some(tracking) = &mut self.tracking {
            tracking.names.authors = authors;
            // They are about what was the earlier text.
            tracking.names.before.clear();
        }
        self.load_tracking(cx)
    }

    fn decide_tracked_resource(
        &mut self,
        change: &ResourceChange,
        accept: bool,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let Some(root) = self.folio_path().filter(|_| self.tracking.is_some()) else {
            return Ok(());
        };
        let mut folio = Folio::open(&root)?;
        match change {
            ResourceChange::Field {
                name,
                before,
                after,
            } => {
                if accept {
                    let Some(version) = folio.tracked()? else {
                        return Ok(());
                    };
                    let mut fields = version.fields().clone();
                    set_field(&mut fields, name, after.as_ref())?;
                    folio.write_tracked_fields(&fields)?;
                    self.load_tracking(cx)?;
                } else {
                    let Some(current) = self.editor.read(cx).package_fields().cloned() else {
                        return Ok(());
                    };
                    let mut fields = (*current).clone();
                    set_field(&mut fields, name, before.as_ref())?;
                    self.editor.update(cx, |editor, cx| {
                        editor.set_package_fields(Some(Arc::new(fields)), cx);
                        editor.record_field_edit(current);
                    });
                }
            }
            ResourceChange::Asset(path) => {
                if accept {
                    let value = optional_asset(&folio, path)?;
                    folio.write_tracked_asset(path, value.as_deref())?;
                } else {
                    let Some(version) = folio.tracked()? else {
                        return Ok(());
                    };
                    if let Some(bytes) = optional_asset(&version, path)? {
                        folio.add_asset(path, &bytes)?;
                    } else {
                        folio.remove_asset(path)?;
                    }
                    let fields = self.editor.read(cx).package_fields().cloned();
                    self.editor.update(cx, |editor, cx| {
                        editor.set_resources(
                            Some(Rc::new(DocumentResources::of(folio).with_fields(fields))),
                            cx,
                        );
                    });
                }
                self.load_tracking(cx)?;
            }
        }
        cx.notify();
        Ok(())
    }
}

/// The person at this computer, by the name that comments have.
pub(crate) fn author_here(cx: &App) -> String {
    cx.global::<shell::settings::Interface>().comment_author()
}

impl Workspace {
    pub(crate) fn reload_tracking_tab(
        &mut self,
        tab: &Entity<DocumentView>,
        cx: &mut Context<Self>,
    ) {
        let view = tab.read(cx);
        let root = view.folio_path();
        if let Err(error) = tab.update(cx, DocumentView::load_tracking) {
            self.file_error(root.as_deref().unwrap_or(Path::new("")), error, cx);
        }
    }

    pub(crate) fn reload_tracking_folio(&mut self, root: &Path, cx: &mut Context<Self>) {
        let tabs: Vec<_> = self
            .tabs
            .entries()
            .iter()
            .filter(|tab| tab.read(cx).folio_path().as_deref() == Some(root))
            .cloned()
            .collect();
        for tab in tabs {
            self.reload_tracking_tab(&tab, cx);
        }
    }

    pub(crate) fn decide_tracking_resource(
        &mut self,
        tab: &Entity<DocumentView>,
        change: &ResourceChange,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = tab.read(cx).folio_path() else {
            return;
        };
        match tab.update(cx, |view, cx| {
            view.decide_tracked_resource(change, accept, cx)
        }) {
            Ok(()) => {
                self.sync_folio(&root, window, cx);
                self.reload_tracking_folio(&root, cx);
                self.refresh_explorer(true, cx);
            }
            Err(error) => self.file_error(&root, error, cx),
        }
    }

    pub(crate) fn decide_tracking_text(
        &mut self,
        tab: &Entity<DocumentView>,
        accept: bool,
        all: bool,
        item: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab.read(cx).mode == Mode::Output {
            return;
        }
        let item = item.or_else(|| tab.read(cx).change_at_caret(cx));
        if tab.read(cx).tracking.is_none() {
            tab.update(cx, |view, cx| {
                view.decide_review(accept, all, item, window, cx)
            });
            return;
        }
        if accept && all {
            self.stop_tracking(tab, true, window, cx);
        } else if accept {
            if let Err(error) = tab.update(cx, |view, cx| view.accept_tracked_text(item, cx)) {
                let root = tab.read(cx).folio_path().unwrap();
                self.file_error(&root, error, cx);
            } else if let Some(root) = tab.read(cx).folio_path() {
                self.sync_folio(&root, window, cx);
            }
        } else {
            tab.update(cx, |view, cx| {
                view.decide_review(false, all, item, window, cx)
            });
            if all {
                let view = tab.read(cx);
                let changes = view
                    .tracking
                    .as_ref()
                    .unwrap()
                    .resource_changes(&view.field_values(cx));
                for change in changes {
                    self.decide_tracking_resource(tab, &change, false, window, cx);
                }
            }
        }
    }

    pub(crate) fn toggle_tracking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.active().cloned() else {
            return;
        };
        let Some(root) = tab.read(cx).folio_path() else {
            return;
        };
        if self.file_review(&root).is_some() {
            self.status = Some(tr("file-review-finish-to-compare"));
            return cx.notify();
        }
        self.commit_fields_draft(tab.entity_id(), window, cx);
        if tab.read(cx).tracking.is_some() {
            self.stop_tracking(&tab, false, window, cx);
            return;
        }
        let result: io::Result<()> = (|| {
            let mut folio = Folio::open(&root)?;
            let documents = self
                .document_entries(&root)
                .unwrap_or_else(|| folio.documents())
                .to_vec();
            let texts = self.tracking_texts(&root, cx);
            let fields = tab.read(cx).field_values(cx);
            folio.create_tracked(
                VersionSource::Tracking,
                &tr("tracking-version-label"),
                &documents,
                &texts,
                &fields,
            )?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.review_task = None;
                self.status = None;
                self.sync_folio(&root, window, cx);
                self.reload_tracking_folio(&root, cx);
            }
            Err(error) => self.file_error(&root, error, cx),
        }
    }

    fn tracking_texts(&self, root: &Path, cx: &App) -> BTreeMap<String, Vec<u8>> {
        self.tabs
            .entries()
            .iter()
            .filter_map(|tab| {
                let view = tab.read(cx);
                if view.folio_path().as_deref() != Some(root) || view.is_slides() {
                    return None;
                }
                Some((view.document_file()?, view.editor.read(cx).bytes()))
            })
            .collect()
    }

    fn stop_tracking(
        &mut self,
        tab: &Entity<DocumentView>,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = tab.read(cx).folio_path() else {
            return;
        };
        let result = (|| {
            let folio = Folio::open(&root)?;
            let Some(version) = folio.tracked()? else {
                return Ok(false);
            };
            let texts = self.tracking_texts(&root, cx);
            let documents = self
                .document_entries(&root)
                .unwrap_or_else(|| folio.documents());
            has_changes(
                &folio,
                &version,
                documents,
                &texts,
                &tab.read(cx).field_values(cx),
            )
        })();
        match result {
            Ok(false) => self.finish_tracking(&root, window, cx),
            Ok(true) => {
                let answer = window.prompt(
                    PromptLevel::Warning,
                    &tr(if accept {
                        key("tracking-accept-all-title")
                    } else {
                        key("tracking-stop-title")
                    }),
                    Some(&tr("tracking-stop-detail")),
                    &[
                        PromptButton::ok(tr(if accept {
                            "accept-all-changes"
                        } else {
                            "tracking-stop-button"
                        })),
                        PromptButton::cancel(tr("cancel")),
                    ],
                    cx,
                );
                cx.spawn_in(window, async move |entity, cx| {
                    if answer.await.ok() == Some(0) {
                        let _ = cx.update(|window, cx| {
                            entity.update(cx, |workspace, cx| {
                                workspace.finish_tracking(&root, window, cx)
                            })
                        });
                    }
                })
                .detach();
            }
            Err(error) => self.file_error(&root, error, cx),
        }
    }

    fn finish_tracking(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match Folio::open(root).and_then(|mut folio| folio.delete_tracked()) {
            Ok(()) => {
                self.status = None;
                self.sync_folio(root, window, cx);
                self.reload_tracking_folio(root, cx);
            }
            Err(error) => self.file_error(root, error, cx),
        }
    }
}

fn has_changes(
    folio: &Folio,
    version: &TrackedVersion,
    documents: &[FolioDocument],
    texts: &BTreeMap<String, Vec<u8>>,
    fields: &Fields,
) -> io::Result<bool> {
    if field_changes(version.fields(), fields).next().is_some() {
        return Ok(true);
    }
    let mut references = BTreeSet::new();
    for document in documents {
        let before = version.document_text(document.id())?.unwrap_or_default();
        let after = match texts.get(document.file()) {
            Some(bytes) => std::str::from_utf8(bytes).map_err(io::Error::other)?,
            None => &folio.document_text(document.file())?,
        };
        let (before, after) = (parse(&before), parse(after));
        if !compare(&before, &after).changes.is_empty() {
            return Ok(true);
        }
        references.extend(asset_references(&after));
        references.extend(asset_references(&before));
    }
    Ok(!asset_changes(folio, version, &references)?.is_empty())
}

/// "2026-12-01T…" → "1 Dec 2026"; anything unexpected is shown as stored.
fn short_date(created: &str) -> String {
    let parts = created
        .get(..10)
        .map(|date| date.split('-').collect::<Vec<_>>())
        .unwrap_or_default();
    match parts.as_slice() {
        [year, month, day] => match (day.parse::<u8>(), month.parse::<usize>()) {
            (Ok(day), Ok(month @ 1..=12)) => crate::l10n::short_date(day, month, *year).to_string(),
            _ => created.to_owned(),
        },
        _ => created.to_owned(),
    }
}

#[cfg(test)]
mod short_date_tests {
    #[test]
    fn formats_rfc3339_dates_for_the_strip() {
        assert_eq!(super::short_date("2026-12-01T10:20:30Z"), "1 Dec 2026");
        assert_eq!(super::short_date("2027-04-15"), "15 Apr 2027");
        assert_eq!(super::short_date("soon"), "soon");
    }
}
