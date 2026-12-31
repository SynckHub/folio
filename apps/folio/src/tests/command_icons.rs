use std::sync::Arc;

use gpui_kit::{
    HeadlessAppContext, MonochromeSprite, NoopTextSystem, PolychromeSprite, SharedString,
    WindowHandle, component::menu::PopupMenuItem, rgb,
};

use super::*;
use crate::{
    palette::{CommandFamily, Palette},
    ui_assets::FolioAssets,
};

#[test]
fn commands_share_glyphs_and_family_inks_with_menus() {
    let light = Palette::new(false, Default::default()).ink(rgb(0x314159).into());
    let dark = Palette::new(true, Default::default()).ink(rgb(0xe4d2c0).into());
    for &command in Command::ALL {
        let (light_ink, dark_ink) = match command.family() {
            CommandFamily::Blue => (0x2b579a, 0x6ca0f2),
            CommandFamily::Green => (0x107c41, 0x54b054),
            CommandFamily::Orange => (0xca5010, 0xf0954a),
            CommandFamily::Red => (0xc4314b, 0xf07885),
            CommandFamily::Neutral => (0x314159, 0xe4d2c0),
        };
        for (palette, expected_ink) in [(light, light_ink), (dark, dark_ink)] {
            assert_eq!(command.family().color(palette), rgb(expected_ink).into());
            let ribbon = command.icon(palette).map(|icon| (icon.glyph, icon.ink));
            assert_eq!(
                ribbon,
                command
                    .glyph()
                    .map(|glyph| (glyph, rgb(expected_ink).into())),
                "{}",
                command.name(),
            );
            let PopupMenuItem::Item { icon, .. } =
                command.popup_item(SharedString::from(command.name()), palette)
            else {
                panic!("{} lost the standard menu row", command.name());
            };
            assert_eq!(icon.is_some(), ribbon.is_some(), "{}", command.name());
        }
    }
}

fn headless_workspace(data: &Path) -> (HeadlessAppContext, WindowHandle<Workspace>) {
    let mut cx = HeadlessAppContext::with_asset_source(
        Arc::new(NoopTextSystem::new()),
        Arc::new(FolioAssets),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        folio_editor::bind_keys(cx);
    });
    let window = cx
        .open_window(metrics::WINDOW, |window, cx| {
            cx.new(|cx| Workspace::new(data.to_owned(), window, cx))
        })
        .unwrap();
    (cx, window)
}

fn painted_icon(window: &Window, row: Bounds<gpui_kit::Pixels>, ink: u32) -> MonochromeSprite {
    let scale = window.scale_factor();
    let row = row.scale(scale);
    let sprite = window
        .rendered_scene()
        .monochrome_sprites
        .iter()
        .find(|sprite| row.contains(&sprite.bounds.center()) && sprite.color == rgb(ink).into())
        .copied()
        .expect("menu or ribbon row should paint the command's family ink");
    assert_eq!(
        sprite.bounds.size,
        size(metrics::ICON, metrics::ICON).scale(scale)
    );
    sprite
}

#[test]
fn explorer_row_menu_paints_insert_and_file_family_icons() {
    let scratch = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(scratch.path()).unwrap();
    let data = root.join("data");
    fixture(&data, "settings.json", br#"{"appearance":"dark"}"#);
    let path = root.join("Agreement.folio");
    folio_package::Folio::create(&path, "Agreement").unwrap();
    let (mut cx, window) = headless_workspace(&data);
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.open_path(path.clone(), window, cx);
            workspace.show_contents(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.right_click(crate::explorer::file_id(&path), cx);
    })
    .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let item = window.within("popup-menu").find_by_label(&tr("copy-path"));
        painted_icon(window, item.bounds(), 0x6ca0f2);
    })
    .unwrap();
}

/// The ribbon and its menus have icons with colours of their own.
fn painted_picture(window: &Window, row: Bounds<gpui_kit::Pixels>) -> PolychromeSprite {
    let scale = window.scale_factor();
    let row = row.scale(scale);
    let sprites = &window.rendered_scene().polychrome_sprites;
    let sprite = sprites
        .iter()
        .find(|sprite| row.contains(&sprite.bounds.center()))
        .expect("menu or ribbon row should paint the picture of its command");
    assert_eq!(
        sprite.bounds.size,
        size(metrics::ICON, metrics::ICON).scale(scale)
    );
    *sprite
}

#[test]
fn ribbon_dropdown_paints_the_same_file_icon_as_its_trigger() {
    let scratch = tempfile::tempdir().unwrap();
    fixture(
        scratch.path(),
        "settings.json",
        br#"{"appearance":"light"}"#,
    );
    let (mut cx, window) = headless_workspace(scratch.path());
    let path = fixture(scratch.path(), "Draft.folio", b"Draft");
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.open_path(path, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window
            .within("ribbon-tabs")
            .click("folio::ShowFileRibbon", cx);
    })
    .unwrap();
    let ribbon = cx
        .update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let trigger = window.within("ribbon").find("ribbon-new").bounds();
            let ribbon = painted_picture(window, trigger);
            window.within("ribbon").click("ribbon-new", cx);
            ribbon
        })
        .unwrap();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let item = window
            .within("popup-menu")
            .find_by_label(&tr("new-document"));
        let menu = painted_picture(window, item.bounds());
        assert_eq!(ribbon.tile.texture_id, menu.tile.texture_id);
        assert_eq!(ribbon.tile.tile_id, menu.tile.tile_id);
    })
    .unwrap();
}
