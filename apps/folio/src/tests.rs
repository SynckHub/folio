use folio_editor::Selection;
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, Context, Entity, EntityInputHandler, Focusable, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point,
    TestAppContext, Window, WindowBounds, WindowOptions, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use shell::{
    panels::SidebarSide,
    settings::{Appearance, InterfaceFont, InterfaceSize},
};

use crate::{
    commands::{self, Command},
    documents::Mode,
    l10n::tr,
    metrics,
    preferences::{DocumentFont, PageMargins, ReadingWidth, Recent, Settings, SettingsFile},
    tabs::TabId,
    workspace::{Overlay, Panel, Ribbon, Workspace},
};

mod agent;
mod as_a_user;
mod command_icons;
mod design_system;
mod diagnostics;
mod dictation;
mod everyday_writing;
mod explorer_actions;
mod file_review;
#[cfg(debug_assertions)]
mod folio_numbering;
mod footnote;
mod images;
mod insert;
#[cfg(all(target_os = "macos", feature = "layout-capture"))]
mod interaction_frames;
mod keyboard_paths;
mod office_files;
mod output_beside;
mod panel_places;
#[cfg(target_os = "macos")]
mod peek;
mod printing;
#[cfg(target_os = "macos")]
mod production_audit;
mod review;
pub(crate) mod ribbon;
mod rooms;
pub(crate) mod save_recovery;
mod sending;
mod session;
mod settings_window;
mod sheets;
mod slides;
mod statistics;
mod terms;
mod tracking;
mod whole_folio;

#[cfg(debug_assertions)]
#[gpui_kit::test]
fn rich_text_footnotes_follow_print_order_and_live_edits_in_other_documents(
    cx: &mut TestAppContext,
) {
    use crate::documents::DocumentResources;
    use folio_package::{Folio, FolioDocument};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Notes.folio");
    let main = "Main[footnote: Main note.].\n";
    let annex = "Annex[footnote: Annex note.].\n";
    let mut folio = Folio::create(&path, main).unwrap();
    let documents = [
        folio.documents()[0].clone(),
        FolioDocument::new("annex.fdoc".into()).unwrap(),
    ];
    folio
        .write_documents(&documents, &[("annex.fdoc", annex.as_bytes())], None)
        .unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let annex_id = update(cx, window, &workspace, |workspace, window, cx| {
        let id = workspace
            .open_folio_document(&path, "annex.fdoc", window, cx)
            .unwrap();
        workspace.activate(id, window, cx);
        id
    });
    let check = |cx: &mut TestAppContext, number| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.active_id(), Some(annex_id));
            let view = workspace.tabs.get(annex_id).unwrap().read(cx);
            let editor = view.editor.read(cx);
            assert_eq!(editor.bytes(), annex.as_bytes());
            assert_eq!(editor.feedback_formatted_line(0), format!("Annex{number}."));
            let resources = DocumentResources::open(view.location.as_ref()).unwrap();
            let sources = workspace
                .output_sources(view, cx)
                .parse(&editor.snapshot().text(), &resources)
                .unwrap();
            let input: Vec<_> = sources
                .iter()
                .map(|(file, doc)| (file.as_deref(), doc))
                .collect();
            let print = folio_print::layout_documents(&input, &resources).unwrap();
            assert_eq!(print.lines(1)[0].text, format!("Annex{number}."));
            assert!(
                print
                    .lines(1)
                    .iter()
                    .any(|line| line.text == format!("{number}. Annex note."))
            );
        });
    };
    check(cx, 2);
    update(cx, window, &workspace, |workspace, window, cx| {
        let main_id = workspace
            .open_folio_document(&path, "text.fdoc", window, cx)
            .unwrap();
        let editor = workspace.tabs.get(main_id).unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(
                editor.replace_source_range(0..0, "New[footnote: New note.].\n\n", window, cx,)
            );
        });
    });
    check(cx, 3);
    assert_eq!(Folio::open(&path).unwrap().main_text().unwrap(), main);
}

pub(crate) fn open_workspace(
    cx: &mut TestAppContext,
    directory: &Path,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let directory = directory.to_owned();
    let opened = cx.update(|cx| {
        if !cx.has_global::<Settings>() {
            gpui_kit::init(cx);
            folio_editor::bind_keys(cx);
            sheet_view::init(cx);
        }
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1000.), px(720.)),
                })),
                ..Default::default()
            },
            cx,
            move |window, cx| cx.new(|cx| Workspace::new(directory, window, cx)),
        )
    });
    let (window, workspace) = cx.foreground_executor().block_test(opened).unwrap();
    cx.update(|cx| {
        window
            .update(cx, |_, window, cx| window.render_frame(cx))
            .unwrap();
        (window, workspace)
    })
}

pub(crate) fn update<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    apply: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| {
        workspace.update(cx, |workspace, cx| apply(workspace, window, cx))
    })
    .unwrap()
}

fn flush_settings(cx: &mut TestAppContext) {
    cx.read(SettingsFile::flush);
    cx.executor().advance_clock(Duration::from_millis(25));
    cx.run_until_parked();
}

fn fixture(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = directory.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    if path.extension().is_some_and(|ext| ext == "folio") {
        folio_package::Folio::create(&path, std::str::from_utf8(bytes).unwrap()).unwrap();
    } else {
        fs::write(&path, bytes).unwrap();
    }
    dunce::canonicalize(path).unwrap()
}

pub(crate) fn folio_entries(path: &Path) -> Vec<(String, Vec<u8>)> {
    use std::io::Read as _;
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .map(|index| {
            let mut entry = zip.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

pub(crate) fn folio_entry(path: &Path, name: &str) -> Vec<u8> {
    use std::io::Read as _;
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    let mut entry = zip.by_name(name).unwrap();
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    bytes
}

fn write_folio_text(path: &Path, source: &[u8]) {
    folio_package::Folio::open(path)
        .unwrap()
        .write_main_text(source)
        .unwrap();
}

/// The fields of one file, `fields/deal.json`.
pub(crate) fn deal(bytes: &[u8]) -> folio_format::Fields {
    folio_format::Fields::from_entries([("fields/deal.json", bytes)]).unwrap()
}

fn write_folio_fields(path: &Path, fields: &folio_format::Fields) {
    folio_package::Folio::open(path)
        .unwrap()
        .write_fields(fields)
        .unwrap();
}

#[gpui_kit::test]
fn ribbon_collapse_shortcut_persists_and_selecting_a_tab_expands_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.md", b"draft");
    let data = directory.path().join("data");
    let settings_path = data.join("settings.json");
    let saved = |cx: &mut TestAppContext| {
        flush_settings(cx);
        Settings::parse(&fs::read_to_string(&settings_path).unwrap()).unwrap()
    };
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    cx.read(|cx| assert!(!cx.global::<Settings>().ribbon_collapsed));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ribbon-card").is_some());
    })
    .unwrap();

    let shortcut = if cfg!(target_os = "macos") {
        "cmd-alt-r"
    } else {
        "ctrl-f1"
    };
    cx.simulate_keystrokes(window, shortcut);
    cx.read(|cx| assert!(cx.global::<Settings>().ribbon_collapsed));
    assert!(saved(cx).ribbon_collapsed);

    let (reopened, workspace) = open_workspace(cx, &data);
    open_document(cx, reopened, &workspace, &path);
    cx.read(|cx| assert!(cx.global::<Settings>().ribbon_collapsed));
    cx.update_window(reopened, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ribbon-card").is_none());
    })
    .unwrap();
    cx.dispatch_action(reopened, commands::ShowInsertRibbon);
    cx.read(|cx| {
        assert!(workspace.read(cx).ribbon == Ribbon::Insert);
        assert!(!cx.global::<Settings>().ribbon_collapsed);
    });
    assert!(!saved(cx).ribbon_collapsed);
    cx.update_window(reopened, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ribbon-card").is_some());
    })
    .unwrap();
}

#[gpui_kit::test]
fn line_spacing_commands_change_editor_preferences(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, directory.path());
    for (command, spacing) in Command::LINE_SPACINGS {
        cx.update_window(window, |_, window, cx| {
            window.dispatch_action(command.action(), cx)
        })
        .unwrap();
        cx.read(|cx| {
            assert_eq!(
                cx.global::<Settings>().rich_text_line_spacing,
                Some(*spacing)
            )
        });
        flush_settings(cx);
        let saved = fs::read_to_string(directory.path().join("settings.json")).unwrap();
        assert_eq!(
            Settings::parse(&saved).unwrap().rich_text_line_spacing,
            Some(*spacing)
        );
    }
    cx.dispatch_action(window, commands::LineSpacingPage);
    cx.read(|cx| assert_eq!(cx.global::<Settings>().rich_text_line_spacing, None));
}

#[gpui_kit::test]
fn the_text_zoom_shapes_the_text_with_full_rows(cx: &mut TestAppContext) {
    use gpui_kit::{EntityInputHandler, TextRun, font};

    let directory = tempfile::tempdir().unwrap();
    let text = "First paragraph.";
    let source = format!("{text}\n\nSecond paragraph.");
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.update(|cx| crate::preferences::register_fonts(cx).unwrap());
    open_document(cx, window, &workspace, &path);

    // Wide enough for the whole page, so that its margins are as chosen.
    cx.simulate_window_resize(window, gpui_kit::size(px(1600.), px(900.)));
    let check = |cx: &mut TestAppContext, family, font_size, spacing, zoom: f32| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let page = window.find("picture-drop-target").bounds();
            let editor = workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .editor
                .clone();
            let run = TextRun {
                len: text.len(),
                font: font(family),
                color: gpui_kit::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window
                .text_system()
                .shape_line(text.into(), px(font_size), &[run], None);
            editor.update(cx, |editor, cx| {
                let first = editor
                    .bounds_for_range(0..text.len(), page, window, cx)
                    .unwrap();
                let blank_at = text.len() + 1;
                let blank = editor
                    .bounds_for_range(blank_at..blank_at, page, window, cx)
                    .unwrap();
                let last = editor
                    .bounds_for_range(blank_at + 1..blank_at + 2, page, window, cx)
                    .unwrap();
                let height = px(font_size * spacing);
                // The margin of the sides is above the text too, below the desk.
                assert!((first.top() - page.top() - px(48. * zoom + 8.)).abs() < px(0.01));
                assert!((first.size.width - shaped.width).abs() < px(0.01));
                assert!((first.size.height - height).abs() < px(0.01));
                assert!((blank.size.height - height).abs() < px(0.01));
                assert!((blank.top() - first.top() - height).abs() < px(0.01));
                assert!((last.top() - blank.top() - height).abs() < px(0.01));
            });
        })
        .unwrap();
    };

    // As on the page: Arial at 12 points.
    check(cx, "Liberation Sans", 16., 1.25, 1.);
    cx.dispatch_action(window, commands::LineSpacing100);
    check(cx, "Liberation Sans", 16., 1.0, 1.);
    cx.dispatch_action(window, commands::LineSpacingRoomy);
    check(cx, "Liberation Sans", 16., 1.65, 1.);
    cx.dispatch_action(window, commands::ZoomIn);
    check(cx, "Liberation Sans", 17.6, 1.65, 1.1);
    cx.dispatch_action(window, commands::ActualSize);
    // It follows the page setup of the document.
    update(cx, window, &workspace, |workspace, _, cx| {
        workspace.tabs.active().unwrap().update(cx, |view, cx| {
            view.commit_field("font", "Calibri", cx);
            view.commit_field("font_size", "10.5", cx);
            view.commit_field("line_spacing", "2", cx);
        });
    });
    check(cx, "Carlito", 14., 1.65, 1.);
    cx.dispatch_action(window, commands::LineSpacingPage);
    check(cx, "Carlito", 14., 2.5, 1.);
    cx.dispatch_action(window, commands::ShowPlainText);
    check(cx, "JetBrains Mono", 11. * 96. / 72., 1.5, 1.);
    cx.dispatch_action(window, commands::ZoomIn);
    check(cx, "JetBrains Mono", 11. * 96. / 72. * 1.1, 1.5, 1.1);
}

#[gpui_kit::test]
fn file_properties_tracks_the_active_document_and_unsaved_drafts(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"draft");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(window, commands::Properties);
    cx.read(|cx| assert!(workspace.read(cx).tabs.active_tab().is_none()));

    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::Properties);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        let id = tabs.active_id().unwrap();
        assert_eq!(tabs.active_tab(), Some(TabId::Properties(id)));
        assert_eq!(
            tabs.properties(id).unwrap().facts.path.as_deref(),
            Some(path.as_path())
        );
    });
    cx.dispatch_action(window, commands::CloseTab);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(tabs.active_tab(), tabs.active_id().map(TabId::Document));
    });

    cx.dispatch_action(window, commands::NewDocument);
    cx.dispatch_action(window, commands::Properties);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        let id = tabs.active_id().unwrap();
        assert_eq!(tabs.active_tab(), Some(TabId::Properties(id)));
        assert!(tabs.properties(id).unwrap().facts.path.is_none());
    });
}

#[gpui_kit::test]
fn opens_switches_reorders_and_reuses_document_tabs(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let first = fixture(directory.path(), "First.folio", b"first");
    let second = fixture(directory.path(), "Second.folio", b"second");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let (first_tab, second_tab) = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(first.clone(), window, cx);
        let first = workspace.tabs.active_id().unwrap();
        workspace.open_path(second.clone(), window, cx);
        let second = workspace.tabs.active_id().unwrap();
        assert_ne!(first, second);
        (first, second)
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let before = window.find(("tab", first_tab));
        assert_eq!(before.role(), Some(gpui_kit::Role::Tab));
        assert_eq!(before.selected(), Some(false));
        window.click(("tab", first_tab), cx);
        assert_eq!(workspace.read(cx).tabs.active_id(), Some(first_tab));
        window.drag_to(("tab", first_tab), ("tab", second_tab), cx);
        assert_eq!(workspace.read(cx).tabs.entries()[1].entity_id(), first_tab);
        window.render_frame(cx);
        let after = window.find(("tab", first_tab));
        assert_eq!(after.path(), before.path());
        assert_eq!(after.selected(), Some(true));
    })
    .unwrap();

    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(second, window, cx);
        assert_eq!(workspace.tabs.entries().len(), 2);
        assert_eq!(workspace.tabs.active_id(), Some(second_tab));
    });
    cx.dispatch_action(window, commands::ShowPlainText);
    cx.dispatch_action(window, commands::Back);
    cx.read(|cx| {
        let active = workspace.read(cx).tabs.active().unwrap();
        assert_eq!(active.entity_id(), second_tab);
        assert!(active.read(cx).mode == Mode::RichText);
    });
    cx.dispatch_action(window, commands::Back);
    cx.read(|cx| assert_eq!(workspace.read(cx).tabs.active_id(), Some(first_tab)));
    cx.dispatch_action(window, commands::Forward);
    cx.read(|cx| assert_eq!(workspace.read(cx).tabs.active_id(), Some(second_tab)));
}

#[gpui_kit::test]
fn tab_row_navigation_buttons_follow_history(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let first = fixture(directory.path(), "First.md", b"first");
    let second = fixture(directory.path(), "Second.md", b"second");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let check_buttons = |cx: &mut TestAppContext, back_disabled, forward_disabled| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("folio::Back").disabled(), back_disabled);
            assert_eq!(window.find("folio::Forward").disabled(), forward_disabled);
        })
        .unwrap();
    };
    check_buttons(cx, Some(true), Some(true));
    open_document(cx, window, &workspace, &first);
    check_buttons(cx, Some(true), Some(true));
    open_document(cx, window, &workspace, &second);
    check_buttons(cx, None, Some(true));

    click(cx, window, "folio::Back");
    let active_path = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .path()
                .unwrap()
                .to_owned()
        })
    };
    assert_eq!(active_path(cx), first);
    check_buttons(cx, Some(true), None);
    click(cx, window, "folio::Forward");
    assert_eq!(active_path(cx), second);
    check_buttons(cx, None, Some(true));

    cx.dispatch_action(window, commands::CloseTab);
    assert_eq!(active_path(cx), first);
    check_buttons(cx, Some(true), Some(true));
}

#[gpui_kit::test]
fn dirty_close_cancel_save_and_discard_use_the_editor(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = b"\xef\xbb\xbfFirst\r\nSecond\n";
    let path = fixture(directory.path(), "Draft.md", source);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::Save);
    assert_eq!(fs::read(&path).unwrap(), source);

    cx.simulate_input(window, "x");
    cx.dispatch_action(window, commands::CloseTab);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).tabs.active().unwrap().read(cx).dirty));

    cx.dispatch_action(window, commands::CloseTab);
    cx.simulate_prompt_answer(&tr("save"));
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).tabs.entries().is_empty()));
    let changed = b"\xef\xbb\xbfxFirst\r\nSecond\n";
    assert_eq!(fs::read(&path).unwrap(), changed);

    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "y");
    cx.dispatch_action(window, commands::CloseTab);
    cx.simulate_prompt_answer(&tr("discard"));
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).tabs.entries().is_empty()));
    assert_eq!(fs::read(path).unwrap(), changed);
}

#[gpui_kit::test]
fn restart_waits_for_quit_confirmation(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};

    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.md", b"draft");
    let data = directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "x");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let recovery = data.join("Recovery");
    assert_eq!(fs::read_dir(&recovery).unwrap().count(), 1);

    let launched = Rc::new(Cell::new(false));
    update(cx, window, &workspace, |workspace, _, cx| {
        workspace.update = Some(crate::restart::Update::at(std::env::current_exe().unwrap()));
        let launched = launched.clone();
        workspace.restart_mock = Some(Box::new(move || launched.set(true)));
        cx.notify();
    });
    click(cx, window, "restart-to-update");
    assert!(cx.has_pending_prompt());
    assert!(!launched.get());
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    assert!(!launched.get());
    cx.read(|cx| assert!(workspace.read(cx).tabs.active().unwrap().read(cx).dirty));
    assert_eq!(fs::read(&path).unwrap(), b"draft");
    assert_eq!(fs::read_dir(&recovery).unwrap().count(), 1);

    click(cx, window, "restart-to-update");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("save"));
    cx.run_until_parked();
    assert!(launched.get());
    cx.read(|cx| assert!(workspace.read(cx).update.is_none()));
    assert_eq!(fs::read(path).unwrap(), b"xdraft");
    assert_eq!(fs::read_dir(recovery).unwrap().count(), 0);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn the_dock_does_not_end_folio_with_unsaved_work(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.md", b"draft");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "x");
    let may_quit = |cx: &mut TestAppContext| {
        let answer = update(cx, window, &workspace, |workspace, window, cx| {
            workspace.may_quit(window, cx)
        });
        cx.run_until_parked();
        answer
    };
    for asked_before in [false, true] {
        assert!(!may_quit(cx));
        assert!(cx.has_pending_prompt());
        // While it asks, the answer is still no, and it asks once.
        assert!(!may_quit(cx));
        let answer = if asked_before { "save" } else { "cancel" };
        cx.simulate_prompt_answer(&tr(answer));
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        let saved: &[u8] = if asked_before { b"xdraft" } else { b"draft" };
        assert_eq!(fs::read(&path).unwrap(), saved);
    }
    assert!(may_quit(cx));
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn a_build_that_was_not_released_says_it_does_not_update(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        assert!(!workspace.update_ready(cx));
        workspace.run(Command::CheckForUpdates, window, cx);
        assert_eq!(workspace.status, Some(tr("update-not-released")));
    });
}

#[gpui::test]
fn the_answer_to_a_check_for_updates_leaves_when_it_is_no_longer_true(cx: &mut TestAppContext) {
    use shell::updates::Status;

    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let release = cx.new(|_| Status::Idle);
    update(cx, window, &workspace, |_, _, cx| {
        shell::updates::show(
            &release,
            |workspace: &mut Workspace| &mut workspace.status,
            cx,
        )
    });
    let mut now = |status: Status| {
        release.update(cx, |current, cx| {
            *current = status;
            cx.notify();
        });
        cx.run_until_parked();
        cx.read(|cx| workspace.read(cx).status.clone())
    };
    assert_eq!(now(Status::Checking), Some(tr("update-checking")));
    let downloading = Status::Downloading { asked: true };
    assert_eq!(now(downloading), Some(tr("update-downloading")));
    assert_eq!(now(Status::Ready), None);
    // Another message is not the update's to clear.
    workspace.update(cx, |workspace, _| workspace.status = Some("Other".into()));
    release.update(cx, |status, cx| {
        *status = Status::Idle;
        cx.notify();
    });
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(workspace.read(cx).status, Some("Other".into())));
}

pub(crate) fn open_document(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    path: &Path,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        workspace.open_path(path.to_owned(), window, cx);
    });
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn assert_document(
    cx: &mut TestAppContext,
    workspace: &Entity<Workspace>,
    bytes: &[u8],
    selection: Selection,
    dirty: bool,
) {
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let editor = view.editor.read(cx);
        assert_eq!(editor.bytes(), bytes);
        assert_eq!(editor.selections(), [selection]);
        assert_eq!(view.dirty, dirty);
        if view.is_plain_file() {
            assert!(view.syntax.document.source().is_empty());
        } else {
            assert_eq!(view.syntax.document.source(), editor.snapshot().text());
        }
    });
}

pub(super) fn click(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    id: impl Into<gpui_kit::ElementId>,
) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn typing_save_and_undo_preserve_lf_crlf_and_bom(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    for (i, (source, changed)) in [
        (
            b"First\nSecond\n".as_slice(),
            b"xFirst\nSecond\n".as_slice(),
        ),
        (b"First\r\nSecond\r\n", b"xFirst\r\nSecond\r\n"),
        (
            b"\xef\xbb\xbfFirst\r\nSecond\r\n",
            b"\xef\xbb\xbfxFirst\r\nSecond\r\n",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let path = fixture(directory.path(), &format!("Draft {i}.md"), source);
        open_document(cx, window, &workspace, &path);
        cx.update_window(window, |_, window, cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert!(view.editor.focus_handle(cx).is_focused(window));
        })
        .unwrap();
        assert_document(cx, &workspace, source, Selection::caret(0), false);
        cx.simulate_input(window, "x");
        assert_document(cx, &workspace, changed, Selection::caret(1), true);
        cx.dispatch_action(window, commands::Undo);
        assert_document(cx, &workspace, source, Selection::caret(0), false);
        cx.dispatch_action(window, commands::Redo);
        assert_document(cx, &workspace, changed, Selection::caret(1), true);
        cx.dispatch_action(window, commands::Save);
        assert_eq!(fs::read(&path).unwrap(), changed);
        assert_document(cx, &workspace, changed, Selection::caret(1), false);
        cx.dispatch_action(window, commands::CloseTab);
        open_document(cx, window, &workspace, &path);
        assert_document(cx, &workspace, changed, Selection::caret(0), false);
    }
}

#[gpui_kit::test]
fn save_dialog_defaults_to_folio_and_save_as_keeps_original(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(window, commands::NewDocument);
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.simulate_input(window, "draft");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(directory.path().join("Original")));
    cx.run_until_parked();
    assert_eq!(
        folio_entry(&directory.path().join("Original.folio"), "text.fdoc"),
        b"draft"
    );

    cx.simulate_input(window, " copy");
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-shift-s"
    } else {
        "ctrl-shift-s"
    };
    cx.simulate_keystrokes(window, shortcut);
    cx.simulate_new_path_selection(|_| Some(directory.path().join("Copy.folio")));
    cx.run_until_parked();
    assert_eq!(
        folio_entry(&directory.path().join("Copy.folio"), "text.fdoc"),
        b"draft copy"
    );
    assert_eq!(
        folio_entry(&directory.path().join("Original.folio"), "text.fdoc"),
        b"draft"
    );
}

#[gpui_kit::test]
fn external_changes_reload_offer_keep_mine_and_undo_reload(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"original");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let check_disk =
        |cx: &mut TestAppContext| update(cx, window, &workspace, Workspace::check_documents);
    write_folio_text(&path, b"first disk revision");
    check_disk(cx);
    assert_document(
        cx,
        &workspace,
        b"first disk revision",
        Selection::caret(0),
        false,
    );
    cx.simulate_input(window, "mine ");
    write_folio_text(&path, b"second disk revision");
    check_disk(cx);
    click(cx, window, "keep-mine");
    assert_document(
        cx,
        &workspace,
        b"mine first disk revision",
        Selection::caret(5),
        true,
    );
    assert_eq!(folio_entry(&path, "text.fdoc"), b"second disk revision");

    let new = b"third disk revision\n";
    write_folio_text(&path, new);
    check_disk(cx);
    click(cx, window, "reload-disk");
    assert_document(cx, &workspace, new, Selection::caret(5), false);
    cx.dispatch_action(window, commands::Undo);
    assert_document(
        cx,
        &workspace,
        b"mine first disk revision",
        Selection::caret(5),
        true,
    );
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, &workspace, new, Selection::caret(5), false);

    fs::remove_file(&path).unwrap();
    check_disk(cx);
    assert_document(cx, &workspace, new, Selection::caret(5), true);
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&path, "text.fdoc"), new);
    assert_document(cx, &workspace, new, Selection::caret(5), false);
}

#[gpui_kit::test]
fn crash_recovery_restores_exact_bytes_alongside_a_damaged_draft(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let path = directory.path().join("Draft.folio");
    let original = "on disk\n\tאe\u{301}🧑🏽‍⚖️\u{a0}\nlast line";
    let recovered = original.replace("on disk", "recovered on disk");
    folio_package::Folio::create(&path, original).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "recovered ");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(fs::read_dir(data.join("Recovery")).unwrap().count(), 1);
    let broken = data.join("Recovery/broken.json");
    fs::write(&broken, b"{").unwrap();
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(workspace);
    cx.run_until_parked();

    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, Workspace::prompt_for_recovery);
    cx.read(|cx| {
        assert!(matches!(
            workspace.read(cx).overlay,
            Some(Overlay::Recovery(_))
        ))
    });
    click(cx, window, ("restore-draft", 0_usize));
    assert_document(
        cx,
        &workspace,
        recovered.as_bytes(),
        Selection::caret(0),
        true,
    );
    assert_eq!(folio_entry(&path, "text.fdoc"), original.as_bytes());
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&path, "text.fdoc"), recovered.as_bytes());
    cx.read(|cx| assert_eq!(cx.global::<Recent>().documents, [path]));
    assert_eq!(fs::read_dir(data.join("Recovery")).unwrap().count(), 1);
    assert_eq!(fs::read(broken).unwrap(), b"{");
}

#[gpui_kit::test]
fn all_drafts_are_discarded_only_after_a_yes(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    for name in ["One.md", "Two.md", "Three.md"] {
        let path = fixture(directory.path(), name, b"text");
        open_document(cx, window, &workspace, &path);
        cx.simulate_input(window, "x");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(workspace);
    cx.run_until_parked();

    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, Workspace::prompt_for_recovery);
    let kept = || fs::read_dir(data.join("Recovery")).unwrap().count();
    click(cx, window, "discard-all-drafts");
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    assert_eq!(kept(), 3);
    click(cx, window, "discard-all-drafts");
    cx.simulate_prompt_answer(&tr("discard-all-drafts"));
    cx.run_until_parked();
    assert_eq!(kept(), 0);
    cx.read(|cx| assert!(workspace.read(cx).overlay.is_none()));
}

#[gpui_kit::test]
fn continuous_typing_does_not_postpone_recovery(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let path = fixture(directory.path(), "Draft.txt", b"tail\r\n");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    let recovery = data.join("Recovery");
    for (count, expected) in [(4, None), (1, Some(5)), (4, Some(5)), (1, Some(10))] {
        for _ in 0..count {
            cx.simulate_input(window, "é");
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
        }
        let drafts = crate::recovery::load(&recovery).unwrap();
        assert_eq!(drafts.records.len(), usize::from(expected.is_some()));
        if let Some(expected) = expected {
            assert_eq!(
                drafts.records[0].1.source,
                format!("{}tail\r\n", "é".repeat(expected))
            );
        }
        assert_eq!(fs::read(&path).unwrap(), b"tail\r\n");
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn external_same_length_edit_with_restored_mtime_blocks_save(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.txt", b"original\r\n");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "mine ");
    let original_mtime = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, b"external\r\n").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(original_mtime)
        .unwrap();
    cx.dispatch_action(window, commands::Save);
    assert_document(
        cx,
        &workspace,
        b"mine original\r\n",
        Selection::caret(5),
        true,
    );
    assert_eq!(fs::read(&path).unwrap(), b"external\r\n");
    cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap();
        assert!(tab.read(cx).conflict.is_some());
    });
}

#[gpui_kit::test]
fn find_next_and_replace_all_are_wired_to_the_buffer(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.md", b"one ONE two one");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-h"
    } else {
        "ctrl-h"
    };
    cx.simulate_keystrokes(window, shortcut);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("one", cx);
    })
    .unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.search_for("one", Some("three"), window, cx);
    });
    cx.run_until_parked();
    assert_document(
        cx,
        &workspace,
        b"one ONE two one",
        Selection { anchor: 0, head: 3 },
        false,
    );
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(&*view.find.as_ref().unwrap().matches, &[0..3, 4..7, 12..15]);
    });
    // The query field retains keyboard focus after selecting a result.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    assert_document(
        cx,
        &workspace,
        b"one ONE two one",
        Selection { anchor: 4, head: 7 },
        false,
    );
    for (action, selected) in [(Command::Back, 0), (Command::Forward, 4)] {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(action, window, cx)
        });
        assert_document(
            cx,
            &workspace,
            b"one ONE two one",
            Selection {
                anchor: selected,
                head: selected + 3,
            },
            false,
        );
    }
    click(cx, window, "replace-all-matches");
    assert_document(
        cx,
        &workspace,
        b"three three two three",
        Selection {
            anchor: 6,
            head: 11,
        },
        true,
    );
    cx.dispatch_action(window, commands::Undo);
    assert_document(
        cx,
        &workspace,
        b"one ONE two one",
        Selection { anchor: 4, head: 7 },
        false,
    );
    cx.dispatch_action(window, commands::Redo);
    assert_document(
        cx,
        &workspace,
        b"three three two three",
        Selection {
            anchor: 6,
            head: 11,
        },
        true,
    );
}

#[gpui_kit::test]
fn replace_current_collapses_the_selection_and_is_undoable(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.md", b"one one");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    };
    cx.simulate_keystrokes(window, shortcut);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("one", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.dispatch_action(window, commands::Replace);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.search_for("one", Some("one two"), window, cx);
    });
    click(cx, window, "replace-match");
    assert_document(cx, &workspace, b"one two one", Selection::caret(7), true);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(45));
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.find.as_ref().unwrap().selected, 1);
    });
    cx.dispatch_action(window, commands::Undo);
    assert_document(
        cx,
        &workspace,
        b"one one",
        Selection { anchor: 0, head: 3 },
        false,
    );
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, &workspace, b"one two one", Selection::caret(7), true);
}

#[gpui_kit::test]
fn find_and_replace_use_current_matches_before_the_debounce_finishes(cx: &mut TestAppContext) {
    for name in ["Draft.md", "Draft.folio"] {
        let directory = tempfile::tempdir().unwrap();
        let path = fixture(directory.path(), name, b"one one one");
        let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
        open_document(cx, window, &workspace, &path);
        cx.dispatch_action(window, commands::Replace);
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.search_for("one", Some("term"), window, cx);
        });
        cx.run_until_parked();
        let first = Selection { anchor: 0, head: 3 };
        assert_document(cx, &workspace, b"one one one", first, false);
        click(cx, window, "replace-match");
        assert_document(cx, &workspace, b"term one one", Selection::caret(4), true);
        click(cx, window, "find-next");
        let second = Selection { anchor: 5, head: 8 };
        assert_document(cx, &workspace, b"term one one", second, true);
        click(cx, window, "replace-match");
        assert_document(cx, &workspace, b"term term one", Selection::caret(9), true);
        click(cx, window, "replace-match");
        assert_document(
            cx,
            &workspace,
            b"term term term",
            Selection::caret(14),
            true,
        );
        for (text, selection, dirty) in [
            (b"term term one".as_slice(), Selection::caret(9), true),
            (b"term one one".as_slice(), second, true),
            (b"one one one".as_slice(), first, false),
        ] {
            cx.dispatch_action(window, commands::Undo);
            assert_document(cx, &workspace, text, selection, dirty);
        }
        for (text, caret) in [
            (b"term one one".as_slice(), 4),
            (b"term term one".as_slice(), 9),
            (b"term term term".as_slice(), 14),
        ] {
            cx.dispatch_action(window, commands::Redo);
            assert_document(cx, &workspace, text, Selection::caret(caret), true);
        }
    }
}

#[gpui_kit::test]
fn rich_find_leaves_labels_out_of_replace_all(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = b"#. Sale {#sale}\nTerms";
    let path = fixture(directory.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::Replace);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.search_for("sale", Some("Transfer"), window, cx);
    });
    cx.run_until_parked();
    let before = Selection { anchor: 3, head: 7 };
    assert_document(cx, &workspace, source, before, false);
    click(cx, window, "replace-all-matches");
    let result = b"#. Transfer {#sale}\nTerms";
    let after = Selection {
        anchor: 3,
        head: 11,
    };
    assert_document(cx, &workspace, result, after, true);
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, &workspace, source, before, false);
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, &workspace, result, after, true);

    cx.dispatch_action(window, commands::ShowPlainText);
    click(cx, window, "find-next");
    assert_document(
        cx,
        &workspace,
        result,
        Selection {
            anchor: 14,
            head: 18,
        },
        true,
    );
}

#[gpui_kit::test]
fn rich_find_goes_through_bold_and_links(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = b"The **Selling** Shareholder\n| the selling *share*holder |\nA [selling shareholder](https://a.example) sells";
    let path = fixture(directory.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::Replace);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.search_for("selling shareholder", Some("Owner"), window, cx);
    });
    cx.run_until_parked();
    let before = Selection {
        anchor: 6,
        head: 27,
    };
    assert_document(cx, &workspace, source, before, false);
    click(cx, window, "replace-match");
    let one = b"The **Owner**\n| the selling *share*holder |\nA [selling shareholder](https://a.example) sells";
    assert_document(cx, &workspace, one, Selection::caret(11), true);
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, &workspace, source, before, false);
    cx.run_until_parked();
    click(cx, window, "replace-all-matches");
    let all = b"The **Owner**\n| the Owner |\nA [Owner](https://a.example) sells";
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        let text = view.editor.read(cx).bytes();
        assert_eq!(String::from_utf8_lossy(&text), String::from_utf8_lossy(all));
    });
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, &workspace, source, before, false);
}

#[gpui_kit::test]
fn outline_navigates_to_the_heading(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = b"# Agreement\n\nNames\n\n## Terms\n\n1. Payment";
    let path = fixture(directory.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-shift-l"
    } else {
        "ctrl-shift-l"
    };
    cx.simulate_keystrokes(window, shortcut);
    click(cx, window, ("outline-entry", 20_usize));
    assert_document(cx, &workspace, source, Selection::caret(20), false);
    cx.dispatch_action(window, commands::Back);
    assert_document(cx, &workspace, source, Selection::caret(0), false);
    cx.dispatch_action(window, commands::Forward);
    assert_document(cx, &workspace, source, Selection::caret(20), false);
}

#[gpui_kit::test]
fn command_or_control_click_follows_a_cross_reference_and_go_restores_its_origin(
    cx: &mut TestAppContext,
) {
    use gpui_kit::test::ClickOptions;
    let directory = tempfile::tempdir().unwrap();
    let source = b"[Follow the clause](#target)

#. Terms {#target}
";
    let target = b"[Follow the clause](#target)

"
    .len();
    let path = fixture(directory.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let origin = Selection { anchor: 8, head: 3 };
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![origin], window, cx)
        });
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let offset = editor_click_offset(&workspace, 1..7, window, cx);
        window.click_with_options(
            "picture-drop-target",
            ClickOptions::new()
                .with_offset(offset)
                .with_modifiers(Modifiers {
                    platform: cfg!(target_os = "macos"),
                    control: cfg!(target_os = "windows"),
                    ..Modifiers::none()
                }),
            cx,
        );
    })
    .unwrap();
    assert_document(cx, &workspace, source, Selection::caret(target), false);
    cx.dispatch_action(window, commands::Back);
    assert_document(cx, &workspace, source, origin, false);
    cx.dispatch_action(window, commands::Forward);
    assert_document(cx, &workspace, source, Selection::caret(target), false);
}

fn editor_click_offset(
    workspace: &Entity<Workspace>,
    range: Range<usize>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Point<gpui_kit::Pixels> {
    let target = window.find("picture-drop-target").bounds();
    let editor = workspace
        .read(cx)
        .tabs
        .active()
        .unwrap()
        .read(cx)
        .editor
        .clone();
    let text = editor.update(cx, |editor, cx| {
        editor.bounds_for_range(range, target, window, cx).unwrap()
    });
    text.center() - target.origin
}

#[gpui_kit::test]
fn outline_shortcuts_keep_focus_and_move_the_selected_clause(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = b"#. Parent\n#. Child";
    let path = fixture(directory.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowOutline);
    click(cx, window, ("outline-entry", 10_usize));
    update(cx, window, &workspace, |workspace, window, _| {
        assert!(workspace.outline_focus.is_focused(window));
    });
    let up = if cfg!(target_os = "macos") {
        "ctrl-alt-up"
    } else {
        "alt-up"
    };
    let down = if cfg!(target_os = "macos") {
        "ctrl-alt-down"
    } else {
        "alt-down"
    };
    cx.simulate_keystrokes(window, up);
    assert_document(
        cx,
        &workspace,
        b"#. Child\n#. Parent",
        Selection::caret(0),
        true,
    );
    cx.simulate_keystrokes(window, down);
    assert_document(cx, &workspace, source, Selection::caret(10), false);
    // Word's Promote/Demote: Control+Shift+arrow on macOS (Option+Shift+arrow
    // extends the selection by a word there), Alt+Shift+arrow on Windows.
    let (promote, demote) = if cfg!(target_os = "macos") {
        ("ctrl-shift-left", "ctrl-shift-right")
    } else {
        ("alt-shift-left", "alt-shift-right")
    };
    cx.simulate_keystrokes(window, demote);
    assert_document(
        cx,
        &workspace,
        b"#. Parent\n   #. Child",
        Selection::caret(13),
        true,
    );
    cx.simulate_keystrokes(window, promote);
    assert_document(cx, &workspace, source, Selection::caret(10), false);
    cx.dispatch_action(window, commands::ToggleSidebar);
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.read(cx);
        assert!(editor.focus_handle(cx).is_focused(window));
    });
    // The same binding demotes from the editor; on macOS it is not
    // Option+Shift+arrow, which stays "extend selection by word".
    cx.simulate_keystrokes(window, demote);
    assert_document(
        cx,
        &workspace,
        b"#. Parent\n   #. Child",
        Selection::caret(13),
        true,
    );
}

#[gpui_kit::test]
fn outline_drop_moves_a_subtree_in_one_undo_step(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = "#. Parent\n\n#. Child\n   #. Grandchild";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowOutline);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let from = window.find(("outline-entry", 11_usize)).bounds().center();
        let to = window.find(("outline-entry", 0_usize)).bounds().center();
        window.simulate_mouse_move(from, cx);
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: to,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::none(),
            }),
            cx,
        );
        assert!(cx.has_active_drag());
        window.press("escape", cx);
        assert!(!cx.has_active_drag());
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: to,
                modifiers: Modifiers::none(),
                click_count: 1,
            }),
            cx,
        );
    })
    .unwrap();
    assert_document(
        cx,
        &workspace,
        source.as_bytes(),
        Selection::caret(0),
        false,
    );
    cx.update_window(window, |_, window, cx| {
        window.drag_to(("outline-entry", 11_usize), ("outline-entry", 0_usize), cx);
    })
    .unwrap();
    let moved = b"#. Parent\n   #. Child\n      #. Grandchild";
    assert_document(cx, &workspace, moved, Selection::caret(13), true);
    cx.dispatch_action(window, commands::Undo);
    assert_document(
        cx,
        &workspace,
        source.as_bytes(),
        Selection::caret(0),
        false,
    );
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, &workspace, moved, Selection::caret(13), true);
}

#[gpui_kit::test]
fn check_numbering_opens_jump_results_and_updates_after_an_edit(cx: &mut TestAppContext) {
    use folio_format::commands::NumberingIssueKind::SkippedNumber;

    let directory = tempfile::tempdir().unwrap();
    let source = b"1. First\n3. Payment";
    let path = fixture(directory.path(), "Draft.folio", source);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::CheckNumbering);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.numbering_panel && workspace.panel_visible(Panel::Search, cx));
        let issues = workspace
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .syntax
            .numbering_issues(&Default::default());
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, SkippedNumber);
        assert_eq!(issues[0].range, 9..11);
    });
    assert_document(cx, &workspace, source, Selection::caret(0), false);
    click(cx, window, ("numbering-issue", 0_usize));
    assert_document(
        cx,
        &workspace,
        source,
        Selection {
            anchor: 9,
            head: 11,
        },
        false,
    );
    cx.dispatch_action(window, commands::Renumber);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("numbering-no-results").is_some());
        assert!(window.try_find(("numbering-issue", 0_usize)).is_none());
    })
    .unwrap();
    cx.dispatch_action(window, commands::Undo);
    assert_document(
        cx,
        &workspace,
        source,
        Selection {
            anchor: 9,
            head: 11,
        },
        false,
    );
}

#[gpui_kit::test]
fn word_count_joins_inline_runs_and_separates_table_cells(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(
        directory.path(),
        "Draft.folio",
        b"one**two** three\n\n|=A|=B\n|C|D\n",
    );
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.syntax.words, 6);
        let all = view.count_all(cx);
        assert_eq!((all.words, all.letters, all.spaces), (6, 15, 1));
        // The end of the first word to the first cell.
        assert_eq!(view.syntax.count(3..21).words, 3);
    });
}

#[gpui_kit::test]
fn incremental_parse_matches_full_parse_across_200_editor_edits(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(
        directory.path(),
        "Draft.folio",
        b"# Agreement\n\n**Title**\n\n1. clause",
    );
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let mut random = 0xcafe_f00d_u32;
    let mut next = || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        random as usize
    };
    let inserts = [
        "",
        "a",
        "ñ",
        " **text** ",
        "\n\n",
        "#. ",
        "`code`",
        "{{deal.buyer}}",
        "~~word~~",
        "\r\n",
    ];
    for _ in 0..200 {
        update(cx, window, &workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let text = editor.snapshot().text();
                let mut offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
                offsets.push(text.len());
                let start = next() % offsets.len();
                let end = (start + next() % 6).min(offsets.len() - 1);
                assert!(editor.replace_source_range(
                    offsets[start]..offsets[end],
                    inserts[next() % inserts.len()],
                    window,
                    cx
                ));
            });
        });
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert_eq!(
                view.syntax.document,
                folio_format::parse(&view.editor.read(cx).snapshot().text())
            );
        });
    }
}

#[test]
fn find_filters_unicode_word_boundaries_and_case() {
    let source = "café CAFÉ décafé café-au-lait";
    let found = |source: &str, words: &'static str, match_case| {
        let wanted = shell::find::Wanted {
            words: words.into(),
            match_case,
            whole_words: true,
        };
        wanted.matches(source)
    };
    assert_eq!(found(source, "café", false), [0..5, 6..11, 21..26]);
    assert_eq!(found(source, "café", true), [0..5, 21..26]);
    assert_eq!(
        found("one [1] two [1]s", "[1]", true),
        std::slice::from_ref(&(4..7))
    );
}

#[gpui_kit::test]
fn package_is_one_tree_entry_and_quick_open_is_fuzzy(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    fs::create_dir(directory.path().join("Matter")).unwrap();
    folio_package::Folio::create(
        &directory.path().join("Matter/Agreement.folio"),
        "one two three",
    )
    .unwrap();
    list_document(
        &directory.path().join("Matter/Agreement.folio"),
        "part.fdoc",
        b"part",
    );
    let schedule = fixture(
        directory.path(),
        "Matter/Annexes/Payment Schedule.md",
        b"schedule",
    );
    fixture(
        directory.path(),
        "Matter/.private/Payment Schedule.md",
        b"private",
    );
    let root = dunce::canonicalize(directory.path().join("Matter")).unwrap();
    let package = root.join("Agreement.folio");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(root.clone(), window, cx);
        let tree = workspace.tree.as_ref().unwrap();
        let children = tree.children(&root).unwrap();
        assert_eq!(children.len(), 2);
        let entry = children.iter().find(|entry| entry.path == package).unwrap();
        assert!(!entry.folder);
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(crate::explorer::file_id(&package), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(tabs.entries().len(), 1);
        let document = tabs.active().unwrap().read(cx);
        assert_eq!(document.path(), Some(package.as_path()));
        assert_eq!(document.syntax.words, 3);
    });

    cx.dispatch_action(window, commands::QuickOpen);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("pysch", cx);
        assert_eq!(
            window.find_all_by_role(gpui_kit::Role::ListBoxOption)[0].label(),
            Some("Payment Schedule.md")
        );
        assert_eq!(
            window.find_all_by_role(gpui_kit::Role::ListBoxOption).len(),
            1
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(tabs.entries().len(), 2);
        assert_eq!(
            tabs.active().unwrap().read(cx).path(),
            Some(schedule.as_path())
        );
    });
}

#[gpui_kit::test]
fn palette_lists_bindings_and_dispatches_an_action(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, directory.path());
    let keys = if cfg!(target_os = "macos") {
        "cmd-shift-p"
    } else {
        "ctrl-shift-p"
    };
    cx.simulate_keystrokes(window, keys);
    cx.update_window(window, |_, window, cx| {
        window.input("newdoc", cx);
        window.render_frame(cx);
        assert_eq!(
            window.find_all_by_role(gpui_kit::Role::ListBoxOption)[0].label(),
            Some("New Document")
        );
        let hint = window.find(("picker-hint", 0_usize));
        assert!(hint.visible());
        assert!(
            hint.label()
                .is_some_and(|label| label.to_lowercase().contains('n'))
        );
        window.press("enter", cx);
    })
    .unwrap();
    cx.read(|cx| assert_eq!(workspace.read(cx).tabs.entries().len(), 1));
}

#[gpui_kit::test]
fn settings_and_user_keymap_reload_while_the_window_is_open(cx: &mut TestAppContext) {
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, directory.path());
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.start_watching(window, cx);
    });
    cx.run_until_parked();

    let new_document = if cfg!(target_os = "macos") {
        "cmd-n"
    } else {
        "ctrl-n"
    };
    let keymap = directory.path().join("keymap.json");
    fs::write(
        &keymap,
        serde_json::json!([{
            "bindings": { new_document: "folio::ToggleReview" }
        }])
        .to_string(),
    )
    .unwrap();
    let settings = directory.path().join("settings.json");
    fs::write(&settings, br#"{"appearance":"dark"}"#).unwrap();

    cx.executor().advance_clock(Duration::from_millis(650));
    cx.run_until_parked();
    cx.simulate_keystrokes(window, new_document);
    cx.read(|cx| {
        assert!(cx.global::<Settings>().interface.appearance == Appearance::Dark);
        assert!(workspace.read(cx).panel_visible(Panel::Review, cx));
        assert!(workspace.read(cx).tabs.entries().is_empty());
    });

    flush_settings(cx);
    fs::write(&keymap, "invalid JSON").unwrap();
    fs::remove_file(settings).unwrap();
    cx.executor().advance_clock(Duration::from_millis(650));
    cx.run_until_parked();
    cx.read(|cx| assert!(!cx.global::<Settings>().panels.open(SidebarSide::Right)));
    cx.simulate_keystrokes(window, new_document);
    cx.read(|cx| {
        assert!(cx.global::<Settings>().interface.appearance == Appearance::Automatic);
        assert!(workspace.read(cx).panel_visible(Panel::Review, cx));
        assert!(workspace.read(cx).tabs.entries().is_empty());
    });

    fs::remove_file(keymap).unwrap();
    cx.executor().advance_clock(Duration::from_millis(650));
    cx.run_until_parked();
    cx.simulate_keystrokes(window, new_document);
    cx.read(|cx| assert_eq!(workspace.read(cx).tabs.entries().len(), 1));
}

#[gpui_kit::test]
fn settings_file_reloads_in_every_window_and_clears_errors_when_fixed(cx: &mut TestAppContext) {
    use gpui_kit::base::test_support::texts;

    let directory = tempfile::tempdir().unwrap();
    let (first, workspace) = open_workspace(cx, directory.path());
    let (second, other_workspace) = open_workspace(cx, directory.path());
    update(cx, first, &workspace, |workspace, window, cx| {
        workspace.start_watching(window, cx);
        workspace.status = Some(tr("unsupported-path"));
    });
    update(cx, second, &other_workspace, |workspace, window, cx| {
        workspace.start_watching(window, cx);
    });
    cx.run_until_parked();

    let path = directory.path().join("settings.json");
    let valid =
        br#"{"appearance":"dark","rich-text-line-spacing":1.33,"plain-text-line-spacing":1.72}"#;
    let write = |cx: &mut TestAppContext, bytes: &[u8]| {
        crate::preferences::atomic_write(&path, bytes).unwrap();
        cx.executor().advance_clock(Duration::from_millis(650));
        cx.run_until_parked();
    };
    let has_status = |cx: &mut TestAppContext, window, prefix: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            texts(window)
                .iter()
                .any(|text| text.text().starts_with(prefix))
        })
        .unwrap()
    };
    let check_settings = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            let settings = cx.global::<Settings>();
            assert!(settings.interface.appearance == Appearance::Dark);
            assert_eq!(settings.rich_text_line_spacing, Some(1.33));
            assert_eq!(settings.plain_text_line_spacing, 1.72);
        });
    };

    write(cx, valid);
    check_settings(cx);
    let prefix = "Settings file has an error: ";
    for bad in [
        b"{".as_slice(),
        br#"{"appearance":"light","rich-text-line-spacing":3.1}"#,
    ] {
        write(cx, bad);
        check_settings(cx);
        for window in [first, second] {
            assert!(has_status(cx, window, prefix));
        }
    }

    write(cx, valid);
    check_settings(cx);
    for window in [first, second] {
        assert!(!has_status(cx, window, prefix));
    }
    assert!(has_status(cx, first, tr("unsupported-path").as_str()));
}

#[gpui_kit::test]
fn settings_and_ribbon_menus_keep_custom_line_spacing_selected(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    fixture(
        &data,
        "settings.json",
        br#"{"rich-text-line-spacing":1.33,"plain-text-line-spacing":1.72}"#,
    );
    let (window, workspace) = open_workspace(cx, &data);
    let check_menu = |cx: &mut TestAppContext, trigger, custom, pick: Option<&str>| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(trigger, cx);
            let mut menu = window.within("popup-menu");
            for label in ["1.0", "1.15", "1.25", "1.4", "1.5", "1.65", "2.0"] {
                assert_ne!(menu.find_by_label(label).checked(), Some(true));
            }
            assert_eq!(menu.find_by_label(custom).checked(), Some(true));
            if let Some(label) = pick {
                let choice = menu.find_by_label(label).path().last().unwrap().clone();
                menu.click(choice, cx);
            } else {
                window.press("escape", cx);
            }
        })
        .unwrap();
    };
    cx.dispatch_action(window, commands::Settings);
    settings_page(cx, window, "writing");
    check_menu(cx, "rich-text-spacing", "Custom (1.33)", None);
    scroll_settings(cx, window, "rich-text-font", 600.);
    check_menu(cx, "plain-text-spacing", "Custom (1.72)", None);
    click(cx, window, "close-settings");

    let document = fixture(directory.path(), "Draft.folio", b"Draft");
    open_document(cx, window, &workspace, &document);
    cx.simulate_window_resize(window, crate::metrics::WINDOW);
    cx.dispatch_action(window, commands::ShowViewRibbon);
    let look = |cx: &mut TestAppContext, current: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let expected = format!("Line Spacing · {current}");
            assert_eq!(window.find("line-spacing").label(), Some(&*expected));
        })
        .unwrap();
    };
    look(cx, "Custom (1.33)");
    cx.dispatch_action(window, commands::ShowPlainText);
    look(cx, "Custom (1.72)");
    ribbon::choose(cx, window, "line-spacing", &["1.15"]);
    cx.read(|cx| {
        let settings = cx.global::<Settings>();
        assert_eq!(settings.rich_text_line_spacing, Some(1.33));
        assert_eq!(settings.plain_text_line_spacing, 1.15);
    });
}

#[gpui_kit::test]
fn settings_can_reveal_a_new_settings_file(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, directory.path());
    let path = directory.path().join("settings.json");
    cx.dispatch_action(window, commands::Settings);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("open-settings-file").label(),
            Some("Open Settings File")
        );
        assert_eq!(
            window.find("reveal-settings-file").label(),
            Some(crate::chrome::reveal_label().as_str()),
        );
    })
    .unwrap();
    assert!(!path.exists());
    let reveals = crate::chrome::DISK_REVEALS.with(|count| count.get());
    click(cx, window, "reveal-settings-file");
    flush_settings(cx);
    assert_eq!(
        crate::chrome::DISK_REVEALS.with(|count| count.get()),
        reveals + 1
    );
    assert!(Settings::parse(&fs::read_to_string(path).unwrap()).unwrap() == Settings::default());
}

#[gpui_kit::test]
fn settings_update_every_preference_and_persists_it(cx: &mut TestAppContext) {
    use gpui_kit::{Role, component::ActiveTheme as _};

    let directory = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, directory.path());
    cx.dispatch_action(window, commands::Settings);

    for (control, choice) in [
        ("theme", 3),
        ("interface-font", 2),
        ("interface-size", 3),
        ("text-zoom", 6),
        ("rich-text-font", 10),
        ("rich-text-spacing", 7),
        ("page-width", 2),
        ("page-margins", 4),
        ("plain-text-font", 2),
        ("plain-text-spacing", 1),
    ] {
        match control {
            "theme" => settings_page(cx, window, "appearance"),
            "text-zoom" => settings_page(cx, window, "writing"),
            "plain-text-font" => scroll_settings(cx, window, "rich-text-font", 600.),
            _ => {}
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(control, cx);
            assert!(
                window.try_find("popup-menu").is_some(),
                "{control} menu did not open"
            );
            let mut menu = window.within("popup-menu");
            let item = menu
                .find_all_by_role(Role::MenuItem)
                .into_iter()
                .filter(|item| item.label().is_some())
                .nth(choice - 1)
                .unwrap();
            if control == "text-zoom" {
                assert_eq!(item.label(), Some("130%"));
            }
            menu.click(item.path().last().unwrap().clone(), cx);
        })
        .unwrap();
    }
    settings_page(cx, window, "editing");
    for control in [
        "settings-line-numbers",
        "settings-spelling",
        "settings-occurrences",
    ] {
        click(cx, window, control);
    }
    flush_settings(cx);
    cx.read(|cx| {
        let current = cx.global::<Settings>();
        assert!(current.interface.appearance == Appearance::Dark);
        assert!(current.interface.interface_font == InterfaceFont::System);
        assert!(current.interface.interface_size == InterfaceSize::Large);
        assert!(current.editor_font == DocumentFont::Inter);
        assert_eq!(current.text_zoom, 130);
        assert_eq!(current.rich_text_line_spacing, Some(1.65));
        assert!(current.reading_width == ReadingWidth::Narrow);
        assert!(current.page_margins == PageMargins::Wide);
        assert!(current.plain_text_font == DocumentFont::Plex);
        assert_eq!(current.plain_text_line_spacing, 1.0);
        assert!(!current.formatted.line_numbers);
        assert!(!current.spelling.check);
        assert!(!current.editor.highlight_occurrences);
        assert!(cx.theme().is_dark());
        assert_eq!(cx.theme().font_size, px(16.));
        let stored = fs::read_to_string(directory.path().join("settings.json")).unwrap();
        assert!(Settings::parse(&stored).unwrap() == *current);
    });
}

fn settings_page(cx: &mut TestAppContext, window: AnyWindowHandle, page: &'static str) {
    click(
        cx,
        window,
        (gpui_kit::ElementId::from("settings-page"), page),
    );
}

fn scroll_settings(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    from: &'static str,
    distance: f32,
) {
    cx.update_window(window, |_, window, cx| {
        window.scroll(
            from,
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), -px(distance))),
            cx,
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn page_margins_setting_persists_and_changes_the_editor_text_inset(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "settings.json",
        br#"{"reading-width":"fit-window","formatted":{"line_numbers":false}}"#,
    );
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let (window, workspace) = open_workspace(cx, directory.path());
    open_document(cx, window, &workspace, &path);
    let assert_inset = |cx: &mut TestAppContext, inset| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let target = window.find("picture-drop-target").bounds();
            let editor = workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .editor
                .clone();
            let text = editor.update(cx, |editor, cx| {
                editor.bounds_for_range(0..1, target, window, cx).unwrap()
            });
            // With line numbers off, the fold chevron occupies its own slot.
            assert_eq!(text.left() - target.left() - metrics::ICON, px(inset));
        })
        .unwrap();
    };
    assert_inset(cx, 48.);
    for (margins, inset) in [(PageMargins::Narrow, 32.), (PageMargins::Wide, 72.)] {
        cx.dispatch_action(window, commands::Settings);
        settings_page(cx, window, "writing");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("page-margins", cx);
            let mut menu = window.within("popup-menu");
            let id = menu
                .find_by_label(&margins.label())
                .path()
                .last()
                .unwrap()
                .clone();
            menu.click(id, cx);
        })
        .unwrap();
        flush_settings(cx);
        let stored = fs::read_to_string(directory.path().join("settings.json")).unwrap();
        assert!(Settings::parse(&stored).unwrap().page_margins == margins);
        click(cx, window, "close-settings");
        assert_inset(cx, inset);
    }
}

#[gpui_kit::test]
fn settings_write_preserves_custom_spacing_and_unknown_keys_without_reloading(
    cx: &mut TestAppContext,
) {
    use std::{cell::Cell, rc::Rc};

    let directory = tempfile::tempdir().unwrap();
    let path = fixture(
        directory.path(),
        "settings.json",
        br#"{"rich-text-line-spacing":1.33,"plain-text-line-spacing":1.72,"editor":{"future-key":5},"unknown":{"a":1}}"#,
    );
    let (window, workspace) = open_workspace(cx, directory.path());
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.start_watching(window, cx);
    });
    let changes = Rc::new(Cell::new(0));
    let _observation = cx.update(|cx| {
        let changes = changes.clone();
        cx.observe_global::<Settings>(move |_| changes.set(changes.get() + 1))
    });
    cx.run_until_parked();

    fs::write(
        &path,
        br#"{"appearance":"dark","rich-text-line-spacing":1.33,"plain-text-line-spacing":1.72,"editor":{"highlight_occurrences":false,"future-key":5},"unknown":{"a":2}}"#,
    )
    .unwrap();
    cx.dispatch_action(window, commands::ToggleSpelling);
    flush_settings(cx);
    let written = fs::read_to_string(&path).unwrap();
    let json: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(json["appearance"], "dark");
    assert_eq!(json["rich-text-line-spacing"], 1.33);
    assert_eq!(json["plain-text-line-spacing"], 1.72);
    assert_eq!(json["editor"]["highlight_occurrences"], false);
    assert_eq!(json["editor"]["future-key"], 5);
    assert_eq!(json["unknown"]["a"], 2);
    assert_eq!(json["spelling"]["check"], false);
    // What nobody chose is not there, so its default can still change.
    assert_eq!(json.get("editor-font"), None);
    assert_eq!(json.as_object().unwrap().len(), 6);
    cx.read(|cx| assert!(Settings::parse(&written).unwrap() == *cx.global::<Settings>()));
    assert_eq!(changes.get(), 2);

    cx.executor().advance_clock(Duration::from_millis(650));
    cx.run_until_parked();
    assert_eq!(changes.get(), 2);
    assert_eq!(fs::read_to_string(path).unwrap(), written);
}

#[cfg(all(target_os = "macos", not(debug_assertions)))]
#[test]
#[ignore = "release-mode input-to-offscreen-frame measurements"]
fn editor_in_app_measurements() {
    use std::{sync::Arc, time::Instant};

    use gpui_apple::AppleTextSystem;
    use gpui_kit::{EntityInputHandler, HeadlessAppContext, WindowHandle};

    fn draw(cx: &mut HeadlessAppContext, window: WindowHandle<Workspace>) {
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }

    fn set_position(cx: &mut HeadlessAppContext, window: WindowHandle<Workspace>, offset: usize) {
        window
            .update(cx, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.set_selections(vec![Selection::caret(offset)], window, cx);
                });
            })
            .unwrap();
        draw(cx, window);
    }

    fn type_and_draw(cx: &mut HeadlessAppContext, window: WindowHandle<Workspace>) -> Duration {
        let start = Instant::now();
        window
            .update(cx, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(None, "x", window, cx)
                });
            })
            .unwrap();
        draw(cx, window);
        start.elapsed()
    }

    let directory = tempfile::tempdir().unwrap();
    let mut cx = HeadlessAppContext::with_asset_source(
        Arc::new(AppleTextSystem::new()),
        Arc::new(crate::ui_assets::FolioAssets),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        folio_editor::bind_keys(cx);
        crate::preferences::register_fonts(cx).unwrap();
    });
    let window = cx
        .open_window(size(px(1200.), px(780.)), |window, cx| {
            cx.new(|cx| Workspace::new(directory.path().join("data"), window, cx))
        })
        .unwrap();
    draw(&mut cx, window);

    let line = "1. The parties **agree** to pay {{deal.buyer}} at the address above.\n\n";
    let large = fixture(
        directory.path(),
        "Long.folio",
        line.repeat(50_000).as_bytes(),
    );
    let small = fixture(
        directory.path(),
        "Medium.folio",
        line.repeat(5_000).as_bytes(),
    );
    let open = |cx: &mut HeadlessAppContext, path: PathBuf| {
        let start = Instant::now();
        window
            .update(cx, |workspace, window, cx| {
                workspace.open_path(path, window, cx)
            })
            .unwrap();
        draw(cx, window);
        start.elapsed()
    };
    println!(
        "Open 100,000 lines to first frame {:?}",
        open(&mut cx, large.clone())
    );
    println!(
        "Open 10,000 lines in Rich Text to first frame {:?}",
        open(&mut cx, small)
    );
    set_position(&mut cx, window, line.len() * 2_500 + 16);
    let mut typing: Vec<_> = (0..100).map(|_| type_and_draw(&mut cx, window)).collect();
    typing.sort_unstable();
    println!(
        "Rich Text typing at 10,000 lines p50 {:?}, p95 {:?}",
        typing[49], typing[94]
    );

    open(&mut cx, large);
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.run(Command::ShowFind, window, cx)
        })
        .unwrap();
    let query = |cx: &mut HeadlessAppContext, query| {
        window
            .update(cx, |workspace, window, cx| {
                workspace.search_for(query, None, window, cx);
            })
            .unwrap();
    };
    let match_count = |cx: &mut HeadlessAppContext| {
        window
            .update(cx, |workspace, _, cx| {
                workspace
                    .tabs
                    .active()
                    .unwrap()
                    .read(cx)
                    .find
                    .as_ref()
                    .unwrap()
                    .matches
                    .len()
            })
            .unwrap()
    };
    let search = Instant::now();
    query(&mut cx, "parties");
    cx.run_until_parked();
    draw(&mut cx, window);
    let first_result = search.elapsed();
    assert_eq!(match_count(&mut cx), 50_000);
    println!("Find 50,000 matches in 100,000 lines to first result frame {first_result:?}");

    set_position(&mut cx, window, line.len() * 25_000 + 17);
    query(&mut cx, "address");
    assert_eq!(match_count(&mut cx), 0);
    let during_search = type_and_draw(&mut cx, window);
    assert_eq!(match_count(&mut cx), 0);
    cx.run_until_parked();
    cx.advance_clock(Duration::from_millis(45));
    cx.run_until_parked();
    assert_eq!(match_count(&mut cx), 50_000);
    println!("Typing to frame while Find is pending {during_search:?}");
}

#[gpui_kit::test]
fn explorer_starts_open_and_toggles_independently(cx: &mut TestAppContext) {
    // Opening a folder shows Explorer. The left toggle leaves the right sidebar alone.
    let directory = tempfile::tempdir().unwrap();
    let document = fixture(directory.path(), "Matter/Note.md", b"note");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(document.clone(), window, cx);
        assert!(cx.global::<Settings>().panels.visible(Panel::Explorer));
        workspace.run(Command::ShowFiles, window, cx);
        assert!(!cx.global::<Settings>().panels.open(SidebarSide::Left));
        workspace.open_path(directory.path().join("Matter"), window, cx);
        assert!(cx.global::<Settings>().panels.visible(Panel::Explorer));
        let right = |cx: &gpui_kit::App| {
            let panels = &cx.global::<Settings>().panels;
            (
                panels.open(SidebarSide::Right),
                panels.shown(SidebarSide::Right),
            )
        };
        let before = right(cx);
        workspace.run(Command::ShowFiles, window, cx);
        assert!(!cx.global::<Settings>().panels.open(SidebarSide::Left));
        assert_eq!(right(cx), before);
    });
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
}

#[gpui_kit::test]
fn right_rail_switches_and_closes_panels(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"# Heading");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let check_panel = |cx: &mut TestAppContext, panel: Option<Panel>| {
        cx.read(|cx| {
            assert_eq!(
                cx.global::<Settings>().panels.open(SidebarSide::Right),
                panel.is_some()
            );
            if let Some(panel) = panel {
                assert!(workspace.read(cx).panel_visible(panel, cx));
            }
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(window.try_find("right-rail").is_some(), panel.is_some());
            assert_eq!(window.try_find("right-sidebar").is_some(), panel.is_some());
        })
        .unwrap();
    };
    check_panel(cx, None);
    click(cx, window, "folio::ToggleSidebar");
    check_panel(cx, Some(Panel::Outline));
    click(cx, window, "panel-review");
    check_panel(cx, Some(Panel::Review));
    click(cx, window, "panel-review");
    check_panel(cx, None);

    // The numbering stands in for the search, and is not kept.
    cx.dispatch_action(window, commands::CheckNumbering);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.numbering_panel && workspace.panel_visible(Panel::Search, cx));
        let panels = &cx.global::<Settings>().panels;
        assert_eq!(panels.shown(SidebarSide::Left), Some(Panel::Explorer));
    });
    click(cx, window, "panel-search");
    cx.read(|cx| assert!(workspace.read(cx).panel_visible(Panel::Explorer, cx)));
    check_panel(cx, None);
}

#[gpui_kit::test]
fn one_search_looks_in_the_text_its_folio_and_all_files(cx: &mut TestAppContext) {
    use crate::workspace_search::Scope;
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Deals");
    let path = fixture(&folder, "Sale.folio", b"The sale\nA **sale** of shares");
    list_document(&path, "sale terms.fdoc", b"Terms of the sale");
    fixture(&folder, "Other.folio", b"No sale here");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(folder, window, cx);
        workspace.open_path(path.clone(), window, cx);
    });
    let left =
        |cx: &TestAppContext| cx.read(|cx| cx.global::<Settings>().panels.shown(SidebarSide::Left));
    let there = |cx: &mut TestAppContext, id: &'static str| {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .unwrap()
    };
    let count = |cx: &TestAppContext| cx.read(|cx| workspace.read(cx).search_count(cx));
    // In what is in front, one goes from one place to the next.
    cx.dispatch_action(window, commands::ShowFind);
    assert_eq!(left(cx), Some(Panel::Search));
    cx.simulate_input(window, "sale");
    cx.run_until_parked();
    let source = b"The sale\nA **sale** of shares";
    let first = Selection { anchor: 4, head: 8 };
    let second = Selection {
        anchor: 13,
        head: 17,
    };
    assert_document(cx, &workspace, source, first, false);
    cx.dispatch_action(window, commands::FindNext);
    assert_document(cx, &workspace, source, second, false);
    cx.dispatch_action(window, commands::FindPrevious);
    assert_document(cx, &workspace, source, first, false);
    assert_eq!(count(cx), Some(2));
    // The same words in its folio, and in all files.
    click(cx, window, "search-folio");
    assert!(there(cx, "search-hit-0-1-0") && !there(cx, "search-file-1"));
    click(cx, window, "search-files");
    assert!(there(cx, "search-file-1") && there(cx, "search-hit-1-0-0"));
    // By their names only: the folio, and a document in it.
    click(cx, window, "search-names");
    assert!(there(cx, "search-part-0-0") && !there(cx, "search-part-0-1"));
    assert!(!there(cx, "search-file-1") && !there(cx, "search-hit-0-0-0"));
    assert_eq!(count(cx), Some(2));
    click(cx, window, "search-part-0-0");
    assert_document(
        cx,
        &workspace,
        b"Terms of the sale",
        Selection::caret(0),
        false,
    );
    // It comes back as it was left, and Escape goes to what was there before.
    cx.dispatch_action(window, commands::ShowExplorer);
    click(cx, window, "panel-search");
    cx.read(|cx| {
        let search = workspace.read(cx).search.as_ref().unwrap();
        assert_eq!(search.scope, Scope::Files);
    });
    cx.simulate_keystrokes(window, "escape");
    assert_eq!(left(cx), Some(Panel::Explorer));
    // Without the panel nothing is marked.
    cx.dispatch_action(window, commands::ShowFind);
    let marked = |cx: &TestAppContext| {
        cx.read(|cx| {
            let tab = workspace.read(cx).tabs.active().unwrap();
            tab.read(cx).found().total
        })
    };
    cx.run_until_parked();
    assert_eq!(marked(cx), 1);
    cx.simulate_keystrokes(window, "escape");
    cx.run_until_parked();
    assert_eq!((left(cx), marked(cx)), (Some(Panel::Explorer), 0));
}

#[gpui_kit::test]
fn sidebar_visibility_and_panel_choices_survive_a_new_workspace(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let settings_path = data.join("settings.json");
    let saved = |cx: &mut TestAppContext| {
        flush_settings(cx);
        Settings::parse(&fs::read_to_string(&settings_path).unwrap()).unwrap()
    };
    let path = fixture(directory.path(), "Draft.folio", b"# Heading");
    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);

    click(cx, window, "panel-search");
    assert!(saved(cx).panels.visible(Panel::Search));
    cx.dispatch_action(window, commands::ShowFiles);
    assert!(!saved(cx).panels.open(SidebarSide::Left));
    assert_eq!(
        saved(cx).panels.shown(SidebarSide::Left),
        Some(Panel::Search)
    );
    cx.dispatch_action(window, commands::ShowHistory);
    assert!(saved(cx).panels.open(SidebarSide::Right));
    assert_eq!(
        saved(cx).panels.shown(SidebarSide::Right),
        Some(Panel::History)
    );
    let text_view_settings = fs::read(&settings_path).unwrap();
    cx.dispatch_action(window, commands::ExpandOutput);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("right-sidebar").is_some());
    })
    .unwrap();
    assert_eq!(fs::read(&settings_path).unwrap(), text_view_settings);

    let (window, workspace) = open_workspace(cx, &data);
    open_document(cx, window, &workspace, &path);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("left-sidebar").is_none());
        assert_eq!(window.find("panel-history").checked(), Some(true));
        assert!(window.try_find("right-sidebar").is_some());
    })
    .unwrap();
    cx.dispatch_action(window, commands::ShowFiles);
    assert!(saved(cx).panels.visible(Panel::Search));
    cx.dispatch_action(window, commands::ToggleReview);
    assert_eq!(
        saved(cx).panels.shown(SidebarSide::Right),
        Some(Panel::Review)
    );
    click(cx, window, "folio::ToggleSidebar");
    assert!(!saved(cx).panels.open(SidebarSide::Right));

    let (window, workspace) = open_workspace(cx, &data);
    cx.read(|cx| assert!(workspace.read(cx).search.is_some()));
    let collapsed_width = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("left-sidebar").is_some());
            assert!(window.try_find("right-sidebar").is_none());
            assert!(window.try_find("right-rail").is_none());
            let document = window.find("document-column").bounds();
            assert_eq!(document.right(), window.viewport_size().width);
            document.size.width
        })
        .unwrap();
    click(cx, window, "folio::ToggleSidebar");
    assert!(saved(cx).panels.open(SidebarSide::Right));
    assert_eq!(
        saved(cx).panels.shown(SidebarSide::Right),
        Some(Panel::Review)
    );
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("panel-review").checked(), Some(true));
        let sidebar = window.find("right-sidebar").bounds();
        let rail = window.find("right-rail").bounds();
        let document = window.find("document-column").bounds();
        assert_eq!(
            collapsed_width - document.size.width,
            sidebar.size.width + rail.size.width
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn sidebar_dividers_resize_both_columns_and_persist_their_widths(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let path = fixture(directory.path(), "Document.folio", b"# Heading");
    let (window, workspace) = open_workspace(cx, &data);
    cx.simulate_window_resize(window, size(px(1040.), px(720.)));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowExplorer);
    cx.dispatch_action(window, commands::ShowOutline);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let left = window.find("left-sidebar").bounds();
        let right = window.find("right-sidebar").bounds();
        // Both columns reach from the top bar to the bottom of the window.
        for column in [left, right] {
            assert_eq!(column.top(), window.find("titlebar").bounds().bottom());
            assert_eq!(column.bottom(), window.viewport_size().height);
        }
        let left_rail = window.find("rail").bounds();
        let right_rail = window.find("right-rail").bounds();
        assert_eq!(left_rail.size.width, px(40.));
        assert_eq!(right_rail.size.width, px(40.));
        assert_eq!(left.left(), left_rail.right());
        assert_eq!(right.right(), right_rail.left());
        for (rail, icon) in [(left_rail, "panel-explorer"), (right_rail, "panel-outline")] {
            let icon = window.find(icon).bounds();
            assert_eq!(icon.size, size(px(28.), px(28.)));
            assert_eq!(icon.center().x, rail.center().x);
        }
        let toggle = window.find("folio::ToggleSidebar").bounds();
        assert_eq!(toggle.size, size(px(24.), px(24.)));
        let divider = window.find("resize-left-sidebar").bounds().center();
        window.drag(
            divider,
            gpui_kit::point(left_rail.right() + px(280.), divider.y),
            cx,
        );
        window.render_frame(cx);
        assert_eq!(window.find("left-sidebar").bounds().size.width, px(280.));
        let divider = window.find("resize-right-sidebar").bounds().center();
        window.drag(
            divider,
            gpui_kit::point(right_rail.left() - px(320.), divider.y),
            cx,
        );
        window.render_frame(cx);
        assert_eq!(window.find("right-sidebar").bounds().size.width, px(320.));
    })
    .unwrap();
    flush_settings(cx);
    let settings =
        Settings::parse(&fs::read_to_string(data.join("settings.json")).unwrap()).unwrap();
    assert_eq!(
        (settings.sidebar_widths.left, settings.sidebar_widths.right),
        (280, 320)
    );
    cx.dispatch_action(window, commands::ShowFiles);
    cx.dispatch_action(window, commands::ToggleSidebar);
    cx.dispatch_action(window, commands::ShowFiles);
    cx.dispatch_action(window, commands::ToggleSidebar);
    update(cx, window, &workspace, |workspace, window, cx| {
        let widths = workspace.sidebar_widths(window, cx);
        assert_eq!((widths.left, widths.right), (280., 320.));
    });
}

#[gpui_kit::test]
fn formatting_commands_edit_the_same_source_in_both_modes(cx: &mut TestAppContext) {
    use Command::*;

    struct Case {
        command: Command,
        before: &'static str,
        selected: &'static str,
        after: &'static str,
        collapse: bool,
    }

    let cases = [
        (Bold, "Payment", "**Payment**"),
        (Italic, "Payment", "*Payment*"),
        (Underline, "Payment", "__Payment__"),
        (Strike, "Payment", "~~Payment~~"),
        (Superscript, "Payment", "^Payment^"),
        (Subscript, "Payment", "~Payment~"),
        (Superscript, "~Payment~", "^Payment^"),
        (Subscript, "^Payment^", "~Payment~"),
        (Superscript, "^Payment^", "Payment"),
        (Subscript, "~Payment~", "Payment"),
        (Highlight, "Payment", "==Payment=="),
        (ClearFormatting, "**Payment**", "Payment"),
        (Normal, "# Payment", "Payment"),
        (Heading1, "Payment", "# Payment"),
        (Heading2, "Payment", "## Payment"),
        (Heading3, "Payment", "### Payment"),
        (Quote, "Payment", "> Payment"),
        (BulletList, "Payment", "- Payment"),
        (NumberedList, "Payment", "#. Payment"),
        (BulletList, "- Payment", "Payment"),
        (NumberedList, "#. Payment", "Payment"),
        (NumberedList, "- Fee\n  - Payment", "- Fee\n  #. Payment"),
        (NumberedList, "- Fee\n  #. Payment", "- Fee\n  Payment"),
        (Normal, "## #. Payment", "#. Payment"),
        (AlignLeft, "Payment {align=center}", "Payment"),
        (AlignCenter, "Payment", "Payment {align=center}"),
        (AlignRight, "Payment", "Payment {align=right}"),
        (Indent, "#. Parent\n#. Payment", "#. Parent\n   #. Payment"),
        (Outdent, "#. Parent\n   #. Payment", "#. Parent\n#. Payment"),
        (InsertPageBreak, "Payment", "Payment\n[page break]\n"),
        (InsertHorizontalLine, "Payment", "Payment\n[line]\n"),
        (
            InsertContents,
            "Payment",
            "Payment\n[contents]\n[page break]\n",
        ),
        (
            InsertTable,
            "Payment",
            "Payment\n|= |= |= |\n| | | |\n| | | |\n",
        ),
        (
            InsertLink,
            "Payment",
            "[Payment](https://example.test/terms)",
        ),
        (
            RemoveLink,
            "[Payment](https://example.test/terms)",
            "Payment",
        ),
    ]
    .map(|(command, before, after)| Case {
        command,
        before,
        after,
        selected: "Payment",
        collapse: matches!(
            command,
            InsertPageBreak | InsertHorizontalLine | InsertContents | InsertTable
        ),
    });

    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    for (index, case) in cases.iter().enumerate() {
        for mode in [ShowRichText, ShowPlainText] {
            let path = fixture(
                directory.path(),
                &format!("Case {index} {}.folio", mode.label()),
                case.before.as_bytes(),
            );
            open_document(cx, window, &workspace, &path);
            cx.update_window(window, |_, window, cx| {
                window.dispatch_action(mode.action(), cx)
            })
            .unwrap();
            let find_selection = |source: &str| {
                let start = source.find(case.selected).unwrap();
                Selection {
                    anchor: start,
                    head: start + case.selected.len(),
                }
            };
            let before = find_selection(case.before);
            update(cx, window, &workspace, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.set_selections(vec![before], window, cx)
                });
            });
            cx.update_window(window, |_, window, cx| {
                window.dispatch_action(case.command.action(), cx)
            })
            .unwrap();
            cx.run_until_parked();
            if case.command == InsertLink {
                update(cx, window, &workspace, |workspace, window, cx| {
                    let Some(Overlay::Link { input, .. }) = &workspace.overlay else {
                        panic!("link command should open the destination input");
                    };
                    input.update(cx, |input, cx| {
                        input.set_value("https://example.test/terms", window, cx)
                    });
                    workspace.confirm_link(window, cx);
                    assert!(workspace.overlay.is_none());
                });
            }
            let after = if case.command == InsertTable {
                // One writes in its first cell at once.
                Selection::caret(case.after.find("= ").unwrap() + 2)
            } else if case.collapse {
                Selection::caret(case.after.len())
            } else {
                find_selection(case.after)
            };
            assert_document(cx, &workspace, case.after.as_bytes(), after, true);
            cx.dispatch_action(window, commands::Undo);
            assert_document(cx, &workspace, case.before.as_bytes(), before, false);
            cx.dispatch_action(window, commands::Redo);
            assert_document(cx, &workspace, case.after.as_bytes(), after, true);
            cx.dispatch_action(window, commands::Undo);
            cx.dispatch_action(window, commands::CloseTab);
        }
    }
}

#[gpui_kit::test]
fn insert_cross_reference_picks_a_clause_and_labels_it_uniquely_in_the_folio(
    cx: &mut TestAppContext,
) {
    use folio_package::FolioDocument;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Deal.folio");
    let main = "# Terms\n#. Sale\n#. Price {#price}\nSee .\n";
    let annex = "Annex {#sale}\n";
    let mut folio = folio_package::Folio::create(&path, main).unwrap();
    let documents = [
        folio.documents()[0].clone(),
        FolioDocument::new("annex.fdoc".into()).unwrap(),
    ];
    folio
        .write_documents(&documents, &[("annex.fdoc", annex.as_bytes())], None)
        .unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let caret = main.find(" .").unwrap() + 1;
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(caret)], window, cx)
        });
    });
    cx.dispatch_action(window, commands::InsertCrossReference);
    cx.run_until_parked();
    update(cx, window, &workspace, |workspace, window, cx| {
        let Some(Overlay::Picker(picker)) = &workspace.overlay else {
            panic!("Insert Cross-reference should open a picker");
        };
        let targets: Vec<_> = picker
            .targets
            .iter()
            .map(|target| (target.text.to_string(), target.label.clone()))
            .collect();
        assert_eq!(
            targets,
            [
                ("Terms".to_owned(), None),
                ("1. Sale".to_owned(), None),
                ("2. Price".to_owned(), Some("#price".into())),
            ]
        );
        picker
            .input
            .clone()
            .update(cx, |input, cx| input.set_value("sale", window, cx));
    });
    cx.run_until_parked();
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.confirm_picker(window, cx);
        assert!(workspace.overlay.is_none());
    });
    // The annex already defines #sale, so the clause gets #sale-2.
    let after = "# Terms\n#. Sale {#sale-2}\n#. Price {#price}\nSee [](#sale-2).\n";
    let reference = after.find(").").unwrap() + 1;
    assert_document(
        cx,
        &workspace,
        after.as_bytes(),
        Selection::caret(reference),
        true,
    );
    cx.dispatch_action(window, commands::Undo);
    assert_document(
        cx,
        &workspace,
        main.as_bytes(),
        Selection::caret(caret),
        false,
    );
    cx.dispatch_action(window, commands::Redo);
    assert_document(
        cx,
        &workspace,
        after.as_bytes(),
        Selection::caret(reference),
        true,
    );
    let start = after.find("See ").unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(
                vec![Selection {
                    anchor: start,
                    head: reference + 1,
                }],
                window,
                cx,
            );
        });
    });
    cx.dispatch_action(window, folio_editor::command::Copy);
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().as_deref(),
        Some("See 1.")
    );
}

#[gpui_kit::test]
fn structure_commands_preserve_bytes_selections_and_history_in_both_modes(cx: &mut TestAppContext) {
    use Command::*;

    let siblings = "#. Parent\n#. Café\n   #. Child";
    let nested = "#. Parent\n   #. Café\n      #. Child";
    let literal = "1. Parent\n   1.1 Café\n2. Tail";
    let automatic = "#. Parent\n   #. Café\n#. Tail";
    let cases = [
        (
            MoveClauseUp,
            "See [2](#cafe).\n\n1. Parent\n2. Café {#cafe}\n   #. Child",
            "See [1](#cafe).\n\n1. Café {#cafe}\n   #. Child\n2. Parent",
            false,
        ),
        (
            MoveClauseDown,
            "#. Café\n   #. Child\n#. Tail",
            "#. Tail\n#. Café\n   #. Child",
            false,
        ),
        (PromoteClause, nested, siblings, false),
        (DemoteClause, siblings, nested, false),
        (
            Renumber,
            "12. Parent\n15. Café {#cafe}\n18. Tail\n\nSee [15](#cafe).",
            "12. Parent\n2. Café {#cafe}\n18. Tail\n\nSee [2](#cafe).",
            false,
        ),
        (
            Renumber,
            "12. Parent\n15. Café {#cafe}\n18. Tail\n\nSee [15](#cafe).",
            "1. Parent\n2. Café {#cafe}\n3. Tail\n\nSee [2](#cafe).",
            true,
        ),
        (FreezeNumbers, automatic, literal, true),
        (MakeNumbersAutomatic, literal, automatic, true),
        (
            NumberHeadings,
            "# Title\n## Café\nText",
            "# Title\n## #. Café\nText",
            true,
        ),
        (NumberHeadings, "## #. Café {start=5}", "## Café", false),
    ];
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let bytes = |source: &str| format!("{source}\n");
    for (index, (command, original, changed, caret)) in cases.into_iter().enumerate() {
        for mode in [ShowRichText, ShowPlainText] {
            let original_bytes = bytes(original);
            let changed_bytes = bytes(changed);
            let path = fixture(
                directory.path(),
                &format!("Structure {index} {}.folio", mode.label()),
                original_bytes.as_bytes(),
            );
            open_document(cx, window, &workspace, &path);
            cx.update_window(window, |_, window, cx| {
                window.dispatch_action(mode.action(), cx)
            })
            .unwrap();
            let selection = |source: &str| {
                let head = source.find("Café").unwrap();
                Selection {
                    anchor: if caret { head } else { head + "Café".len() },
                    head,
                }
            };
            let before = selection(original);
            let after = selection(changed);
            update(cx, window, &workspace, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.set_selections(vec![before], window, cx)
                });
            });
            cx.update_window(window, |_, window, cx| {
                window.dispatch_action(command.action(), cx)
            })
            .unwrap();
            assert_document(cx, &workspace, changed_bytes.as_bytes(), after, true);
            cx.dispatch_action(window, commands::Undo);
            assert_document(cx, &workspace, original_bytes.as_bytes(), before, false);
            cx.dispatch_action(window, commands::Redo);
            assert_document(cx, &workspace, changed_bytes.as_bytes(), after, true);
            cx.dispatch_action(window, commands::Undo);
            cx.dispatch_action(window, commands::CloseTab);
        }
    }
}

#[gpui_kit::test]
fn moving_a_clause_keeps_mixed_endings_inside_the_subtree(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = "Prelude\n#. Café\n   #. Child\n#. Tail\nEpilogue";
    let expected = "Prelude\n#. Tail\n#. Café\n   #. Child\nEpilogue";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let selection = |source: &str| {
        let normalized = folio_editor::normalized_source(source.as_bytes()).unwrap();
        let head = normalized.find("Café").unwrap();
        Selection {
            anchor: head + "Café".len(),
            head,
        }
    };
    let before = selection(source);
    let after = selection(expected);
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![before], window, cx)
        });
        window.dispatch_action(Command::MoveClauseDown.action(), cx);
    });
    assert_document(cx, &workspace, expected.as_bytes(), after, true);
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, &workspace, source.as_bytes(), before, false);
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, &workspace, expected.as_bytes(), after, true);
}

fn review_selection_at_end(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workspace: &Entity<Workspace>,
) {
    update(cx, window, workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let end = editor.snapshot().len();
            editor.set_selections(
                vec![Selection {
                    anchor: end,
                    head: end - 1,
                }],
                window,
                cx,
            );
        });
    });
}

fn assert_review(
    cx: &mut TestAppContext,
    workspace: &Entity<Workspace>,
    source: &str,
    changes: usize,
    dirty: bool,
) {
    let len = folio_editor::normalized_source(source.as_bytes())
        .unwrap()
        .len();
    assert_document(
        cx,
        workspace,
        source.as_bytes(),
        Selection {
            anchor: len,
            head: len - 1,
        },
        dirty,
    );
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.review.as_ref().unwrap().items.len(), changes);
    });
}

#[gpui_kit::test]
fn review_decisions_are_single_transactions_in_both_directions(cx: &mut TestAppContext) {
    use crate::review::Review;

    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let live = "The seller shall deliver. Payment follows.\n\nThe buyer shall notify the seller.\n";
    let other =
        "The vendor shall deliver. Payment follows.\n\nThe buyer shall contact the seller.\n";
    let path = fixture(directory.path(), "Draft.folio", live.as_bytes());
    for proposal in [false, true] {
        for (command, accept, all) in [
            (commands::Command::AcceptChange, true, false),
            (commands::Command::RejectChange, false, false),
            (commands::Command::AcceptAllChanges, true, true),
            (commands::Command::RejectAllChanges, false, true),
        ] {
            open_document(cx, window, &workspace, &path);
            update(cx, window, &workspace, |workspace, window, cx| {
                workspace.tabs.active().unwrap().update(cx, |view, cx| {
                    let review = Review::new("Other".into(), proposal, other.as_bytes()).unwrap();
                    view.start_review(review, window, cx);
                });
            });
            review_selection_at_end(cx, window, &workspace);
            assert_review(cx, &workspace, live, 2, false);

            let edits_source = accept == proposal;
            let mut expected = live.to_owned();
            if edits_source {
                expected = expected.replacen("seller", "vendor", 1);
                if all {
                    expected = expected.replace("notify", "contact");
                }
            }
            update(cx, window, &workspace, |workspace, window, cx| {
                workspace.run(command, window, cx)
            });
            let remaining = usize::from(!all);
            assert_review(cx, &workspace, &expected, remaining, edits_source);
            cx.dispatch_action(window, commands::Undo);
            assert_review(cx, &workspace, live, 2, false);
            cx.dispatch_action(window, commands::Redo);
            assert_review(cx, &workspace, &expected, remaining, edits_source);
            cx.dispatch_action(window, commands::Undo);
            assert_review(cx, &workspace, live, 2, false);
            cx.dispatch_action(window, commands::CloseTab);
        }
    }
}

#[gpui_kit::test]
fn accepted_changes_stay_hidden_after_edits_and_reject_all_only_reverts_remaining_changes(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let source = "The seller shall deliver.\n\nThe buyer shall notify the seller.\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let editor = cx.read(|cx| {
        workspace
            .read(cx)
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .editor
            .clone()
    });
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_source_range(4..10, "vendor", window, cx);
        });
    })
    .unwrap();
    cx.dispatch_action(window, commands::CompareLastSave);
    cx.dispatch_action(window, commands::AcceptChange);
    cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            let start = editor.snapshot().text().find("notify").unwrap();
            editor.replace_source_range(start..start + 6, "contact", window, cx);
        });
    })
    .unwrap();
    review_selection_at_end(cx, window, &workspace);

    let kept = source.replacen("seller", "vendor", 1);
    let draft = kept.replace("notify", "contact");
    assert_review(cx, &workspace, &draft, 1, true);
    cx.dispatch_action(window, commands::RejectAllChanges);
    assert_review(cx, &workspace, &kept, 0, true);
    cx.dispatch_action(window, commands::Undo);
    assert_review(cx, &workspace, &draft, 1, true);
    cx.dispatch_action(window, commands::Redo);
    assert_review(cx, &workspace, &kept, 0, true);
    cx.dispatch_action(window, commands::StopComparing);
    cx.read(|cx| {
        assert!(
            workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .review
                .is_none()
        )
    });
}

#[gpui_kit::test]
fn dirty_disk_change_opens_as_proposal_and_keeps_last_save(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let opened = "The seller shall deliver the equipment.\n";
    let disk = "The vendor shall deliver the equipment.\n";
    let path = fixture(directory.path(), "Draft.folio", opened.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "Today, ");
    let live = format!("Today, {opened}");
    write_folio_text(&path, disk.as_bytes());
    update(cx, window, &workspace, Workspace::check_documents);
    assert_document(cx, &workspace, live.as_bytes(), Selection::caret(7), true);
    click(cx, window, "review-disk");
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, &live, 2, true);
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.panel_visible(Panel::Review, cx));
        let document = workspace.tabs.active().unwrap().read(cx);
        assert_eq!(document.last_saved.as_deref(), Some(opened.as_bytes()));
        assert!(document.conflict.is_none());
    });
    cx.dispatch_action(window, commands::AcceptAllChanges);
    assert_review(cx, &workspace, disk, 0, false);
    cx.dispatch_action(window, commands::Undo);
    assert_review(cx, &workspace, &live, 2, true);
    cx.dispatch_action(window, commands::Redo);
    assert_review(cx, &workspace, disk, 0, false);
    assert_eq!(folio_entry(&path, "text.fdoc"), disk.as_bytes());
}

#[gpui_kit::test]
fn returned_docx_can_be_reviewed_and_all_three_decisions_undone(cx: &mut TestAppContext) {
    use std::io::{Cursor, Read as _, Write as _};

    let directory = tempfile::tempdir().unwrap();
    let source = "The seller shall deliver the equipment.\n\nThe buyer shall inspect it. The seller may attend.\n\nThe parties agree to these terms.\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let exported = folio_docx::export(
        &folio_format::parse(source),
        &crate::documents::DocumentResources::open(Some(&crate::documents::Location::File(
            path.clone(),
        )))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        folio_docx::import(&exported.bytes).unwrap().documents[0].source,
        source
    );
    let mut original = zip::ZipArchive::new(Cursor::new(exported.bytes)).unwrap();
    let mut returned = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..original.len() {
        let mut part = original.by_index(index).unwrap();
        returned
            .start_file(
                part.name().unwrap(),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        if part.name().unwrap() == "word/document.xml" {
            let mut xml = String::new();
            part.read_to_string(&mut xml).unwrap();
            assert!(xml.contains("The seller shall deliver"));
            assert!(xml.contains(" The seller may attend."));
            let mut xml = xml
                .replace("The seller shall deliver", "The vendor shall deliver")
                .replace(" The seller may attend.", "");
            let last = xml.find("The parties agree").unwrap();
            let start = xml[..last].rfind("<w:p>").unwrap();
            xml.insert_str(
                start,
                "<w:p><w:r><w:t>Notices must be in writing.</w:t></w:r></w:p>",
            );
            returned.write_all(xml.as_bytes()).unwrap();
        } else {
            std::io::copy(&mut part, &mut returned).unwrap();
        }
    }
    let returned = fixture(
        directory.path(),
        "Returned.docx",
        &returned.finish().unwrap().into_inner(),
    );

    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::CompareFile);
    cx.simulate_path_prompt_response(|_| Some(vec![returned]));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer(&tr("review-direction-proposal"));
    cx.run_until_parked();
    review_selection_at_end(cx, window, &workspace);
    assert_review(cx, &workspace, source, 3, false);

    cx.dispatch_action(window, commands::AcceptChange);
    let after_word = source.replacen("seller", "vendor", 1);
    assert_review(cx, &workspace, &after_word, 2, true);
    cx.dispatch_action(window, commands::RejectChange);
    assert_review(cx, &workspace, &after_word, 1, true);
    cx.dispatch_action(window, commands::AcceptChange);
    let expected = after_word.replace(
        "The parties agree",
        "Notices must be in writing.\nThe parties agree",
    );
    assert_review(cx, &workspace, &expected, 0, true);
    for (bytes, changes) in [(&after_word[..], 1), (&after_word[..], 2), (source, 3)] {
        cx.dispatch_action(window, commands::Undo);
        assert_review(cx, &workspace, bytes, changes, changes != 3);
    }
    for (bytes, changes) in [
        (&after_word[..], 2),
        (&after_word[..], 1),
        (&expected[..], 0),
    ] {
        cx.dispatch_action(window, commands::Redo);
        assert_review(cx, &workspace, bytes, changes, true);
    }
}

#[gpui_kit::test]
fn identical_insertions_at_one_baseline_gap_are_independently_reviewable(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = "Opening terms.\n\nClosing terms.\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);

    let insertion = "Same note.\n\n";
    let start = source.find("Closing").unwrap();
    let inserted = format!("{insertion}{insertion}");
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_source_range(start..start, &inserted, window, cx));
        });
    });
    cx.dispatch_action(window, commands::CompareLastSave);
    cx.dispatch_action(window, commands::NextChange);
    review_selection_at_end(cx, window, &workspace);
    let before = source.replace("Closing terms.", &format!("{inserted}Closing terms."));
    let after = source.replace("Closing terms.", &format!("{insertion}Closing terms."));
    assert_review(cx, &workspace, &before, 2, true);
    cx.dispatch_action(window, commands::AcceptChange);
    assert_review(cx, &workspace, &before, 1, true);
    cx.dispatch_action(window, commands::RejectChange);
    assert_review(cx, &workspace, &after, 0, true);
    cx.dispatch_action(window, commands::Undo);
    assert_review(cx, &workspace, &before, 1, true);
    cx.dispatch_action(window, commands::Undo);
    assert_review(cx, &workspace, &before, 2, true);
    cx.dispatch_action(window, commands::Redo);
    assert_review(cx, &workspace, &before, 1, true);
    cx.dispatch_action(window, commands::Redo);
    assert_review(cx, &workspace, &after, 0, true);
}

#[gpui_kit::test]
fn edits_and_copies_a_folio_with_byte_fidelity(cx: &mut TestAppContext) {
    use folio_format::Resources as _;
    use folio_package::Folio;

    let directory = tempfile::tempdir().unwrap();
    let bundle = directory.path().join("Agreement.folio");
    let source = "Agreement\n";
    let changed = "The Agreement\n";
    let asset = b"asset bytes";
    Folio::create_with_assets(
        &bundle,
        source,
        &[("assets/nested/data".into(), asset.to_vec())],
    )
    .unwrap();
    let info = folio_entry(&bundle, "info.json");
    let original = fs::read(&bundle).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));

    open_document(cx, window, &workspace, &bundle);
    assert_document(
        cx,
        &workspace,
        source.as_bytes(),
        Selection::caret(0),
        false,
    );
    cx.dispatch_action(window, commands::Save);
    assert_eq!(fs::read(&bundle).unwrap(), original);
    cx.simulate_input(window, "The ");
    assert_document(
        cx,
        &workspace,
        changed.as_bytes(),
        Selection::caret(4),
        true,
    );
    cx.dispatch_action(window, commands::Save);
    assert_document(
        cx,
        &workspace,
        changed.as_bytes(),
        Selection::caret(4),
        false,
    );
    cx.dispatch_action(window, commands::CloseTab);
    open_document(cx, window, &workspace, &bundle);
    assert_document(
        cx,
        &workspace,
        changed.as_bytes(),
        Selection::caret(0),
        false,
    );
    let reopened = Folio::open(&bundle).unwrap();
    assert_eq!(reopened.main_text().unwrap(), changed);
    assert_eq!(reopened.asset("assets/nested/data").unwrap(), asset);
    assert_eq!(folio_entry(&bundle, "info.json"), info);
    assert_eq!(folio_entry(&bundle, "text.fdoc"), changed.as_bytes());
    assert_eq!(folio_entry(&bundle, "assets/nested/data"), asset);

    let copy = directory.path().join("Saved As.folio");
    cx.dispatch_action(window, commands::SaveAs);
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    cx.run_until_parked();
    assert_eq!(folio_entry(&copy, "info.json"), info);
    assert_eq!(folio_entry(&copy, "text.fdoc"), changed.as_bytes());
    assert_eq!(folio_entry(&copy, "assets/nested/data"), asset);
    let bare = directory.path().join("Bare.folio");
    fs::write(&bare, b"This is standalone text.").unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        let open = workspace.tabs.entries().len();
        let active = workspace.tabs.active_id();
        workspace.open_path(bare, window, cx);
        assert_eq!(workspace.tabs.entries().len(), open);
        assert_eq!(workspace.tabs.active_id(), active);
        assert!(
            workspace
                .status
                .as_deref()
                .is_some_and(|status| status.contains("Bare.folio"))
        );
    });
}

#[gpui_kit::test]
fn template_command_opens_an_untitled_copy_before_the_first_save(cx: &mut TestAppContext) {
    use crate::file_commands::Start;
    use folio_package::Folio;

    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, directory.path());
    cx.dispatch_action(window, commands::NewFromTemplate);
    let (index, template) = cx.read(|cx| {
        let Some(Overlay::Templates(templates)) = &workspace.read(cx).overlay else {
            panic!("expected template dialog");
        };
        let (index, template, path) = templates
            .rows
            .iter()
            .enumerate()
            .find_map(|(index, template)| match &template.value {
                Start::Document(path) => path
                    .ends_with("Share Purchase Agreement.folio")
                    .then_some((index, template, path)),
                Start::Sheet(_) => None,
            })
            .unwrap();
        assert_eq!(templates.selected, 0);
        assert!(
            template
                .description
                .as_deref()
                .unwrap()
                .contains("warranties")
        );
        (index, path.clone())
    });
    let original_bytes = crate::file_commands::template_bytes(&template).unwrap();
    let original_path = directory.path().join("Original.folio");
    fs::write(&original_path, original_bytes).unwrap();
    let original_folio = Folio::open(&original_path).unwrap();
    cx.simulate_keystrokes(window, "down up escape");
    cx.read(|cx| assert!(workspace.read(cx).overlay.is_none()));
    cx.dispatch_action(window, commands::NewFromTemplate);
    for selected in 1..=index {
        cx.simulate_keystrokes(window, "down");
        cx.read(|cx| {
            let Some(Overlay::Templates(templates)) = &workspace.read(cx).overlay else {
                panic!("expected template dialog");
            };
            assert_eq!(templates.selected, selected);
        });
    }
    cx.simulate_keystrokes(window, "enter");
    cx.run_until_parked();
    let (id, root) = cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.overlay.is_none());
        assert!(cx.global::<Recent>().documents.is_empty());
        let tab = workspace
            .tabs
            .active()
            .expect("opened before answering any path prompt");
        let view = tab.read(cx);
        assert!(view.template_stage().is_some());
        assert_eq!(view.title.as_ref(), "Agreement");
        assert!(view.mode == Mode::RichText);
        assert_eq!(view.folio_path().unwrap().file_name(), template.file_name());
        let editor = view.editor.read(cx);
        assert_eq!(
            editor.bytes(),
            original_folio.main_text().unwrap().as_bytes()
        );
        assert_eq!(
            editor.package_fields().map(|fields| fields.as_ref()),
            original_folio.fields()
        );
        (tab.entity_id(), view.folio_path().unwrap())
    });
    let staged = Folio::open(&root).unwrap();
    assert_eq!(staged.documents(), original_folio.documents());
    assert_eq!(fs::read(&root).unwrap(), original_bytes);
    assert_eq!(
        crate::file_commands::template_bytes(&template).unwrap(),
        original_bytes
    );

    let destination = dunce::canonicalize(directory.path())
        .unwrap()
        .join("Acquisition.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|folder| {
        assert_eq!(folder, destination.parent().unwrap());
        Some(destination.with_extension(""))
    });
    cx.run_until_parked();
    assert_eq!(fs::read(&destination).unwrap(), original_bytes);
    assert_eq!(
        crate::file_commands::template_bytes(&template).unwrap(),
        original_bytes
    );
    cx.read(|cx| {
        let document = workspace.read(cx).tabs.get(id).unwrap().read(cx);
        assert_eq!(document.path(), Some(destination.as_path()));
        assert!(document.staged_folio.is_none());
        assert!(!document.dirty);
    });
}

#[gpui_kit::test]
fn the_tour_opens_ready_to_change(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(window, commands::OpenTour);
    cx.run_until_parked();
    cx.read(|cx| {
        let document = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(document.title.as_ref(), "Start Here");
        let source = document.editor.read(cx).bytes();
        assert!(source.starts_with(b"# Start here"));
    });

    // The arrow of its tab has everything in the folio, with what is in Support.
    let mut is_first = true;
    let mut choose = |cx: &mut TestAppContext, label: &str, new_tab: bool| {
        let place = cx.read(|cx| {
            let tabs = &workspace.read(cx).tabs;
            tabs.order().position(|tab| Some(tab) == tabs.active_tab())
        });
        click(cx, window, ("tab-contents", place.unwrap()));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let mut list = window.within("tab-contents-list");
            if std::mem::take(&mut is_first) {
                let support = list.find_by_label("Support").path().last().unwrap().clone();
                list.click(support, cx);
                window.render_frame(cx);
                list = window.within("tab-contents-list");
                list.find_by_label("Properties");
            }
            let row = list.find_by_label(label).path().last().unwrap().clone();
            if new_tab {
                // Its button is there while one points at the row.
                list.hover(row.clone(), cx);
                window.render_frame(cx);
                window
                    .within("tab-contents-list")
                    .click((row, "new-tab"), cx);
            } else {
                list.click(row, cx);
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            let front = workspace.tabs.active_tab().unwrap();
            assert_eq!(workspace.view_tab_title(front, cx).as_ref(), label);
            workspace.tabs.order().count()
        })
    };
    // What was only looked at gives its tab to the next one, as in the Explorer, unless that
    // one is to have a tab of its own.
    assert_eq!(choose(cx, "The Numbers", false), 1);
    assert_eq!(choose(cx, "Contents", false), 1);
    assert_eq!(choose(cx, "The Numbers", true), 2);
    assert_eq!(choose(cx, "Contents", false), 2);

    // Nobody changed anything, so nothing is unsaved and nothing is asked.
    for left in (0..2).rev() {
        cx.dispatch_action(window, commands::CloseTab);
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert_eq!(cx.read(|cx| workspace.read(cx).tabs.order().count()), left);
    }
}

#[gpui_kit::test]
fn saving_a_single_document_template_renames_its_tab(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(window, commands::NewFromTemplate);
    cx.simulate_keystrokes(window, "enter");
    cx.run_until_parked();
    let id = cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap();
        assert_eq!(tab.read(cx).title.as_ref(), "Minutes");
        tab.entity_id()
    });
    let label = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("tab", id)).label().unwrap().to_owned()
        })
        .unwrap()
    };
    assert_eq!(label(cx), "Untitled");
    let destination = directory.path().join("April meeting.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(destination));
    cx.run_until_parked();
    assert_eq!(label(cx), "April meeting");
}

#[gpui_kit::test]
fn template_recovery_keeps_the_package_and_unsaved_document_edits(cx: &mut TestAppContext) {
    use folio_format::Resources as _;
    use folio_package::Folio;

    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    let recovery = data.join("Recovery");
    let template = PathBuf::from("Share Purchase Agreement.folio");
    let original = directory.path().join("Original.folio");
    fs::write(
        &original,
        crate::file_commands::template_bytes(&template).unwrap(),
    )
    .unwrap();
    let source = Folio::open(&original).unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        workspace.create_from_template(template.clone(), window, cx);
    });
    cx.run_until_parked();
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
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.replace_source_range(0..0, "Draft agreement\n\n", window, cx);
        });
        let id = workspace
            .open_folio_document(&root, "schedule-1.fdoc", window, cx)
            .unwrap();
        workspace.activate(id, window, cx);
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.replace_source_range(0..0, "Draft warranties\n\n", window, cx);
        });
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let drafts = crate::recovery::load(&recovery).unwrap();
    assert!(drafts.error.is_none());
    assert_eq!(drafts.records.len(), 2);

    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(workspace);
    cx.run_until_parked();

    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.restore_session(window, cx);
        workspace.prompt_for_recovery(window, cx);
    });
    click(cx, window, ("restore-draft", 0_usize));
    click(cx, window, ("restore-draft", 0_usize));
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.tabs.entries().len(), 2);
        assert_eq!(
            workspace.tabs.active_id(),
            Some(workspace.tabs.entries()[1].entity_id())
        );
        for (tab, file) in workspace
            .tabs
            .entries()
            .iter()
            .zip(["text.fdoc", "schedule-1.fdoc"])
        {
            let view = tab.read(cx);
            assert!(view.template_stage().is_some());
            assert_eq!(view.folio_path().as_deref(), Some(root.as_path()));
            assert_eq!(view.document_file().as_deref(), Some(file));
        }
    });
    let out = directory.path().join("Recovered.folio");
    cx.dispatch_action(window, commands::Save);
    cx.simulate_new_path_selection(|_| Some(out.clone()));
    cx.run_until_parked();
    let saved = Folio::open(&out).unwrap();
    assert_eq!(saved.documents(), source.documents());
    assert_eq!(saved.fields(), source.fields());
    for name in ["assets/alder-basin-logo.png", "assets/share-register.csv"] {
        assert_eq!(saved.asset(name).unwrap(), source.asset(name).unwrap());
    }
    assert_eq!(
        saved.main_text().unwrap(),
        format!("Draft agreement\n\n{}", source.main_text().unwrap())
    );
    assert_eq!(
        saved.document_text("schedule-1.fdoc").unwrap(),
        format!(
            "Draft warranties\n\n{}",
            source.document_text("schedule-1.fdoc").unwrap()
        )
    );
    assert!(!root.exists());
    assert!(crate::recovery::load(&recovery).unwrap().records.is_empty());
}

#[gpui_kit::test]
fn word_import_and_pdf_and_word_exports_use_the_open_buffer(cx: &mut TestAppContext) {
    use folio_format::Resources as _;
    use folio_package::Folio;

    let directory = tempfile::tempdir().unwrap();
    let word = include_bytes!("../../../crates/folio-docx/tests/fixtures/equipment-loan-word.docx");
    let returned = fixture(directory.path(), "Equipment Loan.docx", word);
    let imported = folio_docx::import(word).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(window, commands::OpenFile);
    cx.simulate_path_prompt_response(|_| Some(vec![returned.clone()]));
    cx.run_until_parked();
    // Nothing is beside the Word file until somebody saves.
    assert!(!returned.with_extension("folio").exists());
    let path = cx.read(|cx| {
        let document = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(document.template_stage().is_some());
        document.folio_path().unwrap()
    });
    let package = Folio::open(&path).unwrap();
    assert_eq!(package.main_text().unwrap(), imported.documents[0].source);
    assert_eq!(package.fields(), Some(&imported.fields));
    assert_eq!(
        folio_entry(&path, "settings.json"),
        imported.fields.entries().next().unwrap().1.as_ref()
    );
    for (name, bytes) in imported.assets {
        assert_eq!(package.asset(&name).unwrap(), bytes);
    }
    cx.read(|cx| {
        let document = workspace.read(cx).tabs.active().unwrap().read(cx);
        // All of it is as it was, so nothing is said.
        assert!(document.exchange_notice.is_none());
    });
    assert!(!cx.has_pending_prompt());

    // Export an unsaved edit in the body with the imported fields.
    let live_source = update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let end = editor.snapshot().len();
            assert!(editor.replace_source_range(
                end..end,
                "\n\nUnsaved export text.\n",
                window,
                cx
            ));
            editor.snapshot().text()
        })
    });
    let parsed = folio_format::parse(&live_source);
    let pdf = directory.path().join("Export.pdf");
    cx.dispatch_action(window, commands::ExportPdf);
    cx.simulate_new_path_selection(|_| Some(pdf.clone()));
    cx.run_until_parked();
    let pdf = fs::read(pdf).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(
        pdf,
        folio_print::layout(&parsed, &package)
            .unwrap()
            .pdf()
            .unwrap()
    );

    let word = directory.path().join("Export.docx");
    cx.dispatch_action(window, commands::ExportWord);
    cx.simulate_new_path_selection(|_| Some(word.clone()));
    cx.run_until_parked();
    let word = fs::read(word).unwrap();
    assert!(word.starts_with(b"PK\x03\x04"));
    assert_eq!(word, folio_docx::export(&parsed, &package).unwrap().bytes);
    assert!(
        folio_docx::import(&word).unwrap().documents[0]
            .source
            .contains("Unsaved export text.")
    );
    assert_eq!(package.main_text().unwrap(), imported.documents[0].source);
    assert_eq!(package.fields(), Some(&imported.fields));
}

#[gpui_kit::test]
fn the_output_is_read_only_and_a_double_click_reveals_source(cx: &mut TestAppContext) {
    use gpui_kit::{
        Modifiers, MouseButton, MouseDownEvent, PlatformInput, ScrollDelta, ScrollEvent,
        TouchPhase, point,
    };

    use crate::documents::DocumentResources;

    let directory = tempfile::tempdir().unwrap();
    let source = "# Agreement\n\nThe buyer shall inspect.\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowPlainText);
    cx.dispatch_action(window, commands::ExpandOutput);
    cx.dispatch_action(window, commands::Bold);
    assert_document(
        cx,
        &workspace,
        source.as_bytes(),
        Selection::caret(0),
        false,
    );

    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    let document = folio_format::parse(source);
    let layout = folio_print::layout(&document, &DocumentResources::Empty).unwrap();
    let line = layout
        .lines(0)
        .iter()
        .find(|line| line.text.starts_with("The buyer"))
        .unwrap();
    let cluster = &line.clusters[2];
    let offset = cluster.source.bytes.start;
    let page = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find(("print-page", 0_usize)).bounds()
        })
        .unwrap();
    let scale = f32::from(page.size.width) / layout.page_size(0).0;
    cx.update_window(window, |_, window, cx| {
        let position = page.origin + point(px(100.), px(100.));
        for (dy, touch_phase) in [(0., TouchPhase::Started), (400., TouchPhase::Moved)] {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                    touch_phase,
                    ..Default::default()
                }),
                cx,
            );
        }
        window.render_frame(cx);
        assert!(window.find(("print-page", 0_usize)).bounds().top() > page.top());
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(Point::default()),
                touch_phase: TouchPhase::Ended,
                ..Default::default()
            }),
            cx,
        );
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find(("print-page", 0_usize)).bounds(), page);
        let position = page.origin
            + point(
                px((cluster.left + (cluster.right - cluster.left) / 4.) * scale),
                px((line.bounds.top + line.bounds.height / 2.) * scale),
            );
        let mut click = |click_count| {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count,
                    first_mouse: false,
                }),
                cx,
            );
            workspace.read(cx).tabs.active().unwrap().read(cx).mode
        };
        // Reading clicks stay in the output.
        assert!(click(1) == Mode::Output);
        click(2);
    })
    .unwrap();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.mode == Mode::PlainText);
    });
    assert_document(
        cx,
        &workspace,
        source.as_bytes(),
        Selection::caret(offset),
        false,
    );
}

fn assert_field_cell(
    cx: &mut TestAppContext,
    workspace: &Entity<Workspace>,
    row: usize,
    column: &'static str,
    editing: bool,
) {
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).selected_field_cell(cx),
            Some((row, column, editing))
        );
    });
}

#[gpui_kit::test]
fn fields_tab_opens_from_command_explorer_and_double_click_and_follows_document_lifetime(
    cx: &mut TestAppContext,
) {
    use gpui_kit::test::ClickOptions;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("Draft.folio");
    let source = "{{deal.seller}}\n\n{{deal.buyer}}\n";
    let deal = br#"{"deal.seller":"","deal.buyer":""}"#;
    let deal = folio_format::Fields::from_json(deal).unwrap();
    folio_package::Folio::create_with_fields(&root, source, &deal, &[]).unwrap();
    let root = dunce::canonicalize(root).unwrap();
    let other = fixture(directory.path(), "Other.folio", b"{{deal.other}}");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &root);
    let doc = cx.read(|cx| workspace.read(cx).tabs.active_id().unwrap());
    cx.dispatch_action(window, commands::ShowContents);
    cx.run_until_parked();
    click(cx, window, crate::explorer::fields_id(&root, "deal"));
    assert_field_cell(cx, &workspace, 0, "fields-value", false);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("folio::ShowPlainText").is_none());
        assert!(window.try_find("rail").is_some());
        assert!(window.try_find("right-rail").is_none());
    })
    .unwrap();
    cx.dispatch_action(window, commands::ShowFields);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(
            tabs.order().collect::<Vec<_>>(),
            [TabId::Document(doc), TabId::Fields(doc)]
        );
    });
    cx.dispatch_action(window, commands::PreviousTab);
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).tabs.active_tab(),
            Some(TabId::Document(doc))
        )
    });
    cx.dispatch_action(window, commands::NextTab);
    assert_field_cell(cx, &workspace, 1, "fields-value", false);

    click(cx, window, ("tab", doc));
    let use_offset = source.find("{{deal.buyer}}").unwrap();
    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(use_offset)], window, cx)
        });
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let offset = editor_click_offset(&workspace, use_offset..source.len() - 1, window, cx);
        window.click_with_options(
            "picture-drop-target",
            ClickOptions::new().with_count(2).with_offset(offset),
            cx,
        );
    })
    .unwrap();
    assert_field_cell(cx, &workspace, 2, "fields-value", false);

    open_document(cx, window, &workspace, &other);
    let second = cx.read(|cx| workspace.read(cx).tabs.active_id().unwrap());
    cx.dispatch_action(window, commands::ShowFields);
    click(cx, window, ("fields-tab", doc));
    assert_field_cell(cx, &workspace, 2, "fields-value", false);
    cx.dispatch_action(window, commands::CloseTab);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(tabs.active_tab(), Some(TabId::Document(doc)));
        assert!(tabs.fields(doc).is_none());
    });
    cx.dispatch_action(window, commands::ShowFields);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.close_tab(doc, window, cx)
    });
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(
            tabs.order().collect::<Vec<_>>(),
            [TabId::Document(second), TabId::Fields(second)]
        );
    });
}

#[gpui_kit::test]
fn fields_grid_handles_spreadsheet_keys(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Draft.folio");
    let fields =
        folio_format::Fields::from_json(br#"{"deal.buyer":"First","deal.seller":"Original"}"#)
            .unwrap();
    folio_package::Folio::create_with_fields(
        &path,
        "{{deal.buyer}} {{deal.seller}} {{deal.buyer}}\n",
        &fields,
        &[],
    )
    .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowFields);
    update(cx, window, &workspace, |workspace, _, cx| {
        let id = workspace.tabs.active_id().unwrap();
        workspace.show_file_of_fields(id, Some("deal"), cx);
    });

    for (keys, row, column, editing) in [
        ("up", 0, "fields-value", false),
        ("left enter", 0, "fields-name", true),
        ("escape", 0, "fields-name", false),
        ("right enter", 0, "fields-value", true),
        ("enter", 1, "fields-value", false),
        ("f2", 1, "fields-value", true),
        ("escape", 1, "fields-value", false),
        ("right", 1, "fields-uses", false),
        ("up tab", 1, "fields-name", false),
        ("shift-tab", 0, "fields-uses", false),
        ("left", 0, "fields-value", false),
    ] {
        cx.simulate_keystrokes(window, keys);
        assert_field_cell(cx, &workspace, row, column, editing);
    }
    cx.simulate_keystrokes(window, "enter");
    cx.simulate_input(window, " appended");
    cx.simulate_keystrokes(window, "tab");
    assert_field_cell(cx, &workspace, 0, "fields-uses", false);
    cx.simulate_keystrokes(window, "shift-tab");
    cx.simulate_input(window, "Replacement");
    cx.simulate_keystrokes(window, "shift-tab");
    assert_field_cell(cx, &workspace, 0, "fields-name", false);
    cx.simulate_keystrokes(window, "down right f2");
    cx.simulate_input(window, " cancelled");
    cx.simulate_keystrokes(window, "escape");
    cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(
            tab.field_values(cx).value("deal.buyer"),
            Some("Replacement")
        );
        assert_eq!(tab.field_values(cx).value("deal.seller"), Some("Original"));
    });
    for (command, buyer) in [
        (commands::Command::Undo, "First appended"),
        (commands::Command::Redo, "Replacement"),
    ] {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(command, window, cx);
        });
        cx.read(|cx| {
            let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert_eq!(tab.field_values(cx).value("deal.buyer"), Some(buyer));
        });
    }
    cx.simulate_keystrokes(window, "f2");
    cx.simulate_input(window, " LLC");
    cx.simulate_keystrokes(
        window,
        if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        },
    );
    click(cx, window, ("field-use", 0_usize));
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(!workspace.tabs.showing_auxiliary());
        let tab = workspace.tabs.active().unwrap().read(cx);
        assert_eq!(
            tab.field_values(cx).value("deal.seller"),
            Some("Original LLC")
        );
        let source = tab.editor.read(cx).snapshot().text();
        let start = source.find("{{deal.seller}}").unwrap();
        assert_eq!(
            tab.editor.read(cx).selections(),
            [Selection {
                anchor: start,
                head: start + "{{deal.seller}}".len()
            }]
        );
    });
}

fn list_document(root: &Path, file: &str, body: &[u8]) {
    let mut folio = folio_package::Folio::open(root).unwrap();
    let mut entries = folio.documents().to_vec();
    entries.push(folio_package::FolioDocument::new(file.to_owned()).unwrap());
    folio
        .write_documents(&entries, &[(file, body)], None)
        .unwrap();
}

#[gpui_kit::test]
fn explorer_opens_part_tabs_and_refreshes_for_package_changes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Draft.folio");
    let deal = folio_format::Fields::from_json(br#"{"deal.buyer":""}"#).unwrap();
    folio_package::Folio::create_with_fields(&root, "Agreement\n", &deal, &[]).unwrap();
    let root = dunce::canonicalize(root).unwrap();
    list_document(&root, "schedule.fdoc", b"Schedule\n");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &root);
    cx.dispatch_action(window, commands::ShowContents);
    cx.run_until_parked();
    click(
        cx,
        window,
        crate::explorer::document_id(&root, "schedule.fdoc"),
    );
    let part_tab = cx.read(|cx| workspace.read(cx).tabs.active_id().unwrap());
    click(cx, window, crate::explorer::fields_id(&root, "deal"));
    cx.read(|cx| {
        assert_eq!(
            workspace.read(cx).tabs.active_tab(),
            Some(TabId::Fields(part_tab))
        );
    });
    cx.dispatch_action(window, commands::PreviousTab);
    assert_document(cx, &workspace, b"Schedule\n", Selection::caret(0), false);
    cx.simulate_input(window, "New ");
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&root, "schedule.fdoc"), b"New Schedule\n");
    assert_eq!(folio_entry(&root, "text.fdoc"), b"Agreement\n");

    list_document(&root, "later.fdoc", b"Later\n");
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.check_documents(window, cx)
    });
    cx.run_until_parked();
    click(
        cx,
        window,
        crate::explorer::document_id(&root, "later.fdoc"),
    );
    assert_document(cx, &workspace, b"Later\n", Selection::caret(0), false);

    click(cx, window, crate::explorer::document_id(&root, "text.fdoc"));
    assert_document(cx, &workspace, b"Agreement\n", Selection::caret(0), false);
    // The one that was changed, and the last that was looked at.
    cx.read(|cx| assert_eq!(workspace.read(cx).tabs.entries().len(), 2));
}

#[gpui_kit::test]
fn the_keyboard_opens_a_folio_in_the_explorer(cx: &mut TestAppContext) {
    use crate::explorer::{assets_id, document_id};

    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap().join("Draft.folio");
    folio_package::Folio::create(&root, "{{deal.buyer}}\n").unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &root);
    cx.dispatch_action(window, commands::ShowExplorer);
    cx.simulate_keystrokes(window, "down right");
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find(document_id(&root, "text.fdoc")).label(),
            Some("Document 1")
        );
        assert!(window.try_find(assets_id(&root)).is_none());
    })
    .unwrap();
    click(cx, window, crate::explorer::support_id(&root));
    click(cx, window, assets_id(&root));
    cx.update_window(window, |_, window, _| {
        assert_eq!(
            window.find((assets_id(&root), "empty")).label(),
            Some("No assets")
        );
    })
    .unwrap();
    assert_eq!(
        folio_package::Folio::open(&root).unwrap().assets().count(),
        0
    );
    click(cx, window, document_id(&root, "text.fdoc"));
    assert_document(
        cx,
        &workspace,
        b"{{deal.buyer}}\n",
        Selection::caret(0),
        false,
    );
}

#[gpui_kit::test]
fn explorer_reuses_an_image_tab_and_jumps_to_the_selected_figure(cx: &mut TestAppContext) {
    use crate::explorer::{asset_id, assets_id};

    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap().join("Draft.folio");
    folio_package::Folio::create(&root, "Agreement\n").unwrap();
    let source = "# Schedule\n\n![Diagram](assets/diagram.png)\n";
    list_document(&root, "schedule.fdoc", source.as_bytes());
    let mut package = folio_package::Folio::open(&root).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(8, 8, image::Rgb([64, 128, 192]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    package
        .add_asset("assets/diagram.png", png.get_ref())
        .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &root);
    crate::chrome::DISK_REVEALS.with(|count| count.set(0));
    let doc = cx.read(|cx| workspace.read(cx).tabs.active_id().unwrap());
    cx.dispatch_action(window, commands::ShowContents);
    cx.run_until_parked();
    click(cx, window, crate::explorer::support_id(&root));
    click(cx, window, assets_id(&root));
    let image_row = asset_id(&root, "assets/diagram.png");
    click(cx, window, image_row.clone());
    let image = cx.read(|cx| workspace.read(cx).tabs.active_tab().unwrap());
    cx.read(|cx| {
        assert!(
            matches!(image, TabId::Image(owner, _) if owner == doc),
            "{image:?}: {:?}",
            workspace.read(cx).status,
        )
    });
    click(cx, window, image_row);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        assert_eq!(tabs.active_tab(), Some(image));
        assert_eq!(
            tabs.order().collect::<Vec<_>>(),
            [TabId::Document(doc), image]
        );
    });
    crate::chrome::DISK_REVEALS.with(|count| assert_eq!(count.get(), 0));
    cx.dispatch_action(window, commands::ActualSize);
    cx.dispatch_action(window, commands::ZoomIn);
    cx.dispatch_action(window, commands::ZoomOut);
    click(cx, window, ("image-use", 0_usize));
    let start = source.find("![").unwrap();
    assert_document(
        cx,
        &workspace,
        source.as_bytes(),
        Selection {
            anchor: start,
            head: source.len(),
        },
        false,
    );
    cx.read(|cx| {
        let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(tab.path(), Some(root.as_path()));
        assert_eq!(tab.document_file().as_deref(), Some("schedule.fdoc"));
        assert_eq!(
            tab.editor.read(cx).selected_figure(),
            Some(start..source.len())
        );
    });
    click(cx, window, ("tab", doc));
    cx.dispatch_action(window, commands::CloseTab);
    cx.read(|cx| {
        assert!(!workspace.read(cx).tabs.order().any(|id| id == image));
    });
}

#[gpui_kit::test]
fn package_properties_reports_members_and_edits_metadata_in_document_history(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap().join("Draft.folio");
    let settings_of =
        |fields: &folio_format::Fields| fields.entries().next().unwrap().1.into_owned();
    let source = b"{{deal.buyer}}\n";
    let original_fields = b"{\n\t\"title\": \"Dr\\u0061ft\"\n}\n";
    let edited_fields = b"{\n\t\"title\": \"Dr\\u0061ft\",\n\t\"language\": \"en-GB\"\n}\n";
    let fields = folio_format::Fields::from_entries([
        ("settings.json", original_fields.as_slice()),
        ("fields/deal.json", b"{\"buyer\": \"Acme\"}\n"),
    ])
    .unwrap();
    let assets = [("assets/data.csv".into(), b"item,price\n".to_vec())];
    folio_package::Folio::create_with_fields(
        &root,
        std::str::from_utf8(source).unwrap(),
        &fields,
        &assets,
    )
    .unwrap();
    let schedule = b"Schedule for {{deal.seller}}\n";
    list_document(&root, "schedule.fdoc", schedule);
    let size = fs::metadata(&root).unwrap().len() as usize;
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    open_document(cx, window, &workspace, &root);
    let selection = Selection { anchor: 7, head: 2 };
    let schedule_id = update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![selection], window, cx)
        });
        workspace
            .open_folio_document(&root, "schedule.fdoc", window, cx)
            .unwrap()
    });
    cx.dispatch_action(window, commands::Properties);
    cx.read(|cx| {
        let tabs = &workspace.read(cx).tabs;
        let id = tabs.active_id().unwrap();
        assert_eq!(tabs.active_tab(), Some(TabId::Properties(id)));
        let facts = &tabs.properties(id).unwrap().facts;
        let view = tabs.get(id).unwrap().read(cx);
        assert_eq!(facts.path.as_deref(), Some(root.as_path()));
        assert_eq!(facts.size, Some(size as u64));
        assert_eq!(facts.modified, fs::metadata(&root).unwrap().modified().ok());
        assert_eq!(facts.created, fs::metadata(&root).unwrap().created().ok());
        assert_eq!(facts.documents, ["Document 1", "schedule"]);
        assert_eq!(
            (facts.assets, facts.asset_size),
            (1, assets[0].1.len() as u64)
        );
        assert_eq!(facts.fields(view, &view.field_values(cx)), (2, 3));
        assert_eq!(facts.format_version, Some(1));
    });
    click(cx, window, "property-value-language");
    cx.simulate_input(window, "en-GB");
    cx.simulate_keystrokes(window, "enter");
    let check = |cx: &mut TestAppContext, expected, bytes: &[u8], dirty| {
        assert_document(cx, &workspace, source, selection, dirty);
        cx.read(|cx| {
            let tabs = &workspace.read(cx).tabs;
            for tab in [tabs.active().unwrap(), tabs.get(schedule_id).unwrap()] {
                let values = tab.read(cx).field_values(cx);
                assert_eq!(values.language(), expected);
                assert_eq!(settings_of(&values), bytes);
            }
        });
    };
    check(cx, Some("en-GB"), edited_fields, true);
    cx.dispatch_action(window, commands::Undo);
    check(cx, None, original_fields, false);
    cx.dispatch_action(window, commands::Redo);
    check(cx, Some("en-GB"), edited_fields, true);
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&root, "settings.json"), edited_fields);
    assert_eq!(folio_entry(&root, "text.fdoc"), source);
    assert_eq!(folio_entry(&root, "schedule.fdoc"), schedule);
}

#[gpui_kit::test]
fn unsupported_spelling_language_displays_a_localized_document_notice(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", b"The agrement was signed.\n");
    let fields = folio_format::Fields::from_json(br#"{"language":"zxx"}"#).unwrap();
    write_folio_fields(&path, &fields);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.simulate_next_frame(cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("spelling-language-notice").label(),
            Some("Spelling dictionary unavailable for zxx.")
        );
    })
    .unwrap();
    update(cx, window, &workspace, |workspace, _, cx| {
        workspace.tabs.active().unwrap().update(cx, |view, cx| {
            assert!(view.commit_field("language", "", cx));
        });
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("spelling-language-notice").is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn save_and_document_close_commit_a_field_draft_before_checking_for_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture(dir.path(), "Draft.folio", b"Buyer: {{deal.buyer}}\n");
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowFields);
    cx.simulate_input(window, "Day");
    cx.dispatch_action(window, commands::Save);
    assert_eq!(
        folio_entry(&path, "fields/deal.json"),
        b"{\n  \"buyer\": \"Day\"\n}\n"
    );

    cx.simulate_input(window, "Harbor");
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.close_tab(workspace.tabs.active_id().unwrap(), window, cx);
    });
    cx.simulate_prompt_answer(&tr("cancel"));
    cx.run_until_parked();
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.dirty);
        assert_eq!(view.field_values(cx).value("deal.buyer"), Some("Harbor"));
    });
}

#[gpui_kit::test]
fn package_field_commit_saves_exact_bytes_and_uses_document_history(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Deal.folio");
    let source = b"Buyer: {{deal.buyer}}\n\nMore text.\n";
    let original = b"{ \"buyer\" : \"\", \"z\" : \"\\u00e9\" }\n";
    let changed = b"{ \"buyer\" : \"Rowan LLC\", \"z\" : \"\\u00e9\" }\n";
    folio_package::Folio::create_with_fields(
        &path,
        std::str::from_utf8(source).unwrap(),
        &deal(original),
        &[],
    )
    .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowFields);
    click(cx, window, ("fields-uses", 1_usize));
    click(cx, window, ("field-use", 0_usize));
    let selection = Selection {
        anchor: 7,
        head: 21,
    };

    let assert_fields = |cx: &mut TestAppContext, expected: &[u8], dirty| {
        assert_document(cx, &workspace, source, selection, dirty);
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let fields = view.editor.read(cx).package_fields().unwrap();
            assert_eq!(fields.entries().last().unwrap().1.as_ref(), expected);
        });
        assert_eq!(folio_entry(&path, "text.fdoc"), source);
    };
    let (undo, redo) = if cfg!(target_os = "macos") {
        ("cmd-z", "cmd-shift-z")
    } else {
        ("ctrl-z", "ctrl-y")
    };
    cx.dispatch_action(window, commands::ShowFields);
    click(cx, window, ("fields-value", 1_usize));
    cx.simulate_input(window, "Rowan");
    cx.simulate_input(window, " LLC");
    assert_fields(cx, original, false);
    cx.simulate_keystrokes(window, "enter");
    assert_fields(cx, changed, true);
    assert_eq!(folio_entry(&path, "fields/deal.json"), original);

    cx.simulate_keystrokes(window, undo);
    assert_fields(cx, original, false);
    cx.simulate_keystrokes(window, redo);
    assert_fields(cx, changed, true);
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert_eq!(folio_entry(&path, "fields/deal.json"), changed);
    assert_fields(cx, changed, false);

    cx.dispatch_action(window, commands::CloseTab);
    cx.simulate_keystrokes(window, undo);
    assert_fields(cx, original, true);
    cx.dispatch_action(window, commands::ShowFields);
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert_eq!(folio_entry(&path, "fields/deal.json"), original);
    assert_fields(cx, original, false);
    cx.dispatch_action(window, commands::CloseTab);
    cx.simulate_keystrokes(window, redo);
    assert_fields(cx, changed, true);
}

#[gpui_kit::test]
fn editing_at_the_end_of_a_package_field_preserves_existing_line_breaks_and_tabs(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Deal.folio");
    let source = "{{deal.buyer}}\n";
    folio_package::Folio::create(&path, source).unwrap();
    let original = br#"{ "buyer" : "First\r\n\tSecond" }"#;
    write_folio_fields(&path, &deal(original));
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowFields);
    cx.simulate_keystrokes(window, "enter enter");
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&path, "fields/deal.json"), original);

    cx.simulate_keystrokes(window, "up f2");
    cx.simulate_input(window, " appended");
    cx.simulate_keystrokes(window, "enter");
    assert_document(cx, &workspace, source.as_bytes(), Selection::caret(0), true);
    cx.dispatch_action(window, commands::Save);
    assert_eq!(
        folio_entry(&path, "fields/deal.json"),
        br#"{ "buyer" : "First\r\n\tSecond appended" }"#
    );
    cx.dispatch_action(window, commands::CloseTab);
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, &workspace, source.as_bytes(), Selection::caret(0), true);
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&path, "fields/deal.json"), original);
}

#[gpui_kit::test]
fn markdown_opens_in_source_and_saves_the_original_bytes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let source = b"\xef\xbb\xbf---\r\nbuyer: Acme\r\n---\r\n# Heading\n**{{deal.buyer}}**\r\n";
    let path = fixture(dir.path(), "Draft.md", source);
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    for command in [
        commands::Command::ShowRichText,
        commands::Command::ExpandOutput,
        commands::Command::Bold,
    ] {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.run(command, window, cx)
        });
    }
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let view = workspace.tabs.active().unwrap().read(cx);
        assert!(view.mode == Mode::PlainText);
        assert!(view.syntax.document.source().is_empty());
        assert!(view.editor.read(cx).package_fields().is_none());
    });
    cx.dispatch_action(window, commands::Save);
    assert_eq!(fs::read(&path).unwrap(), source);
    assert_document(cx, &workspace, source, Selection::caret(0), false);
    let copy = dir.path().join("Copy.md");
    cx.dispatch_action(window, commands::SaveAs);
    cx.simulate_new_path_selection(|_| Some(copy.clone()));
    cx.run_until_parked();
    assert_eq!(fs::read(copy).unwrap(), source);
}

#[gpui_kit::test]
fn field_only_recovery_restores_unsaved_package_values(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Draft.folio");
    let data = dir.path().join("data");
    let source = b"Buyer: {{deal.buyer}}\n";
    folio_package::Folio::create(&path, std::str::from_utf8(source).unwrap()).unwrap();
    let (window, workspace) = open_workspace(cx, &data);
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    open_document(cx, window, &workspace, &path);
    cx.dispatch_action(window, commands::ShowFields);
    cx.simulate_input(window, "Day");
    cx.simulate_keystrokes(window, "enter");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let recovery = data.join("Recovery");
    assert_eq!(fs::read_dir(&recovery).unwrap().count(), 1);
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    drop(workspace);
    cx.run_until_parked();

    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, Workspace::prompt_for_recovery);
    click(cx, window, ("restore-draft", 0_usize));
    assert_document(cx, &workspace, source, Selection::caret(0), true);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.field_values(cx).value("deal.buyer"), Some("Day"));
    });
    assert_eq!(folio_entry(&path, "settings.json"), b"{}\n");
    cx.dispatch_action(window, commands::Save);
    assert_eq!(
        folio_entry(&path, "fields/deal.json"),
        b"{\n  \"buyer\": \"Day\"\n}\n"
    );
    assert_eq!(fs::read_dir(recovery).unwrap().count(), 0);
    assert_document(cx, &workspace, source, Selection::caret(0), false);
}

#[gpui_kit::test]
fn external_field_changes_conflict_with_unsaved_folio_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Draft.folio");
    let source = "Buyer: {{deal.buyer}}\n";
    folio_package::Folio::create(&path, source).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.simulate_input(window, "Edited ");

    let fields = b"{ \"buyer\" : \"External\" }\r\n";
    write_folio_fields(&path, &deal(fields));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.check_documents(window, cx);
    });
    let edited = b"Edited Buyer: {{deal.buyer}}\n";
    let selection = Selection::caret(7);
    assert_document(cx, &workspace, edited, selection, true);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.active().unwrap().read(cx);
        assert!(view.conflict.is_some());
        assert_eq!(view.field_values(cx).value("deal.buyer"), None);
    });

    click(cx, window, "keep-mine");
    cx.dispatch_action(window, commands::Save);
    assert_eq!(folio_entry(&path, "text.fdoc"), edited);
    assert_eq!(folio_entry(&path, "fields/deal.json"), fields);
    assert_document(cx, &workspace, edited, selection, false);
}

#[gpui_kit::test]
fn workspace_search_shortcut_cancels_the_old_query_and_selects_a_part(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("Documents");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("Contract.folio");
    let main = "Discontinued\n";
    folio_package::Folio::create(&path, main).unwrap();
    let part = b"Terms: **pay**ment is due.\n";
    list_document(&path, "terms.fdoc", part);
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(folder, window, cx);
        workspace.open_path(path.clone(), window, cx);
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![Selection::caret(3)], window, cx)
        });
        workspace.run(Command::ShowFiles, window, cx);
    });
    let shortcut = if cfg!(target_os = "macos") {
        "cmd-shift-f"
    } else {
        "ctrl-shift-f"
    };
    cx.simulate_keystrokes(window, shortcut);
    cx.read(|cx| assert!(cx.global::<Settings>().panels.visible(Panel::Search)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("Discontinued", cx);
    })
    .unwrap();
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    cx.simulate_keystrokes(window, select_all);
    cx.update_window(window, |_, window, cx| window.input("payment", cx))
        .unwrap();
    cx.run_until_parked();
    click(cx, window, "search-hit-0-0-0");
    assert_document(
        cx,
        &workspace,
        part,
        Selection {
            anchor: 9,
            head: 18,
        },
        false,
    );
    cx.dispatch_action(window, commands::Back);
    assert_document(cx, &workspace, main.as_bytes(), Selection::caret(3), false);
    cx.dispatch_action(window, commands::Forward);
    assert_document(
        cx,
        &workspace,
        part,
        Selection {
            anchor: 9,
            head: 18,
        },
        false,
    );
}

#[gpui_kit::test]
fn view_spelling_toggle_persists_the_setting(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, directory.path());
    assert!(Settings::parse("{}").unwrap().spelling.check);
    cx.read(|cx| assert!(cx.global::<Settings>().spelling.check));
    cx.dispatch_action(window, commands::ToggleSpelling);
    cx.read(|cx| assert!(!cx.global::<Settings>().spelling.check));
    flush_settings(cx);
    let settings = fs::read_to_string(directory.path().join("settings.json")).unwrap();
    assert!(!Settings::parse(&settings).unwrap().spelling.check);
    cx.dispatch_action(window, commands::ToggleSpelling);
    cx.read(|cx| assert!(cx.global::<Settings>().spelling.check));
    cx.read(|cx| assert!(workspace.read(cx).status.is_none()));
}

#[gpui_kit::test]
fn start_numbering_at_writes_the_start_value_with_history_in_both_modes(cx: &mut TestAppContext) {
    use Command::*;

    let cases = [
        (
            "#. Sale\n#. Café\n#. Tail",
            "5",
            "#. Sale\n#. Café {start=5}\n#. Tail",
        ),
        (
            "#. Sale\n#. Café {#cafe start=5}",
            "",
            "#. Sale\n#. Café {#cafe}",
        ),
        (
            "#. Sale\n#. Café {start=5}",
            "12",
            "#. Sale\n#. Café {start=12}",
        ),
        (
            "1. Sale\n2. Café\n#. Tail",
            "7",
            "1. Sale\n2. Café {start=7}\n#. Tail",
        ),
    ];
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let bytes = |source: &str| format!("{source}\n");
    for (index, (original, typed, changed)) in cases.into_iter().enumerate() {
        for mode in [ShowRichText, ShowPlainText] {
            let original_bytes = bytes(original);
            let changed_bytes = bytes(changed);
            let path = fixture(
                directory.path(),
                &format!("Start {index} {}.folio", mode.label()),
                original_bytes.as_bytes(),
            );
            open_document(cx, window, &workspace, &path);
            cx.update_window(window, |_, window, cx| {
                window.dispatch_action(mode.action(), cx)
            })
            .unwrap();
            let caret = |source: &str| Selection::caret(source.find("Café").unwrap() + 1);
            let (before, after) = (caret(original), caret(changed));
            update(cx, window, &workspace, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.set_selections(vec![before], window, cx)
                });
            });
            cx.update_window(window, |_, window, cx| {
                window.dispatch_action(StartNumberingAt.action(), cx)
            })
            .unwrap();
            cx.run_until_parked();
            update(cx, window, &workspace, |workspace, window, cx| {
                let Some(Overlay::NumberStart {
                    input,
                    typed: literal,
                    ..
                }) = &workspace.overlay
                else {
                    panic!("the command should ask for the number");
                };
                assert_eq!(*literal, original.contains("2. Café"));
                let current = if original.contains("start=5") {
                    "5"
                } else {
                    ""
                };
                assert_eq!(input.read(cx).value().as_ref(), current);
                input.update(cx, |input, cx| input.set_value("five", window, cx));
                workspace.confirm_number_start(window, cx);
                let Some(Overlay::NumberStart { input, invalid, .. }) = &workspace.overlay else {
                    panic!("a word is not a number");
                };
                assert!(*invalid);
                input.update(cx, |input, cx| input.set_value(typed, window, cx));
                workspace.confirm_number_start(window, cx);
                assert!(workspace.overlay.is_none());
            });
            assert_document(cx, &workspace, changed_bytes.as_bytes(), after, true);
            cx.dispatch_action(window, commands::Undo);
            assert_document(cx, &workspace, original_bytes.as_bytes(), before, false);
            cx.dispatch_action(window, commands::Redo);
            assert_document(cx, &workspace, changed_bytes.as_bytes(), after, true);
            cx.dispatch_action(window, commands::Undo);
            cx.dispatch_action(window, commands::CloseTab);
        }
    }
}
