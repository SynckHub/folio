use std::{
    cell::RefCell,
    fs,
    io::{BufRead as _, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use folio_package::{Folio, FolioDocument};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{assert_document, click, deal, folio_entry, open_document, open_workspace, update};
use crate::{
    commands,
    documents::{MAIN, StagedFolio},
    recovery,
    workspace::{Overlay, Workspace},
};
use folio_editor::Selection;

const CHILD: &str = "FOLIO_T122_RECOVERY_CHILD";
const ROOT: &str = "FOLIO_T122_RECOVERY_ROOT";
const MAIN_SOURCE: &str = "Buyer: {{deal.buyer}}\nLast line";
const ANNEX: &str = "annex.fdoc";
const ANNEX_SOURCE: &str = "Terms\nSigned by {{deal.buyer}}\n";
const ASSET: &str = "assets/data.csv";
const ASSET_BYTES: &[u8] = b"rows,values\r\n1,2\r\n";
const ORIGINAL_FIELDS: &[u8] = b"{ \"buyer\" : \"Original\" }\r\n";
const DEAL: &str = "fields/deal.json";
const BUYER: &str = "Solé 🧑🏽‍⚖️";
const TICKS: usize = 29;
const CADENCE: Duration = Duration::from_millis(50);
#[cfg(target_os = "macos")]
const LOAD_TIME: Duration = Duration::from_secs(120);
#[cfg(target_os = "macos")]
const MEDIA: &[u8] = include_bytes!("picture.png");
#[cfg(target_os = "macos")]
const MEDIA_PATH: &str = "assets/figure.png";

thread_local! {
    static REPLACE_AFTER_PREFLIGHT: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    static SAVE_RACE: RefCell<Option<(PathBuf, Race)>> = const { RefCell::new(None) };
}

pub(crate) fn after_save_preflight() {
    if let Some(replace) = REPLACE_AFTER_PREFLIGHT.take() {
        replace();
    }
}

pub(crate) fn first_save_checkpoint() {
    if std::env::var(CHILD).as_deref() == Ok("first-save") {
        println!("SAVE first-save");
        loop {
            std::thread::park();
        }
    }
}

fn fixture(root: &Path) -> PathBuf {
    fs::write(root.join("only-for-this-test"), "").unwrap();
    let path = root.join("Agreement.folio");
    let mut folio = Folio::create_with_fields(
        &path,
        MAIN_SOURCE,
        &deal(ORIGINAL_FIELDS),
        &[(ASSET.to_owned(), ASSET_BYTES.to_vec())],
    )
    .unwrap();
    let documents = [
        folio.documents()[0].clone(),
        FolioDocument::new(ANNEX.to_owned()).unwrap(),
    ];
    folio
        .write_documents(&documents, &[(ANNEX, ANNEX_SOURCE.as_bytes())], None)
        .unwrap();
    path
}

fn child_root() -> PathBuf {
    let path = dunce::canonicalize(PathBuf::from(std::env::var_os(ROOT).unwrap())).unwrap();
    assert!(path.starts_with(dunce::canonicalize(std::env::temp_dir()).unwrap()));
    assert!(path.join("only-for-this-test").is_file());
    path
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Race {
    Save,
    Kill(publish::Checkpoint),
}

fn save_race(root: &Path, mode: Race, cx: &mut TestAppContext, window: AnyWindowHandle) {
    fn checkpoint(point: publish::Checkpoint) {
        SAVE_RACE.with_borrow_mut(|race| {
            let Some((root, mode)) = race.as_ref() else {
                return;
            };
            if point == publish::Checkpoint::Replace {
                assert!(
                    child(root, "replace", "tests::save_recovery::replacement_child")
                        .output()
                        .unwrap()
                        .status
                        .success()
                );
            }
            if *mode == Race::Kill(point) {
                println!("STOP ready to kill");
                loop {
                    std::thread::park();
                }
            }
            if point == publish::Checkpoint::DirectorySync {
                race.take();
            }
        });
    }
    let root = root.to_owned();
    REPLACE_AFTER_PREFLIGHT.set(Some(Box::new(move || SAVE_RACE.set(Some((root, mode))))));
    publish::with_checkpoints(checkpoint, || cx.dispatch_action(window, commands::Save));
    assert!(SAVE_RACE.take().is_none());
}

fn temporary_root() -> tempfile::TempDir {
    tempfile::tempdir_in(dunce::canonicalize(std::env::temp_dir()).unwrap()).unwrap()
}

#[cfg(target_os = "macos")]
fn load_source(source: &str) -> String {
    format!(
        "{source}\n![Agreement figure]({MEDIA_PATH})\n{}",
        "The buyer shall inspect the equipment within ten business days.\n".repeat(4_000)
    )
}

#[cfg(target_os = "macos")]
fn wall_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
}

#[cfg(target_os = "macos")]
thread_local! {
    static LOAD_STARTED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    static WRITE_STARTED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
pub(crate) struct RecoveryProbe {
    pub executor: gpui_kit::BackgroundExecutor,
    start: Instant,
}

#[cfg(target_os = "macos")]
impl gpui_kit::Global for RecoveryProbe {}

#[cfg(target_os = "macos")]
impl RecoveryProbe {
    pub(crate) fn publish<T>(&self, write: impl FnOnce() -> T) -> T {
        LOAD_STARTED.set(Some(self.start));
        publish::with_checkpoints(measure_load_publish, write)
    }
}

#[cfg(target_os = "macos")]
fn measure_load_publish(point: publish::Checkpoint) {
    match point {
        publish::Checkpoint::Write => {
            if LOAD_STARTED.get().unwrap().elapsed() >= LOAD_TIME {
                println!("SAVE checkpoint ready to kill");
                loop {
                    std::thread::park();
                }
            }
            WRITE_STARTED.set(Some(Instant::now()));
        }
        publish::Checkpoint::Finished => {
            if let Some(started) = WRITE_STARTED.take() {
                println!("SAVE publish {}", started.elapsed().as_millis());
            }
        }
        _ => {}
    }
}

#[cfg(target_os = "macos")]
fn load_fixture(root: &Path) -> PathBuf {
    let path = fixture(root);
    let mut folio = Folio::open(&path).unwrap();
    folio
        .write_main_text(load_source(MAIN_SOURCE).as_bytes())
        .unwrap();
    let documents = folio.documents().to_vec();
    folio
        .write_documents(
            &documents,
            &[(ANNEX, load_source(ANNEX_SOURCE).as_bytes())],
            None,
        )
        .unwrap();
    folio.add_asset(MEDIA_PATH, MEDIA).unwrap();
    path
}

fn child(root: &Path, mode: &str, test: &str) -> Command {
    assert!(root.starts_with(dunce::canonicalize(std::env::temp_dir()).unwrap()));
    assert!(root.join("only-for-this-test").is_file());
    let executable = std::env::current_exe().unwrap();
    assert!(!executable.starts_with("/Applications"));
    let mut command = Command::new(executable);
    command
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env(CHILD, mode)
        .env(ROOT, root);
    command
}

struct Worker {
    child: Child,
    messages: mpsc::Receiver<String>,
}

impl Worker {
    fn start(root: &Path, mode: &str) -> Self {
        let mut child = child(root, mode, "tests::save_recovery::recovery_child")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (send, messages) = mpsc::channel();
        std::thread::spawn(move || {
            for line in stdout.lines() {
                let Ok(line) = line else { break };
                if let Some((_, message)) = line
                    .split_once("SAVE ")
                    .or_else(|| line.split_once("STOP "))
                    && send.send(message.to_owned()).is_err()
                {
                    break;
                }
            }
        });
        Self { child, messages }
    }

    fn next(&self) -> String {
        self.messages.recv_timeout(Duration::from_secs(30)).unwrap()
    }

    fn kill(&mut self) {
        self.child.kill().unwrap();
        let status = self.child.wait().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt as _;
            assert_eq!(status.signal(), Some(9));
        }
        assert!(!status.success());
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn edit(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    file: &str,
    text: &str,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let tab = workspace
            .tabs
            .entries()
            .iter()
            .find(|tab| tab.read(cx).document_file().as_deref() == Some(file))
            .unwrap();
        let editor = tab.read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_source_range(0..0, text, window, cx));
        });
    });
}

fn open_annex(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    package: &Path,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let id = workspace
            .open_folio_document(package, ANNEX, window, cx)
            .unwrap();
        workspace.activate(id, window, cx);
    });
}

fn commit_buyer(cx: &mut TestAppContext, window: AnyWindowHandle, workspace: &Entity<Workspace>) {
    update(cx, window, workspace, |workspace, window, cx| {
        let id = workspace.tabs.active_id().unwrap();
        workspace.show_fields(None, window, cx);
        workspace.begin_field_edit(Some(BUYER), window, cx);
        assert!(workspace.commit_fields_draft(id, window, cx));
        workspace.activate(id, window, cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
#[ignore = "child process for save qualification"]
fn recovery_child(cx: &mut TestAppContext) {
    let root = child_root();
    let data = root.join("data");
    let path = root.join("Agreement.folio");
    let (window, workspace) = open_workspace(cx, &data);
    match std::env::var(CHILD).unwrap().as_str() {
        "typing" => {
            open_document(cx, window, &workspace, &path);
            open_annex(cx, window, &workspace, &path);
            let start = Instant::now();
            let mut last_tick = start;
            for tick in 1..=TICKS {
                std::thread::sleep(CADENCE);
                let now = Instant::now();
                cx.executor().advance_clock(now.duration_since(last_tick));
                cx.run_until_parked();
                last_tick = now;
                edit(cx, window, &workspace, MAIN, "é");
                edit(cx, window, &workspace, ANNEX, "Ω");
                cx.run_until_parked();
                println!("SAVE {tick} {}", start.elapsed().as_millis());
            }
        }
        "field" => {
            open_document(cx, window, &workspace, &path);
            open_annex(cx, window, &workspace, &path);
            commit_buyer(cx, window, &workspace);
            // The test clock never advances between the commit and the kill.
            println!("SAVE field");
        }
        "kill-before-write" | "kill-before-sync" | "kill-before-swap" | "kill-after-swap" => {
            open_document(cx, window, &workspace, &path);
            edit(cx, window, &workspace, MAIN, "my draft ");
            let point = match std::env::var(CHILD).unwrap().as_str() {
                "kill-before-write" => publish::Checkpoint::Write,
                "kill-before-sync" => publish::Checkpoint::Sync,
                "kill-before-swap" => publish::Checkpoint::Replace,
                _ => publish::Checkpoint::DirectorySync,
            };
            save_race(&root, Race::Kill(point), cx, window);
            panic!("save never reached its checkpoint");
        }
        #[cfg(target_os = "macos")]
        "typing-under-load" => {
            let stage =
                StagedFolio::from_version(&fs::read(path).unwrap(), true, &data.join("Recovery"))
                    .unwrap();
            let package = stage.path();
            update(cx, window, &workspace, |workspace, window, cx| {
                workspace
                    .open_staged_folio(stage, None, window, cx)
                    .unwrap();
            });
            open_annex(cx, window, &workspace, &package);
            commit_buyer(cx, window, &workspace);
            let start = Instant::now();
            cx.update(|cx| {
                cx.set_global(RecoveryProbe {
                    executor: gpui_kit::BackgroundExecutor::new(std::sync::Arc::new(
                        gpui_apple::AppleDispatcher::new(),
                    )),
                    start,
                });
            });
            let mut last_tick = start;
            let mut tick = 0;
            while start.elapsed() < LOAD_TIME + Duration::from_secs(30) {
                tick += 1;
                std::thread::sleep(CADENCE);
                let now = Instant::now();
                cx.executor().advance_clock(now.duration_since(last_tick));
                cx.run_until_parked();
                let service = now.elapsed();
                last_tick = now;
                edit(cx, window, &workspace, MAIN, "é");
                let main_at = wall_millis();
                edit(cx, window, &workspace, ANNEX, "Ω");
                let annex_at = wall_millis();
                cx.run_until_parked();
                println!(
                    "SAVE {tick} {} {main_at} {annex_at} {}",
                    start.elapsed().as_millis(),
                    service.as_millis(),
                );
            }
            panic!("recovery never reached the write checkpoint");
        }
        "first-save" => {
            let stage =
                StagedFolio::from_version(&fs::read(path).unwrap(), true, &data.join("Recovery"))
                    .unwrap();
            let package = stage.path();
            update(cx, window, &workspace, |workspace, window, cx| {
                workspace
                    .open_staged_folio(stage, None, window, cx)
                    .unwrap();
            });
            open_annex(cx, window, &workspace, &package);
            commit_buyer(cx, window, &workspace);
            edit(cx, window, &workspace, MAIN, "úvod ");
            edit(cx, window, &workspace, ANNEX, "π ");
            cx.dispatch_action(window, commands::Save);
            cx.simulate_new_path_selection(|_| Some(root.join("First.folio")));
            cx.run_until_parked();
            panic!("first save never reached its checkpoint");
        }
        _ => unreachable!(),
    }
    loop {
        std::thread::park();
    }
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
#[ignore = "two minutes of wall-clock typing against an isolated recovery store"]
fn sigkill_recovers_large_staged_members_under_sustained_typing(cx: &mut TestAppContext) {
    let root = temporary_root();
    let path = load_fixture(root.path());
    let original = fs::read(&path).unwrap();
    let mut worker = Worker::start(root.path(), "typing-under-load");
    let mut acknowledgements = Vec::new();
    let mut stalls = Vec::new();
    let mut writes = Vec::new();
    let mut elapsed = 0;
    loop {
        let line = worker.next();
        if line == "checkpoint ready to kill" {
            break;
        }
        if let Some(write) = line.strip_prefix("publish ") {
            writes.push(write.parse::<u128>().unwrap());
            continue;
        }
        let mut values = line
            .split_whitespace()
            .map(|value| value.parse::<u128>().unwrap());
        assert_eq!(values.next(), Some(acknowledgements.len() as u128 + 1));
        elapsed = values.next().unwrap();
        acknowledgements.push([values.next().unwrap(), values.next().unwrap()]);
        stalls.push(values.next().unwrap());
    }
    worker.kill();
    let stopped_at = wall_millis();
    let workspace = restore_all(cx, &root.path().join("data"), 2);
    let mut max_loss = 0;
    cx.read(|cx| {
        for tab in workspace.read(cx).tabs.entries() {
            let view = tab.read(cx);
            let (source, character, member) = match view.document_file().as_deref() {
                Some(MAIN) => (MAIN_SOURCE, 'é', 0),
                Some(ANNEX) => (ANNEX_SOURCE, 'Ω', 1),
                member => panic!("unexpected member {member:?}"),
            };
            let bytes = view.editor.read(cx).bytes();
            let text = std::str::from_utf8(&bytes).unwrap();
            let edits = text.chars().take_while(|&ch| ch == character).count();
            assert!(edits > 0);
            let prefix = character.to_string().repeat(edits);
            assert_eq!(bytes, with_prefix(&load_source(source), &prefix).as_bytes());
            max_loss = max_loss.max(
                acknowledgements
                    .get(edits)
                    .map_or(0, |time| stopped_at - time[member]),
            );
            assert_eq!(view.field_values(cx).to_json(), whole(&edited_fields()));
            assert_eq!(folio_entry(&view.folio_path().unwrap(), MEDIA_PATH), MEDIA);
        }
    });
    stalls.sort_unstable();
    writes.sort_unstable();
    eprintln!(
        "APFS typing: {elapsed} ms to last acknowledged edit, {} edit pairs, timer service p95 {} ms / max {} ms, publish p95 {} ms / max {} ms, oldest missing edit {max_loss} ms",
        acknowledgements.len(),
        stalls[stalls.len() * 95 / 100],
        stalls.last().unwrap(),
        writes[writes.len() * 95 / 100],
        writes.last().unwrap(),
    );
    assert!(max_loss <= 1_000);
    assert_eq!(fs::read(path).unwrap(), original);
}

fn restore_all(cx: &mut TestAppContext, data: &Path, count: usize) -> Entity<Workspace> {
    let (window, workspace) = open_workspace(cx, data);
    update(cx, window, &workspace, Workspace::prompt_for_recovery);
    cx.read(|cx| {
        let Some(Overlay::Recovery(drafts)) = &workspace.read(cx).overlay else {
            panic!("expected recovery prompt");
        };
        assert_eq!(drafts.len(), count);
    });
    if count > 1 {
        click(cx, window, "restore-all-drafts");
    } else {
        click(cx, window, ("restore-draft", 0_usize));
    }
    workspace
}

fn with_prefix(source: &str, prefix: &str) -> String {
    format!("{prefix}{source}")
}

fn edited_fields() -> Vec<u8> {
    let mut fields = deal(ORIGINAL_FIELDS);
    fields.set("deal.buyer", BUYER).unwrap();
    let (_, bytes) = fields.entries().last().unwrap();
    bytes.into_owned()
}

/// All the fields, where one file has these.
fn whole(bytes: &[u8]) -> Vec<u8> {
    deal(bytes).to_json()
}

#[gpui_kit::test]
fn sigkill_during_continuous_typing_recovers_both_members(cx: &mut TestAppContext) {
    let directory = temporary_root();
    let path = fixture(directory.path());
    let original = fs::read(&path).unwrap();
    let mut worker = Worker::start(directory.path(), "typing");
    let mut acknowledged_at = Vec::new();
    for tick in 1..=TICKS {
        let message = worker.next();
        let (reported, ms) = message.split_once(' ').unwrap();
        assert_eq!(reported.parse::<usize>().unwrap(), tick);
        acknowledged_at.push(ms.parse::<u128>().unwrap());
    }
    let killing = Instant::now();
    worker.kill();
    let stopped_at = acknowledged_at.last().unwrap() + killing.elapsed().as_millis();
    let data = directory.path().join("data");
    let workspace = restore_all(cx, &data, 2);
    let loss = cx.read(|cx| {
        workspace
            .read(cx)
            .tabs
            .entries()
            .iter()
            .map(|tab| {
                let view = tab.read(cx);
                let bytes = view.editor.read(cx).bytes();
                let (source, character) = if view.document_file().as_deref() == Some(MAIN) {
                    (MAIN_SOURCE, "é")
                } else {
                    assert_eq!(view.document_file().as_deref(), Some(ANNEX));
                    (ANNEX_SOURCE, "Ω")
                };
                let edits = (bytes.len() - source.len()) / character.len();
                assert!((20..=TICKS).contains(&edits));
                assert_eq!(
                    bytes,
                    with_prefix(source, &character.repeat(edits)).as_bytes()
                );
                assert_eq!(view.field_values(cx).to_json(), whole(ORIGINAL_FIELDS));
                acknowledged_at
                    .get(edits)
                    .map_or(0, |time| stopped_at - time)
            })
            .max()
            .unwrap()
    });
    println!("SAVE typing: oldest unrecovered acknowledged edit was {loss} ms old");
    assert!(loss <= 1000, "{loss} ms of acknowledged edits lost");
    assert_eq!(fs::read(path).unwrap(), original);
}

#[gpui_kit::test]
fn sigkill_right_after_a_field_commit_recovers_exact_fields(cx: &mut TestAppContext) {
    let directory = temporary_root();
    let path = fixture(directory.path());
    let original = fs::read(&path).unwrap();
    let mut worker = Worker::start(directory.path(), "field");
    assert_eq!(worker.next(), "field");
    worker.kill();

    let data = directory.path().join("data");
    let drafts = recovery::load(&data.join("Recovery")).unwrap();
    assert_eq!(drafts.records.len(), 2);
    for (_, draft) in &drafts.records {
        assert_eq!(
            draft.fields.as_ref().unwrap()[DEAL].as_bytes(),
            edited_fields()
        );
    }
    let workspace = restore_all(cx, &data, 2);
    cx.read(|cx| {
        for tab in workspace.read(cx).tabs.entries() {
            let view = tab.read(cx);
            let file = view.document_file().unwrap();
            assert_eq!(view.editor.read(cx).bytes(), folio_entry(&path, &file));
            assert_eq!(view.field_values(cx).to_json(), whole(&edited_fields()));
        }
    });
    assert_eq!(fs::read(path).unwrap(), original);
}

#[gpui_kit::test]
fn sigkill_during_first_save_staging_keeps_members_fields_and_assets(cx: &mut TestAppContext) {
    let directory = temporary_root();
    let path = fixture(directory.path());
    let original = fs::read(&path).unwrap();
    let mut worker = Worker::start(directory.path(), "first-save");
    assert_eq!(worker.next(), "first-save");
    worker.kill();
    assert!(!directory.path().join("First.folio").exists());

    let data = directory.path().join("data");
    let workspace = restore_all(cx, &data, 2);
    cx.read(|cx| {
        for tab in workspace.read(cx).tabs.entries() {
            let view = tab.read(cx);
            let root = view.folio_path().unwrap();
            assert!(root.starts_with(dunce::canonicalize(data.join("Recovery")).unwrap()));
            assert_eq!(fs::read(&root).unwrap(), original);
            assert_eq!(folio_entry(&root, ASSET), ASSET_BYTES);
            let file = view.document_file().unwrap();
            let expected = if file == MAIN {
                with_prefix(MAIN_SOURCE, "úvod ")
            } else {
                assert_eq!(file, ANNEX);
                with_prefix(ANNEX_SOURCE, "π ")
            };
            assert_eq!(view.editor.read(cx).bytes(), expected.as_bytes());
            assert_eq!(view.field_values(cx).to_json(), whole(&edited_fields()));
        }
    });
    assert_eq!(fs::read(path).unwrap(), original);
}

#[gpui_kit::test]
fn untitled_draft_keeps_staged_assets_and_checkpoints_again_after_first_save(
    cx: &mut TestAppContext,
) {
    let directory = temporary_root();
    let data = directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    cx.dispatch_action(window, commands::NewDocument);
    let root = cx.read(|cx| {
        workspace
            .read(cx)
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .folio_path()
            .unwrap()
    });
    Folio::open(&root)
        .unwrap()
        .add_asset(ASSET, ASSET_BYTES)
        .unwrap();
    edit(cx, window, &workspace, MAIN, "untitled draft\n");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(workspace);
    cx.run_until_parked();

    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, Workspace::prompt_for_recovery);
    click(cx, window, ("restore-draft", 0_usize));
    assert_document(
        cx,
        &workspace,
        b"untitled draft\n",
        Selection::caret(0),
        true,
    );
    assert_eq!(folio_entry(&root, ASSET), ASSET_BYTES);
    let saved = directory.path().join("First.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    cx.run_until_parked();
    assert_eq!(folio_entry(&saved, MAIN), b"untitled draft\n");
    assert_eq!(folio_entry(&saved, ASSET), ASSET_BYTES);
    assert!(!root.exists());

    edit(cx, window, &workspace, MAIN, "revised ");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let recovery_directory = data.join("Recovery");
    let drafts = recovery::load(&recovery_directory).unwrap();
    assert_eq!(drafts.records.len(), 1);
    let (record, draft) = &drafts.records[0];
    assert_eq!(record.parent(), Some(recovery_directory.as_path()));
    assert_eq!(draft.source.as_bytes(), b"revised untitled draft\n");
    assert_eq!(folio_entry(&saved, MAIN), b"untitled draft\n");
}

#[gpui_kit::test]
fn corrupt_record_and_archive_leave_intact_draft_available_on_its_own(cx: &mut TestAppContext) {
    let directory = temporary_root();
    let path = fixture(directory.path());
    let data = directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    edit(cx, window, &workspace, MAIN, "draft ");
    commit_buyer(cx, window, &workspace);
    fs::write(data.join("Recovery/broken.json"), b"{").unwrap();
    fs::write(&path, b"broken ZIP").unwrap();
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(workspace);
    cx.run_until_parked();

    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, Workspace::prompt_for_recovery);
    cx.read(|cx| assert!(workspace.read(cx).status.is_some()));
    click(cx, window, ("restore-draft", 0_usize));
    let source = with_prefix(MAIN_SOURCE, "draft ");
    assert_document(cx, &workspace, source.as_bytes(), Selection::caret(0), true);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.location.is_none());
        assert!(view.notice.is_some());
        assert_eq!(view.field_values(cx).to_json(), whole(&edited_fields()));
    });
    let saved = directory.path().join("Recovered.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    cx.run_until_parked();
    assert_eq!(folio_entry(&saved, MAIN), source.as_bytes());
    assert_eq!(folio_entry(&saved, DEAL), edited_fields());
    assert_eq!(fs::read(data.join("Recovery/broken.json")).unwrap(), b"{");
    assert_eq!(fs::read(&path).unwrap(), b"broken ZIP");
}

#[test]
#[ignore = "competing process for save qualification"]
fn replacement_child() {
    let root = child_root();
    fs::rename(root.join("Outside.folio"), root.join("Agreement.folio")).unwrap();
}

#[gpui_kit::test]
fn late_atomic_replacement_keeps_draft_until_user_resolves_conflict(cx: &mut TestAppContext) {
    for overwrite in [false, true] {
        let directory = temporary_root();
        let path = fixture(directory.path());
        let outside = directory.path().join("Outside.folio");
        let mut folio = Folio::open(&path).unwrap();
        folio.save_copy(&outside, None).unwrap();
        folio = Folio::open(&outside).unwrap();
        folio.write_main_text(b"Other party\n").unwrap();
        let external = fs::read(&outside).unwrap();
        let data = directory.path().join("data");
        let (window, workspace) = open_workspace(cx, &data);
        open_document(cx, window, &workspace, &path);
        edit(cx, window, &workspace, MAIN, "my draft ");
        let mut replace = child(
            directory.path(),
            "replace",
            "tests::save_recovery::replacement_child",
        );
        REPLACE_AFTER_PREFLIGHT.set(Some(Box::new(move || {
            assert!(replace.output().unwrap().status.success());
        })));

        cx.dispatch_action(window, commands::Save);
        let source = with_prefix(MAIN_SOURCE, "my draft ");
        assert_eq!(fs::read(&path).unwrap(), external);
        let drafts = recovery::load(&data.join("Recovery")).unwrap();
        assert_eq!(drafts.records.len(), 1);
        assert_eq!(drafts.records[0].1.source, source);
        assert_eq!(
            drafts.records[0].1.fields.as_ref().unwrap()[DEAL].as_bytes(),
            ORIGINAL_FIELDS
        );
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert!(view.conflict.is_some());
            assert_eq!(view.editor.read(cx).bytes(), source.as_bytes());
        });
        cx.dispatch_action(window, commands::Save);
        assert_eq!(fs::read(&path).unwrap(), external);

        if overwrite {
            click(cx, window, "keep-mine");
            assert_eq!(fs::read(&path).unwrap(), external);
            cx.dispatch_action(window, commands::Save);
            assert_eq!(folio_entry(&path, MAIN), source.as_bytes());
        } else {
            let saved = directory.path().join("Saved copy.folio");
            click(cx, window, "disk-save-as");
            cx.simulate_new_path_selection(|_| Some(saved.clone()));
            cx.run_until_parked();
            assert_eq!(folio_entry(&saved, MAIN), source.as_bytes());
            assert_eq!(folio_entry(&saved, DEAL), ORIGINAL_FIELDS);
            assert_eq!(fs::read(&path).unwrap(), external);
        }
        assert!(
            recovery::load(&data.join("Recovery"))
                .unwrap()
                .records
                .is_empty()
        );
    }
}

fn outside_archive(directory: &Path, source: &Path) -> Vec<u8> {
    let outside = directory.join("Outside.folio");
    Folio::open(source)
        .unwrap()
        .save_copy(&outside, None)
        .unwrap();
    Folio::open(&outside)
        .unwrap()
        .write_main_text(b"Other party\r\n")
        .unwrap();
    fs::read(outside).unwrap()
}

fn conflict_archive(directory: &Path) -> PathBuf {
    let copies: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("Agreement (conflicted copy ")
        })
        .collect();
    assert_eq!(copies.len(), 1);
    copies.into_iter().next().unwrap()
}

#[gpui_kit::test]
fn a_replacement_between_check_and_swap_preserves_both_folios_and_names_them(
    cx: &mut TestAppContext,
) {
    let directory = temporary_root();
    let path = fixture(directory.path());
    let external = outside_archive(directory.path(), &path);
    let data = directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    edit(cx, window, &workspace, MAIN, "my draft ");
    save_race(directory.path(), Race::Save, cx, window);

    let copy = conflict_archive(directory.path());
    assert_eq!(fs::read(&copy).unwrap(), external);
    assert_eq!(
        folio_entry(&path, MAIN),
        with_prefix(MAIN_SOURCE, "my draft ").as_bytes()
    );
    assert_eq!(folio_entry(&path, ANNEX), ANNEX_SOURCE.as_bytes());
    assert_eq!(folio_entry(&path, DEAL), ORIGINAL_FIELDS);
    assert_eq!(folio_entry(&path, ASSET), ASSET_BYTES);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(!view.dirty);
        assert!(view.conflict.is_none());
        let notice = view.notice.as_ref().unwrap();
        assert!(notice.contains(path.to_str().unwrap()));
        assert!(notice.contains(copy.to_str().unwrap()));
    });
    assert!(
        recovery::load(&data.join("Recovery"))
            .unwrap()
            .records
            .is_empty()
    );
}

#[gpui_kit::test]
fn startup_recovers_the_identified_folio_on_either_side_of_the_swap(cx: &mut TestAppContext) {
    for (mode, after_swap) in [("kill-before-swap", false), ("kill-after-swap", true)] {
        let directory = temporary_root();
        let path = fixture(directory.path());
        let external = outside_archive(directory.path(), &path);
        let data = directory.path().join("data");
        let mut worker = Worker::start(directory.path(), mode);
        assert_eq!(worker.next(), "ready to kill");
        worker.kill();
        let saved = fs::read(&path).unwrap();
        let (window, workspace) = open_workspace(cx, &data);
        update(cx, window, &workspace, Workspace::prompt_for_recovery);
        let source = with_prefix(MAIN_SOURCE, "my draft ");
        if after_swap {
            let copy = conflict_archive(directory.path());
            assert_eq!(fs::read(&copy).unwrap(), external);
            assert_eq!(folio_entry(&path, MAIN), source.as_bytes());
            cx.read(|cx| {
                let workspace = workspace.read(cx);
                let notice = workspace.status.as_ref().unwrap();
                assert!(notice.contains(path.to_str().unwrap()));
                assert!(notice.contains(copy.to_str().unwrap()));
            });
        } else {
            assert_eq!(saved, external);
            let drafts = recovery::load(&data.join("Recovery")).unwrap();
            assert!(drafts.error.is_none());
            let draft = drafts
                .records
                .iter()
                .find(|(record, _)| record.parent().is_some_and(StagedFolio::is_stage_directory))
                .unwrap();
            let recovered = draft.1.location.as_ref().unwrap().path();
            assert_eq!(folio_entry(recovered, MAIN), source.as_bytes());
            assert_eq!(folio_entry(recovered, ANNEX), ANNEX_SOURCE.as_bytes());
            assert_eq!(folio_entry(recovered, DEAL), ORIGINAL_FIELDS);
            assert_eq!(folio_entry(recovered, ASSET), ASSET_BYTES);
        }
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert!(
            fs::read_dir(recovery::publish_directory(&data.join("Recovery")))
                .unwrap()
                .next()
                .is_none()
        );
    }
}

#[gpui_kit::test]
fn kill_at_archive_write_and_sync_leaves_the_old_archive_and_exact_draft(cx: &mut TestAppContext) {
    for mode in ["kill-before-write", "kill-before-sync"] {
        let directory = temporary_root();
        let path = fixture(directory.path());
        let saved = fs::read(&path).unwrap();
        let mut worker = Worker::start(directory.path(), mode);
        assert_eq!(worker.next(), "ready to kill");
        worker.kill();

        assert_eq!(fs::read(&path).unwrap(), saved);
        let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
        update(cx, window, &workspace, Workspace::prompt_for_recovery);
        click(cx, window, ("restore-draft", 0_usize));
        assert_document(
            cx,
            &workspace,
            with_prefix(MAIN_SOURCE, "my draft ").as_bytes(),
            Selection::caret(0),
            true,
        );
        assert_eq!(folio_entry(&path, ANNEX), ANNEX_SOURCE.as_bytes());
        assert_eq!(folio_entry(&path, DEAL), ORIGINAL_FIELDS);
        assert_eq!(folio_entry(&path, ASSET), ASSET_BYTES);
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn unwritable_recovery_reports_the_folder_and_retries(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    let root = temporary_root();
    let path = fixture(root.path());
    let data = root.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    let recovery = data.join("Recovery");
    fs::create_dir_all(&recovery).unwrap();
    fs::set_permissions(&recovery, fs::Permissions::from_mode(0o500)).unwrap();
    edit(cx, window, &workspace, MAIN, "edited ");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    fs::set_permissions(&recovery, fs::Permissions::from_mode(0o700)).unwrap();
    assert_recovery_notice(cx, window, &workspace, &recovery);
    assert!(recovery::load(&recovery).unwrap().records.is_empty());

    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let drafts = recovery::load(&recovery).unwrap();
    assert_eq!(
        drafts.records[0].1.source,
        with_prefix(MAIN_SOURCE, "edited ")
    );
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.recovery_notice.is_none());
    });
}

#[cfg(unix)]
fn assert_recovery_notice(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    directory: &Path,
) {
    use gpui_kit::{base::test_support::texts, test::TestWindowExt as _};

    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let notice = view.recovery_notice.as_ref().unwrap();
        assert!(notice.contains(directory.to_str().unwrap()));
        assert!(notice.contains("Restore write access or free disk space"));
        assert!(
            texts(window)
                .iter()
                .any(|element| element.text() == notice.as_ref())
        );
        assert!(view.dirty);
    })
    .unwrap();
}

#[cfg(target_os = "macos")]
#[gpui_kit::test]
#[ignore = "requires a dedicated, expendable APFS disk image mounted under the temporary directory"]
fn full_apfs_volume_preserves_durable_generations(cx: &mut TestAppContext) {
    use std::{io::Write as _, os::unix::fs::MetadataExt as _};

    let temp = std::env::temp_dir().canonicalize().unwrap();
    let mount = PathBuf::from(std::env::var_os("FOLIO_T142_APFS_MOUNT").unwrap())
        .canonicalize()
        .unwrap();
    assert!(mount.starts_with(&temp));
    assert_ne!(
        fs::metadata(&mount).unwrap().dev(),
        fs::metadata(&temp).unwrap().dev()
    );
    assert!(mount.join("folio-disposable-volume").is_file());
    let root = tempfile::tempdir_in(mount).unwrap();
    let path = load_fixture(root.path());
    let original = fs::read(&path).unwrap();
    let data = root.path().join("data");
    let recovery = data.join("Recovery");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    edit(cx, window, &workspace, MAIN, "first ");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let first = with_prefix(&load_source(MAIN_SOURCE), "first ");
    assert_eq!(
        recovery::load(&recovery).unwrap().records[0].1.source,
        first
    );

    let filler = root.path().join("filler");
    let mut file = fs::File::create_new(&filler).unwrap();
    let block = vec![0xAB; 1024 * 1024];
    let mut remaining = 64 * 1024 * 1024;
    for chunk in [block.as_slice(), &block[..4096]] {
        loop {
            assert!(remaining >= chunk.len(), "expected a 64 MiB volume");
            if let Err(error) = file.write_all(chunk) {
                assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
                break;
            }
            remaining -= chunk.len();
        }
    }
    drop(file);
    edit(cx, window, &workspace, MAIN, "second ");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_recovery_notice(cx, window, &workspace, &recovery);
    cx.dispatch_action(window, commands::Save);
    // The command stops at preflight. Exercise the archive publisher on the
    // same full volume as well.
    let error = update(cx, window, &workspace, |workspace, _, cx| {
        workspace
            .tabs
            .active()
            .unwrap()
            .clone()
            .update(cx, |view, cx| view.save(None, cx).unwrap_err())
    });
    assert_eq!(error.kind(), std::io::ErrorKind::StorageFull, "{error:?}");
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(
        recovery::load(&recovery).unwrap().records[0].1.source,
        first
    );

    fs::remove_file(filler).unwrap();
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    let latest = with_prefix(&load_source(MAIN_SOURCE), "second first ");
    assert_eq!(
        recovery::load(&recovery).unwrap().records[0].1.source,
        latest
    );
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&path, MAIN), latest.as_bytes());
    assert_eq!(
        folio_entry(&path, ANNEX),
        load_source(ANNEX_SOURCE).as_bytes()
    );
    assert_eq!(folio_entry(&path, MEDIA_PATH), MEDIA);
    assert_eq!(folio_entry(&path, DEAL), ORIGINAL_FIELDS);
    assert!(recovery::load(&recovery).unwrap().records.is_empty());
}

#[gpui_kit::test]
fn a_document_outside_a_folio_opens_in_a_new_one(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Schedule.fdoc");
    fs::write(&path, b"# Prices\n").unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx)
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.staged_folio.is_some());
        assert_eq!(view.title.as_ref(), "Schedule");
        assert_eq!(view.editor.read(cx).bytes(), b"# Prices\n");
    });
    assert_eq!(fs::read(&path).unwrap(), b"# Prices\n");
    let beside = path.with_extension("folio");
    assert!(!beside.exists());
}
