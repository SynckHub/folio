use gpui_kit::{
    AnyWindowHandle, AppContext as _, ElementId, TestAppContext, px, size, test::TestWindowExt,
};

use super::{click, fixture, flush_settings, open_document, open_workspace, settings_page};
use crate::{
    commands,
    preferences::{ReadingWidth, Settings},
    workspace::Overlay,
};

fn shown(cx: &mut TestAppContext, window: AnyWindowHandle, key: &'static str) -> bool {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window
            .try_find((ElementId::from("setting-row"), key))
            .is_some()
    })
    .unwrap()
}

fn heading(cx: &mut TestAppContext, window: AnyWindowHandle) -> String {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("settings-heading").label().unwrap().to_owned()
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_search_finds_settings_on_every_page(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, directory.path());
    cx.dispatch_action(window, commands::Settings);
    assert_eq!(heading(cx, window), "General");
    assert!(shown(cx, window, "author") && !shown(cx, window, "theme"));

    // By name, by what it does, by one of its choices, by its heading, and
    // with the words in any order.
    for (words, key, other) in [
        ("THEME", "theme", "author"),
        ("proportion", "rich-text-size", "theme"),
        ("dark", "theme", "settings-spelling"),
        ("plain font", "plain-text-font", "rich-text-font"),
        ("outline panels", "panel-outline", "theme"),
        ("bold", "folio::Bold", "author"),
    ] {
        cx.simulate_input(window, words);
        assert!(shown(cx, window, key), "{words} does not find {key}");
        assert!(!shown(cx, window, other), "{words} finds {other}");
        assert_eq!(heading(cx, window), "Search results");
        cx.simulate_keystrokes(window, "escape");
        assert_eq!(heading(cx, window), "General");
    }
    cx.simulate_input(window, "zzz");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("settings-no-match").is_some());
    })
    .unwrap();
    // A page on the left ends the search.
    settings_page(cx, window, "writing");
    assert_eq!(heading(cx, window), "Writing");
    assert!(shown(cx, window, "page-width"));

    click(cx, window, "close-settings");
    cx.read(|cx| assert!(workspace.read(cx).overlay.is_none()));
}

#[gpui_kit::test]
fn a_changed_setting_goes_back_alone_or_with_its_page(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "settings.json",
        br#"{"appearance":"dark","reading-width":"wide","text-zoom":130,"spelling":{"check":false}}"#,
    );
    let (window, _) = open_workspace(cx, directory.path());
    cx.dispatch_action(window, commands::Settings);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("restore-settings").is_none());
    })
    .unwrap();
    settings_page(cx, window, "writing");
    click(cx, window, (ElementId::from("reset-setting"), "page-width"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .try_find((ElementId::from("reset-setting"), "page-width"))
                .is_none()
        );
        let settings = cx.global::<Settings>();
        assert!(settings.reading_width == ReadingWidth::Page);
        assert_eq!(settings.text_zoom, 130);
    })
    .unwrap();
    click(cx, window, "restore-settings");
    flush_settings(cx);
    cx.read(|cx| {
        let settings = cx.global::<Settings>();
        assert_eq!(settings.text_zoom, 100);
        // The other pages keep theirs.
        assert!(!settings.spelling.check);
        assert!(settings.interface.appearance == shell::settings::Appearance::Dark);
    });
}

#[gpui_kit::test]
fn the_name_is_saved_as_it_is_typed(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, directory.path());
    cx.dispatch_action(window, commands::Settings);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("settings-author", cx);
    })
    .unwrap();
    cx.simulate_input(window, "Ada Lovelace");
    cx.read(|cx| {
        assert_eq!(cx.global::<Settings>().interface.author, "Ada Lovelace");
        assert!(matches!(
            workspace.read(cx).overlay,
            Some(Overlay::Settings(_))
        ));
    });
    // A click between the settings leaves Escape working.
    click(cx, window, "settings-heading");
    cx.simulate_keystrokes(window, "escape");
    cx.read(|cx| assert!(workspace.read(cx).overlay.is_none()));
}

#[gpui_kit::test]
fn settings_move_panels_with_buttons(cx: &mut TestAppContext) {
    use crate::workspace::Panel::*;
    use shell::panels::{
        SidebarSide::{Left, Right},
        arrangement::MovablePanel,
    };

    let directory = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, directory.path());
    cx.dispatch_action(window, commands::Settings);
    settings_page(cx, window, "panels");
    let places = |cx: &TestAppContext| {
        cx.read(|cx| {
            let panels = &cx.global::<Settings>().panels;
            (panels.panels(Left).to_vec(), panels.panels(Right).to_vec())
        })
    };
    click(
        cx,
        window,
        (ElementId::from("panel-down"), "panel-explorer"),
    );
    assert_eq!(places(cx).0, [Search, Explorer]);
    for panel in ["panel-search", "panel-explorer"] {
        click(cx, window, (ElementId::from("panel-side"), panel));
    }
    assert_eq!(places(cx).0, []);
    assert!(shown(cx, window, "no-panels"));
    click(cx, window, "restore-settings");
    assert_eq!(places(cx).0, crate::workspace::Panel::LEFT);
    assert_eq!(places(cx).1, crate::workspace::Panel::RIGHT);
}

#[gpui_kit::test]
fn settings_fit_the_smallest_window(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, _) = open_workspace(cx, directory.path());
    cx.simulate_window_resize(window, crate::metrics::WINDOW_MIN);
    cx.dispatch_action(window, commands::Settings);
    for page in [
        "general",
        "appearance",
        "writing",
        "editing",
        "panels",
        "shortcuts",
    ] {
        settings_page(cx, window, page);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let view = window.find("settings-view").bounds();
            assert!(view.size.height < window.viewport_size().height);
            assert!(view.size.width < window.viewport_size().width);
            assert!(window.find("close-settings").bounds().right() <= view.right());
        })
        .unwrap();
    }
    cx.simulate_window_resize(window, size(px(1600.), px(1200.)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("settings-view").bounds().size.height,
            crate::metrics::SETTINGS.height
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_command_never_acts_behind_the_settings(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    let open = |cx: &TestAppContext| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            (workspace.overlay.is_some(), workspace.tabs.entries().len())
        })
    };
    cx.dispatch_action(window, commands::Settings);
    cx.simulate_input(window, "theme");
    cx.dispatch_action(window, commands::Settings);
    assert_eq!(heading(cx, window), "Search results");
    cx.dispatch_action(window, commands::CloseTab);
    assert_eq!(open(cx), (false, 1));
    cx.dispatch_action(window, commands::Settings);
    cx.dispatch_action(window, commands::ShowOutline);
    assert_eq!(open(cx), (false, 1));
}

#[gpui_kit::test]
fn the_shortcuts_file_is_made_once_and_never_overwritten(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (window, workspace) = open_workspace(cx, directory.path());
    let path = cx.read(|cx| workspace.read(cx).keymap_path());
    cx.dispatch_action(window, commands::Settings);
    settings_page(cx, window, "shortcuts");
    click(cx, window, "open-keymap");
    let made: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(made, serde_json::json!([{ "bindings": {} }]));
    let own = br#"[{"bindings":{"cmd-j":"folio::Bold"}}]"#;
    std::fs::write(&path, own).unwrap();
    click(cx, window, "open-keymap");
    assert_eq!(std::fs::read(&path).unwrap(), own);
}
