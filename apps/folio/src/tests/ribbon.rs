use gpui_kit::{ClipboardEntry, ElementId, Global, Role, SharedString, test::TestQueryExt};

use super::*;

pub(crate) struct Dispatched(pub Vec<Command>);
impl Global for Dispatched {}

fn button_id(command: Command) -> SharedString {
    command.action().name().into()
}

fn press_button(window: &mut Window, id: impl Into<gpui_kit::ElementId>, cx: &mut gpui_kit::App) {
    window.within("ribbon").click(id, cx);
}

/// Choose from a menu by name, one submenu inside another. A submenu's name
/// also says what is chosen in it.
pub(super) fn choose(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    trigger: &'static str,
    path: &[&str],
) {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click(trigger, cx);
        for name in path {
            let mut presses = 0;
            while !window.find_all_by_role(Role::MenuItem).iter().any(|item| {
                item.selected() == Some(true)
                    && item.label().is_some_and(|label| label.starts_with(name))
            }) {
                presses += 1;
                assert!(presses < 30, "{name} in {trigger}");
                window.press("down", cx);
            }
            window.press("enter", cx);
        }
    })
    .unwrap();
    cx.run_until_parked();
}

fn assert_dispatch(cx: &mut TestAppContext, expected: Command) {
    cx.update(|cx| {
        let commands = std::mem::take(&mut cx.global_mut::<Dispatched>().0);
        assert!(
            commands == [expected],
            "expected {} but got {:?}",
            expected.action().name(),
            commands
                .iter()
                .map(|command| command.action().name())
                .collect::<Vec<_>>()
        );
    });
}

const DEFAULT_HOME: &[&str] = &[
    "folio::Save",
    "folio::Undo",
    "folio::Redo",
    "styles",
    "text-font",
    "text-size",
    "folio::Bold",
    "folio::Italic",
    "folio::Underline",
    "folio::Highlight",
    "text-color",
    "folio::PaintLook",
    "folio::BulletList",
    "numbering-group",
    "ribbon-alignment",
    "folio::InsertPicture",
    "ribbon-table",
    "folio::ShowFind",
    "folio::TrackChanges",
];

fn assert_order(window: &mut Window, scope: &'static str, ids: &[&str]) {
    let ribbon = window.within(scope);
    let mut previous = None;
    for &id in ids {
        let bounds = ribbon.find(ElementId::Name(id.to_owned().into())).bounds();
        assert!(previous.is_none_or(|right| bounds.left() >= right), "{id}");
        previous = Some(bounds.right());
    }
}

fn customize(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    id: &str,
    label: &str,
    enabled: bool,
) {
    cx.update_window(handle, |_, window, cx| {
        window
            .within("ribbon-card")
            .right_click(ElementId::Name(id.to_owned().into()), cx);
    })
    .unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let mut menu = window.within("popup-menu");
        let item = menu.find_by_label(label);
        menu.click(item.path().last().unwrap().clone(), cx);
        if !enabled {
            assert!(window.try_find("popup-menu").is_some(), "{label} on {id}");
            window.press("escape", cx);
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn ribbon_tab_order_default_home_and_page_controls(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    // Wide enough for every command beside the icons.
    cx.simulate_window_resize(window, size(px(1100.), px(720.)));
    cx.dispatch_action(window, commands::ShowFiles);
    open_document(cx, window, &workspace, &path);
    assert!(cx.read(|cx| workspace.read(cx).ribbon == Ribbon::Home));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_order(
            window,
            "ribbon-tabs",
            &[
                "folio::ShowHomeRibbon",
                "folio::ShowFileRibbon",
                "folio::ShowInsertRibbon",
                "folio::ShowFormatRibbon",
                "folio::ShowReviewRibbon",
                "folio::ShowViewRibbon",
            ],
        );
        assert_order(window, "ribbon-card", DEFAULT_HOME);
        assert_order(
            window,
            "ribbon-tabs",
            &[
                "folio::ShowPlainText",
                "folio::ShowRichText",
                "folio::ToggleOutput",
            ],
        );
        // Two buttons at each end, one over the other.
        let names = window.find("ribbon-tabs").bounds();
        let tools = window.find("ribbon-card").bounds();
        for (first, second) in [
            ("ribbon-agent", "folio::ShowFiles"),
            ("folio::ToggleRibbon", "folio::ToggleSidebar"),
        ] {
            let [first, second] = [first, second].map(|id| window.find(id).bounds().center());
            assert_eq!(first.x, second.x);
            assert_eq!([first.y, second.y], [names.center().y, tools.center().y]);
            assert!(first.x < names.left() || first.x > names.right());
        }
    })
    .unwrap();
    // What is in the top bar stays where it is, whichever columns are open below it.
    let top = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let back = button_id(Command::Back);
            let forward = button_id(Command::Forward);
            let name = window.find("app-name").bounds();
            let places = [
                name,
                window.find(back).bounds(),
                window.find(forward).bounds(),
                window.find("document-tabs").bounds(),
            ];
            assert!(places[1].left() > places[0].right());
            (window.find("titlebar").bounds(), places)
        })
        .unwrap()
    };
    let closed = top(cx);
    cx.dispatch_action(window, commands::ShowFiles);
    assert_eq!(top(cx), closed);
    cx.dispatch_action(window, commands::ShowOutline);
    assert_eq!(top(cx), closed);
    cx.update_window(window, |_, window, _| {
        let left = window.find("left-panel-header").bounds();
        let right = window.find("right-panel-header").bounds();
        // The titles are level with the names of the ribbon, which is between them.
        let names = window.find("ribbon-tabs").bounds();
        assert_eq!([left.top(), right.top()], [closed.0.bottom(); 2]);
        assert_eq!([left.center().y, right.center().y], [names.center().y; 2]);
        assert!(names.left() >= left.right() && names.right() <= right.left());
        // The tabs are of what is beside the pane, and start with the ribbon.
        let tabs = window.find("document-tabs").bounds();
        let ribbon = window.find("ribbon").bounds();
        assert_eq!(tabs.left(), ribbon.left());
        assert_eq!(ribbon.top() - tabs.bottom(), crate::metrics::RIBBON_GAP);
        let icons = window.find("rail").bounds();
        assert_eq!(window.find("right-rail").bounds().top(), icons.top());
        // What closes them is where it was, at the ends of the ribbon.
        for id in ["ribbon-agent", "folio::ShowFiles", "folio::ToggleSidebar"] {
            let button = window.within("ribbon").find(id).bounds();
            assert!(ribbon.contains(&button.origin) && ribbon.contains(&button.bottom_right()));
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn ribbon_stays_in_place_across_workspace_tabs(cx: &mut TestAppContext) {
    use Command::*;
    const DOCUMENT: &[Command] = &[
        ShowHomeRibbon,
        ShowFileRibbon,
        ShowInsertRibbon,
        ShowFormatRibbon,
        ShowReviewRibbon,
        ShowViewRibbon,
    ];
    const FIELDS: &[Command] = &[ShowFileRibbon, ShowFieldsRibbon];
    const PICTURE: &[Command] = &[ShowFileRibbon, ShowPictureRibbon];
    const FILE: &[Command] = &[ShowFileRibbon];
    let directory = tempfile::tempdir().unwrap();
    let path = dunce::canonicalize(directory.path())
        .unwrap()
        .join("Draft.folio");
    let asset = "assets/diagram.png";
    let bytes = crate::images::tests::encoded_image(image::ImageFormat::Png, 42);
    folio_package::Folio::create_with_assets(&path, "Draft", &[(asset.into(), bytes)]).unwrap();
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    let document = cx.read(|cx| workspace.read(cx).tabs.active_tab().unwrap());
    click(cx, handle, button_id(ShowReviewRibbon));

    let check = |cx: &mut TestAppContext, names: &[Command], content, expanded, control| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
            let tabs = window.within("ribbon-tabs");
            let mut last = None;
            for &command in names {
                let tab = tabs.find(button_id(command));
                assert!(tab.visible());
                assert_eq!(tab.label(), Some(command.label().as_ref()));
                assert!(last.is_none_or(|right| right <= tab.bounds().left()));
                last = Some(tab.bounds().right());
            }
            for command in DOCUMENT
                .iter()
                .chain(&[ShowFieldsRibbon, ShowPictureRibbon])
            {
                if !names.contains(command) {
                    assert!(tabs.try_find(button_id(*command)).is_none());
                }
            }
            let row = window.try_find("ribbon-card");
            assert_eq!(row.is_some(), expanded);
            if let Some((command, disabled)) = control {
                let card = window.within("ribbon-card");
                let button = card.find(button_id(command));
                assert_eq!(button.bounds().size.height, px(24.));
                assert_eq!(button.disabled().unwrap_or_default(), disabled);
            }
            (
                window.find("ribbon").bounds().top(),
                window.find(content).bounds().top(),
            )
        })
        .unwrap()
    };
    let layout = check(cx, DOCUMENT, "picture-drop-target", true, None);
    // Its own tab is in front.
    cx.dispatch_action(handle, commands::ShowFields);
    assert_eq!(
        check(cx, FIELDS, "fields-table", true, Some((NewField, false))),
        layout
    );
    click(cx, handle, button_id(ShowFileRibbon));
    assert_eq!(
        check(cx, FIELDS, "fields-table", true, Some((Save, false))),
        layout
    );

    update(cx, handle, &workspace, |workspace, window, cx| {
        workspace.open_package_asset(&path, asset, window, cx)
    });
    let image = cx.read(|cx| workspace.read(cx).tabs.active_tab().unwrap());
    assert_eq!(
        check(cx, PICTURE, "image-view", true, Some((Save, true))),
        layout
    );
    click(cx, handle, button_id(ShowPictureRibbon));
    assert_eq!(
        check(cx, PICTURE, "image-view", true, Some((CopyImage, false))),
        layout
    );
    click(cx, handle, button_id(ToggleRibbon));
    let collapsed = check(cx, PICTURE, "image-view", false, None);
    assert_eq!(collapsed.0, layout.0);
    assert!(collapsed.1 < layout.1);
    cx.dispatch_action(handle, commands::Settings);
    // Settings opens over the window and moves nothing in it.
    assert_eq!(check(cx, PICTURE, "image-view", false, None), collapsed);
    click(cx, handle, "close-settings");
    click(cx, handle, button_id(ShowFileRibbon));
    assert_eq!(
        cx.read(|cx| workspace.read(cx).tabs.active_tab()),
        Some(image)
    );
    assert_eq!(
        check(cx, PICTURE, "image-view", true, Some((SaveAs, true))),
        layout
    );

    update(cx, handle, &workspace, |workspace, window, cx| {
        workspace.activate_tab(document, window, cx);
    });
    assert_eq!(
        check(
            cx,
            DOCUMENT,
            "picture-drop-target",
            true,
            Some((TrackChanges, false))
        ),
        layout
    );
    cx.dispatch_action(handle, commands::Properties);
    assert_eq!(
        check(cx, FILE, "properties-tab", true, Some((Print, true))),
        layout
    );
}

#[gpui_kit::test]
fn picture_ribbon_opens_a_read_only_copy_and_copies_image_pixels(cx: &mut TestAppContext) {
    use crate::explorer::asset_copies::AssetCopies;
    use Command::*;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Draft.folio");
    let asset = "assets/diagram.png";
    let bytes = crate::images::tests::encoded_image(image::ImageFormat::Png, 42);
    folio_package::Folio::create_with_assets(
        &path,
        "Draft",
        &[
            (asset.into(), bytes.clone()),
            ("assets/other.csv".into(), vec![1]),
        ],
    )
    .unwrap();
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.update(|cx| cx.set_global(AssetCopies::new(directory.path())));
    update(cx, handle, &workspace, |workspace, window, cx| {
        workspace.open_package_asset(&path, asset, window, cx)
    });
    assert!(cx.opened_url().is_none());
    assert!(cx.read_from_clipboard().is_none());
    click(cx, handle, button_id(ShowPictureRibbon));
    click(cx, handle, button_id(OpenImageInDefaultApp));
    let copy = url::Url::parse(&cx.opened_url().unwrap())
        .unwrap()
        .to_file_path()
        .unwrap();
    assert!(copy.starts_with(directory.path()));
    assert_eq!(copy.file_name().unwrap(), "diagram.png");
    assert_eq!(fs::read(&copy).unwrap(), bytes);
    assert!(fs::metadata(&copy).unwrap().permissions().readonly());
    assert_eq!(fs::read_dir(copy.parent().unwrap()).unwrap().count(), 1);
    assert!(cx.read_from_clipboard().is_none());

    click(cx, handle, button_id(CopyImage));
    let copied = cx.read_from_clipboard().unwrap();
    let [ClipboardEntry::Image(image)] = copied.entries.as_slice() else {
        panic!("expected an image on the clipboard");
    };
    assert_eq!(image.format(), gpui_kit::ImageFormat::Png);
    let pixels = image::load_from_memory(image.bytes()).unwrap().into_rgba8();
    assert_eq!(pixels.dimensions(), (8, 8));
    assert_eq!(*pixels.get_pixel(0, 0), image::Rgba([42, 127, 255, 255]));
}

#[gpui_kit::test]
fn home_customization_updates_settings_and_both_windows(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let data = directory.path().join("data");
    let (first, workspace) = open_workspace(cx, &data);
    cx.dispatch_action(first, commands::ShowFiles);
    open_document(cx, first, &workspace, &path);
    let (second, workspace) = open_workspace(cx, &data);
    open_document(cx, second, &workspace, &path);
    // Wide enough to show every tool.
    for window in [first, second] {
        cx.simulate_window_resize(window, size(px(1600.), px(900.)));
    }
    let settings = data.join("settings.json");
    let assert_home = |cx: &mut TestAppContext, window, ids: &[&str], absent: &[&str]| {
        super::flush_settings(cx);
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(stored["home-controls"], serde_json::json!(ids));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert_order(window, "ribbon-card", ids);
            for &id in absent {
                assert!(
                    window
                        .within("ribbon-card")
                        .try_find(ElementId::Name(id.to_owned().into()))
                        .is_none(),
                    "{id}"
                );
            }
        })
        .unwrap();
    };
    cx.dispatch_action(first, commands::ShowFormatRibbon);
    customize(cx, first, "folio::Bold", "Add to Home", false);
    cx.dispatch_action(first, commands::ShowFileRibbon);
    customize(cx, first, "ribbon-export", "Add to Home", true);
    let mut expected = DEFAULT_HOME.to_vec();
    expected.push("ribbon-export");
    assert_home(cx, second, &expected, &[]);

    cx.dispatch_action(first, commands::ShowHomeRibbon);
    assert_home(cx, first, &expected, &[]);
    customize(cx, first, "folio::Save", "Move Left", false);
    customize(cx, first, "ribbon-export", "Move Right", false);
    customize(cx, first, "ribbon-export", "Move Left", true);
    let last = expected.len() - 1;
    expected.swap(last - 1, last);
    assert_home(cx, second, &expected, &[]);
    customize(cx, second, "ribbon-export", "Move Right", true);
    expected.swap(last - 1, last);
    assert_home(cx, first, &expected, &[]);
    customize(cx, second, "ribbon-export", "Remove from Home", true);
    expected.pop();
    assert_home(cx, first, &expected, &["ribbon-export"]);
    customize(cx, first, "folio::Save", "Remove from Home", true);
    expected.remove(0);
    assert_home(cx, second, &expected, &["folio::Save"]);
    customize(cx, second, "folio::Undo", "Reset Home", true);
    assert_home(cx, first, DEFAULT_HOME, &["ribbon-export"]);
}

#[gpui_kit::test]
fn home_loads_known_unique_controls_and_overflows(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let settings = fixture(
        directory.path(),
        "data/settings.json",
        br#"{"home-controls":["future-command","folio::Save","folio::Save","ribbon-alignment","folio::ToggleReview","folio::Print","folio::Settings"]}"#,
    );
    let known = [
        "folio::Save",
        "ribbon-alignment",
        "folio::ToggleReview",
        "folio::Print",
    ];
    let loaded = Settings::parse(&fs::read_to_string(settings).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(loaded).unwrap()["home-controls"],
        serde_json::json!(known)
    );
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.dispatch_action(handle, commands::ShowFiles);
    cx.update(|cx| cx.set_global(Dispatched(Vec::new())));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_order(window, "ribbon-card", &known);
        window.resize(size(px(130.), px(720.)));
        window.bounds_changed(cx);
        window.render_frame(cx);
        press_button(window, "ribbon-overflow", cx);
        let mut menu = window.within("popup-menu");
        let print = menu.find_by_label("Print…");
        menu.click(print.path().last().unwrap().clone(), cx);
    })
    .unwrap();
    assert_dispatch(cx, Command::Print);
}

fn select_picture(workspace: &Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
    editor.update(cx, |editor, cx| {
        let figure = editor.snapshot().text().find("![").unwrap();
        assert!(editor.select_figure_at(figure, window, cx));
    });
}

#[gpui_kit::test]
fn ribbon_buttons_and_menu_items_dispatch_every_command(cx: &mut TestAppContext) {
    use Command::*;
    struct TabCase {
        tab: Ribbon,
        switch: Command,
        buttons: &'static [Command],
        menus: &'static [(&'static str, &'static [Command])],
    }
    const COMPARE: &[Command] = &[CompareLastSave, CompareHead, CompareFile, StopComparing];
    const WIDTHS: &[Command] = &[
        TextWidthPage,
        TextWidthNarrow,
        TextWidthStandard,
        TextWidthWide,
        TextWidthFitWindow,
    ];
    const SPACINGS: &[Command] = &[
        LineSpacingPage,
        LineSpacing100,
        LineSpacing115,
        LineSpacingCompact,
        LineSpacingStandard,
        LineSpacing150,
        LineSpacingRoomy,
        LineSpacing200,
    ];
    let cases = [
        TabCase {
            tab: Ribbon::Home,
            switch: ShowHomeRibbon,
            buttons: &[Save, Undo, Redo, InsertPicture, ShowFind, TrackChanges],
            menus: &[],
        },
        TabCase {
            tab: Ribbon::Format,
            switch: ShowFormatRibbon,
            buttons: &[
                Bold,
                Italic,
                Underline,
                Strike,
                Superscript,
                Subscript,
                Highlight,
                ClearFormatting,
                BulletList,
                Outdent,
                Indent,
            ],
            menus: &[
                ("styles", &[Normal, Heading1, Heading2, Heading3, Quote]),
                (
                    "numbering-group",
                    &[
                        NumberedList,
                        NumberHeadings,
                        Renumber,
                        FreezeNumbers,
                        MakeNumbersAutomatic,
                        CheckNumbering,
                        MoveClauseUp,
                        MoveClauseDown,
                        PromoteClause,
                        DemoteClause,
                    ],
                ),
                ("ribbon-alignment", &[AlignLeft, AlignCenter, AlignRight]),
            ],
        },
        TabCase {
            tab: Ribbon::Insert,
            switch: ShowInsertRibbon,
            buttons: &[
                InsertPicture,
                InsertHorizontalLine,
                InsertLink,
                InsertField,
                InsertFromSheet,
                InsertDate,
                InsertSymbol,
                InsertCheckbox,
            ],
            menus: &[(
                "insert-pages",
                &[
                    InsertPageBreak,
                    InsertCoverPage,
                    InsertContentsPage,
                    InsertContents,
                ],
            )],
        },
        TabCase {
            tab: Ribbon::Review,
            switch: ShowReviewRibbon,
            buttons: &[
                ToggleReview,
                TrackChanges,
                PreviousChange,
                NextChange,
                ShowFind,
                Replace,
            ],
            menus: &[
                ("ribbon-compare", COMPARE),
                ("review-accept", &[AcceptChange, AcceptAllChanges]),
                ("review-reject", &[RejectChange, RejectAllChanges]),
            ],
        },
        TabCase {
            tab: Ribbon::View,
            switch: ShowViewRibbon,
            buttons: &[],
            menus: &[
                (
                    "view-show",
                    &[
                        ToggleMarkup,
                        ToggleLineNumbers,
                        ToggleSpelling,
                        ToggleOccurrences,
                    ],
                ),
                ("line-spacing", SPACINGS),
                ("reading-width", WIDTHS),
                ("ribbon-fold", &[Fold, Unfold, FoldAllHeadings, UnfoldAll]),
            ],
        },
        TabCase {
            tab: Ribbon::File,
            switch: ShowFileRibbon,
            buttons: &[Save, SaveAs, ExportWord, Print, Properties],
            menus: &[
                (
                    "ribbon-new",
                    &[
                        NewFolio,
                        NewFromTemplate,
                        NewDocument,
                        NewSheet,
                        NewPresentation,
                    ],
                ),
                ("ribbon-open", &[OpenFile, OpenFolder, OpenShared]),
                ("ribbon-export", &[ExportPdf, ReadyToSend, MailMerge]),
            ],
        },
        TabCase {
            tab: Ribbon::Format,
            switch: ShowFormatRibbon,
            buttons: &[CropPicture, ResetPictureSize, EditPictureAlt],
            menus: &[(
                "ribbon-picture-align",
                &[AlignLeft, AlignCenter, AlignRight],
            )],
        },
    ];

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Draft.folio");
    folio_package::Folio::create(&path, "# Draft\n\n![Figure](assets/figure.png)\n").unwrap();
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(handle, commands::ShowFiles);
    open_document(cx, handle, &workspace, &path);
    cx.update(|cx| cx.set_global(Dispatched(Vec::new())));
    // Room for every group.
    cx.simulate_window_resize(handle, size(px(1600.), px(900.)));

    for case in cases {
        update(cx, handle, &workspace, |workspace, window, cx| {
            workspace.ribbon = case.tab;
            if case.buttons.contains(&ResetPictureSize) {
                select_picture(workspace, window, cx);
            }
            cx.notify();
        });
        cx.update_window(handle, |_, window, cx| {
            press_button(window, button_id(case.switch), cx)
        })
        .unwrap();
        assert_dispatch(cx, case.switch);
        for &command in case.buttons {
            cx.update_window(handle, |_, window, cx| {
                press_button(window, button_id(command), cx)
            })
            .unwrap();
            assert_dispatch(cx, command);
        }
        for &(trigger, commands) in case.menus {
            for (index, &command) in commands.iter().enumerate() {
                cx.update_window(handle, |_, window, cx| {
                    press_button(window, trigger, cx);
                    let mut menu = window.within("popup-menu");
                    let items = menu
                        .find_all_by_role(Role::MenuItem)
                        .into_iter()
                        .filter(|item| {
                            // It asks for a value, and is no command.
                            item.label().is_some_and(|label| label != "Custom…")
                                && item.disabled() != Some(true)
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(items.len(), commands.len(), "{trigger}");
                    menu.click(items[index].path().last().unwrap().clone(), cx);
                })
                .unwrap();
                assert_dispatch(cx, command);
            }
        }
    }
}

#[gpui_kit::test]
fn the_view_tab_shows_what_is_on(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);

    cx.dispatch_action(handle, commands::ShowViewRibbon);
    let assert_checks = |cx: &mut TestAppContext, expected: [bool; 4]| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("view-show", cx);
            for (name, on) in [
                "Markup",
                "Line Numbers",
                "Spelling",
                "Highlight Occurrences",
            ]
            .into_iter()
            .zip(expected)
            {
                let menu = window.within("popup-menu");
                let shown = menu.find_by_label(name).checked();
                assert_eq!(shown == Some(true), on, "{name}");
            }
            window.press("escape", cx);
        })
        .unwrap();
    };
    let markup = cx.read(|cx| {
        workspace
            .read(cx)
            .tabs
            .active()
            .unwrap()
            .read(cx)
            .show_markup
    });
    assert_checks(cx, [markup, true, true, true]);
    for command in [
        Command::ToggleMarkup,
        Command::ToggleLineNumbers,
        Command::ToggleSpelling,
        Command::ToggleOccurrences,
    ] {
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_action(command.action(), cx)
        })
        .unwrap();
    }
    assert_checks(cx, [!markup, false, false, false]);
}

#[gpui_kit::test]
fn narrow_ribbon_folds_tab_names_and_keeps_collapse_inside_the_card(cx: &mut TestAppContext) {
    use Command::*;

    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.dispatch_action(handle, commands::ShowOutline);
    cx.simulate_window_resize(handle, crate::metrics::WINDOW);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.find(button_id(ShowReviewRibbon)).visible());
        assert!(window.try_find("ribbon-tabs-more").is_none());
    })
    .unwrap();

    cx.simulate_window_resize(handle, crate::metrics::WINDOW_MIN);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.render_frame(cx);
        let card = window.find("ribbon").bounds();
        let tabs = window.find("ribbon-tabs").bounds();
        let collapse = window.find(button_id(ToggleRibbon)).bounds();
        let more = window.find("ribbon-tabs-more").bounds();
        assert!(window.find(button_id(ShowHomeRibbon)).visible());
        assert!(
            window
                .try_find(button_id(ShowReviewRibbon))
                .is_none_or(|tab| !tab.visible())
        );
        for control in [more, collapse] {
            assert!(card.contains(&control.origin) && card.contains(&control.bottom_right()));
        }
        assert!(tabs.contains(&more.origin) && tabs.contains(&more.bottom_right()));
        assert!(more.right() <= collapse.left());

        press_button(window, "ribbon-tabs-more", cx);
        let mut menu = window.within("popup-menu");
        assert!(menu.try_find_by_label(&ShowHomeRibbon.label()).is_none());
        let review = menu
            .find_by_label(&ShowReviewRibbon.label())
            .path()
            .last()
            .unwrap()
            .clone();
        menu.click(review, cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.read(|cx| assert!(workspace.read(cx).ribbon == Ribbon::Review));
    // The tab in use and what closes the output keep a place, even beside it.
    for beside in [false, true] {
        if beside {
            cx.dispatch_action(handle, commands::ToggleOutput);
            cx.run_until_parked();
        }
        cx.update_window(handle, |_, window, cx| {
            for _ in 0..3 {
                window.render_frame(cx);
            }
            assert!(window.find(button_id(ShowReviewRibbon)).visible());
            let card = window.find("ribbon").bounds();
            let collapse = window.find(button_id(ToggleRibbon)).bounds();
            assert!(beside || card.contains(&collapse.bottom_right()));
            let output = window.find(button_id(ToggleOutput));
            assert!(card.contains(&output.bounds().bottom_right()) && output.visible());
        })
        .unwrap();
    }
    cx.dispatch_action(handle, commands::ToggleOutput);
    cx.run_until_parked();
    click(cx, handle, button_id(ToggleRibbon));
    cx.run_until_parked();
    cx.read(|cx| assert!(cx.global::<crate::preferences::Settings>().ribbon_collapsed));
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("ribbon-card").is_none());
        let card = window.find("ribbon").bounds();
        let collapse = window.find(button_id(ToggleRibbon)).bounds();
        assert!(card.contains(&collapse.origin) && card.contains(&collapse.bottom_right()));
    })
    .unwrap();
}

#[gpui_kit::test]
fn names_go_before_controls_and_the_menu_has_the_rest(cx: &mut TestAppContext) {
    use Command::*;
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    cx.dispatch_action(handle, commands::ShowFiles);
    open_document(cx, handle, &workspace, &path);
    cx.dispatch_action(handle, commands::ShowFileRibbon);

    let controls: [gpui_kit::ElementId; 7] = [
        "ribbon-new".into(),
        "ribbon-open".into(),
        button_id(Save).into(),
        button_id(SaveAs).into(),
        "ribbon-export".into(),
        button_id(Print).into(),
        button_id(Properties).into(),
    ];
    // How wide each control is, or that it is in the menu.
    let widths = |cx: &mut TestAppContext, width: f32| {
        cx.update_window(handle, |_, window, cx| {
            window.resize(size(px(width), px(720.)));
            window.bounds_changed(cx);
            window.render_frame(cx);
            let card = window.find("ribbon-card").bounds();
            assert_eq!(card.size.height, crate::metrics::RIBBON_CARD);
            let scope = window.within("ribbon-card");
            let shown = controls.each_ref().map(|id| {
                let bounds = scope.try_find(id.clone())?.bounds();
                assert!(card.contains(&bounds.top_right()), "{width} pt, {id:?}");
                assert_eq!(bounds.size.height, px(24.));
                Some(bounds.size.width)
            });
            assert_eq!(
                scope.try_find("ribbon-overflow").is_some(),
                shown.contains(&None),
                "{width} pt"
            );
            shown
        })
        .unwrap()
    };
    let wide = widths(cx, 1400.);
    assert!(!wide.contains(&None));
    let mut last = wide;
    let (mut has_short, mut has_menu) = (false, false);
    for width in (100..1400).rev().step_by(20) {
        let now = widths(cx, width as f32);
        // Names go from the right, one after the other.
        let named = now
            .iter()
            .zip(&wide)
            .take_while(|(now, wide)| now == wide)
            .count();
        for (control, wide) in now.iter().zip(&wide).skip(named) {
            assert!(
                control.is_none_or(|control| control < wide.unwrap()),
                "{width} pt"
            );
        }
        // Nothing goes in the menu while there is a name.
        let shown = now.iter().flatten().count();
        assert!(now[..shown].iter().all(Option::is_some), "{width} pt");
        assert!(shown == controls.len() || named == 0, "{width} pt");
        assert!(shown <= last.iter().flatten().count(), "{width} pt");
        has_short |= named < controls.len() && shown == controls.len();
        has_menu |= shown < controls.len();
        last = now;
        if shown <= 4 {
            break;
        }
    }
    assert!(has_short && has_menu);
    assert_eq!(last.iter().flatten().count(), 4);
    cx.update(|cx| cx.set_global(Dispatched(Vec::new())));
    cx.update_window(handle, |_, window, cx| {
        press_button(window, "ribbon-overflow", cx);
        let menu = window.within("popup-menu");
        assert!(menu.try_find_by_label("Print…").is_some());
        assert!(menu.try_find_by_label("Properties").is_some());
        window.press("down", cx);
        window.press("enter", cx);
        assert_eq!(window.find_by_label("PDF…").selected(), Some(true));
        window.press("enter", cx);
    })
    .unwrap();
    assert_dispatch(cx, ExportPdf);
}

#[gpui_kit::test]
fn ribbon_scripts_follow_the_caret_and_superscript_shortcut(cx: &mut TestAppContext) {
    use Command::*;

    let directory = tempfile::tempdir().unwrap();
    let source = "x^2^ H~2~O";
    let path = fixture(directory.path(), "Scripts.folio", source.as_bytes());
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.dispatch_action(handle, commands::ShowFormatRibbon);

    // At a shared Rich Text boundary the caret belongs to the preceding run.
    for (at, super_pressed, sub_pressed) in [(3, true, false), (8, false, true)] {
        update(cx, handle, &workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![Selection::caret(at)], window, cx);
                editor.focus_handle(cx).focus(window, cx);
            });
        });
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert_order(
                window,
                "ribbon",
                &["folio::Strike", "folio::Superscript", "folio::Subscript"],
            );
            let ribbon = window.within("ribbon");
            assert_eq!(
                ribbon.find(button_id(Superscript)).checked(),
                Some(super_pressed)
            );
            assert_eq!(
                ribbon.find(button_id(Subscript)).checked(),
                Some(sub_pressed)
            );
        })
        .unwrap();
    }

    cx.update_window(handle, |_, window, cx| {
        #[cfg(target_os = "macos")]
        window.press("cmd-+", cx);
        #[cfg(target_os = "windows")]
        window.press("ctrl-shift-=", cx);
    })
    .unwrap();
    assert_document(cx, &workspace, b"x^2^ H^2^O", Selection::caret(8), true);
}

#[gpui_kit::test]
fn ribbon_picture_controls_follow_figure_selection(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(
        directory.path(),
        "Draft.folio",
        b"Draft\n\n![Figure](assets/figure.png) {align=right}\n",
    );
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.dispatch_action(handle, commands::ShowFormatRibbon);

    let assert_picture = |window: &mut Window, p| {
        let ribbon = window.within("ribbon");
        for command in [Command::ResetPictureSize, Command::EditPictureAlt] {
            assert_eq!(ribbon.try_find(button_id(command)).is_some(), p);
        }
        assert_eq!(ribbon.try_find("ribbon-picture-align").is_some(), p);
    };
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_picture(window, false);
    })
    .unwrap();
    update(cx, handle, &workspace, |workspace, window, cx| {
        select_picture(workspace, window, cx);
    });
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_picture(window, true);
        press_button(window, "ribbon-picture-align", cx);
        assert_eq!(
            window
                .within("popup-menu")
                .find_by_label("Align Right")
                .checked(),
            Some(true)
        );
        window.press("escape", cx);
    })
    .unwrap();
    // The alt text is written in the Format panel.
    cx.dispatch_action(handle, commands::EditPictureAlt);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("format-crop").is_some());
    })
    .unwrap();
    cx.simulate_keystrokes(handle, "secondary-a");
    cx.simulate_input(handle, "Our [new] plan");
    cx.simulate_keystrokes(handle, "enter");
    let text = |cx: &TestAppContext| {
        cx.read(|cx| {
            let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
            tab.editor.read(cx).snapshot().text().to_string()
        })
    };
    assert!(text(cx).contains("![Our \\[new\\] plan](assets/figure.png) {align=right}"));
    cx.dispatch_action(handle, commands::Undo);
    assert!(text(cx).contains("![Figure](assets/figure.png) {align=right}"));
    cx.dispatch_action(handle, commands::ShowPlainText);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert_picture(window, false);
    })
    .unwrap();
}

#[gpui_kit::test]
fn ribbon_page_choices_edit_shared_fields_with_undo_and_redo(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    for (index, (choice, key, before, after)) in [
        (["output-page", "Paper", "Letter"], "paper", "a4", "letter"),
        (["output-page", "Paper", "A4"], "paper", "letter", "a4"),
        (["output-page", "Paper", "Legal"], "paper", "a4", "legal"),
        (
            ["output-page", "Print on", "Both sides"],
            "sides",
            "one",
            "two",
        ),
        (
            ["output-page", "Page numbers", "At the Edge"],
            "footer",
            "none",
            "| {{page}}",
        ),
        (
            ["properties-line-spacing", "Between Paragraphs", "6 pt"],
            "paragraph_spacing",
            "0",
            "6",
        ),
        (
            ["properties-font", "Text Color", "Blue"],
            "font_color",
            "red",
            "blue",
        ),
        (
            ["output-headings", "Font", "Georgia"],
            "heading_font",
            "Arial",
            "Georgia",
        ),
        (
            ["output-headings", "Text Color", "Blue"],
            "heading_color",
            "red",
            "blue",
        ),
        (
            ["output-page", "Margins", "Normal"],
            "margins",
            "wide",
            "normal",
        ),
        (
            ["output-page", "Margins", "Compact"],
            "margins",
            "normal",
            "compact",
        ),
        (
            ["output-page", "Margins", "Wide"],
            "margins",
            "compact",
            "wide",
        ),
        (
            ["properties-font", "Times New Roman", ""],
            "font",
            "Arial",
            "Times New Roman",
        ),
        (
            ["properties-font-size", "10.5 pt", ""],
            "font_size",
            "12",
            "10.5",
        ),
        (
            ["properties-line-spacing", "1.5", ""],
            "line_spacing",
            "1",
            "1.5",
        ),
        (
            ["output-page", "Page numbers", "Page X of Y"],
            "footer",
            "none",
            "Page {{page}} of {{pages}}",
        ),
        (
            ["output-page", "Watermark", "Draft"],
            "watermark",
            "X",
            "DRAFT",
        ),
        (
            ["output-page", "Watermark", "None"],
            "watermark",
            "DRAFT",
            "",
        ),
        (
            ["properties-line-numbers", "Size", "10 pt"],
            "line_number_size",
            "8",
            "10",
        ),
        (
            ["properties-line-numbers", "Ink", "Black"],
            "line_number_ink",
            "grey",
            "black",
        ),
        (
            ["properties-line-numbers", "Show", "Every 5 lines"],
            "line_number_step",
            "1",
            "5",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let source = "Payment\n";
        let path = directory.path().join(format!("Draft {index}.folio"));
        let mut fields = folio_format::Fields::default();
        fields.set(key, before).unwrap();
        folio_package::Folio::create_with_fields(&path, source, &fields, &[]).unwrap();
        open_document(cx, handle, &workspace, &path);
        let selection = Selection::caret(2);
        update(cx, handle, &workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![selection], window, cx)
            });
        });
        if index == 0 {
            // Wide enough to show every tool of the output.
            cx.simulate_window_resize(handle, size(px(1600.), px(900.)));
            cx.dispatch_action(handle, commands::ToggleOutput);
        }
        let path: Vec<_> = choice[1..]
            .iter()
            .copied()
            .filter(|name| !name.is_empty())
            .collect();
        choose(cx, handle, choice[0], &path);
        let assert_editor = |cx: &TestAppContext, expected: &str| {
            cx.read(|cx| {
                let editor = workspace
                    .read(cx)
                    .tabs
                    .active()
                    .unwrap()
                    .read(cx)
                    .editor
                    .read(cx);
                assert_eq!(editor.bytes(), source.as_bytes());
                assert_eq!(editor.selections(), [selection]);
                let value = editor.package_fields().unwrap().value(key);
                assert_eq!(value.unwrap_or_default(), expected);
            });
        };
        assert_editor(cx, after);
        cx.dispatch_action(handle, commands::Undo);
        assert_editor(cx, before);
        cx.dispatch_action(handle, commands::Redo);
        assert_editor(cx, after);
    }
}

#[gpui_kit::test]
fn home_gives_the_selected_text_a_color_font_and_size(cx: &mut TestAppContext) {
    use crate::{custom::Custom, workspace::Overlay};

    let directory = tempfile::tempdir().unwrap();
    let source = "Pay by June.\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.simulate_window_resize(handle, size(px(1600.), px(900.)));
    cx.dispatch_action(handle, commands::ShowHomeRibbon);
    let select = |cx: &mut TestAppContext, selection| {
        update(cx, handle, &workspace, |workspace, window, cx| {
            let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![selection], window, cx);
                editor.focus_handle(cx).focus(window, cx);
            });
        });
    };
    let june = Selection {
        anchor: 7,
        head: 11,
    };
    let inside = Selection {
        anchor: 8,
        head: 12,
    };
    let steps: &[(&str, &[&str], &[u8])] = &[
        ("text-color", &["Red"], b"Pay by [June]{color=red}.\n"),
        (
            "text-font",
            &["Times New Roman"],
            b"Pay by [June]{color=red font=\"Times New Roman\"}.\n",
        ),
        (
            "text-color",
            &["Automatic"],
            b"Pay by [June]{font=\"Times New Roman\"}.\n",
        ),
        ("text-font", &["Same as Output"], source.as_bytes()),
    ];
    let mut before = source.as_bytes();
    let mut selection = june;
    for &(menu, choice, after) in steps {
        select(cx, selection);
        choose(cx, handle, menu, choice);
        let changed = if after == source.as_bytes() {
            june
        } else {
            inside
        };
        assert_document(cx, &workspace, after, changed, after != source.as_bytes());
        cx.dispatch_action(handle, commands::Undo);
        assert_document(
            cx,
            &workspace,
            before,
            selection,
            before != source.as_bytes(),
        );
        cx.dispatch_action(handle, commands::Redo);
        assert_document(cx, &workspace, after, changed, after != source.as_bytes());
        (before, selection) = (after, changed);
    }

    // A size nobody offers, and a colour of one's own.
    select(cx, june);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.click("write-size", cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.simulate_keystrokes(handle, "1 3 , 5 enter");
    cx.run_until_parked();
    assert_document(cx, &workspace, b"Pay by [June]{size=13.5}.\n", inside, true);
    update(cx, handle, &workspace, |workspace, window, cx| {
        workspace.open_custom(Custom::TextColor, window, cx);
        for (text, taken) in [("blood", false), ("#c00000", true)] {
            let Some(Overlay::Custom { input, .. }) = &workspace.overlay else {
                panic!("the menu should ask for the colour");
            };
            input.update(cx, |input, cx| input.set_value(text, window, cx));
            workspace.confirm_custom(window, cx);
            assert_eq!(workspace.overlay.is_none(), taken, "{text}");
        }
    });
    assert_document(
        cx,
        &workspace,
        b"Pay by [June]{color=#c00000 size=13.5}.\n",
        inside,
        true,
    );
}

#[gpui_kit::test]
fn any_text_size_can_be_written_in_the_output(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = "Payment\n";
    let path = fixture(directory.path(), "Draft.folio", source.as_bytes());
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.simulate_window_resize(handle, size(px(1600.), px(900.)));
    cx.dispatch_action(handle, commands::ToggleOutput);
    let selection = Selection::caret(2);
    update(cx, handle, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.set_selections(vec![selection], window, cx)
        });
    });
    let write = |cx: &mut TestAppContext, text: &str, end: &str| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            window.click("print-size", cx);
            window.render_frame(cx);
        })
        .unwrap();
        for key in text.chars() {
            cx.simulate_keystrokes(handle, &key.to_string());
        }
        cx.simulate_keystrokes(handle, end);
        cx.run_until_parked();
    };
    let check = |cx: &mut TestAppContext, expected: Option<&str>| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            let editor = view.editor.read(cx);
            assert_eq!(editor.bytes(), source.as_bytes());
            assert_eq!(editor.selections(), [selection]);
            let fields = editor.package_fields().unwrap();
            assert_eq!(fields.value("font_size"), expected);
        });
        // The caret is back in the text, and the box shows the size again.
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("print-size").is_some());
            let editor = workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .editor
                .clone();
            assert!(editor.focus_handle(cx).is_focused(window));
        })
        .unwrap();
    };
    write(cx, "13", "escape");
    check(cx, None);
    write(cx, "13", "enter");
    check(cx, Some("13"));
    write(cx, "11,5", "enter");
    check(cx, Some("11.5"));
    write(cx, "11.3", "enter");
    check(cx, Some("11.5"));
    write(cx, "900", "enter");
    check(cx, Some("72"));
    write(cx, "big", "enter");
    check(cx, Some("72"));
    write(cx, "", "enter");
    check(cx, Some("72"));
    cx.dispatch_action(handle, commands::Undo);
    check(cx, Some("11.5"));
    cx.dispatch_action(handle, commands::Redo);
    check(cx, Some("72"));
}

#[gpui_kit::test]
fn default_keys_dispatch_all_fold_commands(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(
        directory.path(),
        "Draft.folio",
        b"# First\nBody\n# Second\nTail\n",
    );
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, window, &workspace, &path);
    cx.update(|cx| cx.set_global(Dispatched(Vec::new())));
    let shortcuts = if cfg!(target_os = "macos") {
        [
            "cmd-alt-[",
            "cmd-alt-]",
            "cmd-alt-shift-[",
            "cmd-alt-shift-]",
        ]
    } else {
        ["ctrl-shift-[", "ctrl-shift-]", "ctrl-alt-[", "ctrl-alt-]"]
    };
    for (command, key) in [
        Command::Fold,
        Command::Unfold,
        Command::FoldAllHeadings,
        Command::UnfoldAll,
    ]
    .into_iter()
    .zip(shortcuts)
    {
        cx.simulate_keystrokes(window, key);
        assert_dispatch(cx, command);
    }
}

#[gpui_kit::test]
fn table_ribbon_appears_without_taking_over_and_returns_home_on_exit(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let source = "Before\n|= Header |\n| Cell |\nAfter\n";
    let path = fixture(directory.path(), "Table.folio", source.as_bytes());
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    let table_tab = button_id(Command::ShowTableRibbon);
    let set = |cx: &mut TestAppContext, offset| {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            let editor = workspace
                .read(cx)
                .tabs
                .active()
                .unwrap()
                .read(cx)
                .editor
                .clone();
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![folio_editor::Selection::caret(offset)], window, cx)
            });
            window.render_frame(cx);
        })
        .unwrap();
    };
    set(cx, source.find("Cell").unwrap());
    cx.update_window(handle, |_, window, cx| {
        assert!(
            window
                .within("ribbon-tabs")
                .try_find(table_tab.clone())
                .is_some()
        );
        assert!(workspace.read(cx).ribbon == Ribbon::Home);
        press_button(window, table_tab.clone(), cx);
    })
    .unwrap();
    assert!(cx.read(|cx| workspace.read(cx).ribbon == Ribbon::Table));
    set(cx, source.find("After").unwrap());
    cx.update_window(handle, |_, window, cx| {
        assert!(
            window
                .within("ribbon-tabs")
                .try_find(table_tab.clone())
                .is_none()
        );
        assert!(workspace.read(cx).ribbon == Ribbon::Home);
    })
    .unwrap();
}

#[gpui_kit::test]
fn view_choices_change_the_editor_and_never_the_document(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = fixture(directory.path(), "Draft.folio", b"Draft");
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.dispatch_action(handle, commands::ShowViewRibbon);
    // The fonts of the page are there by the names the output gives them.
    for font in folio_format::PageFont::ALL {
        choose(cx, handle, "rich-text-font", &[font.name()]);
        cx.read(|cx| {
            let chosen = cx.global::<Settings>().editor_font;
            assert_eq!(chosen.label().as_str(), font.name());
            let family = chosen.family(folio_format::PageFont::default());
            assert_eq!(family, font.family());
        });
    }
    choose(cx, handle, "rich-text-font", &["Same as Output"]);
    flush_settings(cx);
    let saved = std::fs::read_to_string(directory.path().join("data/settings.json")).unwrap();
    assert!(Settings::parse(&saved).unwrap().editor_font == DocumentFont::Page);
    choose(cx, handle, "rich-text-font", &["Inter"]);
    choose(cx, handle, "properties-margins", &["Wide"]);
    choose(cx, handle, "font-size", &["14 pt"]);
    cx.dispatch_action(handle, commands::ShowPlainText);
    choose(cx, handle, "rich-text-font", &["IBM Plex Mono"]);
    choose(cx, handle, "font-size", &["9 pt"]);
    cx.read(|cx| {
        let settings = cx.global::<Settings>();
        assert!(settings.editor_font == DocumentFont::Inter);
        assert!(settings.page_margins == PageMargins::Wide);
        assert!(settings.plain_text_font == DocumentFont::Plex);
        assert_eq!(settings.rich_text_size, Some(14.));
        assert_eq!(settings.plain_text_size, 9.);
    });
    assert_document(cx, &workspace, b"Draft", Selection::caret(0), false);
    cx.dispatch_action(handle, commands::ShowRichText);
    choose(cx, handle, "font-size", &["Same as Output"]);
    cx.read(|cx| assert_eq!(cx.global::<Settings>().rich_text_size, None));
}

#[gpui_kit::test]
fn a_value_that_no_menu_has_can_be_written(cx: &mut TestAppContext) {
    use crate::{custom::Custom, preferences::Measured, workspace::Overlay};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Draft.folio");
    folio_package::Folio::create(&path, "Draft").unwrap();
    let (handle, workspace) = open_workspace(cx, &directory.path().join("data"));
    open_document(cx, handle, &workspace, &path);
    cx.dispatch_action(handle, commands::ShowViewRibbon);

    let write = |cx: &mut TestAppContext, wrong: &str, right: &str| {
        update(cx, handle, &workspace, |workspace, window, cx| {
            for (text, taken) in [(wrong, false), ("", false), (right, true)] {
                let Some(Overlay::Custom { input, .. }) = &workspace.overlay else {
                    panic!("the menu should ask for the value");
                };
                input.update(cx, |input, cx| input.set_value(text, window, cx));
                workspace.confirm_custom(window, cx);
                assert_eq!(workspace.overlay.is_none(), taken, "{text}");
            }
        });
    };
    choose(cx, handle, "properties-margins", &["Custom…"]);
    write(cx, "12 cm", "2,5");
    choose(cx, handle, "reading-width", &["Custom…"]);
    write(cx, "wide", "6 in");
    choose(cx, handle, "line-spacing", &["Custom…"]);
    write(cx, "9", "1.3");
    choose(cx, handle, "font-size", &["Custom…"]);
    write(cx, "5", "12,5 pt");
    cx.read(|cx| {
        let settings = cx.global::<Settings>();
        assert_eq!(settings.page_margins.label().as_str(), "2.5 cm");
        assert!(matches!(settings.reading_width, Measured::Own(_)));
        assert_eq!(settings.reading_width.label().as_str(), "6 in");
        assert_eq!(settings.rich_text_line_spacing, Some(1.3));
        assert_eq!(settings.rich_text_size, Some(12.5));
    });
    assert_document(cx, &workspace, b"Draft", Selection::caret(0), false);

    for (field, wrong, right, kept) in [
        ("margins", "0.1 cm", "25 mm", "2.5 cm"),
        ("line_spacing", "6", "1,3", "1.3"),
        ("line_number_step", "2.5", "20", "20"),
        ("line_number_size", "30", "7", "7"),
    ] {
        update(cx, handle, &workspace, |workspace, window, cx| {
            workspace.open_custom(Custom::Page(field), window, cx);
        });
        write(cx, wrong, right);
        cx.read(|cx| {
            let tab = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert_eq!(tab.field_values(cx).value(field), Some(kept), "{field}");
        });
    }
}

#[gpui_kit::test]
fn settings_take_a_written_value_too(cx: &mut TestAppContext) {
    use crate::workspace::Overlay;

    let directory = tempfile::tempdir().unwrap();
    let (handle, workspace) = open_workspace(cx, directory.path());
    cx.dispatch_action(handle, commands::Settings);
    super::settings_page(cx, handle, "writing");
    choose(cx, handle, "text-zoom", &["Custom…"]);
    update(cx, handle, &workspace, |workspace, window, cx| {
        let Some(Overlay::Custom { input, .. }) = &workspace.overlay else {
            panic!("the menu should ask for the value");
        };
        input.update(cx, |input, cx| input.set_value("115%", window, cx));
        workspace.confirm_custom(window, cx);
        // Settings is there again, where it was.
        assert!(matches!(workspace.overlay, Some(Overlay::Settings(_))));
        assert_eq!(cx.global::<Settings>().text_zoom, 115);
        workspace.open_custom(crate::custom::Custom::TextZoom, window, cx);
        let Some(Overlay::Custom { input, .. }) = &workspace.overlay else {
            panic!("it asks again");
        };
        assert_eq!(input.read(cx).value().as_ref(), "115");
        workspace.dismiss_overlay(window, cx);
        assert!(matches!(workspace.overlay, Some(Overlay::Settings(_))));
    });
}
