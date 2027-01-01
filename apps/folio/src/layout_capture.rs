use gpui_kit::{Context, Window};

use shell::{agent::ChatWorkspace as _, ribbon::CaptureMenu};

use crate::{
    commands::Command,
    sending::Format,
    whole_folio::{Included, Purpose},
    workspace::Workspace,
};

#[cfg(all(target_os = "macos", feature = "layout-capture"))]
pub(super) struct SpellingCapture;

#[cfg(all(target_os = "macos", feature = "layout-capture"))]
impl gpui_kit::Global for SpellingCapture {}

/// What waits for the next frame is done before the picture.
#[cfg(all(target_os = "macos", feature = "layout-capture"))]
struct EveryFrame;

#[cfg(all(target_os = "macos", feature = "layout-capture"))]
impl gpui_kit::Global for EveryFrame {}

/// Clicks for when the window is drawn: how many at once, and where. Keys are in between.
#[cfg(all(target_os = "macos", feature = "layout-capture"))]
#[derive(Default)]
struct Clicks(Vec<Input>);

#[cfg(all(target_os = "macos", feature = "layout-capture"))]
enum Input {
    Click(gpui_kit::MouseButton, usize, f32, f32),
    Keys(String),
    /// From one place to another, where the mouse is let go or not.
    Drag([f32; 4], bool),
    Say(gpui_kit::WeakEntity<Workspace>, String),
}

#[cfg(all(target_os = "macos", feature = "layout-capture"))]
impl gpui_kit::Global for Clicks {}

pub(super) fn stage(
    scene: &str,
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match scene {
        #[cfg(all(target_os = "macos", feature = "layout-capture"))]
        "spelling-languages" => {
            assert_eq!(workspace.tabs.entries().len(), 2, "open two agreements");
            cx.set_global(SpellingCapture);
        }
        "ribbon-home" | "ribbon-home-menu" | "ribbon-dark" => {
            if scene == "ribbon-home-menu" {
                cx.set_global(CaptureMenu("ribbon-alignment"));
            }
        }
        "ribbon-insert" => workspace.run(Command::ShowInsertRibbon, window, cx),
        "insert-header" => {
            workspace.run(Command::ShowInsertRibbon, window, cx);
            cx.set_global(CaptureMenu("header-and-footer"));
        }
        "insert-field" | "insert-date" | "insert-symbol" | "edit-header" => {
            workspace.run(Command::ShowInsertRibbon, window, cx);
            let command = match scene {
                "insert-field" => Command::InsertField,
                "insert-date" => Command::InsertDate,
                "insert-symbol" => Command::InsertSymbol,
                _ => Command::EditHeader,
            };
            workspace.run(command, window, cx);
        }
        "ribbon-format" => workspace.run(Command::ShowFormatRibbon, window, cx),
        "home-context" => cx.set_global(CaptureMenu("home-context")),
        "ribbon-review" => {
            workspace.run(Command::ShowReviewRibbon, window, cx);
            workspace.run(Command::ToggleReview, window, cx);
        }
        "terms" => {
            workspace.run(Command::ShowReviewRibbon, window, cx);
            workspace.stage_terms_capture(window, cx);
        }
        "comments" => {
            workspace.run(Command::ShowReviewRibbon, window, cx);
            workspace.run(Command::ShowComments, window, cx);
            if let Some(tab) = workspace.tabs.active() {
                let editor = tab.read(cx).editor.clone();
                let text = editor.read(cx).snapshot().text();
                if let Some(at) = text.find("all issued shares") {
                    editor.update(cx, |editor, cx| {
                        editor.set_selections(
                            vec![folio_editor::Selection::caret(at + 4)],
                            window,
                            cx,
                        );
                    });
                }
            }
        }
        "selection-toolbar" | "selection-keyboard" => {
            workspace.stage_template_capture("Share Purchase Agreement.folio", window, cx);
            let tab = workspace.tabs.active().expect("selection capture document");
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let text = editor.snapshot().text();
                let words = "agree to sell";
                let at = text.find(words).expect("selection capture text");
                let selection = folio_editor::Selection {
                    anchor: at,
                    head: at + words.len(),
                };
                editor.set_selections(vec![selection], window, cx);
                if scene == "selection-toolbar" {
                    editor.feedback_pointer_selection(cx);
                }
            });
        }
        "number-toolbar" | "number-toolbar-heading" => {
            let tab = workspace.tabs.active().expect("number capture document");
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let numbers: Vec<_> = editor
                    .snapshot()
                    .text()
                    .match_indices("#. ")
                    .map(|(at, _)| at + 3)
                    .collect();
                let index = if scene == "number-toolbar" { 2 } else { 0 };
                editor.feedback_pick_number(numbers[index], window, cx);
            });
        }
        // The list of the open folio, what it can have, and what a PDF can.
        "contents-toolbar" | "contents-include" | "send-parts" => {
            let root = workspace.tabs.active().unwrap().read(cx).folio_path();
            let root = root.expect("a folio to capture");
            assert!(workspace.go_to_contents(&root, window, cx));
            workspace.stage_pages_capture(cx);
            if scene == "send-parts" {
                let (paper, all) = (Purpose::Paper, Included::WholeFolio);
                workspace.include(paper, all, window, cx);
                workspace.stage_send_capture(Format::Pdf, window, cx);
                return;
            }
            let tab = workspace.tabs.active().expect("the contents");
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| editor.feedback_pick_contents(window, cx));
            if scene == "contents-include" {
                cx.set_global(CaptureMenu("contents-include"));
            }
        }
        "footnote" => {
            workspace.run(Command::ShowInsertRibbon, window, cx);
            let tab = workspace.tabs.active().expect("footnote capture document");
            tab.update(cx, |view, cx| {
                let note = view.syntax.document.footnotes().next().expect("a footnote");
                let place = note.span();
                let editor = view.editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.set_selections(
                        vec![folio_editor::Selection::caret(place.end)],
                        window,
                        cx,
                    );
                });
                view.open_footnote(place, window, cx);
            });
        }
        // The open folio, with the page numbers a pause in typing brings.
        "pages" => workspace.stage_pages_capture(cx),
        // The open folio beside its printed pages, or its printed pages alone.
        "output-beside" | "output-beside-plain" | "output-narrow" | "output-window" => {
            if workspace.tabs.active().is_none() {
                workspace.stage_template_capture("Share Purchase Agreement.folio", window, cx);
            }
            if scene == "output-beside-plain" {
                workspace.run(Command::ShowPlainText, window, cx);
            }
            workspace.run(
                match scene {
                    "output-window" => Command::ExpandOutput,
                    _ => Command::ToggleOutput,
                },
                window,
                cx,
            );
            let tab = workspace.tabs.active().expect("output capture").clone();
            let mut room = window.viewport_size();
            room.width = workspace.document_width(window, cx);
            tab.update(cx, |tab, cx| tab.stage_output_capture(room, window, cx));
        }
        "ribbon-view" => {
            workspace.run(Command::ShowViewRibbon, window, cx);
            if workspace
                .tabs
                .active()
                .is_some_and(|tab| !tab.read(cx).show_markup)
            {
                workspace.run(Command::ToggleMarkup, window, cx);
            }
        }
        "output-page" | "output-lines" => {
            workspace.run(Command::ToggleOutput, window, cx);
            cx.set_global(CaptureMenu(match scene {
                "output-page" => "output-page",
                _ => "properties-line-numbers",
            }));
        }
        "ribbon-file" => workspace.run(Command::ShowFileRibbon, window, cx),
        "ribbon-narrow" => {
            workspace.run(Command::ShowOutline, window, cx);
            workspace.run(Command::ShowFileRibbon, window, cx);
            cx.set_global(CaptureMenu("ribbon-overflow"));
        }
        "home-light" | "home-dark" | "start" | "start-narrow" => {}
        "fonts-rich" => workspace.run(Command::ShowRichText, window, cx),
        "fonts-plain" => workspace.run(Command::ShowPlainText, window, cx),
        "fonts-settings" => workspace.run(Command::Settings, window, cx),
        "settings-appearance" | "settings-writing" | "settings-panels" | "settings-shortcuts" => {
            workspace.run(Command::Settings, window, cx);
            let page = match scene {
                "settings-appearance" => "appearance",
                "settings-writing" => "writing",
                "settings-shortcuts" => "shortcuts",
                _ => "panels",
            };
            if let Some(crate::workspace::Overlay::Settings(view)) = &mut workspace.overlay {
                view.show(page);
            }
        }
        "ready-to-send" => workspace.stage_send_capture(Format::Word, window, cx),
        "insert" => workspace.run(Command::ShowInsertRibbon, window, cx),
        "collapsed-ribbon" => workspace.run(Command::ToggleRibbon, window, cx),
        "explorer-and-outline" => {
            workspace.run(Command::ShowContents, window, cx);
            workspace.run(Command::ShowOutline, window, cx);
        }
        "field-types-editing" | "field-types-rename" | "field-types-uses" => {
            workspace.stage_field_types_capture(scene, window, cx);
        }
        "fields-table" | "fields-editing" | "fields-explorer" => {
            if scene == "fields-explorer" {
                workspace.run(Command::ShowContents, window, cx);
            }
            workspace.run(Command::ShowFields, window, cx);
            if scene == "fields-editing" {
                workspace.begin_field_edit(Some("1 December 2026"), window, cx);
            }
        }
        "explorer-tree"
        | "explorer-hover"
        | "explorer-image"
        | "explorer-properties"
        | "explorer-menu"
        | "explorer-dark" => {
            workspace.stage_explorer_capture(scene, window, cx);
        }
        "explorer-actions-new" | "explorer-actions-open" => {
            workspace.show_contents(window, cx);
            cx.set_global(CaptureMenu(if scene == "explorer-actions-new" {
                "explorer-new"
            } else {
                "explorer-open"
            }));
        }
        "explorer-folder" | "explorer-single" => workspace.run(Command::ShowContents, window, cx),
        "new-folio" => workspace.stage_new_folio_capture(window, cx),
        "rich-tables-rest"
        | "rich-tables-editing"
        | "rich-tables-insert"
        | "rich-tables-column"
        | "rich-tables-plain"
        | "rich-tables-print" => {
            if workspace.tabs.active().is_none() {
                workspace.stage_template_capture("Share Purchase Agreement.folio", window, cx);
            }
            let tab = workspace.tabs.active().expect("capture template").clone();
            workspace.run(Command::ShowContents, window, cx);
            if scene == "rich-tables-plain" {
                workspace.run(Command::ShowPlainText, window, cx);
            }
            if scene == "rich-tables-print" {
                workspace.run(Command::ExpandOutput, window, cx);
            }
            if !matches!(scene, "rich-tables-rest" | "rich-tables-print") {
                let editor = tab.read(cx).editor.clone();
                editor.update(cx, |editor, window_cx| {
                    let source = editor.snapshot().text();
                    let at = match scene {
                        "rich-tables-column" => source.find("[[seller.Shares]]").unwrap(),
                        "rich-tables-plain" => source.find("| Seller").unwrap(),
                        _ => source.find("Ordinary").unwrap() + 4,
                    };
                    editor.set_selections(
                        vec![folio_editor::Selection::caret(at)],
                        window,
                        window_cx,
                    );
                });
            }
            workspace.focus_document(window, cx);
            if matches!(scene, "rich-tables-insert" | "rich-tables-column") {
                workspace.run(Command::ShowTableRibbon, window, cx);
                if scene == "rich-tables-insert" {
                    cx.set_global(CaptureMenu("table-menu-insert"));
                } else {
                    workspace.run(Command::TableSelectColumn, window, cx);
                }
            }
        }
        "template-spa" | "template-minutes" | "template-tour" => {
            workspace.stage_template_capture(
                match scene {
                    "template-spa" => "Share Purchase Agreement.folio",
                    "template-tour" => "Tour of Folio.folio",
                    _ => "Board Minutes.folio",
                },
                window,
                cx,
            );
            if scene == "template-tour" {
                workspace.run(Command::ToggleOutput, window, cx);
            }
            if scene == "template-minutes" {
                workspace.run(Command::ExpandOutput, window, cx);
                for _ in 0..3 {
                    workspace.run(Command::ZoomOut, window, cx);
                }
            }
        }
        "folio-documents"
        | "folio-dragging"
        | "folio-renaming"
        | "folio-untitled"
        | "folio-untitled-2"
        | "folio-two-documents-tabs" => {
            workspace.stage_document_rows_capture(scene, window, cx);
        }
        "folio-icon" => workspace.stage_folio_icon_capture(window, cx),
        "search" => {
            workspace.run(Command::SearchWorkspace, window, cx);
            workspace.search_for("confidential", None, window, cx);
        }
        "design-system-search" => {
            workspace.run(Command::ShowFind, window, cx);
            workspace.search_for("confidential", None, window, cx);
        }
        "folding-hover" | "folding-chevron" | "folding-signatures" | "folding-drag" => {
            let tab = workspace
                .tabs
                .active()
                .expect("Share Purchase Agreement tab");
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let source = editor.snapshot().text();
                let signatures = source.find("## Signatures").expect("Signatures heading");
                let above = source
                    .find("#. **Warranties and disclosure**")
                    .expect("Warranties and disclosure clause");
                editor.feedback_scroll_to_line(above, cx);
                match scene {
                    "folding-hover" => editor.feedback_hover_row(signatures, cx),
                    "folding-chevron" => editor.feedback_fold_chevron(signatures, cx),
                    "folding-signatures" => editor.feedback_fold_line(signatures, window, cx),
                    "folding-drag" => {
                        let notices = source
                            .find("#. **Notices and governing law**")
                            .expect("Notices and governing law clause");
                        editor.feedback_fold_line(notices, window, cx);
                        editor.feedback_drag_row(notices, signatures, cx);
                    }
                    _ => unreachable!(),
                }
            });
        }
        "history-right" => {
            workspace.run(Command::ShowHistory, window, cx);
            workspace.stage_history_capture(cx);
        }
        "agent-empty" => workspace.run(Command::ShowAgent, window, cx),
        "agent-parts" => {
            stage_agent(workspace, true, window, cx);
            stage_parts(workspace, window, cx);
        }
        "agent-proposals" => stage_agent(workspace, false, window, cx),
        "agent-working" => stage_agent(workspace, true, window, cx),
        "agent-model" => {
            cx.set_global(CaptureMenu("agent-model"));
            stage_agent(workspace, true, window, cx);
        }
        "agent-none" | "settings-assistants" => {
            {
                use shell::agent::{Problem, Provider};
                let assistants = cx.global_mut::<shell::agent::Assistants>();
                assistants.set(Provider::Claude, Err(Problem::SignedOut));
                assistants.set(Provider::ChatGpt, Err(Problem::NotInstalled));
            }
            crate::other_agents::OtherAgents::stage(cx);
            if scene == "agent-none" {
                workspace.run(Command::ShowAgent, window, cx);
            } else {
                workspace.show_settings(shell::settings_view::ASSISTANTS, window, cx);
            }
        }
        "review-references" => {
            let staged = crate::documents::StagedFolio::from_version(
                b"# Payment terms\n\n#. **Payment** {#payment start=5}\n   #. Payment is due at completion.\n\nSee clause [](#payment) and the [payment schedule](#schedule).\n",
                false,
                &workspace.recovery_directory(),
            )
            .expect("stage the reference fixture");
            workspace
                .open_staged_folio(staged, None, window, cx)
                .expect("open the reference fixture");
            workspace.run(Command::CheckNumbering, window, cx);
        }
        "outline-right" => workspace.run(Command::ShowOutline, window, cx),
        "review-right" | "tracking-redline" | "tracking-review" | "tracking-dark" => {
            if scene == "review-right" {
                workspace.run(Command::ShowContents, window, cx);
            } else {
                workspace.run(Command::TrackChanges, window, cx);
            }
            let tab = workspace.tabs.active().expect("capture document");
            let editor = tab.read(cx).editor.clone();
            editor.update(cx, |editor, cx| {
                let source = editor.snapshot().text();
                let edits = [
                    ("share information", "exchange confidential information"),
                    ("They agree to protect", "Each party agrees to safeguard"),
                ];
                for (before, after) in edits.into_iter().rev() {
                    let start = source.find(before).expect("Mutual NDA capture fixture");
                    editor.replace_source_range(start..start + before.len(), after, window, cx);
                }
            });
            match scene {
                "review-right" => workspace.run(Command::CompareLastSave, window, cx),
                "tracking-review" => {
                    workspace.tabs.active().unwrap().update(cx, |document, cx| {
                        document.commit_field(
                            "agreement.purpose",
                            "Assess a proposed collaboration",
                            cx,
                        );
                    });
                    workspace.run(Command::ShowReviewRibbon, window, cx);
                    workspace.run(Command::ToggleReview, window, cx);
                }
                _ => {}
            }
        }
        "dark" => {
            workspace.run(Command::ShowContents, window, cx);
            workspace.run(Command::ShowOutline, window, cx);
        }
        // The parts and commands that the scene names, one after the other.
        _ if scene.starts_with("steps ") => {
            let tab = workspace.tabs.active().map(|tab| tab.read(cx));
            if let Some(root) = tab.and_then(|tab| tab.folio_path()) {
                workspace.expand_package(&root, cx);
            }
            for step in scene.split(' ').skip(1) {
                if let Some(file) = step.strip_prefix("sheet=") {
                    let tab = workspace.tabs.active().expect("an open document");
                    let root = tab.read(cx).folio_path().expect("a folio");
                    workspace.open_sheet(&root, file, window, cx);
                } else if let Some(folder) = step.strip_prefix("folder=") {
                    workspace.open_path(folder.into(), window, cx);
                } else if let Some((_kind, _at)) = step
                    .split_once('=')
                    .filter(|(kind, _)| ["point", "click", "twice", "right"].contains(kind))
                {
                    #[cfg(all(target_os = "macos", feature = "layout-capture"))]
                    {
                        let (x, y) = _at.split_once(',').expect("a place");
                        let at = (x.parse().unwrap(), y.parse().unwrap());
                        let count = match _kind {
                            "point" => 0,
                            "twice" => 2,
                            _ => 1,
                        };
                        let button = match _kind {
                            "right" => gpui_kit::MouseButton::Right,
                            _ => gpui_kit::MouseButton::Left,
                        };
                        let click = Input::Click(button, count, at.0, at.1);
                        cx.default_global::<Clicks>().0.push(click);
                    }
                } else if let Some(_keys) = step.strip_prefix("keys=") {
                    // `keys=alt,h,enter`
                    #[cfg(all(target_os = "macos", feature = "layout-capture"))]
                    cx.default_global::<Clicks>()
                        .0
                        .push(Input::Keys(_keys.to_owned()));
                } else if let Some((_kind, _way)) = step
                    .split_once('=')
                    .filter(|(kind, _)| ["drag", "hold"].contains(kind))
                {
                    // `drag=x,y,x,y`, and `hold=` for a picture before the mouse is let go.
                    #[cfg(all(target_os = "macos", feature = "layout-capture"))]
                    {
                        let way: Vec<f32> = _way.split(',').map(|n| n.parse().unwrap()).collect();
                        let way = way.try_into().expect("two places");
                        let drag = Input::Drag(way, _kind == "drag");
                        cx.default_global::<Clicks>().0.push(drag);
                    }
                } else if let Some(_words) = step.strip_prefix("say=") {
                    // `say=Dear_Marta` into what is in front, or into what the clicks before it
                    // choose.
                    #[cfg(all(target_os = "macos", feature = "layout-capture"))]
                    {
                        let say = Input::Say(cx.weak_entity(), _words.replace('_', " "));
                        cx.default_global::<Clicks>().0.push(say);
                    }
                } else if step == "update" {
                    let app = std::env::current_exe().expect("this app");
                    workspace.update = Some(crate::restart::Update::at(app));
                } else if step == "spelling" {
                    // The frames that check the spelling run too.
                    #[cfg(all(target_os = "macos", feature = "layout-capture"))]
                    cx.set_global(EveryFrame);
                } else if let Some(width) = step.strip_prefix("width=") {
                    let width = gpui_kit::px(width.parse().expect("a number"));
                    window.resize(gpui_kit::size(width, window.viewport_size().height));
                } else if let Some(height) = step.strip_prefix("height=") {
                    let height = gpui_kit::px(height.parse().expect("a number"));
                    window.resize(gpui_kit::size(window.viewport_size().width, height));
                } else if let Some(menu) = step.strip_prefix("menu=") {
                    cx.set_global(CaptureMenu(String::leak(menu.to_owned())));
                } else if let Some(query) = step.strip_prefix("find=") {
                    workspace.run(Command::SearchWorkspace, window, cx);
                    workspace.search_for(query, None, window, cx);
                } else if let Some(source) = step.strip_prefix("insert=") {
                    workspace.insert_from_sheet(source, window, cx);
                } else if let Some(path) = step.strip_prefix("pdf=") {
                    let (_, pages) = workspace.sheet_for_print(window, cx).expect("a sheet");
                    let layout = pages.layout().expect("its pages");
                    let bytes = layout.pdf_bytes().expect("a PDF");
                    std::fs::write(path, bytes).expect("a place for it");
                } else if let Some(line) = step.strip_prefix("line=") {
                    let editor = workspace.tabs.active().unwrap().read(cx).editor.clone();
                    editor.update(cx, |editor, cx| {
                        let text = editor.snapshot().text();
                        let line: usize = line.parse().expect("a number");
                        let at = text
                            .split_inclusive('\n')
                            .take(line - 1)
                            .map(str::len)
                            .sum();
                        let caret = folio_editor::Selection::caret(at);
                        editor.set_selections(vec![caret], window, cx);
                    });
                } else if let Some(command) = Command::ALL.iter().find(|c| c.name() == step) {
                    workspace.run(*command, window, cx);
                } else {
                    let mut commands = sheet_view::Command::ALL.iter();
                    let command = commands.find(|command| command.name() == step);
                    let command = command.unwrap_or_else(|| panic!("no step {step}"));
                    let view = workspace.active_view().expect("a sheet").clone();
                    view.update(cx, |view, cx| view.run(*command, window, cx));
                }
            }
        }
        _ => panic!("unknown Folio layout scene: {scene}"),
    }
    workspace.finish_explorer_capture();
}

#[cfg(all(target_os = "macos", feature = "layout-capture"))]
pub(super) fn spelling_documents(
    workspace: &Workspace,
    p: crate::palette::Palette,
    cx: &Context<Workspace>,
) -> gpui_kit::AnyElement {
    use gpui_kit::{prelude::*, *};
    use shell::metrics;

    div()
        .size_full()
        .flex()
        .gap(metrics::S4)
        .children(workspace.tabs.entries().iter().map(|tab| {
            let view = tab.read(cx);
            let tag = view
                .field_values(cx)
                .language()
                .expect("agreement language")
                .to_owned();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(Pixels::ZERO)
                .min_h(Pixels::ZERO)
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .px(metrics::S16)
                        .py(metrics::S8)
                        .text_size(metrics::text(cx))
                        .text_color(p.ink)
                        .child(view.title.clone())
                        .child(tag),
                )
                .child(div().flex_1().min_h(Pixels::ZERO).child(tab.clone()))
        }))
        .into_any_element()
}

#[cfg(all(target_os = "macos", feature = "layout-capture"))]
pub(super) fn save_png(path: &std::path::Path, window: &mut Window, cx: &mut gpui_kit::App) {
    window.refresh();
    window.draw(cx).clear(cx);
    if cx.has_global::<SpellingCapture>() || cx.has_global::<EveryFrame>() {
        for _ in 0..8 {
            if window.simulate_next_frame(cx) == 0 {
                break;
            }
            window.refresh();
            window.draw(cx).clear(cx);
        }
    }
    let clicks = &mut cx.default_global::<Clicks>().0;
    if !clicks.is_empty() {
        let (button, count, x, y) = match clicks.remove(0) {
            Input::Click(button, count, x, y) => (button, count, x, y),
            Input::Keys(keys) => {
                let keys: &'static str = keys.leak();
                for key in keys.split(',') {
                    let mut key = match key {
                        // By itself, for the letters of the ribbon.
                        "alt" => gpui_kit::Keystroke {
                            key: key.into(),
                            ..Default::default()
                        },
                        _ => gpui_kit::Keystroke::parse(key).expect("a key"),
                    };
                    if key.key.chars().count() == 1 && !key.modifiers.modified() {
                        key.key_char = Some(key.key.clone());
                    }
                    window.dispatch_keystroke(key, cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                }
                let path = path.to_owned();
                return window.defer(cx, move |window, cx| save_png(&path, window, cx));
            }
            Input::Drag([x, y, to_x, to_y], is_let_go) => {
                use gpui_kit::{
                    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px,
                };
                let button = gpui_kit::MouseButton::Left;
                let (from, to) = (point(px(x), px(y)), point(px(to_x), px(to_y)));
                let down = MouseDownEvent {
                    button,
                    position: from,
                    click_count: 1,
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::MouseDown(down), cx);
                for part in [0.2, 0.6, 1.] {
                    let step = MouseMoveEvent {
                        position: from + (to - from) * part,
                        pressed_button: Some(button),
                        ..Default::default()
                    };
                    window.dispatch_event(PlatformInput::MouseMove(step), cx);
                    window.refresh();
                    window.draw(cx).clear(cx);
                }
                if is_let_go {
                    let up = MouseUpEvent {
                        button,
                        position: to,
                        click_count: 1,
                        ..Default::default()
                    };
                    window.dispatch_event(PlatformInput::MouseUp(up), cx);
                }
                let path = path.to_owned();
                return window.defer(cx, move |window, cx| save_png(&path, window, cx));
            }
            Input::Say(workspace, words) => {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.stage_dictation(&words, window, cx);
                });
                let path = path.to_owned();
                let wait = async move |cx: &mut gpui_kit::AsyncWindowContext| {
                    // The words come, and then a slide is drawn with them.
                    let pause = std::time::Duration::from_millis(300);
                    for _ in 0..3 {
                        cx.background_executor().timer(pause).await;
                        let _ = cx.update(|window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                        });
                    }
                    let _ = cx.update(|window, cx| save_png(&path, window, cx));
                };
                return window.spawn(cx, wait).detach();
            }
        };
        use gpui_kit::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
        window.refresh();
        window.draw(cx).clear(cx);
        let position = gpui_kit::point(gpui_kit::px(x), gpui_kit::px(y));
        let hover = MouseMoveEvent {
            position,
            ..Default::default()
        };
        window.dispatch_event(PlatformInput::MouseMove(hover), cx);
        for click_count in 1..=count {
            let down = MouseDownEvent {
                button,
                position,
                click_count,
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::MouseDown(down), cx);
            let up = MouseUpEvent {
                button,
                position,
                click_count,
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        }
        // What the click asked for is done before the next one.
        let path = path.to_owned();
        if count == 0 {
            // A hint shows after a moment.
            let wait = async move |cx: &mut gpui_kit::AsyncWindowContext| {
                let pause = std::time::Duration::from_secs(2);
                cx.background_executor().timer(pause).await;
                let _ = cx.update(|window, cx| save_png(&path, window, cx));
            };
            return window.spawn(cx, wait).detach();
        }
        return window.defer(cx, move |window, cx| save_png(&path, window, cx));
    }
    window.refresh();
    window.draw(cx).clear(cx);
    if let Err(error) = window
        .render_to_image()
        .and_then(|image| Ok(image.save(path)?))
    {
        eprintln!("Folio capture: {error:#}");
        std::process::exit(1);
    }
    cx.quit();
}

/// An answer with two open suggestions, as an assistant leaves it.
/// A request that added a document and would delete another one.
fn stage_parts(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let talk = workspace.talk().clone();
    let subject = workspace.about(cx).remove(0);
    let root = subject.root.clone().expect("a folio");
    let mut arranged = crate::agent_parts::Arranged::default();
    arranged.begin(&root).unwrap();
    let mut folio = folio_package::Folio::open(&root).unwrap();
    arranged.deletes.push(folio.parts()[0].file().to_owned());
    let added = folio.add_document("Schedule 2", b"").unwrap();
    arranged.added.push(added);
    workspace.changed_folio(&root, &folio, window, cx);
    talk.update(cx, |talk, cx| {
        let told = crate::agent_parts::about("agent-added-document", "Schedule 2");
        // The first one ends the request, and the second what was said meanwhile.
        talk.finish(None, false, window, cx);
        talk.finish(Some(shell::agent::Entry::Activity(told)), false, window, cx)
    });
    workspace.leave_parts(&talk.downgrade(), &subject, arranged);
}

fn stage_agent(
    workspace: &mut Workspace,
    working: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    use crate::agent_ui::Given;
    use shell::agent::{
        Account, Action, Assistant, Assistants, Connected, Event, Level, Model, Provider,
    };

    if workspace.tabs.active().is_none() {
        let staging = crate::documents::StagedFolio::from_template(
            std::path::Path::new("Share Purchase Agreement.folio"),
            &workspace.recovery_directory(),
        )
        .expect("stage the Share Purchase Agreement");
        workspace
            .open_staged_folio(staging, None, window, cx)
            .expect("open the capture template");
    }
    let tab = workspace.tabs.active().expect("capture template").clone();
    let talk = workspace.talk().clone();
    tab.update(cx, |view, cx| {
        let assistant = Assistant {
            provider: Provider::Claude,
            program: "claude".into(),
            tools: "folio".into(),
        };
        let account = Account {
            email: Some("name@example.com".into()),
            plan: Some("max".into()),
        };
        let level = |id: &str| Level {
            id: id.into(),
            name: id.into(),
            detail: String::new(),
        };
        let models = [
            ("opus", "Opus 5.5", "Best for everyday, complex tasks", false),
            ("sonnet", "Sonnet 5.5", "Efficient for routine tasks", false),
            ("claude-opus-5", "Opus 5", "Best for everyday, complex tasks", true),
            ("gpt", "GPT-5.5", "Frontier model for complex work", false),
            ("gpt-mini", "GPT-5.5 mini", "Fast and light", false),
        ]
        .map(|(id, name, detail, earlier)| Model {
            id: id.into(),
            name: name.into(),
            detail: detail.into(),
            default: false,
            earlier,
            efforts: ["low", "medium", "high", "xhigh", "max"].map(level).into(),
            effort: Some("medium".into()),
            speeds: vec![level("fast")],
        });
        let assistants = cx.global_mut::<Assistants>();
            for (provider, id) in [(Provider::Claude, "opus"), (Provider::ChatGpt, "gpt")] {
                let models = models.iter().filter(|model| {
                    model.id.starts_with("gpt") == (provider == Provider::ChatGpt)
                });
                let connected = Connected {
                    assistant: Assistant {
                        provider,
                        ..assistant.clone()
                    },
                    account: account.clone(),
                    models: models
                        .map(|model| Model {
                            default: model.id == id,
                            ..model.clone()
                        })
                        .collect(),
                };
                assistants.set(provider, Ok(connected));
            }
        let snapshot = view.editor.read(cx).snapshot().clone();
        let source = snapshot.text();
        let at = source
            .find("This agreement and any dispute")
            .expect("governing law clause");
        let parent = source
            .find("#. **Notices and governing law**")
            .expect("clause heading");
        view.editor.update(cx, |editor, cx| {
            editor.set_selections(vec![folio_editor::Selection::caret(at)], window, cx);
            editor.feedback_scroll_to_line(parent, cx);
        });
        let context = view.agent_context(cx);
        talk.update(cx, |talk, _| {
            let conversation = &mut talk.conversation;
        conversation.submit(
            "Make the governing law clause English law and add a jurisdiction clause".into(),
            context,
        );
        let step = |id: &str, action| {
            let id = id.to_owned();
            let done = Event::StepDone {
                id: id.clone(),
                problem: None,
            };
            [Event::Step { id, action }, done]
        };
        let steps = [
            Event::Think("**Finding the clause**\n\nThe governing law is a field, and the courts follow in the same sentence.".into()),
        ]
        .into_iter()
        .chain(step("read", Action::Read))
        .chain(step(
            "web",
            Action::SearchWeb("exclusive jurisdiction clause England and Wales".into()),
        ))
        .chain(step("page", Action::ReadPage("https://www.legislation.gov.uk/ukpga".into())))
        .chain(step(
            "edit",
            Action::Replace {
                old: "the laws of {{jurisdiction.law}}".into(),
                new: "English law".into(),
            },
        ));
        for event in steps {
            conversation.take(event);
        }
        conversation.take(Event::Say(
            "Clause 6.2 now applies **English law**, and jurisdiction has a clause of its own:\n\n- the courts of England and Wales\n- exclusive, as before".into(),
        ));
        if working {
            conversation.add("Use the courts of London instead".into(), None);
            talk.scroll.scroll_to_bottom();
        }
        });
        if working {
            return;
        }
        let new = source
            .replace("the laws of {{jurisdiction.law}}", "English law")
            .replace(
                " The courts of {{jurisdiction.courts}} have exclusive jurisdiction.",
                "\n   #. The courts of England and Wales have exclusive jurisdiction.",
            );
        assert_ne!(new, source, "the template's governing law clause");
        let editor = view.editor.read(cx);
        let sent = view.suggestions.working_copy(editor);
        let mut copy = sent.clone();
        copy.text = new;
        if let Some(fields) = &mut copy.fields {
            std::sync::Arc::make_mut(fields)
                .set("line_numbers", "written")
                .unwrap();
        }
        let mut given = Given::new(editor, sent);
        view.show_agent_copy(&mut given, copy, window, cx);
        let told = view.suggested(&given, None, cx);
        talk.update(cx, |talk, cx| talk.finish(told, false, window, cx));
    });
    workspace.run(Command::ShowAgent, window, cx);
}
