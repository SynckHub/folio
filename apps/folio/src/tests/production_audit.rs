use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    ops::{Range, RangeInclusive},
    path::Path,
    process::Command as Process,
    sync::Arc,
    time::{Duration, Instant},
};

use folio_format::Fields;
use folio_package::{Comment, CommentAnchor, CommentThread, Folio};
use gpui_apple::AppleTextSystem;
use gpui_kit::{
    AppContext, Bounds, EntityInputHandler, HeadlessAppContext, PlatformInput, ScrollDelta,
    ScrollEvent, TestAppContext, TestDispatcher, TouchPhase, WindowHandle, point, px, size,
    test::TestWindowExt,
};

use super::{open_document, open_workspace, update};
use crate::{
    commands::{self, Command},
    documents::Mode,
    history::Repository,
    l10n::tr,
    workspace::{Panel, Workspace},
};
use folio_editor::Selection;

const PAGES: usize = 300;
const CLAUSES: usize = 7;
const FILE_SAMPLES: usize = 21;
const FRAME_SAMPLES: usize = 100;
const MEMBERS: usize = 5;
const MEMBER_PAGES: usize = PAGES / MEMBERS;
const MODES: [(Mode, Command, &str); 2] = [
    (Mode::RichText, Command::ShowRichText, "Rich Text"),
    (Mode::PlainText, Command::ShowPlainText, "Plain Text"),
];
const CONDITION: &str = "The parties shall preserve all material records and deliver them to the designated representative promptly after written notice. Each party shall ensure its officers comply with the applicable confidentiality obligations and shall make any further assurances reasonably necessary to give effect to this agreement, subject to the limitations set out in this schedule.";

fn schedules(pages: RangeInclusive<usize>, edited: bool) -> (String, usize) {
    let mut source = String::new();
    let mut edits = 0;
    let first = *pages.start();
    for page in pages {
        if page > first {
            source.push_str("[page break]\n");
        }
        writeln!(
            source,
            "# Schedule {page} {{#schedule-{page}}}\n\n1. Completion terms {{#terms-{page}}}"
        )
        .unwrap();
        for clause in 0..CLAUSES {
            let change = edited && ((page - 1) * CLAUSES + clause).is_multiple_of(20);
            let paragraph = if change {
                edits += 1;
                CONDITION.replacen("designated", "independent", 1)
            } else {
                CONDITION.to_owned()
            };
            let indent = if clause % 2 == 0 { "   " } else { "      " };
            writeln!(source, "{indent}#. Obligation {page}.{clause}. {paragraph}").unwrap();
        }
        writeln!(
            source,
            "\nTerms in [](#terms-{page}) bind {{{{deal.buyer}}}} and {{{{deal.seller}}}}.[footnote: This schedule supplements the duties set out in the completion notice.]\n\n|= Party |= Payment {{align=right}} |\n| {{{{deal.buyer}}}} | On completion |\n| {{{{deal.seller}}}} | Within thirty days |\n"
        )
        .unwrap();
    }
    (source, edits)
}

fn agreement(edited: bool) -> (String, usize) {
    schedules(1..=PAGES, edited)
}

fn agreement_fields() -> Fields {
    Fields::from_json(
        br#"{"deal.buyer":"Northwind Holdings","deal.seller":"Fabrikam Industries","margins":"compact"}"#,
    )
    .unwrap()
}

fn write_agreement(path: &Path, source: &str) -> Folio {
    Folio::create_with_fields(path, source, &agreement_fields(), &[]).unwrap()
}

fn member_agreement(path: &Path) -> Folio {
    let mut folio = Folio::create_named(
        path,
        "Main agreement",
        &schedules(1..=MEMBER_PAGES, false).0,
        &agreement_fields(),
        &[],
        &[],
    )
    .unwrap();
    for index in 1..MEMBERS {
        let first = index * MEMBER_PAGES + 1;
        let (source, _) = schedules(first..=first + MEMBER_PAGES - 1, false);
        folio
            .add_document(&format!("Annex {index}"), source.as_bytes())
            .unwrap();
    }
    folio
}

fn report(label: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let rank = |percent: usize| (samples.len() * percent).div_ceil(100) - 1;
    let ms = |sample: Duration| sample.as_secs_f64() * 1_000.;
    println!(
        "{label}: n={} p50={:.3} ms p95={:.3} ms",
        samples.len(),
        ms(samples[rank(50)]),
        ms(samples[rank(95)])
    );
}

fn offscreen_workspace(path: &Path) -> (HeadlessAppContext, WindowHandle<Workspace>) {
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
            cx.new(|cx| Workspace::new(path.to_owned(), window, cx))
        })
        .unwrap();
    draw(&mut cx, window);
    (cx, window)
}

fn draw(cx: &mut HeadlessAppContext, window: WindowHandle<Workspace>) {
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}

#[test]
#[ignore = "release benchmark on a generated 300-page agreement"]
fn agreement_editor() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let (source, _) = agreement(false);
    write_agreement(&path, &source);
    let path = dunce::canonicalize(path).unwrap();
    let mut opens = Vec::new();
    let mut first_frames = Vec::new();
    let mut ui = None;
    for sample in 0..=FILE_SAMPLES {
        let data = directory.path().join(format!("data-{sample}"));
        let (mut cx, window) = offscreen_workspace(&data);
        let start = Instant::now();
        window
            .update(&mut cx, |workspace, window, cx| {
                workspace.open_path(path.clone(), window, cx);
            })
            .unwrap();
        let open = start.elapsed();
        draw(&mut cx, window);
        let first = start.elapsed();
        let ready = window
            .update(&mut cx, |workspace, _, cx| {
                let view = workspace.tabs.active().unwrap().read(cx);
                assert!(view.mode == Mode::RichText);
                assert_eq!(view.path(), Some(path.as_path()));
                assert_eq!(view.editor.read(cx).snapshot().len(), source.len());
                view.syntax.words
            })
            .unwrap();
        if sample > 0 {
            opens.push(open);
            first_frames.push(first);
        }
        if sample == FILE_SAMPLES {
            println!(
                "Agreement: {ready} editor words, {} source bytes, {} source lines",
                source.len(),
                source.lines().count()
            );
            ui = Some((cx, window));
        }
    }
    report("Open", opens);
    report("Open through first Rich Text frame", first_frames);
    let (mut cx, window) = ui.unwrap();
    editor_frames(&mut cx, window, &source, 150);
    find_frames(&mut cx, window, "", PAGES * CLAUSES);
}

fn editor_frames(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workspace>,
    source: &str,
    schedule: usize,
) {
    let section = source.find(&format!("# Schedule {schedule} ")).unwrap();
    let middle = section + source[section..].find("material records").unwrap();
    for (mode, command, name) in MODES {
        let (editor, changes, anchors) = window
            .update(cx, |workspace, window, cx| {
                workspace.run(command, window, cx);
                let view = workspace.tabs.active().unwrap().read(cx);
                assert!(view.mode == mode);
                let changes = view.review.as_ref().map(|review| review.items.len());
                let editor = view.editor.clone();
                let anchors: BTreeMap<_, _> = editor
                    .read(cx)
                    .comment_ranges()
                    .map(|(id, range)| (id.to_owned(), range))
                    .collect();
                assert_eq!(anchors.len(), view.comments.threads.len());
                editor.update(cx, |editor, cx| {
                    editor.set_selections(vec![Selection::caret(middle)], window, cx);
                });
                (editor, changes, anchors)
            })
            .unwrap();
        draw(cx, window);
        let mut typing = Vec::new();
        for _ in 0..FRAME_SAMPLES {
            let start = Instant::now();
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        editor.replace_text_in_range(None, "x", window, cx);
                    });
                })
                .unwrap();
            draw(cx, window);
            typing.push(start.elapsed());
        }
        let caret = middle + FRAME_SAMPLES;
        let mut typed = source.to_owned();
        typed.insert_str(middle, &"x".repeat(FRAME_SAMPLES));
        window
            .update(cx, |workspace, _, cx| {
                let editor = editor.read(cx);
                assert_eq!(editor.selections(), [Selection::caret(caret)]);
                assert_eq!(editor.bytes(), typed.as_bytes());
                for (id, before) in &anchors {
                    let shift = |offset| offset + usize::from(offset > middle) * FRAME_SAMPLES;
                    assert_eq!(
                        editor.comment_range(id),
                        Some(shift(before.start)..shift(before.end))
                    );
                }
                if let Some(changes) = changes {
                    let view = workspace.tabs.active().unwrap().read(cx);
                    let items = &view.review.as_ref().unwrap().items;
                    assert_eq!(items.len(), changes + 1);
                    assert!(
                        items
                            .iter()
                            .any(|item| item.range.start <= middle && item.range.end >= caret)
                    );
                }
            })
            .unwrap();
        report(&format!("{name} keystroke through frame"), typing);

        let caret_bounds = |cx: &mut HeadlessAppContext| {
            window
                .update(cx, |_, window, cx| {
                    editor.update(cx, |editor, cx| {
                        let offset = editor.snapshot().byte_to_utf16(caret);
                        editor.bounds_for_range(offset..offset, Bounds::default(), window, cx)
                    })
                })
                .unwrap()
        };
        let before = caret_bounds(cx).unwrap();
        let mut scrolling = Vec::new();
        for _ in 0..FRAME_SAMPLES {
            let start = Instant::now();
            window
                .update(cx, |_, window, cx| {
                    window.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: point(px(600.), px(400.)),
                            delta: ScrollDelta::Pixels(point(px(0.), px(-36.))),
                            touch_phase: TouchPhase::Moved,
                            ..Default::default()
                        }),
                        cx,
                    );
                })
                .unwrap();
            draw(cx, window);
            scrolling.push(start.elapsed());
        }
        assert_ne!(caret_bounds(cx), Some(before));
        report(&format!("{name} scroll through frame"), scrolling);
        window
            .update(cx, |_, window, cx| {
                editor.update(cx, |editor, cx| {
                    assert!(editor.replace_source_range(middle..caret, "", window, cx));
                });
            })
            .unwrap();
    }
}

fn find_frames(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workspace>,
    label_prefix: &str,
    matches: usize,
) {
    let tab = window
        .update(cx, |workspace, window, cx| {
            workspace.run(Command::ShowFind, window, cx);
            workspace.tabs.active().unwrap().clone()
        })
        .unwrap();
    let mut finds = Vec::new();
    for sample in 0..=FILE_SAMPLES {
        let query = if sample % 2 == 0 {
            "parties"
        } else {
            "material"
        };
        let start = Instant::now();
        window
            .update(cx, |workspace, window, cx| {
                workspace.search_for(query, None, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        draw(cx, window);
        let elapsed = start.elapsed();
        window
            .update(cx, |_, _, cx| {
                assert_eq!(tab.read(cx).find.as_ref().unwrap().matches.len(), matches);
            })
            .unwrap();
        if sample > 0 {
            finds.push(elapsed);
        }
    }
    report(
        &format!("{label_prefix}Find all through result frame"),
        finds,
    );
}

fn offscreen_agreement(path: &Path, data: &Path) -> (HeadlessAppContext, WindowHandle<Workspace>) {
    let path = dunce::canonicalize(path).unwrap();
    let (mut cx, window) = offscreen_workspace(data);
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.open_path(path, window, cx);
        })
        .unwrap();
    draw(&mut cx, window);
    (cx, window)
}

#[test]
#[ignore = "release benchmark on a generated 300-page agreement"]
fn agreement_tracking() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Tracked.folio");
    let (baseline, _) = agreement(false);
    let (source, changes) = agreement(true);
    let mut folio = write_agreement(&path, &baseline);
    let members = folio.documents().to_vec();
    folio
        .create_tracked(
            folio_package::VersionSource::Tracking,
            "Received draft",
            &members,
            &BTreeMap::new(),
            &agreement_fields(),
        )
        .unwrap();
    folio.write_main_text(source.as_bytes()).unwrap();

    let (mut cx, window) = offscreen_agreement(&path, &directory.path().join("data"));
    window
        .update(&mut cx, |workspace, _, cx| {
            let view = workspace.tabs.active().unwrap().read(cx);
            assert!(view.tracking.is_some());
            assert_eq!(view.review.as_ref().unwrap().items.len(), changes);
            assert_eq!(changes, 105);
        })
        .unwrap();
    editor_frames(&mut cx, window, &source, 150);
    for (mode, command, name) in MODES {
        window
            .update(&mut cx, |workspace, window, cx| {
                workspace.run(command, window, cx);
                let view = workspace.tabs.active().unwrap().read(cx);
                assert!(view.mode == mode);
                assert_eq!(view.review.as_ref().unwrap().items.len(), changes);
            })
            .unwrap();
        find_frames(&mut cx, window, &format!("{name} "), PAGES * CLAUSES);
    }
}

#[test]
#[ignore = "release benchmark on five open members of a generated 300-page agreement"]
fn agreement_members() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Members.folio");
    let folio = member_agreement(&path);
    let documents: Vec<_> = folio
        .documents()
        .iter()
        .map(|member| folio_format::parse(&folio.document_text(member.file()).unwrap()))
        .collect();
    let print_input: Vec<_> = folio
        .documents()
        .iter()
        .zip(&documents)
        .map(|(member, document)| (Some(member.file()), document))
        .collect();
    let layout = folio_print::layout_documents(&print_input, &folio).unwrap();
    assert_eq!(layout.page_count(), PAGES);
    assert!(
        layout.diagnostics().is_empty(),
        "{:?}",
        layout.diagnostics()
    );
    drop(layout);

    let path = dunce::canonicalize(path).unwrap();
    let mut opens: [Vec<Duration>; MEMBERS] = std::array::from_fn(|_| Vec::new());
    let mut ui = None;
    for sample in 0..=FILE_SAMPLES {
        let (mut cx, window) =
            offscreen_workspace(&directory.path().join(format!("data-{sample}")));
        for (index, member) in folio.documents().iter().enumerate() {
            let start = Instant::now();
            window
                .update(&mut cx, |workspace, window, cx| {
                    if index == 0 {
                        workspace.open_path(path.clone(), window, cx);
                    } else {
                        let tab = workspace
                            .open_folio_document(&path, member.file(), window, cx)
                            .unwrap();
                        workspace.activate(tab, window, cx);
                    }
                })
                .unwrap();
            draw(&mut cx, window);
            let elapsed = start.elapsed();
            window
                .update(&mut cx, |workspace, _, cx| {
                    assert_eq!(workspace.tabs.entries().len(), index + 1);
                    let view = workspace.tabs.active().unwrap().read(cx);
                    assert_eq!(view.document_file().as_deref(), Some(member.file()));
                    assert!(view.mode == Mode::RichText);
                    assert_eq!(
                        view.editor.read(cx).bytes(),
                        documents[index].source().as_bytes()
                    );
                })
                .unwrap();
            if sample > 0 {
                opens[index].push(elapsed);
            }
        }
        if sample == FILE_SAMPLES {
            ui = Some((cx, window));
        }
    }
    for (member, samples) in folio.documents().iter().zip(opens) {
        report(
            &format!("Open {} through first Rich Text frame", member.name()),
            samples,
        );
    }
    let (mut cx, window) = ui.unwrap();
    let mut switches = Vec::new();
    for sample in 0..=FILE_SAMPLES {
        let index = sample % MEMBERS;
        let start = Instant::now();
        window
            .update(&mut cx, |workspace, window, cx| {
                let tab = workspace.tabs.entries()[index].entity_id();
                workspace.activate(tab, window, cx);
            })
            .unwrap();
        draw(&mut cx, window);
        let elapsed = start.elapsed();
        window
            .update(&mut cx, |workspace, _, cx| {
                let view = workspace.tabs.active().unwrap().read(cx);
                assert_eq!(
                    view.document_file().as_deref(),
                    Some(folio.documents()[index].file())
                );
            })
            .unwrap();
        if sample > 0 {
            switches.push(elapsed);
        }
    }
    report("Switch open members through frame", switches);
    window
        .update(&mut cx, |workspace, window, cx| {
            let tab = workspace.tabs.entries()[MEMBERS - 1].entity_id();
            workspace.activate(tab, window, cx);
        })
        .unwrap();
    editor_frames(&mut cx, window, documents.last().unwrap().source(), 270);
}

#[test]
#[ignore = "release benchmark on a generated 300-page agreement with comments"]
fn agreement_comments() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Comments.folio");
    let (source, _) = agreement(false);
    let threads: Vec<_> = source
        .match_indices("# Schedule ")
        .map(|(offset, _)| {
            let end = offset + source[offset..].find(" {#").unwrap();
            let anchor = CommentAnchor::at(&source, offset + 2..end).unwrap();
            let comment = Comment::new("Counsel".into(), "Review this schedule.".into()).unwrap();
            CommentThread::new(anchor, comment).unwrap()
        })
        .collect();
    assert_eq!(threads.len(), PAGES);
    let folio =
        Folio::create_with_comments(&path, &source, &agreement_fields(), &[], &threads).unwrap();
    let id = folio.documents()[0].id();
    let (mut cx, window) = offscreen_agreement(&path, &directory.path().join("data"));
    editor_frames(&mut cx, window, &source, 150);
    window
        .update(&mut cx, |workspace, window, cx| {
            workspace.run(Command::ShowRichText, window, cx);
        })
        .unwrap();
    draw(&mut cx, window);

    let offset = source.find("Completion terms").unwrap();
    let mut amended = source.clone();
    amended.insert_str(offset, "Amended ");
    let mut panels = Vec::new();
    let mut saves = Vec::new();
    for sample in 0..=FILE_SAMPLES {
        let start = Instant::now();
        window
            .update(&mut cx, |workspace, window, cx| {
                workspace.run(Command::ShowComments, window, cx);
            })
            .unwrap();
        draw(&mut cx, window);
        let panel = start.elapsed();
        let insert = sample % 2 == 0;
        window
            .update(&mut cx, |workspace, window, cx| {
                assert!(workspace.panel_visible(Panel::Comments, cx));
                workspace.run(Command::ShowComments, window, cx);
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    let (range, text) = if insert {
                        (offset..offset, "Amended ")
                    } else {
                        (offset..offset + "Amended ".len(), "")
                    };
                    assert!(editor.replace_source_range(range, text, window, cx));
                });
            })
            .unwrap();
        draw(&mut cx, window);

        let start = Instant::now();
        window
            .update(&mut cx, |workspace, window, cx| {
                workspace.run(Command::Save, window, cx);
            })
            .unwrap();
        let save = start.elapsed();
        let saved = Folio::open(&path).unwrap();
        let expected = if insert { &amended } else { &source };
        assert_eq!(&saved.main_text().unwrap(), expected);
        let comments = saved.comments(id).unwrap();
        assert_eq!(comments.len(), PAGES);
        for (saved, original) in comments.iter().zip(&threads) {
            let shift = |at| at + usize::from(insert && at > offset) * "Amended ".len();
            let range = shift(original.anchor.start)..shift(original.anchor.end);
            assert_eq!(saved.id, original.id);
            assert_eq!(saved.comments, original.comments);
            assert_eq!(saved.anchor, CommentAnchor::at(expected, range).unwrap());
        }
        if sample > 0 {
            panels.push(panel);
            saves.push(save);
        }
    }
    report("Open Comments panel through first frame", panels);
    report("Save dirty package with 300 comments", saves);
}

#[test]
#[ignore = "release benchmark on an earlier version of one agreement member"]
fn agreement_member_history() {
    let directory = tempfile::tempdir().unwrap();
    let repo = fs::canonicalize(directory.path()).unwrap().join("repo");
    fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "--quiet"][..],
        &["config", "user.name", "Benchmark"],
        &["config", "user.email", "benchmark@example.test"],
    ] {
        let output = Process::new("git")
            .current_dir(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
    }
    let path = repo.join("Agreement.folio");
    let mut folio = member_agreement(&path);
    assert!(Repository::Git.commit(&path, "Received draft").unwrap());
    let mut members = folio.documents().to_vec();
    members.rotate_right(1);
    let file = "payment-schedule.fdoc";
    let mut annex = serde_json::to_value(&members[0]).unwrap();
    annex["file"] = file.into();
    members[0] = serde_json::from_value(annex).unwrap();
    members[0].rename("Payment Schedule").unwrap();
    let (source, changes) = schedules(PAGES - MEMBER_PAGES + 1..=PAGES, true);
    assert_eq!(changes, MEMBER_PAGES * CLAUSES / 20);
    folio
        .write_documents(&members, &[(file, source.as_bytes())], None)
        .unwrap();
    assert!(Repository::Git.commit(&path, "Revised draft").unwrap());

    let cx = &mut TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        Some("agreement_member_history"),
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| crate::preferences::register_fonts(cx).unwrap());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let active = update(cx, window, &workspace, |workspace, window, cx| {
        let mut active = None;
        for member in &members {
            let id = workspace
                .open_folio_document(&path, member.file(), window, cx)
                .unwrap();
            if member.file() == file {
                active = Some(id);
            }
        }
        assert_eq!(workspace.tabs.entries().len(), MEMBERS);
        let active = active.unwrap();
        workspace.activate(active, window, cx);
        active
    });
    let mut compares = Vec::new();
    for sample in 0..=FILE_SAMPLES {
        cx.dispatch_action(window, commands::ShowHistory);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // Version index 1 is the received draft, preceding the current HEAD.
            window.click(("history-version-actions", 1_usize), cx);
            window.render_frame(cx);
        })
        .unwrap();

        let start = Instant::now();
        cx.update_window(window, |_, window, cx| {
            let mut menu = window.within("popup-menu");
            let item = menu
                .find_by_label(&tr("history-compare"))
                .path()
                .last()
                .unwrap()
                .clone();
            menu.click(item, cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.simulate_prompt_answer(&tr("review-direction-baseline"));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let elapsed = start.elapsed();
        cx.read(|cx| {
            let workspace = workspace.read(cx);
            assert!(workspace.panel_visible(Panel::Review, cx));
            assert_eq!(workspace.tabs.active_id(), Some(active));
            let view = workspace.tabs.active().unwrap().read(cx);
            assert_eq!(view.document_file().as_deref(), Some(file));
            assert_eq!(view.editor.read(cx).bytes(), source.as_bytes());
            assert!(view.review_notes.package.names && view.review_notes.package.order);
            let items = &view.review.as_ref().unwrap().items;
            assert_eq!(items.len(), changes);
            assert!(items.iter().all(|item| {
                item.before.as_ref().unwrap().contains("designated")
                    && item.after.as_ref().unwrap().contains("independent")
            }));
        });
        cx.dispatch_action(window, commands::StopComparing);
        if sample > 0 {
            compares.push(elapsed);
        }
    }
    report("Compare earlier Annex 4 through Review frame", compares);
}

#[test]
#[ignore = "release benchmark on a generated 300-page agreement"]
fn agreement_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Agreement.folio");
    let returned = directory.path().join("Returned.folio");
    let (source, _) = agreement(false);
    let (edited, edits) = agreement(true);
    assert_eq!(edits * 20, PAGES * CLAUSES);
    let package = write_agreement(&path, &source);
    package
        .save_copy(
            &returned,
            Some(("text.fdoc", edited.as_bytes(), package.fields().unwrap())),
        )
        .unwrap();
    let layout = folio_print::layout(&folio_format::parse(&source), &package).unwrap();
    assert_eq!(layout.page_count(), PAGES);
    assert!(
        layout.diagnostics().is_empty(),
        "{:?}",
        layout.diagnostics()
    );
    drop(layout);
    let cx = &mut TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        Some("agreement_files"),
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| crate::preferences::register_fonts(cx).unwrap());
    let (window, workspace) = open_workspace(cx, &directory.path().join("data"));
    let path = dunce::canonicalize(path).unwrap();
    open_document(cx, window, &workspace, &path);

    let mut compares = Vec::new();
    let mut saves = Vec::new();
    let mut pdfs = Vec::new();
    let mut words = Vec::new();
    let pdf = directory.path().join("Export.pdf");
    let word = directory.path().join("Export.docx");
    for sample in 0..=FILE_SAMPLES {
        let start = Instant::now();
        cx.dispatch_action(window, commands::CompareFile);
        cx.simulate_path_prompt_response(|_| Some(vec![returned.clone()]));
        cx.run_until_parked();
        cx.simulate_prompt_answer(&tr("review-direction-proposal"));
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let compare = start.elapsed();
        cx.read(|cx| {
            let view = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert_eq!(view.review.as_ref().unwrap().items.len(), edits);
        });
        cx.dispatch_action(window, commands::StopComparing);

        let start = Instant::now();
        cx.dispatch_action(window, commands::ExportPdf);
        cx.simulate_new_path_selection(|_| Some(pdf.clone()));
        cx.run_until_parked();
        let pdf_time = start.elapsed();
        assert_eq!(&fs::read(&pdf).unwrap()[..5], b"%PDF-");

        let start = Instant::now();
        cx.dispatch_action(window, commands::ExportWord);
        cx.simulate_new_path_selection(|_| Some(word.clone()));
        cx.run_until_parked();
        let word_time = start.elapsed();
        assert_eq!(&fs::read(&word).unwrap()[..4], b"PK\x03\x04");
        fs::remove_file(&pdf).unwrap();
        fs::remove_file(&word).unwrap();

        // A dirty save must write a changed ZIP. Restore the original text
        // before the next comparison, outside the timed interval.
        let edit = |cx: &mut TestAppContext, range: Range<usize>, text: &str| {
            update(cx, window, &workspace, |workspace, window, cx| {
                let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                editor.update(cx, |editor, cx| {
                    assert!(editor.replace_source_range(range, text, window, cx));
                });
            });
        };
        let offset = source.find("Completion terms").unwrap();
        edit(cx, offset..offset, "Amended ");
        let start = Instant::now();
        cx.dispatch_action(window, commands::Save);
        cx.run_until_parked();
        let save = start.elapsed();
        assert!(
            Folio::open(&path)
                .unwrap()
                .main_text()
                .unwrap()
                .contains("Amended Completion terms")
        );
        edit(cx, offset..offset + "Amended ".len(), "");
        cx.dispatch_action(window, commands::Save);
        cx.run_until_parked();
        assert_eq!(Folio::open(&path).unwrap().main_text().unwrap(), source);

        if sample > 0 {
            compares.push(compare);
            saves.push(save);
            pdfs.push(pdf_time);
            words.push(word_time);
        }
    }
    report(
        "Compare returned 5%-edited file through review frame",
        compares,
    );
    report("Save dirty package", saves);
    report("Export PDF", pdfs);
    report("Export Word", words);
}
