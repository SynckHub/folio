//! What the table of contents lists and what goes in one PDF, in the example that Folio comes with.
use std::io::Write as _;

use folio_package::Folio;
use gpui_kit::Action as _;

use super::*;
use crate::whole_folio::{Included, Purpose};

/// The example that Folio comes with.
pub(super) fn write_tour(path: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/Tour of Folio");
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let mut folders = vec![from.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let file = entry.unwrap().path();
            if file.is_dir() {
                folders.push(file);
                continue;
            }
            let name = file.strip_prefix(&from).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/");
            let options = zip::write::SimpleFileOptions::default();
            let options = options.compression_method(zip::CompressionMethod::Stored);
            zip.start_file(name, options).unwrap();
            zip.write_all(&fs::read(&file).unwrap()).unwrap();
        }
    }
    zip.finish().unwrap();
}

struct Tour {
    _directory: tempfile::TempDir,
    path: PathBuf,
    window: AnyWindowHandle,
    workspace: Entity<Workspace>,
    contents: gpui_kit::EntityId,
}

impl Tour {
    fn open(cx: &mut TestAppContext) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Tour.folio");
        write_tour(&path);
        let path = dunce::canonicalize(path).unwrap();
        let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
        open_document(cx, window, &workspace, &path);
        let contents = update(cx, window, &workspace, |workspace, window, cx| {
            workspace.show_part(&path, "contents.fdoc", window, cx);
            workspace.tabs.active_id().unwrap()
        });
        let tour = Self {
            _directory: directory,
            path,
            window,
            workspace,
            contents,
        };
        tour.settle(cx);
        tour
    }

    /// Draws, and waits until the pages are laid out again.
    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
    }

    fn listed(&self, cx: &TestAppContext) -> Vec<(usize, String, Option<usize>)> {
        cx.read(|cx| {
            let view = self.workspace.read(cx).tabs.get(self.contents).unwrap();
            let contents = view.read(cx).editor.read(cx).feedback_contents();
            let folio_editor::Contents::Here(lines) = contents else {
                panic!("it holds the contents")
            };
            let lines = lines.iter();
            lines
                .map(|line| (line.level, line.text.to_string(), line.page))
                .collect()
        })
    }

    fn text(&self, cx: &TestAppContext) -> String {
        cx.read(|cx| {
            let view = self.workspace.read(cx).tabs.get(self.contents).unwrap();
            view.read(cx).editor.read(cx).snapshot().text()
        })
    }

    /// Clicks on the first line of the list.
    fn pick(&self, cx: &mut TestAppContext) {
        let editor = cx.read(|cx| {
            let view = self.workspace.read(cx).tabs.get(self.contents).unwrap();
            view.read(cx).editor.clone()
        });
        let line = Selection::caret(self.text(cx).find("[contents]").unwrap());
        cx.update_window(self.window, |_, window, cx| {
            editor.update(cx, |editor, cx| {
                editor.set_selections(vec![line], window, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();
        let at = cx.read(|cx| editor.read(cx).caret_bounds().unwrap().center());
        let at = at + gpui_kit::point(px(30.), px(0.));
        let mut mouse = gpui_kit::VisualTestContext::from_window(self.window, cx);
        mouse.simulate_click(at, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.read(|cx| editor.read(cx).picked_contents().is_some()));
    }

    fn included(&self, purpose: Purpose, cx: &TestAppContext) -> Included {
        cx.read(|cx| {
            let workspace = self.workspace.read(cx);
            workspace.included_parts(purpose, cx).unwrap().0
        })
    }
}

#[gpui_kit::test]
fn the_list_has_the_parts_that_somebody_chooses(cx: &mut TestAppContext) {
    let tour = Tour::open(cx);
    let names = |cx: &TestAppContext| -> Vec<String> {
        let listed = tour.listed(cx).into_iter();
        listed.map(|(_, name, _)| name).collect()
    };
    let has = |cx: &TestAppContext, name: &str| names(cx).iter().any(|one| one == name);
    let before = tour.text(cx);
    assert!(has(cx, "The Numbers") && has(cx, "The Slides"));
    assert!(
        tour.listed(cx)
            .contains(&(1, "Contracts Week".into(), None))
    );
    assert!(tour.listed(cx)[0].2.is_some());

    tour.pick(cx);
    assert_eq!(tour.included(Purpose::Contents, cx), Included::WholeFolio);
    let include = |cx: &mut TestAppContext, included| {
        update(cx, tour.window, &tour.workspace, |workspace, window, cx| {
            workspace.include(Purpose::Contents, included, window, cx);
        });
        tour.settle(cx);
    };
    include(cx, Included::OnlyDocuments);
    assert_eq!(
        tour.text(cx),
        before.replace("[contents]", "[contents] {only=documents}")
    );
    assert!(!has(cx, "The Numbers") && !has(cx, "The Slides"));

    for (command, after) in [
        (commands::Undo.boxed_clone(), before.clone()),
        (commands::Redo.boxed_clone(), tour.text(cx)),
    ] {
        cx.update_window(tour.window, |_, window, cx| {
            window.dispatch_action(command, cx)
        })
        .unwrap();
        tour.settle(cx);
        assert_eq!(tour.text(cx), after);
    }

    // One more part is chosen, and what was out stays out.
    let toggle = |cx: &mut TestAppContext, file: &str| {
        update(cx, tour.window, &tour.workspace, |workspace, window, cx| {
            workspace.toggle_part(Purpose::Contents, file, window, cx);
        });
        tour.settle(cx);
    };
    toggle(cx, "slides.fslides");
    assert_eq!(tour.text(cx), before);
    assert_eq!(tour.included(Purpose::Contents, cx), Included::Chosen);
    assert!(!has(cx, "The Numbers") && has(cx, "The Slides"));
    let folio = Folio::open(&tour.path).unwrap();
    let left_out = folio.parts().iter().filter(|part| !part.is_listed());
    let left_out: Vec<_> = left_out.map(|part| part.file()).collect();
    assert_eq!(left_out, ["numbers.fsheet"]);
    toggle(cx, "numbers.fsheet");
    assert_eq!(tour.included(Purpose::Contents, cx), Included::WholeFolio);

    // An entry of a presentation goes to its slide.
    let entry = names(cx)
        .iter()
        .position(|name| name == "Now move things around");
    cx.update(|cx| {
        let view = tour.workspace.read(cx).tabs.get(tour.contents).unwrap();
        let editor = view.read(cx).editor.clone();
        editor.update(cx, |_, cx| {
            cx.emit(folio_editor::EditorEvent::FollowContents(entry.unwrap()));
        });
    });
    cx.run_until_parked();
    cx.read(|cx| {
        let view = tour.workspace.read(cx).tabs.active().unwrap().read(cx);
        assert_eq!(view.document_file().as_deref(), Some("slides.fslides"));
        assert_eq!(view.slide_in_view(), Some((Some(4), 4)));
    });
}

#[gpui_kit::test]
fn the_whole_folio_goes_in_one_pdf_when_somebody_says_so(cx: &mut TestAppContext) {
    let tour = Tour::open(cx);
    let export = |cx: &mut TestAppContext, name: &str| {
        let pdf = tour.path.with_file_name(name);
        // With more than documents in the folio, what goes in is asked first.
        cx.dispatch_action(tour.window, commands::ExportPdf);
        tour.settle(cx);
        update(cx, tour.window, &tour.workspace, |workspace, window, cx| {
            assert!(workspace.send_report().is_some());
            workspace.confirm_send(window, cx);
        });
        cx.simulate_new_path_selection(|_| Some(pdf.clone()));
        cx.run_until_parked();
        let pdf = fs::read(pdf).unwrap();
        let pdf = hayro::hayro_syntax::Pdf::new(pdf).unwrap();
        pdf.pages().len()
    };
    assert_eq!(tour.included(Purpose::Paper, cx), Included::OnlyDocuments);
    let few = export(cx, "Few.pdf");

    update(cx, tour.window, &tour.workspace, |workspace, window, cx| {
        workspace.include(Purpose::Paper, Included::WholeFolio, window, cx);
    });
    tour.settle(cx);
    let listed = tour.listed(cx);
    assert!(listed.iter().all(|(.., page)| page.is_some()), "{listed:?}");
    let page = |name: &str| {
        listed
            .iter()
            .find(|(_, one, _)| one == name)
            .unwrap()
            .2
            .unwrap()
    };
    assert!(page("The Numbers") < page("The Slides"));
    assert_eq!(page("Now move things around"), page("Contracts Week") + 3);
    let all = export(cx, "All.pdf");
    assert_eq!(
        all,
        few + page("Now move things around") + 1 - page("The Numbers")
    );

    // Without the sheet the slides move up.
    update(cx, tour.window, &tour.workspace, |workspace, window, cx| {
        workspace.toggle_part(Purpose::Paper, "numbers.fsheet", window, cx);
    });
    tour.settle(cx);
    assert_eq!(tour.included(Purpose::Paper, cx), Included::Chosen);
    assert_eq!(export(cx, "Some.pdf"), few + 4);
}
