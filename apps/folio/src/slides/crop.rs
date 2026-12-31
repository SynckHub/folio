//! Cropping a picture on its slide: the whole picture shows, and the edges of what is left of it
//! are dragged.

use std::{rc::Rc, sync::Arc};

use folio_editor::CropFrame;
use folio_format::Crop;
use folio_print::{Rect, SlideLayout};
use gpui_kit::{prelude::*, *};
use slide_format::{Id, Slide};

use super::{
    Slides,
    hand::{self, Scene},
};
use crate::{document_view::DocumentView, palette::Palette};

pub(super) struct Cropping {
    pub id: Id,
    image: Arc<RenderImage>,
    frame: CropFrame,
    /// What was cut away when the mouse took the frame.
    pressed: Crop,
    /// Where the whole picture is on the slide.
    whole: Rect,
    /// The room of the picture when this began, and the part of it inside its border and title.
    room: Rect,
    inner: Rect,
    /// What the text says of it. When that changes in another way, the cropping ends.
    written: Written,
}

type Written = (Crop, Option<(f64, f64)>, Option<(f64, f64)>);

impl Cropping {
    /// The room that the picture has with what is left of it now.
    fn room(&self) -> Rect {
        let crop = self.frame.crop();
        let part = |cut: u16| f32::from(cut) / f32::from(Crop::WHOLE);
        let (across, down) = crop.left_over();
        Rect {
            left: self.whole.left + self.whole.width * part(crop.left) + self.room.left
                - self.inner.left,
            top: self.whole.top + self.whole.height * part(crop.top) + self.room.top
                - self.inner.top,
            width: self.whole.width * across + self.room.width - self.inner.width,
            height: self.whole.height * down + self.room.height - self.inner.height,
        }
    }
}

impl Slides {
    pub fn is_cropping(&self) -> bool {
        self.cropping.is_some()
    }

    fn written(&self, id: Id) -> Option<Written> {
        let attributes = &self.current()?.thing(id)?.attributes;
        Some((attributes.crop(), attributes.at(), attributes.box_size()))
    }

    /// It is over when something else is chosen, or when the picture changed in another way.
    pub(super) fn check_cropping(&mut self) {
        let is_on = |cropping: &Cropping| {
            !self.is_all()
                && self.one() == Some(cropping.id)
                && self.written(cropping.id).as_ref() == Some(&cropping.written)
        };
        if !self.cropping.as_ref().is_some_and(is_on) {
            self.cropping = None;
        }
    }
}

impl DocumentView {
    /// Shows the whole picture that is chosen, to drag the edges of what is seen of it. Once
    /// more, and it is done. `false` if no picture is chosen.
    pub(super) fn crop_on_slide(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(slides) = &mut self.slides
            && slides.cropping.take().is_some()
        {
            cx.notify();
            return true;
        }
        if !self.may_write() {
            return false;
        }
        self.finish_writing(window, cx);
        self.lay_out(cx);
        let cropping = self.slides.as_ref().and_then(|slides| {
            let scene = slides.scene()?;
            let id = slides.one()?;
            let thing = scene.slide.thing(id)?;
            let path = folio_print::picture_path(thing)?;
            let image = self.editor.read(cx).picture(&path)?;
            let size = image.size(0);
            let size = (size.width.0 as f32, size.height.0 as f32);
            let placed = scene.placed(id)?;
            let (seen, crop) = folio_print::picture_room(thing, placed.inner, size);
            let (across, down) = crop.left_over();
            let (width, height) = (seen.width / across, seen.height / down);
            let part = |cut: u16| f32::from(cut) / f32::from(Crop::WHOLE);
            Some(Cropping {
                id,
                image,
                frame: CropFrame::new(crop),
                pressed: crop,
                whole: Rect {
                    left: seen.left - width * part(crop.left),
                    top: seen.top - height * part(crop.top),
                    width,
                    height,
                },
                room: placed.rect,
                inner: placed.inner,
                written: slides.written(id)?,
            })
        });
        let is_cropping = cropping.is_some();
        if let Some(slides) = &mut self.slides {
            slides.cropping = cropping;
            slides.hold = None;
            slides.focus.clone().focus(window, cx);
        }
        cx.notify();
        is_cropping
    }

    /// A press while a picture is cropped takes an edge or the frame. Beside them it ends the
    /// cropping, and `false` says that the press is for what is there.
    pub(super) fn press_crop(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(slides) = &mut self.slides else {
            return false;
        };
        let sheet = slides.sheet(slides.slide);
        let Some(cropping) = &mut slides.cropping else {
            return false;
        };
        let whole = sheet.on_screen(cropping.whole);
        cx.notify();
        if cropping.frame.press(whole, at) {
            cropping.pressed = cropping.frame.crop();
            return true;
        }
        slides.cropping = None;
        whole.contains(&at)
    }

    fn drag_crop(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(slides) = &mut self.slides {
            let sheet = slides.sheet(slides.slide);
            if let Some(cropping) = &mut slides.cropping {
                let whole = sheet.on_screen(cropping.whole).size;
                cropping.frame.drag_to(whole, at);
                cx.notify();
            }
        }
    }

    /// Writes what is left, which keeps its scale and its place.
    fn finish_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lay_out(cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let (size, shown) = (slides.size(), slides.shown());
        let layout: Option<Rc<SlideLayout>> = shown.map(|shown| shown.layout.clone());
        let Some((old, layout)) = slides.current().cloned().zip(layout) else {
            return;
        };
        let Some(cropping) = &mut slides.cropping else {
            return;
        };
        cropping.frame.release();
        cx.notify();
        let (id, crop, mut room) = (cropping.id, cropping.frame.crop(), cropping.room());
        if crop == cropping.pressed {
            return;
        }
        let Some(thing) = old.thing(id) else {
            return;
        };
        // One that is turned goes on turning around its own middle, and what is left of it stays
        // where it was seen.
        let level = hand::middle(room);
        let seen = folio_print::turned(level, hand::middle(cropping.room), thing.turn());
        room.left += seen.0 - level.0;
        room.top += seen.1 - level.1;
        let change = |slide: &mut Slide| {
            let scene = Scene {
                slide: &old,
                layout: &layout,
                size,
                guides: &hand::NO_GUIDES,
            };
            let written = (!crop.is_none()).then(|| crop.to_string());
            let is_cut = slide.set(id, "crop", written.as_deref());
            let Some(was) = scene.placed(id).map(|placed| placed.rect) else {
                return is_cut;
            };
            // What lies on the picture stays over the same part of it.
            let square = scene.square();
            let by = (
                f64::from((was.left - room.left) / square),
                f64::from((was.top - room.top) / square),
            );
            for kid in &thing.things {
                let mut kid = kid.clone();
                kid.shift(by);
                for name in ["at", "to"] {
                    if let Some(place) = kid.attributes.get(name) {
                        slide.set(kid.id, name, Some(place));
                    }
                }
            }
            hand::put(scene, slide, (id, was), room, &[id]) | is_cut
        };
        self.change_slide_still(change, window, cx);
        if let Some(slides) = &mut self.slides {
            let written = slides.written(id);
            if let Some((cropping, written)) = slides.cropping.as_mut().zip(written) {
                cropping.written = written;
            }
        }
    }

    /// The whole picture over the slide, with what is cut away in shade.
    pub(super) fn render_cropping(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let slides = self.slides.as_ref()?;
        let cropping = slides.cropping.as_ref()?;
        let whole = slides.sheet(slides.slide).on_screen(cropping.whole);
        let (image, frame) = (cropping.image.clone(), cropping.frame);
        let view = cx.entity();
        let light = Palette::shade(false, cx);
        let overlay = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let _ = window.paint_image(whole, whole, Corners::default(), image, 0, false);
                frame.paint(whole, light.accent, white(), window);
                if let Some(cursor) = frame.cursor(whole, window.mouse_position()) {
                    window.set_cursor_style(cursor, &hitbox);
                }
                let moves = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    moves.update(cx, |view, cx| {
                        if !frame.is_dragging() {
                            // The cursor is another one over an edge.
                            cx.notify();
                        } else if event.pressed_button == Some(MouseButton::Left) {
                            view.drag_crop(event.position, cx);
                        } else {
                            // The button went up where the window did not see it.
                            view.finish_crop(window, cx);
                        }
                    });
                    if frame.is_dragging() {
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && frame.is_dragging()
                    {
                        view.update(cx, |view, cx| {
                            view.drag_crop(event.position, cx);
                            view.finish_crop(window, cx);
                        });
                        cx.stop_propagation();
                    }
                });
            },
        );
        Some(overlay.absolute().size_full().into_any_element())
    }
}
