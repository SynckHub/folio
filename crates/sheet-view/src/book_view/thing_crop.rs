//! The tools for a picture on the cells: cropping it, its own size, and what it shows, for
//! somebody who does not see it.
use folio_editor::CropFrame;
use folio_format::Crop;
use folio_print::Rect as Room;
use gpui_kit::{prelude::*, *};
use sheet_core::{
    Id, OnCells,
    over::{Lies, lies, put},
};
use shell::{
    palette::Palette,
    panels::tools::{self, PictureTool, TextField},
};
use slide_format::{Kind, Thing};

use super::{
    BookEvent, BookView, Drag,
    thing_edits::PICTURE,
    things::{POINTS, Pane, middle, over, turn, turned},
};
use crate::{commands::Command, l10n::tr, shape::Shape};

/// A picture whose whole is seen, to drag the edges of what is left of it.
pub(super) struct Cropping {
    id: Id,
    key: i32,
    frame: CropFrame,
    /// How large the whole picture is by itself, in points.
    size: (f32, f32),
    /// Its border on each side: left, top, right, bottom, in points.
    border: [f32; 4],
    /// The picture as it is in the text. When that changes in another way, the cropping ends.
    written: Thing,
}

/// A picture that is cropped now, in pixels from the corner of the first cell.
struct Cropped {
    whole: [f64; 4],
    /// The room that it has with what is left of it now.
    room: [f64; 4],
}

fn is_picture(on: &OnCells) -> bool {
    matches!(on.thing.kind, Kind::Picture(_))
}

impl Cropping {
    /// `None` while the picture cannot be seen.
    fn now(&self, room: [f64; 4], zoom: f64) -> Cropped {
        let pixels = |points: f32| f64::from(points / POINTS) * zoom;
        let points = |pixels: f64| (pixels / zoom) as f32 * POINTS;
        let [left, top, right, bottom] = self.border;
        let inner = Room {
            left,
            top,
            width: (points(room[2] - room[0]) - left - right).max(1.),
            height: (points(room[3] - room[1]) - top - bottom).max(1.),
        };
        let (seen, crop) = folio_print::picture_room(&self.written, inner, self.size);
        let part = |cut: u16| f32::from(cut) / f32::from(Crop::WHOLE);
        let (across, down) = crop.left_over();
        let (width, height) = (seen.width / across, seen.height / down);
        let (x, y) = (
            seen.left - width * part(crop.left),
            seen.top - height * part(crop.top),
        );
        let place = |x: f32, y: f32| (room[0] + pixels(x), room[1] + pixels(y));
        let (from, to) = (place(x, y), place(x + width, y + height));
        let crop = self.frame.crop();
        let start = place(
            x + width * part(crop.left) - left,
            y + height * part(crop.top) - top,
        );
        let end = place(
            x + width * (1. - part(crop.right)) + right,
            y + height * (1. - part(crop.bottom)) + bottom,
        );
        Cropped {
            whole: [from.0, from.1, to.0, to.1],
            room: [start.0, start.1, end.0, end.1],
        }
    }
}

impl BookView {
    pub(crate) fn is_cropping(&self) -> bool {
        self.things.cropping.is_some()
    }

    /// Whether this one is cropped.
    pub(super) fn crops(&self, id: Id, key: i32) -> bool {
        let cropping = self.things.cropping.as_ref();
        cropping.is_some_and(|cropping| (cropping.id, cropping.key) == (id, key))
    }

    /// The picture that is chosen alone.
    fn chosen_picture(&self) -> Option<(Id, &OnCells)> {
        let id = self.things.chosen.as_ref()?.id;
        let [on] = self.chosen_on()[..] else {
            return None;
        };
        is_picture(on).then_some((id, on))
    }

    /// It is over when something else is chosen, or when the picture changed in another way.
    pub(super) fn check_cropping(&mut self) {
        let is_on = self.things.cropping.as_ref().is_some_and(|cropping| {
            let chosen = self.chosen_picture();
            chosen.is_some_and(|(id, on)| {
                (id, on.key) == (cropping.id, cropping.key) && on.thing == cropping.written
            })
        });
        if !is_on {
            self.things.cropping = None;
        }
    }

    pub(super) fn stop_cropping(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.things.cropping.take().is_some()
    }

    /// Shows the whole picture that is chosen. Once more, and it is done.
    fn crop_picture(&mut self, cx: &mut Context<Self>) {
        if self.stop_cropping(cx) {
            return;
        }
        let made = self.chosen_picture().and_then(|(id, on)| {
            let shape = self.pane.shapes.get(&id)?;
            let zoom = f64::from(self.zoom);
            let lies = lies(shape.axes(), on, zoom)?;
            let [left, top, ..] = lies.room();
            let over = over(on.thing.clone(), None, lies, (left, top), zoom);
            let (size, inner) = folio_print::picture_over(&over, self.resources())?;
            let room = over.place.rect();
            let mut cropping = Cropping {
                id,
                key: on.key,
                frame: CropFrame::new(on.thing.attributes.crop()),
                size,
                border: [
                    inner.left,
                    inner.top,
                    room.width - inner.left - inner.width,
                    room.height - inner.top - inner.height,
                ],
                written: on.thing.clone(),
            };
            // One that fills its room is cut by that too.
            let inside = Room {
                left: 0.,
                top: 0.,
                ..inner
            };
            let (_, crop) = folio_print::picture_room(&on.thing, inside, size);
            cropping.frame = CropFrame::new(crop);
            Some(cropping)
        });
        self.things.cropping = made;
    }

    /// The whole picture as it is on the screen.
    fn whole_on(&self, shape: &Shape, pane: &Pane) -> Option<Bounds<Pixels>> {
        let whole = self.cropped(shape)?.whole;
        let corner = |x, y| pane.clip.origin + pane.in_clip((x, y));
        Some(Bounds::from_corners(
            corner(whole[0], whole[1]),
            corner(whole[2], whole[3]),
        ))
    }

    fn cropped(&self, shape: &Shape) -> Option<Cropped> {
        let cropping = self.things.cropping.as_ref()?;
        let mut things = self.read_things(cropping.id).iter();
        let on = things.find(|on| on.key == cropping.key)?;
        let zoom = f64::from(self.zoom);
        Some(cropping.now(lies(shape.axes(), on, zoom)?.room(), zoom))
    }

    /// The whole picture over the cells, with what is cut away in shade.
    pub(super) fn cropping_layer(
        &mut self,
        shape: &Shape,
        pane: &Pane,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<AnyElement>> {
        let [left, top, right, bottom] = self.cropped(shape)?.whole;
        let cropping = self.things.cropping.as_ref()?;
        let (id, frame) = (cropping.id, cropping.frame);
        let on = OnCells {
            thing: Thing::new(cropping.written.kind.clone()),
            ..self
                .read_things(id)
                .iter()
                .find(|on| on.key == cropping.key)?
                .clone()
        };
        let lies = Lies::Room((left, top), (right, bottom));
        let at = pane.in_clip((left, top));
        let picture = self.thing_element(id, &on, lies, at, index, window, cx);
        let size = size(px((right - left) as f32), px((bottom - top) as f32));
        let accent = Palette::interface(cx).accent;
        let edges = canvas(
            |bounds, _, _| bounds.origin,
            move |_, origin, window, _| {
                frame.paint(Bounds::new(origin + at, size), accent, white(), window);
            },
        );
        let edges = edges.absolute().inset_0().into_any_element();
        Some(vec![picture, edges])
    }

    /// A press while a picture is cropped takes an edge or the frame. Beside them it ends the
    /// cropping, and `false` says that the press is for what is there.
    pub(super) fn press_crop(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.things.cropping.as_ref().map(|cropping| cropping.id) else {
            return false;
        };
        let whole = self.pane_of(id, at).and_then(|(frame, pane)| {
            let is_here = pane.clip.contains(&at);
            self.whole_on(&frame.shape, &pane).filter(|_| is_here)
        });
        if let Some(whole) = whole
            && let Some(cropping) = &mut self.things.cropping
            && cropping.frame.press(whole, at)
        {
            self.drag = Some(Drag::Crop);
            cx.notify();
            return true;
        }
        self.stop_cropping(cx);
        whole.is_some_and(|whole| whole.contains(&at))
    }

    pub(super) fn drag_crop(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self.things.cropping.as_ref().map(|cropping| cropping.id) else {
            return;
        };
        let shape = self.pane.shapes.get(&id).cloned();
        let whole = shape.and_then(|shape| Some(self.cropped(&shape)?.whole));
        if let Some(([left, top, right, bottom], cropping)) =
            whole.zip(self.things.cropping.as_mut())
        {
            let size = size(px((right - left) as f32), px((bottom - top) as f32));
            cropping.frame.drag_to(size, at);
            cx.notify();
        }
    }

    /// Writes what is left, which keeps its scale and its place.
    pub(super) fn finish_crop(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(cropping) = &mut self.things.cropping else {
            return;
        };
        cropping.frame.release();
        let (id, key, crop) = (cropping.id, cropping.key, cropping.frame.crop());
        let Some(shape) = self.pane.shapes.get(&id).cloned() else {
            return;
        };
        let zoom = f64::from(self.zoom);
        let mut things = self.read_things(id).iter();
        let was = things
            .find(|on| on.key == key)
            .and_then(|on| lies(shape.axes(), on, zoom));
        let Some((was, cropped)) = was.zip(self.cropped(&shape)) else {
            return;
        };
        let (was, room) = (was.room(), cropped.room);
        if was
            .iter()
            .zip(room)
            .all(|(was, now)| (was - now).abs() < 0.5)
        {
            return;
        }
        let done = self.edit("step-crop", cx, |book| {
            let mut thing = book.thing(id, key).ok_or("it is not there")?;
            // One that is turned goes on turning around its own middle, and what is left of it
            // stays where it was seen.
            let level = middle(room);
            let seen = turned(level, middle(was), f64::from(turn(&thing)));
            let mut by = (seen.0 - level.0, seen.1 - level.1);
            // Nothing goes over the first cell.
            by = (by.0.max(-room[0]), by.1.max(-room[1]));
            let lies = Lies::Room((room[0], room[1]), (room[2], room[3])).moved(by);
            match crop.is_none() {
                true => thing.attributes.remove("crop"),
                false => thing.attributes.set("crop", Some(&crop.to_string())),
            }
            put(shape.axes(), &mut thing, lies, zoom);
            book.set_thing(id, key, thing)?;
            book.thing(id, key).ok_or_else(|| "it is not there".into())
        });
        match (done, &mut self.things.cropping) {
            (Some(written), Some(cropping)) => cropping.written = written,
            _ => self.things.cropping = None,
        }
    }

    pub(super) fn crop_cursor(&self) -> Option<CursorStyle> {
        let cropping = self.things.cropping.as_ref()?;
        let at = self.pointer?;
        let (frame, pane) = self.pane_of(cropping.id, at)?;
        let whole = self.whole_on(&frame.shape, &pane)?;
        cropping.frame.cursor(whole, at)
    }

    /// The whole of each picture that is chosen, as large as a new one.
    fn reset_pictures(&mut self, cx: &mut Context<Self>) {
        self.stop_cropping(cx);
        let Some(id) = self.things.chosen.as_ref().map(|chosen| chosen.id) else {
            return;
        };
        let Some(shape) = self.pane.shapes.get(&id).cloned() else {
            return;
        };
        let zoom = f64::from(self.zoom);
        let new: Vec<_> = self
            .chosen_on()
            .into_iter()
            .filter(|on| is_picture(on))
            .filter_map(|on| {
                let [left, top, ..] = lies(shape.axes(), on, zoom)?.room();
                let lies = Lies::Room((left, top), (left + 1., top + 1.));
                let over = over(on.thing.clone(), None, lies, (left, top), zoom);
                let ((width, height), _) = folio_print::picture_over(&over, self.resources())?;
                let (width, height) = (f64::from(width / POINTS), f64::from(height / POINTS));
                let scale = (PICTURE / width.max(height)).min(1.) * zoom;
                let mut thing = on.thing.clone();
                thing.attributes.remove("crop");
                thing.attributes.remove("fit");
                let end = (left + width * scale, top + height * scale);
                put(shape.axes(), &mut thing, Lies::Room((left, top), end), zoom);
                Some((on.key, thing))
            })
            .collect();
        self.edit("step-reset-size", cx, |book| {
            for (key, thing) in new {
                book.set_thing(id, key, thing)?;
            }
            Ok(())
        });
    }

    // The panel ----------------------------------------------------------------

    fn alt_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &mut TextField {
        let new = || TextField::new(window, cx, Self::write_alt);
        self.things.alt.get_or_insert_with(new)
    }

    /// What the chosen picture or cells look like.
    pub(crate) fn format_panel(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let alt = self.chosen_picture();
        let Some(alt) = alt.and_then(|(_, on)| folio_print::picture_alt(&on.thing)) else {
            self.things.alt = None;
            return match self.things.chosen.is_none() && self.range().is_some() {
                true => self.number_panel(p, window, cx),
                false => tools::nothing(tr("format-none"), p, cx).into_any_element(),
            };
        };
        self.alt_field(window, cx).show(alt, window, cx);
        let field = self.things.alt.as_ref().expect("it is there now");
        let run = |view: &mut Self, tool, window: &mut Window, cx: &mut Context<Self>| match tool {
            PictureTool::Crop => view.run(Command::CropPicture, window, cx),
            PictureTool::ResetSize => view.run(Command::ResetPictureSize, window, cx),
            PictureTool::Alt => view.write_alt(window, cx),
        };
        let picture = tools::picture(field, self.is_cropping(), p, cx, run);
        tools::panel().child(picture).into_any_element()
    }

    fn write_alt(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(alt) = self.things.alt.as_mut().and_then(|field| field.take(cx)) else {
            return;
        };
        let Some((id, on)) = self.chosen_picture() else {
            return;
        };
        let (key, new) = (on.key, folio_print::picture_saying(&on.thing, &alt));
        if let Some(picture) = new.map(Kind::Picture).filter(|new| *new != on.thing.kind) {
            self.edit("step-alt", cx, |book| {
                let mut thing = book.thing(id, key).ok_or("it is not there")?;
                thing.kind = picture;
                book.set_thing(id, key, thing)
            });
        }
        cx.notify();
    }

    /// What a command does to a picture that is chosen.
    pub(super) fn run_on_picture(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            Command::CropPicture => {
                self.crop_picture(cx);
                self.focus_view(window, cx);
            }
            Command::ResetPictureSize => self.reset_pictures(cx),
            _ if self.chosen_picture().is_some() => {
                cx.emit(BookEvent::ShowFormat);
                let focus = self.alt_field(window, cx).input.focus_handle(cx);
                focus.focus(window, cx);
            }
            _ => {}
        }
    }
}
