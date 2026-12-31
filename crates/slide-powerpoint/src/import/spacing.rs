//! How far apart the lines of a text stand there. A text has one distance for all of its lines
//! here, so one whose lines are very different there becomes several texts, one below the other.

use super::words::{Line, most};

/// How far a line can be from where it is there, in points, and as a part of its size.
const OFF: (f32, f32) = (4., 0.35);
/// A text does not become more than this many.
const MOST: usize = 3;

/// What one text has of all its lines.
#[derive(Clone, Copy, Debug)]
pub struct Spacing {
    /// The size of an empty line, if it is not that of the words.
    pub blank: Option<f32>,
    /// What is free after a line that somebody ended, in points.
    pub between: f32,
    /// How far the line is that is the farthest from its place.
    off: f32,
}

fn size_of(lines: &[Line]) -> f32 {
    let size = most(lines, |_, words| (words.size * 100.).round() as i32);
    size.map_or(18., |size| size as f32 / 100.)
}

impl Spacing {
    pub fn of(lines: &[Line]) -> Self {
        let size = size_of(lines);
        let blanks = || {
            let inside = lines.iter().filter(|line| line.is_blank());
            inside.map(|line| line.size)
        };
        let off: f32 = blanks().map(|own| (own - size).abs() * 1.2).sum();
        let sizes = folio_format::HouseStyle::SIZES;
        let can_say = lines
            .iter()
            .flat_map(|line| &line.words)
            .all(|words| sizes.contains(&words.size));
        let blank = blanks()
            .next()
            .filter(|_| off > 3. && can_say)
            .filter(|first| blanks().all(|own| (own - first).abs() < 0.3));
        // Where each line is there and what is before it here, with nothing between lines.
        let (mut there, mut here, mut ends) = (0., 0., 0.);
        let mut rows = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                there += line.gap;
            }
            rows.push((there, here, ends));
            if line.is_blank() {
                there += line.size * 1.2 * line.spacing;
                here += blank.unwrap_or(size) * 1.2 * line.spacing;
            } else {
                let breaks = line
                    .words
                    .iter()
                    .map(|words| words.text.matches('\n').count());
                ends += 1. + breaks.sum::<usize>() as f32;
            }
        }
        let between = match rows.last() {
            Some((there, here, ends)) if *ends > 0. => ((there - here) / ends).max(0.),
            _ => 0.,
        };
        let between = (between * 10.).round() / 10.;
        let off = rows
            .iter()
            .map(|(there, here, ends)| there - here - ends * between);
        Self {
            blank,
            between,
            off: off.fold(0., |most, own| most.max(own.abs())),
        }
    }
}

/// How far the lines stand to the right without a bullet, if that is the same for all of them.
pub fn indent(lines: &[Line]) -> Option<f32> {
    let lefts = || {
        let lines = lines.iter().filter(|line| !line.is_blank());
        lines.map(|line| line.left)
    };
    let least = lefts().fold(f32::MAX, f32::min);
    let most = lefts().fold(0., f32::max);
    (most - least < 6.).then_some(least.min(most))
}

fn is_even(lines: &[Line]) -> bool {
    let most = OFF.0.max(size_of(lines) * OFF.1);
    Spacing::of(lines).off <= most && indent(lines).is_some()
}

/// Where a text ends and the next one starts, so that each of them has lines that are alike.
pub fn cuts(lines: &[Line]) -> Vec<usize> {
    // A list stays one, whatever is between its items.
    if is_even(lines) || lines.iter().any(|line| line.sign.is_some()) {
        return Vec::new();
    }
    let mut cuts = vec![0, lines.len()];
    while cuts.len() <= MOST {
        let uneven = cuts
            .windows(2)
            .position(|part| !is_even(&lines[part[0]..part[1]]));
        let Some(part) = uneven else { break };
        let (first, last) = (cuts[part], cuts[part + 1]);
        let cost = |lines: &[Line]| {
            let spacing = Spacing::of(lines);
            spacing.off + if indent(lines).is_none() { 1000. } else { 0. }
        };
        let places = (first + 1..last).filter(|at| !lines[*at].is_blank());
        let best = places.min_by(|a, b| {
            let of = |at: usize| cost(&lines[first..at]) + cost(&lines[at..last]);
            of(*a).total_cmp(&of(*b))
        });
        let Some(best) = best else { break };
        cuts.insert(part + 1, best);
    }
    let is_better = cuts
        .windows(2)
        .all(|part| is_even(&lines[part[0]..part[1]]));
    match is_better {
        true => cuts[1..cuts.len() - 1].to_vec(),
        false => Vec::new(),
    }
}
