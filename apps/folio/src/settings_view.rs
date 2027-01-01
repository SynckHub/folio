use std::{
    io,
    path::{Path, PathBuf},
};

use fluent_bundle::FluentArgs;
use gpui_kit::{prelude::*, *};
use shell::{
    panels::arrangement::panels_page,
    settings_view::{
        Page, Rows, SettingsView, SettingsWorkspace, Shortcut, Write, assistants, group, named,
        ribbon, shortcuts, updates,
    },
};

use crate::{
    chrome::reveal_on_disk,
    commands::{self, Command, MENUS},
    custom::Custom,
    l10n::{tr, tr_args},
    other_agents,
    palette::Palette,
    preferences::{
        DocumentFont, Measured, Numbers, PageMargins, ReadingWidth, Settings, SettingsFile,
        TEXT_SIZES, is_spacing_preset, line_spacing_label, rich_size_label, rich_sizes,
        rich_spacing_label, text_size_label,
    },
    ui_assets::regular,
    workspace::{Overlay, Workspace},
};

impl Workspace {
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(Overlay::Settings(_))) {
            return;
        }
        self.remember_overlay_focus(window, cx);
        self.overlay = Some(Overlay::Settings(SettingsView::new(window, cx)));
        cx.notify();
    }

    pub(crate) fn show_settings(
        &mut self,
        page: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
        if let Some(Overlay::Settings(view)) = &mut self.overlay {
            view.show(page);
        }
    }

    pub(crate) fn render_settings(
        &self,
        view: &SettingsView,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut general = view.general(p, cx);
        general
            .groups
            .insert(1, updates(Box::new(commands::CheckForUpdates), p, cx));
        let mut appearance = view.appearance(p, cx);
        let mut agents = assistants(p, cx);
        agents.groups.extend(other_agents::settings(p, cx));
        let rows = Rows { palette: p, cx };
        appearance.groups.push(ribbon(
            |s| !s.ribbon_collapsed,
            |s, v| s.ribbon_collapsed = !v,
            p,
            cx,
        ));
        view.render(
            vec![
                general,
                appearance,
                writing(&rows, cx),
                editing(&rows),
                agents,
                panels_page(p, cx),
                self.shortcuts(p, window, cx),
            ],
            p,
            window,
            cx,
        )
    }

    fn shortcuts(&self, p: Palette, window: &Window, cx: &Context<Self>) -> Page<Settings> {
        let mut shown = Vec::new();
        let mut groups = Vec::new();
        for (title, commands) in MENUS {
            let commands = commands.iter().filter_map(|command| {
                let action = command.action();
                let binding =
                    window.highest_precedence_binding_for_action_in(&*action, &self.focus);
                let shortcut = Shortcut::of(command.label(), &*action, binding.as_ref())?;
                shown.extend(command.of_sheet().map(|own| (own, shortcut.keys.clone())));
                Some(shortcut)
            });
            groups.push((tr(title), commands.collect()));
        }
        // No sheet need be in front. What has the same keys in a document is there already.
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let of_sheets = sheet_view::Command::ALL.iter().filter_map(|command| {
            let action = command.action();
            let binding = keymap.bindings_for_action(&*action).next_back();
            let shortcut = Shortcut::of(command.label(), &*action, binding)?;
            (!shown.contains(&(*command, shortcut.keys.clone()))).then_some(shortcut)
        });
        let fixed = sheet_view::fixed_keys().into_iter();
        let fixed = fixed.map(|(label, keys)| Shortcut::fixed(label, keys));
        groups.push((tr("settings-sheets"), of_sheets.chain(fixed).collect()));
        shortcuts(groups, "folio::Bold", p, cx)
    }
}

fn writing(rows: &Rows<'_, Workspace>, cx: &App) -> Page<Settings> {
    let settings = cx.global::<Settings>();
    Page {
        key: "writing",
        title: tr("settings-writing"),
        glyph: regular::TEXT_EDIT_STYLE,
        groups: vec![
            group(
                tr("settings-both-texts"),
                [rows.choice_or(
                    named("text-zoom", tr("text-zoom"), tr("text-zoom-about")),
                    |s| s.text_zoom,
                    &zooms(settings.text_zoom),
                    zoom_label,
                    |s, v| s.text_zoom = v,
                    write(|w, window, cx| w.open_custom(Custom::TextZoom, window, cx)),
                )],
            ),
            group(
                tr("rich-text"),
                [
                    rows.choice(
                        named(
                            "rich-text-font",
                            tr("rich-text-font"),
                            tr("rich-text-font-about"),
                        ),
                        |s| s.editor_font,
                        DocumentFont::ALL,
                        DocumentFont::label,
                        |s, v| s.editor_font = v,
                    ),
                    rows.choice_or(
                        named(
                            "rich-text-size",
                            tr("rich-text-size"),
                            tr("rich-text-size-about"),
                        ),
                        |s| s.rich_text_size,
                        &with_own(rich_sizes(), settings.rich_text_size),
                        rich_size_label,
                        |s, v| s.rich_text_size = v,
                        write(|w, window, cx| w.open_custom(Custom::RichTextSize, window, cx)),
                    ),
                    rows.choice_or(
                        named(
                            "rich-text-spacing",
                            tr("rich-text-spacing"),
                            SharedString::default(),
                        ),
                        |s| s.rich_text_line_spacing,
                        &rich_spacings(settings.rich_text_line_spacing),
                        rich_spacing_label,
                        |s, v| s.rich_text_line_spacing = v,
                        write(|w, window, cx| w.open_custom(Custom::RichTextSpacing, window, cx)),
                    ),
                    rows.choice_or(
                        named("page-width", tr("page-width"), SharedString::default()),
                        |s| s.reading_width,
                        &measures(ReadingWidth::ALL, settings.reading_width),
                        Measured::<ReadingWidth>::label,
                        |s, v| s.reading_width = v,
                        write(|w, window, cx| w.open_custom(Custom::TextWidth, window, cx)),
                    ),
                    rows.choice_or(
                        named("page-margins", tr("page-margins"), SharedString::default()),
                        |s| s.page_margins,
                        &measures(PageMargins::ALL, settings.page_margins),
                        Measured::<PageMargins>::label,
                        |s, v| s.page_margins = v,
                        write(|w, window, cx| w.open_custom(Custom::TextMargins, window, cx)),
                    ),
                ],
            ),
            group(
                tr("plain-text"),
                [
                    rows.choice(
                        named(
                            "plain-text-font",
                            tr("plain-text-font"),
                            SharedString::default(),
                        ),
                        |s| s.plain_text_font,
                        DocumentFont::MONOSPACE,
                        DocumentFont::label,
                        |s, v| s.plain_text_font = v,
                    ),
                    rows.choice_or(
                        named(
                            "plain-text-size",
                            tr("plain-text-size"),
                            SharedString::default(),
                        ),
                        |s| s.plain_text_size,
                        &with_own(TEXT_SIZES.to_vec(), settings.plain_text_size),
                        text_size_label,
                        |s, v| s.plain_text_size = v,
                        write(|w, window, cx| w.open_custom(Custom::PlainTextSize, window, cx)),
                    ),
                    rows.choice_or(
                        named(
                            "plain-text-spacing",
                            tr("plain-text-spacing"),
                            SharedString::default(),
                        ),
                        |s| s.plain_text_line_spacing,
                        &spacings(settings.plain_text_line_spacing),
                        line_spacing_label,
                        |s, v| s.plain_text_line_spacing = v,
                        write(|w, window, cx| w.open_custom(Custom::PlainTextSpacing, window, cx)),
                    ),
                ],
            ),
        ],
    }
}

fn editing(rows: &Rows<'_, Workspace>) -> Page<Settings> {
    Page {
        key: "editing",
        title: tr("settings-editing"),
        glyph: regular::EDIT,
        groups: vec![
            group(
                tr("settings-help"),
                [
                    rows.toggle(
                        named(
                            "settings-spelling",
                            tr("settings-spelling"),
                            SharedString::default(),
                        ),
                        |s| s.spelling.check,
                        |s, v| s.spelling.check = v,
                    ),
                    rows.toggle(
                        named(
                            "settings-occurrences",
                            tr("settings-occurrences"),
                            SharedString::default(),
                        ),
                        |s| s.editor.highlight_occurrences,
                        |s, v| s.editor.highlight_occurrences = v,
                    ),
                    rows.toggle(
                        named(
                            "settings-smart-typing",
                            tr("settings-smart-typing"),
                            tr("settings-smart-typing-about"),
                        ),
                        |s| s.editor.smart_typing,
                        |s, v| s.editor.smart_typing = v,
                    ),
                    rows.toggle(
                        named(
                            "settings-line-numbers",
                            tr("settings-line-numbers"),
                            tr("settings-line-numbers-about"),
                        ),
                        |s| s.formatted.line_numbers,
                        |s, v| s.formatted.line_numbers = v,
                    ),
                ],
            ),
            group(
                tr("settings-sheets"),
                [
                    rows.choice(
                        named(
                            "settings-numbers",
                            tr("settings-numbers"),
                            tr("settings-numbers-about"),
                        ),
                        |s| s.numbers,
                        Numbers::ALL,
                        Numbers::label,
                        |s, v| s.numbers = v,
                    ),
                    rows.toggle(
                        named(
                            "settings-enter-moves",
                            tr("settings-enter-moves"),
                            tr("settings-enter-moves-about"),
                        ),
                        |s| s.enter_moves,
                        |s, v| s.enter_moves = v,
                    ),
                    rows.toggle(
                        named(
                            "settings-formula-jumps",
                            tr("settings-formula-jumps"),
                            tr("settings-formula-jumps-about"),
                        ),
                        |s| s.formula_jumps,
                        |s, v| s.formula_jumps = v,
                    ),
                ],
            ),
        ],
    }
}

impl SettingsWorkspace for Workspace {
    type Settings = Settings;
    const NAME: &'static str = "Folio";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    fn change_settings(
        &mut self,
        change: impl FnOnce(&mut Settings),
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.change_settings(change, window, cx);
    }

    fn access_settings_file(&mut self, reveal: bool, _window: &Window, cx: &mut Context<Self>) {
        SettingsFile::access(
            self.settings_path(),
            reveal.then_some(reveal_on_disk),
            self,
            Self::file_error,
            cx,
        );
    }

    fn settings_view(&mut self) -> Option<&mut SettingsView> {
        match &mut self.overlay {
            Some(Overlay::Settings(view)) => Some(view),
            _ => None,
        }
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_overlay(window, cx);
    }

    fn keymap_path(&self) -> Option<PathBuf> {
        Some(self.keymap_path())
    }

    fn settings_error(&mut self, path: &Path, error: io::Error, cx: &mut Context<Self>) {
        self.file_error(path, error, cx);
    }
}

pub(crate) fn zoom_label(percent: u16) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("percent", percent);
    tr_args("zoom-value", &args)
}

/// The sizes to choose from, with the user's own if it is another.
fn zooms(current: u16) -> Vec<u16> {
    let mut options = vec![80, 90, 100, 110, 120, 130, 150, 175, 200];
    if let Err(place) = options.binary_search(&current) {
        options.insert(place, current);
    }
    options
}

/// The spacings to choose from, with the user's own if it is another.
fn spacings(current: f64) -> Vec<f64> {
    let mut options: Vec<_> = Command::LINE_SPACINGS
        .iter()
        .map(|&(_, value)| value)
        .collect();
    if !is_spacing_preset(current) {
        options.push(current);
    }
    options
}

fn write(
    open: fn(&mut Workspace, &mut Window, &mut Context<Workspace>),
) -> Option<Write<Workspace>> {
    Some((tr("custom-value"), open))
}

fn measures<T: Copy + PartialEq>(names: &[T], current: Measured<T>) -> Vec<Measured<T>> {
    with_own(Measured::all(names), current)
}

/// The values to choose from, with the user's own if it is another.
fn with_own<T: PartialEq>(mut options: Vec<T>, current: T) -> Vec<T> {
    if !options.contains(&current) {
        options.push(current);
    }
    options
}

fn rich_spacings(current: Option<f64>) -> Vec<Option<f64>> {
    let own = spacings(current.unwrap_or(1.));
    std::iter::once(None)
        .chain(own.into_iter().map(Some))
        .collect()
}
