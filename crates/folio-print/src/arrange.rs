//! Lining up and spacing out what lies freely, on slides and on cells.
use crate::Rect;

/// The sides, or the middles, that several things have in common.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineUp {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
}

/// By how much a thing goes across and down to line up with `of`.
pub fn lined_up(room: Rect, how: LineUp, of: Rect) -> (f32, f32) {
    let (wide, high) = (of.width - room.width, of.height - room.height);
    let (x, y) = (of.left - room.left, of.top - room.top);
    match how {
        LineUp::Left => (x, 0.),
        LineUp::Center => (x + wide / 2., 0.),
        LineUp::Right => (x + wide, 0.),
        LineUp::Top => (0., y),
        LineUp::Middle => (0., y + high / 2.),
        LineUp::Bottom => (0., y + high),
    }
}

/// By how much each of these goes so that the room between each two is the same. The first and the
/// last stay, or go to the edges of `within`.
pub fn spaced(rooms: &[Rect], is_across: bool, within: Option<Rect>) -> Vec<(f32, f32)> {
    let span = |rect: Rect| match is_across {
        true => (rect.left, rect.width),
        false => (rect.top, rect.height),
    };
    let spans: Vec<_> = rooms.iter().map(|room| span(*room)).collect();
    let mut order: Vec<usize> = (0..rooms.len()).collect();
    let middle = |index: usize| spans[index].0 + spans[index].1 / 2.;
    order.sort_by(|a, b| middle(*a).total_cmp(&middle(*b)));
    let (Some(first), Some(last)) = (order.first(), order.last()) else {
        return Vec::new();
    };
    let ends = (spans[*first].0, spans[*last].0 + spans[*last].1);
    let (from, to) = within.map(span).map_or(ends, |(at, long)| (at, at + long));
    let free = to - from - spans.iter().map(|(_, long)| long).sum::<f32>();
    // One alone has the same room on both sides.
    let (mut at, gap) = match rooms.len() {
        1 => (from + free / 2., 0.),
        count => (from, free / (count - 1) as f32),
    };
    let mut moves = vec![(0., 0.); rooms.len()];
    for index in order {
        let (was, long) = spans[index];
        moves[index] = match is_across {
            true => (at - was, 0.),
            false => (0., at - was),
        };
        at += long + gap;
    }
    moves
}
