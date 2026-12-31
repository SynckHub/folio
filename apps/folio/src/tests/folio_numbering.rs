use folio_package::{Folio, FolioDocument};
use gpui_kit::{AnyWindowHandle, EntityId, test::ClickOptions};

use super::*;

const MAIN: &str = "text.fdoc";

struct Deal {
    _dir: tempfile::TempDir,
    root: PathBuf,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    main: EntityId,
    annex: EntityId,
}

impl Deal {
    fn new(cx: &mut TestAppContext, main: &str, closed: &str, annex: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap().join("Deal.folio");
        let mut folio = Folio::create(&root, main).unwrap();
        let mut members = [
            folio.documents()[0].clone(),
            FolioDocument::new("closed.fdoc".into()).unwrap(),
            FolioDocument::new("annex.fdoc".into()).unwrap(),
        ];
        for (member, name) in members.iter_mut().zip(["Agreement", "Annex A", "Annex B"]) {
            member.rename(name).unwrap();
        }
        folio
            .write_documents(
                &members,
                &[
                    ("closed.fdoc", closed.as_bytes()),
                    ("annex.fdoc", annex.as_bytes()),
                ],
                None,
            )
            .unwrap();
        let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
        let (main, annex) = update(cx, window, &workspace, |workspace, window, cx| {
            let main = workspace
                .open_folio_document(&root, MAIN, window, cx)
                .unwrap();
            workspace.activate(main, window, cx);
            let annex = workspace
                .open_folio_document(&root, "annex.fdoc", window, cx)
                .unwrap();
            workspace.activate(annex, window, cx);
            (main, annex)
        });
        Self {
            _dir: dir,
            root,
            window,
            workspace,
            main,
            annex,
        }
    }

    fn assert_source(
        &self,
        cx: &mut TestAppContext,
        id: EntityId,
        text: &str,
        selection: Selection,
    ) {
        cx.read(|cx| {
            let editor = self
                .workspace
                .read(cx)
                .tabs
                .get(id)
                .unwrap()
                .read(cx)
                .editor
                .read(cx);
            assert_eq!(editor.bytes(), text.as_bytes());
            assert_eq!(editor.selections(), [selection]);
        });
    }

    fn activate(&self, cx: &mut TestAppContext, id: EntityId) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            workspace.activate(id, window, cx)
        });
    }

    fn select(&self, cx: &mut TestAppContext, id: EntityId, selection: Selection) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            workspace
                .tabs
                .get(id)
                .unwrap()
                .read(cx)
                .editor
                .clone()
                .update(cx, |editor, cx| {
                    editor.set_selections(vec![selection], window, cx);
                });
        });
    }

    fn close_main(&self, cx: &mut TestAppContext) {
        update(cx, self.window, &self.workspace, |workspace, window, cx| {
            workspace.forget_tab(self.main, window, cx);
        });
    }

    fn click_reference(&self, cx: &mut TestAppContext, text: Range<usize>) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            let offset = editor_click_offset(&self.workspace, text, window, cx);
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
    }
}

fn line_at(source: &str, text: &str) -> usize {
    folio_editor::normalized_source(source.as_bytes())
        .unwrap()
        .find(text)
        .unwrap()
}

#[gpui_kit::test]
fn live_and_closed_members_match_print_and_reorder(cx: &mut TestAppContext) {
    use crate::documents::DocumentResources;

    let main = "#. Sale {#sale}\nSee [](#warranty) and [](#extra).\n";
    let closed = "#. Annex A {#sale}\n#. Warranty {#warranty}\n";
    let annex = "#. Annex B\nSee [](#sale) and [](#warranty).\n";
    let deal = Deal::new(cx, main, closed, annex);
    let at = line_at(annex, "See");
    deal.assert_source(cx, deal.annex, annex, Selection::caret(0));
    update(cx, deal.window, &deal.workspace, |workspace, window, cx| {
        let editor = workspace
            .tabs
            .get(deal.annex)
            .unwrap()
            .read(cx)
            .editor
            .clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_match(at..at, "#. Added in memory {#extra}\n", window, cx));
        });
    });
    let updated = annex.replace("See", "#. Added in memory {#extra}\nSee");
    let selection = Selection::caret(line_at(&updated, "See"));
    deal.assert_source(cx, deal.annex, &updated, selection);

    let check = |cx: &mut TestAppContext, main_page: usize, annex_page: usize, tips: [&str; 2]| {
        cx.read(|cx| {
            let workspace = deal.workspace.read(cx);
            let main = workspace.tabs.get(deal.main).unwrap().read(cx);
            let annex = workspace.tabs.get(deal.annex).unwrap().read(cx);
            let resources = DocumentResources::open(annex.location.as_ref()).unwrap();
            let sources = workspace
                .output_sources(annex, cx)
                .parse(&annex.editor.read(cx).snapshot().text(), &resources)
                .unwrap();
            let order: Vec<_> = sources
                .iter()
                .map(|(file, doc)| (file.as_deref(), doc))
                .collect();
            let print = folio_print::layout_documents(&order, &resources).unwrap();
            assert_eq!(print.page_count(), 3);
            for (page, view, starts) in [
                (main_page, main, vec!["#. Sale", "See"]),
                (annex_page, annex, vec!["#. Annex B", "#. Added", "See"]),
            ] {
                let editor = view.editor.read(cx);
                let source = editor.snapshot().text();
                let rich: Vec<_> = starts
                    .iter()
                    .map(|line| {
                        let at = source.find(line).unwrap();
                        let rendered = editor.feedback_formatted_line(at);
                        let (body, pill) = rendered
                            .split_once(" \u{2009}")
                            .map_or((rendered.as_str(), None), |(body, pill)| {
                                (body, Some(pill.trim()))
                            });
                        let label = view
                            .syntax
                            .document
                            .block_at(at)
                            .unwrap()
                            .label()
                            .map(|label| format!("#{label}"));
                        assert_eq!(pill, label.as_deref());
                        body.replace("  ", " ")
                    })
                    .collect();
                let printed: Vec<_> = print
                    .lines(page)
                    .iter()
                    .filter(|line| !line.text.is_empty())
                    .map(|line| line.text.as_str())
                    .collect();
                assert_eq!(rich, printed);
            }
            let editor = annex.editor.read(cx);
            for (token, tip) in ["[](#sale)", "[](#warranty)"].into_iter().zip(tips) {
                let start = line_at(&updated, token);
                assert_eq!(
                    editor
                        .feedback_inline_tooltip(start..start + token.len())
                        .as_deref(),
                    Some(tip)
                );
            }
        });
    };
    check(cx, 0, 2, ["#sale\nSale", "#warranty\nWarranty"]);

    // The same package write and refresh used by the Explorer's member drop.
    let mut folio = Folio::open(&deal.root).unwrap();
    let mut order = folio.documents().to_vec();
    order.rotate_left(1);
    folio.write_documents(&order, &[], None).unwrap();
    update(cx, deal.window, &deal.workspace, |workspace, window, cx| {
        workspace.sync_folio(&deal.root, window, cx);
    });
    check(cx, 2, 1, ["#sale\nAnnex A", "#warranty\nWarranty"]);
    deal.assert_source(cx, deal.annex, &updated, selection);
    assert_eq!(
        Folio::open(&deal.root)
            .unwrap()
            .document_text("annex.fdoc")
            .unwrap(),
        annex
    );
}

#[gpui_kit::test]
fn the_contents_table_lists_the_whole_folio_and_follows_edits(cx: &mut TestAppContext) {
    let main = "# Agreement\n[contents]\n#. Sale to {{deal.buyer}}\n   #. Text.\n";
    let annex = "# Schedule\n## Part A\n";
    let deal = Deal::new(cx, main, "#. Warranties\n   #. Text.\n", annex);
    let listed = |cx: &mut TestAppContext| -> Vec<(usize, String)> {
        cx.read(|cx| {
            let view = deal.workspace.read(cx).tabs.get(deal.main).unwrap();
            let contents = view.read(cx).editor.read(cx).feedback_contents();
            let folio_editor::Contents::Here(lines) = contents else {
                panic!("the first document holds the contents")
            };
            lines
                .iter()
                .map(|line| (line.level, line.text.to_string()))
                .collect()
        })
    };
    let expected = |sale: &str, schedule: &str| {
        vec![
            (0, sale.to_owned()),
            (0, "2. Warranties".to_owned()),
            (0, schedule.to_owned()),
            (1, "Part A".to_owned()),
        ]
    };
    assert_eq!(listed(cx), expected("1. Sale to [deal.buyer]", "Schedule"));

    // Another document's heading, then a field value.
    update(cx, deal.window, &deal.workspace, |workspace, window, cx| {
        let editor = workspace.tabs.get(deal.annex).unwrap();
        let editor = editor.read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_match(2..10, "Annex", window, cx));
        });
    });
    assert_eq!(listed(cx), expected("1. Sale to [deal.buyer]", "Annex"));
    update(cx, deal.window, &deal.workspace, |workspace, _, cx| {
        for id in [deal.annex, deal.main] {
            let editor = workspace.tabs.get(id).unwrap().read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let fields =
                    folio_format::Fields::from_json(br#"{"deal.buyer": "Alder"}"#).unwrap();
                editor.set_package_fields(Some(std::sync::Arc::new(fields)), cx);
            });
        }
    });
    assert_eq!(listed(cx), expected("1. Sale to Alder", "Annex"));
}

#[gpui_kit::test]
fn moving_a_clause_rewrites_matching_numbers_and_undoes_in_every_member(cx: &mut TestAppContext) {
    let main = "#. Sale\n#. Price {#price}\n";
    let closed = "Refer to [2.](#price).\n";
    let annex = "#. Schedule\nSee [](#price), [2](#price) and [the price](#price).\n";
    let deal = Deal::new(cx, main, closed, annex);
    let main_before = Selection::caret(line_at(main, "Price"));
    let annex_before = Selection {
        anchor: line_at(annex, "price]"),
        head: line_at(annex, "See"),
    };
    deal.select(cx, deal.main, main_before);
    deal.select(cx, deal.annex, annex_before);
    deal.activate(cx, deal.main);
    cx.dispatch_action(deal.window, commands::MoveClauseUp);
    let moved = "#. Price {#price}\n#. Sale\n";
    let rewritten = annex.replace("[2]", "[1]");
    let archived = |expected: &str| {
        let folio = Folio::open(&deal.root).unwrap();
        assert_eq!(folio.document_text("closed.fdoc").unwrap(), expected);
        assert_eq!(folio.document_text("annex.fdoc").unwrap(), annex);
        assert_eq!(folio.document_text(MAIN).unwrap(), main);
    };
    deal.assert_source(cx, deal.main, moved, Selection::caret(3));
    deal.assert_source(cx, deal.annex, &rewritten, annex_before);
    archived(&closed.replace("[2.]", "[1.]"));
    cx.read(|cx| {
        let editor = deal
            .workspace
            .read(cx)
            .tabs
            .get(deal.annex)
            .unwrap()
            .read(cx)
            .editor
            .read(cx);
        assert_eq!(
            editor.feedback_formatted_line(line_at(annex, "See")),
            "See 1, 1 and the price."
        );
    });

    deal.activate(cx, deal.annex);
    cx.dispatch_action(deal.window, commands::Undo);
    deal.assert_source(cx, deal.main, main, main_before);
    deal.assert_source(cx, deal.annex, annex, annex_before);
    archived(closed);
    cx.dispatch_action(deal.window, commands::Redo);
    deal.assert_source(cx, deal.main, moved, Selection::caret(3));
    deal.assert_source(cx, deal.annex, &rewritten, annex_before);
    archived(&closed.replace("[2.]", "[1.]"));
}

#[gpui_kit::test]
fn inserting_cross_member_references_undoes_labels_and_navigation_opens_targets(
    cx: &mut TestAppContext,
) {
    for open in [true, false] {
        let main = "#. Terms\n#. Payment {start=7}\n";
        let annex = "#. Schedule\nSee .\n";
        let deal = Deal::new(cx, main, "Reserved {#payment}\n", annex);
        let at = line_at(annex, " .") + 1;
        let main_selection = Selection {
            anchor: line_at(main, "Payment") + 4,
            head: 3,
        };
        deal.select(cx, deal.main, main_selection);
        deal.select(cx, deal.annex, Selection::caret(at));
        if !open {
            deal.close_main(cx);
        }
        cx.dispatch_action(deal.window, commands::InsertCrossReference);
        cx.run_until_parked();
        update(cx, deal.window, &deal.workspace, |workspace, window, cx| {
            let Some(Overlay::Picker(picker)) = &workspace.overlay else {
                panic!("expected reference picker");
            };
            assert!(picker.targets.iter().any(|target| {
                target.member.as_deref() == Some("Agreement") && target.text == "7. Payment"
            }));
            assert!(picker.targets.iter().any(|target| {
                target.member.as_deref() == Some("Annex B") && target.text == "8. Schedule"
            }));
            picker
                .input
                .clone()
                .update(cx, |input, cx| input.set_value("payment", window, cx));
            workspace.confirm_picker(window, cx);
        });
        let labelled = main.replace("{start=7}", "{start=7 #payment-2}");
        let token = "[](#payment-2)";
        let referenced = annex.replace(" .", &format!(" {token}."));
        let after = Selection::caret(at + token.len());
        let check =
            |cx: &mut TestAppContext, expected_main: &str, expected_annex: &str, selection| {
                deal.assert_source(cx, deal.annex, expected_annex, selection);
                if open {
                    deal.assert_source(cx, deal.main, expected_main, main_selection);
                }
                let archive = Folio::open(&deal.root).unwrap();
                assert_eq!(
                    archive.document_text(MAIN).unwrap(),
                    if open { main } else { expected_main }
                );
                assert_eq!(archive.document_text("annex.fdoc").unwrap(), annex);
            };
        check(cx, &labelled, &referenced, after);
        cx.dispatch_action(deal.window, commands::Undo);
        check(cx, main, annex, Selection::caret(at));
        cx.dispatch_action(deal.window, commands::Redo);
        check(cx, &labelled, &referenced, after);

        deal.click_reference(cx, at..at + token.len());
        assert_document(
            cx,
            &deal.workspace,
            labelled.as_bytes(),
            Selection::caret(line_at(main, "#. Payment")),
            open,
        );
        cx.dispatch_action(deal.window, commands::Back);
        assert_document(cx, &deal.workspace, referenced.as_bytes(), after, true);
    }
}

#[gpui_kit::test]
fn numbering_commands_read_the_prefix_and_keep_a_restart_needed_by_a_later_member(
    cx: &mut TestAppContext,
) {
    let main = "#. First\n#. Restart {start=7}\n";
    let annex = "9. Annex B\n";
    let deal = Deal::new(cx, main, "#. Annex A\n", annex);
    deal.activate(cx, deal.main);
    let at = Selection::caret(main.find("First").unwrap());
    deal.select(cx, deal.main, at);
    cx.dispatch_action(deal.window, commands::FreezeNumbers);
    let frozen = "1. First\n7. Restart {start=7}\n";
    deal.assert_source(cx, deal.main, frozen, at);
    cx.dispatch_action(deal.window, commands::Undo);
    deal.assert_source(cx, deal.main, main, at);
    cx.dispatch_action(deal.window, commands::Redo);
    deal.assert_source(cx, deal.main, frozen, at);
    deal.activate(cx, deal.annex);
    let at = Selection::caret(annex.find("Annex").unwrap());
    deal.select(cx, deal.annex, at);
    cx.dispatch_action(deal.window, commands::MakeNumbersAutomatic);
    deal.assert_source(cx, deal.annex, "#. Annex B\n", at);
    cx.read(|cx| {
        let view = deal
            .workspace
            .read(cx)
            .tabs
            .get(deal.annex)
            .unwrap()
            .read(cx);
        assert_eq!(
            view.editor.read(cx).feedback_formatted_line(0),
            "9.  Annex B"
        );
    });
    cx.dispatch_action(deal.window, commands::Undo);
    deal.assert_source(cx, deal.annex, annex, at);
    cx.dispatch_action(deal.window, commands::Redo);
    deal.assert_source(cx, deal.annex, "#. Annex B\n", at);
}

#[gpui_kit::test]
fn a_folio_gets_one_table_of_contents_and_insert_shows_it(cx: &mut TestAppContext) {
    let main = "# Agreement\n[contents]\n[page break]\n# Sale\n";
    let annex = "# Schedule\n";
    let deal = Deal::new(cx, main, "Closed.\n", annex);
    deal.select(cx, deal.annex, Selection::caret(3));
    for _ in 0..3 {
        deal.activate(cx, deal.annex);
        cx.dispatch_action(deal.window, crate::commands::InsertContents);
        cx.run_until_parked();
        deal.assert_source(cx, deal.annex, annex, Selection::caret(3));
        cx.read(|cx| {
            let workspace = deal.workspace.read(cx);
            assert_eq!(workspace.tabs.active_id(), Some(deal.main));
            assert_eq!(workspace.status, Some(tr("contents-already-here")));
            let editor = workspace
                .tabs
                .get(deal.main)
                .unwrap()
                .read(cx)
                .editor
                .read(cx);
            assert_eq!(editor.bytes(), main.as_bytes());
        });
    }
}

#[gpui_kit::test]
fn the_contents_table_shows_pages_and_its_entries_lead_to_their_titles(cx: &mut TestAppContext) {
    let main = "# Agreement\n[contents]\n[page break]\n# Sale\n[page break]\n# Price\n";
    let deal = Deal::new(cx, main, "Closed.\n", "Preamble.\n# Schedule\n");
    let pages = |cx: &mut TestAppContext| -> Vec<(String, Option<usize>)> {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        cx.read(|cx| {
            let view = deal.workspace.read(cx).tabs.get(deal.main).unwrap();
            let contents = view.read(cx).editor.read(cx).feedback_contents();
            let folio_editor::Contents::Here(lines) = contents else {
                panic!("the first document holds the contents")
            };
            lines
                .iter()
                .map(|line| (line.text.to_string(), line.page))
                .collect()
        })
    };
    let expected = |pages: [usize; 3]| -> Vec<_> {
        ["Sale", "Price", "Schedule"]
            .map(str::to_owned)
            .into_iter()
            .zip(pages.map(Some))
            .collect()
    };
    let before = pages(cx);
    assert_eq!(before[..2], expected([2, 3, 0])[..2]);
    let schedule = before[2].1.unwrap();

    deal.activate(cx, deal.main);
    deal.select(cx, deal.main, Selection::caret(main.len() - 1));

    // Another page before the titles moves them all.
    update(cx, deal.window, &deal.workspace, |workspace, window, cx| {
        let editor = workspace
            .tabs
            .get(deal.main)
            .unwrap()
            .read(cx)
            .editor
            .clone();
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_match(0..0, "Cover\n[page break]\n", window, cx));
        });
    });
    assert_eq!(pages(cx), expected([3, 4, schedule + 1]));

    // An entry leads to its title, in whichever document it is.
    update(cx, deal.window, &deal.workspace, |workspace, _, cx| {
        let editor = workspace
            .tabs
            .get(deal.main)
            .unwrap()
            .read(cx)
            .editor
            .clone();
        editor.update(cx, |_, cx| {
            cx.emit(folio_editor::EditorEvent::FollowContents(2))
        });
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let workspace = deal.workspace.read(cx);
        assert_eq!(workspace.tabs.active_id(), Some(deal.annex));
        let view = workspace.tabs.get(deal.annex).unwrap().read(cx);
        assert_eq!(view.editor.read(cx).selections()[0].range().start, 10);
    });
}
