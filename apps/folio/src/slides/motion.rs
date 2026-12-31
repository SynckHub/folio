//! Where everything on a slide is at each moment, while somebody presents.

use std::f32::consts::{PI, TAU};

use folio_print::Rect;
use slide_format::{
    Id,
    motion::{Act, Effect, MotionLook, Play, Repeat, Way},
};

/// How far a presentation is on a slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Moment {
    /// Before anything happened.
    Start,
    /// So many clicks happened, and the last one so many seconds ago.
    Click(usize, f32),
    /// Everything is there, as on paper.
    Paper,
}

/// Another look of the same thing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tint {
    Fill(String),
    Color(String),
    Darken,
    Lighten,
    Desaturate,
}

impl Tint {
    pub fn of(look: &MotionLook) -> Option<Self> {
        let color = || look.color.clone();
        Some(match look.effect {
            Effect::Fill => Self::Fill(color()?),
            Effect::Color => Self::Color(color()?),
            Effect::Darken => Self::Darken,
            Effect::Lighten => Self::Lighten,
            Effect::Desaturate => Self::Desaturate,
            _ => return None,
        })
    }
}

/// How something stands at a moment.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pose {
    pub opacity: f32,
    /// From its place, in points.
    pub shift: (f32, f32),
    /// Around its middle.
    pub scale: (f32, f32),
    /// In degrees, with the clock.
    pub angle: f32,
    /// Only these parts of it are seen, in points from its corner.
    pub parts: Option<Vec<Rect>>,
    /// Other looks over it, and how much of each.
    pub tints: Vec<(Tint, f32)>,
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            opacity: 1.,
            shift: (0., 0.),
            scale: (1., 1.),
            angle: 0.,
            parts: None,
            tints: Vec::new(),
        }
    }
}

/// How a thing stands, or nothing while it is not there. The slide is `size` points large, and
/// the thing stands in `room`.
pub(crate) fn pose(
    timeline: &[Vec<Play>],
    of: (Id, Option<usize>),
    moment: Moment,
    room: Rect,
    size: (f32, f32),
) -> Option<Pose> {
    let own =
        |play: &&Play| play.id == of.0 && (play.paragraph.is_none() || play.paragraph == of.1);
    let (click, seconds) = match moment {
        Moment::Paper => return Some(Pose::default()),
        Moment::Start => (0, -1.),
        Moment::Click(click, seconds) => (click, seconds),
    };
    let all = timeline.iter().flatten().filter(own);
    let mut comes = all.filter(|play| matches!(play.act, Act::Enter | Act::Exit));
    let mut is_there = comes.next().is_none_or(|play| play.act == Act::Exit);
    let mut pose = Pose::default();
    for (index, plays) in timeline.iter().enumerate().take(click + 1) {
        // Whoever clicks again does not wait for the end.
        let is_over = index < click;
        for play in plays.iter().filter(own) {
            let since = if is_over {
                f32::MAX
            } else {
                seconds - play.start
            };
            if since < 0. {
                continue;
            }
            let part = part_of(&play.look, since, seconds);
            match play.act {
                Act::Enter => {
                    is_there = true;
                    pose = Pose::default();
                    if part < 1. {
                        come(&play.look, part, room, size, &mut pose, false);
                    }
                }
                Act::Exit if part < 1. => {
                    come(&play.look, 1. - part, room, size, &mut pose, true);
                }
                Act::Exit => is_there = false,
                Act::Emphasis => stress(&play.look, part, room, &mut pose),
                Act::Move => {
                    let square = size.0 / 16.;
                    let (x, y) = along(&play.look.path, smooth(part));
                    pose.shift.0 += x * square;
                    pose.shift.1 += y * square;
                }
            }
        }
    }
    is_there.then_some(pose)
}

/// How much of it is done, from zero to one. What repeats starts again.
fn part_of(look: &MotionLook, since: f32, now: f32) -> f32 {
    let length = look.seconds;
    if length <= 0. {
        return 1.;
    }
    match look.repeat {
        // It goes on after the next clicks too.
        Repeat::Always if since == f32::MAX => (now / length).rem_euclid(1.),
        Repeat::Always => (since / length).fract(),
        Repeat::Times(times) if since >= length * f32::from(times) => 1.,
        Repeat::Times(_) => (since / length).fract(),
    }
}

/// Whether something still moves.
pub(crate) fn is_moving(timeline: &[Vec<Play>], click: usize, seconds: f32) -> bool {
    let is_loop = |play: &Play| play.look.repeat == Repeat::Always && play.look.seconds > 0.;
    let before = timeline.iter().take(click).flatten();
    before.into_iter().any(is_loop)
        || timeline.get(click).is_some_and(|plays| {
            plays
                .iter()
                .any(|play| is_loop(play) || play.end() > seconds)
        })
}

/// Starts and ends slowly.
pub(crate) fn smooth(part: f32) -> f32 {
    part * part * (3. - 2. * part)
}

/// Fast at first, and slower where it stops.
fn landing(part: f32) -> f32 {
    1. - (1. - part).powi(3)
}

fn along(path: &[(f32, f32)], part: f32) -> (f32, f32) {
    let mut from = (0., 0.);
    let legs: Vec<_> = path
        .iter()
        .map(|to| {
            let leg = (from, *to, (to.0 - from.0).hypot(to.1 - from.1));
            from = *to;
            leg
        })
        .collect();
    let mut left = legs.iter().map(|(_, _, length)| length).sum::<f32>() * part;
    for (from, to, length) in legs {
        if left <= length && length > 0. {
            let part = left / length;
            return (
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            );
        }
        left -= length;
    }
    from
}

/// How much of it is there while it comes, or while it goes, where `part` runs back.
fn come(
    look: &MotionLook,
    part: f32,
    room: Rect,
    size: (f32, f32),
    pose: &mut Pose,
    is_exit: bool,
) {
    use Effect::*;
    let act = if is_exit { Act::Exit } else { Act::Enter };
    let way = look.way(Some(act)).unwrap_or(Way::In);
    let eased = landing(part);
    let left = 1. - eased;
    match look.effect {
        Appear => {}
        Fade => pose.opacity *= part,
        Fly => {
            let (x, y) = way.side();
            let far = |side: f32, start: f32, length: f32, whole: f32| match side {
                side if side < 0. => -(start + length),
                side if side > 0. => whole - start,
                _ => 0.,
            };
            pose.shift.0 += left * far(x, room.left, room.width, size.0);
            pose.shift.1 += left * far(y, room.top, room.height, size.1);
        }
        Float => {
            pose.opacity *= part;
            pose.shift.1 += left * way.side().1 * size.1 * 0.1;
        }
        Peek => {
            let (x, y) = way.side();
            let (x, y) = (x * left * room.width, y * left * room.height);
            pose.shift.0 += x;
            pose.shift.1 += y;
            pose.parts = Some(vec![Rect {
                left: (-x).max(0.),
                top: (-y).max(0.),
                width: room.width - x.abs(),
                height: room.height - y.abs(),
            }]);
        }
        Zoom if way == Way::Out => {
            scale(pose, 1. + 3. * left);
            pose.opacity *= part;
        }
        Zoom => scale(pose, eased),
        Grow => {
            scale(pose, eased);
            pose.angle += 90. * left;
            pose.opacity *= part;
        }
        Bounce => {
            // Three jumps, each lower than the one before it.
            let (x, height) = (part, (part * 3. * PI).cos().abs() * (1. - part).powi(2));
            pose.shift.0 -= (1. - x) * size.0 * 0.25;
            pose.shift.1 -= height * (room.top + room.height);
            pose.opacity *= (part * 5.).min(1.);
        }
        Swivel => {
            pose.scale.0 *= (part * TAU).cos();
            pose.opacity *= (part * 2.).min(1.);
        }
        Flip => {
            pose.scale.0 *= (left * PI / 2.).cos();
            pose.opacity *= part;
        }
        Spiral => {
            let turn = left * TAU * 1.5;
            pose.shift.0 += turn.sin() * left * size.0 * 0.3;
            pose.shift.1 += (turn.cos() - 1.) * left * size.1 * 0.3;
            pose.angle += left * 360.;
            scale(pose, eased);
        }
        Stretch => {
            // The side from where it comes stays.
            let (x, y) = way.side();
            if x == 0. {
                pose.scale.1 *= eased;
                pose.shift.1 += y * left * room.height / 2.;
            } else {
                pose.scale.0 *= eased;
                pose.shift.0 += x * left * room.width / 2.;
            }
        }
        _ => {
            let parts = parts(
                look.effect,
                way,
                look.amount(),
                part,
                (room.width, room.height),
            );
            pose.parts = Some(parts);
        }
    }
}

fn scale(pose: &mut Pose, by: f32) {
    pose.scale.0 *= by;
    pose.scale.1 *= by;
}

fn stress(look: &MotionLook, part: f32, room: Rect, pose: &mut Pose) {
    use Effect::*;
    // There and back.
    let swing = (part * PI).sin();
    match look.effect {
        Pulse => {
            scale(pose, 1. + 0.08 * swing);
            pose.opacity *= 1. - 0.3 * swing;
        }
        Scale => {
            let whole = look.amount() / 100.;
            scale(pose, 1. + (whole - 1.) * smooth(part));
        }
        Spin => {
            // Turns that follow each other are one.
            let part = match look.repeat {
                Repeat::Times(1) => smooth(part),
                _ => part,
            };
            pose.angle += look.amount() * part;
        }
        Teeter => pose.angle += 4. * (part * TAU * 2.).sin() * (1. - part).sqrt(),
        Flash if (0.25..0.75).contains(&part) => pose.opacity = 0.,
        Wave => pose.shift.1 -= room.height.min(60.) * 0.35 * (part * TAU).sin(),
        Transparent => pose.opacity *= 1. - look.amount().min(100.) / 100. * smooth(part),
        _ => {
            if let Some(tint) = Tint::of(look) {
                pose.tints.push((tint, smooth(part)));
            }
        }
    }
}

/// How high the bands are that a form with curves is made of, in points.
const BAND: f32 = 1.;

/// The parts of a room that are seen when so much of an effect is done.
pub(crate) fn parts(
    effect: Effect,
    way: Way,
    amount: f32,
    part: f32,
    (width, height): (f32, f32),
) -> Vec<Rect> {
    use Effect::*;
    let rect = |left: f32, top: f32, right: f32, bottom: f32| Rect {
        left: left.clamp(0., width),
        top: top.clamp(0., height),
        width: (right.clamp(0., width) - left.clamp(0., width)).max(0.),
        height: (bottom.clamp(0., height) - top.clamp(0., height)).max(0.),
    };
    let whole = rect(0., 0., width, height);
    if part >= 1. {
        return vec![whole];
    }
    if part <= 0. {
        return Vec::new();
    }
    let (w, h) = (width * part, height * part);
    let (x, y) = (width / 2., height / 2.);
    // Each band says from where to where it is seen.
    let bands = |seen: &dyn Fn(f32) -> Vec<(f32, f32)>| {
        let count = (height / BAND).ceil().clamp(1., 1200.);
        let step = height / count;
        let bands = (0..count as usize).map(|at| at as f32 * step);
        let bands = bands.flat_map(|top| {
            let seen = seen(top + step / 2.).into_iter();
            seen.map(move |(from, to)| (from, top, to, top + step))
        });
        let bands = bands.map(|(from, top, to, bottom)| rect(from, top, to, bottom));
        bands.filter(|band| band.width > 0.).collect::<Vec<_>>()
    };
    // From the outside in, what is seen is what is not inside.
    let around = |inside: Option<(f32, f32)>| match (way, inside) {
        (Way::In, Some((from, to))) => vec![(0., from), (to, width)],
        (Way::In, None) => vec![(0., width)],
        (_, inside) => inside.into_iter().collect(),
    };
    // How large the form in the middle is.
    let form = if way == Way::In { 1. - part } else { part };
    match effect {
        Wipe => vec![match way {
            Way::Left => rect(0., 0., w, height),
            Way::Right => rect(width - w, 0., width, height),
            Way::Top => rect(0., 0., width, h),
            _ => rect(0., height - h, width, height),
        }],
        Split => match way {
            Way::VerticalOut => vec![rect(x - w / 2., 0., x + w / 2., height)],
            Way::HorizontalOut => vec![rect(0., y - h / 2., width, y + h / 2.)],
            Way::Horizontal => vec![
                rect(0., 0., width, h / 2.),
                rect(0., height - h / 2., width, height),
            ],
            _ => vec![
                rect(0., 0., w / 2., height),
                rect(width - w / 2., 0., width, height),
            ],
        },
        Circle => {
            let radius = x.hypot(y) * form;
            bands(&|at| {
                let away = radius * radius - (at - y) * (at - y);
                around((away > 0.).then(|| (x - away.sqrt(), x + away.sqrt())))
            })
        }
        Diamond => bands(&|at| {
            let half = width * form - (at - y).abs() * width / height;
            around((half > 0.).then_some((x - half, x + half)))
        }),
        Box => bands(&|at| {
            let is_in = (at - y).abs() < y * form;
            around(is_in.then_some((x - x * form, x + x * form)))
        }),
        Plus => bands(&|at| match way {
            // The corners close last.
            Way::In => {
                let is_edge = (at - y).abs() > y * form;
                match is_edge {
                    true => {
                        let half = x * part;
                        vec![(0., half), (width - half, width)]
                    }
                    false => Vec::new(),
                }
            }
            _ => match (at - y).abs() < y * part {
                true => vec![(0., width)],
                false => vec![(x - x * part, x + x * part)],
            },
        }),
        Wheel | Clock => {
            let spokes = if effect == Clock { 1. } else { amount.max(1.) };
            bands(&|at| fan(at, (x, y), width, spokes, part, false))
        }
        Wedge => bands(&|at| fan(at, (x, y), width, 1., part, true)),
        Blinds => {
            const COUNT: usize = 6;
            let strips = (0..COUNT).map(|at| at as f32 / COUNT as f32);
            let part = part / COUNT as f32;
            let strips = strips.map(|from| match way {
                Way::Vertical => rect(from * width, 0., (from + part) * width, height),
                _ => rect(0., from * height, width, (from + part) * height),
            });
            strips.collect()
        }
        Bars => {
            let is_upright = way == Way::Vertical;
            let length = if is_upright { width } else { height };
            let count = (length / 8.).ceil().max(1.);
            let bars = (0..count as usize).filter(|at| chance(*at, 0) < part);
            let bars = bars.map(|at| (at as f32 / count, (at + 1) as f32 / count));
            let bars = bars.map(|(from, to)| match is_upright {
                true => rect(from * width, 0., to * width, height),
                false => rect(0., from * height, width, to * height),
            });
            bars.collect()
        }
        Checkerboard => {
            let across = way != Way::Vertical;
            let (columns, rows) = (8, 6);
            let (cw, ch) = (width / columns as f32, height / rows as f32);
            let mut all = Vec::new();
            for row in 0..rows {
                for column in 0..columns + 1 {
                    // Each other one starts half a field before.
                    let odd = if across { row % 2 } else { column % 2 } as f32;
                    let (left, top) = match across {
                        true => ((column as f32 - odd / 2.) * cw * 1., row as f32 * ch),
                        false => (column as f32 * cw, (row as f32 - odd / 2.) * ch),
                    };
                    all.push(match across {
                        true => rect(left, top, left + cw * part, top + ch),
                        false => rect(left, top, left + cw, top + ch * part),
                    });
                }
                if !across && row + 1 == rows {
                    for column in (1..columns).step_by(2) {
                        let (left, top) = (column as f32 * cw, height - ch / 2.);
                        all.push(rect(left, top, left + cw, top + ch * part));
                    }
                }
            }
            all.retain(|field| field.width > 0. && field.height > 0.);
            all
        }
        Strips => {
            // Steps that go from one corner to the other.
            const COUNT: usize = 16;
            let (sx, sy) = way.side();
            let steps = (0..COUNT).map(|at| {
                let (from, to) = (at as f32 / COUNT as f32, (at + 1) as f32 / COUNT as f32);
                let away = if sy > 0. { 1. - from } else { from };
                let seen = (2. * part - away).clamp(0., 1.) * width;
                match sx > 0. {
                    true => rect(width - seen, from * height, width, to * height),
                    false => rect(0., from * height, seen, to * height),
                }
            });
            steps.filter(|step| step.width > 0.).collect()
        }
        Dissolve => {
            let side = (width.max(height) / 60.).max(3.);
            let (columns, rows) = ((width / side).ceil(), (height / side).ceil());
            let mut all = Vec::new();
            for row in 0..rows as usize {
                for column in 0..columns as usize {
                    if chance(column, row) < part {
                        let (left, top) = (column as f32 * side, row as f32 * side);
                        all.push(rect(left, top, left + side, top + side));
                    }
                }
            }
            all
        }
        _ => vec![whole],
    }
}

/// What a hand sees that goes around the middle, or two that open like a fan, on one band.
fn fan(
    at: f32,
    (x, y): (f32, f32),
    width: f32,
    spokes: f32,
    part: f32,
    opens: bool,
) -> Vec<(f32, f32)> {
    // The angle with the clock, from the top, in rounds.
    let is_seen = |across: f32| {
        let angle = (across - x).atan2(y - at) / TAU;
        match opens {
            true => angle.abs() * 2. < part,
            false => (angle.rem_euclid(1.) * spokes).fract() < part,
        }
    };
    let step = (width / 400.).max(1.);
    let mut seen: Vec<(f32, f32)> = Vec::new();
    let mut from = 0.;
    while from < width {
        let to = (from + step).min(width);
        if is_seen((from + to) / 2.) {
            match seen.last_mut() {
                Some(last) if last.1 == from => last.1 = to,
                _ => seen.push((from, to)),
            }
        }
        from = to;
    }
    seen
}

/// Always the same for the same place, and like chance beside it.
fn chance(x: usize, y: usize) -> f32 {
    let mut mixed = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77);
    mixed ^= mixed >> 15;
    mixed = mixed.wrapping_mul(0xc2b2_ae3d);
    mixed ^= mixed >> 13;
    (mixed % 10_000) as f32 / 10_000.
}

/// A piece of the slide before or of the new one, while one follows the other.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Piece {
    pub is_new: bool,
    /// Where the whole slide would be.
    pub place: Rect,
    /// What of it is seen.
    pub parts: Option<Vec<Rect>>,
    pub opacity: f32,
}

/// How one slide follows another, from the back to the front.
pub(crate) fn crossing(look: &MotionLook, part: f32, (width, height): (f32, f32)) -> Vec<Piece> {
    use Effect::*;
    let whole = Rect {
        left: 0.,
        top: 0.,
        width,
        height,
    };
    let piece = |is_new| Piece {
        is_new,
        place: whole,
        parts: None,
        opacity: 1.,
    };
    let (old, new) = (piece(false), piece(true));
    let way = look.way(None);
    let eased = smooth(part);
    // Slides keep to themselves what leaves the screen.
    let shifted = |piece: &Piece, x: f32, y: f32| {
        let mut piece = piece.clone();
        (piece.place.left, piece.place.top) = (x, y);
        piece
    };
    match (look.effect, way) {
        (Cut, None) => vec![new],
        (Cut, Some(_)) => match part < 0.5 {
            true => Vec::new(),
            false => vec![new],
        },
        (Fade, Some(_)) => vec![match part < 0.5 {
            true => Piece {
                opacity: 1. - part * 2.,
                ..old
            },
            false => Piece {
                opacity: part * 2. - 1.,
                ..new
            },
        }],
        (Fade | Morph, _) => vec![
            old,
            Piece {
                opacity: part,
                ..new
            },
        ],
        (Push | Cover | Uncover, way) => {
            let (x, y) = way.unwrap_or(Way::Right).side();
            let (x, y) = (x * width, y * height);
            let (gone, left) = (eased, 1. - eased);
            match look.effect {
                Push => vec![
                    shifted(&old, -x * gone, -y * gone),
                    shifted(&new, x * left, y * left),
                ],
                Cover => vec![old, shifted(&new, x * left, y * left)],
                _ => vec![new, shifted(&old, -x * gone, -y * gone)],
            }
        }
        (Zoom, way) => {
            // Through the old one to the new one, or back.
            // The new one lies behind it.
            let sized = |piece: Piece, scale: f32, opacity: f32| Piece {
                place: Rect {
                    left: width * (1. - scale) / 2.,
                    top: height * (1. - scale) / 2.,
                    width: width * scale,
                    height: height * scale,
                },
                opacity,
                ..piece
            };
            match way {
                Some(Way::Out) => vec![
                    sized(new, 1.6 - 0.6 * eased, 1.),
                    sized(old, 1. - 0.6 * eased, 1. - part),
                ],
                _ => vec![
                    sized(new, 0.6 + 0.4 * eased, 1.),
                    sized(old, 1. + eased, 1. - part),
                ],
            }
        }
        (Cube, way) => cube(way.unwrap_or(Way::Right), eased, (width, height)),
        (Doors, way) => {
            // The old one opens in the middle, and the new one comes from behind.
            let scale = 0.7 + 0.3 * eased;
            let is_upright = way != Some(Way::Horizontal);
            let half = |sign: f32| {
                let shift = sign * eased / 2.;
                let (x, y) = match is_upright {
                    true => (shift * width, 0.),
                    false => (0., shift * height),
                };
                let mut seen = whole;
                match is_upright {
                    true => seen.width /= 2.,
                    false => seen.height /= 2.,
                }
                if sign > 0. {
                    match is_upright {
                        true => seen.left = seen.width,
                        false => seen.top = seen.height,
                    }
                }
                Piece {
                    parts: Some(vec![Rect {
                        left: seen.left + x,
                        top: seen.top + y,
                        ..seen
                    }]),
                    ..shifted(&old, x, y)
                }
            };
            let new = Piece {
                place: Rect {
                    left: width * (1. - scale) / 2.,
                    top: height * (1. - scale) / 2.,
                    width: width * scale,
                    height: height * scale,
                },
                ..new
            };
            vec![new, half(-1.), half(1.)]
        }
        (effect, way) => {
            let way = way.unwrap_or(Way::Out);
            let seen = parts(effect, way, 1., part, (width, height));
            vec![
                old,
                Piece {
                    parts: Some(seen),
                    ..new
                },
            ]
        }
    }
}

/// Two sides of a cube that turns, in strips that get smaller where they are further away.
fn cube(way: Way, part: f32, (width, height): (f32, f32)) -> Vec<Piece> {
    const STRIPS: usize = 48;
    let (x, y) = way.side();
    let is_across = x != 0.;
    let sign = if is_across { x } else { y };
    let (length, side) = if is_across {
        (width, height)
    } else {
        (height, width)
    };
    let turn = part * PI / 2.;
    // How far the eye is from the front, in lengths of a side.
    let eye = 2.5;
    // Where a point of a side is on the screen, and how large what is there is.
    let seen = |at: f32, angle: f32| {
        let (from_middle, half) = (at - 0.5, 0.5);
        let across = from_middle * angle.cos() + half * angle.sin();
        let depth = half - (half * angle.cos() - from_middle * angle.sin());
        let scale = eye / (eye + depth);
        ((0.5 + across * scale) * length, scale)
    };
    // The edge comes nearer than the front was, so the whole cube steps back.
    let zoom = 1. / seen(0.5 + sign * 0.5, -sign * turn).1.max(1.);
    let seen = |at: f32, angle: f32| {
        let (place, scale) = seen(at, angle);
        (length / 2. + (place - length / 2.) * zoom, scale * zoom)
    };
    let mut all = Vec::new();
    for (is_new, angle) in [(false, -sign * turn), (true, sign * (PI / 2. - turn))] {
        for strip in 0..STRIPS {
            let (from, to) = (
                strip as f32 / STRIPS as f32,
                (strip + 1) as f32 / STRIPS as f32,
            );
            let ((start, one), (end, other)) = (seen(from, angle), seen(to, angle));
            if end - start <= 0.01 {
                continue;
            }
            let scale = (one + other) / 2.;
            // The whole slide, so large that this strip of it is where it has to be.
            let wide = (end - start) * STRIPS as f32;
            let (first, high) = (start - from * wide, side * scale);
            let off = (side - high) / 2.;
            let (place, strip) = (
                Rect {
                    left: first,
                    top: off,
                    width: wide,
                    height: high,
                },
                Rect {
                    left: start,
                    top: off,
                    // No line between two of them.
                    width: end - start + 0.6,
                    height: high,
                },
            );
            let laid = |rect: Rect| match is_across {
                true => rect,
                false => Rect {
                    left: rect.top,
                    top: rect.left,
                    width: rect.height,
                    height: rect.width,
                },
            };
            all.push(Piece {
                is_new,
                place: laid(place),
                parts: Some(vec![laid(strip)]),
                opacity: 1.,
            });
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use slide_format::Deck;

    const SIZE: (f32, f32) = (960., 540.);

    #[test]
    fn a_thing_comes_moves_and_goes() {
        let deck = Deck::parse(
            "::: slide\n[text] {at=1,1 box=2x2 enter=\"1 fly left 1s\" move=\"1.1 4,0 1s\" exit=\"2 fade 1s\"}\n  A\n:::\n",
        );
        let slide = deck.slides().next().unwrap();
        let of = (slide.root.things[0].id, None);
        let room = Rect {
            left: 60.,
            top: 60.,
            width: 120.,
            height: 120.,
        };
        let timeline = slide.timeline();
        let at = |moment| pose(&timeline, of, moment, room, SIZE);
        assert_eq!(at(Moment::Paper), Some(Pose::default()));
        assert_eq!(at(Moment::Start), None);
        assert_eq!(at(Moment::Click(1, 0.)).unwrap().shift, (-180., 0.));
        assert_eq!(at(Moment::Click(1, 1.)).unwrap().shift, (0., 0.));
        assert_eq!(at(Moment::Click(1, 9.)).unwrap().shift, (240., 0.));
        // A click before it is over goes to its end.
        let leaving = at(Moment::Click(2, 0.5)).unwrap();
        assert_eq!((leaving.shift, leaving.opacity), ((240., 0.), 0.5));
        assert_eq!(at(Moment::Click(2, 1.)), None);
        assert!(is_moving(&timeline, 1, 1.5) && !is_moving(&timeline, 1, 2.));
    }

    /// Every effect starts with nothing, ends with everything, and has more and more between.
    #[test]
    fn parts_grow_until_all_is_there() {
        let area = |parts: &[Rect]| {
            parts
                .iter()
                .map(|part| part.width * part.height)
                .sum::<f32>()
        };
        let effects = Act::Enter.effects().iter().chain(&Effect::TRANSITIONS);
        for effect in effects.copied() {
            let ways = effect.ways(Some(Act::Enter));
            let ways = if ways.is_empty() {
                &[Way::Out][..]
            } else {
                ways
            };
            for way in ways {
                let seen = |part| area(&parts(effect, *way, 3., part, (320., 200.)));
                let whole = 320. * 200.;
                assert_eq!((seen(0.), seen(1.)), (0., whole));
                if seen(0.5) == whole {
                    // It is not one that shows parts.
                    continue;
                }
                let steps: Vec<_> = (1..20).map(|at| seen(at as f32 / 20.)).collect();
                for (index, step) in steps.windows(2).enumerate() {
                    assert!(
                        step[0] <= step[1] + 40.,
                        "{effect:?} {way:?} at {index}: {steps:?}"
                    );
                }
                assert!(steps[18] <= whole * 1.01, "{effect:?} {way:?}: {steps:?}");
            }
        }
    }
}
