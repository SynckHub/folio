use std::path::Path;

use gpui_kit::{
    App, AppContext, ElementId, Focusable, FontWeight, Pixels, SharedString, TestAppContext,
    TextRun, Window, black,
    component::ActiveTheme as _,
    font, px,
    test::{TestQueryExt, TestWindowExt},
};

use super::{fixture, open_document, open_workspace, update};
use crate::{commands, explorer::file_id, l10n::tr, metrics};
use shell::settings::InterfaceSize;

#[test]
fn folio_ui_uses_metrics() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sizes = shell::metrics::written::sizes(&source);
    // The zoomed editor gutter is document geometry.
    sizes.retain(|size| !size.ends_with(": gutter_size: px(12. * zoom),"));
    assert!(
        sizes.is_empty(),
        "Use metrics tokens for Folio UI sizes:\n{}",
        sizes.join("\n")
    );
}

#[gpui_kit::test]
fn compact_layout_uses_metrics(cx: &mut TestAppContext) {
    check_layout(cx, InterfaceSize::Compact, 24., 12.);
}

#[gpui_kit::test]
fn standard_layout_uses_metrics(cx: &mut TestAppContext) {
    check_layout(cx, InterfaceSize::Standard, 28., 13.);
}

#[gpui_kit::test]
fn large_layout_uses_metrics(cx: &mut TestAppContext) {
    check_layout(cx, InterfaceSize::Large, 32., 14.);
}

#[gpui_kit::test]
fn document_context_menu_returns_focus_to_the_editor(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"# Heading");
    let (window, workspace) = open_workspace(cx, &directory.path().join("settings"));
    open_document(cx, window, &workspace, &path);
    let focus = cx.read(|cx| {
        let document = workspace.read(cx).tabs.active().unwrap().read(cx);
        document.editor.read(cx).focus_handle(cx)
    });
    cx.update_window(window, |_, window, cx| {
        window.right_click("picture-drop-target", cx);
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.within("popup-menu").find_by_label(&tr("paste"));
        assert!(!focus.is_focused(window));
        window.press("escape", cx);
        assert!(focus.is_focused(window));
    })
    .unwrap();
}

fn check_layout(cx: &mut TestAppContext, interface_size: InterfaceSize, row: f32, text: f32) {
    let directory = tempfile::tempdir().unwrap();
    let source =
        "# Agreement\n\n## Confidential terms\n\nThe confidential information is protected.\n";
    let doc = fixture(directory.path(), "Files/Medley.folio", source.as_bytes());
    let folder = doc.parent().unwrap().to_path_buf();
    let (window, workspace) = open_workspace(cx, &directory.path().join("settings"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.change_settings(
            |settings| settings.interface.interface_size = interface_size,
            window,
            cx,
        );
        workspace.open_path(folder.clone(), window, cx);
    });
    open_document(cx, window, &workspace, &doc);
    cx.dispatch_action(window, commands::ShowOutline);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(metrics::row(cx), px(row));
        assert_eq!(metrics::text(cx), px(text));
        let folder_id = file_id(&folder);
        let doc_id = file_id(&doc);
        let first = ElementId::from(("outline-entry", 0_usize));
        let second = ElementId::from(("outline-entry", source.find("##").unwrap()));
        for id in [&folder_id, &doc_id, &first, &second] {
            assert_eq!(
                window.find(id.clone()).bounds().size.height,
                metrics::row(cx)
            );
        }
        assert_eq!(
            measured_text(window, &doc_id, "Medley").left()
                - measured_text(window, &folder_id, "Files").left(),
            metrics::INDENT,
        );
        assert_eq!(
            measured_text(window, &second, "Confidential terms").left()
                - measured_text(window, &first, "Agreement").left(),
            metrics::INDENT,
        );
        assert_eq!(
            window.find("left-panel-header").bounds().size.height,
            metrics::PANEL_HEADER
        );
        assert_eq!(
            window.find("ribbon-card").bounds().size.height,
            metrics::RIBBON_CARD
        );
        for (id, width) in [("rail", metrics::RAIL), ("right-rail", metrics::RAIL)] {
            assert_eq!(window.find(id).bounds().size.width, width);
        }
        check_text(
            window,
            cx,
            "left-panel-header",
            tr("explorer"),
            metrics::text(cx),
            FontWeight::SEMIBOLD,
        );
        check_text(
            window,
            cx,
            doc_id,
            "Medley".into(),
            metrics::text(cx),
            FontWeight::NORMAL,
        );
    })
    .unwrap();

    cx.dispatch_action(window, commands::SearchWorkspace);
    cx.update_window(window, |_, window, cx| window.input("confidential", cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find("search-hit-0-0-0").bounds().size.height,
            metrics::row(cx),
        );
        assert_eq!(
            window.find("search-input").bounds().size.height,
            metrics::control(cx),
        );
        assert_eq!(
            window
                .within("left-sidebar")
                .find("find-match-case")
                .bounds()
                .size
                .height,
            metrics::control(cx),
        );
        check_text(
            window,
            cx,
            "left-sidebar",
            tr("find-match-case"),
            metrics::text_small(cx),
            FontWeight::NORMAL,
        );
    })
    .unwrap();

    cx.dispatch_action(window, commands::QuickOpen);
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(
            window.find_all_by_role(gpui_kit::Role::ListBoxOption)[0]
                .bounds()
                .size
                .height,
            metrics::row(cx),
        );
        window.press("escape", cx);
    })
    .unwrap();
    // Settings covers the window's own controls, so look at these first.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        for id in ["document-tabs", "ribbon-tab-list"] {
            assert_eq!(window.find(id).role(), Some(gpui_kit::Role::TabList));
        }
        assert_eq!(window.find("rail").role(), Some(gpui_kit::Role::Toolbar));
        assert!(
            window
                .find_all_by_role(gpui_kit::Role::Tab)
                .iter()
                .any(|tab| { tab.label() == Some("Home") && tab.selected() == Some(true) })
        );
    })
    .unwrap();
    cx.dispatch_action(window, commands::Settings);
    super::settings_page(cx, window, "appearance");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let theme = window.find("theme");
        assert_eq!(theme.bounds().size.height, metrics::control(cx));
        assert_eq!(theme.label(), Some("Theme · Automatic"));
        assert_eq!(
            window.find("settings-view").role(),
            Some(gpui_kit::Role::Region)
        );
        window.click("theme", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.find("popup-menu").focused(), Some(true));
        let current = window.within("popup-menu").find_by_label("Automatic");
        assert_eq!(current.role(), Some(gpui_kit::Role::MenuItem));
        assert_eq!(current.checked(), Some(true));
        window.press("escape", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("popup-menu").is_none());
    })
    .unwrap();
}

fn measured_text(window: &Window, id: &ElementId, text: &str) -> gpui_kit::Bounds<Pixels> {
    gpui_kit::base::test_support::texts(window)
        .into_iter()
        .find(|snapshot| snapshot.path().contains(id) && snapshot.text() == text)
        .unwrap_or_else(|| panic!("missing rendered text {text:?} in {id:?}"))
        .bounds()
}

fn check_text(
    window: &Window,
    cx: &App,
    id: impl Into<ElementId>,
    text: SharedString,
    expected: Pixels,
    weight: FontWeight,
) {
    let width = measured_text(window, &id.into(), &text).size.width;
    let mut font = font(cx.theme().font_family.clone());
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(text.clone(), expected, &[run], None);
    assert!(
        (width - shaped.width()).abs() <= px(1.),
        "{text:?} width {width:?} at {expected:?}"
    );
}
