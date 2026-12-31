//! How much the service takes on. Beyond that new rooms wait, so that those that are open go on.

use std::{
    fs,
    path::Path,
    sync::{Condvar, Mutex, PoisonError},
};

/// So many rooms where the system says no limit.
const ROOMS: usize = 2000;
/// Each room has its own thread and three that write.
const THREADS: usize = 4;
/// So many threads are for everything else.
const OTHERS: usize = 200;
/// Beyond so many hundredths of the memory that the container has, no folio is opened. The rest is
/// for those that are open: they grow, and are saved.
const FULL: u64 = 75;
/// What Linux says of the container.
const CONTAINER: &str = "/sys/fs/cgroup";

/// Whether one more room can begin beside those that are open. Many can come at the same moment,
/// before any of them has its threads, so this counts rooms and not threads.
pub(crate) fn is_there(open: usize) -> bool {
    open < rooms(Path::new(CONTAINER)) && has_memory()
}

/// Whether there is memory for one more folio.
pub(crate) fn has_memory() -> bool {
    !is_full(Path::new(CONTAINER))
}

/// Without a limit the file says `max`.
fn number(group: &Path, name: &str) -> Option<u64> {
    let text = fs::read_to_string(group.join(name)).ok()?;
    text.trim().parse().ok()
}

fn rooms(group: &Path) -> usize {
    let threads = number(group, "pids.max").and_then(|most| usize::try_from(most).ok());
    threads.map_or(ROOMS, |most| {
        (most.saturating_sub(OTHERS) / THREADS).min(ROOMS)
    })
}

fn is_full(group: &Path) -> bool {
    // Files that the system keeps at hand do not count.
    let used = fs::read_to_string(group.join("memory.stat"));
    let used = used.ok().and_then(|all| {
        let own = all.lines().find_map(|line| line.strip_prefix("anon "));
        own?.trim().parse::<u64>().ok()
    });
    used.zip(number(group, "memory.max"))
        .is_some_and(|(used, most)| used >= most / 100 * FULL)
}

/// There is so much for all of them, and who finds too little left waits.
pub(crate) struct Turns {
    all: usize,
    free: Mutex<usize>,
    comes: Condvar,
}

pub(crate) struct Turn<'a> {
    turns: &'a Turns,
    takes: usize,
}

impl Turns {
    pub fn new(all: usize) -> Self {
        Self {
            all,
            free: Mutex::new(all),
            comes: Condvar::new(),
        }
    }

    /// Who needs more than there is has it alone.
    pub fn wait(&self, takes: usize) -> Turn<'_> {
        let takes = takes.min(self.all);
        let free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        let free = self.comes.wait_while(free, |free| *free < takes);
        *free.unwrap_or_else(PoisonError::into_inner) -= takes;
        Turn { turns: self, takes }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let free = self.turns.free.lock();
        *free.unwrap_or_else(PoisonError::into_inner) += self.takes;
        self.turns.comes.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_is_full_before_it_has_nothing_left() {
        let group = tempfile::tempdir().unwrap();
        let group = group.path();
        let write = |name: &str, text: &str| fs::write(group.join(name), text).unwrap();
        assert!(!is_full(group) && rooms(group) == ROOMS);
        write("memory.max", "max\n");
        write("memory.stat", "file 900\nanon 2000\n");
        write("pids.max", "max\n");
        assert!(!is_full(group) && rooms(group) == ROOMS);
        write("memory.max", "2600\n");
        write("pids.max", "1000\n");
        assert!(is_full(group) && rooms(group) == 200);
        write("memory.stat", "file 900\nanon 1900\n");
        write("pids.max", "100\n");
        assert!(!is_full(group) && rooms(group) == 0);
    }
}
