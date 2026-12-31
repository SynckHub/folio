// A released Windows app opens no console window beside its own.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod agent;
mod agent_chats;
mod agent_check;
mod agent_parts;
mod agent_request;
mod agent_screen;
mod agent_tools;
mod agent_ui;
mod books;
mod chrome;
mod cleaning;
mod commands;
mod comments;
mod custom;
mod diagnostics;
mod dictation;
mod document_view;
mod documents;
mod explorer;
#[cfg(debug_assertions)]
mod feedback;
mod fields;
mod file_commands;
mod file_review;
mod find;
mod footnote;
mod formatting;
mod history_ui;
mod images;
mod insert;
mod l10n;
mod language;
#[cfg(debug_assertions)]
mod layout_capture;
mod letters;
mod links;
mod navigation;
mod other_agents;
mod outline;
mod output;
mod overlay;
mod pages;
mod panels;
mod paper;
mod peek;
mod preferences;
mod printing;
mod recovery;
mod review;
mod review_ui;
mod ribbon;
mod rooms;
mod sending;
mod settings_view;
mod sheet_output;
mod slides;
mod structure;
mod synckhub;
mod syntax;
mod tables;
mod tabs;
mod terms;
#[cfg(test)]
mod tests;
mod tracking;
mod ui_assets;
mod whole_folio;
mod workspace;
mod workspace_search;
mod zoom;

use gpui_kit::{prelude::*, *};
use shell::{
    account::Account, app::Request, history, metrics, palette, restart, scrollbar, statistics,
    updates,
};
use std::path::PathBuf;

use crate::{
    explorer::asset_copies::AssetCopies, l10n::tr, preferences::register_fonts,
    workspace::Workspace,
};

const RELEASE: updates::Release = updates::Release {
    name: "Folio",
    app: "folio",
    version: env!("CARGO_PKG_VERSION"),
    key: option_env!("APP_UPDATE_PUBLIC_KEY"),
    feed: "https://github.com/synckhub/folio/releases/latest/download/appcast-windows-x64.xml",
};

/// Folio's name at SynckHub, and the start of the links that bring a sign-in back.
const CLIENT: &str = "synckhub-folio";

/// What the statistics say of this copy, besides what the shell knows.
fn traits(cx: &App) -> statistics::Traits {
    let is_there = synckhub::is_installed(cx);
    vec![("synckhub", if is_there { "yes" } else { "no" })]
}

fn main() -> Result<()> {
    shell::agent::serve_if_asked(|folder, input, output| {
        if sheet_view::is_request(folder) {
            return sheet_view::serve(folder, input, output);
        }
        agent_tools::serve(folder, input, output)
    });
    #[cfg(debug_assertions)]
    let ax_profile = shell::accessibility::fixture::profile()?;
    #[cfg(not(debug_assertions))]
    let ax_profile: Option<PathBuf> = None;
    #[cfg(debug_assertions)]
    if let Some(profile) = &ax_profile
        && std::env::var_os("SHELL_AX_SMOKE").is_some()
    {
        let profile = profile.clone();
        gpui_kit::application().run(move |cx| shell::accessibility::fixture::open(cx, profile));
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    shell::app::register_font_smoothing_default();
    #[cfg(all(target_os = "macos", debug_assertions, feature = "layout-capture"))]
    let layout_png = std::env::var_os("FOLIO_LAYOUT_CAPTURE")
        .and_then(|_| std::env::var_os("FOLIO_LAYOUT_PNG"))
        .map(PathBuf::from);
    #[cfg(all(target_os = "macos", debug_assertions, feature = "layout-capture"))]
    let capture_profile = layout_png
        .as_ref()
        .map(|_| {
            std::env::var_os("FOLIO_LAYOUT_PROFILE")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute() && path.is_dir())
                .ok_or_else(|| {
                    std::io::Error::other("FOLIO_LAYOUT_PROFILE must name a temporary directory")
                })
        })
        .transpose()?;
    #[cfg(not(all(target_os = "macos", debug_assertions, feature = "layout-capture")))]
    let capture_profile: Option<PathBuf> = None;
    let temp = ax_profile
        .clone()
        .or_else(|| capture_profile.clone())
        .unwrap_or_else(std::env::temp_dir);
    let _ = AssetCopies::clean_stale(&temp);
    let show = capture_profile.is_none();
    let installation = (show && ax_profile.is_none())
        .then(restart::Installation::running)
        .flatten();
    let directory = ax_profile
        .clone()
        .or(capture_profile)
        .or_else(|| shell::fs::data_directory("Folio"))
        .ok_or_else(|| std::io::Error::other(tr("missing-data-directory").to_string()))?;
    let (send_request, requests) = async_channel::unbounded();
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    #[cfg(target_os = "windows")]
    {
        // The installer runs `folio.exe --close`.
        let request = if paths == [PathBuf::from("--close")] {
            Request::Close
        } else {
            Request::Open(paths)
        };
        if shell::instance::hand_over(&directory, request, &send_request) {
            return Ok(());
        }
        shell::instance::mark_running("Folio");
    }
    #[cfg(not(target_os = "windows"))]
    send_request
        .try_send(Request::Open(paths))
        .expect("queue command-line paths");
    let app = gpui_kit::application().with_assets(ui_assets::FolioAssets);
    app.on_open_urls(move |urls| {
        let paths: Vec<_> = urls
            .iter()
            .filter_map(|url| {
                let is_link = url
                    .split_once(':')
                    .is_some_and(|(scheme, _)| ["folio", CLIENT].contains(&scheme));
                let link = || is_link.then(|| PathBuf::from(url));
                shell::app::file_url_path(url).or_else(link)
            })
            .collect();
        if !paths.is_empty() {
            let _ = send_request.try_send(Request::Open(paths));
        }
    });
    app.run(move |cx| {
        // Debug-only screenshot scenes run in the background, never in front of the user.
        #[cfg(debug_assertions)]
        let feedback = std::env::var("FOLIO_FEEDBACK").ok();
        #[cfg(debug_assertions)]
        let layout = std::env::var("FOLIO_LAYOUT_CAPTURE").ok();
        #[cfg(debug_assertions)]
        let capture = images::capture::picture().is_some();
        #[cfg(debug_assertions)]
        let restart_click = std::env::var_os("APP_RESTART_CLICK").map(PathBuf::from);
        #[cfg(debug_assertions)]
        let foreground = ax_profile.is_none()
            && feedback.is_none()
            && !capture
            && layout.is_none()
            && restart_click.is_none();
        #[cfg(not(debug_assertions))]
        let foreground = true;
        if !foreground {
            cx.set_activation_policy(ActivationPolicy::Accessory);
        }
        gpui_kit::init(cx);
        cx.set_global(folio_editor::ClipboardPictureFallback(
            images::clipboard::picture,
        ));
        cx.set_global(folio_editor::ClipboardRichText(
            images::clipboard::rich_text,
        ));
        cx.set_global(folio_editor::ClipboardHtml(shell::clipboard::write_html));
        cx.set_global(sheet_view::ClipboardCells(shell::clipboard::embedded));
        cx.set_global(AssetCopies::new(&temp));
        cx.on_app_quit(|cx| {
            cx.global_mut::<AssetCopies>().clean();
            std::future::ready(())
        })
        .detach();
        folio_editor::bind_keys(cx);
        sheet_view::init(cx);
        if foreground {
            shell::agent::Assistants::go_live(cx);
            other_agents::OtherAgents::go_live(cx);
            Account::go_live(CLIENT, tr("app-name"), &directory, cx);
        }
        register_fonts(cx).expect("register bundled Folio fonts");
        let window_size = metrics::WINDOW;
        #[cfg(debug_assertions)]
        let window_size = match layout.as_deref() {
            Some(scene)
                if ["field-types-", "folding-", "rich-tables-"]
                    .iter()
                    .any(|prefix| scene.starts_with(prefix)) =>
            {
                metrics::CAPTURE_DESIGN
            }
            Some("ribbon-narrow" | "output-narrow" | "start-narrow") => metrics::CAPTURE_NARROW,
            Some(_) => metrics::CAPTURE_WINDOW,
            None => window_size,
        };
        let bounds = Bounds::centered(None, window_size, cx);
        let queued = requests.clone();
        let opened = gpui_kit::open_window(
            WindowOptions {
                focus: foreground,
                show,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(metrics::WINDOW_MIN),
                titlebar: Some(TitlebarOptions {
                    title: Some(tr("app-name")),
                    appears_transparent: true,
                    traffic_light_position: Some(metrics::TRAFFIC_LIGHT_POSITION),
                }),
                ..WindowOptions::default()
            },
            cx,
            move |window, cx| {
                cx.new(|cx| {
                    let counted = directory.clone();
                    let mut workspace = Workspace::new(directory, window, cx);
                    if installation.is_some() {
                        let shared = shell::fs::shared_directory();
                        statistics::start("folio", &RELEASE, &counted, shared, traits, cx);
                    }
                    if foreground {
                        workspace.restore_session(window, cx);
                        workspace.send_what_waits(window, cx);
                    }
                    while let Ok(Request::Open(paths)) = queued.try_recv() {
                        for path in Account::without_links(paths, cx) {
                            workspace.open_path(path, window, cx);
                        }
                    }
                    #[cfg(debug_assertions)]
                    if capture {
                        images::capture::insert(&mut workspace, window, cx);
                    }
                    #[cfg(debug_assertions)]
                    if let Some(feedback) = feedback.as_deref() {
                        feedback::stage(feedback, &mut workspace, window, cx);
                    }
                    workspace.prompt_for_recovery(window, cx);
                    Workspace::attach_window_close(window, cx);
                    workspace.start_watching(window, cx);
                    if let Some(installation) = installation {
                        workspace.watch_for_update(installation, window, cx);
                        updates::start(RELEASE, cx);
                        workspace.watch_releases(window, cx);
                    }
                    #[cfg(debug_assertions)]
                    if let Some(trigger) = restart_click {
                        Workspace::watch_restart_click(trigger, window, cx);
                    }
                    workspace
                })
            },
        );
        cx.spawn(async move |cx| {
            let (window, workspace) = opened.await.expect("open Folio workspace");
            cx.update(|cx| {
                #[cfg(debug_assertions)]
                if let Some(profile) = ax_profile {
                    if std::env::var_os("SHELL_AX_PICKER").is_some() {
                        let _ = window.update(cx, |_, window, _| {
                            window.on_next_frame(|window, cx| {
                                window.dispatch_action(Box::new(commands::Palette), cx);
                            });
                        });
                    }
                    shell::accessibility::fixture::dump_tree(window, profile, cx);
                }
                #[cfg(debug_assertions)]
                if let Some(layout) = layout {
                    let capture_workspace = workspace.clone();
                    cx.defer(move |cx| {
                        window
                            .update(cx, |_, window, cx| {
                                capture_workspace.update(cx, |workspace, cx| {
                                    layout_capture::stage(&layout, workspace, window, cx);
                                });
                                #[cfg(all(
                                    target_os = "macos",
                                    debug_assertions,
                                    feature = "layout-capture"
                                ))]
                                if let Some(path) = layout_png {
                                    if !layout.starts_with("steps ") {
                                        return layout_capture::save_png(&path, window, cx);
                                    }
                                    // What they do on another thread is in it too.
                                    window
                                        .spawn(cx, async move |cx| {
                                            let pause = std::time::Duration::from_secs(2);
                                            cx.background_executor().timer(pause).await;
                                            let _ = cx.update(|window, cx| {
                                                layout_capture::save_png(&path, window, cx)
                                            });
                                        })
                                        .detach();
                                }
                            })
                            .expect("stage the layout capture");
                    });
                }
                let workspace = workspace.downgrade();
                #[cfg(target_os = "macos")]
                if foreground {
                    let quitting = workspace.clone();
                    shell::app::before_the_system_quits(cx, move |cx| {
                        let may_quit = window.update(cx, |_, window, cx| {
                            quitting.update(cx, |workspace, cx| workspace.may_quit(window, cx))
                        });
                        // Without a window there is nothing left to save.
                        may_quit.ok().and_then(Result::ok).unwrap_or(true)
                    });
                }
                cx.spawn(async move |cx| {
                    while let Ok(request) = requests.recv().await {
                        if cx
                            .update_window(window, |_, window, cx| {
                                workspace.update(cx, |workspace, cx| {
                                    if foreground {
                                        window.activate_window();
                                    }
                                    match request {
                                        Request::Open(paths) => {
                                            for path in Account::without_links(paths, cx) {
                                                workspace.open_path(path, window, cx);
                                            }
                                        }
                                        #[cfg(target_os = "windows")]
                                        Request::Close => {
                                            updates::discard(cx);
                                            workspace.quit(window, cx);
                                        }
                                    }
                                })
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                cx.on_window_closed(|cx, _| {
                    if cx.windows().is_empty() {
                        cx.quit();
                    }
                })
                .detach();
                if foreground {
                    cx.activate(true);
                }
            });
        })
        .detach();
    });
    Ok(())
}
