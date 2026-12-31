//! The slides as small pictures at the side, which somebody can hide.

use folio_editor::command::{Copy, Cut, Paste, SelectAll};
use gpui_kit::{
    component::menu::{ContextMenuExt, PopupMenuItem},
    prelude::*,
    *,
};

use super::surface::SlideDrag;
use crate::{
    chrome::icon, commands::Command, document_view::DocumentView, l10n::tr, metrics,
    palette::Palette, preferences::Settings, scrollbar::PanelList, ui_assets::regular,
};

const WIDTH: f32 = 136.;
const SIDE: f32 = 10.;
const NUMBER: f32 = 24.;
const GAP: f32 = 12.;

pub(super) struct Strip {
    scroll: ScrollHandle,
    pub focus: FocusHandle,
    /// The slide that it was moved to.
    shown: Option<usize>,
}

impl Strip {
    pub fn new(cx: &mut App) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle().tab_stop(true),
            shown: None,
        }
    }
}

impl DocumentView {
    /// `None` where somebody hid it, and where all slides can be seen anyway.
    pub(super) fn render_strip(
        &mut self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let slides = self.slides.as_mut().filter(|slides| !slides.is_all())?;
        if !cx.global::<Settings>().slide_thumbnails {
            return None;
        }
        if slides.strip.shown.replace(slides.slide) != Some(slides.slide) {
            slides.strip.scroll.scroll_to_item(slides.slide);
        }
        let (count, focus) = (slides.count(), slides.strip.focus.clone());
        let scroll = slides.strip.scroll.clone();
        let has_focus = focus.is_focused(window);
        let thumbs: Vec<_> = (0..count)
            .map(|index| self.render_thumb(index, has_focus, p, cx))
            .collect();
        let list = div()
            .id("slides-strip-list")
            .flex_1()
            .min_h(Pixels::ZERO)
            .py(px(GAP / 2.))
            .children(thumbs);
        let strip = div()
            .id("slides-strip")
            .role(Role::List)
            .aria_label(tr("slides-thumbnails"))
            .test_support()
            .w(px(NUMBER + WIDTH + SIDE * 2.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(p.panel)
            .border_r(metrics::SEPARATOR)
            .border_color(p.border)
            .track_focus(&focus)
            .key_context("Slides")
            .on_key_down(cx.listener(Self::strip_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.finish_writing(window, cx);
                    if let Some(slides) = &view.slides {
                        slides.strip.focus.focus(window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|view, _: &Copy, _, cx| {
                view.copy_slide(cx);
            }))
            .on_action(cx.listener(|view, _: &Cut, window, cx| {
                if view.copy_slide(cx) {
                    view.run_for_slides(Command::DeleteSlide, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &Paste, window, cx| {
                view.paste_things(window, cx);
            }))
            .on_action(cx.listener(|view, _: &SelectAll, _, cx| {
                if let Some(slides) = &mut view.slides {
                    slides.picked = (0..slides.count()).collect();
                    cx.notify();
                }
            }))
            .child(PanelList::new("slides-strip-scroll", list).tracked(&scroll));
        Some(strip.into_any_element())
    }

    fn render_thumb(
        &self,
        index: usize,
        has_focus: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slides = self.slides.as_ref().expect("slides");
        let is_shown = slides.slide == index;
        let picked = slides.picked();
        let is_picked = picked.contains(&index);
        let image = slides.small_picture(index);
        let (width, height) = slides.size();
        let height = (WIDTH * height / width).round();
        let picture = image.clone();
        let picture = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                window.paint_quad(fill(bounds, white()));
                if let Some(image) = picture {
                    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
                }
            },
        );
        let drag = SlideDrag {
            view: cx.entity_id(),
            index,
            image,
            size: size(px(WIDTH), px(height)),
        };
        let outline = match (is_picked, has_focus) {
            (true, true) => p.accent_ink,
            (true, false) => p.accent_ink.opacity(0.55),
            _ => p.border,
        };
        let is_hidden = slides.is_hidden(index);
        let others = slides.others_on(index);
        let view = cx.entity();
        let number = slides.number_of(index);
        let goes = move |view: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            view.go_to_slide(index, window, cx);
            if let Some(slides) = &mut view.slides {
                // What the keys do here is about the slide.
                slides.choose(None);
            }
        };
        div()
            .id(("slide-thumb", index))
            .role(Role::ListItem)
            .aria_label(number.clone())
            .test_support()
            .relative()
            .w_full()
            .h(px(height + GAP))
            .px(px(SIDE))
            .flex()
            .items_center()
            .child(
                div()
                    .w(px(NUMBER))
                    .flex_none()
                    .text_size(metrics::text_small(cx))
                    .text_color(if is_shown { p.ink } else { p.muted })
                    .map(|of| match is_hidden {
                        true => of.child(icon(regular::EYE_OFF, metrics::ICON, p.muted)),
                        false => of.child(number),
                    }),
            )
            .child(
                div()
                    .w(px(WIDTH))
                    .h(px(height))
                    .flex_none()
                    .rounded(metrics::S3)
                    .border(if is_picked {
                        metrics::S2
                    } else {
                        metrics::SEPARATOR
                    })
                    .border_color(outline)
                    .overflow_hidden()
                    .child(
                        picture
                            .size_full()
                            .when(is_hidden, |picture| picture.opacity(0.4)),
                    ),
            )
            .children((!others.is_empty()).then(|| {
                let dot = |color| {
                    div()
                        .size(metrics::S8)
                        .rounded(metrics::RADIUS_FULL)
                        .bg(color)
                };
                div()
                    .absolute()
                    .left(px(SIDE))
                    .bottom(px(GAP))
                    .w(px(NUMBER))
                    .flex()
                    .flex_wrap()
                    .gap(metrics::S2)
                    .children(others.into_iter().take(6).map(dot))
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    // One of several may be the start of a drag of all of them.
                    let is_plain = !event.modifiers.modified();
                    if let Some(slides) = view.slides.as_mut().filter(|_| !is_plain || !is_picked) {
                        slides.pick(index, event.modifiers.shift, event.modifiers.secondary(cx));
                    }
                    goes(view, window, cx);
                }),
            )
            .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
                if let Some(slides) = &mut view.slides
                    && !event.modifiers().modified()
                {
                    slides.pick(index, false, false);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, _, window, cx| {
                    if let Some(slides) = view.slides.as_mut().filter(|_| !is_picked) {
                        slides.pick(index, false, false);
                    }
                    goes(view, window, cx);
                }),
            )
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .children(self.drop_zones(index, false, p, cx))
            .context_menu(move |menu, window, cx| {
                let menu = shell::widgets::tall_menu(menu, window);
                let item = |command: Command| command.popup_item(command.label(), p);
                let of_slide = [
                    ("cut", Box::new(Cut) as Box<dyn Action>),
                    ("copy", Box::new(Copy)),
                    ("paste", Box::new(Paste)),
                ];
                let menu = of_slide.into_iter().fold(menu, |menu, (label, action)| {
                    menu.item(PopupMenuItem::new(tr(label)).action(action))
                });
                let menu = menu.separator().item(item(Command::NewSlide));
                super::layouts::layout_menus(menu, &view, p, window, cx)
                    .item(item(Command::DuplicateSlide))
                    .item(item(Command::MoveSlideUp))
                    .item(item(Command::MoveSlideDown))
                    .item(item(Command::HideSlide).checked(is_hidden))
                    .item(item(Command::DeleteSlide))
                    .separator()
                    .item(item(Command::Present))
                    .item(item(Command::AllSlides))
                    .item(item(Command::SlideThumbnails).checked(true))
            })
            .into_any_element()
    }

    fn strip_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &self.slides else {
            return;
        };
        let modifiers = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if modifiers.secondary(cx) && !modifiers.shift && matches!(key, "up" | "down") {
            let command = match key {
                "up" => Command::MoveSlideUp,
                _ => Command::MoveSlideDown,
            };
            self.run_for_slides(command, window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let (slide, last) = (slides.slide, slides.count().saturating_sub(1));
        // With Shift, up to the next one too.
        let next = match key {
            "up" => Some(slide.saturating_sub(1)),
            "down" => Some((slide + 1).min(last)),
            _ => None,
        };
        let mut picked = slides.picked();
        if let Some(next) = next.filter(|_| modifiers.shift) {
            match picked.contains(&next) {
                true if next != slide => picked.retain(|at| *at != slide),
                true => {}
                false => picked.push(next),
            }
            picked.sort_unstable();
            self.go_to_slide(next, window, cx);
            if let Some(slides) = &mut self.slides {
                slides.picked = picked;
            }
            cx.stop_propagation();
            return;
        }
        if let Some(slides) = self
            .slides
            .as_mut()
            .filter(|_| matches!(key, "up" | "down" | "pageup" | "pagedown" | "home" | "end"))
        {
            slides.picked = Vec::new();
        }
        match key {
            "up" | "pageup" => self.go_to_slide(slide.saturating_sub(1), window, cx),
            "down" | "pagedown" => self.go_to_slide((slide + 1).min(last), window, cx),
            "home" => self.go_to_slide(0, window, cx),
            "end" => self.go_to_slide(last, window, cx),
            "enter" => self.run_for_slides(Command::NewSlide, window, cx),
            "backspace" | "delete" => self.run_for_slides(Command::DeleteSlide, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}
