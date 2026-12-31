//! Random editing, whose results are kept in `tests/fixtures/buffer-replay.txt`.
use std::time::{Duration, Instant};

use crate::document::{Affinity, Document, EditKind, Selection};

use super::buffer_replay_backend::{self as backend, Anchor};

const STEPS: usize = 30;

pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn choose(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

#[derive(Debug)]
enum Action {
    Typing(usize, &'static str),
    Replace(Selection, &'static str),
    Move(Selection),
    Undo,
    Redo,
}

// Each scalar is bracketed by anchors which attach to that scalar, including
// when it spans more than one UTF-8 byte or UTF-16 code unit. The neighbors
// captured at placement bound a deleted anchor's gap when they are live.
pub(super) type Neighbors = Vec<(Anchor, Anchor)>;

pub(super) fn replay(
    sessions: usize,
    mut check: impl FnMut(usize, usize, &str, &Document, &[(Neighbors, usize)]),
) {
    for session in 0..sessions {
        let mut random = Random((session as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15));
        let source = ["abc\né🌍", "ab\r\n日本\r\n🌸z", "", "✈️ e\u{301}"][session % 4];
        let mut doc = Document::from_bytes(source.as_bytes()).unwrap();
        let now = Instant::now();
        let mut ms = 0;
        let mut neighbors = Vec::new();
        for step in 0..STEPS {
            let text = doc.buffer.text();
            let boundaries: Vec<_> = text
                .char_indices()
                .map(|(byte, _)| byte)
                .chain([text.len()])
                .collect();
            let anchor = random.choose(boundaries.len());
            let characters = boundaries
                .windows(2)
                .map(|pair| {
                    (
                        backend::anchor(&doc, pair[0], false),
                        backend::anchor(&doc, pair[1], true),
                    )
                })
                .collect();
            neighbors.push((characters, anchor));

            let action = {
                let offset = |random: &mut Random| boundaries[random.choose(boundaries.len())];
                let kind = random.choose(12);
                let selection = Selection {
                    anchor: offset(&mut random),
                    head: offset(&mut random),
                };
                let insert = ["a", "yz", "é", "🌍", "日", "\n", "\r\n", " ", "e\u{301}"];
                match kind {
                    0..=4 => {
                        ms += [25, 100, 299, 300, 450][random.choose(5)];
                        Action::Typing(ms, insert[random.choose(insert.len())])
                    }
                    5 => Action::Replace(selection, ""),
                    6..=7 => Action::Replace(selection, insert[random.choose(insert.len())]),
                    8 => Action::Move(selection),
                    9..=10 => Action::Undo,
                    _ => Action::Redo,
                }
            };
            let edits = match action {
                Action::Typing(ms, text) => backend::replace(
                    &mut doc,
                    None,
                    text,
                    EditKind::Typing(now + Duration::from_millis(ms as u64)),
                ),
                Action::Replace(selection, text) => {
                    backend::replace(&mut doc, Some(selection), text, EditKind::Command)
                }
                Action::Move(selection) => {
                    doc.set_selections(vec![selection], Affinity::After);
                    Vec::new()
                }
                Action::Undo => doc.undo_or_redo(false).0,
                Action::Redo => doc.undo_or_redo(true).0,
            };
            let selections: Vec<_> = doc
                .selections()
                .into_iter()
                .map(|s| (s.anchor, s.head))
                .collect();
            let edits: Vec<_> = edits.into_iter().map(|e| (e.old, e.new)).collect();
            let saved = String::from_utf8(doc.bytes()).unwrap();
            let observable = format!(
                "{action:?} {:?} {saved:?} {selections:?} {edits:?}",
                doc.buffer.text()
            );
            check(session, step, &observable, &doc, &neighbors);
        }
    }
}

// Keep the normal test short.
pub(super) fn session_count() -> usize {
    std::env::var("FOLIO_BUFFER_REPLAY_SESSIONS").map_or(64, |count| count.parse().unwrap())
}
