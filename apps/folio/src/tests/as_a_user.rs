//! Somebody who does everything in no order: writes, selects, gives commands, saves, undoes.
//! `USER_SEEDS=0..20 USER_STEPS=300 cargo test -p folio as_a_user -- --ignored --nocapture`
//! Three of them in one shared folio: `three_as_users` in the place of `as_a_user`.

use super::*;

/// Random enough, and the same for the same seed.
pub(super) struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % sides.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }
}

/// What asks for a file, starts another program or leaves the document. With only the output on the
/// screen nothing can be changed.
fn stays_here(command: Command) -> bool {
    use Command::*;
    !matches!(
        command,
        NewFolio
            | NewDocument
            | NewSheet
            | NewPresentation
            | AddSheet
            | NewFromTemplate
            | OpenTour
            | OpenFile
            | OpenFolder
            | OpenShared
            | OpenFromSynckHub
            | Share
            | Save
            | SaveAs
            | ExportPdf
            | ExportWord
            | ExportWordChanges
            | ExportPowerPoint
            | ExportExcel
            | ExportCsv
            | ReadyToSend
            | MailMerge
            | CloseTab
            | PreviousTab
            | NextTab
            | Back
            | Forward
            | ShowAgent
            | SummariseSelection
            | RewriteSelection
            | OpenImageInDefaultApp
            | InsertPicture
            | ReplacePicture
            | OpenLink
            | Compare
            | CompareFile
            | CompareHead
            | Print
            | CheckForUpdates
            | Quit
            | QuickOpen
            | Undo
            | Redo
            | Present
            | PresentFromStart
            | Rehearse
            | Settings
            | ExpandOutput
    )
}

const TYPED: &[&str] = &[
    "a",
    "word ",
    "The Seller pays. ",
    "é",
    "👩‍👩‍👧",
    "**",
    "`",
    "#",
    "|",
    "{",
    "}",
    "[",
    "\\",
    ":::",
    "- ",
    "#. ",
    "1. ",
    "::: ",
    "{{deal.price}}",
    "[footnote: x]",
    "::: box\n",
    "  ",
    "“",
    "=",
    "日本",
];

const KEYS: &[&str] = &[
    "enter",
    "enter",
    "backspace",
    "delete",
    "tab",
    "shift-tab",
    "left",
    "right",
    "up",
    "down",
    "shift-left",
    "shift-right",
    "shift-down",
    "shift-up",
    "home",
    "end",
    "escape",
    "alt-left",
    "alt-shift-right",
    "cmd-a",
    "cmd-c",
    "cmd-x",
    "cmd-v",
    "cmd-b",
    "cmd-i",
    "alt-backspace",
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Work {
    Text,
    Slides,
    Sheet,
}

impl Work {
    fn file(self) -> &'static str {
        match self {
            Self::Text => "text.fdoc",
            Self::Slides => "slides.fslides",
            Self::Sheet => "numbers.fsheet",
        }
    }
}

pub(super) struct User {
    pub work: Work,
    pub window: AnyWindowHandle,
    pub workspace: Entity<Workspace>,
    pub dice: Dice,
    pub done: Vec<String>,
}

impl User {
    pub fn bytes(&self, cx: &mut TestAppContext) -> Vec<u8> {
        if self.work == Work::Sheet {
            return update(cx, self.window, &self.workspace, |workspace, _, cx| {
                let view = workspace.active_view().unwrap().clone();
                view.update(cx, |view, _| view.book.text(0).unwrap().into_bytes())
            });
        }
        cx.read(|cx| {
            let view = self.workspace.read(cx).tabs.active().unwrap().read(cx);
            view.editor.read(cx).bytes()
        })
    }

    pub fn draw(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        cx.run_until_parked();
        while cx.has_pending_prompt() {
            cx.simulate_prompt_answer(&tr("cancel"));
            cx.run_until_parked();
        }
    }

    /// Back in the text, whatever box is open.
    pub fn to_the_text(&self, cx: &mut TestAppContext) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            if self.work == Work::Sheet {
                // A command can go to a slide.
                if let Some(view) = workspace.active_view().cloned() {
                    view.update(cx, |view, cx| view.focus_view(window, cx));
                }
                return;
            }
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            let focus = editor.focus_handle(cx);
            window.focus(&focus, cx);
        });
    }

    fn take_back(&self, undo: bool, cx: &mut TestAppContext) {
        let action = match (self.work, undo) {
            (Work::Sheet, true) => sheet_view::Command::Undo.action(),
            (Work::Sheet, false) => sheet_view::Command::Redo.action(),
            (_, true) => Command::Undo.action(),
            (_, false) => Command::Redo.action(),
        };
        cx.update_window(self.window, |_, window, cx| {
            window.dispatch_action(action, cx)
        })
        .unwrap();
        cx.run_until_parked();
    }

    /// Clicks or drags somewhere on the slides or the cells.
    fn point(&mut self, cx: &mut TestAppContext) {
        let mut place = || {
            let (x, y) = (self.dice.roll(600), self.dice.roll(420));
            gpui_kit::point(px(300. + x as f32), px(240. + y as f32))
        };
        let (from, to) = (place(), place());
        let is_drag = self.dice.roll(3) == 0;
        self.done.push(format!("point {from:?} {is_drag} {to:?}"));
        let mut mouse = gpui_kit::VisualTestContext::from_window(self.window, cx);
        mouse.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        if is_drag {
            mouse.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        }
        let end = if is_drag { to } else { from };
        mouse.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    }

    pub fn step(&mut self, cx: &mut TestAppContext) {
        // On a slide there is nothing to write in before something is chosen.
        let roll = self.dice.roll(10);
        match if self.work == Work::Slides && self.dice.roll(4) == 0 {
            6
        } else {
            roll
        } {
            0..=2 => {
                let text = *self.dice.pick(TYPED);
                self.done.push(format!("type {text:?}"));
                cx.simulate_input(self.window, text);
            }
            3..=5 => {
                let key = *self.dice.pick(KEYS);
                self.done.push(format!("key {key}"));
                cx.simulate_keystrokes(self.window, key);
            }
            6 if self.work != Work::Text => self.point(cx),
            6 => {
                let (a, b) = (self.dice.0 as usize, self.dice.roll(3));
                let selection =
                    update(cx, self.window, &self.workspace, |workspace, window, cx| {
                        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                        editor.update(cx, |editor, cx| {
                            let text = editor.snapshot().text();
                            let at = |at: usize| text.floor_char_boundary(at % (text.len() + 1));
                            let start = at(a);
                            let end = if b == 0 {
                                start
                            } else {
                                at(start + a / 7 % 60)
                            };
                            let selection = Selection {
                                anchor: start,
                                head: end,
                            };
                            editor.set_selections(vec![selection], window, cx);
                            selection
                        })
                    });
                self.done.push(format!("select {selection:?}"));
            }
            7 | 8 => {
                let action = if self.work == Work::Sheet {
                    use sheet_view::Command::*;
                    let commands = sheet_view::Command::ALL.iter().copied();
                    let commands: Vec<_> = commands
                        .filter(|command| {
                            !matches!(command, InsertPicture | OpenLink | Undo | Redo)
                        })
                        .collect();
                    self.dice.pick(&commands).action()
                } else {
                    let commands = Command::ALL.iter().copied();
                    let commands: Vec<_> =
                        commands.filter(|command| stays_here(*command)).collect();
                    self.dice.pick(&commands).action()
                };
                self.done.push(action.name().into());
                cx.update_window(self.window, |_, window, cx| {
                    window.dispatch_action(action.boxed_clone(), cx);
                })
                .unwrap();
            }
            _ => {
                let undo = self.dice.roll(3) != 0;
                self.done.push(if undo { "undo" } else { "redo" }.into());
                self.take_back(undo, cx);
            }
        }
        self.draw(cx);
        if self.work != Work::Slides && self.dice.roll(3) == 0 {
            self.to_the_text(cx);
            self.draw(cx);
        }
    }
}

pub(super) fn numbers(name: &str, or: Range<u64>) -> Range<u64> {
    let Ok(given) = std::env::var(name) else {
        return or;
    };
    match given.split_once("..") {
        Some((from, to)) => from.parse().unwrap()..to.parse().unwrap(),
        None => 0..given.parse().unwrap(),
    }
}

fn one(cx: &mut TestAppContext, seed: u64, steps: u64) {
    let work = [Work::Text, Work::Slides, Work::Sheet][(seed % 3) as usize];
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Tour.folio");
    super::whole_folio::write_tour(&path);
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let mut user = User {
        work,
        window,
        workspace,
        dice: Dice(seed),
        done: Vec::new(),
    };
    let back = |user: &User, cx: &mut TestAppContext| {
        update(cx, window, &user.workspace, |workspace, window, cx| {
            workspace.show_part(&path, work.file(), window, cx)
        });
        user.draw(cx);
        user.to_the_text(cx);
    };
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        back(&user, cx);
        let first = user.bytes(cx);
        for step in 0..steps {
            user.step(cx);
            // Who writes on a slide goes on there.
            let is_there = work == Work::Slides
                && cx.read(|cx| {
                    let view = user.workspace.read(cx).tabs.active();
                    let file =
                        view.and_then(|view| view.read(cx).location.as_ref()?.document_file());
                    file.as_deref() == Some(work.file())
                });
            if !is_there {
                back(&user, cx);
            }
            if step % 50 == 49 {
                user.done.push("save".into());
                cx.dispatch_action(window, commands::Save);
                user.draw(cx);
                back(&user, cx);
                let (saved, there) = (folio_entry(&path, work.file()), user.bytes(cx));
                assert!(
                    saved == there,
                    "what is saved is not what is there\n--- saved\n{}\n--- there\n{}",
                    String::from_utf8_lossy(&saved),
                    String::from_utf8_lossy(&there)
                );
            }
        }
        // Everything can be taken back, and done again.
        let last = user.bytes(cx);
        back(&user, cx);
        for (undo, wanted) in [(true, &first), (false, &last)] {
            let mut count = 0;
            let mut same = 0;
            while user.bytes(cx) != *wanted && same < 5 {
                let before = user.bytes(cx);
                user.take_back(undo, cx);
                count += 1;
                let now = user.bytes(cx);
                same = if now == before { same + 1 } else { 0 };
            }
            println!("undo {undo}: {count} times");
            let now = user.bytes(cx);
            let now = String::from_utf8_lossy(&now);
            let wanted = String::from_utf8_lossy(wanted);
            let differs = now
                .lines()
                .zip(wanted.lines())
                .find(|(now, wanted)| now != wanted);
            assert!(
                now == wanted,
                "undo {undo}: {} {} {differs:?}",
                now.len(),
                wanted.len()
            );
        }
    }));
    if caught.is_err() {
        let last = user.done.len().saturating_sub(12);
        println!(
            "SEED {seed} {} step {}: {:?}",
            work.file(),
            user.done.len(),
            &user.done[last..]
        );
        std::process::exit(1);
    }
    println!(
        "seed {seed} {} fine, {} bytes",
        work.file(),
        user.bytes(cx).len()
    );
}

#[ignore = "somebody who works for a long time"]
#[gpui_kit::test]
fn as_a_user(cx: &mut TestAppContext) {
    let steps = numbers("USER_STEPS", 0..200).end;
    for seed in numbers("USER_SEEDS", 0..3) {
        // `USER_WORK=1` for only slides, 2 for only sheets.
        let only = std::env::var("USER_WORK")
            .ok()
            .and_then(|work| work.parse().ok());
        if only.is_some_and(|work: u64| work != seed % 3) {
            continue;
        }
        one(cx, seed, steps);
    }
}
