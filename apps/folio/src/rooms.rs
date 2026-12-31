//! A folio that several people edit at the same time. A server puts what they do in one order,
//! and [`Session`] has the folio as it is there with what was done here.
//!
//! In the window it is a folio like any other, in a file that follows the room, so everything
//! that works with folios works with it. The views of its parts give the room what somebody does
//! in them, and get what others do. Nobody has to save it.

mod people;
mod sheets;

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use fluent_bundle::FluentArgs;
use folio_editor::EditorEvent;
use folio_join::{Holds, Link, News, Session, Status};
use folio_package::{Container, Entries};
use folio_room::{
    Blob, Change, Closed, Person, Refusal, Replica, Role, State, TextChange, edits_between,
};
use gpui_kit::*;
use shell::start::Place;

use crate::{
    document_view::{DiskStamp, DocumentView},
    documents::Location,
    l10n::{key, tr, tr_args},
    ui_assets::COLOR_SYNCKHUB,
    workspace::Workspace,
};

/// The file has what was done after so much quiet, and at the latest after `AT_MOST`.
const FOLLOW: Duration = Duration::from_millis(700);
const AT_MOST: Duration = Duration::from_secs(5);
/// The file of the room as this app wrote it last. What differs from it was a program.
const LAST: &str = ".last";
/// What a program wrote, from when it is taken until the app writes the file again. The mark of
/// the state that is kept says whether that has it already.
const TAKEN: &str = ".taken-";
/// The new file until it is in its place, by the window itself or on another thread.
const NEW: &str = ".new";
const NEXT: &str = ".next";
/// How often the file is read again because somebody was faster to write it.
const TRIES: usize = 5;
/// How often the room is asked for news and the file is looked at, without a reason.
const TICK: Duration = Duration::from_millis(500);
/// The longest that the app waits before it ends. What is not saved then, the next one saves who
/// comes into the room.
const LEAVING: Duration = Duration::from_secs(30);
/// A copy of a folio that nobody opened for so long goes.
const FORGET: Duration = Duration::from_secs(60 * 60 * 24 * 60);

pub(crate) struct OpenRoom {
    session: Session,
    folder: PathBuf,
    /// Its file, once the folio is here.
    root: Option<PathBuf>,
    /// The folio as the file has it, and which file that is.
    file: Option<(State, DiskStamp)>,
    /// Whether the views read the whole file again after it.
    writing: Option<(bool, Task<()>)>,
    /// When the first and the last thing was done that the file has not.
    changed: Option<(Instant, Instant)>,
    /// More than the words of its parts changed since the file was written.
    is_other_package: bool,
    /// The parts are to be shown once the folio is here.
    shows: bool,
    people: Vec<Person>,
    colors: people::Colors,
    sheets: Option<sheets::Shared>,
    wake: async_channel::Sender<()>,
    _listens: Task<()>,
}

impl OpenRoom {
    /// What the person may do now.
    fn role(&self) -> Role {
        match self.session.status() {
            Status::Closed(_) => Role::View,
            _ if !self.session.is_open() => Role::View,
            _ => self.session.role(),
        }
    }

    fn note(&mut self, is_other_package: bool) {
        let now = Instant::now();
        let (first, _) = self.changed.unwrap_or((now, now));
        self.changed = Some((first, now));
        self.is_other_package |= is_other_package;
    }

    /// Writes the folio as it is now, before anything else happens. If somebody wrote the file
    /// since it was read, that has to be taken first, and this is false.
    fn write(&mut self, root: &Path) -> io::Result<bool> {
        // What is kept is never older than the file.
        _ = self.session.keep()?.recv();
        let entries = self.session.entries()?;
        let state = self.session.state().expect("it is here").clone();
        let new = self.folder.join(NEW);
        prepare(&new, &entries)?;
        let stamp = match &self.file {
            Some((_, stamp)) => *stamp,
            None => DiskStamp::read(root)?,
        };
        let Some(stamp) = place(stamp, &new, root)? else {
            return Ok(false);
        };
        if let Some((is_other_package, _)) = self.writing.take() {
            self.is_other_package |= is_other_package;
        }
        self.file = Some((state, stamp));
        self.changed = None;
        Ok(true)
    }

    /// Takes what a program wrote into the file, if any did, and gives what differs here then or
    /// why it was not taken. The file is to be written again after it.
    fn take_file(&mut self, root: &Path) -> io::Result<Option<io::Result<Change>>> {
        let Some((base, stamp)) = self.file.clone() else {
            return Ok(None);
        };
        let now = DiskStamp::read(root)?;
        if now == stamp || !self.session.is_open() {
            return Ok(None);
        }
        if now == DiskStamp::Missing {
            self.file = Some((base, now));
            self.note(false);
            return Ok(Some(Ok(Change::default())));
        }
        let bytes = std::fs::read(root)?;
        let entries = Container::read(&bytes)?;
        if DiskStamp::read(root)? != now {
            // It is another one already.
            return Err(io::ErrorKind::Interrupted.into());
        }
        let role = self.role();
        let taken = self.session.edit(|own| {
            let wrote = own.read_entries(&base, &entries)?;
            let taken = own.take_state(&base, &wrote, role);
            Ok::<_, io::Error>((wrote, taken))
        });
        let (wrote, taken) = taken.expect("it is open")?;
        // An older one goes when the file is written, as what is kept can still say that one.
        let hash = Blob::of(&bytes).hash;
        match std::fs::write(self.folder.join(format!("{TAKEN}{hash}")), &bytes) {
            Ok(()) => self.session.set_mark(hash),
            // It is taken. Without the copy it is only taken again if the app is killed now.
            Err(error) => eprintln!("{}: {error}", self.folder.display()),
        }
        self.file = Some((wrote, now));
        self.note(true);
        Ok(Some(taken))
    }

    /// Before the room is left. What programs write into the file from then on is found when
    /// somebody comes back.
    fn settle(&mut self) -> io::Result<()> {
        let Some(root) = self.root.clone() else {
            return Ok(());
        };
        for _ in 0..TRIES {
            match self.take_file(&root) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                taken => _ = taken?,
            }
            if self.changed.is_some() && !self.write(&root)? {
                continue;
            }
            let stamp = self.file.as_ref().map(|(_, stamp)| *stamp);
            if Some(DiskStamp::read(&root)?) == stamp {
                break;
            }
        }
        Ok(())
    }

    /// Takes what programs wrote into the file since this app wrote it, before it left the room
    /// or ended in any way.
    fn take_what_was_written(&mut self, root: &Path) -> io::Result<()> {
        let stamp = DiskStamp::read(root)?;
        let now = std::fs::read(root)?;
        let read = |name: &str| match std::fs::read(self.folder.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        };
        // It can have ended with the file in its place, and before this had its name.
        let is_own = [NEW, NEXT].iter().any(|new| {
            let copy = std::fs::read(self.folder.join(new).with_extension("copy"));
            copy.is_ok_and(|copy| copy == now)
        });
        let taken = read(&format!("{TAKEN}{}", self.session.mark()))?;
        let known = match is_own {
            true => Some(now.clone()),
            false => taken.or(read(LAST)?),
        };
        let Some(known) = known else {
            return Ok(());
        };
        let entries = Container::read(&known)?;
        let state = self.session.state().cloned();
        let state = state.ok_or(io::ErrorKind::NotFound)?;
        let base = self.session.edit(|own| own.read_entries(&state, &entries));
        let base = base.expect("it is open")?;
        // Whoever writes from here on writes another file than this one.
        let stamp = if known == now {
            stamp
        } else {
            DiskStamp::Unchecked
        };
        self.file = Some((base, stamp));
        match self.take_file(root) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(()),
            taken => taken?.transpose().map(drop),
        }
    }

    /// The name of the folio.
    pub(crate) fn title(&self) -> SharedString {
        self.session.title().to_owned().into()
    }

    /// The name of the person there.
    fn name(&self) -> SharedString {
        self.session.name().to_owned().into()
    }

    /// What the status bar says.
    fn status(&self) -> SharedString {
        match self.session.status() {
            Status::Saved => match self.session.role() {
                Role::Edit => tr("saved"),
                Role::Suggest => tr("room-suggest"),
                Role::Comment => tr("room-comment"),
                Role::View => tr("room-view"),
            },
            Status::Sending => tr("room-saving"),
            Status::Away => tr("room-away"),
            Status::Busy => tr("room-busy"),
            Status::Locked => tr("room-locked"),
            Status::Closed(Closed::OtherVersion) => tr("room-other-version"),
            Status::Closed(Closed::Gone) => tr("room-gone"),
            Status::Closed(_) => tr("room-not-allowed"),
        }
    }
}

/// Writes a file that is to be the one of the room, and a copy to know it by.
fn prepare(new: &Path, entries: &Entries) -> io::Result<()> {
    std::fs::write(new, Container::to_bytes(entries)?)?;
    std::fs::copy(new, new.with_extension("copy")).map(drop)
}

/// Puts it in the place of the one that was read last, unless that is another one now.
fn place(stamp: DiskStamp, new: &Path, root: &Path) -> io::Result<Option<DiskStamp>> {
    let placed = stamp.place(new, root)?;
    if placed.is_some() {
        std::fs::rename(new.with_extension("copy"), new.with_file_name(LAST))?;
        let folder = new.parent().expect("it is in a folder");
        for entry in std::fs::read_dir(folder)?.flatten() {
            if entry.file_name().to_string_lossy().starts_with(TAKEN) {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(placed)
}

/// A name for a file, which the system takes.
pub(crate) fn clean_name(title: &str) -> String {
    let clean = |c: char| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
        c if c.is_control() => '-',
        c => c,
    };
    let name: String = title.chars().take(80).map(clean).collect();
    let name = name.trim().trim_matches('.');
    if name.is_empty() { "Folio" } else { name }.to_owned()
}

pub(crate) fn file_name(title: &str) -> String {
    format!("{}.folio", clean_name(title))
}

impl Workspace {
    fn rooms_folder(&self) -> PathBuf {
        self.directory.join("rooms")
    }

    pub(crate) fn room(&self, root: &Path) -> Option<&OpenRoom> {
        self.rooms
            .iter()
            .find(|room| room.root.as_deref() == Some(root))
    }

    fn room_mut(&mut self, root: &Path) -> Option<&mut OpenRoom> {
        self.rooms
            .iter_mut()
            .find(|room| room.root.as_deref() == Some(root))
    }

    /// What somebody may do in a folio, if it is in a room.
    pub(crate) fn role_in(&self, root: &Path) -> Option<Role> {
        self.room(root).map(OpenRoom::role)
    }

    /// Whether others edit the folio of these sheets or this document too.
    pub(crate) fn is_in_room(&self, id: EntityId, cx: &App) -> bool {
        self.root_of(id, cx)
            .is_some_and(|root| self.room(&root).is_some())
    }

    /// Whether the fields, the parts and everything else of a folio can change here.
    fn may_edit(&self, root: &Path) -> bool {
        self.role_in(root).is_none_or(|role| role == Role::Edit)
    }

    /// Whether the app can end now. If it is the last one in a room, the file of the folio is
    /// saved first.
    pub(crate) fn may_leave_rooms(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let since = match self.leaving {
            Some(since) => since,
            None => {
                // What a program wrote last goes into the room and the views too, for they go on
                // until the room has everything.
                let roots = self.rooms.iter().filter_map(|room| room.root.clone());
                for root in roots.collect::<Vec<_>>() {
                    self.read_room_file(&root, window, cx);
                }
                *self.leaving.insert(Instant::now())
            }
        };
        let mut may = self.left.iter().all(Holds::is_over);
        for room in &mut self.rooms {
            may &= room.session.leave();
        }
        may || since.elapsed() > LEAVING
    }

    /// Before the app ends.
    pub(crate) fn keep_rooms(&mut self) -> io::Result<()> {
        for room in &mut self.rooms {
            room.settle()?;
            room.session.keep()?;
        }
        Ok(())
    }

    /// How it is with the room of what is in front.
    pub(crate) fn room_status(&self, cx: &App) -> Option<SharedString> {
        Some(self.room_in_front(cx)?.status())
    }

    pub(crate) fn room_in_front(&self, cx: &App) -> Option<&OpenRoom> {
        let id = match self.active_book() {
            Some(book) => book.id(),
            None => self.tabs.active_id()?,
        };
        self.room(&self.root_of(id, cx)?)
    }

    #[cfg(test)]
    pub(crate) fn hear_rooms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folders: Vec<_> = self.rooms.iter().map(|room| room.folder.clone()).collect();
        for folder in folders {
            self.hear_room(&folder, window, cx);
        }
    }

    /// As when the app ends.
    #[cfg(test)]
    pub(crate) fn end_rooms(&mut self, cx: &mut Context<Self>) {
        shell::session::checkpoint(self, true, cx);
        self.keep_rooms().unwrap();
        self.rooms.clear();
    }

    #[cfg(test)]
    pub(crate) fn is_room_saved(&self) -> bool {
        let room = self.rooms.first();
        room.is_some_and(|room| room.session.status() == Status::Saved)
    }

    #[cfg(test)]
    pub(crate) fn room_root(&self) -> Option<PathBuf> {
        self.rooms.first()?.root.clone()
    }

    // Going in and out ---------------------------------------------------------------

    /// Goes to the folio that a link is of.
    pub(crate) fn join(&mut self, link: Link, window: &mut Window, cx: &mut Context<Self>) {
        self.enter(link, true, window, cx);
    }

    /// A link that somebody clicked or pasted.
    pub(crate) fn open_url(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        match Link::parse(url) {
            Some(link) => self.join(link, window, cx),
            None => {
                self.status = Some(tr("room-wrong-link"));
                cx.notify();
            }
        }
    }

    /// The folder of the room whose file this is.
    fn room_folder_of(&self, root: &Path) -> Option<PathBuf> {
        let folder = root.parent()?;
        let rooms = self.rooms_folder();
        let is_there = folder.parent().is_some_and(|parent| {
            parent == rooms
                || dunce::canonicalize(&rooms).is_ok_and(|rooms| {
                    dunce::canonicalize(parent).is_ok_and(|parent| parent == rooms)
                })
        });
        is_there.then(|| folder.to_owned())
    }

    /// Where the folio of a room is. Its file is in a folder that nobody knows.
    pub(crate) fn place_of_room(&self, root: &Path) -> Option<Place> {
        let (link, _) = Session::kept(&self.room_folder_of(root)?).ok()??;
        Some(match link.place {
            Some(name) => Place {
                sign: Some(COLOR_SYNCKHUB),
                name,
            },
            None => Place {
                sign: None,
                name: link.server.host_str()?.to_owned(),
            },
        })
    }

    /// The name of the room in front, if SynckHub has it and this person came from SynckHub. Who
    /// came with a link for anybody has no account to share with.
    pub(crate) fn room_to_share(&self, cx: &App) -> Option<String> {
        if !crate::synckhub::is_installed(cx) {
            return None;
        }
        let link = self.room_in_front(cx)?.session.link();
        link.place.as_ref()?;
        Some(link.room.clone())
    }

    /// Before the file of a room or of a review is opened, the room or the review is.
    pub(crate) fn enter_room_of(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.room(root).is_some() {
            return;
        }
        let Some(folder) = self.room_folder_of(root) else {
            return self.enter_review_of(root, cx);
        };
        match Session::kept(&folder) {
            Ok(Some((link, _))) => self.enter(link, false, window, cx),
            Ok(None) => {}
            Err(error) => self.file_error(root, error, cx),
        }
    }

    /// Goes back to where something waits that the room does not have, and forgets the folios
    /// that were not open for a long time.
    pub(crate) fn send_what_waits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(folders) = std::fs::read_dir(self.rooms_folder()) else {
            return;
        };
        for folder in folders.flatten().map(|entry| entry.path()) {
            if self.rooms.iter().any(|room| room.folder == folder) {
                continue;
            }
            match Session::kept(&folder) {
                Ok(Some((link, true))) => self.enter(link, false, window, cx),
                Ok(Some((_, false))) if is_forgotten(&folder) => {
                    _ = std::fs::remove_dir_all(&folder);
                }
                _ => {}
            }
        }
    }

    /// Looks for the servers that are away, now that somebody is at the window.
    pub(crate) fn try_rooms(&self) {
        for room in &self.rooms {
            room.session.try_now();
        }
    }

    fn enter(&mut self, link: Link, shows: bool, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.rooms_folder().join(link.key());
        let known = self.rooms.iter().position(|room| room.folder == folder);
        if let Some(at) = known {
            let room = &mut self.rooms[at];
            let is_over = matches!(room.session.status(), Status::Closed(_));
            if !is_over || room.session.link() == &link {
                room.shows |= shows;
                room.session.try_now();
                return self.show_room(at, window, cx);
            }
            // The new ticket may open it again.
            drop(self.rooms.remove(at));
        }
        let (wake, woken) = async_channel::bounded(1);
        let call = wake.clone();
        let session = Session::new(link, folder.clone(), move || {
            _ = call.try_send(());
        });
        let session = match session {
            Ok(session) => session,
            Err(error) => return self.file_error(&folder, error, cx),
        };
        let listens = {
            let (folder, tick) = (folder.clone(), wake.clone());
            cx.spawn_in(window, async move |workspace, cx| {
                let ticks = cx.background_spawn({
                    let timer = cx.background_executor().clone();
                    async move {
                        while !tick.is_closed() {
                            timer.timer(TICK).await;
                            _ = tick.try_send(());
                        }
                    }
                });
                while woken.recv().await.is_ok() {
                    let heard = workspace.update_in(cx, |workspace, window, cx| {
                        workspace.hear_room(&folder, window, cx);
                    });
                    if heard.is_err() {
                        break;
                    }
                }
                drop(ticks);
            })
        };
        self.rooms.push(OpenRoom {
            session,
            folder,
            root: None,
            file: None,
            writing: None,
            changed: None,
            is_other_package: false,
            shows,
            people: Vec::new(),
            colors: people::Colors::default(),
            sheets: None,
            wake,
            _listens: listens,
        });
        let at = self.rooms.len() - 1;
        if self.rooms[at].session.is_open() {
            self.show_room(at, window, cx);
        } else if shows {
            self.status = Some(tr("room-joining"));
            cx.notify();
        }
    }

    /// The folio is here, or it is here again.
    fn show_room(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let room = &mut self.rooms[at];
        if !room.session.is_open() {
            return;
        }
        if room.root.is_none() {
            let entries = std::fs::read_dir(&room.folder)
                .into_iter()
                .flatten()
                .flatten();
            // With the name that the folio has now, or had.
            let now = room.folder.join(file_name(room.session.title()));
            let known = entries
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "folio"))
                .max_by_key(|path| *path == now);
            if let Some(known) = &known
                && let Err(error) = room.take_what_was_written(known)
            {
                eprintln!("{}: {error}", known.display());
                room.file = None;
            }
            let title = room.session.title();
            let root = known.unwrap_or_else(|| room.folder.join(file_name(title)));
            for _ in 0..TRIES {
                match room.write(&root) {
                    Ok(true) => break,
                    Ok(false) => _ = room.take_file(&root),
                    Err(error) => return self.file_error(&root, error, cx),
                }
            }
            // The rest of the window has it by this name.
            let root = dunce::canonicalize(&root).unwrap_or(root);
            self.rooms[at].root = Some(root.clone());
            self.follow_whole_room(&root, window, cx);
        }
        let room = &mut self.rooms[at];
        let root = room.root.clone().expect("it has a file");
        if std::mem::take(&mut room.shows) {
            self.status = None;
            if self.show_folio(&root, window, cx) {
                self.note_recent(root, false, cx);
            }
        }
        cx.notify();
    }

    /// A folio of which nothing is open any more, and that the room has as it is here, is left.
    fn leave_rooms(&mut self, cx: &App) {
        let is_open = |room: &OpenRoom| {
            let root = room.root.as_deref();
            root.is_none() && room.shows
                || self
                    .parts()
                    .any(|part| root.is_some() && self.root_of(part, cx).as_deref() == root)
        };
        let open: Vec<bool> = self.rooms.iter().map(is_open).collect();
        let mut open = open.into_iter();
        self.rooms.retain_mut(|room| {
            let is_over = matches!(room.session.status(), Status::Closed(_));
            let stays = open.next() == Some(true) || !is_over && !room.session.is_saved();
            if !stays {
                if let Err(error) = room.settle() {
                    eprintln!("{}: {error}", room.folder.display());
                }
                self.left.push(room.session.holds());
            }
            stays
        });
        self.left.retain(|left| !left.is_over());
    }

    // What comes from the room ---------------------------------------------------------

    pub(crate) fn hear_room(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.rooms.iter().position(|room| room.folder == folder) else {
            return;
        };
        let root = self.rooms[at].root.clone();
        if let Some(root) = &root {
            if let Some(view) = self.book_at(root).map(|book| book.view.clone())
                && view.read(cx).has_plain_waiting()
            {
                view.update(cx, |view, cx| view.take_plain(cx));
            }
            self.tell_room(root, window, cx);
        }
        let (role, news) = {
            let room = &mut self.rooms[at];
            (room.role(), room.session.poll())
        };
        let mut is_news = false;
        let mut changes = Vec::new();
        for one in news {
            is_news |= !matches!(one, News::Changed(_));
            match one {
                News::Opened => {}
                News::Changed(change) => changes.push(change),
                News::People | News::Status => {}
                News::Files => self.rooms[at].note(true),
                News::Refused(reason, copy) => self.say_refused(reason, copy, cx),
            }
        }
        if let Some(root) = root.as_ref().filter(|_| !changes.is_empty()) {
            self.show_changes(root, &changes, window, cx);
        }
        if self.rooms[at].session.is_open() && (root.is_none() || self.rooms[at].shows) {
            self.show_room(at, window, cx);
        }
        let Some(root) = self.rooms[at].root.clone() else {
            self.say_closed(at, cx);
            return;
        };
        if self.rooms[at].role() != role {
            self.follow_role(&root, cx);
        }
        self.read_room_file(&root, window, cx);
        self.follow_room_file(at, window, cx);
        self.say_place(&root, cx);
        self.show_people(&root, cx);
        if is_news {
            cx.notify();
        }
        self.leave_rooms(cx);
    }

    /// Nobody can go in with this link, or not now.
    fn say_closed(&mut self, at: usize, cx: &mut Context<Self>) {
        let room = &mut self.rooms[at];
        if !room.shows {
            return;
        }
        match room.session.status() {
            Status::Closed(_) => {
                self.status = Some(room.status());
                self.rooms.remove(at);
            }
            Status::Busy => self.status = Some(tr("room-joining-busy")),
            Status::Locked => self.status = Some(tr("room-joining-locked")),
            _ => return,
        }
        cx.notify();
    }

    fn say_refused(&mut self, reason: Refusal, copy: PathBuf, cx: &mut Context<Self>) {
        let mut args = FluentArgs::new();
        args.set("path", copy.to_string_lossy().into_owned());
        let why = match reason {
            Refusal::Role => key("room-refused-role"),
            Refusal::TooLarge => key("room-refused-size"),
            Refusal::Files | Refusal::Broken => key("room-refused"),
        };
        self.status = Some(tr_args(why, &args));
        cx.notify();
    }

    /// The views get what is different in the folio.
    fn show_changes(
        &mut self,
        root: &Path,
        changes: &[Change],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let views = self.documents_of(root, cx);
        let Some(room) = self.room_mut(root) else {
            return;
        };
        room.note(changes.iter().any(Change::is_of_package));
        let Some(state) = room.session.state().cloned() else {
            return;
        };
        for view in views {
            view.update(cx, |view, cx| {
                view.follow_changes(&state, changes, window, cx)
            });
        }
        self.show_changes_in_sheets(root, changes, window, cx);
        cx.notify();
    }

    /// The views show the folio as it is now, whatever they had.
    fn follow_whole_room(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_role(root, cx);
        let views = self.documents_of(root, cx);
        let Some(state) = self
            .room(root)
            .and_then(|room| room.session.state())
            .cloned()
        else {
            return;
        };
        for view in views {
            view.update(cx, |view, cx| {
                view.follow_state(&state, window, cx);
                view.follow_room_file(cx);
            });
        }
        self.share_sheets(root, window, cx);
    }

    fn follow_role(&mut self, root: &Path, cx: &mut Context<Self>) {
        let Some(room) = self.room(root) else {
            return;
        };
        let (role, name) = (room.role(), room.name());
        for view in self.documents_of(root, cx) {
            view.update(cx, |view, cx| view.set_role(Some(role), name.clone(), cx));
        }
        self.follow_role_in_sheets(root, cx);
    }

    /// A view of a part was opened.
    pub(crate) fn share_view(
        &mut self,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = tab.read(cx).folio_path() else {
            return;
        };
        let Some(room) = self.room(&root) else {
            return;
        };
        let (role, state) = (room.role(), room.session.state().cloned());
        let name = room.name();
        tab.update(cx, |view, cx| {
            view.set_role(Some(role), name, cx);
            if let Some(state) = state {
                view.follow_state(&state, window, cx);
            }
        });
    }

    // What the person does ---------------------------------------------------------------

    /// Something happened in the text of a view.
    pub(crate) fn tell_edit(
        &mut self,
        tab: &Entity<DocumentView>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = tab.read(cx).folio_path() else {
            return;
        };
        if self.room(&root).is_none() {
            return;
        }
        match event {
            EditorEvent::Edited {
                edits, snapshot, ..
            } => {
                let edits = edits.iter().map(|edit| {
                    let new: String = snapshot.text_for_range(edit.new.clone()).collect();
                    (edit.old.clone(), new)
                });
                self.tell_view(&root, tab, edits.collect(), window, cx);
            }
            EditorEvent::FieldValuesChanged { .. } => self.tell_fields(&root, tab, window, cx),
            EditorEvent::SelectionChanged => self.wake_room(&root),
            _ => {}
        }
    }

    pub(crate) fn wake_room(&self, root: &Path) {
        if let Some(room) = self.room(root) {
            _ = room.wake.try_send(());
        }
    }

    fn tell_fields(
        &mut self,
        root: &Path,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fields) = tab.read(cx).editor.read(cx).package_fields().cloned() else {
            return;
        };
        let state = self.room(root).and_then(|room| room.session.state());
        if state.is_none_or(|state| state.fields() == *fields) {
            return;
        }
        if !self.may_edit(root) {
            return self.show_again(root, tab, window, cx);
        }
        self.do_in_room(root, |own| own.take_fields(&fields));
        for other in self.documents_of(root, cx) {
            let editor = other.read(cx).editor.clone();
            if editor.read(cx).package_fields() != Some(&fields) {
                editor.update(cx, |editor, cx| {
                    editor.set_package_fields(Some(fields.clone()), cx);
                });
            }
        }
    }

    /// Somebody changed the slides of a view.
    pub(crate) fn tell_slides(
        &mut self,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(root) = tab.read(cx).folio_path() {
            self.tell_view(&root, tab, Vec::new(), window, cx);
        }
    }

    /// Somebody commented in a view.
    pub(crate) fn tell_comments(
        &mut self,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = tab.read(cx);
        let Some((root, id)) = view.folio_path().zip(view.folio_document_id.clone()) else {
            return;
        };
        let Some(role) = self.role_in(&root) else {
            return;
        };
        // Their places are in the text as it is now.
        self.tell_view(&root, tab, Vec::new(), window, cx);
        if role < Role::Comment {
            return self.show_again(&root, tab, window, cx);
        }
        let Some(threads) = tab.read(cx).comments_for_save(cx) else {
            return;
        };
        self.do_in_room(&root, |own| own.take_threads(&id, &threads));
    }

    /// The view has what the room has, as what was done in it is not for this person to do.
    fn show_again(
        &mut self,
        root: &Path,
        tab: &Entity<DocumentView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.room(root).and_then(|room| room.session.state());
        if let Some(state) = state.cloned() {
            tab.update(cx, |view, cx| view.follow_state(&state, window, cx));
            self.status = self.role_in(root).map(refusal);
            cx.notify();
        }
    }

    /// All views give what the room does not have yet. Usually it has everything.
    fn tell_room(&mut self, root: &Path, window: &mut Window, cx: &mut Context<Self>) {
        for tab in self.documents_of(root, cx) {
            self.tell_view(root, &tab, Vec::new(), window, cx);
        }
        self.tell_sheets(root, window, cx);
    }

    fn tell_view(
        &mut self,
        root: &Path,
        tab: &Entity<DocumentView>,
        guess: Vec<folio_format::commands::Edit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = tab.read(cx);
        let Some(id) = view.folio_document_id.clone() else {
            return;
        };
        let Some(state) = self.room(root).and_then(|room| room.session.state()) else {
            return;
        };
        if let Some(deck) = view.shared_deck() {
            let is_same = state.deck(&id).is_none_or(|was| {
                was.text() == deck.text() && was.identities() == deck.identities()
            });
            if is_same {
                return;
            }
            if !view.may_write() {
                return self.show_again(root, tab, window, cx);
            }
            let deck = deck.clone();
            // The comments are on the same things, wherever those are in the text now.
            let threads = view.comments_for_save(cx);
            let threads = threads.filter(|threads| !threads.is_empty());
            self.do_in_room(root, |own| {
                own.take_deck(&id, &deck);
                if let Some(threads) = threads {
                    own.take_threads(&id, &threads);
                }
            });
        } else if let Some(was) = state.text(&id) {
            let now = view.editor.read(cx).snapshot().text();
            if was == now {
                return;
            }
            if !view.may_write() {
                return self.show_again(root, tab, window, cx);
            }
            self.do_in_room(root, |own| own.take_text(&id, &now, guess));
            let state = self.room(root).and_then(|room| room.session.state());
            let authors = state.and_then(|state| state.authors(&id)).cloned();
            tab.update(cx, |view, cx| view.follow_names(authors.as_deref(), cx));
        }
    }

    fn do_in_room<T>(&mut self, root: &Path, work: impl FnOnce(&mut Replica) -> T) -> Option<T> {
        let room = self.room_mut(root)?;
        room.note(false);
        room.session.edit(work)
    }

    // The file ---------------------------------------------------------------------------

    /// What was done in the window is in the file now.
    pub(crate) fn flush_room(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.tell_room(root, window, cx);
        self.read_room_file(root, window, cx);
        let Some(at) = self
            .rooms
            .iter()
            .position(|room| room.root.as_deref() == Some(root))
        else {
            return false;
        };
        for _ in 0..TRIES {
            if self.rooms[at].changed.is_none() {
                return true;
            }
            match self.rooms[at].write(root) {
                Ok(true) => {
                    let is_other = std::mem::take(&mut self.rooms[at].is_other_package);
                    self.room_file_changed(at, is_other, window, cx);
                    return true;
                }
                Ok(false) => self.read_room_file(root, window, cx),
                Err(error) => {
                    self.file_error(root, error, cx);
                    return false;
                }
            }
        }
        false
    }

    /// Some program or another part of the window wrote the file.
    pub(crate) fn read_room_file(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .rooms
            .iter()
            .position(|room| room.root.as_deref() == Some(root))
        else {
            return;
        };
        for _ in 0..TRIES {
            let is_same = match (&self.rooms[at].file, DiskStamp::read(root)) {
                (Some((_, stamp)), Ok(now)) => *stamp == now,
                _ => true,
            };
            if is_same || !self.rooms[at].session.is_open() {
                return;
            }
            self.tell_room(root, window, cx);
            match self.rooms[at].take_file(root) {
                Ok(None) => return,
                Ok(Some(Ok(change))) if change.is_empty() => {}
                Ok(Some(Ok(change))) => self.show_changes(root, &[change], window, cx),
                Ok(Some(Err(error))) if error.kind() == io::ErrorKind::PermissionDenied => {
                    self.status = self.role_in(root).map(refusal);
                }
                Ok(Some(Err(error))) => self.file_error(root, error, cx),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    // One that is half written is read the next time, and one that stays so is
                    // written again.
                    let written = std::fs::metadata(root).and_then(|file| file.modified());
                    let since = written.ok().and_then(|written| written.elapsed().ok());
                    let Some((_, stamp)) = &mut self.rooms[at].file else {
                        return;
                    };
                    match DiskStamp::read(root) {
                        Ok(now) if since.is_some_and(|since| since > FOLLOW * 5) => *stamp = now,
                        _ => return,
                    }
                }
            }
            match self.rooms[at].write(root) {
                Ok(true) => {
                    self.rooms[at].is_other_package = false;
                    return self.room_file_changed(at, true, window, cx);
                }
                Ok(false) => {}
                Err(error) => return self.file_error(root, error, cx),
            }
        }
    }

    /// Lets the file follow in a while, on another thread.
    fn follow_room_file(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let room = &mut self.rooms[at];
        let is_due = room.changed.is_some_and(|(first, last)| {
            room.is_other_package || last.elapsed() >= FOLLOW || first.elapsed() >= AT_MOST
        });
        let Some((_, stamp)) = room
            .file
            .as_ref()
            .filter(|_| is_due && room.writing.is_none())
        else {
            return;
        };
        let stamp = *stamp;
        // What is kept is never older than the file.
        let kept = match room.session.keep() {
            Ok(kept) => Some(kept),
            Err(error) => {
                eprintln!("{}: {error}", room.folder.display());
                None
            }
        };
        let Ok(entries) = room.session.entries() else {
            return;
        };
        let state = room.session.state().expect("it has entries").clone();
        let is_other_package = std::mem::take(&mut room.is_other_package);
        room.changed = None;
        let new = room.folder.join(NEXT);
        let written = cx.background_spawn({
            let new = new.clone();
            async move {
                _ = kept.map(|kept| kept.recv());
                prepare(&new, &entries)
            }
        });
        let folder = room.folder.clone();
        let task = cx.spawn_in(window, async move |workspace, cx| {
            let written = written.await;
            _ = workspace.update_in(cx, |workspace, window, cx| {
                let rooms = &mut workspace.rooms;
                let Some(at) = rooms.iter().position(|room| room.folder == folder) else {
                    return;
                };
                let room = &mut rooms[at];
                room.writing = None;
                let root = room.root.clone().expect("it has a file");
                // If somebody wrote it meanwhile, that is read first.
                let placed = written.and_then(|()| place(stamp, &new, &root));
                match placed {
                    Ok(Some(stamp)) => {
                        room.file = Some((state, stamp));
                        // What came meanwhile is not in it, and is read the next time.
                        workspace.room_file_changed(at, is_other_package, window, cx);
                    }
                    Ok(None) => room.note(is_other_package),
                    Err(error) => {
                        room.note(is_other_package);
                        workspace.file_error(&root, error, cx);
                    }
                }
            });
        });
        room.writing = Some((is_other_package, task));
    }

    /// The file has the folio as it is. What reads it reads it again.
    fn room_file_changed(
        &mut self,
        at: usize,
        is_other_package: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let room = &self.rooms[at];
        let Some((root, state)) = room.root.clone().zip(room.session.state().cloned()) else {
            return;
        };
        if is_other_package {
            let parts = state.parts();
            for view in self.documents_of(&root, cx) {
                let id = view.read(cx).folio_document_id.clone();
                let part = parts.iter().find(|part| Some(part.id()) == id.as_deref());
                match part {
                    Some(part) => view.update(cx, |view, cx| {
                        let location = Location::folio_document(root.clone(), part.file());
                        view.location = Some(location);
                        view.follow_room_file(cx);
                        // The names are those that everybody has.
                        view.follow_names(state.authors(part.id()).map(|names| &**names), cx);
                    }),
                    // Somebody deleted it.
                    None => self.forget_tab(view.entity_id(), window, cx),
                }
            }
            self.follow_package_in_sheets(&root, cx);
            self.refresh_explorer(true, cx);
        }
        self.sync_folio_projections(&root, cx);
    }

    /// Writes a copy of the folio that no room follows.
    pub(crate) fn save_room_copy(
        &mut self,
        root: &Path,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.flush_room(root, window, cx) {
            return false;
        }
        let copied = std::fs::read(root).and_then(|bytes| folio_package::write_file(path, &bytes));
        match copied {
            Ok(()) => {
                let mut args = FluentArgs::new();
                args.set("path", path.to_string_lossy().into_owned());
                self.status = Some(tr_args("room-copy-saved", &args));
                self.note_recent(path.to_owned(), false, cx);
                self.refresh_explorer(true, cx);
                cx.notify();
                true
            }
            Err(error) => {
                self.file_error(path, error, cx);
                false
            }
        }
    }
}

/// Whether nobody was there for a long time. What the room refused is kept for them.
fn is_forgotten(folder: &Path) -> bool {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let last = entries
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .max();
    let is_old = last.is_some_and(|last| last.elapsed().is_ok_and(|since| since > FORGET));
    is_old && !folder.join("aside").exists()
}

/// Why somebody with this role cannot do what they tried.
fn refusal(role: Role) -> SharedString {
    tr(match role {
        Role::View => "room-read-only",
        Role::Comment => "room-comment-only",
        Role::Suggest => "room-suggest-only",
        Role::Edit => "room-not-done",
    })
}

impl DocumentView {
    /// What the person may do in the room, or nothing if the folio is only theirs.
    fn set_role(&mut self, role: Option<Role>, name: SharedString, cx: &mut Context<Self>) {
        self.role = role;
        self.name = Some(name);
        self.refresh_fixed(cx);
        self.refresh_dirty(cx);
        cx.notify();
    }

    /// Whether the text can change here.
    pub(crate) fn may_write(&self) -> bool {
        match self.role {
            None | Some(Role::Edit) => true,
            Some(Role::Suggest) => self.is_document() && self.tracking.is_some(),
            Some(Role::View | Role::Comment) => false,
        }
    }

    /// Only who edits the folio changes what others said.
    pub(crate) fn may_change_all(&self) -> bool {
        self.role.is_none_or(|role| role == Role::Edit)
    }

    pub(crate) fn may_comment(&self) -> bool {
        self.role.is_none_or(|role| role >= Role::Comment)
    }

    pub(crate) fn refresh_fixed(&self, cx: &mut Context<Self>) {
        let is_fixed = !self.may_write();
        self.editor
            .update(cx, |editor, _| editor.set_fixed(is_fixed));
    }

    /// Shows what others did, or what the window did in some other way than here. The state is
    /// the one after all changes.
    fn follow_changes(
        &mut self,
        state: &State,
        changes: &[Change],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.folio_document_id.clone() else {
            return;
        };
        let texts = changes.iter().filter_map(|change| change.texts.get(&id));
        let edits = texts.map(|change| match change {
            TextChange::Edit(edits) => edits.clone(),
            _ => Vec::new(),
        });
        // From all of them together one sees better what was written than from the two texts.
        let edits = edits.reduce(|first, second| folio_format::edits::compose(&first, &second));
        if let Some(edits) = edits {
            self.follow_text(&id, state, edits, window, cx);
        }
        if changes.iter().any(|change| change.decks.contains_key(&id))
            && let Some(deck) = state.deck(&id)
        {
            self.follow_deck(deck, window, cx);
        }
        if changes
            .iter()
            .any(|change| change.threads.contains_key(&id))
        {
            self.follow_threads(&id, state, cx);
        }
        let fields: Vec<_> = changes
            .iter()
            .filter(|change| change.has_fields())
            .collect();
        if !fields.is_empty() {
            let follow = |was: &folio_format::Fields| {
                let mut now = None;
                for change in &fields {
                    now = change.follow_fields(now.as_ref().unwrap_or(was)).or(now);
                }
                now
            };
            self.follow_fields(state, follow, cx);
        }
        self.follow_names(state.authors(&id).map(|authors| &**authors), cx);
    }

    fn follow_state(&mut self, state: &State, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.folio_document_id.clone() else {
            return;
        };
        self.follow_text(&id, state, Vec::new(), window, cx);
        if let Some(deck) = state.deck(&id) {
            self.follow_deck(deck, window, cx);
        }
        self.follow_threads(&id, state, cx);
        self.follow_fields(state, |_| None, cx);
        self.follow_names(state.authors(&id).map(|authors| &**authors), cx);
    }

    fn follow_text(
        &mut self,
        id: &str,
        state: &State,
        guess: Vec<folio_format::commands::Edit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(new) = state.text(id) else {
            return;
        };
        let edits = edits_between(&self.editor.read(cx).snapshot().text(), &new, guess);
        if edits.is_empty() {
            return;
        }
        self.editor
            .update(cx, |editor, cx| editor.receive(edits, window, cx));
    }

    fn follow_threads(&mut self, id: &str, state: &State, cx: &mut Context<Self>) {
        self.comments.follow(&state.threads(id), &self.editor, cx);
        if self.is_slides() {
            self.note_remarks(cx);
        }
        cx.notify();
    }

    /// Undo brings back only what was changed here.
    fn follow_fields(
        &mut self,
        state: &State,
        follow: impl Fn(&folio_format::Fields) -> Option<folio_format::Fields>,
        cx: &mut Context<Self>,
    ) {
        let now = state.fields();
        self.editor.update(cx, |editor, cx| {
            editor.follow_fields(follow, cx);
            if editor.package_fields().is_none_or(|fields| **fields != now) {
                editor.set_package_fields(Some(Arc::new(now)), cx);
            }
        });
    }
}
