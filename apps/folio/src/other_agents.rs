//! Folio for the agents outside the app: its command in the terminal, and its
//! tools in Claude Code and Codex.
use std::{
    env, io,
    path::{Path, PathBuf},
};

use fluent_bundle::FluentArgs;
use gpui_kit::{component::Disableable as _, prelude::*, *};
use shell::{
    agent::{Assistant, Provider},
    metrics,
    settings_view::{Group, Row, group, named},
    widgets::{ButtonLabel as _, button},
};

use crate::{
    l10n::{tr, tr_args},
    palette::Palette,
    preferences::Settings,
    workspace::Workspace,
};

/// The name of the command, and that of the tools in the programs.
const NAME: &str = "folio";

#[derive(Default)]
pub(crate) struct OtherAgents {
    /// The command inside the app. None where there is none, as in a build that
    /// is not installed, and in tests and pictures.
    command: Option<PathBuf>,
    /// What was found last. None until somebody has looked.
    places: Option<Vec<Place>>,
    working: bool,
    problem: Option<SharedString>,
}

impl Global for OtherAgents {}

/// Somewhere that Folio can be, and whether it is there.
struct Place {
    name: &'static str,
    ready: bool,
}

/// Why something was not set up.
#[derive(Debug)]
enum Failure {
    /// The person did not give the password, which only a Mac asks for.
    #[cfg(target_os = "macos")]
    Cancelled,
    /// Another command or other tools have the name.
    Taken,
    /// The system runs a copy of the app that will be gone.
    NotInstalled,
    Failed(String),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl OtherAgents {
    /// Without this nothing on the computer is looked at or changed.
    pub(crate) fn go_live(cx: &mut App) {
        cx.default_global::<Self>().command = command_of_app();
    }

    /// What a picture shows.
    #[cfg(debug_assertions)]
    pub(crate) fn stage(cx: &mut App) {
        let this = cx.default_global::<Self>();
        this.command = Some(PathBuf::new());
        this.places = Some(vec![
            Place {
                name: TERMINAL,
                ready: true,
            },
            Place {
                name: program_name(Provider::Claude),
                ready: false,
            },
        ]);
    }

    /// See again what is there, while the settings are open.
    pub(crate) fn look(returning: bool, cx: &mut App) {
        let Some(this) = cx.try_global::<Self>() else {
            return;
        };
        if this.places.is_none() || returning {
            Self::work(None, cx);
        }
    }

    /// Set everything up or take it away, and then look at what is there.
    fn work(change: Option<Change>, cx: &mut App) {
        let this = cx.global::<Self>();
        let Some(command) = this.command.clone().filter(|_| !this.working) else {
            return;
        };
        let this = cx.global_mut::<Self>();
        this.working = true;
        if change.is_some() {
            this.problem = None;
        }
        let prompt = tr("other-agents-password");
        let work = cx.background_spawn(async move {
            let programs: Vec<_> = Provider::ALL
                .into_iter()
                .filter_map(Assistant::find)
                .collect();
            let problems = match change {
                Some(change) => change.make(&command, &programs, &prompt),
                None => Vec::new(),
            };
            (places(&command, &programs), problems)
        });
        cx.spawn(async move |cx| {
            let (places, problems) = work.await;
            cx.update_global(|this: &mut Self, _| {
                this.working = false;
                this.places = Some(places);
                if change.is_some() {
                    let said = problems
                        .into_iter()
                        .filter_map(|(place, failure)| said(place, failure));
                    let said = said.collect::<Vec<_>>().join(" ");
                    this.problem = (!said.is_empty()).then(|| said.into());
                }
            });
        })
        .detach();
    }
}

/// The row of the settings. None where the app has no command to offer.
pub(crate) fn settings(p: Palette, cx: &Context<Workspace>) -> Option<Group<Settings>> {
    let this = cx.try_global::<OtherAgents>()?;
    this.command.as_ref()?;
    let places = this.places.as_deref().unwrap_or_default();
    let names = |ready: bool| {
        let names = places.iter().filter(|place| place.ready == ready);
        names.map(|place| place.name).collect::<Vec<_>>().join(", ")
    };
    let (ready, missing) = (names(true), names(false));
    let mut args = FluentArgs::new();
    args.set("ready", ready.as_str());
    args.set("missing", missing.as_str());
    let about = match &this.problem {
        Some(problem) => problem.clone(),
        None if ready.is_empty() => tr("other-agents-about"),
        None if missing.is_empty() => tr_args("other-agents-ready", &args),
        None => tr_args("other-agents-partly", &args),
    };
    let change = if missing.is_empty() && !ready.is_empty() {
        Change::Remove
    } else {
        Change::SetUp
    };
    let label = match change {
        Change::SetUp => tr("other-agents-set-up"),
        Change::Remove => tr("other-agents-remove"),
    };
    let control = button("other-agents", p, cx)
        .border(metrics::SEPARATOR)
        .border_color(p.border)
        .disabled(this.working || this.places.is_none())
        .label_text(label, cx)
        .on_click(move |_, _, cx| OtherAgents::work(Some(change), cx));
    let name = named("other-agents", tr("other-agents-name"), about);
    let row = Row::new(name, control).words("folio cli mcp terminal Claude Code Codex");
    Some(group(tr("other-agents"), [row]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    SetUp,
    Remove,
}

impl Change {
    /// What does not work for one place does not keep it from the others.
    fn make(
        self,
        command: &Path,
        programs: &[Assistant],
        prompt: &str,
    ) -> Vec<(&'static str, Failure)> {
        // macOS runs a downloaded app that was not moved from a folder of its own.
        if self == Self::SetUp
            && command
                .components()
                .any(|c| c.as_os_str() == "AppTranslocation")
        {
            return vec![(TERMINAL, Failure::NotInstalled)];
        }
        let tools = programs.iter().map(|program| {
            let done = match self {
                Self::SetUp => add_tools(program, command),
                Self::Remove => remove_tools(program),
            };
            (program_name(program.provider), done)
        });
        let mut done: Vec<_> = tools.collect();
        let terminal = match self {
            Self::SetUp => terminal::add(command, prompt),
            Self::Remove => terminal::remove(command, prompt),
        };
        done.push((TERMINAL, terminal));
        let failed = done.into_iter();
        failed
            .filter_map(|(place, done)| Some((place, done.err()?)))
            .collect()
    }
}

fn said(place: &str, failure: Failure) -> Option<String> {
    let mut args = FluentArgs::new();
    args.set("place", place);
    let key = match failure {
        #[cfg(target_os = "macos")]
        Failure::Cancelled => return None,
        Failure::Taken => "other-agents-taken",
        Failure::NotInstalled => "other-agents-move",
        Failure::Failed(detail) => {
            args.set("detail", detail.trim().to_owned());
            "other-agents-failed"
        }
    };
    Some(tr_args(key, &args).into())
}

const TERMINAL: &str = "Terminal";

fn program_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::ChatGpt => "Codex",
    }
}

fn command_of_app() -> Option<PathBuf> {
    let app = env::current_exe().ok()?;
    let folder = app.parent()?;
    let command = if cfg!(target_os = "windows") {
        folder.join("bin").join("folio.exe")
    } else {
        folder.parent()?.join("Helpers").join(NAME)
    };
    command.is_file().then_some(command)
}

fn places(command: &Path, programs: &[Assistant]) -> Vec<Place> {
    let terminal = Place {
        name: TERMINAL,
        ready: terminal::has(command),
    };
    let programs = programs.iter().map(|program| Place {
        name: program_name(program.provider),
        ready: registered(program)
            .ok()
            .flatten()
            .is_some_and(|found| Path::new(&found) == command),
    });
    std::iter::once(terminal).chain(programs).collect()
}

/// What the program starts for the tools with Folio's name, if it has any.
fn registered(program: &Assistant) -> io::Result<Option<String>> {
    let mut asked = program.command()?;
    asked.args(["mcp", "get", NAME]);
    if program.provider == Provider::ChatGpt {
        asked.arg("--json");
    }
    let answer = asked.output()?;
    let text = String::from_utf8_lossy(&answer.stdout);
    Ok(answer
        .status
        .success()
        .then(|| started(program.provider, &text)))
}

/// The command in the answer of a program. Empty for tools at an address.
fn started(provider: Provider, answer: &str) -> String {
    match provider {
        Provider::Claude => answer
            .lines()
            .find_map(|line| line.trim().strip_prefix("Command: "))
            .unwrap_or_default()
            .to_owned(),
        Provider::ChatGpt => serde_json::from_str::<serde_json::Value>(answer)
            .ok()
            .and_then(|answer| Some(answer["transport"]["command"].as_str()?.to_owned()))
            .unwrap_or_default(),
    }
}

/// Whether a command is Folio's, also one of an app that was elsewhere.
fn is_folio(command: &Path) -> bool {
    let app = command.parent().and_then(Path::file_name);
    let name = command.file_stem();
    name.is_some_and(|name| name == "folio-cli")
        || name.is_some_and(|name| name == NAME)
            && app.is_some_and(|app| app == "Helpers" || app == "bin")
}

fn add_tools(program: &Assistant, command: &Path) -> Result<(), Failure> {
    match registered(program)? {
        Some(found) if Path::new(&found) == command => return Ok(()),
        Some(found) if is_folio(Path::new(&found)) => remove_tools(program)?,
        Some(_) => return Err(Failure::Taken),
        None => {}
    }
    let mut add = program.command()?;
    add.args(["mcp", "add"]);
    if program.provider == Provider::Claude {
        // For every folder, not only the one it runs in.
        add.args(["--scope", "user"]);
    }
    run(add.args([NAME, "--"]).arg(command).arg("mcp"))
}

fn remove_tools(program: &Assistant) -> Result<(), Failure> {
    match registered(program)? {
        Some(found) if is_folio(Path::new(&found)) => {}
        _ => return Ok(()),
    }
    let mut remove = program.command()?;
    remove.args(["mcp", "remove"]);
    if program.provider == Provider::Claude {
        remove.args(["--scope", "user"]);
    }
    run(remove.arg(NAME))
}

fn run(command: &mut std::process::Command) -> Result<(), Failure> {
    let done = command.output()?;
    if done.status.success() {
        return Ok(());
    }
    let said = if done.stderr.is_empty() {
        done.stdout
    } else {
        done.stderr
    };
    Err(Failure::Failed(String::from_utf8_lossy(&said).into_owned()))
}

/// A link to the command in a folder where the terminal looks.
#[cfg(target_os = "macos")]
mod terminal {
    use std::{fs, os::unix::fs::symlink, process::Command};

    use super::*;

    /// Where every terminal of a Mac looks.
    const LINK: &str = "/usr/local/bin/folio";

    /// The second is where `script/shared install-macos` puts it.
    fn links() -> impl Iterator<Item = PathBuf> {
        let own = env::home_dir().map(|home| home.join(".local/bin").join(NAME));
        std::iter::once(PathBuf::from(LINK)).chain(own)
    }

    pub(super) fn has(command: &Path) -> bool {
        links().any(|link| fs::read_link(link).is_ok_and(|found| found == command))
    }

    pub(super) fn add(command: &Path, prompt: &str) -> Result<(), Failure> {
        if has(command) {
            return Ok(());
        }
        let link = Path::new(LINK);
        if fs::symlink_metadata(link).is_ok() && !is_link_to_folio(link) {
            return Err(Failure::Taken);
        }
        match fs::remove_file(link).or_else(missing) {
            Ok(()) if symlink(command, link).is_ok() => Ok(()),
            _ => as_administrator(
                "mkdir -p /usr/local/bin && ln -sf \" & quoted form of item 2 of argv & \" /usr/local/bin/folio",
                prompt,
                command,
            ),
        }
    }

    pub(super) fn remove(command: &Path, prompt: &str) -> Result<(), Failure> {
        for link in links().filter(|link| is_link_to_folio(link)) {
            if fs::remove_file(&link).is_ok() {
                continue;
            }
            if link != Path::new(LINK) {
                return Err(Failure::Failed(link.display().to_string()));
            }
            as_administrator("rm -f /usr/local/bin/folio", prompt, command)?;
        }
        Ok(())
    }

    fn is_link_to_folio(link: &Path) -> bool {
        fs::read_link(link).is_ok_and(|found| is_folio(&found))
    }

    fn missing(error: io::Error) -> io::Result<()> {
        match error.kind() {
            io::ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        }
    }

    /// The system asks for the password, and Folio never sees it.
    fn as_administrator(script: &str, prompt: &str, command: &Path) -> Result<(), Failure> {
        let script = format!(
            "do shell script \"{script}\" with prompt (item 1 of argv) with administrator privileges"
        );
        let done = run(Command::new("/usr/bin/osascript")
            .args(["-e", "on run argv", "-e", &script, "-e", "end run", "--"])
            .arg(prompt)
            .arg(command));
        match done {
            // What AppleScript says when somebody chooses Cancel.
            Err(Failure::Failed(said)) if said.contains("(-128)") => Err(Failure::Cancelled),
            done => done,
        }
    }
}

/// The folder of the command among those of the user's own `Path`.
#[cfg(target_os = "windows")]
mod terminal {
    use windows_registry::{CURRENT_USER, Key};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };

    use super::*;

    pub(super) fn has(command: &Path) -> bool {
        let folder = folder(command);
        let path = environment().and_then(|key| path(&key));
        path.is_ok_and(|path| path.split(';').any(|one| is(one, &folder)))
    }

    pub(super) fn add(command: &Path, _: &str) -> Result<(), Failure> {
        change(command, true)
    }

    pub(super) fn remove(command: &Path, _: &str) -> Result<(), Failure> {
        change(command, false)
    }

    fn change(command: &Path, add: bool) -> Result<(), Failure> {
        if has(command) == add {
            return Ok(());
        }
        let folder = folder(command);
        let key = environment()?;
        let path = path(&key)?;
        let others = path.split(';').filter(|one| !one.is_empty());
        let mut folders: Vec<_> = others.filter(|one| !is(one, &folder)).collect();
        if add {
            folders.push(&folder);
        }
        // Folders there can be written as `%USERPROFILE%\bin`.
        key.set_expand_string("Path", folders.join(";"))
            .map_err(io::Error::from)?;
        tell_the_system();
        Ok(())
    }

    fn environment() -> io::Result<Key> {
        Ok(CURRENT_USER.create("Environment")?)
    }

    /// Only a `Path` that is not there counts as empty. One that cannot be read
    /// must not be written again without what it had.
    fn path(key: &Key) -> io::Result<String> {
        match key.get_string("Path").map_err(io::Error::from) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            path => path,
        }
    }

    fn folder(command: &Path) -> String {
        let folder = command.parent().unwrap_or(command);
        folder.to_string_lossy().into_owned()
    }

    fn is(one: &str, folder: &str) -> bool {
        one.trim_end_matches('\\').eq_ignore_ascii_case(folder)
    }

    /// So that a terminal opened from now on has it.
    fn tell_the_system() {
        let changed: Vec<u16> = "Environment\0".encode_utf16().collect();
        // SAFETY: the text ends with a zero and outlives the call, which waits
        // at most a second for each window.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                changed.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                1000,
                std::ptr::null_mut(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Provider, is_folio, started};

    #[test]
    fn only_tools_and_commands_of_folio_are_replaced() {
        let claude = "folio:\n  Scope: User config\n  Type: stdio\n  Command: /Applications/My Folio.app/Contents/Helpers/folio\n  Args: mcp\n";
        let codex =
            r#"{"name":"folio","transport":{"type":"stdio","command":"/opt/folio","args":[]}}"#;
        let address = r#"{"name":"folio","transport":{"type":"streamable_http","url":"https://folio.example"}}"#;
        let own = started(Provider::Claude, claude);
        assert_eq!(own, "/Applications/My Folio.app/Contents/Helpers/folio");
        assert!(is_folio(Path::new(&own)));
        for other in [codex, address] {
            assert!(!is_folio(Path::new(&started(Provider::ChatGpt, other))));
        }
        assert!(is_folio(Path::new("/src/folio/target/debug/folio-cli")));
    }
}
