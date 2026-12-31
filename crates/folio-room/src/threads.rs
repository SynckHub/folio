//! The comments of a document or a presentation. Their anchors follow the words by themselves,
//! the same for everybody, so nobody sends them.

use std::sync::Arc;

use folio_format::commands::Edit;
use folio_package::{Comment, CommentThread};
use serde::{Deserialize, Serialize};

pub(crate) type Threads = Arc<Vec<CommentThread>>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadsChange {
    /// New threads, with their place in the text after the change.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub new: Vec<CommentThread>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<ThreadChange>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadChange {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<bool>,
    /// New comments, and those with other words.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<String>,
}

impl ThreadsChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub(crate) fn difference(old: &[CommentThread], new: &[CommentThread]) -> ThreadsChange {
    let find = |all: &[CommentThread], id: &str| all.iter().position(|thread| thread.id == id);
    let mut change = ThreadsChange::default();
    let gone = old.iter().filter(|thread| find(new, &thread.id).is_none());
    change.gone = gone.map(|thread| thread.id.clone()).collect();
    for thread in new {
        let Some(was) = find(old, &thread.id) else {
            change.new.push(thread.clone());
            continue;
        };
        let was = &old[was];
        let is_there = |all: &[Comment], id: &str| all.iter().any(|comment| comment.id == id);
        let comments = thread.comments.iter();
        let gone = was.comments.iter();
        let one = ThreadChange {
            id: thread.id.clone(),
            shared: (thread.shared != was.shared).then_some(thread.shared),
            resolved: (thread.resolved != was.resolved).then_some(thread.resolved),
            comments: comments
                .filter(|comment| !was.comments.contains(comment))
                .cloned()
                .collect(),
            gone: gone
                .filter(|comment| !is_there(&thread.comments, &comment.id))
                .map(|comment| comment.id.clone())
                .collect(),
        };
        let nothing = ThreadChange {
            id: one.id.clone(),
            ..Default::default()
        };
        if one != nothing {
            change.threads.push(one);
        }
    }
    change
}

/// Whether somebody who only comments may do this: write under their own name, and settle what
/// is said. What others wrote is not theirs to change.
pub(crate) fn is_by(change: &ThreadsChange, old: &[CommentThread], name: &str) -> bool {
    let find = |id: &str| old.iter().find(|thread| thread.id == id);
    let is_own = |comment: Option<&Comment>| comment.is_none_or(|comment| comment.author == name);
    let begun = |id: &String| is_own(find(id).and_then(|thread| thread.comments.first()));
    let new = change.new.iter().flat_map(|thread| &thread.comments);
    new.into_iter().all(|comment| is_own(Some(comment)))
        && change.gone.iter().all(begun)
        && change.threads.iter().all(|one| {
            let was = |id: &str| {
                let comments = find(&one.id)?.comments.iter();
                comments.into_iter().find(|comment| comment.id == id)
            };
            let written = one.comments.iter();
            one.shared.is_none()
                && one.gone.iter().all(|id| is_own(was(id)))
                && written
                    .into_iter()
                    .all(|comment| is_own(Some(comment)) && is_own(was(&comment.id)))
        })
}

/// The threads after a change of them.
pub(crate) fn changed(old: &[CommentThread], change: &ThreadsChange) -> Vec<CommentThread> {
    let mut threads = old.to_vec();
    threads.retain(|thread| !change.gone.contains(&thread.id));
    for one in &change.threads {
        let Some(thread) = threads.iter_mut().find(|thread| thread.id == one.id) else {
            continue;
        };
        thread.shared = one.shared.unwrap_or(thread.shared);
        thread.resolved = one.resolved.unwrap_or(thread.resolved);
        thread
            .comments
            .retain(|comment| !one.gone.contains(&comment.id));
        for comment in &one.comments {
            match thread.comments.iter_mut().find(|was| was.id == comment.id) {
                Some(was) => was.clone_from(comment),
                None => thread.comments.push(comment.clone()),
            }
        }
    }
    threads.retain(|thread| !thread.comments.is_empty());
    for thread in &change.new {
        if threads.iter().all(|other| other.id != thread.id) {
            threads.push(thread.clone());
        }
    }
    threads
}

/// The threads after an edit of their text.
pub(crate) fn moved(
    threads: &[CommentThread],
    old: &str,
    edits: &[Edit],
    new: &str,
) -> Vec<CommentThread> {
    let mut threads = threads.to_vec();
    for thread in &mut threads {
        if let Some(anchor) = thread.anchor.moved(old, edits, new) {
            thread.anchor = anchor;
        }
    }
    threads
}
