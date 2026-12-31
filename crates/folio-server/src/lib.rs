//! Rooms in which several people work on one folio. `docs/co-authoring.md` says how an app and a
//! host talk to it.

mod folder;
mod host;
mod place;
mod remote;
mod room;
mod server;

pub use folder::Folder;
pub use host::{Author, Guest, Host, Opened, Trouble};
pub use remote::Remote;
pub use room::Times;
pub use server::Server;

/// Something that nobody can guess.
fn secret() -> String {
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes).expect("the system has random numbers");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
