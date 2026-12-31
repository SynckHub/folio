//! Slides that move: their pictures, and what is painted of them at each moment.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

use folio_format::Resources;
use folio_print::{PrintError, Rect, SlideLayers, slide_layers};
use gpui_kit::{prelude::*, *};
use image::RgbaImage;
use slide_format::{
    Deck, Id, Kind, Thing,
    motion::{Act, Effect, Play, Transition},
};

use super::motion::{Moment, Piece, Pose, Tint, crossing, pose, smooth};

/// What is known of a slide before its pictures are drawn.
pub(crate) struct Plan {
    layers: SlideLayers,
    pub timeline: Vec<Vec<Play>>,
    pub transition: Option<Transition>,
    /// After how many seconds the next slide comes by itself.
    pub next: Option<f32>,
    /// The slide once more, for each other colour that one of its things gets.
    tints: Vec<(Id, Tint, Option<SlideLayers>)>,
    /// The slide before it and this one, with each thing on its own, when the things move from
    /// one to the other.
    morph: Option<[Apart; 2]>,
}

/// How a thing becomes the one that it is on the next slide.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    /// Only its place is another one.
    None,
    /// The new look comes over the old one.
    Over,
    /// One has no ground that could hide the other, so one goes while the other comes.
    Through,
}

struct Apart {
    layers: SlideLayers,
    /// Which of the other slide each layer becomes, and how it gets there.
    pairs: Vec<Option<(usize, Change)>>,
}

impl Plan {
    /// `before` is the slide that somebody sees before this one.
    pub fn new(
        deck: &Deck,
        index: usize,
        before: Option<usize>,
        resources: &dyn Resources,
    ) -> Result<Self, PrintError> {
        let layers = slide_layers(deck, index, resources)?;
        let slide = deck.slides().nth(index);
        let slide = slide.ok_or(PrintError::PageIndex(index))?;
        let timeline = slide.timeline();
        let mut tints: Vec<(Id, Tint, Option<SlideLayers>)> = Vec::new();
        for play in timeline.iter().flatten() {
            let Some(tint) = Tint::of(&play.look).filter(|_| play.act == Act::Emphasis) else {
                continue;
            };
            if tints
                .iter()
                .any(|(id, own, _)| (*id, own) == (play.id, &tint))
            {
                continue;
            }
            let word = match &tint {
                Tint::Fill(color) => Some(("fill", color)),
                Tint::Color(color) => Some(("color", color)),
                _ => None,
            };
            let layers = word.and_then(|(word, color)| {
                let mut other = deck.clone();
                if word == "fill" {
                    other.slide_mut(index)?.set(play.id, "fade", None);
                }
                other.slide_mut(index)?.set(play.id, word, Some(color));
                slide_layers(&other, index, resources).ok()
            });
            tints.push((play.id, tint, layers));
        }
        let transition = slide.transition(deck.look());
        let is_morph = transition
            .as_ref()
            .is_some_and(|transition| transition.0.effect == Effect::Morph);
        let morph = before
            .filter(|_| is_morph)
            .and_then(|before| morph(deck, before, index, resources).ok());
        Ok(Self {
            layers,
            timeline,
            transition,
            next: slide.next(),
            tints,
            morph,
        })
    }

    /// Draws all its pictures. It takes a moment, so nobody waits for it.
    pub fn draw(&self, scale: f32) -> Result<Scene, PrintError> {
        let mut wanted: Vec<(&SlideLayers, usize)> = Vec::new();
        let mut want = |layers| {
            let first = wanted.len();
            wanted.extend((0..SlideLayers::len(layers)).map(|at| (layers, at)));
            first..wanted.len()
        };
        let own = want(&self.layers);
        let tints: Vec<_> = self
            .tints
            .iter()
            .map(|(_, _, layers)| layers.as_ref().map(&mut want))
            .collect();
        let morph = self
            .morph
            .as_ref()
            .map(|both| both.each_ref().map(|one| want(&one.layers)));
        let count = std::thread::available_parallelism().map_or(4, |count| count.get());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let drawn: Vec<_> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..count.min(wanted.len()))
                .map(|_| {
                    scope.spawn(|| {
                        let mut own = Vec::new();
                        loop {
                            let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((layers, layer)) = wanted.get(at) else {
                                return own;
                            };
                            let picture = layers.rasterize(*layer, scale);
                            own.push((at, picture.map(|image| crop(image, scale))));
                        }
                    })
                })
                .collect();
            let all = workers.into_iter();
            all.flat_map(|worker| worker.join().expect("drawing does not fail"))
                .collect()
        });
        let mut pictures: Vec<Option<Picture>> = wanted.iter().map(|_| None).collect();
        for (at, picture) in drawn {
            pictures[at] = picture?;
        }
        let mut take = |range: std::ops::Range<usize>| -> Vec<Option<Picture>> {
            range.map(|at| pictures[at].take()).collect()
        };
        let own = take(own);
        let tints = self.tints.iter().zip(tints).map(|((id, tint, _), range)| {
            let pictures = match range {
                Some(range) => take(range),
                None => {
                    let layers = self.layers.layers.iter().zip(&own);
                    let tinted = layers.map(|(layer, picture)| {
                        let is_own = layer.of.is_some_and(|(of, _)| of == *id);
                        picture.as_ref().filter(|_| is_own)?.tinted(tint)
                    });
                    tinted.collect()
                }
            };
            (*id, tint.clone(), pictures)
        });
        let tints = tints.collect();
        let mut rooms = Vec::new();
        rooms.extend(
            self.layers
                .layers
                .iter()
                .map(|layer| (layer.of, layer.rect)),
        );
        let morph = self.morph.as_ref().zip(morph).map(|([old, new], ranges)| {
            let [first, second] = ranges.map(&mut take);
            let side = |apart: &Apart, pictures: Vec<Option<Picture>>| {
                let rooms = apart.layers.layers.iter().map(|layer| layer.rect);
                rooms.zip(pictures).collect::<Vec<_>>()
            };
            Morph {
                old: side(old, first),
                new: side(new, second),
                pairs: new.pairs.clone(),
                kept: old.pairs.iter().map(Option::is_some).collect(),
            }
        });
        Ok(Scene {
            size: self.layers.size,
            layers: rooms.into_iter().zip(own).collect(),
            tints,
            morph,
            turned: RefCell::default(),
            gone: RefCell::default(),
        })
    }
}

/// Two slides with each thing on its own, and which of them are the same.
fn morph(
    deck: &Deck,
    before: usize,
    index: usize,
    resources: &dyn Resources,
) -> Result<[Apart; 2], PrintError> {
    let mut apart = deck.clone();
    for index in [before, index] {
        let Some(slide) = apart.slide_mut(index) else {
            return Err(PrintError::PageIndex(index));
        };
        let things = slide.root.all().into_iter().skip(1);
        let things = things.filter(|thing| !thing.kind.is_mark());
        let ids: Vec<_> = things.map(|thing| thing.id).collect();
        for id in ids {
            for act in Act::ALL {
                slide.set(id, act.name(), None);
            }
            // What moves has a picture of its own.
            slide.set(id, Act::Enter.name(), Some("1 appear"));
        }
    }
    let layers = [
        slide_layers(&apart, before, resources)?,
        slide_layers(&apart, index, resources)?,
    ];
    let slides: Vec<_> = apart.slides().collect();
    let (old, new) = (slides[before], slides[index]);
    let things = |layers: &SlideLayers, slide: &slide_format::Slide| -> Vec<Option<Thing>> {
        let layers = layers.layers.iter();
        let thing = |of: Option<(Id, Option<usize>)>| slide.thing(of?.0).cloned();
        layers.map(|layer| thing(layer.of)).collect()
    };
    let (olds, news) = (things(&layers[0], old), things(&layers[1], new));
    let mut own: Vec<Option<(usize, Change)>> = vec![None; news.len()];
    let mut others = vec![None; olds.len()];
    // First those that have the same name, then those that say the same, and then the titles.
    type Test = fn(&Thing, &Thing) -> bool;
    let tests: [Test; 3] = [
        |old, new| old.name().is_some() && old.name() == new.name(),
        |old, new| {
            let says = |thing: &Thing| {
                !thing.lines.is_empty() || matches!(thing.kind, Kind::Picture(_) | Kind::Window(_))
            };
            old.kind == new.kind && old.lines == new.lines && says(new)
        },
        |old, new| old.kind == Kind::Title && new.kind == Kind::Title,
    ];
    for test in tests {
        for (at, new) in news.iter().enumerate() {
            let Some(new) = new.as_ref().filter(|_| own[at].is_none()) else {
                continue;
            };
            let mut free = olds.iter().enumerate();
            let same = free.find(|(from, old)| {
                let old = old.as_ref();
                others[*from].is_none() && old.is_some_and(|old| test(old, new))
            });
            if let Some((from, Some(old))) = same {
                own[at] = Some((from, change(old, new)));
                others[from] = Some((at, Change::None));
            }
        }
    }
    let [first, second] = layers;
    Ok([
        Apart {
            layers: first,
            pairs: others,
        },
        Apart {
            layers: second,
            pairs: own,
        },
    ])
}

fn change(one: &Thing, other: &Thing) -> Change {
    let words = |thing: &Thing| -> Vec<(String, Option<String>)> {
        const PLACE: [&str; 7] = ["at", "box", "width", "height", "layer", "name", "group"];
        let words = thing.attributes.iter();
        let words = words.filter(|(name, _)| !PLACE.contains(name));
        let words = words.map(|(name, value)| (name.to_owned(), value.map(str::to_owned)));
        words.collect()
    };
    if one.kind == other.kind && one.lines == other.lines && words(one) == words(other) {
        return Change::None;
    }
    let is_solid = |thing: &Thing| thing.has_fill() || matches!(thing.kind, Kind::Picture(_));
    if is_solid(other) && one.shape() == other.shape() {
        Change::Over
    } else {
        Change::Through
    }
}

/// A picture, and where it is on the slide, in points.
struct Picture {
    image: Arc<RenderImage>,
    place: Rect,
}

impl Picture {
    /// The colours are in the order of the screen.
    fn new(image: RgbaImage, place: Rect) -> Self {
        Self {
            image: Arc::new(RenderImage::new([image::Frame::new(image)])),
            place,
        }
    }

    fn pixels(&self) -> (&[u8], usize, usize) {
        let size = self.image.size(0);
        let bytes = self.image.as_bytes(0).expect("there is one");
        (bytes, size.width.0 as usize, size.height.0 as usize)
    }

    fn tinted(&self, tint: &Tint) -> Option<Self> {
        let (bytes, width, height) = self.pixels();
        let mut bytes = bytes.to_vec();
        for pixel in bytes.chunks_exact_mut(4) {
            let [blue, green, red, _] = pixel else {
                continue;
            };
            match tint {
                Tint::Darken => {
                    for color in [blue, green, red] {
                        *color = (f32::from(*color) * 0.6) as u8;
                    }
                }
                Tint::Lighten => {
                    for color in [blue, green, red] {
                        *color += ((255. - f32::from(*color)) * 0.5) as u8;
                    }
                }
                _ => {
                    let grey =
                        f32::from(*red) * 0.3 + f32::from(*green) * 0.59 + f32::from(*blue) * 0.11;
                    for color in [blue, green, red] {
                        *color = grey as u8;
                    }
                }
            }
        }
        let image = RgbaImage::from_raw(width as u32, height as u32, bytes)?;
        Some(Self::new(image, self.place))
    }

    /// Turned with the clock around a point of the slide. It has no more pixels than `most`.
    fn turned(&self, angle: f32, (x, y): (f32, f32), most: f32) -> Option<Self> {
        let (bytes, width, height) = self.pixels();
        let (sin, cos) = angle.to_radians().sin_cos();
        let place = self.place;
        let corners = [
            (place.left, place.top),
            (place.left + place.width, place.top),
            (place.left, place.top + place.height),
            (place.left + place.width, place.top + place.height),
        ];
        let corners = corners.map(|(left, top)| {
            let (dx, dy) = (left - x, top - y);
            (x + dx * cos - dy * sin, y + dx * sin + dy * cos)
        });
        let range = |all: [f32; 4]| {
            let least = all.into_iter().fold(f32::MAX, f32::min);
            (least, all.into_iter().fold(f32::MIN, f32::max) - least)
        };
        let (left, wide) = range(corners.map(|corner| corner.0));
        let (top, high) = range(corners.map(|corner| corner.1));
        let scale = width as f32 / place.width;
        let scale = scale.min((most / (wide * high)).sqrt());
        let (columns, rows) = ((wide * scale).ceil(), (high * scale).ceil());
        if !(1. ..=16_000.).contains(&columns) || !(1. ..=16_000.).contains(&rows) {
            return None;
        }
        let (columns, rows) = (columns as usize, rows as usize);
        let mut out = vec![0; columns * rows * 4];
        // One step to the right in the new picture is this one in the old one.
        let (per_x, per_y) = (width as f32 / place.width, height as f32 / place.height);
        let step = (cos / scale * per_x, -sin / scale * per_y);
        let count = std::thread::available_parallelism().map_or(4, |count| count.get());
        let band = rows.div_ceil(count);
        std::thread::scope(|scope| {
            for (index, part) in out.chunks_mut(band * columns * 4).enumerate() {
                scope.spawn(move || {
                    for (row, line) in part.chunks_exact_mut(columns * 4).enumerate() {
                        let row = (index * band + row) as f32;
                        let (dx, dy) = (left + 0.5 / scale - x, top + (row + 0.5) / scale - y);
                        let mut u = (x + dx * cos + dy * sin - place.left) * per_x - 0.5;
                        let mut v = (y - dx * sin + dy * cos - place.top) * per_y - 0.5;
                        for pixel in line.chunks_exact_mut(4) {
                            blend(bytes, (width, height), (u, v), pixel);
                            u += step.0;
                            v += step.1;
                        }
                    }
                });
            }
        });
        let image = RgbaImage::from_raw(columns as u32, rows as u32, out)?;
        let place = Rect {
            left,
            top,
            width: columns as f32 / scale,
            height: rows as f32 / scale,
        };
        Some(Self::new(image, place))
    }
}

/// The colour between four pixels, which is clear outside the picture.
fn blend(bytes: &[u8], (width, height): (usize, usize), (u, v): (f32, f32), out: &mut [u8]) {
    let (x, y) = (u.floor(), v.floor());
    if x < -1. || y < -1. || x >= width as f32 || y >= height as f32 {
        return;
    }
    let (fx, fy) = (u - x, v - y);
    let (x, y) = (x as isize, y as isize);
    let mut sum = [0f32; 4];
    for (dx, dy, part) in [
        (0, 0, (1. - fx) * (1. - fy)),
        (1, 0, fx * (1. - fy)),
        (0, 1, (1. - fx) * fy),
        (1, 1, fx * fy),
    ] {
        let (x, y) = (x + dx, y + dy);
        if x < 0 || y < 0 || x >= width as isize || y >= height as isize {
            continue;
        }
        let at = (y as usize * width + x as usize) * 4;
        let opacity = f32::from(bytes[at + 3]) * part;
        for (sum, color) in sum.iter_mut().zip(&bytes[at..at + 3]) {
            *sum += f32::from(*color) * opacity;
        }
        sum[3] += opacity;
    }
    if sum[3] > 0. {
        for (out, color) in out.iter_mut().zip(&sum[..3]) {
            *out = (color / sum[3]).min(255.) as u8;
        }
        out[3] = sum[3].min(255.) as u8;
    }
}

/// Only what is painted of a picture as large as the slide. Nothing is left of an empty one.
fn crop(mut image: RgbaImage, scale: f32) -> Option<Picture> {
    let (width, height) = image.dimensions();
    let row_bytes = width as usize * 4;
    let is_painted = |row: &[u8]| row.chunks_exact(4).any(|pixel| pixel[3] > 0);
    let rows = image.as_raw().chunks_exact(row_bytes);
    let mut painted = rows.enumerate().filter(|(_, row)| is_painted(row));
    let (top, _) = painted.next()?;
    let bottom = painted.next_back().map_or(top, |(row, _)| row) + 1;
    let (mut left, mut right) = (width as usize, 0);
    for row in image
        .as_raw()
        .chunks_exact(row_bytes)
        .take(bottom)
        .skip(top)
    {
        let is_there = |pixel: &[u8]| pixel[3] > 0;
        if let Some(first) = row.chunks_exact(4).position(is_there) {
            left = left.min(first);
        }
        if let Some(last) = row.chunks_exact(4).rposition(is_there) {
            right = right.max(last + 1);
        }
    }
    let whole = (0, 0, width as usize, height as usize);
    if (left, top, right, bottom) != whole {
        let (wide, high) = ((right - left) as u32, (bottom - top) as u32);
        image = image::imageops::crop_imm(&image, left as u32, top as u32, wide, high).to_image();
    }
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let place = Rect {
        left: left as f32 / scale,
        top: top as f32 / scale,
        width: (right - left) as f32 / scale,
        height: (bottom - top) as f32 / scale,
    };
    Some(Picture::new(image, place))
}

struct Morph {
    old: Vec<(Rect, Option<Picture>)>,
    new: Vec<(Rect, Option<Picture>)>,
    /// For each new one, the old one that it was.
    pairs: Vec<Option<(usize, Change)>>,
    /// Which of the old ones become a new one.
    kept: Vec<bool>,
}

/// The pictures of a slide in one size.
pub(crate) struct Scene {
    size: (f32, f32),
    layers: Vec<((Option<(Id, Option<usize>)>, Rect), Option<Picture>)>,
    tints: Vec<(Id, Tint, Vec<Option<Picture>>)>,
    morph: Option<Morph>,
    /// The turned pictures of what is painted now, by layer and tint, with the angle and
    /// whether they have all their pixels.
    turned: RefCell<HashMap<(usize, usize), (f32, bool, Picture)>>,
    gone: RefCell<Vec<Arc<RenderImage>>>,
}

/// One picture that is painted, all in points of the slide.
struct Stroke {
    image: Arc<RenderImage>,
    place: Rect,
    parts: Option<Vec<Rect>>,
    opacity: f32,
}

/// While something moves it is drawn this large at most, and larger when it rests.
const MOVING: f32 = 1_200_000.;
const AT_REST: f32 = 8_000_000.;

impl Scene {
    /// Frees the pictures that were only for one moment.
    pub fn sweep(&self, window: &mut Window, cx: &mut App) {
        for image in self.gone.take() {
            cx.drop_image(image, Some(window));
        }
    }

    pub fn free(&self, cx: &mut App) {
        let own = self
            .layers
            .iter()
            .filter_map(|(_, picture)| picture.as_ref());
        let tints = self.tints.iter().flat_map(|(_, _, all)| all).flatten();
        let sides = self.morph.iter().flat_map(|morph| [&morph.old, &morph.new]);
        let sides = sides.flatten().filter_map(|(_, picture)| picture.as_ref());
        for picture in own.chain(tints).chain(sides) {
            cx.drop_image(picture.image.clone(), None);
        }
        let turned = self.turned.take().into_values();
        let turned = turned.map(|(_, _, picture)| picture.image);
        for image in turned.chain(self.gone.take()) {
            cx.drop_image(image, None);
        }
    }

    /// What is painted of the slide at a moment.
    fn strokes(&self, timeline: &[Vec<Play>], moment: Moment, is_moving: bool) -> Vec<Stroke> {
        let mut all = Vec::new();
        for (index, ((of, room), picture)) in self.layers.iter().enumerate() {
            let Some(picture) = picture else {
                continue;
            };
            let Some(of) = of else {
                all.push(Stroke {
                    image: picture.image.clone(),
                    place: picture.place,
                    parts: None,
                    opacity: 1.,
                });
                continue;
            };
            let room = room.union(picture.place);
            let Some(pose) = pose(timeline, *of, moment, room, self.size) else {
                continue;
            };
            if pose.opacity <= 0. {
                continue;
            }
            all.push(self.stand((index, 0), picture, room, &pose, pose.opacity, is_moving));
            for (tint, part) in &pose.tints {
                let mut tints = self.tints.iter().enumerate();
                let own = tints.find(|(_, (id, own, _))| (*id, own) == (of.0, tint));
                if let Some((at, (_, _, pictures))) = own
                    && let Some(Some(picture)) = pictures.get(index)
                {
                    let opacity = pose.opacity * part;
                    let key = (index, at + 1);
                    all.push(self.stand(key, picture, room, &pose, opacity, is_moving));
                }
            }
        }
        all
    }

    fn stand(
        &self,
        key: (usize, usize),
        picture: &Picture,
        room: Rect,
        pose: &Pose,
        opacity: f32,
        is_moving: bool,
    ) -> Stroke {
        let middle = (room.left + room.width / 2., room.top + room.height / 2.);
        let (mut image, mut place) = (picture.image.clone(), picture.place);
        let angle = pose.angle.rem_euclid(360.);
        let mut turned = self.turned.borrow_mut();
        if angle > 0.01 {
            // It stays sharp when it does not turn any more.
            let own = turned.get(&key);
            let is_same = own.is_some_and(|(own, sharp, _)| *own == angle && (*sharp || is_moving));
            if !is_same {
                let most = if is_moving { MOVING } else { AT_REST };
                if let Some(new) = picture.turned(angle, middle, most)
                    && let Some((_, _, old)) = turned.insert(key, (angle, !is_moving, new))
                {
                    self.gone.borrow_mut().push(old.image);
                }
            }
            if let Some((_, _, picture)) = turned.get(&key) {
                (image, place) = (picture.image.clone(), picture.place);
            }
        } else if let Some((_, _, old)) = turned.remove(&key) {
            self.gone.borrow_mut().push(old.image);
        }
        let laid = |rect: Rect| {
            // What is less than nothing is its other side.
            let (sx, sy) = (pose.scale.0.abs(), pose.scale.1.abs());
            Rect {
                left: middle.0 + (rect.left - middle.0) * sx + pose.shift.0,
                top: middle.1 + (rect.top - middle.1) * sy + pose.shift.1,
                width: rect.width * sx,
                height: rect.height * sy,
            }
        };
        let parts = pose.parts.as_ref().map(|parts| {
            let parts = parts.iter().map(|part| Rect {
                left: room.left + part.left,
                top: room.top + part.top,
                ..*part
            });
            parts.map(laid).collect()
        });
        Stroke {
            image,
            place: laid(place),
            parts,
            opacity,
        }
    }

    /// The things of the slide before on their way to their places on this one.
    fn changing(&self, morph: &Morph, part: f32) -> Vec<Stroke> {
        let mut all = Vec::new();
        let eased = smooth(part);
        let mut paint = |picture: &Option<Picture>, from: Rect, to: Rect, opacity: f32| {
            let Some(picture) = picture.as_ref().filter(|_| opacity > 0.) else {
                return;
            };
            let place = picture.place;
            let (across, down) = (
                to.width / from.width.max(0.1),
                to.height / from.height.max(0.1),
            );
            all.push(Stroke {
                image: picture.image.clone(),
                place: Rect {
                    left: to.left + (place.left - from.left) * across,
                    top: to.top + (place.top - from.top) * down,
                    width: place.width * across,
                    height: place.height * down,
                },
                parts: None,
                opacity,
            });
        };
        let between = |from: Rect, to: Rect| {
            let mix = |from: f32, to: f32| from + (to - from) * eased;
            Rect {
                left: mix(from.left, to.left),
                top: mix(from.top, to.top),
                width: mix(from.width, to.width),
                height: mix(from.height, to.height),
            }
        };
        // The grounds, and then what goes.
        for (index, (room, picture)) in morph.old.iter().enumerate() {
            if index == 0 {
                paint(picture, *room, *room, 1.);
                let (room, picture) = &morph.new[0];
                paint(picture, *room, *room, eased);
            } else if !morph.kept[index] {
                paint(picture, *room, *room, 1. - (part * 2.).min(1.));
            }
        }
        for (index, (room, picture)) in morph.new.iter().enumerate().skip(1) {
            match morph.pairs[index] {
                Some((from, change)) => {
                    let (was, old) = &morph.old[from];
                    let now = between(*was, *room);
                    match change {
                        Change::None => {}
                        Change::Over => paint(old, *was, now, 1.),
                        Change::Through => paint(old, *was, now, 1. - eased),
                    }
                    let is_same = change == Change::None;
                    paint(picture, *room, now, if is_same { 1. } else { eased });
                }
                None => paint(picture, *room, *room, (part * 2. - 1.).max(0.)),
            }
        }
        all
    }
}

/// What the screen shows now.
pub(crate) enum View {
    Slide(Moment),
    /// So much of the way from the end of another slide to the start of this one.
    Crossing(Option<(Rc<Scene>, Arc<Plan>)>, f32),
}

/// The elements of a slide that fill their parent, where `fit` says how large the slide is.
pub(crate) fn elements(
    scene: &Scene,
    plan: &Plan,
    view: &View,
    is_moving: bool,
    fit: impl Fn(Bounds<Pixels>, f32) -> Bounds<Pixels> + Clone + 'static,
) -> Vec<AnyElement> {
    let strokes = match view {
        View::Slide(moment) => scene.strokes(&plan.timeline, *moment, is_moving),
        View::Crossing(from, part) => {
            let look = plan.transition.as_ref().map(|transition| &transition.0);
            match (look, from, &scene.morph) {
                (Some(look), Some(_), Some(morph)) if look.effect == Effect::Morph => {
                    scene.changing(morph, *part)
                }
                (Some(look), from, _) => {
                    let new = || scene.strokes(&plan.timeline, Moment::Start, true);
                    let old = || {
                        let (scene, plan) = from.as_ref()?;
                        let end = Moment::Click(plan.timeline.len(), 0.);
                        Some(scene.strokes(&plan.timeline, end, true))
                    };
                    let (new, old) = (new(), old().unwrap_or_default());
                    let pieces = crossing(look, *part, scene.size).into_iter();
                    let pieces = pieces.flat_map(|piece| {
                        let strokes = if piece.is_new { &new } else { &old };
                        within(strokes, &piece, scene.size)
                    });
                    pieces.collect()
                }
                (None, ..) => scene.strokes(&plan.timeline, Moment::Start, true),
            }
        }
    };
    // What has the same opacity is painted together.
    let mut groups: Vec<(f32, Vec<Stroke>)> = Vec::new();
    for stroke in strokes {
        match groups.last_mut() {
            Some((opacity, group)) if *opacity == stroke.opacity => group.push(stroke),
            _ => groups.push((stroke.opacity, vec![stroke])),
        }
    }
    let width = scene.size.0;
    let group = |(opacity, strokes): (f32, Vec<Stroke>)| {
        let fit = fit.clone();
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let slide = fit(bounds, window.scale_factor());
            let unit = f32::from(slide.size.width) / width;
            let on_screen = |rect: Rect| {
                let origin = point(px(rect.left * unit), px(rect.top * unit));
                Bounds::new(
                    slide.origin + origin,
                    size(px(rect.width * unit), px(rect.height * unit)),
                )
            };
            let mask = ContentMask { bounds: slide };
            window.with_content_mask(Some(mask), |window| {
                for stroke in &strokes {
                    let place = on_screen(stroke.place);
                    let whole = [stroke.place];
                    let parts = stroke.parts.as_deref().unwrap_or(&whole);
                    for part in parts {
                        let image = stroke.image.clone();
                        let part = on_screen(*part);
                        let _ =
                            window.paint_image(part, place, Corners::default(), image, 0, false);
                    }
                }
            });
        };
        let picture = canvas(|_, _, _| (), paint).size_full();
        div()
            .absolute()
            .inset(Pixels::ZERO)
            .opacity(opacity)
            .child(picture)
            .into_any_element()
    };
    groups.into_iter().map(group).collect()
}

/// A slide as one piece of the way to another shows it.
fn within(strokes: &[Stroke], piece: &Piece, size: (f32, f32)) -> Vec<Stroke> {
    let place = piece.place;
    let (across, down) = (place.width / size.0, place.height / size.1);
    let laid = |rect: Rect| Rect {
        left: place.left + rect.left * across,
        top: place.top + rect.top * down,
        width: rect.width * across,
        height: rect.height * down,
    };
    let strokes = strokes.iter().map(|stroke| {
        let own = laid(stroke.place);
        let parts = match (&piece.parts, &stroke.parts) {
            // What a slide shows at its start or its end has no parts of its own.
            (Some(parts), _) => Some(parts.clone()),
            (None, Some(parts)) => Some(parts.iter().map(|part| laid(*part)).collect()),
            // Nothing of a slide is beside it.
            (None, None) => Some(vec![cut(own, place)]),
        };
        Stroke {
            image: stroke.image.clone(),
            place: own,
            parts,
            opacity: stroke.opacity * piece.opacity,
        }
    });
    strokes.collect()
}

fn cut(rect: Rect, to: Rect) -> Rect {
    let (left, top) = (rect.left.max(to.left), rect.top.max(to.top));
    let right = (rect.left + rect.width).min(to.left + to.width);
    let bottom = (rect.top + rect.height).min(to.top + to.height);
    Rect {
        left,
        top,
        width: (right - left).max(0.),
        height: (bottom - top).max(0.),
    }
}
