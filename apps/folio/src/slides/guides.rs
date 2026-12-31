//! Lines over the slides to line things up with: guides, which somebody puts and drags, and one
//! at each square.

use gpui_kit::{prelude::*, *};
use slide_format::Guides;

use super::{
    Slides,
    format::Number,
    hand::{self, Lines, Point as At},
};
use crate::{document_view::DocumentView, metrics, palette::Palette, preferences::Settings};

/// How near the mouse takes a guide, in points of the window.
const TAKES: f32 = 4.;
/// How far a guide goes over the edge of the slide, where it can always be taken.
const OVER: f32 = 10.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GuideAt {
    is_upright: bool,
    index: usize,
}

pub(super) struct Held {
    guide: GuideAt,
    /// Where it is now, in points of the slide.
    at: f32,
    /// The mouse has a new one, and the one below stays.
    is_copy: bool,
    is_moved: bool,
}

/// One square apart, over a length of a slide of this width.
fn gridlines(length: f32, width: f32) -> Vec<f32> {
    let square = width / 16.;
    let count = (length / square).ceil() as usize;
    (1..count).map(|line| line as f32 * square).collect()
}

impl Slides {
    fn guides(&self) -> Guides {
        let look = self.deck.look();
        let own = look.and_then(|look| Guides::read(look.get("guides")?));
        let (width, height) = self.size();
        own.unwrap_or_else(|| Guides::usual(f64::from(16. * height / width)))
    }

    /// Where they are in points of the slide, if they can be seen.
    pub(super) fn guide_lines(&self, cx: &App) -> Lines {
        if !cx.global::<Settings>().slide_guides {
            return Lines::default();
        }
        let square = self.size().0 / 16.;
        let guides = self.guides();
        let of = |lines: Vec<f64>| lines.iter().map(|at| *at as f32 * square).collect();
        (of(guides.upright), of(guides.level))
    }

    /// The lines that things go to: the guides and the gridlines that can be seen.
    pub(super) fn held_by(&self, cx: &App) -> Lines {
        let (mut across, mut down) = self.guide_lines(cx);
        if cx.global::<Settings>().slide_gridlines {
            let (width, height) = self.size();
            across.extend(gridlines(width, width));
            down.extend(gridlines(height, width));
        }
        (across, down)
    }

    pub(super) fn guide_at(&self, (x, y): At, cx: &App) -> Option<GuideAt> {
        if self.is_all() {
            return None;
        }
        let zoom = self.zoom();
        let (width, height) = self.size();
        let over = OVER / zoom;
        let is_on = |at: f32, length: f32| (-over..=length + over).contains(&at);
        let (upright, level) = self.guide_lines(cx);
        let near = |lines: &[f32], at: f32| {
            let mut lines = lines.iter();
            lines.rposition(|line| (line - at).abs() * zoom <= TAKES)
        };
        let find = |is_upright: bool| {
            let index = match is_upright {
                true => near(&upright, x).filter(|_| is_on(y, height)),
                false => near(&level, y).filter(|_| is_on(x, width)),
            }?;
            Some(GuideAt { is_upright, index })
        };
        find(true).or_else(|| find(false))
    }

    /// The mouse takes the guide at a point. `false` if there is none.
    pub(super) fn take_guide(&mut self, at: At, is_copy: bool, cx: &App) -> bool {
        let Some(guide) = self.guide_at(at, cx) else {
            return false;
        };
        self.guide = Some(Held {
            guide,
            at: if guide.is_upright { at.0 } else { at.1 },
            is_copy,
            is_moved: false,
        });
        true
    }
}

impl DocumentView {
    fn guide_dragged(&mut self, mouse: Point<Pixels>, exact: bool, cx: &mut Context<Self>) {
        let at = self.on_slide(mouse);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let zoom = slides.zoom();
        let Some((is_upright, was, is_moved)) = slides
            .guide
            .as_ref()
            .map(|held| (held.guide.is_upright, held.at, held.is_moved))
        else {
            return;
        };
        let to = if is_upright { at.0 } else { at.1 };
        if !is_moved && (to - was).abs() * zoom < TAKES {
            return;
        }
        // It lines up with the things, as they do with it.
        let lines = slides.scene().map(|scene| scene.lines(&[]));
        let (across, down) = lines.unwrap_or_default();
        let lines = if is_upright { across } else { down };
        if let Some(held) = &mut slides.guide {
            held.at = match exact {
                true => to,
                false => hand::snap(to, &[0.], &lines, &[]),
            };
            held.is_moved = true;
        }
        cx.notify();
    }

    /// Over the edge of the slide it goes away.
    fn guide_released(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let Some(held) = slides.guide.take() else {
            return;
        };
        cx.notify();
        if !held.is_moved {
            return;
        }
        let (width, height) = slides.size();
        let GuideAt { is_upright, index } = held.guide;
        let length = if is_upright { width } else { height };
        let is_there = (0. ..=length).contains(&held.at);
        let at = f64::from(held.at * 16. / width);
        let change = |lines: &mut Vec<f64>| match (held.is_copy, is_there) {
            (true, true) => lines.push(at),
            (true, false) => {}
            (false, true) => lines[index] = at,
            (false, false) => {
                lines.remove(index);
            }
        };
        self.change_guides(is_upright, change, window, cx);
    }

    fn change_guides(
        &mut self,
        is_upright: bool,
        change: impl FnOnce(&mut Vec<f64>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let was = slides.guides();
        let mut guides = was.clone();
        change(if is_upright {
            &mut guides.upright
        } else {
            &mut guides.level
        });
        if guides != was {
            self.set_slides_look("guides", Some(&guides.to_string()), window, cx);
        }
    }

    /// A new one is in the middle, or beside those that are there.
    pub(super) fn add_guide(
        &mut self,
        is_upright: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slides) = &self.slides else {
            return;
        };
        let (width, height) = slides.size();
        let length = if is_upright {
            16.
        } else {
            16. * f64::from(height / width)
        };
        let add = |lines: &mut Vec<f64>| {
            let is_free = |at: &f64| lines.iter().all(|line| (line - at).abs() > 0.1);
            let beside = (0..16).map(|by| length / 2. + f64::from(by));
            let at = beside.take_while(|at| *at <= length).find(is_free);
            lines.push(at.unwrap_or(length / 4.));
        };
        self.change_guides(is_upright, add, window, cx);
    }

    /// Deletes the one that the menu was opened on.
    pub(super) fn delete_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let slides = self.slides.as_mut();
        let Some(guide) = slides.and_then(|slides| slides.pointed_guide.take()) else {
            return;
        };
        let remove = |lines: &mut Vec<f64>| {
            if guide.index < lines.len() {
                lines.remove(guide.index);
            }
        };
        self.change_guides(guide.is_upright, remove, window, cx);
    }

    /// The lines over the slides that are in view, and what the mouse does to one of them.
    pub(super) fn render_guides(&self, p: Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(slides) = &self.slides else {
            return Vec::new();
        };
        let settings = cx.global::<Settings>();
        let (width, height) = slides.size();
        let (mut upright, mut level) = slides.guide_lines(cx);
        let held = slides.guide.as_ref().filter(|held| held.is_moved);
        if let Some(held) = held {
            let lines = match held.guide.is_upright {
                true => &mut upright,
                false => &mut level,
            };
            match lines.get_mut(held.guide.index).filter(|_| !held.is_copy) {
                Some(line) => *line = held.at,
                None => lines.push(held.at),
            }
        }
        let grid: Lines = match settings.slide_gridlines {
            true => (gridlines(width, width), gridlines(height, width)),
            false => Lines::default(),
        };
        let faint = rgb(0x808890);
        let color = rgb(0xe0701a);
        let mut shown = Vec::new();
        for index in slides.in_view() {
            let sheet = slides.sheet(index);
            let zoom = slides.zoom();
            let lines = (grid.clone(), (upright.clone(), level.clone()));
            let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let mut draw = |lines: &Lines, over: f32, color: Hsla, dash: [f32; 2]| {
                    let mut line = |from: At, to: At| {
                        let at = |(x, y): At| bounds.origin + point(px(x), px(y));
                        let mut path = PathBuilder::stroke(metrics::SEPARATOR);
                        path = path.dash_array(&dash.map(px));
                        path.move_to(at(from));
                        path.line_to(at(to));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    };
                    for x in &lines.0 {
                        line((x * zoom, -over), (x * zoom, height * zoom + over));
                    }
                    for y in &lines.1 {
                        line((-over, y * zoom), (width * zoom + over, y * zoom));
                    }
                };
                draw(&lines.0, 0., Hsla::from(faint).opacity(0.45), [1., 3.]);
                draw(&lines.1, OVER, color.into(), [5., 3.]);
            };
            let whole = folio_print::Rect {
                left: 0.,
                top: 0.,
                width,
                height,
            };
            let lines = canvas(|_, _, _| (), paint).size_full();
            shown.push(sheet.place(whole).child(lines).into_any_element());
        }
        let guide = slides.guide.as_ref().map(|held| held.guide);
        if let Some(guide) = guide.or(slides.over_guide) {
            let cursor = match guide.is_upright {
                true => CursorStyle::ResizeColumn,
                false => CursorStyle::ResizeRow,
            };
            // The mouse has it wherever it goes.
            let over = div().absolute().size_full().cursor(cursor);
            shown.push(over.into_any_element());
        }
        if let Some(held) = held {
            let unit = self.field_values(cx).length_unit();
            let said = Number::Left.written(held.at, unit);
            let sheet = slides.sheet(slides.slide);
            let (left, top) = match held.guide.is_upright {
                true => (held.at + 6. / slides.zoom(), 6. / slides.zoom()),
                false => (6. / slides.zoom(), held.at + 6. / slides.zoom()),
            };
            let corner = folio_print::Rect {
                left,
                top,
                width: 0.,
                height: 0.,
            };
            let label = div()
                .px(metrics::S4)
                .rounded(metrics::S3)
                .bg(p.panel)
                .text_color(p.ink)
                .text_size(metrics::text_small(cx))
                .whitespace_nowrap()
                .child(said);
            shown.push(sheet.place(corner).child(label).into_any_element());
        }
        if slides.guide.is_some() {
            shown.push(self.watch_guide(cx).into_any_element());
        }
        shown
    }

    /// The mouse has a guide, also outside of the slide and of the window.
    fn watch_guide(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moves = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let exact = event.modifiers.secondary(cx);
                    moves.update(cx, |view, cx| match event.pressed_button {
                        Some(MouseButton::Left) => view.guide_dragged(event.position, exact, cx),
                        // The button went up where the window did not see it.
                        _ => view.guide_released(window, cx),
                    });
                    cx.stop_propagation();
                });
                let ends = view.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let exact = event.modifiers.secondary(cx);
                        ends.update(cx, |view, cx| {
                            view.guide_dragged(event.position, exact, cx);
                            view.guide_released(window, cx);
                        });
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}
