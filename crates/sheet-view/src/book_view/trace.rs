//! Where the numbers come from and where they go: jumps to the cells of a formula, arrows over
//! the page, and the calculation of a formula step by step.
use std::{collections::HashSet, ops::Range};

use gpui_kit::{component::menu::PopupMenuItem, prelude::*, *};
use sheet_core::{Id, Place as Cell};
use sheet_format::{Area, Cells, Input};
use shell::{
    metrics,
    palette::Palette,
    widgets::{ButtonLabel as _, primary_button},
};

use super::{BookView, page::TITLE, select::Selected, typing::color};
use crate::{l10n::tr, typed::as_typed};

/// More arrows at once say nothing to anybody.
const MOST: usize = 400;
/// How near the pointer has to be to an arrow.
const NEAR: f32 = 4.;
/// The sign of another sheet.
const SIGN: Size<Pixels> = size(px(13.), px(10.));

/// From cells to a formula that reads them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Arrow {
    from: (Id, Cells),
    to: Cell,
}

#[derive(Default)]
pub(super) struct Arrows {
    all: Vec<Arrow>,
    /// The state of the book that they are of.
    state: u64,
}

/// An arrow on the page, or several that go to another sheet from the same cell.
struct Drawn {
    arrows: Vec<usize>,
    from: Point<Pixels>,
    to: Point<Pixels>,
    has_dot: bool,
    has_tip: bool,
    /// The end that is on another sheet.
    away: Option<Point<Pixels>>,
    clip: Bounds<Pixels>,
    /// Around the cells that it comes from, if they are several.
    around: Option<Bounds<Pixels>>,
    is_wrong: bool,
}

struct End {
    at: Point<Pixels>,
    is_seen: bool,
}

fn first(cells: Cells) -> (u32, u32) {
    (cells.row, cells.column)
}

/// The part of a line that is inside.
fn inside(
    from: Point<Pixels>,
    to: Point<Pixels>,
    room: Bounds<Pixels>,
) -> Option<(Point<Pixels>, Point<Pixels>)> {
    let (x, y) = (f32::from(from.x), f32::from(from.y));
    let (dx, dy) = (f32::from(to.x) - x, f32::from(to.y) - y);
    let (mut start, mut end) = (0f32, 1f32);
    let sides = [
        (-dx, x - f32::from(room.left())),
        (dx, f32::from(room.right()) - x),
        (-dy, y - f32::from(room.top())),
        (dy, f32::from(room.bottom()) - y),
    ];
    for (by, left) in sides {
        if by == 0. {
            if left < 0. {
                return None;
            }
        } else if by < 0. {
            start = start.max(left / by);
        } else {
            end = end.min(left / by);
        }
    }
    let at = |part: f32| point(px(x + dx * part), px(y + dy * part));
    (start < end).then(|| (at(start), at(end)))
}

fn distance(at: Point<Pixels>, from: Point<Pixels>, to: Point<Pixels>) -> f32 {
    let vector = |a: Point<Pixels>, b: Point<Pixels>| (f32::from(b.x - a.x), f32::from(b.y - a.y));
    let ((lx, ly), (px, py)) = (vector(from, to), vector(from, at));
    let length = lx * lx + ly * ly;
    let part = match length > 0. {
        true => ((px * lx + py * ly) / length).clamp(0., 1.),
        false => 0.,
    };
    (px - lx * part).hypot(py - ly * part)
}

impl Drawn {
    fn is_at(&self, at: Point<Pixels>) -> bool {
        if let Some(away) = self.away
            && Bounds::centered_at(away, SIGN + size(px(6.), px(6.))).contains(&at)
        {
            return true;
        }
        self.clip.contains(&at)
            && inside(self.from, self.to, self.clip)
                .is_some_and(|(from, to)| distance(at, from, to) <= NEAR)
    }

    fn paint(&self, dark: bool, p: Palette, window: &mut Window) {
        let ink = if self.is_wrong {
            p.markup
        } else {
            color(0, dark)
        };
        window.with_content_mask(Some(ContentMask { bounds: self.clip }), |window| {
            if let Some(around) = self.around {
                window.paint_quad(outline(around, ink, BorderStyle::Solid));
            }
            if let Some((from, to)) = inside(self.from, self.to, self.clip) {
                let mut line = PathBuilder::stroke(px(1.5));
                if self.away.is_some() {
                    line = line.dash_array(&[px(4.), px(3.)]);
                }
                line.move_to(from);
                line.line_to(to);
                if let Ok(line) = line.build() {
                    window.paint_path(line, ink);
                }
            }
            if self.has_dot {
                let dot = Bounds::centered_at(self.from, size(px(6.), px(6.)));
                window.paint_quad(fill(dot, ink).corner_radii(px(3.)));
            }
            if self.has_tip {
                let (dx, dy) = (
                    f32::from(self.to.x - self.from.x),
                    f32::from(self.to.y - self.from.y),
                );
                let length = dx.hypot(dy).max(1.);
                let (dx, dy) = (dx / length, dy / length);
                let back = |far: f32, aside: f32| {
                    self.to - point(px(dx * far - dy * aside), px(dy * far + dx * aside))
                };
                let mut tip = PathBuilder::fill();
                tip.add_polygon(&[self.to, back(10., 4.), back(10., -4.)], true);
                if let Ok(tip) = tip.build() {
                    window.paint_path(tip, ink);
                }
            }
            if let Some(away) = self.away {
                // A small sheet.
                let sheet = Bounds::centered_at(away, SIGN);
                window.paint_quad(fill(sheet, p.paper).border_widths(px(1.)).border_color(ink));
                let head = Bounds::new(sheet.origin, size(sheet.size.width, px(3.)));
                window.paint_quad(fill(head, ink));
                let column = Bounds::new(
                    sheet.origin + point(px(4.), px(3.)),
                    size(px(1.), sheet.size.height - px(3.)),
                );
                window.paint_quad(fill(column, ink));
            }
        });
    }
}

impl BookView {
    // Jumps ------------------------------------------------------------------

    /// Goes to the cells that the formula of the active cell reads. False if there are none.
    pub(super) fn go_to_precedents(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let read = self.active().map(|cell| self.book.precedents(cell));
        self.go_to_all(&read.unwrap_or_default(), window, cx)
    }

    pub(super) fn go_to_dependents(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((id, row, column)) = self.active() else {
            return false;
        };
        let mut readers = self.book.readers(id, Cells::cell(row, column));
        // Those that one sees already come first.
        readers.sort_by_key(|(of, ..)| *of != id);
        let cell = |(id, row, column)| (id, Cells::cell(row, column));
        let readers: Vec<_> = readers.into_iter().map(cell).collect();
        self.go_to_all(&readers, window, cx)
    }

    /// Selects all of these that are in the same section as the first, which gets the caret.
    fn go_to_all(
        &mut self,
        places: &[(Id, Cells)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((id, cells)) = places.first().copied() else {
            return false;
        };
        self.go_to(id, cells, window, cx);
        let mut areas: Vec<Area> = Vec::new();
        for (_, cells) in places.iter().filter(|(of, _)| *of == id) {
            let area = Area::Cells(*cells);
            if !areas.contains(&area) {
                areas.push(area);
            }
        }
        if areas.len() > 1 {
            areas.reverse();
            let selected = Selected {
                areas,
                anchor: first(cells),
                head: (cells.last_row, cells.last_column),
                ..Selected::cell(id, cells.row, cells.column)
            };
            self.select(selected, cx);
        }
        true
    }

    // Arrows -----------------------------------------------------------------

    /// Arrows from the cells that the formula reads, and each time from those that these read.
    pub(super) fn trace_precedents(&mut self, cx: &mut Context<Self>) {
        self.trace(true, cx);
    }

    /// Arrows to the formulas that read the cell, and each time to those that read these.
    pub(super) fn trace_dependents(&mut self, cx: &mut Context<Self>) {
        self.trace(false, cx);
    }

    fn trace(&mut self, back: bool, cx: &mut Context<Self>) {
        self.keep_arrows();
        let Some(cell) = self.active() else { return };
        self.notice = None;
        let mut level = vec![cell];
        let mut seen = HashSet::from([cell]);
        let mut is_first = true;
        loop {
            let there = match back {
                true => self.arrows_to(&level),
                false => self.arrows_from(&level),
            };
            let mut new = Vec::new();
            for arrow in &there {
                if !self.arrows.all.contains(arrow) && !new.contains(arrow) {
                    new.push(arrow.clone());
                }
            }
            if !new.is_empty() {
                let room = MOST.saturating_sub(self.arrows.all.len());
                if new.len() > room {
                    self.notice = Some(tr("trace-too-many"));
                }
                self.arrows.all.extend(new.into_iter().take(room));
                break;
            }
            level.clear();
            for arrow in there {
                let next = match back {
                    true => self.book.formulas_among(arrow.from.0, arrow.from.1),
                    false => vec![arrow.to],
                };
                level.extend(next.into_iter().filter(|cell| seen.insert(*cell)));
            }
            level.truncate(MOST);
            if level.is_empty() {
                let none = match (back, is_first) {
                    (true, true) => "no-precedents",
                    (false, true) => "no-dependents",
                    _ => "trace-end",
                };
                self.notice = Some(tr(none));
                break;
            }
            is_first = false;
        }
        cx.notify();
    }

    fn arrows_to(&self, cells: &[Cell]) -> Vec<Arrow> {
        let arrows = cells.iter().flat_map(|to| {
            let read = self.book.precedents(*to).into_iter();
            read.map(|from| Arrow { from, to: *to })
        });
        arrows.collect()
    }

    fn arrows_from(&self, cells: &[Cell]) -> Vec<Arrow> {
        let cells: Vec<_> = cells
            .iter()
            .map(|(id, row, column)| (*id, Cells::cell(*row, *column)))
            .collect();
        let readers = self.book.readers_of(&cells).into_iter();
        let arrow = |(index, to): (usize, Cell)| Arrow {
            from: cells[index],
            to,
        };
        readers.map(arrow).collect()
    }

    pub(super) fn remove_arrows(&mut self, cx: &mut Context<Self>) {
        self.arrows.all.clear();
        cx.notify();
    }

    /// After a change an arrow stays only if it is still true.
    pub(super) fn keep_arrows(&mut self) {
        let state = self.book.state();
        if self.arrows.state == state {
            return;
        }
        self.arrows.state = state;
        let book = &self.book;
        self.arrows.all.retain(|Arrow { from, to }| {
            [from.0, to.0].iter().all(|id| book.section(*id).is_ok())
                && book
                    .precedents(*to)
                    .iter()
                    .any(|(id, cells)| *id == from.0 && cells.intersects(&from.1))
        });
    }

    /// Where a cell is on the page, also when it is out of sight. Nothing on another sheet.
    fn end_of(&self, id: Id, (row, column): (u32, u32)) -> Option<End> {
        if let Some(frame) = self.pane.frame.grid(id) {
            let rect = frame.rect(frame.shape.whole(Cells::cell(row, column)));
            // Beside the number and not over it.
            let aside = (rect.size.width / 2.).min(px(12. * self.zoom));
            let at = point(rect.left() + aside, rect.center().y);
            return Some(End {
                at,
                is_seen: frame.room_of(row, column).contains(&at) && frame.clip.contains(&at),
            });
        }
        let place = self
            .pane
            .frame
            .places
            .iter()
            .find(|place| place.id == Some(id))?;
        let card = self.pane.frame.card;
        let top = f64::from(card.top()) + place.top - self.pane.scroll.top();
        let y = match place.folded {
            true => top + TITLE / 2.,
            false if top < f64::from(card.top()) => top + place.height,
            false => top,
        };
        Some(End {
            at: point(card.left() + px(80.), px(y as f32)),
            is_seen: false,
        })
    }

    fn drawn(&self) -> Vec<Drawn> {
        let mut drawn: Vec<Drawn> = Vec::new();
        // One sign for all that a cell has on other sheets.
        let mut signs: Vec<(bool, Cell, usize)> = Vec::new();
        for (index, Arrow { from, to }) in self.arrows.all.iter().enumerate() {
            let start = self.end_of(from.0, first(from.1));
            let end = self.end_of(to.0, (to.1, to.2));
            let within = |id: Id| {
                self.pane.frame.grid(id).map(|frame| {
                    let corner = point(frame.numbers_right(), frame.letters_bottom());
                    Bounds::from_corners(corner, frame.clip.bottom_right().max(&corner))
                })
            };
            let is_wrong = {
                let cell = (from.0, from.1.row, from.1.column);
                from.1.is_single()
                    && matches!(self.book.value(cell.0, cell.1, cell.2), Input::Error(_))
            };
            let (is_back, here, cell) = match (start, end) {
                (Some(start), Some(end)) => {
                    let clip = match from.0 == to.0 {
                        true => within(from.0),
                        false => Some(self.pane.frame.card),
                    };
                    let around = (!from.1.is_single())
                        .then(|| self.pane.frame.grid(from.0).map(|frame| frame.rect(from.1)))
                        .flatten();
                    drawn.push(Drawn {
                        arrows: vec![index],
                        from: start.at,
                        to: end.at,
                        has_dot: start.is_seen,
                        has_tip: end.is_seen,
                        away: None,
                        clip: clip.unwrap_or(self.pane.frame.card),
                        around,
                        is_wrong,
                    });
                    continue;
                }
                (None, Some(end)) => (true, end, *to),
                (Some(start), None) => (false, start, (from.0, from.1.row, from.1.column)),
                (None, None) => continue,
            };
            if !here.is_seen {
                continue;
            }
            let same = signs.iter().find(|(b, of, _)| *b == is_back && *of == cell);
            if let Some((_, _, at)) = same {
                drawn[*at].arrows.push(index);
                drawn[*at].is_wrong |= is_wrong;
                continue;
            }
            let card = self.pane.frame.card;
            // Precedents are above at the left and dependents below at the right, if there is room.
            let mut by = match is_back {
                true => point(px(-34.), px(-28.)),
                false => point(px(34.), px(28.)),
            };
            if here.at.x + by.x < card.left() + SIGN.width {
                by.x = -by.x;
            }
            if here.at.y + by.y < card.top() + SIGN.height
                || here.at.y + by.y > card.bottom() - SIGN.height
            {
                by.y = -by.y;
            }
            let away = here.at + by;
            let (from, to) = match is_back {
                true => (away, here.at),
                false => (here.at, away),
            };
            signs.push((is_back, cell, drawn.len()));
            drawn.push(Drawn {
                arrows: vec![index],
                from,
                to,
                has_dot: !is_back,
                has_tip: is_back,
                away: Some(away),
                clip: card,
                around: None,
                is_wrong,
            });
        }
        drawn
    }

    pub(super) fn paint_arrows(&self, window: &mut Window, cx: &App) {
        let p = Palette::interface(cx);
        for drawn in self.drawn() {
            drawn.paint(p.dark, p, window);
        }
    }

    /// The arrows under the pointer. The cells at their ends are still cells.
    fn arrows_at(&self, at: Point<Pixels>) -> Vec<usize> {
        if self.arrows.all.is_empty() || !self.pane.frame.card.contains(&at) {
            return Vec::new();
        }
        let is_end = |arrow: &Arrow| {
            let ends = [
                (arrow.from.0, arrow.from.1),
                (arrow.to.0, Cells::cell(arrow.to.1, arrow.to.2)),
            ];
            ends.into_iter().any(|(id, cells)| {
                let frame = self.pane.frame.grid(id);
                frame.is_some_and(|frame| frame.rect(cells).contains(&at))
            })
        };
        let mut drawn = self.drawn();
        drawn.retain(|drawn| drawn.is_at(at) && !is_end(&self.arrows.all[drawn.arrows[0]]));
        drawn.pop().map(|drawn| drawn.arrows).unwrap_or_default()
    }

    pub(super) fn is_on_arrow(&self) -> bool {
        self.pointer
            .is_some_and(|at| !self.arrows_at(at).is_empty())
    }

    /// A press on an arrow. The second one goes to its other end.
    pub(super) fn press_arrow(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.button != MouseButton::Left || self.typing.is_some() {
            return false;
        }
        let arrows = self.arrows_at(event.position);
        if arrows.is_empty() {
            return false;
        }
        window.prevent_default();
        self.focus_view(window, cx);
        if event.click_count != 2 {
            return true;
        }
        let here = |id: Id| self.end_of(id, (1, 1)).is_some();
        let active = self.active();
        let ends: Vec<(Id, Cells)> = arrows
            .into_iter()
            .map(|index| {
                let Arrow { from, to } = &self.arrows.all[index];
                let reader = (to.0, Cells::cell(to.1, to.2));
                let goes_back = match (here(from.0), here(to.0)) {
                    (true, true) => active == Some(*to),
                    (is_here, _) => !is_here,
                };
                if goes_back { *from } else { reader }
            })
            .collect();
        if let [(id, cells)] = ends[..] {
            self.go_to(id, cells, window, cx);
            return true;
        }
        let view = cx.weak_entity();
        let named: Vec<_> = ends
            .into_iter()
            .map(|(id, cells)| {
                let section = self.book.section(id).map(|section| section.name.clone());
                (
                    id,
                    cells,
                    format!("{}!{cells}", section.unwrap_or_default()),
                )
            })
            .collect();
        self.open_popup(event.position, window, cx, move |menu, _, _| {
            named.into_iter().fold(menu, |menu, (id, cells, name)| {
                let view = view.clone();
                let item = PopupMenuItem::new(name).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| view.go_to(id, cells, window, cx));
                });
                menu.item(item)
            })
        });
        true
    }

    // Step by step -----------------------------------------------------------

    pub(super) fn evaluate_formula(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cell) = self.active() else { return };
        let Some(steps) = self.book.steps_of(cell) else {
            self.notice = Some(tr("no-formula-here"));
            return cx.notify();
        };
        let numbers = self.book.numbers();
        let steps: Vec<String> = steps.iter().map(|step| as_typed(step, numbers)).collect();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let content = StepsBox {
            view: cx.weak_entity(),
            name: self.book.place_name(cell).into(),
            result: self.book.shown_text(cell.0, cell.1, cell.2).into(),
            steps,
            focus,
        };
        let content = cx.new(|_| content);
        self.notice = None;
        self.show_box(content.into(), cx);
    }

    #[cfg(test)]
    pub(crate) fn arrow_names(&self) -> Vec<String> {
        let name =
            |(id, cells): (Id, Cells)| format!("{}!{cells}", self.book.section(id).unwrap().name);
        let arrows = self.arrows.all.iter();
        arrows
            .map(|arrow| format!("{} > {}", name(arrow.from), self.book.place_name(arrow.to)))
            .collect()
    }
}

/// The part of a formula that is not the same in the next step.
fn changed(now: &str, next: &str) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '!' | '\'');
    let same = |(a, b): &(char, char)| a == b;
    let start: usize = now
        .chars()
        .zip(next.chars())
        .take_while(same)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let (rest, other) = (&now[start..], &next[start..]);
    let end: usize = rest
        .chars()
        .rev()
        .zip(other.chars().rev())
        .take_while(same)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let (mut start, mut end) = (start, now.len() - end);
    // Whole names and numbers.
    let after = now[end..].chars().next();
    if now[..end].chars().next_back().is_some_and(is_word) && after.is_some_and(is_word)
        || start == end
    {
        end += now[end..]
            .chars()
            .take_while(|c| is_word(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    }
    if now[start..end].chars().next().is_some_and(is_word) {
        let before = now[..start].chars().rev().take_while(|c| is_word(*c));
        start -= before.map(char::len_utf8).sum::<usize>();
    }
    start..end
}

/// A formula with all the steps to its result. What each step calculates is marked.
struct StepsBox {
    view: WeakEntity<BookView>,
    name: SharedString,
    result: SharedString,
    steps: Vec<String>,
    focus: FocusHandle,
}

impl Render for StepsBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let last = self.steps.len() - 1;
        let steps = self.steps.iter().enumerate().map(|(index, step)| {
            let text = StyledText::new(step.clone());
            let text = match self.steps.get(index + 1) {
                Some(next) => {
                    let style = HighlightStyle {
                        background_color: Some(p.selection),
                        ..Default::default()
                    };
                    text.with_highlights([(changed(step, next), style)])
                }
                None => text,
            };
            div()
                .flex()
                .gap(metrics::S8)
                .py(metrics::S4)
                .when(index > 0, |row| {
                    row.border_t(metrics::SEPARATOR).border_color(p.border)
                })
                .child(div().flex_none().w(px(10.)).text_color(p.muted).child("="))
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .when(index == last, |row| row.font_weight(FontWeight::SEMIBOLD))
                        .child(text),
                )
        });
        let steps: Vec<_> = steps.collect();
        let view = self.view.clone();
        shell::interaction::floating_surface(p)
            .id("steps-box")
            .test_support()
            .track_focus(&self.focus)
            .role(Role::Dialog)
            .aria_label(tr("evaluate-formula"))
            .shadow_lg()
            .w(px(560.))
            .p(metrics::S12)
            .flex()
            .flex_col()
            .gap(metrics::S8)
            .font_family(super::FAMILY)
            .text_size(metrics::text(cx))
            .text_color(p.ink)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(metrics::S12)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name.clone())
                    .child(self.result.clone()),
            )
            .child(
                div()
                    .id("steps")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .font_family("JetBrains Mono")
                    .text_size(metrics::text_small(cx))
                    .children(steps),
            )
            .child(
                div().flex().justify_end().child(
                    primary_button("steps-done", p, cx)
                        .label_text(tr("close"), cx)
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |view, cx| view.close_popup(window, cx));
                        }),
                ),
            )
    }
}
