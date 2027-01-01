use gpui_kit::{
    base::TestTextExt,
    component::{Disableable, button::Button},
    prelude::*,
    *,
};

use shell::panels::{
    Column, Columns, Fitted, Sidebar, SidebarSide, SidebarWidths,
    arrangement::{Arranged, Arrangement, MovablePanel, closed_side, panel_landing, panel_rail},
    move_panel_focus, panel_header, rail_button, working_dot,
};
use shell::{agent::ChatWorkspace as _, panels::tools, widgets::CommandIcon, workspace::Top};

use crate::{
    chrome::{button, command_control},
    commands::Command,
    documents::is_package,
    explorer::file_glyph,
    l10n::tr,
    metrics,
    palette::Palette,
    preferences::{Recent, Settings},
    tabs::TabId,
    ui_assets::{
        COLOR_BOOK, COLOR_DOCUMENT_TEXT, COLOR_FILES, COLOR_FOLDER_OPEN, COLOR_FOLIO, COLOR_SLIDES,
        COLOR_SYNCKHUB, COLOR_TABLE, COLOR_TEMPLATE,
    },
    workspace::{Panel, Ribbon, Workspace},
    zoom::ZoomOf,
};

fn empty(key: &str, p: Palette, cx: &App) -> Div {
    tools::nothing(tr(key), p, cx)
}

impl Panel {
    fn command(self) -> Command {
        match self {
            Self::Explorer => Command::ShowExplorer,
            Self::Search => Command::ShowFind,
            Self::Outline => Command::ShowOutline,
            Self::Review => Command::ToggleReview,
            Self::History => Command::ShowHistory,
            Self::Agent => Command::ShowAgent,
            Self::Comments => Command::ShowComments,
            Self::Terms => Command::ShowTerms,
            Self::Answers => Command::ShowAnswers,
            Self::Checks => Command::ShowChecks,
            Self::Format => Command::ShowFormat,
            Self::Report => Command::ShowReport,
            Self::Names => Command::ShowNames,
            Self::Animations => Command::ShowAnimations,
        }
    }

    /// What it shows of a sheet, or None if it is only for documents.
    fn of_sheet(self) -> Option<sheet_view::Panel> {
        Some(match self {
            Self::Outline => sheet_view::Panel::Outline,
            Self::Comments => sheet_view::Panel::Comments,
            Self::Answers => sheet_view::Panel::Answers,
            Self::Checks => sheet_view::Panel::Checks,
            Self::Review => sheet_view::Panel::Review,
            Self::Format => sheet_view::Panel::Format,
            Self::Report => sheet_view::Panel::Report,
            Self::Names => sheet_view::Panel::Names,
            _ => return None,
        })
    }

    /// Whether it has something to do with what is in front.
    fn is_for(self, sheet: bool, slides: bool) -> bool {
        match self {
            Self::Explorer | Self::Search | Self::Agent | Self::History | Self::Format => true,
            Self::Answers | Self::Checks | Self::Report | Self::Names => sheet,
            Self::Animations => slides,
            _ => !sheet || self.of_sheet().is_some(),
        }
    }
}

impl MovablePanel for Panel {
    const APART: Option<Self> = Some(Self::Agent);
    const LEFT: &'static [Self] = &[Self::Explorer, Self::Search];
    const RIGHT: &'static [Self] = &[
        Self::Outline,
        Self::Review,
        Self::History,
        Self::Comments,
        Self::Terms,
        Self::Answers,
        Self::Checks,
        Self::Format,
        Self::Report,
        Self::Names,
        Self::Animations,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Explorer => "panel-explorer",
            Self::Search => "panel-search",
            Self::Outline => "panel-outline",
            Self::Review => "panel-review",
            Self::History => "panel-history",
            Self::Agent => "panel-agent",
            Self::Comments => "panel-comments",
            Self::Terms => "panel-terms",
            Self::Answers => "panel-answers",
            Self::Checks => "panel-checks",
            Self::Format => "panel-format",
            Self::Report => "panel-report",
            Self::Names => "panel-names",
            Self::Animations => "panel-animations",
        }
    }

    fn label(self) -> SharedString {
        match self {
            Self::Explorer => tr("explorer"),
            Self::Search => tr("search"),
            Self::Outline => tr("outline"),
            Self::Review => tr("review"),
            Self::History => tr("history"),
            Self::Agent => tr("agent"),
            Self::Comments => tr("comments"),
            Self::Terms => tr("terms"),
            Self::Answers => tr("answers"),
            Self::Checks => tr("checks"),
            Self::Format => tr("slides-format"),
            Self::Report => tr("report"),
            Self::Names => tr("names"),
            Self::Animations => tr("slides-animations"),
        }
    }

    fn glyph(self) -> &'static str {
        self.command().glyph().unwrap()
    }
}

impl Arranged for Workspace {
    type Panel = Panel;

    fn arrangement(settings: &Settings) -> &Arrangement<Panel> {
        &settings.panels
    }

    fn arrangement_mut(settings: &mut Settings) -> &mut Arrangement<Panel> {
        &mut settings.panels
    }
}

impl Workspace {
    fn pending_sidebar_widths(&self, settings: &Settings) -> SidebarWidths {
        let mut widths = settings.sidebar_widths;
        if let Some((column, width)) = self.sidebar_resize {
            widths.set(column, width);
        }
        widths
    }

    /// Whether the window has room for the columns that are open now.
    pub(crate) fn see_room(&mut self, window: &Window, cx: &App) {
        let columns = cx.global::<Settings>().panels.columns();
        self.crowded = !columns.fit(window.viewport_size().width.into());
    }

    /// The columns in sight. Where a window has no room for two of them on a
    /// side, that is the one that was asked for last.
    pub(crate) fn columns(&self, cx: &App) -> Columns {
        let columns = cx.global::<Settings>().panels.columns();
        if !self.crowded {
            return columns;
        }
        columns.narrowed(self.apart_last)
    }

    pub(crate) fn sidebar_widths(&self, window: &Window, cx: &App) -> Fitted {
        let settings = cx.global::<Settings>();
        self.pending_sidebar_widths(settings)
            .fit(window.viewport_size().width.into(), self.columns(cx))
    }

    /// What the sidebars leave for the document.
    pub(crate) fn document_width(&self, window: &Window, cx: &App) -> Pixels {
        let widths = self.sidebar_widths(window, cx);
        let sides = [SidebarSide::Left, SidebarSide::Right].map(|side| widths.at(side));
        window.viewport_size().width - sides.into_iter().sum::<Pixels>()
    }

    /// The width of the output beside the text.
    pub(crate) fn output_side(&self, window: &Window, cx: &App) -> Pixels {
        self.document_width(window, cx) * self.output_share(cx)
    }

    pub(crate) fn resize_sidebar(
        &mut self,
        column: Column,
        x: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let settings = cx.global::<Settings>();
        let width = self.pending_sidebar_widths(settings).drag_width(
            column,
            x,
            window.viewport_size().width.into(),
            self.columns(cx),
        );
        if self.sidebar_resize != Some((column, width)) {
            self.sidebar_resize = Some((column, width));
            cx.notify();
        }
    }

    pub(crate) fn finish_sidebar_resize(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((column, width)) = self.sidebar_resize.take() else {
            return;
        };
        self.change_settings(
            |settings| settings.sidebar_widths.set(column, width),
            window,
            cx,
        );
        cx.notify();
    }

    pub(crate) fn workspace_body(
        &self,
        mut notices: Vec<AnyElement>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> shell::workspace::Body<'_> {
        // The output that fills the window has its own tools instead.
        let output_alone = self.output_fills(cx);
        let auxiliary = match self.tabs.active_tab() {
            Some(TabId::Document(id)) => self.tabs.is_unavailable(id),
            Some(TabId::Fields(_) | TabId::Properties(_) | TabId::Sheet(..)) => false,
            _ => true,
        };
        let columns = self.columns(cx);
        let closed_sides = [SidebarSide::Left, SidebarSide::Right]
            .into_iter()
            .filter(|&side| !columns.at(side))
            .map(|side| closed_side(side, p, cx))
            .collect();
        let tracking = self.document_tab().and_then(|tab| {
            let view = tab.read(cx);
            let tracking = view.tracking.as_ref()?;
            Some(tracking.strip(view, p, cx).into_any_element())
        });
        notices.splice(0..0, tracking);
        shell::workspace::Body {
            closed_sides,
            top: if output_alone {
                Top::Ribbon(self.output_header(p, cx))
            } else if self.tabs.active_tab().is_some() || self.ribbon == Ribbon::File {
                Top::Ribbon(self.ribbon(p, window, cx))
            } else {
                Top::Controls(self.ribbon_ends(false, p, cx), self.page_controls(p, cx))
            },
            above_content: (!notices.is_empty())
                .then(|| div().children(notices).into_any_element()),
            content: match self.tabs.active_tab() {
                Some(TabId::Fields(id)) => self.render_fields(id, p, cx),
                Some(TabId::Properties(id)) => self.render_properties(id, p, cx),
                Some(TabId::Image(id, key)) => self.render_image(id, key, p, window, cx),
                Some(TabId::Sheet(id, _)) => {
                    let book = self.book(id).expect("an open book");
                    let (of, view) = match output_alone {
                        true => (ZoomOf::Pages, book.output.clone().into_any_element()),
                        false => (ZoomOf::Text, book.view.clone().into_any_element()),
                    };
                    div()
                        .relative()
                        .size_full()
                        .child(self.zoom_gestures(of, cx))
                        .child(view)
                        .children(self.dictation_bar(cx))
                        .children(self.selection_controls(p, cx))
                        .into_any_element()
                }
                Some(TabId::Document(id)) if self.tabs.is_unavailable(id) => {
                    let message = self.tabs.get(id).unwrap().read(cx).notice.clone().unwrap();
                    div()
                        .id("unavailable-document")
                        .test_support()
                        .p(metrics::PANEL_PAD)
                        .child(message.clone().test_text(message))
                        .into_any_element()
                }
                #[cfg(all(target_os = "macos", debug_assertions, feature = "layout-capture"))]
                Some(TabId::Document(_))
                    if cx.has_global::<crate::layout_capture::SpellingCapture>() =>
                {
                    crate::layout_capture::spelling_documents(self, p, cx)
                }
                Some(TabId::Document(id)) => div()
                    .relative()
                    .size_full()
                    // Slides listen themselves.
                    .children(
                        (output_alone || !self.tabs.get(id).unwrap().read(cx).shows_slides()).then(
                            || {
                                let of = match output_alone {
                                    true => ZoomOf::Pages,
                                    false => ZoomOf::Text,
                                };
                                self.zoom_gestures(of, cx)
                            },
                        ),
                    )
                    .child(self.tabs.get(id).unwrap().clone())
                    .children(self.dictation_bar(cx))
                    .children(self.selection_controls(p, cx))
                    .into_any_element(),
                None => self.start_screen(p, cx).into_any_element(),
            },
            beside: None,
            auxiliary_focus: auxiliary.then_some(&self.auxiliary_focus),
        }
    }

    pub(crate) fn rail(&self, side: SidebarSide, p: Palette, cx: &Context<Self>) -> AnyElement {
        let settings = (side == SidebarSide::Left).then(|| {
            rail_button(
                command_control(Command::Settings, p, cx),
                Command::Settings.glyph().unwrap(),
                false,
                p,
            )
        });
        panel_rail(
            side,
            move |panel: Panel| {
                let sheet = self.tabs.active_sheet().is_some();
                let document = self.tabs.active().filter(|_| !sheet);
                let slides = document.is_some_and(|tab| tab.read(cx).is_slides());
                (panel.is_for(sheet, slides)).then(|| self.panel_button(panel, p, cx))
            },
            settings,
            p,
            cx,
        )
        .into_any_element()
    }

    pub(crate) fn panel_button(&self, panel: Panel, p: Palette, cx: &Context<Self>) -> Button {
        let active = self.panel_visible(panel, cx);
        rail_button(
            self.panel_control(panel, panel.name(), p, cx),
            panel.glyph(),
            active,
            p,
        )
    }

    /// What opens and closes a panel, without its icon.
    pub(crate) fn panel_control(
        &self,
        panel: Panel,
        id: &'static str,
        p: Palette,
        cx: &Context<Self>,
    ) -> Button {
        let document = self.tabs.active().map(|tab| tab.read(cx));
        let disabled = match panel {
            Panel::Comments if self.tabs.active_sheet().is_some() => false,
            Panel::Comments => !document.is_some_and(|view| view.comments_enabled()),
            _ => false,
        };
        let tooltip =
            if panel == Panel::Comments && document.is_some_and(|view| view.is_plain_file()) {
                tr("comments-folio-only")
            } else {
                panel.label()
            };
        let active = self.panel_visible(panel, cx);
        let is_working = panel == Panel::Agent && !active && self.chats().is_working(cx);
        button(id, p, cx)
            .accessibility_label(panel.label())
            .tooltip_with_action(tooltip, &*panel.command().action(), None)
            .on_click(cx.listener(move |workspace, _, window, cx| {
                workspace.click_panel(panel, window, cx);
            }))
            .disabled(disabled)
            .when(disabled, |button| button.opacity(0.5))
            .toggled(active)
            .when(is_working, |button| button.relative().child(working_dot(p)))
    }

    /// Whether a panel has something to show of what is in front.
    pub(crate) fn panel_is_of_use(&self, panel: Panel, cx: &App) -> bool {
        let sheet = self.tabs.active_sheet().is_some();
        let document = self.tabs.active().filter(|_| !sheet);
        let document = document.map(|tab| tab.read(cx));
        panel.is_for(sheet, document.is_some_and(|view| view.is_slides()))
            && (panel != Panel::Comments
                || sheet
                || document.is_some_and(|view| view.comments_enabled()))
    }

    /// The panel that an open column shows.
    pub(crate) fn sidebar(
        &mut self,
        column: Column,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let side = column.side();
        let panel = match column {
            Column::Side(side) => self.panel_on(side, cx)?,
            Column::Apart if self.columns(cx).apart => Panel::Agent,
            Column::Apart => return None,
        };
        let width = self.sidebar_widths(window, cx).of(column);
        let numbering = self.numbering_panel && panel == Panel::Search;
        let active = self.tabs.active().cloned();
        let no_document = empty("no-document", p, cx).into_any_element();
        let mut control = None;
        let mut status = None;
        let sheet = panel.of_sheet().zip(self.active_view().cloned());
        let body = match panel {
            Panel::Review if let Some(review) = self.active_file_review(cx) => {
                self.file_review_panel(review, p, cx).into_any_element()
            }
            _ if let Some((panel, view)) = sheet => {
                let (body, header) = sheet_view::panel(&view, panel, width, p, window, cx);
                control = header;
                body
            }
            Panel::Answers | Panel::Checks | Panel::Report | Panel::Names => {
                empty("no-sheet", p, cx).into_any_element()
            }
            Panel::Format => active.as_ref().map_or_else(
                || no_document,
                |tab| {
                    tab.update(cx, |view, cx| match view.shows_slides() {
                        true => view.format_panel(p, window, cx),
                        false => view.picture_panel(p, window, cx),
                    })
                },
            ),
            Panel::Animations => match active.as_ref().filter(|tab| tab.read(cx).shows_slides()) {
                Some(tab) => tab.update(cx, |view, cx| view.animations_panel(p, window, cx)),
                None => empty("motion-no-slides", p, cx).into_any_element(),
            },
            Panel::Explorer => {
                let (body, count) = self.render_explorer(p, window, cx);
                status = Some(shell::panels::count_shown("explorer-count", count));
                body
            }
            Panel::Search if numbering => active.as_ref().map_or_else(
                || no_document,
                |tab| {
                    crate::find::numbering_results(tab, &self.numbering_scroll, p, cx)
                        .into_any_element()
                },
            ),
            Panel::Search => {
                let count = self.search_count(cx);
                status = count.map(|count| shell::panels::count_shown("search-count", count));
                self.search_panel(p, cx)
            }
            Panel::Agent => self.agent_panel(p, window, cx),
            Panel::Comments => active.as_ref().map_or_else(
                || no_document,
                |tab| tab.update(cx, |view, cx| view.comments_panel(width, p, cx)),
            ),
            Panel::Review => self.review_panel(p, cx).into_any_element(),
            Panel::Terms => self.terms_panel(p, cx),
            Panel::History => self.history_panel(p, cx).into_any_element(),
            Panel::Outline => active.as_ref().map_or_else(
                || no_document,
                |tab| match tab.read(cx).is_slides() {
                    true => crate::outline::slides(tab, self, p, window, cx).into_any_element(),
                    false => crate::outline::panel(tab, self, p, window, cx).into_any_element(),
                },
            ),
        };
        let filter = active
            .filter(|tab| panel == Panel::Comments && tab.read(cx).comments_enabled())
            .map(|tab| tab.update(cx, |view, cx| view.comment_filter(p, cx)));
        let actions = (panel == Panel::Explorer).then(|| self.explorer_actions(p, cx));
        let agent = (panel == Panel::Agent).then(|| self.agent_actions(p, cx));
        let sidebar = Sidebar {
            column,
            width,
            label: panel.label(),
            header: panel_header(column, panel.label(), p, cx)
                .justify_between()
                .children(filter)
                .children(actions)
                .children(agent)
                .children(control)
                .into_any_element(),
            body,
            status,
            focus: Some(self.column_focus(column)),
            resizable: true,
        }
        .render(p, window, cx)
        .on_key_down(
            cx.listener(move |workspace, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers != Modifiers::none() {
                    return;
                }
                // These two move and close on their own.
                if panel == Panel::Explorer || panel == Panel::Search && !numbering {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" if numbering => workspace.close_numbering_panel(window, cx),
                    "escape" => workspace.focus_document(window, cx),
                    "up" | "down" if panel != Panel::Outline => {
                        move_panel_focus(
                            workspace.column_focus(column),
                            event.keystroke.key == "down",
                            window,
                            cx,
                        );
                    }
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }),
        );
        Some(panel_landing(sidebar, side, p, cx).into_any_element())
    }

    fn start_screen(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement {
        let sign = |glyph| CommandIcon { glyph, ink: p.ink };
        let tile = |command: Command, glyph| {
            shell::start::tile(command.action(), sign(glyph), command.label(), p, cx)
        };
        let low = |command: Command, glyph| {
            shell::start::low_tile(command.action(), sign(glyph), command.label(), p, cx)
        };
        let whole_folio = shell::start::sum_tile(
            Command::NewFolio.action(),
            [
                (sign(COLOR_DOCUMENT_TEXT), tr("new-folio-document")),
                (sign(COLOR_TABLE), tr("new-folio-sheet")),
                (sign(COLOR_SLIDES), tr("new-folio-presentation")),
            ],
            Command::NewFolio.label(),
            p,
            cx,
        );
        let rows = vec![
            vec![whole_folio, tile(Command::NewFromTemplate, COLOR_TEMPLATE)],
            vec![
                low(Command::NewDocument, COLOR_DOCUMENT_TEXT),
                low(Command::NewSheet, COLOR_TABLE),
                low(Command::NewPresentation, COLOR_SLIDES),
                low(Command::OpenTour, COLOR_BOOK),
            ],
        ];
        let actions = [
            Some((Command::OpenFile, COLOR_FILES)),
            Some((Command::OpenFolder, COLOR_FOLDER_OPEN)),
            crate::synckhub::is_installed(cx)
                .then_some((Command::OpenFromSynckHub, COLOR_SYNCKHUB)),
        ]
        .into_iter()
        .flatten()
        .map(|(command, glyph)| {
            shell::start::action(command.action(), sign(glyph), command.label(), p, cx)
        });
        let place = |path: &std::path::Path| self.place_of_room(path);
        shell::start::start_screen(
            shell::start::Home {
                title: tr("app-name"),
                logo: include_bytes!("../icon/folio-border.svg"),
                rows,
                actions: actions.collect(),
                place: &place,
                sign: |path, p| CommandIcon {
                    glyph: if is_package(path) {
                        COLOR_FOLIO
                    } else {
                        file_glyph(&path.to_string_lossy())
                    },
                    ink: p.ink,
                },
            },
            cx.global::<Recent>(),
            p,
            cx,
        )
    }
}
