//! Every app of a room that its server cannot read has to come to the same folio, on every system
//! and in every version with the same rules. These are sessions that were recorded once.

use folio_room::{Checkpoint, Entry, Ordered, RULES, Submit, wire};
use serde::Deserialize;

#[derive(Deserialize)]
struct All {
    rules: u32,
    sessions: Vec<Session>,
}

#[derive(Deserialize)]
struct Session {
    first: Checkpoint,
    entries: Vec<Item>,
    digest: String,
}

#[derive(Deserialize)]
struct Item {
    seq: u64,
    site: u32,
    follows: bool,
    number: u64,
    base: u64,
    submit: Option<Submit>,
}

/// If this fails, people with this Folio and with the one before it would not have the same
/// folio. Either the change is a mistake, or `RULES` has to be one more and the sessions have to be
/// recorded again, as `record_sessions` in `converge.rs` says.
#[test]
fn a_recorded_session_ends_as_it_did() {
    let all: All = wire::read(include_bytes!("sessions"), 1 << 30).unwrap();
    assert_eq!(all.rules, RULES);
    for (index, session) in all.sessions.into_iter().enumerate() {
        let mut own = Ordered::open(&session.first, 0).unwrap();
        for item in session.entries {
            let Item { seq, site, .. } = item;
            if item.submit.is_none() {
                own.barrier(seq);
                continue;
            }
            own.take(Entry {
                seq,
                site,
                follows: item.follows,
                number: item.number,
                base: item.base,
                name: "Ana",
                at: "2026-12-25T10:00:00Z",
                submit: item.submit,
            });
        }
        assert_eq!(own.digest(), session.digest, "session {index}");
    }
}
