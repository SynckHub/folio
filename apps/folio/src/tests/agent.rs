use super::*;
use crate::{agent_ui::Given, documents::DocumentView};
#[cfg(unix)]
use folio_format::{Currency, FieldType, FieldValue};
use gpui_kit::App;
use shell::agent::{
    Account, Assistant, Assistants, ChatWorkspace as _, Connected, Entry, Problem, Provider, Talk,
};
#[cfg(unix)]
use shell::agent::{Model, StepState};

#[gpui_kit::test]
fn agent_panel_opens_ready_to_write(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Agreement.folio", b"# Agreement\n");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.run(Command::ShowAgent, window, cx);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("agent-disconnected").is_some());
        assert!(window.try_find("agent-model").is_none());
    })
    .unwrap();
    click(cx, window, "panel-agent");
    open_document(cx, window, &workspace, &path);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-shift-j"
    } else {
        "ctrl-shift-j"
    };
    // Nobody waits for a program to answer before writing.
    cx.simulate_keystrokes(window, shortcut);
    cx.simulate_input(window, "Shorter");
    active(cx, &workspace, |_, cx| {
        assert_eq!(
            talk(&workspace, cx).composer.read(cx).value().as_ref(),
            "Shorter"
        );
    });
    let send_is_off = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("agent-send").disabled()
        })
        .unwrap()
    };
    assert_ne!(send_is_off(cx), Some(true));
    // With nobody to ask, the panel leads to where they are connected.
    cx.update(|cx| {
        let assistants = cx.global_mut::<Assistants>();
        assistants.set(Provider::Claude, Err(Problem::SignedOut));
        assistants.set(Provider::ChatGpt, Err(Problem::NotInstalled));
    });
    cx.run_until_parked();
    assert_eq!(send_is_off(cx), Some(true));
    click(cx, window, "agent-set-up");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("assistant-copy", 0_usize)).is_some());
        assert!(window.try_find(("assistant-install", 1_usize)).is_some());
    })
    .unwrap();
    cx.simulate_keystrokes(window, "escape");
    click(cx, window, "panel-agent");
    cx.read(|cx| assert!(!workspace.read(cx).panel_visible(Panel::Agent, cx)));
}

const SOURCE: &str = "# Draft\n\n#. Café uses New York law.\n#. Keep this line.\n";

/// Put `program` in Claude's place, the only assistant there is.
pub(super) fn connect_fake(program: impl Into<PathBuf>, cx: &mut App) {
    let assistant = Assistant {
        provider: Provider::Claude,
        program: program.into(),
        tools: "folio".into(),
    };
    let connected = Connected {
        assistant,
        account: Account::default(),
        models: Vec::new(),
    };
    let assistants = cx.global_mut::<Assistants>();
    assistants.set(Provider::Claude, Ok(connected));
    assistants.set(Provider::ChatGpt, Err(Problem::NotInstalled));
}

fn seed_proposals(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let tab = workspace.tabs.active().unwrap().clone();
    tab.update(cx, |view, cx| {
        connect_fake("", cx);
        let editor = view.editor.read(cx);
        let sent = view.suggestions.working_copy(editor);
        let mut new = sent.clone();
        new.text = new
            .text
            .replace("New York", "English")
            .replace("Keep this line", "London courts");
        view.show_agent_copy(&mut Given::new(editor, sent), new, window, cx);
        view.editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection { anchor: 2, head: 7 }], window, cx);
        });
    });
    workspace.run(Command::ShowAgent, window, cx);
}

#[gpui_kit::test]
fn agent_decisions_preserve_bytes_and_selection_through_undo_redo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let selection = Selection { anchor: 2, head: 7 };
    for (index, label, all, accept) in [
        (0, "review-accept", false, true),
        (1, "review-reject", false, false),
        (2, "accept-all-changes", true, true),
        (3, "reject-all-changes", true, false),
    ] {
        let path = fixture(
            dir.path(),
            &format!("Draft {index}.folio"),
            SOURCE.as_bytes(),
        );
        open_document(cx, window, &workspace, &path);
        update(cx, window, &workspace, seed_proposals);
        let expected = if accept {
            let text = SOURCE.replace("New York", "English");
            if all {
                text.replace("Keep this line", "London courts")
            } else {
                text
            }
        } else {
            SOURCE.to_owned()
        };
        let decided = if all { vec![] } else { vec![1] };
        let check = |cx: &mut TestAppContext, text: &str, pending: &[usize]| {
            cx.read(|cx| {
                let view = workspace.read(cx).tabs.active().unwrap().read(cx);
                let editor = view.editor.read(cx);
                assert_eq!(editor.bytes(), text.as_bytes());
                assert_eq!(editor.selections(), [selection]);
                assert_eq!(
                    view.suggestions
                        .pending()
                        .map(|(index, _)| index)
                        .collect::<Vec<_>>(),
                    pending,
                );
                assert_eq!(view.suggestions.marks(editor).len(), pending.len());
            });
        };
        check(cx, SOURCE, &[0, 1]);
        click(cx, window, (label, if all { usize::MAX } else { 0 }));
        check(cx, &expected, &decided);
        cx.dispatch_action(window, commands::Undo);
        check(cx, SOURCE, &[0, 1]);
        cx.dispatch_action(window, commands::Redo);
        check(cx, &expected, &decided);
    }
}

#[gpui_kit::test]
fn agent_edits_move_with_source_and_refuse_changed_targets(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    update(cx, window, &workspace, seed_proposals);
    let original = format!("Working copy\n{}", SOURCE);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .clone()
            .update(cx, |editor, cx| {
                editor.replace_source_range(0..0, "Working copy\n", window, cx);
            });
    });
    let text = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .editor
                .read(cx)
                .bytes()
        })
    };
    assert_eq!(text(cx), original.as_bytes());
    click(cx, window, ("review-accept", 0_usize));
    assert_eq!(text(cx), original.replace("New York", "English").as_bytes());
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(text(cx), original.as_bytes());
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .clone()
            .update(cx, |editor, cx| {
                let at = editor.snapshot().text().find("New York").unwrap();
                editor.replace_source_range(at..at + 8, "Dutch", window, cx);
            });
    });
    cx.simulate_window_resize(window, size(px(1000.), px(490.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(("review-accept", 0_usize)).disabled(),
            Some(true)
        );
        assert_eq!(
            window.find(("accept-all-changes", usize::MAX)).disabled(),
            Some(true)
        );
        // In sight, though the suggestions need scrolling.
        assert!(window.find(("accept-all-changes", usize::MAX)).visible());
        assert!(!window.find(("review-accept", 1_usize)).visible());
    })
    .unwrap();
    let expected = original
        .replace("New York", "Dutch")
        .replace("Keep this line", "London courts");
    active(cx, &workspace, |_, cx| {
        talk(&workspace, cx).scroll.scroll_to_bottom();
    });
    click(cx, window, ("review-accept", 1_usize));
    assert_eq!(text(cx), expected.as_bytes());
    click(cx, window, ("review-reject", 0_usize));
    assert_eq!(text(cx), expected.as_bytes());
}

#[gpui_kit::test]
fn agent_composer_sends_on_enter_and_can_remove_its_context(cx: &mut TestAppContext) {
    let template = include_str!("../../../../templates/Share Purchase Agreement/text.fdoc");
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Agreement.folio", template.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let composer = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.run(Command::ShowAgent, window, cx);
        workspace
            .tabs
            .active()
            .unwrap()
            .clone()
            .update(cx, |view, cx| {
                connect_fake("", cx);
                view.editor.update(cx, |editor, cx| {
                    let source = editor.snapshot().text();
                    let at = source.find("This agreement and any dispute").unwrap();
                    editor.set_selections(vec![Selection::caret(at)], window, cx);
                });
                let clause = view.agent_context(cx).unwrap();
                assert_eq!(clause.label.as_ref(), "Paragraph 6.2");
                assert!(clause.text.contains("This agreement and any dispute"));
                view.editor.update(cx, |editor, cx| {
                    editor.set_selections(vec![Selection { anchor: 3, head: 6 }], window, cx);
                });
                assert_eq!(view.agent_context(cx).unwrap().label, tr("agent-selection"));
            });
        workspace.talk().read(cx).composer.clone()
    });
    click(cx, window, "agent-remove-context");
    cx.update_window(window, |_, window, cx| {
        composer.focus_handle(cx).focus(window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_input(window, "Make the governing law clause English law");
    cx.simulate_keystrokes(window, "shift-enter");
    cx.simulate_input(window, "and add a jurisdiction clause");
    cx.read(|cx| {
        assert_eq!(
            composer.read(cx).value().as_ref(),
            "Make the governing law clause English law\nand add a jurisdiction clause",
        )
    });
    let label = |cx: &mut TestAppContext| {
        cx.read(|cx| match &talk(&workspace, cx).conversation.entries[0] {
            Entry::User { context, .. } => context.as_ref().map(|c| c.label.clone()),
            _ => panic!("no request"),
        })
    };
    cx.simulate_keystrokes(window, "enter");
    assert_eq!(label(cx), None);
    cx.read(|cx| assert!(composer.read(cx).value().is_empty()));
}

/// An assistant that runs `script` in the folder with the document's copy.
#[cfg(unix)]
fn open_script(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    folder: &Path,
    script: &str,
) {
    use std::os::unix::fs::PermissionsExt as _;
    let program = folder.join("assistant");
    fs::write(&program, format!("#!/bin/sh\nread -r request\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    update(cx, window, workspace, |workspace, window, cx| {
        connect_fake(program, cx);
        workspace.run(Command::ShowAgent, window, cx);
    });
}

fn ask(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    request: &str,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let composer = workspace.talk().read(cx).composer.clone();
        composer.update(cx, |input, cx| input.set_value(request, window, cx));
        workspace.ask_agent(window, cx);
    });
}

/// The conversation on the screen.
fn talk<'a>(workspace: &Entity<Workspace>, cx: &'a App) -> &'a Talk {
    workspace.read(cx).talk().read(cx)
}

fn active<T>(
    cx: &mut TestAppContext,
    workspace: &Entity<Workspace>,
    read: impl FnOnce(&DocumentView, &App) -> T,
) -> T {
    cx.read(|cx| read(workspace.read(cx).tabs.active().unwrap().read(cx), cx))
}

/// Wait for a real program, which the test clock knows nothing about.
fn wait_until(
    cx: &mut TestAppContext,
    workspace: &Entity<Workspace>,
    seconds: u64,
    done: impl Fn(&shell::agent::Conversation) -> bool,
) {
    let start = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        if cx.read(|cx| done(&talk(workspace, cx).conversation)) {
            return;
        }
        assert!(start.elapsed().as_secs() < seconds, "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(unix)]
const DONE: &str = r#"echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Done."}}}'
echo '{"type":"result","is_error":false}'"#;

/// The messages around an edit that `change` makes.
#[cfg(unix)]
fn edit_step(id: &str, change: &str) -> String {
    format!(
        r#"echo '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"mcp__document__edit","input":{{"old_text":"","new_text":"Two words"}}}}]}}}}'
{change}
echo '{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}"}}]}}}}'
"#
    )
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_works_on_a_copy_while_the_user_goes_on_writing(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let gate = dir.path().join("go");
    let script = format!(
        "{}sed 's/New York/English/; s/Keep this/Keep that/' document.txt > new && mv new document.txt\n{DONE}",
        wait_at(&gate),
    );
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "English law");
    let type_over = |cx: &mut TestAppContext, old: &str, new: &str| {
        let (old, new) = (old.to_owned(), new.to_owned());
        update(cx, window, &workspace, move |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let at = editor.snapshot().text().find(&old).unwrap();
                editor.replace_source_range(at..at + old.len(), &new, window, cx);
            });
        });
    };
    type_over(cx, "Draft", "A longer title");
    type_over(cx, "Keep this", "Drop this");
    fs::write(&gate, "").unwrap();
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    let written = SOURCE
        .replace("Draft", "A longer title")
        .replace("Keep this", "Drop this");
    active(cx, &workspace, |view, cx| {
        let editor = view.editor.read(cx);
        assert_eq!(editor.bytes(), written.as_bytes());
        let conversation = &talk(&workspace, cx).conversation;
        assert!(matches!(
            conversation.entries.as_slice(),
            [Entry::User { .. }, Entry::Reply(_), Entry::Activity(_)]
        ));
        let valid = view
            .suggestions
            .pending()
            .map(|(_, item)| item.resolve(editor).is_some())
            .collect::<Vec<_>>();
        assert_eq!(valid, [true, false]);
    });
    click(cx, window, ("review-accept", 0_usize));
    let accepted = written.replace("New York", "English");
    active(cx, &workspace, |view, cx| {
        assert_eq!(view.editor.read(cx).bytes(), accepted.as_bytes());
    });
    cx.dispatch_action(window, commands::Undo);
    active(cx, &workspace, |view, cx| {
        assert_eq!(view.editor.read(cx).bytes(), written.as_bytes());
    });
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_builds_on_its_open_suggestions(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let edit =
        |change: &str| format!("sed '{change}' document.txt > new && mv new document.txt\n{DONE}");
    let after = |cx: &mut TestAppContext| {
        active(cx, &workspace, |view, _| {
            let items = view.suggestions.pending();
            items
                .map(|(_, item)| item.after.to_string())
                .collect::<Vec<_>>()
        })
    };
    let program = |script: String| {
        fs::write(
            dir.path().join("assistant"),
            format!("#!/bin/sh\nread -r request\n{script}\n"),
        )
        .unwrap();
    };
    open_script(
        cx,
        window,
        &workspace,
        dir.path(),
        &edit("s/New York/English/"),
    );
    ask(cx, window, &workspace, "English law");
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    assert_eq!(after(cx), ["English"]);
    // A question leaves the suggestion open.
    program(DONE.to_owned());
    ask(cx, window, &workspace, "Why?");
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    assert_eq!(after(cx), ["English"]);
    program(edit("s/English law/Dutch law/"));
    ask(cx, window, &workspace, "Dutch, then");
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    assert_eq!(after(cx), ["Dutch"]);
    program(edit("s/Dutch/New York/"));
    ask(cx, window, &workspace, "As it was");
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    assert!(after(cx).is_empty());
    active(cx, &workspace, |view, cx| {
        assert_eq!(view.editor.read(cx).bytes(), SOURCE.as_bytes());
    });
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_suggests_page_settings_and_field_values(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    update(cx, window, &workspace, |workspace, _, cx| {
        let tab = workspace.tabs.active().unwrap().clone();
        tab.update(cx, |view, cx| {
            let price = FieldType::Money(Currency::new("GBP").unwrap());
            let price = FieldValue::from_input(price, "100").unwrap();
            assert!(view.commit_fields([("deal.price".to_owned(), price)], cx));
        });
    });
    // What the tool writes, and a change of the text.
    let given = dir.path().join("given.json");
    let script = |change: &str| {
        format!(
            "cp fields '{}'\n{}{DONE}",
            given.display(),
            edit_step("t1", change)
        )
    };
    let fields = r#"{"deal.price": {"type": "money", "currency": "GBP", "value": "250.00"}, "line_numbers": "written", "paper": "letter", "deal.buyer": "Alder", "title": "Sale"}"#;
    let change = format!(
        "echo '{fields}' > fields; sed 's/New York/English/' document.txt > new && mv new document.txt"
    );
    open_script(cx, window, &workspace, dir.path(), &script(&change));
    ask(cx, window, &workspace, "Number the lines, on Letter paper");
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    let open = |cx: &mut TestAppContext| {
        active(cx, &workspace, |view, cx| {
            let items = view.suggestions.open(view.editor.read(cx));
            items
                .map(|(_, item)| format!("{}: {} > {}", item.title, item.before, item.after))
                .collect::<Vec<_>>()
        })
    };
    let values = |cx: &mut TestAppContext| {
        active(cx, &workspace, |view, cx| {
            let fields = view.field_values(cx);
            ["deal.price", "line_numbers", "paper"]
                .map(|name| fields.value(name).unwrap_or_default().to_owned())
        })
    };
    let law = "Paragraph 1: New York > English";
    let [price, lines, paper] = [
        "deal.price: £100.00 > £250.00",
        "Lines: No numbers > As written",
        "Paper: A4 > Letter",
    ];
    assert_eq!(open(cx), [law, lines, paper, price]);
    assert_eq!(values(cx), ["£100.00", "", ""]);
    // What had no value has it already.
    active(cx, &workspace, |view, cx| {
        let fields = view.field_values(cx);
        assert_eq!(fields.value("deal.buyer"), Some("Alder"));
        assert_eq!(fields.value("title"), Some("Sale"));
    });

    // One at a time, each a step to undo.
    let decide = |cx: &mut TestAppContext, id: Option<usize>, accept: bool| {
        update(cx, window, &workspace, |workspace, window, cx| {
            let tab = workspace.tabs.active().unwrap().clone();
            tab.update(cx, |view, cx| view.decide_agent(id, accept, window, cx));
        });
        cx.run_until_parked();
    };
    decide(cx, Some(1), true);
    assert_eq!(values(cx), ["£100.00", "written", ""]);
    assert_eq!(open(cx), [law, paper, price]);
    decide(cx, Some(2), false);
    assert_eq!(values(cx), ["£100.00", "written", ""]);
    assert_eq!(open(cx), [law, price]);
    cx.dispatch_action(window, commands::Undo);
    cx.run_until_parked();
    assert_eq!(open(cx), [law, paper, price]);
    cx.dispatch_action(window, commands::Undo);
    cx.run_until_parked();
    assert_eq!(values(cx), ["£100.00", "", ""]);
    assert_eq!(open(cx), [law, lines, paper, price]);
    cx.dispatch_action(window, commands::Redo);
    cx.run_until_parked();
    assert_eq!(values(cx), ["£100.00", "written", ""]);
    assert_eq!(open(cx), [law, paper, price]);

    // The next request builds on what is open.
    fs::write(
        dir.path().join("assistant"),
        format!("#!/bin/sh\nread -r request\n{}\n", script("true")),
    )
    .unwrap();
    ask(cx, window, &workspace, "Why?");
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    let sent = folio_format::Fields::from_json(&fs::read(&given).unwrap()).unwrap();
    assert_eq!(sent.value("deal.price"), Some("£250.00"));
    assert_eq!(sent.value("paper"), Some("letter"));
    assert_eq!(open(cx), [law, paper, price]);

    // The rest at once; what the user changed meanwhile is not overwritten.
    decide(cx, None, true);
    assert_eq!(values(cx), ["£250.00", "written", "letter"]);
    assert!(open(cx).is_empty());
    active(cx, &workspace, |view, cx| {
        assert_eq!(
            view.editor.read(cx).bytes(),
            SOURCE.replace("New York", "English").as_bytes()
        );
    });
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_can_fail_stop_and_end(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let last = |cx: &mut TestAppContext| {
        active(cx, &workspace, |_, cx| {
            let conversation = &talk(&workspace, cx).conversation;
            match conversation.entries.last().unwrap() {
                Entry::Error(text) | Entry::Activity(text) => text.to_string(),
                _ => panic!("no outcome"),
            }
        })
    };
    let secret = dir.path().join("secret.txt");
    fs::write(&secret, "SECRET").unwrap();
    for (script, message) in [
        (
            r#"echo '{"type":"result","is_error":true,"result":"Usage limit"}'"#.to_owned(),
            "Usage limit",
        ),
        // Neither a missing copy nor a link to another file is read.
        (format!("rm document.txt\n{DONE}"), "could not be used"),
        (
            format!("ln -sf '{}' document.txt\n{DONE}", secret.display()),
            "could not be used",
        ),
    ] {
        open_script(cx, window, &workspace, dir.path(), &script);
        ask(cx, window, &workspace, "English law");
        wait_until(cx, &workspace, 20, |chat| !chat.working);
        assert!(last(cx).contains(message), "{}", last(cx));
        active(cx, &workspace, |view, _| {
            assert_eq!(view.suggestions.pending().count(), 0);
        });
    }
    let script = r#"echo '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Reading"}}}'
sleep 60"#;
    open_script(cx, window, &workspace, dir.path(), script);
    click(cx, window, "agent-new");
    ask(cx, window, &workspace, "English law");
    wait_until(cx, &workspace, 20, |chat| chat.entries.len() == 2);
    click(cx, window, "agent-stop");
    assert_eq!(last(cx), tr("agent-stopped").as_ref());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("agent-send").is_some());
    })
    .unwrap();
    click(cx, window, "agent-new");
    active(cx, &workspace, |view, cx| {
        assert!(talk(&workspace, cx).conversation.entries.is_empty());
        assert_eq!(view.editor.read(cx).bytes(), SOURCE.as_bytes());
    });
}

#[cfg(unix)]
#[gpui_kit::test]
fn quitting_stops_the_agent_and_removes_its_copy(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let (pids, folder) = (dir.path().join("pids"), dir.path().join("folder"));
    let script = format!(
        "sleep 60 &\necho $$ $! > '{}'\npwd > '{}'\n{}wait",
        pids.display(),
        folder.display(),
        edit_step("1", "true"),
    );
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "English law");
    wait_until(cx, &workspace, 20, |chat| chat.entries.len() == 2);
    let folder = PathBuf::from(fs::read_to_string(folder).unwrap().trim_end());
    assert!(folder.join("document.txt").exists());
    cx.quit();
    assert!(!folder.exists());
    let start = std::time::Instant::now();
    for pid in fs::read_to_string(pids).unwrap().split_whitespace() {
        let runs = || {
            let signal = std::process::Command::new("kill")
                .args(["-0", pid])
                .output();
            signal.unwrap().status.success()
        };
        while runs() {
            assert!(start.elapsed().as_secs() < 5, "{pid} still runs");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_edits_a_plain_file_whatever_view_is_open(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let source = "One *two*\n#. Three";
    let path = fixture(dir.path(), "Notes.txt", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    // The program ends the file with a line ending, which is not a change.
    let script = format!("printf 'One *2*\\n#. Three\\n' > document.txt\n{DONE}");
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "Use figures");
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.run(Command::ExpandOutput, window, cx);
    });
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.run(Command::ShowPlainText, window, cx);
    });
    click(cx, window, ("accept-all-changes", usize::MAX));
    active(cx, &workspace, |view, cx| {
        assert_eq!(
            view.editor.read(cx).bytes(),
            source.replace("two", "2").as_bytes()
        );
    });
}

#[cfg(unix)]
const FOLLOWING: &str = "Price:\n\n| Price {from=Terms} | 12 |\n| Twice | 24 |\n";

/// A folio with a sheet, and a document with a table that has what it has.
#[cfg(unix)]
fn deal(directory: &Path) -> PathBuf {
    let path = dunce::canonicalize(directory).unwrap().join("Deal.folio");
    folio_package::Folio::create(&path, FOLLOWING).unwrap();
    let mut package = sheet_format::Package::open(&path).unwrap();
    package.tabs.push(super::sheets::sheet("Price"));
    package.save(Default::default()).unwrap();
    path
}

/// Calls the tools as the program of a request does. The answers.
#[cfg(unix)]
fn call_tools(folder: &Path, calls: &[(&str, serde_json::Value)]) -> String {
    let request = |(name, arguments): &(&str, serde_json::Value)| {
        let request = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": arguments}});
        format!("{request}\n")
    };
    let input: String = calls.iter().map(request).collect();
    let mut output = Vec::new();
    crate::agent_tools::serve(folder, input.as_bytes(), &mut output).unwrap();
    String::from_utf8(output).unwrap()
}

/// Goes on until something is so. The test clock knows nothing of programs.
#[cfg(unix)]
fn until<T>(cx: &mut TestAppContext, mut found: impl FnMut(&mut TestAppContext) -> Option<T>) -> T {
    let start = std::time::Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(found) = found(cx) {
            return found;
        }
        assert!(start.elapsed().as_secs() < 20, "nothing came");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An assistant that says where its copy is, tells of an edit once `first` is
/// there, and ends once `last` is.
#[cfg(unix)]
fn edits_between(place: &Path, first: &Path, last: &Path) -> String {
    format!(
        "pwd > new && mv new '{}'\n{}{}{}{DONE}",
        place.display(),
        wait_at(first),
        edit_step("1", "true"),
        wait_at(last)
    )
}

#[cfg(unix)]
fn told(entries: &[Entry]) -> Vec<String> {
    let told = entries.iter().filter_map(|entry| match entry {
        Entry::Activity(text) | Entry::Error(text) => Some(text.to_string()),
        _ => None,
    });
    told.collect()
}

/// From a document, the assistant works on the sheets as well: they open behind
/// it, unsaved, with all of the request as one step.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_edits_the_sheets_from_a_document(cx: &mut TestAppContext) {
    use serde_json::json;
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = deal(dir.path());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let [place, first, last] = ["place", "first", "last"].map(|name| dir.path().join(name));
    let script = edits_between(&place, &first, &last);
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "The price is 15 now");
    let folder = until(cx, |_| fs::read_to_string(&place).ok());
    let edit = |change| ("edit", json!({"changes": [change]}));
    let said = call_tools(
        Path::new(folder.trim_end()),
        &[
            ("read", json!({"name": "Terms"})),
            ("query", json!({"sql": "select 1 + 1 as two"})),
            edit(json!({"set": "Terms!B1", "to": "15"})),
            edit(json!({"set": "Terms!A1", "to": "Fee"})),
        ],
    );
    assert!(
        said.contains("=B1*2") && !said.contains("\"isError\":true"),
        "{said}"
    );
    fs::write(&first, "").unwrap();
    fs::write(&last, "").unwrap();
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    let sheet_text = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |workspace, _, cx| {
            let view = workspace.books[0].view.clone();
            view.update(cx, |view, _| view.book.files().unwrap().remove(0).text)
        })
    };
    let sheet = super::sheets::SHEET;
    let new = sheet.replace("12", "15").replace("| Price", "| Fee");
    assert_eq!(sheet_text(cx), new);
    active(cx, &workspace, |view, cx| {
        // The document follows, and nobody has to accept that.
        let text = String::from_utf8(view.editor.read(cx).bytes()).unwrap();
        assert!(text.contains("| Fee {from=Terms} | 15 |"), "{text}");
        assert_eq!(view.suggestions.pending().count(), 0);
        assert_eq!(
            told(&talk(&workspace, cx).conversation.entries),
            ["Changed 2 cells"]
        );
    });
    assert!(super::sheets::is_dirty(cx, &workspace));
    update(cx, window, &workspace, |workspace, window, cx| {
        let order = workspace.tabs.main_order();
        assert!(matches!(order, [TabId::Document(_), TabId::Sheet(..)]));
        let sheet = order[1];
        workspace.activate_tab(sheet, window, cx);
    });
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(sheet_text(cx), sheet);
}

/// The assistant shows a place and changes the view, but never moves the screen of somebody who
/// writes in the document, nor changes the text.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_uses_the_screen_unless_the_person_writes_there(cx: &mut TestAppContext) {
    use serde_json::json;
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = deal(dir.path());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let bytes = active(cx, &workspace, |view, cx| view.editor.read(cx).bytes());
    let [place, first, last] = ["place", "first", "last"].map(|name| dir.path().join(name));
    let script = edits_between(&place, &first, &last);
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "Show me the price");
    let folder = until(cx, |_| fs::read_to_string(&place).ok());
    let folder = PathBuf::from(folder.trim_end());
    let call = |cx: &mut TestAppContext, tool: &'static str, arguments: serde_json::Value| {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let folder = folder.clone();
        let asked = std::thread::spawn(move || call_tools(&folder, &[(tool, arguments)]));
        until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(100));
            asked.is_finished().then_some(())
        });
        asked.join().unwrap()
    };
    let said = call(cx, "adjust", json!({"text_size": "18", "zoom": 120}));
    assert!(
        said.contains("screen: 18 pt") && said.contains("120 %"),
        "{said}"
    );
    // One that is wrong changes nothing.
    let said = call(cx, "adjust", json!({"text_size": 20, "zoom": 900}));
    assert!(said.contains("\"isError\":true"), "{said}");
    let said = call(cx, "open", json!({"panel": "outline"}));
    assert!(said.contains("Panels open: outline"), "{said}");
    let said = call(cx, "open", json!({"cells": "Terms!B1"}));
    assert!(said.contains("In front: the sheet"), "{said}");
    let name = cx.read(|cx| {
        let view = workspace.read(cx).tabs.entries()[0].read(cx);
        view.document_file().unwrap()
    });
    let said = call(cx, "open", json!({"name": name, "text": "Price"}));
    assert!(said.contains("In front: the document"), "{said}");
    active(cx, &workspace, |view, cx| {
        let editor = view.editor.read(cx);
        let chosen = editor.selections()[0].range();
        assert_eq!(editor.snapshot().text()[chosen].to_lowercase(), "price");
        // The next words are still for the assistant.
        assert!(talk(&workspace, cx).conversation.working);
    });
    update(cx, window, &workspace, |workspace, window, cx| {
        let composer = workspace.talk().read(cx).composer.focus_handle(cx);
        assert!(composer.is_focused(window));
        workspace.focus_document(window, cx);
    });
    let said = call(cx, "open", json!({"cells": "Terms!B1"}));
    assert!(said.contains("The person is working"), "{said}");
    let said = call(cx, "look", json!({}));
    assert!(said.contains("In front: the document"), "{said}");
    active(cx, &workspace, |view, cx| {
        assert_eq!(view.editor.read(cx).bytes(), bytes);
        let settings = cx.global::<crate::preferences::Settings>();
        assert_eq!(settings.rich_text_size, Some(18.));
    });
    fs::write(&first, "").unwrap();
    fs::write(&last, "").unwrap();
    wait_until(cx, &workspace, 20, |chat| !chat.working);
}

/// New parts, names and places are there at once and one step takes them back. What the
/// assistant would delete stays until the person agrees.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_changes_the_parts_of_a_folio(cx: &mut TestAppContext) {
    use serde_json::json;
    fn to_trash(_: &Path) -> std::io::Result<()> {
        Ok(())
    }
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = deal(dir.path());
    let listed = || {
        let folio = folio_package::Folio::open(&path).unwrap();
        let parts = folio.parts().iter().map(|part| part.name().to_owned());
        parts.collect::<Vec<_>>()
    };
    let was = listed();
    let [agreement, price] = [was[0].as_str(), was[1].as_str()];
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let [place, first, last] = ["place", "first", "last"].map(|name| dir.path().join(name));
    let request = |cx: &mut TestAppContext, calls: &[(&str, serde_json::Value)]| {
        for file in [&place, &first, &last] {
            let _ = fs::remove_file(file);
        }
        open_script(
            cx,
            window,
            &workspace,
            dir.path(),
            &edits_between(&place, &first, &last),
        );
        ask(cx, window, &workspace, "Arrange it");
        let folder = until(cx, |_| fs::read_to_string(&place).ok());
        let said = call_tools(Path::new(folder.trim_end()), calls);
        assert!(!said.contains("\"isError\":true"), "{said}");
        fs::write(&first, "").unwrap();
        fs::write(&last, "").unwrap();
        wait_until(cx, &workspace, 20, |chat| !chat.working);
    };
    let parts = |change| ("parts", change);
    request(
        cx,
        &[
            parts(
                json!({"action": "add", "name": "Schedule", "kind": "document", "text": "#. Goods", "before": agreement}),
            ),
            parts(
                json!({"action": "add", "name": "Costs", "kind": "sheet", "text": "::: grid Rates {rows=1 columns=2}\n| Partner | 400\n:::\n", "before": agreement}),
            ),
            parts(json!({"action": "add", "name": "Board", "kind": "presentation"})),
            (
                "edit",
                json!({"name": "Board", "old_text": "", "new_text": "::: slide\n# Last\n:::\n"}),
            ),
            parts(json!({"action": "rename", "name": agreement, "to": "Terms of sale"})),
            parts(json!({"action": "rename", "name": price, "to": "Prices"})),
            parts(json!({"action": "move", "name": "Board", "before": "Schedule"})),
            parts(json!({"action": "delete", "name": "Prices"})),
        ],
    );
    let new = ["Board", "Schedule", "Costs", "Terms of sale", "Prices"];
    assert_eq!(listed(), new);
    let texts = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |workspace, _, cx| {
            let tabs = workspace.tabs.entries().iter();
            let texts = tabs.map(|tab| tab.read(cx).editor.read(cx).snapshot().text());
            texts.collect::<Vec<_>>().join("\n")
        })
    };
    let written = texts(cx);
    assert!(
        written.contains("#. Goods") && written.contains("# Last"),
        "{written}"
    );
    let questions = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |workspace, _, cx| {
            let questions = workspace.part_questions(cx).into_iter();
            questions
                .map(|one| one.title.to_string())
                .collect::<Vec<_>>()
        })
    };
    let decide = |cx: &mut TestAppContext, index, yes| {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.decide_part(index, yes, to_trash, window, cx);
        });
        cx.run_until_parked();
    };
    let asked = questions(cx);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[1].contains("Prices"), "{asked:?}");
    // Yes to deleting it, and the rest can still be taken back.
    decide(cx, 1, true);
    assert_eq!(listed(), new[..4]);
    decide(cx, 0, true);
    assert_eq!(listed(), [agreement]);
    assert!(questions(cx).is_empty());

    // It stays when the person says no, and a change made since is not undone.
    request(
        cx,
        &[
            parts(json!({"action": "add", "name": "Annex", "kind": "document"})),
            parts(json!({"action": "move", "name": "Annex", "to": "support"})),
            parts(json!({"action": "delete", "name": agreement})),
        ],
    );
    decide(cx, 1, false);
    assert_eq!(listed(), [agreement, "Annex"]);
    let folio = folio_package::Folio::open(&path).unwrap();
    assert!(folio.parts()[1].is_support());
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.move_part(
            &path,
            "Annex.fdoc",
            &format!("{agreement}.fdoc"),
            false,
            window,
            cx,
        );
        let file = folio_package::Folio::open(&path).unwrap();
        let first = file.parts()[0].file().to_owned();
        workspace.rename_part(&path, &first, "Mine", window, cx);
    });
    let mine = listed();
    decide(cx, 0, true);
    assert_eq!(listed(), mine);
}

/// Slides change at once, as one step to undo, and what the person writes meanwhile stays.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_changes_the_slides_as_one_step(cx: &mut TestAppContext) {
    const SLIDES: &str =
        "::: slide\n# Price\nThe price is open.\n:::\n\n::: slide\n# Steps\nSign\n:::\n";
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Deal.fslides", SLIDES.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.run_until_parked();
    let text = |cx: &mut TestAppContext| {
        active(cx, &workspace, |view, cx| {
            view.editor.read(cx).snapshot().text()
        })
    };
    let [first, last] = ["first", "last"].map(|name| dir.path().join(name));
    let sed = |change: &str| format!("sed '{change}' document.txt > new && mv new document.txt");
    let script = format!(
        "{}{}{}{}{DONE}",
        edit_step("1", &sed("s/is open/is agreed/")),
        wait_at(&first),
        edit_step("2", &sed("s/^Sign$/Sign and pay/; s/# Price/# The price/")),
        wait_at(&last),
    );
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "It is agreed");
    let once = SLIDES.replace("is open", "is agreed");
    until(cx, |cx| (text(cx) == once).then_some(()));
    // One more step goes with it.
    fs::write(&first, "").unwrap();
    let twice = once
        .replace("Sign", "Sign and pay")
        .replace("# Price", "# The price");
    until(cx, |cx| (text(cx) == twice).then_some(()));
    active(cx, &workspace, |view, _| {
        assert_eq!(view.suggestions.pending().count(), 0);
    });
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(text(cx), SLIDES);
    cx.dispatch_action(window, commands::Redo);
    assert_eq!(text(cx), twice);
    fs::write(&last, "").unwrap();
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    active(cx, &workspace, |_, cx| {
        assert_eq!(
            told(&talk(&workspace, cx).conversation.entries),
            ["Changed the slides"]
        );
    });

    // What the person changed meanwhile is theirs, and the rest comes.
    for gate in [&first, &last] {
        fs::remove_file(gate).unwrap();
    }
    let script = format!(
        "{}{}\n{DONE}",
        wait_at(&first),
        sed("s/is agreed/is final/; s/and pay/and close/")
    );
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "Final");
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let at = editor.snapshot().text().find("agreed").unwrap();
            editor.replace_source_range(at..at + 6, "low", window, cx);
        });
    });
    fs::write(&first, "").unwrap();
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    let mine = twice.replace("is agreed", "is low");
    assert_eq!(text(cx), mine.replace("and pay", "and close"));
    active(cx, &workspace, |_, cx| {
        let told = told(&talk(&workspace, cx).conversation.entries);
        assert_eq!(told[1], "Changed the slides");
        assert!(told[2].starts_with("Some changes are not in"), "{told:?}");
    });
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(text(cx), mine);
}

/// From a sheet, a change of a document is a suggestion in that document, which
/// opens behind the sheet.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_suggests_in_a_document_from_a_sheet(cx: &mut TestAppContext) {
    use serde_json::json;
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = deal(dir.path());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    super::sheets::show(cx, window, &workspace, &path, "Price.fsheet");
    let [place, first, last] = ["place", "first", "last"].map(|name| dir.path().join(name));
    let script = edits_between(&place, &first, &last);
    open_script(cx, window, &workspace, dir.path(), &script);
    update(cx, window, &workspace, |workspace, window, cx| {
        let composer = workspace.talk().read(cx).composer.clone();
        composer.update(cx, |input, cx| input.set_value("Say it better", window, cx));
        workspace.show_agent(window, cx);
    });
    cx.simulate_keystrokes(window, "enter");
    let folder = until(cx, |_| fs::read_to_string(&place).ok());
    let said = call_tools(
        Path::new(folder.trim_end()),
        &[
            (
                "edit",
                json!({"changes": [{"set": "Terms!B1", "to": "15"}]}),
            ),
            (
                "edit",
                json!({"old_text": "Price:", "new_text": "The price:"}),
            ),
            ("read", json!({"name": "Document 1", "printed": true})),
        ],
    );
    assert!(!said.contains("\"isError\":true"), "{said}");
    // The sheets read the document as it is, not as it may become.
    assert!(
        said.contains("Price:") && !said.contains("The price:"),
        "{said}"
    );
    fs::write(&first, "").unwrap();
    let tab = until(cx, |cx| {
        cx.read(|cx| workspace.read(cx).tabs.entries().first().cloned())
    });
    let state = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let view = tab.read(cx);
            let text = String::from_utf8(view.editor.read(cx).bytes()).unwrap();
            (text, view.suggestions.pending().count())
        })
    };
    let decide = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |_, window, cx| {
            tab.update(cx, |view, cx| view.decide_agent(None, true, window, cx));
        });
    };
    // The table follows the sheet by itself. The words are a suggestion, which
    // waits until the assistant is done.
    let followed = FOLLOWING.replace("12", "15").replace("24", "30");
    assert_eq!(state(cx), (followed.clone(), 1));
    decide(cx);
    assert_eq!(state(cx), (followed.clone(), 1));
    fs::write(&last, "").unwrap();
    until(cx, |cx| {
        cx.read(|cx| (!talk(&workspace, cx).conversation.working).then_some(()))
    });
    cx.read(|cx| {
        let told = told(&talk(&workspace, cx).conversation.entries);
        assert_eq!(
            told,
            ["Changed 1 cell", "Suggested 1 change in “Document 1”"]
        );
        assert!(workspace.read(cx).tabs.active_sheet().is_some());
    });
    decide(cx);
    assert_eq!(state(cx), (followed.replace("Price:", "The price:"), 0));
}

/// A sheet that an assistant adds is in sight at once, and what was said stays
/// on the screen whatever is in front, and is found again another day.
#[cfg(unix)]
#[gpui_kit::test]
fn what_an_agent_adds_and_says_is_found_again(cx: &mut TestAppContext) {
    use serde_json::json;
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = deal(dir.path());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    super::sheets::show(cx, window, &workspace, &path, "Price.fsheet");
    let [place, first, last] = ["place", "first", "last"].map(|name| dir.path().join(name));
    let script = edits_between(&place, &first, &last);
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "Add the accounts of an insurer");
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.show_agent(window, cx);
    });
    let folder = until(cx, |_| fs::read_to_string(&place).ok());
    let text = "::: grid Accounts\n| Premiums | 1200\n:::\n";
    let edit = json!({"changes": [{"new_sheet": "Insurer", "text": text}]});
    let said = call_tools(Path::new(folder.trim_end()), &[("edit", edit)]);
    assert!(!said.contains("\"isError\":true"), "{said}");
    fs::write(&first, "").unwrap();
    fs::write(&last, "").unwrap();
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    let title = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            let (book, sheet) = workspace.tabs.active_sheet().unwrap();
            workspace.book(book).unwrap().sheet(sheet, cx).unwrap()
        })
    };
    let (name, file) = title(cx);
    assert_eq!(name, "Insurer");
    // Who still writes to the assistant goes on doing so.
    cx.simulate_input(window, "Also");
    cx.read(|cx| {
        let composer = &talk(&workspace, cx).composer;
        assert_eq!(composer.read(cx).value(), "Also");
    });
    let words =
        |cx: &mut TestAppContext| cx.read(|cx| told(&talk(&workspace, cx).conversation.entries));
    assert_eq!(words(cx), ["Added the sheet “Insurer”", "Changed 2 cells"]);
    // The Explorer has it before the folio does.
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.show_explorer(window, cx);
    });
    let root = cx.read(|cx| workspace.read(cx).books[0].root().to_owned());
    until(cx, |cx| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let row = crate::explorer::document_id(&root, &file);
            window.try_find(row).map(drop)
        })
        .unwrap()
    });

    // It stays, and stays about its folio, beside another one.
    let other = fixture(dir.path(), "Other.folio", b"Other");
    open_document(cx, window, &workspace, &other);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.show_agent(window, cx);
    });
    let about = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let about = workspace.read(cx).about(cx);
            about
                .iter()
                .map(|one| one.name.to_string())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!((words(cx).len(), about(cx)), (2, vec!["Deal".to_owned()]));
    click(cx, window, "agent-include-front");
    assert_eq!(about(cx), ["Deal", "Other"]);
    click(cx, window, ("agent-leave-out", 1_usize));
    assert_eq!(about(cx), ["Deal"]);

    // A new one is about what is in front, and the others are listed.
    click(cx, window, "agent-new");
    assert_eq!((words(cx).len(), about(cx)), (0, vec!["Other".to_owned()]));
    click(cx, window, ("agent-past", 0_usize));
    assert_eq!((words(cx).len(), about(cx)), (2, vec!["Deal".to_owned()]));
    click(cx, window, "agent-list");
    click(cx, window, ("agent-past", 0_usize));

    // It goes on when nothing of its folio is open.
    update(cx, window, &workspace, |workspace, window, cx| {
        for part in workspace.parts().collect::<Vec<_>>() {
            if workspace.root_of(part, cx).as_ref() == Some(&root) {
                workspace.forget_tab(part, window, cx);
            }
        }
    });
    assert_eq!((words(cx).len(), about(cx)), (2, vec!["Deal".to_owned()]));
    let kept = || {
        fs::read_dir(dir.path().join("data/Conversations"))
            .unwrap()
            .count()
    };
    assert_eq!(kept(), 1);
    click(cx, window, "agent-new");
    update(cx, window, &workspace, |workspace, window, cx| {
        let place = workspace.chats.kept.as_ref().unwrap()[0].place.clone();
        workspace.forget_talk(&place, window, cx);
    });
    assert_eq!(kept(), 0);
}

/// What the person's Assistant changes in a run waits for the person, as what an assistant of
/// this computer does. It is in what they had in front when they asked, and not in what they
/// turned to since.
#[cfg(unix)]
#[gpui_kit::test]
fn what_is_lent_comes_back_as_suggestions(cx: &mut TestAppContext) {
    use shell::agent::Topic as _;
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let front = update(cx, window, &workspace, |workspace, window, cx| {
        let front = workspace.topic_in_front(cx);
        let about = [front.clone().unwrap()];
        let beside = workspace.beside(&about, front.clone(), 20_000, window, cx);
        assert!(beside.contains("New York"), "{beside}");
        let beside = workspace.beside(&about, front.clone(), 6_000, window, cx);
        assert!(beside.chars().count() <= 6_000, "{beside}");
        front
    });
    let other = fixture(dir.path(), "Other.folio", SOURCE.as_bytes());
    open_document(cx, window, &workspace, &other);
    let copy = tempfile::tempdir().unwrap();
    let lent = update(cx, window, &workspace, |workspace, window, cx| {
        let mut about = workspace.open_topics(cx);
        about.sort_by_key(|one| !one.is(front.as_ref().unwrap()));
        workspace.lend(
            gpui_kit::WeakEntity::new_invalid(),
            about,
            front.clone(),
            copy.path(),
            window,
            cx,
        )
    });
    let (mut loan, guide) = lent.unwrap();
    assert!(guide.contains("Draft"), "{guide}");
    let edit = serde_json::json!({"old_text": "New York", "new_text": "English"});
    call_tools(copy.path(), &[("edit", edit)]);
    let mut context = cx
        .update_window(window, |_, window, cx| window.to_async(cx))
        .unwrap();
    loan.attend(true, &mut context).unwrap();
    loan.end(&mut context);
    active(cx, &workspace, |view, _| {
        assert_eq!(view.suggestions.pending().count(), 0);
    });
    open_document(cx, window, &workspace, &path);
    active(cx, &workspace, |view, cx| {
        assert_eq!(view.editor.read(cx).bytes(), SOURCE.as_bytes());
        assert_eq!(view.suggestions.pending().count(), 1);
    });
}

/// A conversation reaches the folios that it was given, also those that are not
/// in front, and none of the others that are open.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_works_on_several_folios(cx: &mut TestAppContext) {
    use serde_json::json;
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let deal = deal(dir.path());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    super::sheets::show(cx, window, &workspace, &deal, "Price.fsheet");
    update(cx, window, &workspace, |workspace, window, cx| {
        let front = workspace.topic_in_front(cx);
        let about = [front.clone().unwrap()];
        let beside = workspace.beside(&about, front, 20_000, window, cx);
        assert!(beside.contains("=B1*2"), "{beside}");
    });
    for (name, text) in [
        ("Secret.folio", "Another client\n"),
        ("Letter.folio", "Dear Ann\n"),
    ] {
        let path = fixture(dir.path(), name, text.as_bytes());
        open_document(cx, window, &workspace, &path);
    }
    let [place, first, last] = ["place", "first", "last"].map(|name| dir.path().join(name));
    let script = edits_between(&place, &first, &last);
    open_script(cx, window, &workspace, dir.path(), &script);
    update(cx, window, &workspace, |workspace, _, cx| {
        let mut about = workspace.about(cx);
        let beside = workspace.topics_beside(&about, cx);
        about.extend(beside.into_iter().filter(|one| one.name == "Deal"));
        workspace.choose_topics(about, cx);
    });
    ask(cx, window, &workspace, "Write the price into the letter");
    let folder = until(cx, |_| fs::read_to_string(&place).ok());
    let said = call_tools(
        Path::new(folder.trim_end()),
        &[
            ("read", json!({})),
            ("read", json!({"folio": "Deal", "name": "Terms"})),
            (
                "edit",
                json!({"old_text": "Ann", "new_text": "Ann, it is 15"}),
            ),
            (
                "edit",
                json!({"folio": "deal", "changes": [{"set": "Terms!B1", "to": "15"}]}),
            ),
        ],
    );
    assert!(!said.contains("\"isError\":true"), "{said}");
    assert!(
        said.contains("Dear Ann") && said.contains("=B1*2"),
        "{said}"
    );
    let refused = call_tools(
        Path::new(folder.trim_end()),
        &[("read", json!({"folio": "Secret"}))],
    );
    assert!(refused.contains("only Letter, Deal"), "{refused}");
    // Meanwhile the person looks at something else.
    open_document(cx, window, &workspace, &dir.path().join("Secret.folio"));
    fs::write(&first, "").unwrap();
    fs::write(&last, "").unwrap();
    until(cx, |cx| {
        cx.read(|cx| (!talk(&workspace, cx).conversation.working).then_some(()))
    });
    cx.read(|cx| {
        assert_eq!(
            told(&talk(&workspace, cx).conversation.entries),
            ["Suggested 1 change", "Deal: Changed 1 cell"]
        );
        let workspace = workspace.read(cx);
        let pending = workspace.tabs.entries().iter().map(|tab| {
            let view = tab.read(cx);
            (view.title.to_string(), view.suggestions.pending().count())
        });
        let pending: Vec<_> = pending.filter(|(_, count)| *count > 0).collect();
        assert_eq!(pending.len(), 1, "{pending:?}");
    });
    assert!(super::sheets::is_dirty(cx, &workspace));
}

/// Open a document named after the provider and connect its real program.
fn connect_real(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    folder: &Path,
    provider: Provider,
    source: &str,
) {
    let path = fixture(folder, &format!("{provider:?}.folio"), source.as_bytes());
    open_document(cx, window, workspace, &path);
    connect_program(cx, window, workspace, provider);
}

/// Connect the provider's real program to the open document.
fn connect_program(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    provider: Provider,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let choose = |settings: &mut crate::preferences::Settings| {
            settings.assistants.choose(provider, Default::default());
        };
        workspace.change_settings(choose, window, cx);
        Assistants::go_live(cx);
        workspace.run(Command::ShowAgent, window, cx);
    });
    let start = std::time::Instant::now();
    let connected = |cx: &App| cx.global::<Assistants>().connected(provider).cloned();
    while cx.read(connected).is_none() {
        assert!(
            start.elapsed().as_secs() < 30,
            "{provider:?} did not connect"
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    // This test is not Folio: the built app serves the tools.
    let exe = std::env::current_exe().unwrap();
    let app = exe
        .ancestors()
        .map(|folder| folder.join("folio"))
        .find(|app| app.is_file())
        .expect("build the app first");
    let mut connected = cx.read(connected).unwrap();
    assert!(!connected.models.is_empty(), "{provider:?} lists no models");
    connected.assistant.tools = app;
    cx.update(|cx| {
        cx.global_mut::<Assistants>().set(provider, Ok(connected));
    });
    println!("\n== {provider:?} connected in {:?}", start.elapsed());
}

/// Print what the assistant did with the last request, and return what it said.
fn last_answer(conversation: &shell::agent::Conversation) -> String {
    let entries = &conversation.entries;
    let from = entries
        .iter()
        .rposition(|entry| matches!(entry, Entry::User { .. }))
        .unwrap();
    let mut said = String::new();
    for entry in &entries[from + 1..] {
        match entry {
            Entry::Reply(text) => {
                println!("{text}");
                said.push_str(text);
            }
            Entry::Thought { text, .. } => println!("  (thought {text:?})"),
            Entry::Step {
                action,
                state,
                problem,
                ..
            } => println!(
                "  * {state:?} {action:?} {}",
                problem.as_deref().unwrap_or("")
            ),
            Entry::Activity(text) => println!("{text}"),
            Entry::Error(text) => panic!("{text}"),
            Entry::User { .. } => unreachable!(),
        }
    }
    said
}

/// `cargo test -p folio real_assistants -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "sends a request to Anthropic and OpenAI with the accounts on this computer"]
fn real_assistants_write_an_empty_document(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    for provider in [Provider::Claude, Provider::ChatGpt] {
        connect_real(cx, window, &workspace, dir.path(), provider, "");
        ask(
            cx,
            window,
            &workspace,
            "crea un borrador corto de un contrato de venta de una empresa de seguros a otra en españa",
        );
        // The longest wait without anything new in the panel.
        let start = std::time::Instant::now();
        let seen = std::cell::Cell::new((0, start, Duration::ZERO));
        wait_until(cx, &workspace, 600, |chat| {
            let size = chat.entries.iter().map(|entry| match entry {
                Entry::Reply(text) | Entry::Thought { text, .. } => text.len(),
                Entry::Step { action, state, .. } => format!("{action:?}{state:?}").len(),
                _ => 1,
            });
            let size = chat.entries.len() + size.sum::<usize>();
            let (before, since, longest) = seen.get();
            if size != before {
                seen.set((
                    size,
                    std::time::Instant::now(),
                    longest.max(since.elapsed()),
                ));
            }
            !chat.working
        });
        println!("{:?}, longest silence {:?}", start.elapsed(), seen.get().2);
        active(cx, &workspace, |view, cx| {
            let conversation = &talk(&workspace, cx).conversation;
            last_answer(conversation);
            assert_eq!(view.suggestions.pending().count(), 0);
            let text = String::from_utf8(view.editor.read(cx).bytes()).unwrap();
            println!("---\n{text}\n---");
            assert!(text.split_whitespace().count() > 150);
        });
        cx.dispatch_action(window, commands::Undo);
        active(cx, &workspace, |view, cx| {
            assert!(view.editor.read(cx).bytes().is_empty());
        });
    }
}

/// `cargo test -p folio real_assistants -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "sends a template to Anthropic and OpenAI with the accounts on this computer"]
fn real_assistants_suggest_changes_and_answer(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let template = include_str!("../../../../templates/Share Purchase Agreement/text.fdoc");
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    for provider in [Provider::Claude, Provider::ChatGpt] {
        connect_real(cx, window, &workspace, dir.path(), provider, template);
        for request in [
            "Change the governing law to Spanish law and give the courts of Madrid jurisdiction. After that clause add a clause saying that the agreement may be signed electronically.",
            "In one sentence: why did you word the new clause that way?",
            "Make the new clause shorter.",
            "Search the web: which article of the Spanish Civil Code defines the contract of sale? Answer with its number.",
        ] {
            let start = std::time::Instant::now();
            ask(cx, window, &workspace, request);
            wait_until(cx, &workspace, 300, |chat| !chat.working);
            println!("\n> {request} ({:?})", start.elapsed());
            active(cx, &workspace, |view, cx| {
                let conversation = &talk(&workspace, cx).conversation;
                let said = last_answer(conversation);
                for (_, item) in view.suggestions.pending() {
                    println!(
                        "[{}]\n  - {:?}\n  + {:?}",
                        item.title, item.before, item.after
                    );
                }
                if request.starts_with("Search") {
                    assert!(said.contains("1445"), "{said}");
                }
                assert!(view.suggestions.pending().count() > 0);
                assert_eq!(view.editor.read(cx).bytes(), template.as_bytes());
            });
        }
        click(cx, window, ("accept-all-changes", usize::MAX));
        active(cx, &workspace, |view, cx| {
            let text = String::from_utf8(view.editor.read(cx).bytes()).unwrap();
            assert!(text.contains("Madrid") && text.contains("electronic"));
            let source = folio_format::parse(&text);
            assert_eq!(source.source(), text);
        });
    }
}

/// Have both assistants write a new document, which must be Folio's format
/// throughout and hold `parts`.
#[gpui_kit::test]
#[ignore = "sends a request to Anthropic with the account on this computer"]
fn real_assistant_changes_the_parts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let source = "# Supply Agreement\n\n#. The Seller supplies 20 chairs at £50 each.\n";
    connect_real(cx, window, &workspace, dir.path(), Provider::Claude, source);
    let path = dunce::canonicalize(dir.path())
        .unwrap()
        .join("Claude.folio");
    ask(
        cx,
        window,
        &workspace,
        "Add a one-line Schedule 1 with the goods after the agreement, a sheet called Costs that calculates the total price, and a two-slide presentation called Summary that goes first. Then delete the agreement.",
    );
    wait_until(cx, &workspace, 280, |chat| !chat.working);
    active(cx, &workspace, |_, cx| {
        last_answer(&talk(&workspace, cx).conversation);
    });
    let folio = folio_package::Folio::open(&path).unwrap();
    let names: Vec<_> = folio.parts().iter().map(|part| part.name()).collect();
    println!("{names:?}");
    assert_eq!(names.len(), 4);
    assert_eq!(names[0], "Summary");
    let left = update(cx, window, &workspace, |workspace, _, cx| {
        for tab in workspace.tabs.entries() {
            let view = tab.read(cx);
            println!(
                "--- {:?}\n{}",
                view.document_file(),
                view.editor.read(cx).snapshot().text()
            );
        }
        let view = workspace.books[0].view.clone();
        let sheets = view.update(cx, |view, _| view.book.files().unwrap());
        println!("--- {}\n{}", sheets[0].name, sheets[0].text);
        let questions = workspace.part_questions(cx).into_iter();
        questions
            .map(|one| one.title.to_string())
            .collect::<Vec<_>>()
    });
    println!("{left:?}");
    assert_eq!(left.len(), 2);
}

fn real_assistants_write(cx: &mut TestAppContext, request: &str, parts: &[&str]) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    for provider in [Provider::Claude, Provider::ChatGpt] {
        connect_real(cx, window, &workspace, dir.path(), provider, "");
        ask(cx, window, &workspace, request);
        wait_until(cx, &workspace, 300, |chat| !chat.working);
        active(cx, &workspace, |view, cx| {
            last_answer(&talk(&workspace, cx).conversation);
            let text = String::from_utf8(view.editor.read(cx).bytes()).unwrap();
            println!("---\n{text}\n---");
            let advice = crate::agent_check::check("", &text, &Default::default(), &[]);
            assert_eq!(advice, "");
            for part in parts {
                assert!(text.contains(part), "{provider:?} wrote no {part}");
            }
        });
    }
}

/// `cargo test -p folio real_assistants -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "sends a request to Anthropic and OpenAI with the accounts on this computer"]
fn real_assistants_write_an_invoice(cx: &mut TestAppContext) {
    real_assistants_write(
        cx,
        "Write an invoice from a small consultancy to a client: centred title, a table of three services with right-aligned amounts and a total, payment terms, and a footnote about VAT.",
        &["{align=center}", "{align=right} |", "[footnote: "],
    );
}

/// `cargo test -p folio real_assistants -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "sends a request to Anthropic and OpenAI with the accounts on this computer"]
fn real_assistants_write_a_report(cx: &mut TestAppContext) {
    real_assistants_write(
        cx,
        "Write a two-page project report: a cover title, a table of contents, three numbered sections with sub-points, a comparison table, a checklist, a quotation with its source as a footnote, a horizontal line, and an annex on a new page.",
        &[
            "[contents]",
            "#. ",
            "   #. ",
            "|= ",
            "\n☐ ",
            "> ",
            "]: ",
            "[line]",
            "[page break]",
        ],
    );
}

/// `cargo test -p folio real_assistants -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "sends a request to Anthropic and OpenAI with the accounts on this computer"]
fn real_assistants_read_messages_while_they_work(cx: &mut TestAppContext) {
    use shell::agent::Choice;
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let source = "# Letter\n\nDear Ana,\n\nThe price is 30 euros.\n\nThe order arrives in May.\n";
    for provider in [Provider::Claude, Provider::ChatGpt] {
        connect_real(cx, window, &workspace, dir.path(), provider, source);
        let choice = Choice {
            effort: Some("low".into()),
            ..Choice::default()
        };
        cx.read(|cx| {
            let models = &cx
                .global::<Assistants>()
                .connected(provider)
                .unwrap()
                .models;
            for model in models {
                println!("{model:?}");
            }
            assert_eq!(models.iter().filter(|model| model.default).count(), 1);
            assert!(models.iter().all(|model| !model.default || !model.earlier));
            assert_eq!(choice.offered(models), choice);
        });
        update(cx, window, &workspace, |workspace, window, cx| {
            let choose = |settings: &mut crate::preferences::Settings| {
                settings.assistants.choose(provider, choice)
            };
            workspace.change_settings(choose, window, cx);
        });
        ask(
            cx,
            window,
            &workspace,
            "First change the price to 40 euros. After that, in a separate edit, change May to June.",
        );
        wait_until(cx, &workspace, 120, |chat| {
            let mut entries = chat.entries.iter();
            entries.any(|entry| matches!(entry, Entry::Step { .. }))
        });
        ask(
            cx,
            window,
            &workspace,
            "Also address the letter to Luis instead of Ana.",
        );
        let requests = |chat: &shell::agent::Conversation| {
            let user = |entry: &&Entry| matches!(entry, Entry::User { .. });
            chat.entries.iter().filter(user).count()
        };
        assert_eq!(
            active(cx, &workspace, |_, cx| {
                requests(&talk(&workspace, cx).conversation)
            }),
            1
        );
        wait_until(cx, &workspace, 120, |chat| requests(chat) == 2);
        // It read the message without ending first.
        active(cx, &workspace, |_, cx| {
            let chat = &talk(&workspace, cx).conversation;
            assert!(chat.working);
            println!("read after {} entries", chat.entries.len());
        });
        wait_until(cx, &workspace, 120, |chat| !chat.working);
        active(cx, &workspace, |_, cx| {
            last_answer(&talk(&workspace, cx).conversation);
        });
        click(cx, window, ("accept-all-changes", usize::MAX));
        active(cx, &workspace, |view, cx| {
            let text = String::from_utf8(view.editor.read(cx).bytes()).unwrap();
            assert_eq!(
                text,
                source
                    .replace("30", "40")
                    .replace("May", "June")
                    .replace("Ana", "Luis")
            );
        });
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_can_be_told_more_while_it_works(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let (gate, log) = (dir.path().join("go"), dir.path().join("log.txt"));
    // It reads the first message at once, and ends without the second.
    let script = format!(
        r#"printf '%s\n' "$request" >> '{log}'
if [ -e '{gate}' ]; then
{DONE}
exit
fi
read -r more
printf '%s\n' "$more" >> '{log}'
id=$(printf '%s' "$more" | sed 's/.*"uuid":"\([^"]*\)".*/\1/')
echo '{{"type":"user","isReplay":true,"uuid":"'"$id"'","message":{{"content":""}}}}'
{}{DONE}"#,
        wait_at(&gate),
        log = log.display(),
        gate = gate.display(),
    );
    open_script(cx, window, &workspace, dir.path(), &script);
    let said = |chat: &shell::agent::Conversation| {
        let requests = chat.entries.iter().filter_map(|entry| match entry {
            Entry::User { text, .. } => Some(text.to_string()),
            _ => None,
        });
        requests.collect::<Vec<_>>()
    };
    ask(cx, window, &workspace, "English law");
    ask(cx, window, &workspace, "And shorter");
    active(cx, &workspace, |_, cx| {
        let session = &talk(&workspace, cx);
        assert_eq!(said(&session.conversation), ["English law"]);
        assert!(session.composer.read(cx).value().is_empty());
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("agent-waiting", 0_usize)).is_some());
        // Both can be done now.
        assert!(window.try_find("agent-stop").is_some());
        assert!(window.try_find("agent-send").is_some());
    })
    .unwrap();
    wait_until(cx, &workspace, 20, |chat| {
        said(chat) == ["English law", "And shorter"]
    });
    ask(cx, window, &workspace, "In Spanish");
    fs::write(&gate, "").unwrap();
    // What it did not read is asked by itself.
    wait_until(cx, &workspace, 20, |chat| {
        !chat.working && said(chat).len() == 3
    });
    let log = fs::read_to_string(&log).unwrap();
    let sent = log.lines().collect::<Vec<_>>();
    assert_eq!(sent.len(), 3);
    assert!(sent[1].contains("And shorter") && !sent[1].contains("English law"));
    assert!(sent[2].contains("And shorter") && sent[2].contains("In Spanish"));

    // Stopping gives back what was not read, before what was being written.
    fs::remove_file(&gate).unwrap();
    ask(cx, window, &workspace, "Again");
    ask(cx, window, &workspace, "Read");
    wait_until(cx, &workspace, 20, |chat| said(chat).len() == 5);
    ask(cx, window, &workspace, "Not read");
    let composer = active(cx, &workspace, |_, cx| {
        talk(&workspace, cx).composer.clone()
    });
    cx.update_window(window, |_, window, cx| {
        composer.update(cx, |input, cx| input.set_value("Half", window, cx));
        composer.focus_handle(cx).focus(window, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_keystrokes(window, "escape");
    active(cx, &workspace, |view, cx| {
        let session = &talk(&workspace, cx);
        assert!(!session.conversation.working);
        assert_eq!(said(&session.conversation).len(), 5);
        assert_eq!(session.composer.read(cx).value().as_ref(), "Not read\nHalf");
        assert_eq!(view.editor.read(cx).bytes(), SOURCE.as_bytes());
    });
}

/// What the user picks is kept, and is what the program gets.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_works_as_the_user_chose(cx: &mut TestAppContext) {
    use shell::agent::Level;
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let log = dir.path().join("arguments.txt");
    let script = format!("printf '%s\\n' \"$@\" > '{}'\n{DONE}", log.display());
    open_script(cx, window, &workspace, dir.path(), &script);
    let level = |id: &str| Level {
        id: id.into(),
        name: id.into(),
        detail: String::new(),
    };
    let model = |id: &str, name: &str| Model {
        id: id.into(),
        name: name.into(),
        ..Model::default()
    };
    cx.update(|cx| {
        let assistants = cx.global_mut::<Assistants>();
        let mut claude = assistants.connected(Provider::Claude).unwrap().clone();
        let mut chatgpt = claude.clone();
        chatgpt.assistant.provider = Provider::ChatGpt;
        chatgpt.models = vec![model("gpt", "GPT")];
        claude.models = vec![
            Model {
                default: true,
                efforts: vec![level("low"), level("high")],
                effort: Some("low".into()),
                speeds: vec![level("fast")],
                ..model("best", "Best")
            },
            model("small", "Small"),
            Model {
                earlier: true,
                ..model("old", "Old")
            },
        ];
        assistants.set(Provider::Claude, Ok(claude));
        assistants.set(Provider::ChatGpt, Ok(chatgpt));
    });
    let arguments = |cx: &mut TestAppContext| {
        ask(cx, window, &workspace, "English law");
        wait_until(cx, &workspace, 20, |chat| !chat.working);
        fs::read_to_string(&log).unwrap()
    };
    let shows = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    let rows = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let row = |index: &usize| window.try_find(("agent-model-row", *index)).is_some();
            (0..9).take_while(row).count()
        })
        .unwrap()
    };
    let first = arguments(cx);
    assert!(!first.contains("--model") && !first.contains("--effort"));
    // It stays open while the user chooses how the model works.
    click(cx, window, "agent-model");
    assert_eq!(rows(cx), 2);
    click(cx, window, ("agent-effort", 1_usize));
    click(cx, window, ("agent-speed", 1_usize));
    assert!(shows(cx, "agent-picker"));
    cx.simulate_keystrokes(window, "escape");
    assert!(!shows(cx, "agent-picker"));
    let second = arguments(cx);
    assert!(!second.contains("--model"));
    assert!(second.contains("--effort=high") && second.contains(r#""fastMode":true"#));
    // One without either is given neither. The keys choose from the search.
    click(cx, window, "agent-model");
    cx.simulate_keystrokes(window, "down enter");
    assert!(!shows(cx, "agent-picker"));
    let third = arguments(cx);
    assert!(third.contains("--model=small"));
    assert!(!third.contains("--effort") && !third.contains("fastMode"));
    click(cx, window, "agent-model");
    assert!(!shows(cx, "agent-speeds"));
    click(cx, window, "agent-models-more");
    assert_eq!(rows(cx), 3);
    let first_row = if cfg!(target_os = "macos") {
        "cmd-1"
    } else {
        "ctrl-1"
    };
    cx.simulate_keystrokes(window, first_row);
    assert!(!shows(cx, "agent-picker"));
    let assistants = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            cx.global::<crate::preferences::Settings>()
                .assistants
                .clone()
        })
    };
    let chosen = assistants(cx);
    assert_eq!(chosen.of(Provider::Claude).model.as_deref(), Some("best"));
    // A search finds the models of both, and the last one chosen answers.
    click(cx, window, "agent-model");
    cx.simulate_input(window, "gpt");
    assert_eq!(rows(cx), 1);
    cx.simulate_keystrokes(window, "enter");
    let chosen = assistants(cx);
    assert_eq!(chosen.last, Provider::ChatGpt);
    // Claude keeps what was chosen for it.
    assert_eq!(chosen.of(Provider::Claude).model.as_deref(), Some("best"));
    click(cx, window, "agent-model");
    assert_eq!(rows(cx), 1);
    // Claude works with an earlier one, which is in sight and what Enter keeps.
    update(cx, window, &workspace, |workspace, window, cx| {
        let choose = |settings: &mut crate::preferences::Settings| {
            let old = shell::agent::Choice {
                model: Some("old".into()),
                ..Default::default()
            };
            settings.assistants.choose(Provider::Claude, old);
            settings.assistants.last = Provider::ChatGpt;
        };
        workspace.change_settings(choose, window, cx);
    });
    click(cx, window, "agent-view-claude");
    assert_eq!(rows(cx), 3);
    cx.simulate_keystrokes(window, "enter");
    let chosen = assistants(cx);
    assert_eq!(chosen.of(Provider::Claude).model.as_deref(), Some("old"));
    assert_eq!(chosen.last, Provider::Claude);
    click(cx, window, "agent-model");
    click(cx, window, "agent-view-chatgpt");
    cx.simulate_keystrokes(window, "enter");
    click(cx, window, "agent-model");
    click(cx, window, "agent-view-claude");
    assert_eq!(assistants(cx).last, Provider::ChatGpt);
    click(cx, window, ("agent-model-row", 0_usize));
    assert_eq!(assistants(cx).last, Provider::Claude);
}

/// A gate the test opens for a program that waits at it. The program gives up
/// after more than the time a test waits, in case the test ended before it.
#[cfg(unix)]
fn wait_at(gate: &Path) -> String {
    format!(
        "tries=0; while [ ! -e '{}' ]; do [ $((tries += 1)) -le 3000 ] || exit 1; sleep 0.01; done\n",
        gate.display()
    )
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_writes_an_empty_document_as_it_goes(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    for (name, writes_too) in [("Draft.folio", false), ("Shared.folio", true)] {
        let path = fixture(dir.path(), name, b"");
        let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
        open_document(cx, window, &workspace, &path);
        let gate = dir.path().join(format!("{name} go"));
        let script = format!(
            "{}{}{}{DONE}",
            edit_step("1", r"printf '# Sale\n#. Price' > document.txt"),
            wait_at(&gate),
            edit_step(
                "2",
                r#"printf '# Sales\n#. Price\n#. Law\n' > document.txt
echo '{"deal.price": "12"}' > fields"#
            ),
        );
        open_script(cx, window, &workspace, dir.path(), &script);
        ask(cx, window, &workspace, "A contract of sale");
        let step_done = |entry: Option<&Entry>| {
            matches!(
                entry,
                Some(Entry::Step {
                    state: StepState::Done,
                    ..
                })
            )
        };
        wait_until(cx, &workspace, 20, |chat| step_done(chat.entries.get(1)));
        cx.run_until_parked();
        let text = |cx: &mut TestAppContext| {
            active(cx, &workspace, |view, cx| {
                String::from_utf8(view.editor.read(cx).bytes()).unwrap()
            })
        };
        // The first part is there while the assistant writes the second.
        assert_eq!(text(cx), "# Sale\n#. Price");
        if writes_too {
            update(cx, window, &workspace, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.replace_source_range(0..0, "Mine\n", window, cx);
                });
            });
        }
        fs::write(&gate, "").unwrap();
        wait_until(cx, &workspace, 20, |chat| !chat.working);
        if writes_too {
            // From then on it suggests.
            assert_eq!(text(cx), "Mine\n# Sale\n#. Price");
            click(cx, window, ("accept-all-changes", usize::MAX));
            assert_eq!(text(cx), "Mine\n# Sales\n#. Price\n#. Law");
            continue;
        }
        assert_eq!(text(cx), "# Sales\n#. Price\n#. Law");
        active(cx, &workspace, |view, cx| {
            // What it writes there shows its values at once, too.
            let fields = view.editor.read(cx).package_fields().unwrap();
            assert_eq!(fields.get("deal.price"), Some(&FieldValue::text("12")));
            let conversation = &talk(&workspace, cx).conversation;
            assert_eq!(view.suggestions.pending().count(), 0);
            assert!(matches!(conversation.entries.last(), Some(Entry::Reply(_))));
            assert_eq!(view.editor.read(cx).selections(), [Selection::caret(23)]);
        });
        cx.dispatch_action(window, commands::Undo);
        assert_eq!(text(cx), "");
        cx.dispatch_action(window, commands::Redo);
        assert_eq!(text(cx), "# Sales\n#. Price\n#. Law");
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn agent_suggestions_show_while_it_works_and_follow_its_copy(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", SOURCE.as_bytes());
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let change = |from: &str, to: &str| {
        format!("sed 's/{from}/{to}/' document.txt > new && mv new document.txt")
    };
    let (first, second) = (dir.path().join("first"), dir.path().join("second"));
    let script = format!(
        "{}{}{}{}{DONE}",
        edit_step("1", &change("New York", "English")),
        wait_at(&first),
        edit_step("2", &change("English", "New York")),
        wait_at(&second),
    );
    open_script(cx, window, &workspace, dir.path(), &script);
    ask(cx, window, &workspace, "English law");
    let marks = |cx: &mut TestAppContext| {
        active(cx, &workspace, |view, cx| {
            view.suggestions.marks(view.editor.read(cx)).len()
        })
    };
    let suggested = |cx: &mut TestAppContext, count: usize| {
        until(cx, |cx| {
            let now = active(cx, &workspace, |view, _| view.suggestions.pending().count());
            (now == count).then_some(())
        });
    };
    suggested(cx, 1);
    assert_eq!(marks(cx), 1);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("agent-step", 1_usize)).is_some());
        // Nothing is decided while the assistant builds on it.
        assert!(window.try_find(("review-accept", 0_usize)).is_none());
    })
    .unwrap();
    // It takes its change back, and so does the document.
    fs::write(&first, "").unwrap();
    suggested(cx, 0);
    assert_eq!(marks(cx), 0);
    fs::write(&second, "").unwrap();
    wait_until(cx, &workspace, 20, |chat| !chat.working);
    active(cx, &workspace, |view, cx| {
        assert_eq!(view.editor.read(cx).bytes(), SOURCE.as_bytes());
    });
    // A new conversation starts empty.
    click(cx, window, "agent-new");
    active(cx, &workspace, |_, cx| {
        let conversation = &talk(&workspace, cx).conversation;
        assert!(conversation.entries.is_empty());
    });
}

/// Give one model a list of jobs on real documents, and keep what it did.
/// `FOLIO_JOBS` is a folder with the documents and `jobs.json`, a list of
/// `{"id", "document", "request"}`; `FOLIO_JOBS_MODEL` is `claude/<model>` or
/// `chatgpt/<model>`. What comes out goes to a folder for each model and job;
/// a job that has one is not asked again.
///
/// `cargo test -p folio real_assistants_do_jobs -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "sends documents to Anthropic or OpenAI with the accounts on this computer"]
fn real_assistants_do_jobs(cx: &mut TestAppContext) {
    use serde_json::{Value, json};
    let Some(folder) = std::env::var_os("FOLIO_JOBS").map(PathBuf::from) else {
        return;
    };
    let model = std::env::var("FOLIO_JOBS_MODEL").expect("FOLIO_JOBS_MODEL");
    let (provider, id) = match model.split_once('/') {
        Some(("claude", id)) => (Provider::Claude, id),
        Some(("chatgpt", id)) => (Provider::ChatGpt, id),
        _ => panic!("{model} is not claude/<model> or chatgpt/<model>"),
    };
    cx.executor().allow_parking();
    let jobs: Vec<Value> =
        serde_json::from_slice(&fs::read(folder.join("jobs.json")).unwrap()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    for job in jobs {
        let told = |name: &str| job[name].as_str().unwrap().to_owned();
        let out = folder.join("out").join(id).join(told("id"));
        if out.exists() {
            continue;
        }
        let path = dir.path().join(format!("{}.folio", told("id")));
        fs::copy(folder.join(told("document")), &path).unwrap();
        open_document(cx, window, &workspace, &dunce::canonicalize(path).unwrap());
        connect_program(cx, window, &workspace, provider);
        let choice = shell::agent::Choice {
            model: Some(id.to_owned()),
            ..Default::default()
        };
        cx.read(|cx| {
            let models = &cx
                .global::<Assistants>()
                .connected(provider)
                .unwrap()
                .models;
            assert_eq!(choice.offered(models), choice, "{models:?}");
        });
        update(cx, window, &workspace, |workspace, window, cx| {
            let choose = |settings: &mut crate::preferences::Settings| {
                settings.assistants.choose(provider, choice)
            };
            workspace.change_settings(choose, window, cx);
        });
        let bytes = |cx: &mut TestAppContext| {
            active(cx, &workspace, |view, cx| view.editor.read(cx).bytes())
        };
        let before = String::from_utf8(bytes(cx)).unwrap();
        let start = std::time::Instant::now();
        ask(cx, window, &workspace, &told("request"));
        wait_until(cx, &workspace, 1200, |chat| !chat.working);
        let seconds = start.elapsed().as_secs();
        let (after, fields, said, steps, errors, suggestions) =
            active(cx, &workspace, |view, cx| {
                let chat = &talk(&workspace, cx).conversation;
                let editor = view.editor.read(cx);
                let copy = view.suggestions.working_copy(editor);
                let (mut said, mut steps, mut errors) = (Vec::new(), Vec::new(), Vec::new());
                for entry in &chat.entries {
                    match entry {
                        Entry::Reply(text) => said.push(text.to_string()),
                        Entry::Step { action, state, .. } => {
                            steps.push(format!("{state:?} {action:?}"));
                        }
                        Entry::Error(text) => errors.push(text.to_string()),
                        _ => {}
                    }
                }
                let fields = copy.fields.map(|fields| fields.to_json());
                let suggestions = view.suggestions.pending().count();
                (copy.text, fields, said, steps, errors, suggestions)
            });
        assert_eq!(bytes(cx), before.as_bytes(), "it changed the document");
        // Accepting gives the assistant's text, and an undo takes it back.
        if suggestions > 0 {
            click(cx, window, ("accept-all-changes", usize::MAX));
            assert_eq!(bytes(cx), after.as_bytes(), "accepted something else");
            if after != before {
                cx.dispatch_action(window, commands::Undo);
                assert_eq!(bytes(cx), before.as_bytes(), "undo left something");
            }
        }
        let advice = crate::agent_check::check(&before, &after, &Default::default(), &[]);
        println!("{model} {}: {seconds} s, {errors:?}", told("id"));
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("before.txt"), before).unwrap();
        fs::write(out.join("after.txt"), after).unwrap();
        fs::write(out.join("fields.json"), fields.unwrap_or_default()).unwrap();
        let log = json!({
            "seconds": seconds, "said": said, "steps": steps, "errors": errors,
            "suggestions": suggestions, "advice": advice,
        });
        fs::write(
            out.join("log.json"),
            serde_json::to_vec_pretty(&log).unwrap(),
        )
        .unwrap();
        assert!(errors.is_empty(), "{errors:?}");
    }
}

/// Have a model make a whole folio from a new one, and keep what it did.
/// `FOLIO_JOB` is a folder with `request.txt`; `made.folio` and `log.txt` go there.
/// `FOLIO_JOBS_MODEL` is a model of Claude.
///
/// `cargo test -p folio real_assistant_makes_a_folio -- --ignored --nocapture`
#[gpui_kit::test]
#[ignore = "sends a request to Anthropic with the account on this computer"]
fn real_assistant_makes_a_folio(cx: &mut TestAppContext) {
    let Some(folder) = std::env::var_os("FOLIO_JOB").map(PathBuf::from) else {
        return;
    };
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let path = folder.join("made.folio");
    let _ = fs::remove_file(&path);
    folio_package::Folio::create(&path, "").unwrap();
    let mut package = sheet_format::Package::open(&path).unwrap();
    package.tabs = sheet_view::new_sheets();
    package.save(Default::default()).unwrap();
    let mut folio = folio_package::Folio::open(&path).unwrap();
    let slides = slide_format::NEW.as_bytes();
    folio.add_slides("Presentation 1", slides).unwrap();
    open_document(cx, window, &workspace, &dunce::canonicalize(&path).unwrap());
    connect_program(cx, window, &workspace, Provider::Claude);
    let choice = shell::agent::Choice {
        model: std::env::var("FOLIO_JOBS_MODEL").ok(),
        ..Default::default()
    };
    update(cx, window, &workspace, |workspace, window, cx| {
        let choose = |settings: &mut crate::preferences::Settings| {
            settings.assistants.choose(Provider::Claude, choice)
        };
        workspace.change_settings(choose, window, cx);
    });
    let request = fs::read_to_string(folder.join("request.txt")).unwrap();
    ask(cx, window, &workspace, &request);
    wait_until(cx, &workspace, 1200, |chat| !chat.working);
    let mut log = String::new();
    cx.read(|cx| {
        for entry in &talk(&workspace, cx).conversation.entries {
            log += &match entry {
                Entry::Step {
                    action,
                    state,
                    problem,
                    ..
                } => format!("{state:?} {action:?} {}", problem.as_deref().unwrap_or("")),
                Entry::Reply(text) | Entry::Activity(text) | Entry::Error(text) => text.to_string(),
                Entry::Thought { text, .. } => format!("({text})"),
                Entry::User { .. } => continue,
            };
            log.push('\n');
        }
    });
    let suggested = active(cx, &workspace, |view, cx| {
        let open = view.suggestions.open(view.editor.read(cx));
        open.map(|(_, item)| format!("? {}: {} > {}\n", item.title, item.before, item.after))
            .collect::<String>()
    });
    fs::write(folder.join("log.txt"), log + &suggested).unwrap();
    let suggests = !suggested.is_empty();
    if suggests {
        click(cx, window, ("accept-all-changes", usize::MAX));
    }
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
}
