//! What the conversations with the assistant are about in Folio: the folios
//! that the person gave them, and documents that are in none.
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::{prelude::*, *};
use shell::{
    agent::{
        self, About, Action, AgentTools, Attachment, ChatWorkspace, Chats, Lent, Loan, Question,
        Talk, Topic,
    },
    icons::{COLOR_DOCUMENT, COLOR_FOLIO},
    settings_view::ASSISTANTS,
};

use crate::{
    agent_request::Asker,
    agent_tools,
    agent_ui::FolioTools,
    documents::{Mode, path_stem},
    workspace::{Panel, Workspace},
};

/// A folio that a conversation is about, or a document that is in none.
#[derive(Clone)]
pub(crate) struct Subject {
    pub name: SharedString,
    pub root: Option<PathBuf>,
    /// One of its parts that is open, which knows where the folio is once it is
    /// saved elsewhere.
    pub part: Option<EntityId>,
}

impl Topic for Subject {
    fn is(&self, other: &Self) -> bool {
        match (&self.root, &other.root) {
            (Some(one), Some(other)) => one == other,
            _ => self.part.is_some() && self.part == other.part,
        }
    }

    fn shown(&self) -> About {
        About {
            name: self.name.clone(),
            glyph: match self.root {
                Some(_) => COLOR_FOLIO,
                None => COLOR_DOCUMENT,
            },
        }
    }

    fn kept(&self) -> agent::Subject {
        agent::Subject {
            name: self.name.clone(),
            path: self.root.clone(),
        }
    }

    fn recalled(kept: agent::Subject) -> Option<Self> {
        // A folio that is no longer there cannot be worked on.
        let root = kept.path.filter(|path| path.exists())?;
        Some(Self {
            name: kept.name,
            root: Some(root),
            part: None,
        })
    }
}

impl ChatWorkspace for Workspace {
    type Topic = Subject;

    fn chats(&self) -> &Chats<Subject> {
        &self.chats
    }

    fn chats_mut(&mut self) -> &mut Chats<Subject> {
        &mut self.chats
    }

    fn lent(&self) -> Lent {
        Lent {
            app: "folio",
            tools: agent_tools::lent,
            action: Action::of_tool,
        }
    }

    fn lend(
        &mut self,
        talk: WeakEntity<Talk>,
        about: Vec<Subject>,
        front: Option<Subject>,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Box<dyn Loan>, String), String> {
        self.lend_folios(self.asker(talk, front), about, folder, window, cx)
    }

    fn beside(
        &mut self,
        about: &[Subject],
        front: Option<Subject>,
        room: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let asker = self.asker(WeakEntity::new_invalid(), front);
        self.say_beside(&asker, about.to_vec(), room, window, cx)
    }

    fn agent_visible(&self, cx: &App) -> bool {
        self.panel_visible(Panel::Agent, cx)
    }

    fn kept_talks(&self) -> Option<PathBuf> {
        Some(self.directory.join("Conversations"))
    }

    fn topic_in_front(&self, cx: &App) -> Option<Subject> {
        Some(self.subject_of(self.part_in_front()?, cx))
    }

    fn open_topics(&self, cx: &App) -> Vec<Subject> {
        self.parts().map(|part| self.subject_of(part, cx)).collect()
    }

    fn follow_topic(&self, subject: &mut Subject, cx: &App) -> bool {
        let is_there =
            |part: &EntityId| subject.root.is_some() && self.root_of(*part, cx) == subject.root;
        let is_open = |part: &EntityId| self.parts().any(|one| one == *part);
        let part = self.parts().find(is_there);
        match part.or(subject.part.filter(is_open)) {
            Some(part) => *subject = self.subject_of(part, cx),
            None => subject.part = None,
        }
        // A document that never was in a file is gone with its tab.
        subject.root.is_some() || subject.part.is_some()
    }

    fn agent_context(
        &self,
        whole: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Attachment> {
        match self.active_view().cloned() {
            Some(view) => view.update(cx, |view, cx| view.agent_context(whole, window, cx)),
            None => self.tabs.active()?.read(cx).agent_context(cx),
        }
    }

    fn proposals(&self, cx: &App) -> Option<(Rc<dyn AgentTools>, bool)> {
        let tab = self
            .tabs
            .active()
            .filter(|_| self.active_view().is_none())?;
        // The output is only to look at.
        let decides = tab.read(cx).mode != Mode::Output;
        Some((Rc::new(FolioTools(tab.clone())), decides))
    }

    fn questions(&self, cx: &Context<Self>) -> Vec<Question> {
        self.part_questions(cx)
    }

    fn answer_talk(
        &mut self,
        talk: &Entity<Talk>,
        is_front: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = self.topic_in_front(cx).filter(|_| is_front);
        self.answer(self.asker(talk.downgrade(), first), window, cx);
    }

    fn set_up_assistants(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings(ASSISTANTS, window, cx);
    }
}

impl Workspace {
    fn asker(&self, talk: WeakEntity<Talk>, first: Option<Subject>) -> Asker {
        let part = first.as_ref().and_then(|first| first.part);
        Asker {
            talk,
            front: part
                .and_then(|part| self.tabs.get(part))
                .map(Entity::downgrade),
            first,
        }
    }

    /// The part in front that an assistant can work on.
    fn part_in_front(&self) -> Option<EntityId> {
        let sheets = self.tabs.active_sheet().map(|(book, _)| book);
        sheets.or_else(|| self.tabs.active_id())
    }

    fn subject_of(&self, part: EntityId, cx: &App) -> Subject {
        let root = self.root_of(part, cx);
        let name = match (&root, self.book(part)) {
            (_, Some(book)) => book.name(),
            (Some(root), None) => match self.staging_for(root, cx) {
                Some(staged) => staged.name(),
                None => path_stem(root),
            },
            (None, None) => self
                .tabs
                .get(part)
                .map_or_else(SharedString::default, |tab| tab.read(cx).title.clone()),
        };
        Subject {
            name,
            root,
            part: Some(part),
        }
    }
}
