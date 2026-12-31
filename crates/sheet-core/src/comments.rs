//! Comments on cells, on records and on words of the text.

use sheet_format::{Area, Cells, Comment, CommentAnchor};

use crate::{
    book::{Book, Result},
    doc::{Anchor, Id, Thread},
};

/// What a new comment is about.
#[derive(Clone, Debug, PartialEq)]
pub enum About {
    Cells(Id, Cells),
    /// Words in the text of a tab.
    Text(usize, CommentAnchor),
}

impl Book {
    /// Starts a conversation, and returns its id.
    pub fn add_thread(&mut self, about: About, comment: Comment) -> Result<String> {
        let (tab, anchor) = match about {
            About::Cells(id, cells) => {
                let (tab, _) = self.doc.place(id).ok_or("it is not there")?;
                let name = self.section(id)?.name.clone();
                let (rows, columns) = self.section(id)?.size();
                let cells = Area::Cells(cells)
                    .within(rows, columns)
                    .ok_or("there are no such cells here")?;
                let item = self.area_item(&name, Area::Cells(cells));
                (tab, Anchor::Cells(id, item))
            }
            About::Text(tab, anchor) => (tab, Anchor::Text(anchor)),
        };
        let id = comment.id.clone();
        let tab = self
            .doc_mut()
            .tabs
            .get_mut(tab)
            .ok_or("there is no such sheet")?;
        tab.threads.push(Thread {
            id: id.clone(),
            anchor,
            resolved: false,
            comments: vec![comment],
        });
        Ok(id)
    }

    pub fn thread(&self, id: &str) -> Option<&Thread> {
        let mut threads = self.doc.tabs.iter().flat_map(|tab| &tab.threads);
        threads.find(|thread| thread.id == id)
    }

    fn thread_mut(&mut self, id: &str) -> Result<&mut Thread> {
        self.doc_mut()
            .tabs
            .iter_mut()
            .flat_map(|tab| &mut tab.threads)
            .find(|thread| thread.id == id)
            .ok_or_else(|| "the comment is not there any more".into())
    }

    pub fn reply(&mut self, thread: &str, comment: Comment) -> Result<()> {
        self.thread_mut(thread)?.comments.push(comment);
        Ok(())
    }

    pub fn resolve(&mut self, thread: &str, resolved: bool) -> Result<()> {
        self.thread_mut(thread)?.resolved = resolved;
        Ok(())
    }

    /// Takes a comment away, and the conversation with its last one.
    pub fn delete_comment(&mut self, thread: &str, comment: &str) -> Result<()> {
        let there = self.thread_mut(thread)?;
        let count = there.comments.len();
        there.comments.retain(|c| c.id != comment);
        if there.comments.len() == count {
            return Err("the comment is not there any more".into());
        }
        if there.comments.is_empty() {
            for tab in &mut self.doc_mut().tabs {
                tab.threads.retain(|there| there.id != thread);
            }
        }
        Ok(())
    }

    pub fn change_comment(&mut self, thread: &str, comment: &str, text: &str) -> Result<()> {
        let there = self.thread_mut(thread)?;
        let found = there.comments.iter_mut().find(|c| c.id == comment);
        found.ok_or("the comment is not there any more")?.text = text.into();
        Ok(())
    }

    /// The words of a conversation went elsewhere with an edit of their text. It
    /// is part of that edit, and no step of its own.
    pub fn move_words(&mut self, thread: &str, to: CommentAnchor) {
        if let Ok(thread) = self.thread_mut(thread) {
            thread.anchor = Anchor::Text(to);
        }
    }

    /// The cells that a conversation is about.
    pub fn thread_cells(&self, thread: &Thread) -> Option<(Id, Cells)> {
        let Anchor::Cells(id, item) = &thread.anchor else {
            return None;
        };
        let section = self.doc.section(*id)?;
        Some((*id, self.item_cells(*item, section)?))
    }
}
