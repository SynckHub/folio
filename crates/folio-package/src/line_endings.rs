//! The texts of a folio end their lines with LF and have no byte order mark.

use crate::{
    CommentAnchor, Container, Entries, Entry, PartKind, authors, comments, documents, tracking,
};

/// A text as a folio has it, and where the places of the old one are in it.
struct Unified {
    text: String,
    /// The byte order marks at its start.
    marks: usize,
    /// Every CR that stood before an LF.
    returns: Vec<usize>,
}

impl Unified {
    /// `None` for a text that is right already.
    fn new(old: &str) -> Option<Self> {
        let body = old.trim_start_matches('\u{feff}');
        let marks = old.len() - body.len();
        if marks == 0 && !old.contains("\r\n") {
            return None;
        }
        let mut text = String::with_capacity(body.len());
        let mut returns = Vec::new();
        for line in body.split_inclusive('\n') {
            // Taking one of two away would leave another CR LF.
            let kept = line
                .strip_suffix('\n')
                .map(|own| own.trim_end_matches('\r'));
            let Some(kept) = kept else {
                text.push_str(line);
                break;
            };
            let start = marks + text.len() + returns.len();
            returns.extend(start + kept.len()..start + line.len() - 1);
            text.push_str(kept);
            text.push('\n');
        }
        Some(Self {
            text,
            marks,
            returns,
        })
    }

    fn place(&self, old: usize) -> usize {
        old.max(self.marks) - self.marks - self.returns.partition_point(|&at| at < old)
    }
}

/// Gives the texts their one line ending, with their comments on the same words, and says which
/// files had another or a byte order mark.
pub(super) fn unify(entries: &mut Entries) -> Vec<String> {
    let other: Vec<_> = entries
        .iter()
        .filter_map(|(name, entry)| {
            let file = name.strip_prefix(tracking::PREFIX).unwrap_or(name);
            let Entry::File(bytes) = entry else {
                return None;
            };
            if file.contains('/') || documents::kind(file) == PartKind::Other {
                return None;
            }
            let old = std::str::from_utf8(bytes).ok()?;
            Some((name.clone(), old.to_owned(), Unified::new(old)?))
        })
        .collect();
    if other.is_empty() {
        return Vec::new();
    }
    let parts = Container::parts(entries).unwrap_or_default();
    for (name, old, new) in &other {
        entries.insert(name.clone(), Entry::File(new.text.as_bytes().into()));
        authors::relocate(entries, name, old, &new.text, |at| new.place(at));
        for part in parts.iter().filter(|part| part.file() == name) {
            // Those of a sheet are on cells. Those that cannot be read stay as they are.
            if documents::is_text(name)
                && let Ok(mut threads) = comments::read(entries, &comments::path(part.id()))
            {
                for thread in &mut threads {
                    let range = thread.anchor.resolve(old);
                    let range = range.map(|own| new.place(own.start)..new.place(own.end));
                    if let Some(anchor) = range.and_then(|own| CommentAnchor::at(&new.text, own)) {
                        thread.anchor = anchor;
                    }
                }
                // They were read, so they can be written.
                _ = comments::write(entries, part.id(), &threads);
            }
        }
    }
    other.into_iter().map(|(name, ..)| name).collect()
}
