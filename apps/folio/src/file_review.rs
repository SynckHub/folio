//! What somebody else did in a file that was changed here too, for the person here to accept or
//! reject. A program that keeps versions makes a folder with the three files and a request, and
//! opens the request. Folio works beside them, in a folder of its own, and writes the result there
//! when the person finishes. Whoever closes it goes on later where they were.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
};

use fluent_bundle::FluentArgs;
use folio_merge::{Item, Kind, Resolved, Side};
use folio_package::{Container, Entries, Entry, FolioDocument};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sheet_format::{Area, Cells};
use shell::fs::{atomic_write, read_optional, write_json};

use crate::{
    documents::DocumentView,
    l10n::{tr, tr_args},
    review::{AcceptedText, Clash, Review, undecided},
    workspace::{Panel, Ribbon, Workspace},
};

mod panel;
pub(crate) use panel::clash_tag;

/// The version of the request, of what was decided and of what says that it is finished.
const VERSION: u32 = 1;
const REQUEST: &str = "review.folioreview";
const FINISHED: &str = "finished.json";
/// The folder that Folio has for itself.
const WORKING: &str = "working";
const DECISIONS: &str = "decisions.json";
/// The working folio before it takes the place of the one that is there.
const NEXT: &str = ".next";

pub(crate) fn is_request(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("folioreview"))
}

/// Whether somebody still waits for the review of this request.
pub(crate) fn is_waiting(request: &Path) -> bool {
    request.is_file() && !request.with_file_name(FINISHED).exists()
}

/// Whether this is the folio that Folio made for a review, also when the review is over.
pub(crate) fn is_working_copy(path: &Path) -> bool {
    path.parent()
        .is_some_and(|folder| folder.ends_with(WORKING) && folder.join(DECISIONS).is_file())
}

#[derive(Deserialize)]
struct Request {
    /// The name that people know the file by.
    title: String,
    by: Option<String>,
    base: String,
    mine: String,
    theirs: String,
}

#[derive(Serialize)]
struct Finished {
    version: u32,
    result: String,
    sha256: String,
}

/// What the person decided so far. It goes with the working folio.
#[derive(Clone, Default, Deserialize, Serialize)]
struct Decisions {
    version: u32,
    takes: BTreeMap<String, Side>,
    texts: BTreeMap<String, TextState>,
    /// The working folio that is about to take the place of the one that is there.
    next: Option<String>,
}

/// What is decided in the text of a document, by which it is known while the document is closed.
#[derive(Clone, Default, Deserialize, Serialize)]
struct TextState {
    accepted: Vec<AcceptedText>,
    #[serde(default)]
    left: Left,
}

/// How many changes nobody decided about yet.
#[derive(Clone, Copy, Default, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Left {
    /// What both changed.
    pub clashes: usize,
    pub others: usize,
}

impl Left {
    fn of(clashes: impl Iterator<Item = bool>) -> Self {
        let mut left = Self::default();
        for is_clash in clashes {
            left.add(is_clash);
        }
        left
    }

    fn add(&mut self, is_clash: bool) {
        match is_clash {
            true => self.clashes += 1,
            false => self.others += 1,
        }
    }

    pub fn all(self) -> usize {
        self.clashes + self.others
    }
}

/// A document in which they changed something.
struct Changed {
    file: String,
    /// The text that I have.
    before: String,
    clashes: Vec<Clash>,
}

pub(crate) struct FileReview {
    folder: PathBuf,
    /// The folio that the person works in.
    root: PathBuf,
    pub title: String,
    pub by: Option<String>,
    extension: String,
    review: folio_merge::Review,
    decisions: Decisions,
    resolved: Resolved,
    changed: BTreeMap<String, Changed>,
    /// The item that the person is at, if it is not one of a text.
    current: Option<String>,
    scroll: ScrollHandle,
}

/// Where to go among the changes.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    First,
    Next,
    Previous,
}

/// What the panel lists, one below the other.
enum Row {
    Part(folio_merge::Part),
    /// By its number among the items.
    Item(usize),
    /// A change of the document in front.
    Text(usize),
    /// A document that is not in front.
    Document {
        id: String,
        left: Left,
    },
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn sha256(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn text_in(entries: &Entries, file: &str) -> Option<String> {
    match entries.get(file)? {
        Entry::File(bytes) => String::from_utf8(bytes.to_vec()).ok(),
        Entry::Directory => None,
    }
}

impl Request {
    /// `None` if it is of a later Folio.
    fn read(folder: &Path) -> io::Result<Option<Self>> {
        let text = fs::read_to_string(folder.join(REQUEST))?;
        let value: serde_json::Value = serde_json::from_str(&text)?;
        if value["version"] != VERSION {
            return Ok(None);
        }
        Ok(Some(serde_json::from_value(value)?))
    }

    /// The three files with what they are. Nothing outside the folder is read.
    fn files(&self, folder: &Path) -> io::Result<(Kind, String, [Vec<u8>; 3])> {
        let names = [&self.base, &self.mine, &self.theirs];
        let extension = |name: &str| {
            let extension = Path::new(name).extension()?.to_str()?;
            Some(extension.to_ascii_lowercase())
        };
        let kind = Kind::of(Path::new(names[0])).ok_or_else(|| invalid(names[0]))?;
        let of_all = extension(names[0]).unwrap_or_default();
        let read = |name: &String| {
            let is_plain = Path::new(name)
                .file_name()
                .is_some_and(|only| only == &**name)
                && !name.contains(['/', '\\', ':']);
            if !is_plain || extension(name).as_deref() != Some(&*of_all) {
                return Err(invalid(name));
            }
            let path = folder.join(name);
            match fs::symlink_metadata(&path)?.is_file() {
                true => fs::read(path),
                false => Err(invalid(name)),
            }
        };
        let [base, mine, theirs] = names.map(read);
        Ok((kind, of_all, [base?, mine?, theirs?]))
    }
}

impl FileReview {
    /// The review of a folder, as the person left it.
    fn open(folder: &Path) -> io::Result<Option<Self>> {
        let Some(request) = Request::read(folder)? else {
            return Ok(None);
        };
        let (kind, extension, [base, mine, theirs]) = request.files(folder)?;
        let review = folio_merge::Review::open(kind, &base, &mine, &theirs).map_err(other)?;
        let working = folder.join(WORKING);
        fs::create_dir_all(&working)?;
        let stem = Path::new(&request.title).file_stem();
        let name = crate::rooms::file_name(&stem.unwrap_or_default().to_string_lossy());
        let root = working.join(name);
        let decisions = match read_optional(&working.join(DECISIONS))? {
            Some(text) => serde_json::from_str(&text)?,
            None => Decisions::default(),
        };
        // It stopped between the two steps of a decision.
        let next = working.join(NEXT);
        match fs::read(&next) {
            Ok(bytes) if decisions.next == Some(sha256(&bytes)) => fs::rename(&next, &root)?,
            Ok(_) => fs::remove_file(&next)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let decisions = match root.is_file() {
            true => decisions,
            false => Decisions::default(),
        };
        let resolved = review.resolve(&decisions.takes).map_err(other)?;
        let mut opened = Self {
            folder: folder.to_owned(),
            root,
            title: request.title,
            by: request.by.filter(|by| !by.trim().is_empty()),
            extension,
            review,
            decisions,
            resolved,
            changed: BTreeMap::new(),
            current: None,
            scroll: ScrollHandle::new(),
        };
        opened.changed = opened.find_changed()?;
        if !opened.root.is_file() {
            let entries = opened.resolved.entries.clone();
            opened.write(&entries)?;
        }
        opened.root = dunce::canonicalize(&opened.root)?;
        Ok(Some(opened))
    }

    /// Whether the program that asked still waits for it.
    fn is_asked(&self) -> bool {
        self.folder.join(REQUEST).is_file()
    }

    /// Writes the working folio and what was decided, so that after a crash there are both or
    /// neither.
    fn write(&mut self, entries: &Entries) -> io::Result<()> {
        let bytes = Container::to_bytes(entries)?;
        let working = self.folder.join(WORKING);
        let next = working.join(NEXT);
        atomic_write(&next, &bytes)?;
        self.decisions.next = Some(sha256(&bytes));
        self.write_decisions()?;
        self.decisions.next = None;
        fs::rename(next, &self.root)
    }

    fn write_decisions(&mut self) -> io::Result<()> {
        self.decisions.version = VERSION;
        write_json(&self.folder.join(WORKING).join(DECISIONS), &self.decisions)
    }

    fn find_changed(&self) -> io::Result<BTreeMap<String, Changed>> {
        let mut changed = BTreeMap::new();
        for part in Container::parts(&self.resolved.entries)? {
            let Some(before) = self.resolved.before.get(part.id()) else {
                continue;
            };
            if text_in(&self.resolved.entries, part.file()).as_ref() == Some(before) {
                continue;
            }
            let lines = self.resolved.lines.iter();
            let lines = lines.filter(|line| line.part.id == part.id());
            let of = Changed {
                file: part.file().to_owned(),
                before: before.clone(),
                clashes: lines
                    .map(|line| [line.mine.clone(), line.theirs.clone()])
                    .collect(),
            };
            changed.insert(part.id().to_owned(), of);
        }
        Ok(changed)
    }

    fn left_of_text(&self, id: &str) -> Left {
        let state = self.decisions.texts.get(id);
        state.map_or(Left::default(), |state| state.left)
    }

    #[cfg(test)]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[cfg(test)]
    pub fn item_at(&self, place: &str) -> String {
        let mut items = self.resolved.items.iter();
        let item = items.find(|item| item.case.place == place);
        item.expect("it is asked").case.id.clone()
    }

    fn is_undecided(item: &Item) -> bool {
        !item.case.chosen
    }
}

/// Where something of a sheet is, by the words in which it is told: `Plan!B2:C3`, `'My plan'!3:4`,
/// `Sales[Paid]` or only the name of a section.
fn on_sheet(place: &str) -> (String, Cells) {
    let start = Cells::cell(1, 1);
    let unquoted = |name: &str| {
        let name = name
            .strip_prefix('\'')
            .and_then(|name| name.strip_suffix('\''));
        name.map(|name| name.replace("''", "'"))
    };
    if let Some((section, areas)) = place.rsplit_once('!') {
        let first = areas.split(", ").next().unwrap_or_default();
        let cells = match Area::parse(first) {
            Some(Area::Cells(cells)) => cells,
            Some(Area::Rows { first, .. }) => Cells::cell(first, 1),
            Some(Area::Columns { first, .. }) => Cells::cell(1, first),
            None => start,
        };
        return (
            unquoted(section).unwrap_or_else(|| section.to_owned()),
            cells,
        );
    }
    let section = match place.rfind('[') {
        Some(at) if place.ends_with(']') => &place[..at],
        _ => place,
    };
    (
        unquoted(section).unwrap_or_else(|| section.to_owned()),
        start,
    )
}

/// The slide that the words `Slide 3, title` are about, from 0.
fn on_slide(place: &str) -> Option<usize> {
    let number = place.strip_prefix("Slide ")?.split(',').next()?;
    number.parse::<usize>().ok()?.checked_sub(1)
}

impl DocumentView {
    /// Shows what they changed in this text, and what of it is accepted already.
    fn show_changes(&mut self, of: &Changed, accepted: &[AcceptedText], cx: &mut Context<Self>) {
        // In a folio whose changes are tracked, the text has those to show.
        if self.tracking.is_some() {
            return;
        }
        match &mut self.review {
            Some(review) => review.set_other(&of.before),
            None => {
                let name = tr("file-review-mine");
                let Ok(mut review) = Review::new(name, false, of.before.as_bytes()) else {
                    return;
                };
                review.accept_again(accepted, self.editor.read(cx));
                self.review = Some(review);
            }
        }
        let review = self.review.as_mut().expect("it was put there");
        review.set_clashes(of.clashes.clone());
        self.refresh_review(cx);
        cx.notify();
    }

    fn state_of_review(&self, cx: &App) -> Option<TextState> {
        let review = self.review.as_ref()?;
        Some(TextState {
            accepted: review.accepted(self.editor.read(cx)),
            left: Left::of(review.items.iter().map(|item| item.is_clash)),
        })
    }
}

impl Workspace {
    pub(crate) fn file_review(&self, root: &Path) -> Option<&FileReview> {
        self.file_reviews.iter().find(|review| review.root == root)
    }

    fn file_review_mut(&mut self, root: &Path) -> Option<&mut FileReview> {
        let mut all = self.file_reviews.iter_mut();
        all.find(|review| review.root == root)
    }

    /// The review of the folio in front.
    pub(crate) fn active_file_review(&self, cx: &App) -> Option<&FileReview> {
        if self.file_reviews.is_empty() {
            return None;
        }
        self.file_review(&self.active_root(cx)?)
    }

    // Opening and leaving --------------------------------------------------------------

    /// Somebody opened a request.
    pub(crate) fn open_request(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(folder) = path.parent() else {
            return;
        };
        if folder.join(FINISHED).exists() {
            self.status = Some(tr("file-review-is-finished"));
            cx.notify();
            return;
        }
        if self.update_ready(cx) && matches!(Request::read(folder), Ok(None)) {
            return self.restart_for_review(path, window, cx);
        }
        let Some(root) = self.enter_review(folder, cx) else {
            return;
        };
        self.status = None;
        self.show_panel(Panel::Review, window, cx);
        // First what somebody has to decide.
        let review = self.file_review(&root).expect("it was entered");
        let has_clashes = self.left_in_file_review(review, cx).clashes > 0;
        self.go_in_file_review(&root, Way::First, has_clashes, window, cx);
        if self.active_root(cx).as_deref() != Some(&*root) {
            self.show_folio(&root, window, cx);
        }
        self.ribbon = Ribbon::Review;
        cx.notify();
    }

    /// The version that can open the review is installed, but this one still runs.
    fn restart_for_review(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Info,
            &tr("file-review-restart"),
            Some(&tr("file-review-restart-detail")),
            &[
                PromptButton::ok(tr("file-review-restart-now")),
                PromptButton::cancel(tr("cancel")),
            ],
            cx,
        );
        let path = path.to_owned();
        cx.spawn_in(window, async move |workspace, cx| {
            if answer.await.ok() == Some(0) {
                _ = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.open_review_after_restart(path);
                    workspace.restart_to_update(window, cx);
                });
            }
        })
        .detach();
    }

    /// Before the folio of a review is opened, the review is.
    pub(crate) fn enter_review_of(&mut self, root: &Path, cx: &mut Context<Self>) {
        let working = root.parent();
        let working = working.filter(|parent| parent.file_name().is_some_and(|it| it == WORKING));
        let Some(folder) = working.and_then(Path::parent) else {
            return;
        };
        if folder.join(REQUEST).is_file() && !folder.join(FINISHED).exists() {
            self.enter_review(folder, cx);
        }
    }

    fn enter_review(&mut self, folder: &Path, cx: &mut Context<Self>) -> Option<PathBuf> {
        if let Some(at) = self
            .file_reviews
            .iter()
            .position(|one| one.folder == folder)
        {
            let root = self.file_reviews[at].root.clone();
            if self
                .parts()
                .any(|part| self.root_of(part, cx).as_ref() == Some(&root))
            {
                return Some(root);
            }
            self.file_reviews.remove(at);
        }
        let review = match FileReview::open(folder) {
            Ok(Some(review)) => review,
            Ok(None) => {
                self.status = Some(tr("file-review-newer"));
                cx.notify();
                return None;
            }
            Err(error) => {
                self.file_error(&folder.join(REQUEST), error, cx);
                return None;
            }
        };
        let root = review.root.clone();
        self.file_reviews.push(review);
        self.follow_file_review(&root, cx);
        let review = self.file_review_mut(&root)?;
        if let Err(error) = review.write_decisions() {
            self.file_error(&root, error, cx);
        }
        Some(root)
    }

    /// A text of a review was opened.
    pub(crate) fn show_file_review_in(
        &mut self,
        tab: &Entity<DocumentView>,
        cx: &mut Context<Self>,
    ) {
        let view = tab.read(cx);
        let Some((root, id)) = view.folio_path().zip(view.folio_document_id.clone()) else {
            return;
        };
        let Some(review) = self.file_review(&root) else {
            return;
        };
        let Some(changed) = review.changed.get(&id) else {
            return;
        };
        let accepted = review.decisions.texts.get(&id);
        let accepted = accepted.map_or(&[][..], |state| &state.accepted);
        tab.update(cx, |view, cx| view.show_changes(changed, accepted, cx));
    }

    /// The texts show what is changed in them now, and those that are not open are counted.
    fn follow_file_review(&mut self, root: &Path, cx: &mut Context<Self>) {
        for tab in self.documents_of(root, cx) {
            let id = tab.read(cx).folio_document_id.clone();
            let review = self.file_review(root);
            let is_changed = review
                .zip(id)
                .is_some_and(|(review, id)| review.changed.contains_key(&id));
            if is_changed {
                self.show_file_review_in(&tab, cx);
            } else if tab.read(cx).tracking.is_none() && tab.read(cx).review.is_some() {
                tab.update(cx, DocumentView::stop_review);
            }
        }
        self.note_texts(root, cx);
        let open: Vec<_> = self.open_texts(root, cx);
        let Some(review) = self.file_review_mut(root) else {
            return;
        };
        let Ok(live) = Container::open(root) else {
            return;
        };
        let live = live.entries();
        let files: HashMap<String, String> = Container::parts(live)
            .into_iter()
            .flatten()
            .map(|part| (part.id().to_owned(), part.file().to_owned()))
            .collect();
        let changed = &review.changed;
        let texts = &mut review.decisions.texts;
        texts.retain(|id, _| changed.contains_key(id));
        for (id, of) in changed.iter().filter(|(id, _)| !open.contains(id)) {
            let state = texts.entry(id.clone()).or_default();
            let text = files.get(id).and_then(|file| text_in(live, file));
            let left = text.map_or(Vec::new(), |text| {
                undecided(&of.before, &text, &state.accepted, &of.clashes)
            });
            state.left = Left::of(left.into_iter().map(|(_, is_clash)| is_clash));
        }
        cx.notify();
    }

    /// The documents that show what is changed in them.
    fn open_texts(&self, root: &Path, cx: &App) -> Vec<String> {
        let tabs = self.documents_of(root, cx).into_iter();
        let tabs = tabs.filter(|tab| tab.read(cx).review.is_some());
        tabs.filter_map(|tab| tab.read(cx).folio_document_id.clone())
            .collect()
    }

    fn note_texts(&mut self, root: &Path, cx: &App) {
        let states: Vec<_> = self
            .documents_of(root, cx)
            .iter()
            .filter_map(|tab| {
                let view = tab.read(cx);
                view.folio_document_id.clone().zip(view.state_of_review(cx))
            })
            .collect();
        if let Some(review) = self.file_review_mut(root) {
            for (id, state) in states {
                if review.changed.contains_key(&id) {
                    review.decisions.texts.insert(id, state);
                }
            }
        }
    }

    /// Saves what was written and decided in a review. It asks nobody: the folio is Folio's own.
    fn keep_file_review(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.save_folio(root, window, cx) {
            return false;
        }
        self.note_texts(root, cx);
        let Some(review) = self.file_review_mut(root) else {
            return false;
        };
        if let Err(error) = review.write_decisions() {
            self.file_error(root, error, cx);
            return false;
        }
        true
    }

    /// Before something closes. What cannot be saved is asked about as in any other folio.
    pub(crate) fn keep_file_reviews(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let roots = self.file_reviews.iter().map(|review| review.root.clone());
        for root in roots.collect::<Vec<_>>() {
            if self.is_still_asked(&root, window, cx) {
                self.keep_file_review(&root, window, cx);
            }
        }
    }

    /// A review whose folder is gone has nobody who waits for it. It closes.
    fn is_still_asked(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.file_review(root) {
            Some(review) if review.is_asked() => return true,
            Some(_) => {}
            None => return false,
        }
        self.leave_file_review(root, window, cx);
        self.status = Some(tr("file-review-ended"));
        cx.notify();
        false
    }

    fn leave_file_review(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.file_reviews.retain(|review| review.root != root);
        let parts = self.parts();
        let parts = parts.filter(|part| self.root_of(*part, cx).as_deref() == Some(root));
        for part in parts.collect::<Vec<_>>() {
            match self.book(part).is_some() {
                true => self.forget_book(part, window, cx),
                false => self.forget_tab(part, window, cx),
            }
        }
        self.forget_explorer_folio(root);
    }

    // Deciding -------------------------------------------------------------------------

    /// Accepts or rejects items, or with `None` lets them be decided again.
    pub(crate) fn choose_in_file_review(
        &mut self,
        root: &Path,
        choices: &[(String, Option<Side>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_still_asked(root, window, cx) || !self.keep_file_review(root, window, cx) {
            return;
        }
        let review = self.file_review(root).expect("it is asked");
        let mut takes = review.decisions.takes.clone();
        for (id, side) in choices {
            match side {
                Some(side) => _ = takes.insert(id.clone(), *side),
                None => _ = takes.remove(id),
            }
        }
        if let Err(error) = self.take_choices(root, takes, window, cx) {
            self.file_error(root, error, cx);
        }
    }

    fn take_choices(
        &mut self,
        root: &Path,
        takes: BTreeMap<String, Side>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let review = self.file_review(root).expect("it is asked");
        let now = review.review.resolve(&takes).map_err(other)?;
        let is_same = now.entries == review.resolved.entries;
        if !is_same {
            // Where something was accepted follows the text, for which it has to be open.
            let is_moved = |of: &Changed, id: &String| {
                now.before.get(id) != Some(&of.before)
                    || text_in(&now.entries, &of.file)
                        != text_in(&review.resolved.entries, &of.file)
            };
            let texts = &review.decisions.texts;
            let moved = review.changed.iter().filter(|(id, of)| {
                texts.get(*id).is_some_and(|text| !text.accepted.is_empty()) && is_moved(of, id)
            });
            for file in moved.map(|(_, of)| of.file.clone()).collect::<Vec<_>>() {
                self.open_folio_document(root, &file, window, cx);
            }
        }
        let review = self.file_review_mut(root).expect("it is asked");
        let was = std::mem::replace(&mut review.resolved, now);
        let old = std::mem::replace(&mut review.decisions.takes, takes);
        let done = (|| {
            review.changed = review.find_changed()?;
            if is_same {
                return review.write_decisions();
            }
            let live = Container::open(root)?;
            let now = &review.resolved.entries;
            let entries = folio_merge::Review::follow(live.entries(), &was.entries, now);
            review.write(&entries.map_err(other)?)
        })();
        if done.is_err() {
            review.resolved = was;
            review.decisions.takes = old;
            review.changed = review.find_changed()?;
            return done;
        }
        if !is_same {
            self.sync_folio(root, window, cx);
        }
        self.follow_file_review(root, cx);
        Ok(())
    }

    /// Accepts or rejects the change where the person is, or all that nobody decided about.
    pub(crate) fn decide_file_review(
        &mut self,
        accept: bool,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = self.active_file_review(cx) else {
            return;
        };
        let root = review.root.clone();
        let side = if accept { Side::Theirs } else { Side::Mine };
        if all {
            return self.decide_all(&root, side, window, cx);
        }
        if let Some(id) = review.current.clone() {
            self.choose_in_file_review(&root, &[(id, Some(side))], window, cx);
        } else if let Some(tab) = self.tabs.active().cloned() {
            self.decide_text(&tab, accept, None, window, cx);
        }
    }

    /// Decides about a change in a text, and keeps it.
    fn decide_text(
        &mut self,
        tab: &Entity<DocumentView>,
        accept: bool,
        item: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = tab.read(cx).folio_path() else {
            return;
        };
        if !self.is_still_asked(&root, window, cx) {
            return;
        }
        if let Some(review) = self.file_review_mut(&root) {
            review.current = None;
        }
        self.decide_tracking_text(tab, accept, false, item, window, cx);
        // The text has to say first that it changed.
        cx.defer_in(window, move |workspace, window, cx| {
            workspace.keep_file_review(&root, window, cx);
            cx.notify();
        });
    }

    fn decide_all(&mut self, root: &Path, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.file_review(root) else {
            return;
        };
        let items = review.resolved.items.iter();
        let items = items.filter(|item| FileReview::is_undecided(item));
        let items: Vec<_> = items
            .map(|item| (item.case.id.clone(), Some(side)))
            .collect();
        self.choose_in_file_review(root, &items, window, cx);
        if self.file_review(root).is_none() {
            return;
        }
        if let Err(error) = self.decide_closed_texts(root, side, window, cx) {
            return self.file_error(root, error, cx);
        }
        for tab in self.documents_of(root, cx) {
            if tab.read(cx).tracking.is_none() {
                let accept = side == Side::Theirs;
                tab.update(cx, |view, cx| {
                    view.decide_review(accept, true, None, window, cx)
                });
            }
        }
        let root = root.to_owned();
        cx.defer_in(window, move |workspace, window, cx| {
            workspace.keep_file_review(&root, window, cx);
            workspace.focus_document(window, cx);
            cx.notify();
        });
    }

    fn decide_closed_texts(
        &mut self,
        root: &Path,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let open = self.open_texts(root, cx);
        let review = self.file_review_mut(root).expect("it is open");
        let mut entries = Container::open(root)?.entries().clone();
        let mut to_open = Vec::new();
        let mut is_other = false;
        for (id, of) in review.changed.iter().filter(|(id, _)| !open.contains(id)) {
            let state = review.decisions.texts.entry(id.clone()).or_default();
            let Some(text) = text_in(&entries, &of.file).filter(|_| state.left.all() > 0) else {
                continue;
            };
            if side == Side::Theirs {
                let all = undecided(&of.before, &text, &state.accepted, &of.clashes);
                state.accepted.extend(all.into_iter().map(|(of, _)| of));
                state.left = Left::default();
            } else if state.accepted.is_empty() {
                Container::insert(&mut entries, &of.file, of.before.as_bytes())?;
                state.left = Left::default();
                is_other = true;
            } else {
                to_open.push(of.file.clone());
            }
        }
        match is_other {
            true => review.write(&entries)?,
            false => review.write_decisions()?,
        }
        if is_other {
            self.sync_folio(root, window, cx);
        }
        for file in to_open {
            self.open_folio_document(root, &file, window, cx);
        }
        Ok(())
    }

    // Going through it -------------------------------------------------------------------

    fn rows(&self, review: &FileReview, cx: &App) -> Vec<Row> {
        let front = self.tabs.active().map(|tab| tab.read(cx));
        let front = front.filter(|view| view.folio_path().as_ref() == Some(&review.root));
        let parts = Container::parts(&review.resolved.entries).unwrap_or_default();
        let place = |id: &str| match id {
            "" => 0,
            id => {
                1 + parts
                    .iter()
                    .position(|part| part.id() == id)
                    .unwrap_or(parts.len())
            }
        };
        let mut sections: BTreeMap<(usize, &str), (folio_merge::Part, Vec<Row>)> = BTreeMap::new();
        for id in review.changed.keys() {
            let Some(part) = parts.iter().find(|part| part.id() == id) else {
                continue;
            };
            let shown = front.filter(|view| view.folio_document_id.as_ref() == Some(id));
            let rows = match shown.and_then(|view| view.review.as_ref()) {
                Some(shown) => (0..shown.items.len()).map(Row::Text).collect(),
                None => vec![Row::Document {
                    id: id.clone(),
                    left: self.left_in(review, id, cx),
                }],
            };
            let part = folio_merge::Part {
                id: id.clone(),
                name: part.name().to_owned(),
                kind: folio_merge::PartName::Document,
            };
            sections.insert((place(id), id.as_str()), (part, rows));
        }
        for (index, item) in review.resolved.items.iter().enumerate() {
            let part = &item.case.part;
            let section = sections.entry((place(&part.id), &part.id));
            let (_, rows) = section.or_insert_with(|| (part.clone(), Vec::new()));
            // What is about all of a part comes before what is in its text.
            let texts = rows.iter().filter(|row| !matches!(row, Row::Item(_)));
            let at = rows.len() - texts.count();
            rows.insert(at, Row::Item(index));
        }
        let mut all = Vec::new();
        for (part, rows) in sections.into_values() {
            all.push(Row::Part(part));
            all.extend(rows);
        }
        all
    }

    /// What is left in a text, as its tab has it now.
    fn left_in(&self, review: &FileReview, id: &str, cx: &App) -> Left {
        let tabs = self.documents_of(&review.root, cx).into_iter();
        let mut tabs = tabs.filter(|tab| tab.read(cx).folio_document_id.as_deref() == Some(id));
        let shown = tabs.find_map(|tab| {
            let items = &tab.read(cx).review.as_ref()?.items;
            Some(Left::of(items.iter().map(|item| item.is_clash)))
        });
        shown.unwrap_or_else(|| review.left_of_text(id))
    }

    pub(crate) fn left_in_file_review(&self, review: &FileReview, cx: &App) -> Left {
        let items = review.resolved.items.iter();
        let items = items.filter(|item| FileReview::is_undecided(item));
        let mut left = Left::of(items.map(|item| item.is_clash));
        for id in review.changed.keys() {
            let of = self.left_in(review, id, cx);
            left.clashes += of.clashes;
            left.others += of.others;
        }
        left
    }

    /// Goes to the next change that nobody decided about, in whatever part it is.
    pub(crate) fn move_in_file_review(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let way = if forward { Way::Next } else { Way::Previous };
        if let Some(review) = self.active_file_review(cx) {
            let root = review.root.clone();
            self.go_in_file_review(&root, way, false, window, cx);
        }
    }

    fn go_in_file_review(
        &mut self,
        root: &Path,
        way: Way,
        only_clashes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = self.file_review(root) else {
            return;
        };
        let forward = way != Way::Previous;
        let rows = self.rows(review, cx);
        let items = &review.resolved.items;
        let text = self
            .tabs
            .active()
            .and_then(|tab| tab.read(cx).review.as_ref());
        let at = rows.iter().position(|row| match row {
            Row::Item(index) => review.current.as_ref() == Some(&items[*index].case.id),
            Row::Text(index) => {
                let is_here = text.is_some_and(|text| text.current == *index);
                review.current.is_none() && is_here
            }
            _ => false,
        });
        let at = at.filter(|_| way != Way::First);
        let is_left = |row: &Row| match row {
            Row::Part(_) => false,
            Row::Item(index) => {
                let item = &items[*index];
                FileReview::is_undecided(item) && (!only_clashes || item.is_clash)
            }
            Row::Text(index) => {
                !only_clashes || text.is_some_and(|text| text.items[*index].is_clash)
            }
            Row::Document { left, .. } if only_clashes => left.clashes > 0,
            Row::Document { left, .. } => left.all() > 0,
        };
        let count = rows.len();
        let start = match (at, forward) {
            (Some(at), true) => at + 1,
            (Some(at), false) => at + count - 1,
            (None, true) => 0,
            (None, false) => count.saturating_sub(1),
        };
        let mut order = (0..count).map(|by| match forward {
            true => (start + by) % count,
            false => (start + count - by) % count,
        });
        if let Some(found) = order.find(|at| is_left(&rows[*at])) {
            match &rows[found] {
                Row::Item(index) => {
                    let id = items[*index].case.id.clone();
                    self.go_to_item(root, &id, window, cx);
                }
                Row::Text(index) => self.go_to_text(root, *index, window, cx),
                Row::Document { id, .. } => {
                    let id = id.clone();
                    self.go_to_document(root, &id, !forward, only_clashes, window, cx);
                }
                Row::Part(_) => {}
            }
        }
    }

    fn go_to_text(
        &mut self,
        root: &Path,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(review) = self.file_review_mut(root) {
            review.current = None;
        }
        if let Some(tab) = self.tabs.active().cloned() {
            tab.update(cx, |view, cx| view.select_review(index, window, cx));
        }
        self.scroll_file_review(root, cx);
    }

    fn go_to_document(
        &mut self,
        root: &Path,
        id: &str,
        last: bool,
        only_clashes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self
            .file_review(root)
            .and_then(|review| Some(review.changed.get(id)?.file.clone()))
        else {
            return;
        };
        if !self.show_part(root, &file, window, cx) {
            return;
        }
        let items = self.tabs.active().and_then(|tab| {
            let items = &tab.read(cx).review.as_ref()?.items;
            let clash = items.iter().position(|item| item.is_clash);
            Some(match (only_clashes, last) {
                (true, _) => clash.unwrap_or(0),
                (false, true) => items.len().saturating_sub(1),
                (false, false) => 0,
            })
        });
        self.go_to_text(root, items.unwrap_or(0), window, cx);
    }

    /// Goes to an item, and to where it is if that is a place.
    fn go_to_item(&mut self, root: &Path, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.file_review_mut(root) else {
            return;
        };
        let item = review.resolved.items.iter().find(|item| item.case.id == id);
        let Some(case) = item.map(|item| item.case.clone()) else {
            return;
        };
        review.current = Some(id.to_owned());
        let file = Container::open(root).ok().and_then(|live| {
            let parts = Container::parts(live.entries()).ok()?;
            let part = parts.iter().find(|part| part.id() == case.part.id)?;
            Some(FolioDocument::file(part).to_owned())
        });
        if let Some(file) = file
            && self.show_part(root, &file, window, cx)
        {
            if let Some(view) = self.active_view().cloned() {
                let (section, cells) = on_sheet(&case.place);
                view.update(cx, |view, cx| view.go_to_other(&section, cells, window, cx));
            } else if let Some(tab) = self.tabs.active().cloned()
                && tab.read(cx).is_slides()
                && let Some(slide) = on_slide(&case.place)
            {
                tab.update(cx, |view, cx| view.go_to_slide(slide, window, cx));
            }
        }
        self.scroll_file_review(root, cx);
    }

    /// Where the person is comes in sight in the panel.
    fn scroll_file_review(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(review) = self.file_review(root) else {
            return;
        };
        let text = self
            .tabs
            .active()
            .and_then(|tab| tab.read(cx).review.as_ref());
        let current = text.map(|text| text.current);
        let at = self.rows(review, cx).iter().position(|row| match row {
            Row::Item(index) => {
                review.current.as_ref() == Some(&review.resolved.items[*index].case.id)
            }
            Row::Text(index) => review.current.is_none() && current == Some(*index),
            _ => false,
        });
        if let Some(at) = at {
            review.scroll.scroll_to_item(at);
        }
        cx.notify();
    }

    // Finishing ------------------------------------------------------------------------

    /// Ends the review with what the working folio is now, if nothing has to be decided any more.
    pub(crate) fn finish_file_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.active_file_review(cx) else {
            return;
        };
        let root = review.root.clone();
        let left = self.left_in_file_review(review, cx);
        if !self.is_still_asked(&root, window, cx) {
            return;
        }
        let mut args = FluentArgs::new();
        args.set("count", left.others);
        if left.clashes > 0 {
            args.set("count", left.clashes);
            self.go_in_file_review(&root, Way::First, true, window, cx);
            self.status = Some(tr_args("file-review-decide-first", &args));
            cx.notify();
            return;
        }
        if left.others == 0 {
            return self.write_file_review(&root, window, cx);
        }
        let answer = window.prompt(
            PromptLevel::Info,
            &tr_args("file-review-finish-title", &args),
            Some(&tr("file-review-finish-detail")),
            &[
                PromptButton::ok(tr("file-review-finish")),
                PromptButton::cancel(tr("cancel")),
            ],
            cx,
        );
        cx.spawn_in(window, async move |workspace, cx| {
            if answer.await.ok() == Some(0) {
                _ = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.write_file_review(&root, window, cx);
                });
            }
        })
        .detach();
    }

    fn write_file_review(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_still_asked(root, window, cx) || !self.keep_file_review(root, window, cx) {
            return;
        }
        let review = self.file_review(root).expect("it is asked");
        let title = review.title.clone();
        let written = (|| {
            let live = Container::open(root)?;
            let Some(bytes) = review.review.finish(live.entries()).map_err(other)? else {
                return Ok(false);
            };
            let result = format!("result.{}", review.extension);
            atomic_write(&review.folder.join(&result), &bytes)?;
            let finished = Finished {
                version: VERSION,
                result,
                sha256: sha256(&bytes),
            };
            write_json(&review.folder.join(FINISHED), &finished)?;
            Ok::<_, io::Error>(true)
        })();
        let mut args = FluentArgs::new();
        args.set("title", title);
        match written {
            Ok(true) => {
                self.leave_file_review(root, window, cx);
                self.status = Some(tr_args("file-review-done", &args));
            }
            Ok(false) => self.status = Some(tr_args("file-review-one-part", &args)),
            Err(error) => self.file_error(root, error, cx),
        }
        cx.notify();
    }
}
