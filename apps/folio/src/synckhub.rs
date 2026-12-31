//! Folios of SynckHub, where everybody edits them in a room. SynckHub Desktop knows them and
//! who somebody is. It shows its own windows to open one and to save a new one there, and it
//! opens the room with a link of its own, which comes from the system.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use folio_package::write_file;
use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, Global, Window};
use sheet_format::Package;

use crate::{
    books::OpenBook,
    document_view::DocumentView,
    explorer::document_rows::OpenPart,
    l10n::tr,
    workspace::{CloseTarget, Workspace},
};

/// SynckHub Desktop answers within ten seconds, unless it hangs.
const PATIENCE: Duration = Duration::from_secs(15);

/// How long SynckHub Desktop may take to start.
const START: Duration = Duration::from_secs(20);
/// What its command says when nobody is signed in, and when it does not run.
const SIGNED_OUT: i32 = 3;
const NOT_RUNNING: i32 = 7;
/// What it says when it does not know what it is asked.
const TOO_OLD: i32 = 2;

/// Whether the file is in a folder that SynckHub Desktop keeps, by the name of the folder.
fn is_synced(path: &Path) -> bool {
    let mut names = path
        .components()
        .map(|name| name.as_os_str().to_string_lossy());
    if cfg!(target_os = "windows") {
        names.any(|name| name.eq_ignore_ascii_case("SynckHub Business"))
    } else {
        names.any(|name| name == "CloudStorage")
            && names
                .next()
                .is_some_and(|name| name.starts_with("SynckHubBusiness"))
    }
}

/// The command that comes with SynckHub Desktop, if that is on this computer.
#[derive(Default)]
pub(crate) struct Program(pub(crate) Option<PathBuf>);

impl Global for Program {}

/// Somebody may install it or remove it while Folio is open. Tests never find that of a person.
pub(crate) fn look_for(cx: &mut App) {
    if !cfg!(test) {
        cx.set_global(Program(program()));
    }
}

fn installed(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Program>()?.0.clone()
}

pub(crate) fn is_installed(cx: &App) -> bool {
    installed(cx).is_some()
}

#[cfg(target_os = "macos")]
const APP: &str = "com.synckhub.desktop.business";

#[cfg(target_os = "macos")]
fn program() -> Option<PathBuf> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;

    let app = NSWorkspace::sharedWorkspace()
        .URLForApplicationWithBundleIdentifier(&NSString::from_str(APP))?;
    Some(PathBuf::from(app.path()?.to_string()).join("Contents/MacOS/synckhub"))
}

#[cfg(target_os = "windows")]
fn program() -> Option<PathBuf> {
    let key = windows_registry::CURRENT_USER
        .open(r"Software\SynckHub\Desktop\Business")
        .ok()?;
    Some(PathBuf::from(key.get_string("InstallPath").ok()?).join("synckhub.exe"))
}

fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // CREATE_NO_WINDOW
    command
}

/// Opens SynckHub Desktop, or brings it forward.
fn start(program: &Path) {
    #[cfg(target_os = "macos")]
    let mut app = {
        _ = program;
        let mut open = command(Path::new("/usr/bin/open"));
        open.args(["-b", APP]);
        open
    };
    #[cfg(target_os = "windows")]
    let mut app = command(&program.with_file_name("synckhub-business-desktop.exe"));
    _ = app.spawn();
}

/// What somebody did in a window of SynckHub Desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    /// The folio opens here.
    Opened,
    /// It is in SynckHub, and does not open.
    Saved,
    /// They want to save it on this computer.
    OnComputer,
    Cancelled,
}

/// Waits until somebody is done in a window of SynckHub Desktop. An error is the number that its
/// command ended with, if it has one.
fn ask(program: &Path, words: &[OsString]) -> Result<Answer, Option<i32>> {
    let output = command(program)
        .args(["--json", "files"])
        .args(words)
        .stdout(Stdio::piped())
        .output()
        .map_err(|_| None)?;
    if !output.status.success() {
        return Err(output.status.code());
    }
    let said: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|_| None)?;
    match said["data"]["answer"].as_str() {
        Some("opened") => Ok(Answer::Opened),
        Some("saved") => Ok(Answer::Saved),
        Some("on_computer") => Ok(Answer::OnComputer),
        Some("cancelled") => Ok(Answer::Cancelled),
        _ => Err(None),
    }
}

/// Asks for a folio to open, and starts SynckHub Desktop first if it does not run.
fn choose_folio(program: &Path) -> Result<Answer, Option<i32>> {
    let words = ["choose-folio".into()];
    let mut answer = ask(program, &words);
    let started = Instant::now();
    let is_not_ready =
        |answer: &Result<_, Option<i32>>| matches!(answer, Err(Some(SIGNED_OUT | NOT_RUNNING)));
    if is_not_ready(&answer) {
        start(program);
    }
    while is_not_ready(&answer) && started.elapsed() < START {
        std::thread::sleep(Duration::from_millis(500));
        answer = ask(program, &words);
    }
    answer
}

/// Does it in a thread of its own, since a person may take long.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, answer) = async_channel::bounded(1);
    std::thread::spawn(move || _ = done.send_blocking(work()));
    answer.recv().await.ok()
}

/// The system lets another app come forward only if this one agrees.
fn let_synckhub_come_forward() {
    #[cfg(target_os = "macos")]
    if let Some(main) = objc2::MainThreadMarker::new() {
        use objc2::runtime::NSObjectProtocol as _;

        let app = objc2_app_kit::NSApplication::sharedApplication(main);
        // Since macOS 14.
        if app.respondsToSelector(objc2::sel!(yieldActivationToApplicationWithBundleIdentifier:)) {
            app.yieldActivationToApplicationWithBundleIdentifier(
                &objc2_foundation::NSString::from_str(APP),
            );
        }
    }
    // SAFETY: it only says which processes may bring a window forward.
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

fn come_back(window: &Window, cx: &App) {
    cx.activate(true);
    window.activate_window();
}

/// A folio as it was when somebody was asked where to save it.
struct Copy {
    /// Its file is in it.
    folder: tempfile::TempDir,
    parts: Vec<OpenPart>,
    book: Option<(EntityId, u64)>,
}

const COPY: &str = "copy.folio";

impl Copy {
    /// Whether the folio still has what the copy has.
    fn is_same(&self, root: &Path, workspace: &Workspace, cx: &App) -> bool {
        let parts = workspace.open_parts(root, cx);
        parts.len() == self.parts.len()
            && parts.iter().zip(&self.parts).all(|(now, then)| {
                now.tab == then.tab
                    && now.bytes == then.bytes
                    && now.comments == then.comments
                    && now.fields == then.fields
            })
            && workspace.book_at(root).map(OpenBook::id) == self.book.map(|(id, _)| id)
            && self.book.is_none_or(|(id, state)| {
                let book = workspace.book(id).expect("an open book");
                let view = book.view.read(cx);
                !view.has_plain_waiting() && view.book.state() == state
            })
    }
}

/// Whether SynckHub Desktop opened the room of the file. Not if it does not run, is offline, or
/// there is no room for the file: then it opens as any other.
fn opens_room(program: &Path, path: &Path) -> bool {
    let mut command = command(program);
    command.args(["files", "open-folio", "--path"]).arg(path);
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let started = Instant::now();
    while started.elapsed() < PATIENCE {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    _ = child.kill();
    _ = child.wait();
    false
}

impl Workspace {
    /// Asks SynckHub Desktop first if the folio is one of its files. False if it is not, or if it
    /// is open here already.
    pub(crate) fn ask_synckhub(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_open =
            |tab: &Entity<DocumentView>| tab.read(cx).folio_path().as_deref() == Some(path);
        let Some(program) = installed(cx).filter(|_| is_synced(path)) else {
            return false;
        };
        if self.tabs.entries().iter().any(is_open) {
            return false;
        }
        let joining = tr("room-joining");
        self.status = Some(joining.clone());
        cx.notify();
        let path = path.to_owned();
        cx.spawn_in(window, async move |workspace, cx| {
            let asked = path.clone();
            let opens = cx
                .background_spawn(async move { opens_room(&program, &asked) })
                .await;
            _ = workspace.update_in(cx, |workspace, window, cx| {
                if opens {
                    // The link comes from the system, as one that somebody clicked.
                    return workspace.note_recent(path, false, cx);
                }
                if workspace.status.as_ref() == Some(&joining) {
                    workspace.status = None;
                }
                workspace.open_folio(path, window, cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// Shows the window of SynckHub Desktop where somebody chooses a folio.
    pub(crate) fn open_from_synckhub(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(program) = installed(cx) else {
            return;
        };
        let_synckhub_come_forward();
        self.status = None;
        // To ask again brings the window forward. Only the last one is waited for.
        self.opening_from_synckhub = Some(cx.spawn_in(window, async move |workspace, cx| {
            let answer = apart(move || choose_folio(&program)).await;
            _ = workspace.update_in(cx, |workspace, window, cx| {
                match answer.unwrap_or(Err(None)) {
                    Ok(Answer::Cancelled) => come_back(window, cx),
                    Ok(_) => {}
                    Err(code) => workspace.say_why_not(code, cx),
                }
            });
        }));
    }

    /// Shows the window of SynckHub Desktop where somebody shares the folio in front. What they
    /// change there comes to everybody through the room.
    pub(crate) fn share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(program), Some(room)) = (installed(cx), self.room_to_share(cx)) else {
            return;
        };
        let_synckhub_come_forward();
        self.status = None;
        let words = ["share-folio".into(), "--room".into(), room.into()];
        self.sharing = Some(cx.spawn_in(window, async move |workspace, cx| {
            let answer = apart(move || ask(&program, &words)).await;
            _ = workspace.update_in(cx, |workspace, window, cx| {
                match answer.unwrap_or(Err(None)) {
                    Ok(_) => come_back(window, cx),
                    Err(code) => workspace.say_why_not(code, cx),
                }
            });
        }));
    }

    /// Why SynckHub Desktop showed no window, by the number that its command ended with.
    fn say_why_not(&mut self, code: Option<i32>, cx: &mut Context<Self>) {
        self.status = Some(match code {
            Some(SIGNED_OUT) => tr("synckhub-signed-out"),
            Some(TOO_OLD) => tr("synckhub-too-old"),
            _ => tr("synckhub-no-answer"),
        });
        cx.notify();
    }

    /// Shows the window of SynckHub Desktop where somebody chooses the place of a new folio, or of
    /// a copy. From there they can go to the window of the system, which also opens if SynckHub
    /// Desktop cannot be asked.
    pub(crate) fn save_in_synckhub(
        &mut self,
        id: EntityId,
        root: &Path,
        close: Option<CloseTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(program), Some((stage, source))) = (installed(cx), self.stage_and_source(id, cx))
        else {
            return;
        };
        let is_in_room = self.room(root).is_some();
        if is_in_room && !self.flush_room(root, window, cx) {
            return;
        }
        let copy = match self.copy_with_parts(root, is_in_room, window, cx) {
            Ok(copy) => copy,
            Err(error) => return self.file_error(root, error, cx),
        };
        let name = match (source, stage) {
            (Some(source), _) => crate::documents::path_name(&source),
            (None, Some(stage)) => stage.filename(),
            (None, None) => tr("untitled-filename"),
        };
        let has_others = self
            .parts()
            .any(|part| part != id && self.root_of(part, cx).as_deref() == Some(root));
        let opens = match &close {
            None => true,
            // The others stay open, and are parts of the one in SynckHub then.
            Some(CloseTarget::Tab(_)) => has_others,
            Some(_) => false,
        };
        let mut words: Vec<OsString> = vec!["save-folio".into(), "--path".into()];
        words.push(copy.folder.path().join(COPY).into());
        words.extend(["--name".into(), name.to_string().into()]);
        if !opens {
            words.push("--no-open".into());
        }
        let_synckhub_come_forward();
        self.closing = true;
        let root = root.to_owned();
        cx.spawn_in(window, async move |workspace, cx| {
            let answer = apart(move || ask(&program, &words)).await;
            _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.closing = false;
                match answer.unwrap_or(Err(None)) {
                    Ok(Answer::Cancelled) => come_back(window, cx),
                    Ok(Answer::OnComputer) => {
                        come_back(window, cx);
                        workspace.save_on_computer(id, close, window, cx);
                    }
                    Err(_) => workspace.save_on_computer(id, close, window, cx),
                    Ok(answer) => {
                        if answer == Answer::Saved {
                            workspace.status = Some(tr("synckhub-saved"));
                            come_back(window, cx);
                        }
                        // What was done meanwhile is in none but this one, so that stays.
                        if is_in_room || !copy.is_same(&root, workspace, cx) {
                            return cx.notify();
                        }
                        let parts = workspace.parts();
                        let is_of_it = |part: &EntityId| {
                            workspace.root_of(*part, cx).as_deref() == Some(&*root)
                        };
                        for part in parts.filter(is_of_it).collect::<Vec<_>>() {
                            workspace.forget_tab(part, window, cx);
                        }
                        if let Some(target) = close {
                            workspace.finish_close(id, target, window, cx);
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// A copy of a folio in a file of its own, with what its open parts have now.
    fn copy_with_parts(
        &mut self,
        root: &Path,
        is_in_room: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<Copy> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join(COPY);
        if is_in_room {
            // Its file has everything.
            write_file(&path, &std::fs::read(root)?)?;
            return Ok(Copy {
                folder,
                parts: Vec::new(),
                book: None,
            });
        }
        let book = self
            .book_at(root)
            .map(|book| (book.id(), book.view.clone()));
        if let Some((id, view)) = &book {
            view.update(cx, |view, cx| {
                view.commit(window, cx);
                view.leave_texts(window, cx);
            });
            self.follow_links(*id, window, cx);
        }
        let parts = self.open_parts(root, cx);
        let publisher = publish::Publisher::default();
        Self::write_with_parts(root, &path, &parts, publisher, cx)?;
        let book = match book {
            Some((id, view)) => {
                let mut package = Package::open(&path)?;
                let state = view.update(cx, |view, _| {
                    view.book.put_in(&mut package).map_err(io::Error::other)?;
                    io::Result::Ok(view.book.state())
                })?;
                package.save(publish::Publisher::default())?;
                self.write_links(id, &path, cx)?;
                Some((id, state))
            }
            None => None,
        };
        Ok(Copy {
            folder,
            parts,
            book,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_of_synckhub_ask_synckhub() {
        let (synced, others) = if cfg!(target_os = "windows") {
            (
                r"C:\Users\ana\SynckHub Business\Acme (1)\Deal.folio",
                [r"C:\Users\ana\OneDrive\Deal.folio", r"C:\Deal.folio"],
            )
        } else {
            (
                "/Users/ana/Library/CloudStorage/SynckHubBusiness-Acme/Deal.folio",
                [
                    "/Users/ana/Library/CloudStorage/OneDrive-Acme/Deal.folio",
                    "/Users/ana/SynckHubBusiness/Deal.folio",
                ],
            )
        };
        assert!(is_synced(Path::new(synced)));
        assert!(others.iter().all(|path| !is_synced(Path::new(path))));
    }
    /// In place of the command of SynckHub Desktop. It keeps what it was given and gives an answer,
    /// once the file `go` is there.
    #[cfg(target_os = "macos")]
    fn install(folder: &Path, answer: &str, cx: &mut gpui_kit::TestAppContext) {
        use std::os::unix::fs::PermissionsExt as _;

        let program = folder.join("synckhub");
        let script = format!(
            r#"#!/bin/sh
cd "$(dirname "$0")"
cp "$5" given.folio
echo "$@" > words
while [ ! -e go ]; do sleep 0.01; done
rm go
echo '{{"ok":true,"data":{{"answer":"{answer}"}}}}'
"#
        );
        std::fs::write(&program, script).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&program, mode).unwrap();
        cx.update(|cx| cx.set_global(Program(Some(program))));
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn a_new_folio_is_saved_with_all_that_is_open_and_nothing_is_lost(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::{
            commands::{NewFolio, SaveAs},
            tests::{open_workspace, update},
        };

        cx.executor().allow_parking();
        let folder = tempfile::tempdir().unwrap();
        let (window, workspace) = open_workspace(cx, &folder.path().join("data"));
        cx.dispatch_action(window, NewFolio);
        cx.run_until_parked();
        let write = |cx: &mut gpui_kit::TestAppContext, text: &str| {
            update(cx, window, &workspace, |workspace, window, cx| {
                let tab = workspace.tabs.entries()[0].clone();
                let editor = tab.read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    let end = editor.snapshot().text().len();
                    assert!(editor.replace_source_range(end..end, text, window, cx));
                });
            });
        };
        let wait = |cx: &mut gpui_kit::TestAppContext, is_so: &dyn Fn() -> bool| {
            let began = Instant::now();
            while !is_so() {
                assert!(began.elapsed() < PATIENCE);
                std::thread::sleep(Duration::from_millis(5));
                cx.run_until_parked();
            }
        };
        let is_asking = |cx: &gpui_kit::TestAppContext| cx.read(|cx| workspace.read(cx).closing);
        // Each time the folio stays or goes, and more may be written while the window is there.
        let mut text = String::new();
        for (answer, meanwhile, stays) in [
            ("cancelled", "", true),
            ("on_computer", "", true),
            ("opened", "Later. ", true),
            ("opened", "", false),
        ] {
            install(folder.path(), answer, cx);
            write(cx, "Words. ");
            text += "Words. ";
            _ = std::fs::remove_file(folder.path().join("words"));
            cx.dispatch_action(window, SaveAs);
            wait(cx, &|| folder.path().join("words").exists());
            let given = folio_package::Folio::open(&folder.path().join("given.folio")).unwrap();
            assert_eq!(given.main_text().unwrap(), text, "{answer}");
            assert_eq!(given.parts().len(), 3);
            if !meanwhile.is_empty() {
                write(cx, meanwhile);
                text += meanwhile;
            }
            std::fs::write(folder.path().join("go"), "").unwrap();
            let began = Instant::now();
            while is_asking(cx) && !cx.did_prompt_for_new_path() {
                assert!(began.elapsed() < PATIENCE);
                std::thread::sleep(Duration::from_millis(5));
                cx.run_until_parked();
            }
            if answer == "on_computer" {
                cx.simulate_new_path_selection(|_| None);
                cx.run_until_parked();
            }
            let open = cx.read(|cx| workspace.read(cx).parts().count());
            assert_eq!(open > 0, stays, "{answer}");
        }
    }
}
