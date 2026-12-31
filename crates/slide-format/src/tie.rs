//! Lines that hold on to other things, and the names by which they do.

use crate::{Id, Kind, Outline, Slide, Step, Thing, edit::point};

type Point = (f32, f32);

/// Where a line can hold on to a thing: the middle of one of its sides.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dot {
    Top,
    Right,
    Bottom,
    Left,
}

impl Dot {
    pub const ALL: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
        }
    }

    /// Where it is on a thing of this size, from its corner at the top left. On a form it is
    /// where the form ends in that direction.
    pub fn on(self, outline: Option<&Outline>, width: f32, height: f32) -> Point {
        let (x, y) = (width / 2., height / 2.);
        let is_across = matches!(self, Self::Left | Self::Right);
        let edges = outline.filter(|outline| !outline.is_open).map(|outline| {
            // The places where the way around crosses the middle.
            let flip = |(x, y): Point| if is_across { (x, y) } else { (y, x) };
            let middle = if is_across { y } else { x };
            let points: Vec<_> = outline.points().into_iter().map(flip).collect();
            let pairs = points.iter().zip(points.iter().cycle().skip(1));
            let crossings = pairs.filter_map(move |(a, b)| {
                let (low, high) = (a.1.min(b.1), a.1.max(b.1));
                if !(low - 0.01..=high + 0.01).contains(&middle) {
                    return None;
                }
                let part = if high - low < 0.01 {
                    0.
                } else {
                    (middle - a.1) / (b.1 - a.1)
                };
                Some(a.0 + (b.0 - a.0) * part.clamp(0., 1.))
            });
            crossings.collect::<Vec<_>>()
        });
        let edges = edges.unwrap_or_default().into_iter();
        let is_first = matches!(self, Self::Left | Self::Top);
        let edge = edges.reduce(|a, b| if is_first { a.min(b) } else { a.max(b) });
        match self {
            Self::Top => (x, edge.unwrap_or(0.)),
            Self::Bottom => (x, edge.unwrap_or(height)),
            Self::Left => (edge.unwrap_or(0.), y),
            Self::Right => (edge.unwrap_or(width), y),
        }
    }
}

impl Outline {
    /// The way around in short straight pieces.
    fn points(&self) -> Vec<Point> {
        let mut points = vec![self.start];
        for step in &self.steps {
            let from = *points.last().expect("it starts somewhere");
            match *step {
                Step::Line(to) => points.push(to),
                Step::Curve(a, b, to) => points.extend((1..=16).map(|part| {
                    let t = part as f32 / 16.;
                    let u = 1. - t;
                    let of = |from: f32, a: f32, b: f32, to: f32| {
                        u * u * u * from + 3. * u * u * t * a + 3. * u * t * t * b + t * t * t * to
                    };
                    (of(from.0, a.0, b.0, to.0), of(from.1, a.1, b.1, to.1))
                })),
            }
        }
        points
    }
}

/// An end of a line.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// In squares, from the corner of the slide or of what the line lies on.
    At(f64, f64),
    /// It holds on to the thing with this name.
    On(String, Dot),
}

impl End {
    pub(crate) fn read(value: &str) -> Option<Self> {
        if let Some((name, dot)) = value.rsplit_once('.')
            && let Some(dot) = Dot::ALL.into_iter().find(|own| own.name() == dot)
        {
            return is_name(name).then(|| Self::On(name.into(), dot));
        }
        crate::attributes::place(value).map(|(x, y)| Self::At(x, y))
    }

    pub(crate) fn write(&self) -> String {
        match self {
            Self::At(x, y) => point((*x, *y)),
            Self::On(name, dot) => format!("{name}.{}", dot.name()),
        }
    }

    pub fn name(&self) -> Option<&str> {
        match self {
            Self::At(..) => None,
            Self::On(name, _) => Some(name),
        }
    }
}

/// Letters, digits, `-` and `_`.
pub(crate) fn is_name(name: &str) -> bool {
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    !name.is_empty() && name.chars().all(is_part)
}

pub(crate) const ENDS: [&str; 2] = ["at", "to"];

impl Thing {
    /// By which lines hold on to it.
    pub fn name(&self) -> Option<&str> {
        let is_free = self.kind != Kind::Line && !self.kind.is_group();
        let name = self.attributes.get("name");
        name.filter(|name| is_free && is_name(name))
    }

    /// The two ends of a line that goes from one place to another, or from thing to thing.
    pub fn line_ends(&self) -> Option<[End; 2]> {
        if self.kind != Kind::Line {
            return None;
        }
        let end = |name| End::read(self.attributes.get(name)?);
        Some([end("at")?, end("to")?])
    }

    pub(crate) fn set_ends(&mut self, ends: [&End; 2]) {
        for (name, end) in ENDS.into_iter().zip(ends) {
            self.attributes.set(name, Some(&end.write()));
        }
    }

    /// Has a line let go of all but what `keeps` says. `places` is where its ends are, in
    /// squares from the corner of what it lies on.
    pub fn let_go(&mut self, places: [(f64, f64); 2], keeps: impl Fn(&str) -> bool) {
        let Some(ends) = self.line_ends() else {
            return;
        };
        for ((name, end), (x, y)) in ENDS.into_iter().zip(ends).zip(places) {
            if end.name().is_some_and(|name| !keeps(name)) {
                self.attributes.set(name, Some(&End::At(x, y).write()));
            }
        }
    }
}

impl Slide {
    pub fn named(&self, name: &str) -> Option<&Thing> {
        let mut all = self.root.all().into_iter();
        all.find(|thing| thing.name() == Some(name))
    }

    /// The name of a thing, which gets one if it has none.
    pub fn name(&mut self, id: Id) -> Option<String> {
        let thing = self.thing(id)?;
        if thing.kind == Kind::Line || thing.kind.is_group() {
            return None;
        }
        if let Some(name) = thing.name() {
            return Some(name.to_owned());
        }
        let name = self.free_name();
        self.set(id, "name", Some(&name));
        Some(name)
    }

    pub(crate) fn free_name(&self) -> String {
        let names = (1..).map(|number: u32| number.to_string());
        let all = self.root.all();
        let is_free = |name: &String| all.iter().all(|thing| thing.name() != Some(name));
        names.into_iter().find(is_free).expect("numbers do not end")
    }

    /// Has a line go from one place or thing to another. An end without one stays.
    pub fn stretch(&mut self, id: Id, ends: [Option<End>; 2]) -> bool {
        let line = self.root.find_mut(id);
        let Some((line, [from, to])) = line.and_then(|line| {
            let ends = line.line_ends()?;
            Some((line, ends))
        }) else {
            return false;
        };
        let [first, last] = &ends;
        line.set_ends([
            first.as_ref().unwrap_or(&from),
            last.as_ref().unwrap_or(&to),
        ]);
        true
    }

    /// The lines that hold on to something that is not here any more.
    pub fn loose_ends(&self) -> Vec<Id> {
        let all = self.root.all().into_iter();
        let is_loose = |thing: &&Thing| {
            let ends = thing.line_ends().into_iter().flatten();
            let mut ends = ends.filter_map(|end| Some(self.named(end.name()?).is_none()));
            ends.any(|is_loose| is_loose)
        };
        all.filter(is_loose).map(|thing| thing.id).collect()
    }

    pub fn let_go(&mut self, id: Id, places: [(f64, f64); 2], keeps: impl Fn(&str) -> bool) {
        if let Some(line) = self.root.find_mut(id) {
            line.let_go(places, keeps);
        }
    }

    /// Gives copies names of their own, by which their lines hold on to them.
    pub(crate) fn rename(&mut self, ids: &[Id]) {
        let copies: Vec<_> = ids
            .iter()
            .filter_map(|id| self.thing(*id))
            .flat_map(|thing| thing.all())
            .map(|thing| thing.id)
            .collect();
        let mut names = Vec::new();
        for id in &copies {
            let Some(name) = self.thing(*id).and_then(Thing::name).map(str::to_owned) else {
                continue;
            };
            let mut all = self.root.all().into_iter();
            if all.any(|other| other.id != *id && other.name() == Some(&name)) {
                let new = self.free_name();
                self.set(*id, "name", Some(&new));
                names.push((name, new));
            }
        }
        for id in copies {
            let line = self.root.find_mut(id);
            let Some((line, mut ends)) = line.and_then(|line| {
                let ends = line.line_ends()?;
                Some((line, ends))
            }) else {
                continue;
            };
            for end in &mut ends {
                if let End::On(name, _) = end
                    && let Some((_, new)) = names.iter().find(|(old, _)| old == name)
                {
                    name.clone_from(new);
                }
            }
            line.set_ends(ends.each_ref());
        }
    }
}
