use sheet_format::Package;
use shell::{statistics, updates::Release};

use super::{sheets, *};

/// Everything this copy counts is in one place, so one test has all of it.
#[gpui_kit::test]
fn a_report_has_nothing_of_a_file_and_off_leaves_nothing(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let folder = dunce::canonicalize(directory.path()).unwrap();
    let made = folder.join("Merger with Acme.folio");
    folio_package::Folio::create(&made, "").unwrap();
    let mut package = Package::open(&made).unwrap();
    package.tabs.push(sheets::sheet("Layoffs in Madrid"));
    package.save(Default::default()).unwrap();
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    sheets::show(cx, window, &workspace, &made, "Layoffs in Madrid.fsheet");
    let excel = cx.read(|cx| {
        let book = workspace.read(cx).active_book().unwrap();
        book.view.read(cx).for_excel(&[]).unwrap().bytes
    });
    let excel = fixture(directory.path(), "Merger with Acme.xlsx", &excel);

    let data = directory.path().join("data");
    let release = Release {
        name: "Folio",
        app: "folio",
        version: "1.0.0",
        key: Some("one"),
        feed: "",
    };
    cx.update(|cx| {
        statistics::start(
            "folio",
            &release,
            &data,
            None,
            |_| vec![("synckhub", "no")],
            cx,
        )
    });
    let file = data.join("statistics.json");
    assert!(file.exists());

    open_document(cx, window, &workspace, &excel);
    cx.run_until_parked();
    cx.dispatch_action(window, commands::Settings);
    cx.run_until_parked();
    let (last, next): (Option<String>, String) = cx.read(statistics::reports).unwrap();
    assert_eq!(last, None);
    for counted in [
        "\"open.xlsx\": 1",
        "\"command.settings\"",
        "\"synckhub\": \"no\"",
    ] {
        assert!(next.contains(counted), "{counted} is not in {next}");
    }
    let small = next.to_lowercase();
    for word in ["merger", "acme", "layoffs", "madrid", "price"] {
        assert!(!small.contains(word), "{word} is in {next}");
    }
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME"));
    assert!(!user.is_ok_and(|user| small.contains(&user.to_lowercase())));

    click(cx, window, "settings-statistics");
    flush_settings(cx);
    assert!(cx.read(statistics::reports).is_none());
    assert!(!file.exists());
}
