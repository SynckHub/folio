use std::fs;

use folio_editor::Selection;
use folio_format::Fields;
use folio_package::{Folio, FolioDocument};
use gpui_kit::{AppContext, TestAppContext, size, test::TestWindowExt};

use super::{Target, Workspace, model::UseSource};
use crate::{
    commands, metrics,
    tabs::TabId,
    tests::{click, deal, folio_entries, open_workspace, update},
    workspace::Overlay,
};

#[gpui_kit::test]
fn date_draft_opens_in_display_form_and_saves_exact_iso_bytes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Deal.folio");
    let source = "Signed on {{agreement.date}}.\n";
    let original = br#"{ "date" : {"type":"date","value":"2027-04-15"}, "place":"Caf\u00e9" }"#;
    let fields = Fields::from_entries([("fields/agreement.json", original.as_slice())]).unwrap();
    Folio::create_with_fields(&path, source, &fields, &[]).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        let id = workspace.tabs.active_id().unwrap();
        workspace.show_fields(None, window, cx);
        workspace.select_target(id, Target::field("agreement.date"), cx);
        workspace.begin_field_edit(None, window, cx);
        let draft = workspace.tabs.fields(id).unwrap().draft.as_ref().unwrap();
        assert_eq!(draft.input.read(cx).value().as_ref(), "15 April 2027");
        assert_eq!(
            draft
                .date
                .as_ref()
                .unwrap()
                .0
                .read(cx)
                .date()
                .start()
                .unwrap()
                .to_string(),
            "2027-04-15"
        );
        assert!(!workspace.commit_fields_draft(id, window, cx));
        id
    });
    let assert_fields = |cx: &mut TestAppContext, expected: &[u8]| {
        cx.read(|cx| {
            let tab = workspace.read(cx).tabs.get(id).unwrap().read(cx);
            let fields = tab.field_values(cx);
            assert_eq!(fields.entries().last().unwrap().1.as_ref(), expected);
            assert_eq!(tab.editor.read(cx).bytes(), source.as_bytes());
            assert_eq!(tab.editor.read(cx).selections(), [Selection::caret(0)]);
        });
    };
    assert_fields(cx, original);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.begin_field_edit(None, window, cx);
        let input = workspace
            .tabs
            .fields(id)
            .unwrap()
            .draft
            .as_ref()
            .unwrap()
            .input
            .clone();
        input.update(cx, |input, cx| input.set_value("16/04/2027", window, cx));
        assert!(workspace.commit_fields_draft(id, window, cx));
    });
    let edited = b"{ \"date\" : {\n    \"type\": \"date\",\n    \"value\": \"2027-04-16\"\n  }, \"place\":\"Caf\\u00e9\" }";
    assert_fields(cx, edited);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.activate(id, window, cx);
    });
    cx.dispatch_action(window, commands::Undo);
    assert_fields(cx, original);
    cx.dispatch_action(window, commands::Redo);
    assert_fields(cx, edited);
    cx.dispatch_action(window, commands::Save);
    let entries = folio_entries(&path);
    assert_eq!(
        entries
            .iter()
            .find(|(name, _)| name == "fields/agreement.json")
            .unwrap()
            .1,
        edited,
    );
    assert_eq!(
        entries
            .iter()
            .find(|(name, _)| name == "text.fdoc")
            .unwrap()
            .1,
        source.as_bytes(),
    );

    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.show_fields(None, window, cx);
        workspace.begin_field_edit(None, window, cx);
    });
    crate::tests::click(cx, window, "fields-choose-date");
    crate::tests::click(cx, window, "calendar-2027-04-17-0-2");
    let calendar_edit = b"{ \"date\" : {\n    \"type\": \"date\",\n    \"value\": \"2027-04-17\"\n  }, \"place\":\"Caf\\u00e9\" }";
    assert_fields(cx, calendar_edit);
}

#[gpui_kit::test]
fn field_and_group_rename_save_open_and_closed_sources_and_undo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Deal.folio");
    let main = "Café\nBuyer {{buyer.name}} {{buyer.address}}.\n\n`{{buyer.name}}`\n";
    let annex = "Annex {{buyer.name}}\n";
    let closed = "Closed {{buyer.name}} {{buyer.contact.email}} {{buyer_one.name}}.\n";
    let fields = Fields::from_json(br#"{"buyer.name":"Acme","buyer.address":"\u00e9","buyer.contact.email":"example@acme.test","buyer_one.name":"Different","seller.name":"Other"}"#).unwrap();
    let mut folio = Folio::create_with_fields(&root, main, &fields, &[]).unwrap();
    let documents = [
        folio.documents()[0].clone(),
        FolioDocument::new("annex.fdoc".into()).unwrap(),
        FolioDocument::new("closed.fdoc".into()).unwrap(),
    ];
    folio
        .write_documents(
            &documents,
            &[
                ("annex.fdoc", annex.as_bytes()),
                ("closed.fdoc", closed.as_bytes()),
            ],
            None,
        )
        .unwrap();
    let root = dunce::canonicalize(root).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let (id, annex_id) = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(root.clone(), window, cx);
        let id = workspace.tabs.active_id().unwrap();
        let annex_id = workspace
            .open_folio_document(&root, "annex.fdoc", window, cx)
            .unwrap();
        workspace.activate(id, window, cx);
        workspace.show_fields(None, window, cx);
        let editor = workspace.tabs.get(id).unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            let text = editor.snapshot().text();
            editor.set_selections(
                vec![Selection::caret(text.find("}}.").unwrap() + 2)],
                window,
                cx,
            );
        });
        (id, annex_id)
    });
    let assert_source = |cx: &mut TestAppContext, main: &str, annex: &str, closed: &str| {
        let saved = Folio::open(&root).unwrap();
        assert_eq!(saved.main_text().unwrap().as_bytes(), main.as_bytes());
        assert_eq!(
            saved.document_text("annex.fdoc").unwrap().as_bytes(),
            annex.as_bytes()
        );
        assert_eq!(
            saved.document_text("closed.fdoc").unwrap().as_bytes(),
            closed.as_bytes()
        );
        cx.read(|cx| {
            let workspace: &Workspace = workspace.read(cx);
            assert_eq!(workspace.tabs.entries().len(), 2);
            for (id, bytes) in [(id, main.as_bytes()), (annex_id, annex.as_bytes())] {
                let view = workspace.tabs.get(id).unwrap().read(cx);
                assert!(!view.dirty);
                assert_eq!(view.editor.read(cx).bytes(), bytes);
            }
            let editor = workspace.tabs.get(id).unwrap().read(cx).editor.read(cx);
            assert_eq!(
                editor.selections(),
                [Selection::caret(
                    editor.snapshot().text().find("}}.").unwrap() + 2
                )]
            );
        });
    };
    let rename = |cx: &mut TestAppContext, from: Target, to: &str| {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.rename_field_target(id, &from, to, window, cx)?;
            workspace
                .tabs
                .fields_mut(id)
                .unwrap()
                .rename_undo
                .push((from, to.into()));
            Ok::<_, gpui_kit::SharedString>(())
        })
    };
    let before = fs::read(&root).unwrap();
    let field = Target::field("buyer.name");
    assert!(rename(cx, field.clone(), "seller.name").is_err());
    assert_eq!(fs::read(&root).unwrap(), before);
    assert_source(cx, main, annex, closed);

    rename(cx, field, "buyer.legal_name").unwrap();
    let main_field = main.replacen("buyer.name", "buyer.legal_name", 1);
    let annex_field = annex.replace("buyer.name", "buyer.legal_name");
    let closed_field = closed.replace("buyer.name", "buyer.legal_name");
    assert_source(cx, &main_field, &annex_field, &closed_field);
    assert_eq!(
        Folio::open(&root)
            .unwrap()
            .fields()
            .unwrap()
            .value("buyer.legal_name"),
        Some("Acme")
    );

    update(cx, window, &workspace, |workspace, window, cx| {
        let editor = workspace.tabs.get(id).unwrap().read(cx).editor.clone();
        editor.update(cx, |editor, cx| {
            editor.undo_or_redo(false, window, cx);
            assert_eq!(editor.bytes(), main.as_bytes());
            assert_eq!(
                editor.selections(),
                [Selection::caret(
                    editor.snapshot().text().find("}}.").unwrap() + 2
                )]
            );
            editor.undo_or_redo(true, window, cx);
            assert_eq!(editor.bytes(), main_field.as_bytes());
            assert_eq!(
                editor.selections(),
                [Selection::caret(
                    editor.snapshot().text().find("}}.").unwrap() + 2
                )]
            );
        });
    });

    let group = Target {
        key: "buyer".into(),
        group: true,
    };
    assert!(rename(cx, group.clone(), "seller").is_err());
    rename(cx, group, "purchaser.newco").unwrap();
    let main_group = main_field
        .replacen("buyer.legal_name", "purchaser.newco.legal_name", 1)
        .replace("buyer.address", "purchaser.newco.address");
    let annex_group = annex_field.replace("buyer.", "purchaser.newco.");
    let closed_group = closed_field.replace("buyer.", "purchaser.newco.");
    assert_source(cx, &main_group, &annex_group, &closed_group);
    let archive = Folio::open(&root).unwrap();
    assert_eq!(
        archive
            .fields()
            .unwrap()
            .iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>(),
        [
            "buyer_one.name",
            "purchaser.newco.legal_name",
            "purchaser.newco.address",
            "purchaser.newco.contact.email",
            "seller.name"
        ]
    );

    cx.dispatch_action(window, commands::Undo);
    assert_source(cx, &main_field, &annex_field, &closed_field);
    // A value that came later is undone before the name.
    update(cx, window, &workspace, |workspace, _, cx| {
        assert!(workspace.set_field_value(
            id,
            "buyer.name",
            folio_format::FieldValue::text("New"),
            cx
        ));
    });
    let before = folio_entries(&root);
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(folio_entries(&root), before);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.get(id).unwrap().read(cx);
        assert_eq!(view.field_values(cx).get("buyer.name"), None);
    });
    cx.dispatch_action(window, commands::Undo);
    assert_source(cx, main, annex, closed);
    assert_eq!(Folio::open(&root).unwrap().fields().unwrap(), &fields);
}

#[gpui_kit::test]
fn delete_refuses_used_field_in_a_closed_document(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Deal.folio");
    let fields = Fields::from_json(br#"{"buyer.name":"Acme","buyer.address":""}"#).unwrap();
    let mut folio = Folio::create_with_fields(&root, "Main\n", &fields, &[]).unwrap();
    let documents = [
        folio.documents()[0].clone(),
        FolioDocument::new("annex.fdoc".into()).unwrap(),
    ];
    folio
        .write_documents(
            &documents,
            &[("annex.fdoc", b"Annex\nParty {{buyer.name}}.")],
            None,
        )
        .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(root.clone(), window, cx);
        let id = workspace.tabs.active_id().unwrap();
        workspace.show_fields(None, window, cx);
        workspace.select_target(id, Target::field("buyer.name"), cx);
        workspace.delete_fields(window, cx);
        assert!(matches!(workspace.overlay, Some(Overlay::Fields(_))));
        let view = workspace.tabs.get(id).unwrap().read(cx);
        assert_eq!(view.field_values(cx).value("buyer.name"), Some("Acme"));
        assert!(!view.dirty);
        workspace.dismiss_overlay(window, cx);
        workspace.select_target(id, Target::field("buyer.address"), cx);
        workspace.delete_fields(window, cx);
        assert!(
            workspace
                .tabs
                .get(id)
                .unwrap()
                .read(cx)
                .field_values(cx)
                .get("buyer.address")
                .is_none()
        );
    });
    assert_eq!(Folio::open(&root).unwrap().fields().unwrap(), &fields);
}

#[gpui_kit::test]
fn fields_ribbon_creates_a_typed_group_and_confirms_lossy_type_changes(cx: &mut TestAppContext) {
    use folio_format::{FieldType, FieldValue};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Deal.folio");
    Folio::create(&root, "Agreement\n").unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(root, window, cx);
        workspace.show_fields(None, window, cx);
        workspace.tabs.active_id().unwrap()
    });
    crate::tests::click(cx, window, "folio::ShowFieldsRibbon");
    crate::tests::click(cx, window, "folio::NewFieldGroup");
    let click = |cx: &mut TestAppContext, id| crate::tests::click(cx, window, id);
    cx.simulate_input(window, "completion");
    click(cx, "fields-first-field");
    cx.simulate_input(window, "date");
    click(cx, "fields-type-date");
    click(cx, "fields-dialog-confirm");
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.get(id).unwrap().read(cx);
        let values = view.field_values(cx);
        let date = values.get("completion.date").unwrap();
        assert_eq!(date.kind(), &FieldType::Date);
        assert!(date.canonical().is_none());
    });

    update(cx, window, &workspace, |workspace, window, cx| {
        let date = FieldValue::from_input(FieldType::Date, "2027-04-15").unwrap();
        workspace.set_field_value(id, "completion.date", date, cx);
        workspace.open_field_type(id, "completion.date", None, window, cx);
    });
    click(cx, "fields-type-number");
    click(cx, "fields-dialog-confirm");
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(matches!(workspace.overlay, Some(Overlay::Fields(_))));
        assert_eq!(
            workspace
                .tabs
                .get(id)
                .unwrap()
                .read(cx)
                .field_values(cx)
                .value("completion.date"),
            Some("15 April 2027")
        );
    });
    click(cx, "fields-dialog-confirm");
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        assert!(workspace.overlay.is_none());
        let values = workspace.tabs.get(id).unwrap().read(cx).field_values(cx);
        let date = values.get("completion.date").unwrap();
        assert_eq!(date.kind(), &FieldType::Number);
        assert!(date.canonical().is_none());
    });
}

#[gpui_kit::test]
fn fields_ribbon_filters_and_edits_through_shared_controls(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Deal.folio");
    let source = "Agreement {{deal.buyer}}.\n";
    let fields = Fields::from_json(br#"{"deal.buyer":"Acme","deal.seller":""}"#).unwrap();
    Folio::create_with_fields(&path, source, &fields, &[]).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.dispatch_action(window, commands::ShowFiles);
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path, window, cx);
        workspace.show_fields(None, window, cx);
        workspace.tabs.active_id().unwrap()
    });
    let click = |cx: &mut TestAppContext, id| crate::tests::click(cx, window, id);
    click(cx, "folio::ShowFieldsRibbon");
    let rows = |cx: &TestAppContext| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            workspace
                .visible_fields(id, &workspace.field_model(id, cx), cx)
                .into_iter()
                .map(|row| row.target.key)
                .collect::<Vec<_>>()
        })
    };
    // The last line is for a new one.
    let all = ["deal", "deal.buyer", "deal.seller", "deal."];
    assert_eq!(rows(cx), all);
    click(cx, "folio::ToggleUnfilledFields");
    assert_eq!(rows(cx), ["deal", "deal.seller"]);
    click(cx, "folio::ToggleUnfilledFields");
    assert_eq!(rows(cx), all);

    let wide = metrics::WINDOW;
    cx.simulate_window_resize(window, size(wide.width / 3., wide.height));
    click(cx, "ribbon-overflow");
    cx.update_window(window, |_, window, cx| {
        window.within("popup-menu").click("fields-search", cx);
    })
    .unwrap();
    cx.simulate_input(window, "seller");
    assert_eq!(rows(cx), ["deal", "deal.seller"]);
    cx.simulate_keystrokes(window, "escape");

    cx.simulate_window_resize(window, wide);
    click(cx, "folio::ShowFieldUses");
    update(cx, window, &workspace, |workspace, window, cx| {
        assert!(matches!(workspace.overlay, Some(Overlay::Fields(_))));
        workspace.dismiss_overlay(window, cx);
    });
    click(cx, "folio::DeleteField");
    assert!(rows(cx).is_empty());
    // Ordinary field edits use the document history.
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.activate(id, window, cx);
    });
    let assert_document = |cx: &TestAppContext, has_seller| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.get(id).unwrap().read(cx);
            assert_eq!(
                view.field_values(cx).get("deal.seller").is_some(),
                has_seller
            );
            let editor = view.editor.read(cx);
            assert_eq!(editor.bytes(), source.as_bytes());
            assert_eq!(editor.selections(), [Selection::caret(0)]);
        });
    };
    assert_document(cx, false);
    cx.dispatch_action(window, commands::Undo);
    assert_document(cx, true);
    cx.dispatch_action(window, commands::Redo);
    assert_document(cx, false);
}

#[gpui_kit::test]
fn formula_uses_block_deletion_and_rename_across_the_archive(cx: &mut TestAppContext) {
    use folio_format::{Evaluation, FormulaResult};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Formulas.folio");
    let source = "Total {{line.total}} and {{= line.price*2 | number}}.\n";
    let annex = "Closed {{= line.price - line.price}}.\n";
    let fields = Fields::from_json(
        br#"{
        "line.price":{"type":"number","value":"3"},
        "line.total":{"type":"number","formula":"line.price + line.price"}
    }"#,
    )
    .unwrap();
    let mut folio = Folio::create_with_fields(&path, source, &fields, &[]).unwrap();
    let documents = [
        folio.documents()[0].clone(),
        FolioDocument::new("annex.fdoc".into()).unwrap(),
    ];
    folio
        .write_documents(&documents, &[("annex.fdoc", annex.as_bytes())], None)
        .unwrap();
    let sheet = "::: grid Lines {rows=1 columns=2}\n| Twice | =line.price*2\n:::\n";
    let mut package = sheet_format::Package::open(&path).unwrap();
    package.tabs.push(sheet_format::TabFile {
        file: "Money.fsheet".into(),
        name: "Money".into(),
        text: sheet.into(),
        ..Default::default()
    });
    package.save(Default::default()).unwrap();
    let sheet_now = || {
        let tabs = sheet_format::Package::open(&path).unwrap().tabs;
        tabs[0].text.clone()
    };

    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        let id = workspace.tabs.active_id().unwrap();
        workspace.show_fields(None, window, cx);
        let target = Target::field("line.price");
        let list = workspace.field_model(id, cx);
        assert_eq!(list.use_count(&target), 6);
        let uses = list.uses(&target);
        assert!(matches!(&uses[3].source, UseSource::Sheet { place } if place == "Lines!B1"));
        assert!(matches!(&uses[0].source, UseSource::Document { file, .. } if file == "text.fdoc"));
        assert!(
            matches!(&uses[1].source, UseSource::Document { file, .. } if file == "annex.fdoc")
        );
        assert!(matches!(&uses[4].source, UseSource::Formula { field } if field == "line.total"));
        workspace.select_target(id, target.clone(), cx);
        workspace.delete_fields(window, cx);
        assert!(matches!(workspace.overlay, Some(Overlay::Fields(_))));
        workspace.dismiss_overlay(window, cx);
        workspace
            .rename_field_target(id, &target, "line.unit_price", window, cx)
            .unwrap();
        workspace
            .tabs
            .fields_mut(id)
            .unwrap()
            .rename_undo
            .push((target, "line.unit_price".into()));
        let view = workspace.tabs.get(id).unwrap().read(cx);
        assert_eq!(
            view.editor.read(cx).bytes(),
            source.replace("line.price", "line.unit_price").as_bytes()
        );
        id
    });
    let renamed = Folio::open(&path).unwrap();
    assert_eq!(
        renamed.document_text("annex.fdoc").unwrap(),
        annex.replace("line.price", "line.unit_price")
    );
    assert_eq!(sheet_now(), sheet.replace("line.price", "line.unit_price"));
    let values = renamed.fields().unwrap();
    assert_eq!(
        values.get("line.total").unwrap().formula(),
        Some("line.unit_price + line.unit_price")
    );
    assert_eq!(
        Evaluation::new(values).field("line.total"),
        FormulaResult::Filled("6".into())
    );

    cx.dispatch_action(window, commands::Undo);
    let restored = Folio::open(&path).unwrap();
    assert_eq!(restored.main_text().unwrap().as_bytes(), source.as_bytes());
    assert_eq!(restored.document_text("annex.fdoc").unwrap(), annex);
    assert_eq!(sheet_now(), sheet);
    assert_eq!(restored.fields().unwrap(), &fields);
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.get(id).unwrap().read(cx);
        assert_eq!(view.editor.read(cx).bytes(), source.as_bytes());
    });
}

#[gpui_kit::test]
fn formula_edit_validates_and_restores_bytes_and_selections_on_undo_redo(cx: &mut TestAppContext) {
    use folio_format::{Evaluation, FormulaError, FormulaResult};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Edit.folio");
    let source = "Amount {{deal.total}}.\n";
    let json = b"{ \"price\":{\"type\":\"number\",\"value\":\"3\"},\n \"total\" : { \"formula\" : \"deal.price*2\", \"type\":\"number\" } }";
    let edited = b"{ \"price\":{\"type\":\"number\",\"value\":\"3\"},\n \"total\" : { \"formula\" : \"deal.price*30\", \"type\":\"number\" } }";
    let fields = deal(json);
    Folio::create_with_fields(&path, source, &fields, &[]).unwrap();

    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let selection = Selection { anchor: 6, head: 1 };
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        let id = workspace.tabs.active_id().unwrap();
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
        workspace.show_fields(None, window, cx);
        workspace.select_target(id, Target::field("deal.total"), cx);
        workspace.begin_field_edit(Some("deal.price/0"), window, cx);
        assert!(!workspace.commit_fields_draft(id, window, cx));
        let table = workspace.tabs.fields(id).unwrap();
        let draft = table.draft.as_ref().unwrap();
        let fields = workspace.tabs.get(id).unwrap().read(cx).field_values(cx);
        assert_eq!(
            draft.error(&fields, cx).unwrap().as_ref(),
            FormulaError::DivisionByZero.to_string()
        );
        assert_eq!(fields.entries().last().unwrap().1.as_ref(), json);
        let input = draft.input.clone();
        input.update(cx, |input, cx| input.set_value("deal.price*30", window, cx));
        assert!(workspace.commit_fields_draft(id, window, cx));
        id
    });

    let check = |cx: &mut TestAppContext, expected_json: &[u8], expected_value: &str| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.get(id).unwrap().read(cx);
            let fields = view.field_values(cx);
            assert_eq!(fields.entries().last().unwrap().1.as_ref(), expected_json);
            assert_eq!(
                Evaluation::new(&fields).field("deal.total"),
                FormulaResult::Filled(expected_value.into())
            );
            let editor = view.editor.read(cx);
            assert_eq!(editor.bytes(), source.as_bytes());
            assert_eq!(editor.selections(), [selection]);
        });
    };
    check(cx, edited, "90");
    cx.dispatch_action(window, commands::Undo);
    check(cx, json, "6");
    cx.dispatch_action(window, commands::Redo);
    check(cx, edited, "90");
}

#[gpui_kit::test]
fn calculated_field_creation_and_valid_type_change_use_the_fields_dialog(cx: &mut TestAppContext) {
    use folio_format::{Evaluation, FieldType};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Creation.folio");
    let source = "Agreement\n";
    let fields = Fields::from_json(
        br#"{
        "deal.date":{"type":"date","value":"2027-04-15"},
        "deal.incorrect":{"type":"number","formula":"deal.date"}
    }"#,
    )
    .unwrap();
    Folio::create_with_fields(&path, source, &fields, &[]).unwrap();

    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    let selection = Selection::caret(4);
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        let id = workspace.tabs.active_id().unwrap();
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
        workspace.show_fields(None, window, cx);
        id
    });
    crate::tests::click(cx, window, "folio::ShowFieldsRibbon");
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.new_field_dialog(false, window, cx);
    });
    let click = |cx: &mut TestAppContext, id| crate::tests::click(cx, window, id);
    cx.simulate_keystrokes(window, "secondary-a");
    cx.simulate_input(window, "deal.total");
    click(cx, "fields-calculated");
    click(cx, "fields-expression");
    cx.simulate_input(window, "0.1 + 0.2");
    click(cx, "fields-dialog-confirm");

    let verify = |cx: &mut TestAppContext, created: bool, kind: &FieldType| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert!(workspace.overlay.is_none());
            let view = workspace.tabs.get(id).unwrap().read(cx);
            let fields = view.field_values(cx);
            assert_eq!(
                fields
                    .get("deal.total")
                    .and_then(folio_format::FieldValue::formula),
                created.then_some("0.1 + 0.2")
            );
            if created {
                assert_eq!(
                    Evaluation::new(&fields).field("deal.total").display(),
                    Some("0.3")
                );
            }
            let incorrect = fields.get("deal.incorrect").unwrap();
            assert_eq!(incorrect.kind(), kind);
            assert_eq!(incorrect.formula(), Some("deal.date"));
            assert_eq!(view.editor.read(cx).bytes(), source.as_bytes());
            assert_eq!(view.editor.read(cx).selections(), [selection]);
        });
    };
    verify(cx, true, &FieldType::Number);
    cx.dispatch_action(window, commands::Undo);
    verify(cx, false, &FieldType::Number);
    cx.dispatch_action(window, commands::Redo);
    verify(cx, true, &FieldType::Number);

    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_field_type(id, "deal.incorrect", None, window, cx);
    });
    click(cx, "fields-type-date");
    click(cx, "fields-dialog-confirm");
    verify(cx, true, &FieldType::Date);
    cx.dispatch_action(window, commands::Undo);
    verify(cx, true, &FieldType::Number);
    cx.dispatch_action(window, commands::Redo);
    verify(cx, true, &FieldType::Date);
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[test]
#[ignore = "writes opt-in headless Metal screenshots"]
fn capture_footnotes_and_date() {
    use std::{path::PathBuf, sync::Arc};

    use gpui_apple::AppleTextSystem;
    use gpui_kit::{HeadlessAppContext, platform};

    let output =
        PathBuf::from(std::env::var_os("FOLIO_FOOTNOTES_DATES_CAPTURE").expect("output directory"));
    let home = PathBuf::from(std::env::var_os("HOME").expect("scratch HOME"));
    let scratch = tempfile::tempdir_in(home).unwrap();
    let folder = scratch.path().join("Agreements");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("Share Purchase Agreement.folio");
    folio_package::build_template(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates/Share Purchase Agreement"),
        &path,
    )
    .unwrap();

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(crate::ui_assets::FolioAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        folio_editor::bind_keys(cx);
        crate::preferences::register_fonts(cx).unwrap();
    });
    let window = cx
        .open_window(crate::metrics::CAPTURE_DESIGN, |window, cx| {
            cx.new(|cx| Workspace::new(scratch.path().join("data"), window, cx))
        })
        .unwrap();
    cx.simulate_window_scale_factor_change(window.into(), 1.);
    let draw = |cx: &mut HeadlessAppContext| {
        for _ in 0..3 {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
    };
    let capture = |cx: &mut HeadlessAppContext, name: &str| {
        draw(cx);
        let image = cx.capture_screenshot(window.into()).unwrap();
        assert_eq!(image.dimensions(), (1440, 900));
        image.save(output.join(format!("{name}.png"))).unwrap();
    };

    let id = window
        .update(&mut cx, |workspace, window, cx| {
            workspace.open_path(path, window, cx);
            workspace.tabs.active_id().unwrap()
        })
        .unwrap();
    draw(&mut cx);
    window
        .update(&mut cx, |workspace, window, cx| {
            let editor = workspace.tabs.get(id).unwrap().read(cx).editor.clone();
            let editor = editor.read(cx);
            let source = editor.snapshot().text();
            let marker = source.find("[footnote: Independently").unwrap();
            assert!(
                editor
                    .feedback_formatted_line(marker)
                    .ends_with("in writing.2")
            );
            let below = source.find("#. **Notices and governing law**").unwrap();
            workspace.jump_to_tab(
                id,
                crate::documents::Mode::RichText,
                Selection::caret(below),
                window,
                cx,
            );
        })
        .unwrap();
    capture(&mut cx, "agreement-clause-4-2");

    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.show_fields(None, window, cx);
            workspace.select_target(id, Target::field("terms.date"), cx);
            workspace.begin_field_edit(None, window, cx);
        })
        .unwrap();
    capture(&mut cx, "date-edit");
}

#[cfg(all(target_os = "macos", debug_assertions))]
#[test]
#[ignore = "writes opt-in headless Metal screenshots"]
fn capture_formulas() {
    use std::{path::PathBuf, sync::Arc};

    use gpui_apple::AppleTextSystem;
    use gpui_kit::{HeadlessAppContext, platform};

    use crate::{documents::Mode, metrics};

    let output =
        PathBuf::from(std::env::var_os("FOLIO_FORMULA_CAPTURE").expect("output directory"));
    let home = PathBuf::from(std::env::var_os("HOME").expect("scratch HOME"));
    let scratch = tempfile::tempdir_in(&home).unwrap();
    let folder = scratch.path().join("Agreements");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("Share Purchase Agreement.folio");
    folio_package::build_template(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates/Share Purchase Agreement"),
        &path,
    )
    .unwrap();

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(AppleTextSystem::new()),
        Arc::new(crate::ui_assets::FolioAssets),
        platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        folio_editor::bind_keys(cx);
        crate::preferences::register_fonts(cx).unwrap();
    });
    let window = cx
        .open_window(metrics::CAPTURE_DESIGN, |window, cx| {
            cx.new(|cx| Workspace::new(scratch.path().join("data"), window, cx))
        })
        .unwrap();
    cx.simulate_window_scale_factor_change(window.into(), 1.);
    let draw = |cx: &mut HeadlessAppContext| {
        for _ in 0..3 {
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
    };
    let capture = |cx: &mut HeadlessAppContext, name: &str| {
        draw(cx);
        let image = cx.capture_screenshot(window.into()).unwrap();
        assert_eq!(image.dimensions(), (1440, 900));
        image.save(output.join(format!("{name}.png"))).unwrap();
    };

    let id = window
        .update(&mut cx, |workspace, window, cx| {
            workspace.open_path(path.clone(), window, cx);
            let id = workspace.tabs.active_id().unwrap();
            workspace.expand_package(&dunce::canonicalize(&path).unwrap(), cx);
            workspace.show_contents(window, cx);
            workspace.show_fields(None, window, cx);
            for group in ["completion", "disclosure", "parties", "terms"] {
                workspace.toggle_field_group(id, group.into(), cx);
            }
            workspace.select_target(id, Target::field("price.per_share"), cx);
            workspace.finish_explorer_capture();
            id
        })
        .unwrap();
    capture(&mut cx, "fields");

    let escrow = "{{= price.total * price.escrow_rate | money}}";
    for (name, token, mode) in [
        ("unfilled", escrow, Mode::RichText),
        ("plain", escrow, Mode::PlainText),
        ("result", "{{price.total}}", Mode::RichText),
        ("error", escrow, Mode::RichText),
    ] {
        let (range, line) = window
            .update(&mut cx, |workspace, window, cx| {
                let editor = workspace.tabs.get(id).unwrap().read(cx).editor.clone();
                let source = editor.read(cx).snapshot().text();
                let range = source.rfind(token).unwrap();
                let line = source[..range].rfind('\n').map_or(0, |at| at + 1);
                let below = source[range..]
                    .match_indices('\n')
                    .nth(6)
                    .map_or(line, |(at, _)| range + at + 1);
                workspace.jump_to_tab(id, mode, Selection::caret(below), window, cx);
                (range, line)
            })
            .unwrap();
        draw(&mut cx);
        window
            .update(&mut cx, |workspace, window, cx| {
                let editor = workspace.tabs.get(id).unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    let len = if name == "error" {
                        let error = "{{= price.total / 0 | money}}";
                        assert!(editor.replace_source_range(
                            range..range + token.len(),
                            error,
                            window,
                            cx
                        ));
                        error.len()
                    } else {
                        token.len()
                    };
                    editor.set_selections(vec![Selection::caret(line)], window, cx);
                    if matches!(name, "result" | "error") {
                        editor.feedback_hover_field(range..range + len, cx);
                    }
                });
            })
            .unwrap();
        capture(&mut cx, name);
    }
}

#[gpui_kit::test]
fn renaming_a_field_saves_current_comment_ranges_in_open_and_closed_parts(cx: &mut TestAppContext) {
    use folio_package::{Comment, CommentAnchor, CommentThread};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Agreement.folio");
    let source = "Price {{sale.fee}} is due.\n";
    let annex = "Price {{sale.fee}} is fixed.\n";
    let mut fields = Fields::default();
    fields.set("sale.fee", "£50").unwrap();
    let thread = |source: &str| {
        let start = source.find("{{sale.fee}}").unwrap();
        CommentThread::new(
            CommentAnchor::at(source, start..start + 12).unwrap(),
            Comment::new("Alex".into(), "Review.".into()).unwrap(),
        )
        .unwrap()
    };
    let main_thread = thread(source);
    let annex_thread = thread(annex);
    let mut folio = Folio::create_with_comments(
        &path,
        source,
        &fields,
        &[],
        std::slice::from_ref(&main_thread),
    )
    .unwrap();
    let documents = [
        folio.documents()[0].clone(),
        FolioDocument::new("annex.fdoc".into()).unwrap(),
    ];
    folio
        .write_documents_with_comments(
            &documents,
            &[("annex.fdoc", annex.as_bytes())],
            None,
            &[(documents[1].id(), &[annex_thread])],
        )
        .unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        let id = workspace.tabs.active_id().unwrap();
        workspace.show_fields(None, window, cx);
        let target = Target::field("sale.fee");
        workspace
            .rename_field_target(id, &target, "sale.price", window, cx)
            .unwrap();
        workspace
            .tabs
            .fields_mut(id)
            .unwrap()
            .rename_undo
            .push((target, "sale.price".into()));
        let view = workspace.tabs.get(id).unwrap().read(cx);
        let editor = view.editor.read(cx);
        assert_eq!(
            editor.bytes(),
            source.replace("sale.fee", "sale.price").as_bytes()
        );
        assert_eq!(editor.comment_range(&main_thread.id), Some(6..20));
        assert_eq!(editor.selections(), [Selection::caret(0)]);
        id
    });
    let assert_quotes = |quote: &str| {
        let package = Folio::open(&path).unwrap();
        for entry in package.documents() {
            let text = package.document_text(entry.file()).unwrap();
            let threads = package.comments(entry.id()).unwrap();
            assert_eq!(threads.len(), 1);
            assert_eq!(&text[threads[0].anchor.resolve(&text).unwrap()], quote);
        }
    };
    assert_quotes("{{sale.price}}");
    cx.dispatch_action(window, commands::Undo);
    assert_quotes("{{sale.fee}}");
    cx.read(|cx| {
        let view = workspace.read(cx).tabs.get(id).unwrap().read(cx);
        let editor = view.editor.read(cx);
        assert_eq!(editor.bytes(), source.as_bytes());
        assert_eq!(editor.comment_range(&main_thread.id), Some(6..18));
        assert_eq!(editor.selections(), [Selection::caret(0)]);
    });
}

/// Each file of fields is a row of the Explorer, and has its own list, name and end.
#[gpui_kit::test]
fn a_file_of_fields_is_opened_renamed_and_deleted_from_the_explorer(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Deal.folio");
    let fields = Fields::from_json(br#"{"price.total":"5","terms.law":"Spain"}"#).unwrap();
    Folio::create_with_fields(&path, "Due {{price.total}}.\n", &fields, &[]).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        workspace.show_contents(window, cx);
        workspace.expand_package(&path, cx);
    });
    cx.run_until_parked();
    let rows = |cx: &TestAppContext| {
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            let id = workspace.current_fields().unwrap();
            let rows = workspace.visible_fields(id, &workspace.field_model(id, cx), cx);
            let names = rows.into_iter().map(|row| (row.target.key, row.depth));
            names.collect::<Vec<_>>()
        })
    };
    let row = |name: &str| crate::explorer::fields_id(&path, name);
    crate::tests::click(cx, window, row("price"));
    assert_eq!(
        rows(cx),
        [("price.total".to_owned(), 0), ("price.".to_owned(), 0)]
    );
    update(cx, window, &workspace, |workspace, window, cx| {
        let id = workspace.current_fields().unwrap();
        let file = Target::file("price");
        // A field alone cannot be without a file.
        let field = Target::field("price.total");
        assert!(workspace.set_field_value(
            id,
            "terms.courts",
            folio_format::FieldValue::text("Madrid"),
            cx
        ));
        assert!(!workspace.set_field_value(
            id,
            "courts",
            folio_format::FieldValue::text("Madrid"),
            cx
        ));
        workspace
            .rename_field_target(id, &file, "money", window, cx)
            .unwrap();
        assert_eq!(workspace.file_of_fields(id), Some("money"));
        assert!(!workspace.all_fields(id, cx).has(&field));
    });
    assert_eq!(
        rows(cx),
        [("money.total".to_owned(), 0), ("money.".to_owned(), 0)]
    );
    let saved = Folio::open(&path).unwrap();
    assert_eq!(saved.main_text().unwrap(), "Due {{money.total}}.\n");
    assert!(saved.fields().unwrap().files().eq(["money", "terms"]));
    cx.run_until_parked();
    crate::tests::click(cx, window, row("terms"));
    update(cx, window, &workspace, |workspace, window, cx| {
        let id = workspace.current_fields().unwrap();
        // One with a field that a text shows stays.
        workspace.delete_file_of_fields(id, "money", window, cx);
        assert!(matches!(workspace.overlay, Some(Overlay::Fields(_))));
        workspace.dismiss_overlay(window, cx);
        workspace.delete_file_of_fields(id, "terms", window, cx);
        let view = workspace.tabs.get(id).unwrap().read(cx);
        assert!(view.field_values(cx).files().eq(["money"]));
        assert_eq!(workspace.file_of_fields(id), None);
    });
}

/// With only sheets there is no document, and the fields and the properties have tabs all the same.
#[gpui_kit::test]
fn a_folio_with_only_sheets_shows_its_fields_and_properties(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Loan.folio");
    let fields = Fields::from_json(br#"{"price.total":{"type":"number","value":"5"}}"#).unwrap();
    Folio::create_with_fields(&path, "", &fields, &[]).unwrap();
    let mut package = sheet_format::Package::open(&path).unwrap();
    package.tabs = sheet_view::new_sheets();
    package.tabs[0].text = "::: grid Terms {rows=1 columns=1}\n| =price.total*2\n:::\n".into();
    package.save(Default::default()).unwrap();
    let mut folio = Folio::open(&path).unwrap();
    folio.write_documents(&[], &[], None).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let sheet = || {
        let package = sheet_format::Package::open(&path).unwrap();
        package.tabs[0].text.clone()
    };
    let total = || {
        let folio = Folio::open(&path).unwrap();
        let fields = folio.fields().unwrap().clone();
        ["price.total", "cost.total"].map(|name| fields.value(name).map(str::to_owned))
    };
    let data = dir.path().join("data");
    let (window, workspace) = open_workspace(cx, &data);
    update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        workspace.show_contents(window, cx);
        workspace.expand_package(&path, cx);
    });
    cx.run_until_parked();
    let shown = |cx: &TestAppContext| {
        cx.read(|cx| {
            let tabs = &workspace.read(cx).tabs;
            (tabs.active_tab(), tabs.order().collect::<Vec<_>>())
        })
    };
    let (front, _) = shown(cx);
    let sheet_tab = front.unwrap();
    update(cx, window, &workspace, |workspace, _, cx| {
        workspace.keep_tab(sheet_tab, cx);
    });

    click(cx, window, crate::explorer::fields_id(&path, "price"));
    let (front, tabs) = shown(cx);
    let Some(TabId::Fields(id)) = front else {
        panic!("{front:?}");
    };
    // The document that it has not is no tab.
    assert!(!tabs.contains(&TabId::Document(id)));
    update(cx, window, &workspace, |workspace, _, cx| {
        assert_eq!(workspace.file_of_fields(id), Some("price"));
        assert!(workspace.set_field_value(id, "price.total", number("7"), cx));
    });
    cx.dispatch_action(window, commands::Save);
    cx.run_until_parked();
    assert_eq!(total(), [Some("7".to_owned()), None]);
    update(cx, window, &workspace, |workspace, window, cx| {
        let file = Target::file("price");
        workspace
            .rename_field_target(id, &file, "cost", window, cx)
            .unwrap();
    });
    cx.run_until_parked();
    assert_eq!(total(), [None, Some("7".to_owned())]);
    assert!(sheet().contains("=cost.total*2"), "{}", sheet());

    click(cx, window, crate::explorer::support_id(&path));
    click(cx, window, crate::explorer::properties_id(&path));
    let (front, tabs) = shown(cx);
    assert_eq!(front, Some(TabId::Properties(id)));
    // What is changed stays when its last tab goes, until somebody says what to do with it.
    update(cx, window, &workspace, |workspace, window, cx| {
        for tab in tabs {
            if tab == TabId::Fields(id) {
                workspace.close_view_tab(tab, window, cx);
            }
        }
        assert!(workspace.set_field_value(id, "cost.total", number("8"), cx));
    });
    cx.run_until_parked();
    let close = |cx: &mut TestAppContext| {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.close_view_tab(TabId::Properties(id), window, cx);
        });
    };
    close(cx);
    cx.simulate_prompt_answer(&crate::l10n::tr("cancel"));
    cx.run_until_parked();
    assert_eq!(shown(cx).0, Some(TabId::Properties(id)));

    // Nothing is lost when the app ends there.
    for _ in 0..3 {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
    }
    let (second, restored) = open_workspace(cx, &data);
    update(cx, second, &restored, Workspace::prompt_for_recovery);
    click(cx, second, ("restore-draft", 0_usize));
    cx.read(|cx| {
        let workspace = restored.read(cx);
        let id = workspace.current_fields().unwrap();
        let fields = workspace.tabs.get(id).unwrap().read(cx).field_values(cx);
        assert_eq!(fields.value("cost.total"), Some("8"));
    });

    close(cx);
    cx.simulate_prompt_answer(&crate::l10n::tr("save"));
    cx.run_until_parked();
    assert_eq!(total(), [None, Some("8".to_owned())]);
    assert_eq!(shown(cx), (Some(sheet_tab), vec![sheet_tab]));
    cx.read(|cx| assert!(workspace.read(cx).tabs.entries().is_empty()));
    // From the sheet itself too.
    cx.dispatch_action(window, commands::Properties);
    cx.run_until_parked();
    assert!(matches!(shown(cx).0, Some(TabId::Properties(_))));
}

fn number(value: &str) -> folio_format::FieldValue {
    folio_format::FieldValue::from_input(folio_format::FieldType::Number, value).unwrap()
}

#[test]
fn what_somebody_calls_a_field_gives_its_name() {
    let fields = Fields::from_json(br#"{"price.total":"5"}"#).unwrap();
    let name = |within, text| super::rows::full_name(within, text, &fields);
    assert_eq!(name("price", "Price per share"), "price.price_per_share");
    assert_eq!(name("price", " A\u{f1}o (final) "), "price.ano_final");
    assert_eq!(name("price", "escrow.rate"), "price.escrow.rate");
    assert_eq!(name("terms", "price.fee"), "price.fee");
}

/// Fields are added, named, copied, pasted, cleared and deleted in the list itself.
#[gpui_kit::test]
fn the_list_of_fields_is_worked_in_as_a_sheet(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Deal.folio");
    let fields = Fields::from_json(br#"{"price.total":{"type":"number","value":"5"}}"#).unwrap();
    Folio::create_with_fields(&path, "Due {{price.total}}.\n", &fields, &[]).unwrap();
    let path = dunce::canonicalize(path).unwrap();
    let (window, workspace) = open_workspace(cx, &dir.path().join("data"));
    let id = update(cx, window, &workspace, |workspace, window, cx| {
        workspace.open_path(path.clone(), window, cx);
        workspace.show_fields(None, window, cx);
        workspace.current_fields().unwrap()
    });
    cx.run_until_parked();
    let now = |cx: &TestAppContext| {
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.get(id).unwrap().read(cx);
            let fields = view.field_values(cx);
            let shown = |(name, field): (&str, &folio_format::FieldValue)| {
                let value = field.formula().map(|formula| format!("={formula}"));
                let value = value.or_else(|| field.display().map(str::to_owned));
                format!("{name} {:?} {}", field.kind(), value.unwrap_or_default())
            };
            fields.iter().map(shown).collect::<Vec<_>>()
        })
    };
    let total = "price.total Number 5";
    // Name, value, and the next one, without the pointer.
    click(cx, window, ("fields-add", 2_usize));
    cx.simulate_input(window, "Per share");
    cx.simulate_keystrokes(window, "enter");
    cx.simulate_input(window, "7.5%");
    cx.simulate_keystrokes(window, "tab");
    cx.simulate_input(window, "Twice");
    cx.simulate_keystrokes(window, "tab");
    cx.simulate_input(window, "=price.total*2");
    cx.simulate_keystrokes(window, "enter enter");
    let (share, twice) = (
        "price.per_share Percent 7.5%",
        "price.twice Number =price.total*2",
    );
    assert_eq!(now(cx), [total, share, twice]);

    // A name that is there already stays in the box.
    cx.dispatch_action(window, commands::NewField);
    cx.simulate_input(window, "total");
    cx.simulate_keystrokes(window, "enter");
    let is_writing = |cx: &TestAppContext| {
        cx.read(|cx| workspace.read(cx).tabs.fields(id).unwrap().draft.is_some())
    };
    assert!(is_writing(cx));
    cx.simulate_keystrokes(window, "escape");
    assert!(!is_writing(cx));

    let select = |cx: &mut TestAppContext, name: &str| {
        update(cx, window, &workspace, |workspace, window, cx| {
            workspace.select_target(id, Target::field(name), cx);
            let table = workspace.tabs.fields(id).unwrap();
            table.focus.focus(window, cx);
        });
        cx.run_until_parked();
    };
    // Two columns of a sheet are fields with their values, and one that is there gets its value.
    select(cx, "price.per_share");
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
        "Fee\t\u{a3}1,200\nTotal\t6\nPost code\t08001\n9\t1\n".into(),
    ));
    cx.simulate_keystrokes(window, "secondary-v");
    let fee = "price.fee Money(Currency([71, 66, 80])) \u{a3}1,200.00";
    let (total_now, code) = ("price.total Number 6", "price.post_code Text 08001");
    assert_eq!(now(cx), [total_now, share, twice, fee, code]);
    cx.dispatch_action(window, commands::Undo);
    assert_eq!(now(cx), [total, share, twice]);
    cx.dispatch_action(window, commands::Redo);

    // Several rows at once, and a calculation keeps what it is.
    select(cx, "price.per_share");
    cx.simulate_keystrokes(window, "shift-down shift-down secondary-c backspace");
    let copied = cx.read_from_clipboard().unwrap().text().unwrap();
    assert_eq!(copied, "Per share\t7.5%\nTwice\t12\nFee\t\u{a3}1,200.00");
    let empty = "price.per_share Percent ";
    let no_fee = "price.fee Money(Currency([71, 66, 80])) ";
    assert_eq!(now(cx), [total_now, empty, twice, no_fee, code]);
    cx.dispatch_action(window, commands::DeleteField);
    assert_eq!(now(cx), [total_now, code]);

    // A new name goes where the field is used.
    select(cx, "price.total");
    cx.dispatch_action(window, commands::RenameField);
    cx.simulate_keystrokes(window, "secondary-a");
    cx.simulate_input(window, "Full price");
    cx.simulate_keystrokes(window, "enter");
    assert_eq!(now(cx), ["price.full_price Number 6", code]);
    let saved = Folio::open(&path).unwrap();
    assert_eq!(saved.main_text().unwrap(), "Due {{price.full_price}}.\n");
}
