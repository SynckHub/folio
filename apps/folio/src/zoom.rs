//! The zoom of the text, and that of the output. Each has its own size and its
//! own control; a shortcut acts on the side in use.
use gpui_kit::{prelude::*, *};

use crate::{
    chrome::{ButtonLabel, button, command_button},
    commands::Command,
    document_view::DocumentView,
    l10n::{key, tr},
    metrics,
    palette::Palette,
    preferences::Settings,
    settings_view::zoom_label,
    workspace::Workspace,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZoomOf {
    /// The user's, for every document.
    Text,
    /// Of one document, as wide as its room at first.
    Pages,
}

impl ZoomOf {
    /// A page may have to fit a narrow room, so it goes further down.
    fn least(self) -> u16 {
        match self {
            Self::Text => *Settings::TEXT_ZOOM.start(),
            Self::Pages => 10,
        }
    }

    /// The next ten percent, or the actual size.
    fn step(self, percent: u16, command: Command) -> u16 {
        let least = self.least();
        match command {
            Command::ZoomIn => ((percent / 10 + 1) * 10).min(*Settings::TEXT_ZOOM.end()),
            Command::ZoomOut => (percent.saturating_sub(1) / 10 * 10).max(least),
            _ => 100,
        }
    }
}

impl Workspace {
    /// What a shortcut changes: the side the reader is in.
    pub(crate) fn zoom_in_use(&self, window: &Window, cx: &App) -> ZoomOf {
        let is_focused = match self.active_book() {
            Some(book) => book.output.read(cx).is_focused(window),
            None => (self.document_tab())
                .is_some_and(|tab| tab.read(cx).output_focus.is_focused(window)),
        };
        let pages = is_focused || self.output_fills(cx);
        if pages { ZoomOf::Pages } else { ZoomOf::Text }
    }

    pub(crate) fn change_zoom(
        &mut self,
        of: ZoomOf,
        command: Command,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match of {
            ZoomOf::Text => {
                if let Some(tab) = self.slides_in_front(cx) {
                    return tab.update(cx, |view, cx| view.zoom_slides(command, cx));
                }
                let percent = of.step(cx.global::<Settings>().text_zoom, command);
                self.change_settings(|settings| settings.text_zoom = percent, window, cx);
            }
            ZoomOf::Pages => self.change_output(cx, |output| {
                output.zoom = Some(of.step(output.percent(), command));
            }),
        }
    }

    /// The presentation whose slides one works on.
    fn slides_in_front(&self, cx: &App) -> Option<&Entity<DocumentView>> {
        self.document_tab()
            .filter(|tab| tab.read(cx).shows_slides())
    }

    /// Two fingers on the text or on the pages, or the wheel with the key of the zoom.
    pub(crate) fn zoom_gestures(&self, of: ZoomOf, cx: &Context<Self>) -> impl IntoElement + use<> {
        let workspace = cx.weak_entity();
        shell::interaction::zoom_gestures(move |by, at, window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.pinch(of, by, at, window, cx);
            });
        })
    }

    fn pinch(
        &mut self,
        of: ZoomOf,
        by: f32,
        at: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let now = match (of, self.output_in_front(cx)) {
            (ZoomOf::Text, _) => cx.global::<Settings>().text_zoom,
            (ZoomOf::Pages, Some((output, _))) => output.percent(),
            (ZoomOf::Pages, None) => return,
        };
        // Small moves add up to the next percent.
        let exact = self
            .pinched
            .filter(|exact| (exact - f32::from(now)).abs() <= 0.5);
        let exact = exact.unwrap_or(f32::from(now)) * by;
        let most = f32::from(*Settings::TEXT_ZOOM.end());
        let exact = exact.clamp(f32::from(of.least()), most);
        self.pinched = Some(exact);
        let percent = exact.round() as u16;
        if percent == now {
            return;
        }
        match of {
            ZoomOf::Text => {
                if let Some(sheet) = self.active_view() {
                    sheet.clone().update(cx, |sheet, _| sheet.zoom_at(at));
                } else if let Some(tab) = self.tabs.active() {
                    let editor = tab.read(cx).editor.clone();
                    editor.update(cx, |editor, _| editor.hold_text_at(at.y));
                }
                self.change_settings(|settings| settings.text_zoom = percent, window, cx);
            }
            ZoomOf::Pages => self.change_output(cx, |output| output.zoom_around(percent, at)),
        }
    }

    /// Back to the size at first.
    fn reset_zoom(&mut self, of: ZoomOf, window: &Window, cx: &mut Context<Self>) {
        match of {
            ZoomOf::Text => match self.slides_in_front(cx) {
                Some(tab) => tab.update(cx, |view, cx| view.set_slides_zoom(None, cx)),
                None => self.change_zoom(of, Command::ActualSize, window, cx),
            },
            ZoomOf::Pages => self.change_output(cx, |output| output.zoom = None),
        }
    }

    /// Smaller, the size now, larger.
    pub(crate) fn zoom_control(
        &self,
        of: ZoomOf,
        p: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let slides = self
            .slides_in_front(cx)
            .filter(|_| of == ZoomOf::Text)
            .map(|tab| tab.read(cx));
        let (id, label, reset, percent) = match of {
            ZoomOf::Text if let Some(slides) = slides => (
                "slides-zoom",
                key("text-zoom"),
                key("slides-fit"),
                slides.slides_zoom(),
            ),
            ZoomOf::Text => (
                "text-zoom",
                key("text-zoom"),
                key("actual-size"),
                Some(cx.global::<Settings>().text_zoom),
            ),
            ZoomOf::Pages => (
                "pages-zoom",
                key("pages-zoom"),
                key("fit-width"),
                self.output_in_front(cx).and_then(|(output, _)| output.zoom),
            ),
        };
        let size = percent.map_or_else(|| tr("zoom-fit"), zoom_label);
        let step = |command: Command| {
            command_button(command, command.icon(p), p, cx)
                .size(metrics::control_small(cx))
                .p(Pixels::ZERO)
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    workspace.change_zoom(of, command, window, cx);
                }))
        };
        let views = slides.map(|slides| {
            let is_all = slides.shows_all_slides();
            let has_thumbnails = cx.global::<Settings>().slide_thumbnails && !is_all;
            let views = [
                (Command::SlideThumbnails, has_thumbnails),
                (Command::AllSlides, is_all),
                (
                    Command::SlideNotes,
                    cx.global::<Settings>().slide_notes && !is_all,
                ),
                (Command::Present, false),
            ];
            views.map(|(command, is_on)| {
                command_button(command, command.icon(p), p, cx)
                    .when(is_on, |button| button.bg(p.selection))
                    .size(metrics::control_small(cx))
                    .p(Pixels::ZERO)
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.run(command, window, cx);
                    }))
            })
        });
        div()
            .id(id)
            .test_support()
            .role(Role::Group)
            .aria_label(tr(label))
            .flex()
            .flex_shrink_0()
            .items_center()
            .children(views.into_iter().flatten())
            .child(step(Command::ZoomOut))
            .child(
                button("reset-zoom", p, cx)
                    .h(metrics::control_small(cx))
                    .min_w(metrics::ZOOM_VALUE)
                    .px(metrics::S2)
                    .label_text(size, cx)
                    .tooltip(tr(reset))
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.reset_zoom(of, window, cx);
                    })),
            )
            .child(step(Command::ZoomIn))
    }
}
