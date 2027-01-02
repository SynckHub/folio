//! Has a request to the assistant answered. Whichever part it is made from, the
//! assistant gets a copy of all of the folios of the conversation, and what it
//! changes there comes back: into the documents as suggestions, and into the
//! sheets and the presentations at once.
use std::{
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use async_channel::Receiver;
use fluent_bundle::FluentArgs;
use folio_format::Fields;
use folio_package::{Folio, PartKind};
use futures_lite::future::or;
use gpui_kit::{prelude::*, *};
use serde_json::{Value, json};
use sheet_format::Package;
use sheet_view::Done;
use shell::agent::{
    ChatWorkspace as _, Entry, Event, Loan, Message, Talk, Topic as _, Turn, ask, clock, ready,
};

use crate::{
    agent::WorkingCopy,
    agent_chats::Subject,
    agent_parts::{Arranged, about},
    agent_screen::{self, Known, Question, next_question},
    agent_tools::{
        Beside, Contents, Copy, EDITS, Edit, Kind, Part, PartChange, PartId, guide, message_guide,
        place_of, served, written_text,
    },
    agent_ui::Given,
    documents::{DocumentView, Location},
    l10n::{tr, tr_args},
    links::saved_documents,
    preferences::Settings,
    workspace::Workspace,
};

/// Who asked, and where.
#[derive(Clone)]
pub(crate) struct Asker {
    pub talk: WeakEntity<Talk>,
    /// The folio that was in front, if the conversation is about it.
    pub first: Option<Subject>,
    /// Its part that was in front, if it is a document.
    pub front: Option<WeakEntity<DocumentView>>,
}

/// A request at work.
struct Work {
    /// The one that was in front comes first.
    folios: Vec<FolioWork>,
    /// What a document holds on to while it shows the suggestions of this
    /// request.
    holder: Rc<()>,
}

/// One of the folios of a request, and what came back for it so far.
struct FolioWork {
    subject: Subject,
    copy: Copy,
    /// The documents of the copy, in its order.
    documents: Vec<Worked>,
    /// The whole folio had no text, so its page settings are nobody's yet.
    is_new: bool,
    sheets: Done,
    /// How many edits of the sheets and of the list of parts were made in the open folio.
    taken: usize,
    parts: Arranged,
}

/// The texts and the fields as the assistant left them.
type Changed = (Vec<String>, Option<Arc<Fields>>);

struct Worked {
    file: Option<String>,
    sent: WorkingCopy,
    /// The document once it has a tab, and how much of the copy it shows.
    given: Option<(WeakEntity<DocumentView>, Given)>,
    /// Something could not be suggested in it.
    missed: bool,
}

impl Worked {
    fn shown(&self) -> &WorkingCopy {
        self.given
            .as_ref()
            .map_or(&self.sent, |(_, given)| &given.shown)
    }
}

impl FolioWork {
    fn known(&self) -> Known<'_> {
        let mut tabs = self.documents.iter().filter_map(|one| one.given.as_ref());
        Known {
            root: self.subject.root.clone(),
            contents: &self.copy.contents,
            alone: tabs.next().map(|(tab, _)| tab.entity_id()),
        }
    }

    fn file_of(&self, part: &PartId) -> io::Result<String> {
        let file = match part {
            PartId::Text(index) => self.documents.get(*index).and_then(|one| one.file.clone()),
            PartId::Sheet(file) => Some(file.clone()),
        };
        file.ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

impl Work {
    fn contents(&self) -> Vec<&Contents> {
        self.folios.iter().map(|one| &one.copy.contents).collect()
    }

    /// Puts the copy where its tools find it, for an assistant with this name.
    fn write(&mut self, by: &str, folder: &Path) -> Result<(), String> {
        for (index, folio) in self.folios.iter_mut().enumerate() {
            by.clone_into(&mut folio.copy.contents.by);
            let place = place_of(folder, index);
            folio.copy.write(&place).map_err(copy_failed)?;
        }
        Ok(())
    }

    /// Brings what was changed in the copy since the last time into the open folios.
    fn bring_back(
        &mut self,
        workspace: &WeakEntity<Workspace>,
        asker: &Asker,
        folder: &Path,
        cx: &mut AsyncWindowContext,
    ) -> Result<(), String> {
        let Self { folios, holder } = self;
        for (index, folio) in folios.iter_mut().enumerate() {
            let place = place_of(folder, index);
            let new = folio.copy.read_back(&place).map_err(copy_failed)?;
            let edits = sheet_view::new_lines(&place, EDITS, &mut folio.taken);
            let edits = edits.map_err(copy_failed)?;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.take_back(asker, folio, holder, (new, edits), window, cx);
            });
        }
        Ok(())
    }

    /// Does what the tools ask of the window. What they wrote before is on the screen by now.
    fn answer(
        &self,
        workspace: &WeakEntity<Workspace>,
        folder: &Path,
        question: &Question,
        cx: &mut AsyncWindowContext,
    ) -> Result<(), String> {
        let said = workspace.update_in(cx, |workspace, window, cx| {
            let known: Vec<_> = self.folios.iter().map(FolioWork::known).collect();
            workspace.answer_on_screen(question, &known, window, cx)
        });
        let said = said.unwrap_or_else(|error| Err(error.to_string()));
        agent_screen::answer(folder, question, &said).map_err(copy_failed)
    }
}

/// What the person's Assistant works on in a run.
struct Folios {
    workspace: WeakEntity<Workspace>,
    asker: Asker,
    work: Work,
    folder: PathBuf,
}

impl Loan for Folios {
    fn attend(
        &mut self,
        over: bool,
        cx: &mut AsyncWindowContext,
    ) -> Result<Option<SharedString>, String> {
        let question = agent_screen::question(&self.folder);
        if over || question.is_some() {
            self.work
                .bring_back(&self.workspace, &self.asker, &self.folder, cx)?;
        }
        if let Some(question) = question {
            self.work
                .answer(&self.workspace, &self.folder, &question, cx)?;
        }
        Ok(None)
    }

    fn end(self: Box<Self>, cx: &mut AsyncWindowContext) {
        let Self {
            workspace,
            asker,
            work,
            ..
        } = *self;
        let _ = workspace.update(cx, |workspace, cx| {
            let told = workspace.end_work(&asker, work, cx);
            let _ = asker.talk.update(cx, |talk, cx| {
                for entry in told {
                    talk.note(entry, cx);
                }
            });
            cx.notify();
        });
    }
}

fn copy_failed(error: io::Error) -> String {
    let mut args = FluentArgs::new();
    args.set("detail", error.to_string());
    tr_args("agent-copy-failed", &args).into()
}

impl Workspace {
    /// Have the last request of a conversation answered. The person can go on
    /// writing.
    pub(crate) fn answer(&mut self, asker: Asker, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_waiting_parts(&asker.talk);
        self.follow_topics(cx);
        let about = self.chats.about(asker.talk.entity_id()).to_vec();
        let work = match self.copy_for(&asker, about, window, cx) {
            Ok(work) => work,
            Err(message) => {
                let error = Some(Entry::Error(message.into()));
                let _ = asker
                    .talk
                    .update(cx, |talk, cx| talk.finish(error, true, window, cx));
                return;
            }
        };
        let guide = guide(&work.contents());
        let Some(talk) = asker.talk.upgrade() else {
            return;
        };
        self.take_over(&asker, &work, cx);
        let request = Request {
            workspace: cx.weak_entity(),
            asker,
            work,
            prompt: talk.read(cx).conversation.prompt(&guide),
        };
        talk.update(cx, |talk, cx| {
            talk.begin(|messages| {
                cx.spawn_in(window, async move |_, cx| request.run(messages, cx).await)
            });
        });
    }

    /// Gives the person's Assistant a copy of these for a run.
    pub(crate) fn lend_folios(
        &mut self,
        asker: Asker,
        about: Vec<Subject>,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Box<dyn Loan>, String), String> {
        self.forget_waiting_parts(&asker.talk);
        let mut work = self.copy_for(&asker, about, window, cx)?;
        work.write(&tr("agent-by"), folder)?;
        self.take_over(&asker, &work, cx);
        let contents = work.contents();
        let mut guide = guide(&contents);
        // Whoever asked from elsewhere did not say what is open here.
        if let [one] = contents.as_slice() {
            guide += &format!("\nIts name is “{}”.\n", one.name);
        }
        let lent = Folios {
            workspace: cx.weak_entity(),
            asker,
            work,
            folder: folder.to_owned(),
        };
        Ok((Box::new(lent), guide))
    }

    /// What the person's Assistant reads beside a message about these, in `room` characters.
    pub(crate) fn say_beside(
        &mut self,
        asker: &Asker,
        about: Vec<Subject>,
        room: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        // What is wrong with a folio is said when its tools are called.
        let Ok(work) = self.copy_for(asker, about, window, cx) else {
            return String::new();
        };
        let sheet = asker.first.as_ref().and_then(|_| {
            let (book, sheet) = self.tabs.active_sheet()?;
            let (name, _) = self.book(book)?.sheet(sheet, cx)?;
            let view = self.active_view()?.clone();
            let says = view.update(cx, |view, _| view.agent_sheet(&name));
            Some((name.to_string(), says))
        });
        let copies: Vec<_> = work.folios.iter().map(|one| &one.copy).collect();
        message_guide(&copies, sheet, room)
    }

    /// The document in front shows the suggestions of this request from now on. Those so far
    /// of one that was made elsewhere are in the copy.
    fn take_over(&self, asker: &Asker, work: &Work, cx: &mut Context<Self>) {
        if let Some(tab) = asker.front.as_ref().and_then(WeakEntity::upgrade) {
            tab.update(cx, |view, _| {
                view.agent_holder = Rc::downgrade(&work.holder)
            });
        }
    }

    /// A copy of the folios that a request is about.
    fn copy_for(
        &mut self,
        asker: &Asker,
        mut about: Vec<Subject>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Work, String> {
        let first = asker.first.as_ref();
        about.sort_by_key(|one| !first.is_some_and(|first| first.is(one)));
        let mut folios: Vec<FolioWork> = Vec::new();
        for (index, subject) in about.into_iter().enumerate() {
            let front = asker.front.as_ref().and_then(WeakEntity::upgrade);
            let front = front.filter(|_| index == 0 && first.is_some());
            let mut work = self.copy_folio(subject, front, window, cx)?;
            let is_taken = |name: &str| {
                let mut before = folios.iter().map(|one| one.copy.contents.name.as_str());
                before.any(|before| before.to_lowercase() == name.to_lowercase())
            };
            let name = &work.subject.name;
            let names = std::iter::once(name.to_string())
                .chain((2..).map(|number| format!("{name} ({number})")));
            let name = names.into_iter().find(|name| !is_taken(name));
            work.copy.contents.name = name.unwrap_or_default();
            folios.push(work);
        }
        Ok(Work {
            folios,
            holder: Rc::new(()),
        })
    }

    /// A copy of a folio as it is on the screen, with what is not saved and
    /// the suggestions that are still open. What has no tab is as in the file.
    fn copy_folio(
        &mut self,
        subject: Subject,
        front: Option<Entity<DocumentView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<FolioWork, String> {
        let front = front.filter(|tab| !tab.read(cx).is_contents());
        let root = subject.root.clone();
        if subject.part.is_none() && !root.as_ref().is_some_and(|root| root.exists()) {
            let mut args = FluentArgs::new();
            args.set("name", subject.name.to_string());
            return Err(tr_args("agent-folio-gone", &args).into());
        }
        let folio = root.as_deref().and_then(|root| Folio::open(root).ok());
        let mut open = root
            .as_deref()
            .map_or_else(Vec::new, |root| self.documents_of(root, cx));
        open.retain(|tab| !self.tabs.is_unavailable(tab.entity_id()));
        let mut contents = Contents::default();
        let mut documents = Vec::new();

        let live = open.first().or(front.as_ref());
        let fields: Option<Arc<Fields>> = match live {
            Some(tab) => tab.read(cx).editor.read(cx).package_fields().cloned(),
            None => folio
                .as_ref()
                .and_then(Folio::fields)
                .cloned()
                .map(Arc::new),
        };
        let worked = |tab: &Entity<DocumentView>, cx: &App| {
            let view = tab.read(cx);
            let editor = view.editor.read(cx);
            let sent = view.suggestions.working_copy(editor);
            Worked {
                file: view.document_file(),
                sent: sent.clone(),
                given: Some((tab.downgrade(), Given::new(editor, sent))),
                missed: false,
            }
        };
        let texts = folio.iter().flat_map(|folio| {
            let parts = folio.parts().iter();
            let slides = parts.filter(|part| part.kind() == PartKind::Slides);
            let all = folio.documents().iter().chain(slides);
            all.map(move |entry| (folio, entry))
        });
        for (folio, entry) in texts {
            let file = Some(entry.file());
            let is_it =
                |tab: &&Entity<DocumentView>| tab.read(cx).document_file().as_deref() == file;
            let tab = open.iter().find(is_it);
            if tab.is_some() && tab == front.as_ref() {
                contents.front = Some(documents.len());
            }
            documents.push(match tab {
                Some(tab) => worked(tab, cx),
                None => {
                    // One that cannot be read says so where it is opened.
                    let Ok(text) = folio.document_text(entry.file()) else {
                        continue;
                    };
                    Worked {
                        file: Some(entry.file().to_owned()),
                        sent: WorkingCopy {
                            text: written_text(&text, &text),
                            fields: fields.clone(),
                        },
                        given: None,
                        missed: false,
                    }
                }
            });
            // A presentation may have the name of a document, but not its file.
            let mut before = contents.documents.iter();
            let is_taken = before.any(|one| one.name.to_lowercase() == entry.name().to_lowercase());
            let name = if is_taken { entry.file() } else { entry.name() };
            contents.documents.push(Part {
                name: name.to_owned(),
                file: entry.file().to_owned(),
                slides: entry.kind() == PartKind::Slides,
            });
        }
        let mut texts = documents.iter().zip(&contents.documents);
        let is_new = texts.all(|(one, part)| part.slides || one.sent.text.trim().is_empty());
        for (_, given) in documents.iter_mut().filter_map(|one| one.given.as_mut()) {
            given.is_new = is_new;
        }
        let documents_in_folio = contents.documents.len();
        // A document that is in no folio, or whose folio cannot be read.
        let alone = subject.part.and_then(|part| self.tabs.get(part));
        let alone = alone.filter(|_| root.is_none());
        if let Some(tab) = front.as_ref().or(alone)
            && contents.front.is_none()
        {
            let view = tab.read(cx);
            contents.plain = view.is_plain_file() && !view.is_slides();
            contents.front = front.is_some().then_some(documents.len());
            contents.documents.push(Part {
                name: view.title.to_string(),
                file: view.document_file().unwrap_or_default(),
                slides: view.is_slides(),
            });
            documents.push(worked(tab, cx));
        }

        let mut sheets = Package::default();
        let book = root.as_deref().and_then(|root| self.book_at(root));
        if let Some(view) = book.map(|book| book.view.clone()) {
            view.update(cx, |view, cx| {
                // What is being written belongs to the sheets too.
                view.commit(window, cx);
                view.forget_changes();
                sheets.tabs = view.book.files()?;
                sheets.assets = view.book.assets();
                contents.path = view.book.path().map(Path::to_owned);
                Ok::<_, String>(())
            })?;
        } else if let Some(folio) = &folio
            && let Some(root) = &root
            && folio
                .parts()
                .iter()
                .any(|part| part.kind() == PartKind::Sheet)
        {
            let package = Package::open(root).map_err(copy_failed)?;
            contents.path = package.path().map(Path::to_owned);
            sheets.tabs = package.tabs;
            sheets.assets = package.assets;
        }
        // The one that is asked from is in no folio that can be read.
        let is_beside = contents.documents.len() > documents_in_folio;
        if let Some(folio) = folio.as_ref().filter(|_| !is_beside) {
            for part in folio.parts() {
                let mut texts = contents.documents.iter();
                if part.kind() == PartKind::Sheet {
                    contents.order.push(PartId::Sheet(part.file().to_owned()));
                } else if let Some(index) = texts.position(|one| one.file == part.file()) {
                    contents.order.push(PartId::Text(index));
                }
            }
        }
        let tabs = sheets.tabs.iter();
        let tabs: Vec<_> = tabs
            .map(|tab| (tab.name.clone(), tab.file.clone()))
            .collect();
        contents.list_sheets(&tabs);

        if (!sheets.tabs.is_empty() || !contents.order.is_empty())
            && let Some(folio) = &folio
            && let Some(root) = &root
            && let Ok(documents) = saved_documents(folio)
        {
            // The sheets read what the documents say, not what is suggested.
            let documents = self.live_documents(root, documents, cx);
            sheets.add_documents(&documents).map_err(copy_failed)?;
        }

        // The fields are those of the folio, and are suggested in one document.
        let owner = contents.owner().and_then(|owner| documents.get(owner));
        Ok(FolioWork {
            subject,
            copy: Copy {
                texts: documents.iter().map(|one| one.sent.text.clone()).collect(),
                fields: owner.map_or(fields, |owner| owner.sent.fields.clone()),
                contents,
                sheets,
            },
            documents,
            is_new,
            sheets: Done::default(),
            taken: 0,
            parts: Arranged::default(),
        })
    }

    /// Bring what the assistant changed in its copy of a folio into it.
    fn take_back(
        &mut self,
        asker: &Asker,
        work: &mut FolioWork,
        holder: &Rc<()>,
        ((texts, fields), edits): (Changed, Vec<Edit>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_topic(&mut work.subject, cx);
        let root = work.subject.root.clone();
        if let Some(root) = root.as_deref() {
            let mut in_sheets = Vec::new();
            for edit in edits {
                match edit {
                    Edit::Sheets(changes) => in_sheets.push(changes),
                    Edit::Parts(change) => {
                        let before = std::mem::take(&mut in_sheets);
                        self.edit_sheets(asker, root, work, before, window, cx);
                        self.change_part(asker, root, work, change, window, cx);
                    }
                }
            }
            self.edit_sheets(asker, root, work, in_sheets, window, cx);
        }
        let owner = work.copy.contents.owner();
        // A text can be there a moment before the assistant says what part it is.
        for (index, (one, text)) in work.documents.iter_mut().zip(texts).enumerate() {
            let text = written_text(&text, &one.sent.text);
            let fields = if Some(index) == owner {
                &fields
            } else {
                &one.sent.fields
            };
            let new = WorkingCopy {
                text,
                fields: fields.clone(),
            };
            if one.missed || new == *one.shown() {
                continue;
            }
            let tab = one.given.as_ref().map(|(tab, _)| tab.entity_id());
            if tab.is_none_or(|tab| self.tabs.get(tab).is_none()) {
                let root = root.as_deref().zip(one.file.as_deref());
                one.given = root.and_then(|(root, file)| {
                    self.document_beside(root, file, &one.sent, work.is_new, window, cx)
                });
            }
            let Some((tab, given)) = &mut one.given else {
                one.missed = true;
                continue;
            };
            let is_shown = tab.update(cx, |view, cx| {
                if view.is_slides() {
                    view.take_agent_slides(given, new, window, cx);
                    return true;
                }
                let held = view.agent_holder.upgrade();
                if held.is_some_and(|other| !Rc::ptr_eq(&other, holder)) {
                    return false;
                }
                view.agent_holder = Rc::downgrade(holder);
                view.show_agent_copy(given, new, window, cx);
                true
            });
            one.missed = !is_shown.unwrap_or_default();
        }
    }

    /// Makes a change to the list of parts in the open folio.
    fn change_part(
        &mut self,
        asker: &Asker,
        root: &Path,
        work: &mut FolioWork,
        change: PartChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = work.parts.begin(root).and_then(|()| match change {
            PartChange::Add {
                kind: Kind::Sheet,
                name,
                text,
                beside,
            } => {
                let known = work.sheets.added.len();
                let new = vec![json!({"new_sheet": name, "text": text})];
                self.edit_sheets(asker, root, work, vec![new], window, cx);
                let added = work.sheets.added.get(known).copied();
                let book = self.book_at(root);
                let file = book.zip(added).and_then(|(book, key)| book.sheet(key, cx));
                let (_, file) = file.ok_or(io::ErrorKind::NotFound)?;
                self.save_sheet_of(root, &file, window, cx)?;
                work.parts.added.push(file.clone());
                self.place_beside(root, work, &file, beside, window, cx)
            }
            PartChange::Add {
                kind, name, beside, ..
            } => {
                let is_slides = kind == Kind::Presentation;
                let mut worked = Worked {
                    file: None,
                    sent: WorkingCopy {
                        text: if is_slides { slide_format::NEW } else { "" }.to_owned(),
                        fields: work.copy.fields.clone(),
                    },
                    given: None,
                    missed: true,
                };
                let bytes = worked.sent.text.as_bytes();
                let added = Folio::open(root).and_then(|mut folio| {
                    let file = match is_slides {
                        true => folio.add_slides(&name, bytes)?,
                        false => folio.add_document(&name, bytes)?,
                    };
                    self.changed_folio(root, &folio, window, cx);
                    Ok(file)
                });
                if let Ok(file) = &added {
                    worked.given =
                        self.document_beside(root, file, &worked.sent, work.is_new, window, cx);
                    worked.missed = worked.given.is_none();
                    worked.file = Some(file.clone());
                }
                let tab = worked.given.as_ref().map(|(tab, _)| tab.entity_id());
                // The assistant goes on counting it, also when it could not be added.
                work.copy.contents.documents.push(Part {
                    name: name.clone(),
                    file: added.as_ref().cloned().unwrap_or_default(),
                    slides: is_slides,
                });
                work.copy.texts.push(worked.sent.text.clone());
                work.documents.push(worked);
                let file = added?;
                let key = match is_slides {
                    true => "agent-added-slides",
                    false => "agent-added-document",
                };
                work.parts.told.push(about(key, &name));
                work.parts.added.push(file.clone());
                self.expand_package(root, cx);
                // Someone who waits for the answer sees it come. Someone who writes
                // elsewhere stays there.
                let composer = asker
                    .talk
                    .read_with(cx, |talk, cx| talk.composer.focus_handle(cx));
                let composer = composer.ok().filter(|composer| composer.is_focused(window));
                if let Some((composer, tab)) = composer.zip(tab) {
                    self.activate(tab, window, cx);
                    composer.focus(window, cx);
                }
                self.place_beside(root, work, &file, beside, window, cx)
            }
            PartChange::Rename { part, to } => {
                let file = work.file_of(&part)?;
                self.save_sheet_of(root, &file, window, cx)?;
                let from = match &part {
                    PartId::Text(index) => {
                        let name = &mut work.copy.contents.documents[*index].name;
                        std::mem::replace(name, to.clone())
                    }
                    PartId::Sheet(_) => {
                        let folio = Folio::open(root)?;
                        let mut parts = folio.parts().iter();
                        let part = parts.find(|part| part.file() == file);
                        part.ok_or(io::ErrorKind::NotFound)?.name().to_owned()
                    }
                };
                self.rename_part(root, &file, &to, window, cx);
                let mut args = FluentArgs::new();
                args.set("from", from);
                args.set("name", to);
                work.parts.told.push(tr_args("agent-renamed-part", &args));
                Ok(())
            }
            PartChange::Move { part, beside } => {
                let file = work.file_of(&part)?;
                self.place_beside(root, work, &file, Some(beside), window, cx)?;
                let folio = Folio::open(root)?;
                let mut parts = folio.parts().iter();
                if let Some(part) = parts.find(|part| part.file() == file) {
                    let told = about("agent-moved-part", part.name());
                    work.parts.told.push(told);
                }
                Ok(())
            }
            PartChange::Support { part, is_in } => {
                let file = work.file_of(&part)?;
                self.set_support(root, &file, is_in, window, cx);
                let folio = Folio::open(root)?;
                let mut parts = folio.parts().iter();
                if let Some(part) = parts.find(|part| part.file() == file) {
                    let told = about("agent-moved-part", part.name());
                    work.parts.told.push(told);
                }
                Ok(())
            }
            PartChange::Delete(part) => {
                let file = work.file_of(&part)?;
                self.save_sheet_of(root, &file, window, cx)?;
                work.parts.deletes.push(file);
                Ok(())
            }
        });
        if let Err(error) = done {
            let name = work.subject.name.to_string();
            work.parts.told.push(about("agent-part-missed", &name));
            self.file_error(root, error, cx);
        }
    }

    /// The folio has no file for a new sheet until its sheets are saved.
    pub(crate) fn save_sheet_of(
        &mut self,
        root: &Path,
        file: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let folio = Folio::open(root)?;
        if folio.parts().iter().any(|part| part.file() == file) {
            return Ok(());
        }
        let book = self.book_at(root).map(|book| book.id());
        match book.is_some_and(|id| self.save_book(id, window, cx)) {
            true => Ok(()),
            false => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn place_beside(
        &mut self,
        root: &Path,
        work: &FolioWork,
        file: &str,
        beside: Option<Beside>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        let Some(Beside { part, after }) = beside else {
            return Ok(());
        };
        let target = work.file_of(&part)?;
        self.save_sheet_of(root, file, window, cx)?;
        self.save_sheet_of(root, &target, window, cx)?;
        self.move_part(root, file, &target, after, window, cx);
        Ok(())
    }

    /// A document with what was sent of it. It gets a tab behind the one in
    /// front, unless it has one by now.
    fn document_beside(
        &mut self,
        root: &Path,
        file: &str,
        sent: &WorkingCopy,
        is_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(WeakEntity<DocumentView>, Given)> {
        let mut open = self.documents_of(root, cx).into_iter();
        let open = open.find(|tab| tab.read(cx).document_file().as_deref() == Some(file));
        let tab = match &open {
            Some(tab) => tab.clone(),
            None => {
                let location = Location::folio_document(root.to_owned(), file);
                match DocumentView::open(location, &self.recovery_directory(), window, cx) {
                    Ok(tab) => tab,
                    Err(error) => {
                        self.file_error(root, error, cx);
                        return None;
                    }
                }
            }
        };
        let editor = tab.read(cx).editor.read(cx);
        if editor.snapshot().text() != sent.text {
            return None;
        }
        // Before it follows the sheets, which are other ones by now.
        let mut given = Given::new(editor, sent.clone());
        given.fields = sent.fields.clone();
        given.is_new = is_new;
        if open.is_none() {
            let staging = self.staging_for(root, cx);
            self.register_open_document(tab.clone(), window, cx);
            tab.update(cx, |view, cx| view.set_staging(staging, cx));
        }
        Some((tab.downgrade(), given))
    }

    /// Make the edits of a request in the open sheets. Those that are not open
    /// get a tab behind the one in front.
    fn edit_sheets(
        &mut self,
        asker: &Asker,
        root: &Path,
        work: &mut FolioWork,
        edits: Vec<Vec<Value>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() {
            return;
        }
        let id = match self.open_book(root, window, cx) {
            Ok(id) => id,
            Err(error) => return self.file_error(root, error, cx),
        };
        // What a document has from them since goes on following, also when
        // these edits give its source another name.
        self.follow_links(id, window, cx);
        let is_shown = self.tabs.sheets_of(id).next().is_some();
        let known = work.sheets.added.len();
        let view = self.book(id).expect("an open book").view.clone();
        let sheet = view.update(cx, |view, cx| {
            for changes in edits {
                let by = &work.copy.contents.by;
                view.take_edit(&changes, by, &mut work.sheets, cx);
            }
            let sheet = work.sheets.sheet.unwrap_or(view.sheet());
            if !is_shown {
                view.show_sheet(sheet, window, cx);
            }
            sheet
        });
        if self.book(id).is_some_and(|book| book.is_dirty(cx)) && !is_shown {
            self.tabs.open_sheet(id, sheet);
        }
        // The folio has no file for a new sheet yet, so nothing else leads there.
        let added = work.sheets.added[known..].to_vec();
        for sheet in &added {
            self.tabs.open_sheet(id, *sheet);
        }
        if let Some(sheet) = added.last() {
            self.expand_package(root, cx);
            // Someone who looks at the sheets sees it come, unless they write in
            // a cell, and goes on writing to the assistant.
            let looks = self.tabs.active_sheet().is_some_and(|(book, _)| book == id);
            if looks && !view.read(cx).is_typing() {
                let composer = asker
                    .talk
                    .read_with(cx, |talk, cx| talk.composer.focus_handle(cx));
                let composer = composer.ok().filter(|composer| composer.is_focused(window));
                self.show_sheet(id, *sheet, window, cx);
                if let Some(composer) = composer {
                    composer.focus(window, cx);
                }
            }
        }
        self.forget_unshown_book(id, window, cx);
    }

    /// Says what came of a request, and leaves to the person what is theirs to decide.
    fn end_work(&mut self, asker: &Asker, work: Work, cx: &App) -> Vec<Entry> {
        let mut told = Vec::new();
        for folio in &work.folios {
            let Contents {
                name: folio_name,
                documents,
                front,
                ..
            } = &folio.copy.contents;
            let is_one_of_many = work.folios.len() > 1;
            let parts = folio.parts.told.iter().cloned().map(Entry::Activity);
            let changes = parts.chain(folio.sheets.told());
            told.extend(changes.map(|entry| match entry {
                Entry::Activity(text) if is_one_of_many => {
                    Entry::Activity(format!("{folio_name}: {text}").into())
                }
                entry => entry,
            }));
            for (index, one) in folio.documents.iter().enumerate() {
                let name = &documents[index].name;
                let name = match is_one_of_many && name != folio_name {
                    true => format!("{folio_name} › {name}"),
                    false => name.clone(),
                };
                if let Some((tab, given)) = &one.given
                    && let Some(tab) = tab.upgrade()
                {
                    // With a new part in front, "the document" could be either.
                    let is_plain = *front == Some(index) && folio.parts.added.is_empty();
                    let name = (!is_plain).then_some(name.as_str());
                    told.extend(tab.read(cx).suggested(given, name, cx));
                }
                let is_left_out = one.given.as_ref().is_some_and(|(_, given)| given.left_out);
                if one.missed || is_left_out {
                    let mut args = FluentArgs::new();
                    args.set("name", name);
                    let key = match documents[index].slides {
                        true => "agent-not-changed",
                        false => "agent-not-suggested",
                    };
                    told.push(Entry::Activity(tr_args(key, &args)));
                }
            }
        }
        for folio in work.folios {
            self.leave_parts(&asker.talk, &folio.subject, folio.parts);
        }
        told
    }

    /// Say in the conversation what came of the request, and go on with what
    /// the person said since.
    fn end_answer(
        &mut self,
        asker: &Asker,
        work: Work,
        outcome: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let told = self.end_work(asker, work, cx);
        let error = outcome.err().map(|message| Entry::Error(message.into()));
        let again = asker.talk.update(cx, |talk, cx| {
            talk.conversation.entries.extend(told);
            let failed = error.is_some();
            talk.finish(error, failed, window, cx)
        });
        if again.unwrap_or_default() {
            self.answer(asker.clone(), window, cx);
        }
        cx.notify();
    }
}

enum Arrived {
    Events(Result<Option<Vec<Event>>, String>),
    Question(Question),
}

/// A request on its way. Dropping it stops the assistant.
struct Request {
    workspace: WeakEntity<Workspace>,
    asker: Asker,
    work: Work,
    prompt: String,
}

impl Request {
    async fn run(self, messages: Receiver<Message>, cx: &mut AsyncWindowContext) {
        let Self {
            workspace,
            asker,
            mut work,
            prompt,
        } = self;
        let _clock = clock(workspace.clone(), cx);
        let outcome = async {
            let (assistant, choice) = ready::<Settings>(cx).await?;
            let by = cx.update(|_, cx| sheet_view::answerer(cx));
            let by = by.unwrap_or_default();
            let folder = tempfile::tempdir().map_err(copy_failed)?;
            work.write(&by, folder.path())?;
            let served = served(&work.contents());
            let mut turn: Turn = ask(&assistant, prompt, &choice, folder, messages, served)?;
            let place = turn.folder().to_owned();
            let executor = cx.background_executor().clone();
            loop {
                // A turn that is left waiting here goes on where it was.
                let arrived = or(async { Arrived::Events(turn.next().await) }, async {
                    Arrived::Question(next_question(&place, &executor).await)
                });
                let (events, question) = match arrived.await {
                    Arrived::Events(events) => (events?, None),
                    Arrived::Question(question) => (Some(Vec::new()), Some(question)),
                };
                let is_over = events.is_none();
                let edited = asker.talk.update(cx, |talk, cx| {
                    talk.take(events.into_iter().flatten().collect(), cx)
                });
                if is_over || question.is_some() || edited.unwrap_or_default() {
                    work.bring_back(&workspace, &asker, &place, cx)?;
                }
                if let Some(question) = question {
                    work.answer(&workspace, &place, &question, cx)?;
                }
                if is_over {
                    return Ok(());
                }
            }
        }
        .await;
        let _ = workspace.update_in(cx, |workspace, window, cx| {
            workspace.end_answer(&asker, work, outcome, window, cx);
        });
    }
}
