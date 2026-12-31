//! What moves on a slide of PowerPoint, in the words of Folio.

use ooxml_drawingml::{ColorValue, Theme};
use roxmltree::Node;
use slide_format::{
    Deck, Slide, Thing,
    motion::{Act, Effect, Motion, MotionLook, Repeat, Transition, Turn, Way},
};

use super::words::Line;
use crate::motion::{ENTRANCES, LATER, STRESSES, WAYS, turned};

/// One effect of one thing, with when it happens.
#[derive(Clone, Debug)]
pub struct Move {
    /// The number of the thing, or of the group that it is in.
    pub id: u32,
    pub act: Act,
    pub look: MotionLook,
    /// The paragraphs that it is about, with the turn of each, or everything.
    pub turns: Vec<(Option<usize>, Turn)>,
    /// It was said of paragraphs, and more of them can follow.
    is_list: bool,
}

/// What is said about the movements of a slide.
#[derive(Default)]
pub struct Moves {
    pub all: Vec<Move>,
    pub transition: Option<Transition>,
    pub next: Option<f32>,
    /// Something is another effect here, or is not there.
    pub is_other: bool,
}

/// Knows the colours, and how many squares high the slide is.
pub struct Reading<'a> {
    pub color: &'a dyn Fn(Node) -> Option<String>,
    pub height: f32,
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|node| node.tag_name().name() == name)
}

fn number(node: Node, name: &str) -> Option<f32> {
    node.attribute(name)?.parse().ok()
}

fn seconds(milliseconds: f32) -> f32 {
    (milliseconds / 10.).round() / 100.
}

/// The parts of time in one.
fn inside<'a, 'i>(time: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    let all = child(time, "childTnLst").into_iter();
    all.flat_map(|all| all.children().filter(Node::is_element))
}

/// How long it waits.
fn delay(time: Node) -> f32 {
    let conditions = child(time, "stCondLst");
    let first = conditions.and_then(|all| child(all, "cond"));
    let delay = first.and_then(|first| number(first, "delay"));
    delay.unwrap_or(0.)
}

impl Reading<'_> {
    pub fn read(&self, xml: &str) -> Moves {
        let mut moves = Moves::default();
        let Ok(document) = roxmltree::Document::parse(xml) else {
            return moves;
        };
        let root = document.root_element();
        self.transition(root, &mut moves);
        let mut all = root.descendants();
        let Some(timing) = all.find(|node| node.tag_name().name() == "timing") else {
            return moves;
        };
        for time in timing.descendants() {
            match time.attribute("nodeType") {
                Some("mainSeq") => self.sequence(time, &mut moves),
                // What waits for a click on one thing.
                Some("interactiveSeq") => {
                    let mut own = time.descendants();
                    moves.is_other |= own.any(|own| own.has_attribute("presetClass"));
                }
                _ => {}
            }
        }
        moves
    }

    fn sequence(&self, sequence: Node, moves: &mut Moves) {
        let mut click = 0;
        for (index, step) in inside(sequence).enumerate() {
            let Some(step) = child(step, "cTn") else {
                continue;
            };
            let begins = |cond: Node| cond.attribute("evt") == Some("onBegin");
            let conditions = child(step, "stCondLst");
            let is_first = index == 0;
            let is_begin = conditions.is_some_and(|all| all.children().any(begins));
            if !(is_first && is_begin) {
                click += 1;
            }
            let parts = inside(step).filter_map(|part| child(part, "cTn"));
            for (after, part) in parts.enumerate() {
                let turn = Turn {
                    click,
                    after: after as _,
                };
                for effect in inside(part).filter_map(|effect| child(effect, "cTn")) {
                    self.effect(effect, turn, moves);
                }
            }
        }
    }

    fn effect(&self, effect: Node, turn: Turn, moves: &mut Moves) {
        let act = match effect.attribute("presetClass") {
            Some("entr") => Act::Enter,
            Some("emph") => Act::Emphasis,
            Some("exit") => Act::Exit,
            Some("path") => Act::Move,
            // Films start by themselves here too, and nothing else is of this kind.
            Some(_) => return,
            None => {
                moves.is_other = true;
                return;
            }
        };
        let mut all = effect.descendants();
        let target = all.find(|node| node.tag_name().name() == "spTgt");
        let Some((target, id)) = target.and_then(|target| {
            let id = target.attribute("spid")?.parse().ok()?;
            Some((target, id))
        }) else {
            return;
        };
        let Some(look) = self.look(effect, act, moves) else {
            moves.is_other = true;
            return;
        };
        let mut lines = target.descendants();
        let lines = lines.find(|node| node.tag_name().name() == "pRg");
        let lines = lines.and_then(|own| {
            let number = |name: &str| own.attribute(name)?.parse::<usize>().ok();
            Some(number("st")?..=number("end")?)
        });
        // The ground of a text goes with its words.
        let is_list = lines.is_some() || child(target, "bg").is_some();
        let turns: Vec<_> = match lines {
            Some(lines) => lines.take(1000).map(|line| (Some(line), turn)).collect(),
            None => vec![(None, turn)],
        };
        // One effect of all paragraphs is one there for each of them.
        let known = moves.all.iter_mut().rev().find(|known| {
            let is_same = (known.id, known.act) == (id, act) && known.look == look;
            let is_there =
                |(line, _): &(Option<usize>, Turn)| turns.iter().any(|(own, _)| own == line);
            is_list && known.is_list && is_same && !known.turns.iter().any(is_there)
        });
        match known {
            Some(known) => known.turns.extend(turns),
            None => moves.all.push(Move {
                id,
                act,
                look,
                turns,
                is_list,
            }),
        }
    }

    fn look(&self, effect: Node, act: Act, moves: &mut Moves) -> Option<MotionLook> {
        let kind = number(effect, "presetID").unwrap_or(0.) as u32;
        let own_way = number(effect, "presetSubtype").unwrap_or(0.) as u32;
        let named = |name: &'static str| {
            let mut all = effect.descendants();
            all.find(move |node| node.tag_name().name() == name)
        };
        let (own, is_other) = match act {
            Act::Move => (Effect::Path, false),
            Act::Emphasis => {
                let found = STRESSES.iter().find(|(number, _)| *number == kind);
                match found {
                    Some((_, effect)) => (*effect, false),
                    None => (other_stress(kind), true),
                }
            }
            Act::Enter | Act::Exit => {
                let found = ENTRANCES.iter().find(|(number, _)| *number == kind);
                match found {
                    Some((_, effect)) => (*effect, false),
                    None => (other_entrance(kind), true),
                }
            }
        };
        moves.is_other |= is_other;
        let mut look = MotionLook::new(own);
        let way = match own {
            Effect::Float if matches!(kind, 47 | 30 | 54) => Some(Way::Top),
            Effect::Float => None,
            _ => {
                let found = WAYS.iter().find(|(_, number)| *number == own_way);
                found.map(|(way, _)| *way)
            }
        };
        let way = match act {
            Act::Exit => way.map(|way| turned(own, way)),
            _ => way,
        };
        let ways = own.ways(Some(act));
        // The usual one needs no word.
        look.way = way.filter(|way| ways.iter().skip(1).any(|own| own == way));
        let amount = match own {
            Effect::Wheel => Some(own_way as f32),
            Effect::Scale => {
                let by = named("animScale");
                let by = by.and_then(|scale| child(scale, "by").or(child(scale, "to")));
                by.and_then(|by| number(by, "x"))
                    .map(|x| (x / 1000.).round())
            }
            Effect::Spin => {
                let by = named("animRot").and_then(|turn| number(turn, "by"));
                by.map(|by| (by / 60_000.).round())
            }
            Effect::Transparent => {
                let mut all = effect.descendants();
                let opacity = all.find(|node| {
                    let name = node.tag_name().name() == "set";
                    name && node
                        .descendants()
                        .any(|node| node.text() == Some("style.opacity"))
                });
                let value = opacity.and_then(|set| {
                    let mut all = set.descendants();
                    let value = all.find(|node| node.tag_name().name() == "strVal")?;
                    number(value, "val")
                });
                value.map(|value| (100. - value * 100.).round())
            }
            _ => None,
        };
        let usual = own.amount().map(|(_, usual)| usual);
        look.amount = amount.filter(|amount| Some(*amount) != usual);
        if own.has_color() {
            let to = named("animClr").and_then(|own| child(own, "to"));
            let color = to.and_then(|to| to.children().find(Node::is_element));
            look.color = color.and_then(self.color);
            look.color.as_ref()?;
        }
        if own == Effect::Path {
            look.path = self.path(named("animMotion")?.attribute("path")?);
            if look.path.is_empty() {
                return None;
            }
        }
        look.delay = seconds(delay(effect));
        let mut inner = 1.;
        let mut most: Option<f32> = None;
        for time in effect.descendants().skip(1) {
            if time.tag_name().name() != "cTn" {
                continue;
            }
            let is_set = time.ancestors().any(|node| node.tag_name().name() == "set");
            let Some(length) = number(time, "dur").filter(|_| !is_set) else {
                continue;
            };
            if let Some(count) = number(time, "repeatCount") {
                inner = f32::max(inner, count / 1000.);
            }
            let there_and_back = match time.attribute("autoRev") {
                Some("1" | "true") => 2.,
                _ => 1.,
            };
            let end = delay(time) + length * there_and_back;
            most = Some(most.map_or(end, |most| most.max(end)));
        }
        if let Some(most) = most {
            look.seconds = seconds(most);
        } else if own != Effect::Transparent {
            look.seconds = 0.;
        }
        let repeats = effect.attribute("repeatCount");
        let mut inside = effect.descendants().skip(1);
        let is_endless = |count: Option<&str>| count == Some("indefinite");
        if is_endless(repeats) || inside.any(|node| is_endless(node.attribute("repeatCount"))) {
            look.repeat = Repeat::Always;
        } else {
            let count = number(effect, "repeatCount").map_or(1., |count| count / 1000.);
            look.repeat = Repeat::Times((count * inner).round().clamp(1., 99.) as u16);
        }
        Some(look)
    }

    /// The places of a path, in squares. A curve is a few straight lines.
    fn path(&self, text: &str) -> Vec<(f32, f32)> {
        let mut words = text
            .split([' ', ',', '\n', '\t'])
            .filter(|word| !word.is_empty());
        let mut all: Vec<(f32, f32)> = Vec::new();
        let mut now = (0., 0.);
        let mut first = now;
        let mut command = 'L';
        while let Some(word) = words.next() {
            let mut start = word;
            if let Some(letter) = word.chars().next().filter(char::is_ascii_alphabetic) {
                command = letter;
                start = &word[1..];
                match letter.to_ascii_uppercase() {
                    'Z' => {
                        all.push(first);
                        continue;
                    }
                    'E' => break,
                    _ => {}
                }
            }
            let mut value = |own: &str| -> Option<f32> {
                let own = if own.is_empty() { words.next()? } else { own };
                own.parse().ok()
            };
            let mut point = |own: &str| {
                let (x, y) = (value(own)?, value("")?);
                let is_relative = command.is_ascii_lowercase();
                let from = if is_relative { now } else { (0., 0.) };
                Some((from.0 + x, from.1 + y))
            };
            let Some(to) = point(start) else { break };
            match command.to_ascii_uppercase() {
                'M' => {
                    first = to;
                    if to != (0., 0.) {
                        all.push(to);
                    }
                    now = to;
                }
                'C' => {
                    let (Some(second), Some(end)) = (point(""), point("")) else {
                        break;
                    };
                    for part in [0.25, 0.5, 0.75, 1.] {
                        let left: f32 = 1. - part;
                        let at = |start: f32, one: f32, two: f32, end: f32| {
                            left.powi(3) * start
                                + 3. * left.powi(2) * part * one
                                + 3. * left * part * part * two
                                + part.powi(3) * end
                        };
                        all.push((
                            at(now.0, to.0, second.0, end.0),
                            at(now.1, to.1, second.1, end.1),
                        ));
                    }
                    now = end;
                }
                _ => {
                    all.push(to);
                    now = to;
                }
            }
        }
        let short = |part: f32| (part * 100.).round() / 100. + 0.;
        let all = all.into_iter();
        let all = all.map(|(x, y)| (short(x * 16.), short(y * self.height)));
        let all = all.filter(|(x, y)| x.abs() <= 100. && y.abs() <= 100.);
        all.take(100).collect()
    }

    fn transition(&self, root: Node, moves: &mut Moves) {
        let mut all = root.descendants();
        // The first one is that of the newest program.
        let Some(own) = all.find(|node| node.tag_name().name() == "transition") else {
            return;
        };
        moves.next = number(own, "advTm").map(seconds);
        let Some(kind) = own.children().find(|node| {
            node.is_element() && !matches!(node.tag_name().name(), "sndAc" | "extLst")
        }) else {
            return;
        };
        use Effect::*;
        let dir = kind.attribute("dir");
        let is_black = matches!(kind.attribute("thruBlk"), Some("1" | "true"));
        let sides = || match dir {
            Some("r") => Way::Left,
            Some("d") => Way::Top,
            Some("u") => Way::Bottom,
            Some("rd") => Way::TopLeft,
            Some("ld") => Way::TopRight,
            Some("ru") => Way::BottomLeft,
            Some("lu") => Way::BottomRight,
            _ => Way::Right,
        };
        let along = || match dir {
            Some("vert") => Way::Vertical,
            _ => Way::Horizontal,
        };
        let inside = || if dir == Some("in") { Way::In } else { Way::Out };
        let name = kind.tag_name().name();
        let (effect, way) = match name {
            "morph" => (Morph, None),
            "fade" => (Fade, is_black.then_some(Way::Black)),
            "cut" => (Cut, is_black.then_some(Way::Black)),
            "push" => (Push, Some(sides())),
            "wipe" => (Wipe, Some(sides())),
            "cover" => (Cover, Some(sides())),
            "pull" => (Uncover, Some(sides())),
            "split" => {
                let is_upright = kind.attribute("orient") == Some("vert");
                let way = match (is_upright, dir == Some("in")) {
                    (true, true) => Way::Vertical,
                    (true, false) => Way::VerticalOut,
                    (false, true) => Way::Horizontal,
                    (false, false) => Way::HorizontalOut,
                };
                (Split, Some(way))
            }
            "circle" => (Circle, None),
            "diamond" => (Diamond, None),
            "plus" => (Plus, None),
            "zoom" => (Box, None),
            "wheel" | "wedge" | "wheelReverse" => (Clock, None),
            "randomBar" => (Bars, Some(along())),
            "blinds" | "comb" => (Blinds, Some(along())),
            "checker" => (Checkerboard, Some(along())),
            "dissolve" => (Dissolve, None),
            "prism" => (Cube, Some(sides())),
            "doors" | "window" => (Doors, Some(along())),
            "warp" | "flythrough" | "newsflash" => (Zoom, Some(inside())),
            // Those that Folio does not have are the nearest that it has.
            "switch" | "flip" | "ferris" | "gallery" | "conveyor" => (Cube, Some(sides())),
            "pan" | "strips" => (Push, None),
            "ripple" => (Circle, None),
            "vortex" | "honeycomb" | "shred" | "glitter" => (Dissolve, None),
            _ => (Fade, None),
        };
        let is_known = matches!(
            name,
            "morph"
                | "fade"
                | "cut"
                | "push"
                | "wipe"
                | "cover"
                | "pull"
                | "split"
                | "circle"
                | "diamond"
                | "plus"
                | "zoom"
                | "randomBar"
                | "blinds"
                | "checker"
                | "dissolve"
                | "doors"
                | "warp"
        ) || name == "wheel" && kind.attribute("spokes") == Some("1")
            || name == "prism" && kind.attribute("isContent").is_none();
        moves.is_other |= !is_known;
        let mut look = MotionLook::new(effect);
        let ways = effect.ways(None);
        let is_plain = matches!(effect, Fade | Cut);
        look.way = way.filter(|way| {
            let own = ways.iter().skip(usize::from(!is_plain));
            own.clone().any(|own| own == way)
        });
        if effect != Cut {
            let own = own
                .attribute((LATER, "dur"))
                .and_then(|own| own.parse().ok());
            look.seconds = match own {
                Some(own) => seconds(own),
                None => match kind.parent().and_then(|own| own.attribute("spd")) {
                    Some("slow") => 1.,
                    Some("med") => 0.75,
                    _ => 0.5,
                },
            };
        }
        moves.transition = Some(Transition(look));
    }
}

/// The nearest one to those that come or go in a way that Folio does not have.
fn other_entrance(kind: u32) -> Effect {
    use Effect::*;
    match kind {
        7 | 28 | 34 | 41 | 51 => Fly,
        11 => Appear,
        25 | 35 | 43 | 49 => Spiral,
        29 | 30 | 37 | 52 | 54 => Float,
        38 | 39 | 40 | 50 | 55 | 58 => Stretch,
        48 => Bounce,
        _ => Fade,
    }
}

fn other_stress(kind: u32) -> Effect {
    use Effect::*;
    match kind {
        4 | 14 | 28 => Scale,
        10 => Flash,
        21..=23 => Darken,
        _ => Pulse,
    }
}

impl Move {
    /// The turns of the paragraphs that a thing has now, which can be a part of those there.
    fn turns_of(&self, thing: &Thing, lines: &[Line]) -> Option<Vec<Turn>> {
        let first = self.turns.iter().map(|(_, turn)| *turn).min()?;
        let whole = self.turns.iter().find(|(line, _)| line.is_none());
        if self.turns.iter().all(|(line, _)| line.is_none()) || lines.is_empty() {
            return Some(vec![whole.map_or(first, |(_, turn)| *turn)]);
        }
        // A line that somebody broke is several here.
        let written = lines.iter().flat_map(|line| {
            let breaks = line
                .words
                .iter()
                .map(|words| words.text.matches('\n').count());
            std::iter::repeat_n(line.paragraph, 1 + breaks.sum::<usize>())
        });
        let written: Vec<_> = written.collect();
        let turn = |line: &usize| {
            let mut turns = self.turns.iter();
            let own = turns.find(|(own, _)| *own == Some(*line));
            own.map(|(_, turn)| *turn)
        };
        let paragraphs = thing.paragraphs();
        if paragraphs.is_empty() {
            return Some(vec![first]);
        }
        let turns = paragraphs
            .iter()
            .map(|own| written.get(own.start).and_then(turn));
        let turns: Vec<_> = turns.collect();
        if turns.iter().all(Option::is_none) {
            return None;
        }
        match self.act {
            // What does not come is there from the start.
            Act::Enter => Some(turns.into_iter().map(Option::unwrap_or_default).collect()),
            _ => turns.into_iter().collect(),
        }
    }

    /// Whether nothing else happens between the first and the last click of these.
    fn is_alone(&self, turns: &[Turn], all: &[Self]) -> bool {
        let (Some(first), Some(last)) = (turns.first(), turns.last()) else {
            return false;
        };
        let others = all.iter().filter(|other| !std::ptr::eq(*other, self));
        let others = others.filter(|other| {
            (other.id, other.act) != (self.id, self.act) || other.look != self.look
        });
        let mut others = others.flat_map(|other| &other.turns);
        others.all(|(_, turn)| turn <= first || turn.click > last.click)
    }
}

/// Gives a thing what it does. Says whether all of it could be told.
pub fn write<'a>(
    thing: &mut Thing,
    lines: &[Line],
    own: impl Iterator<Item = &'a Move>,
    all: &[Move],
) -> bool {
    let mut is_whole = true;
    let mut motions: Vec<(Act, Vec<Motion>)> = Act::ALL.map(|act| (act, Vec::new())).into();
    for own in own {
        let Some(turns) = own.turns_of(thing, lines) else {
            is_whole = false;
            continue;
        };
        let first = turns[0];
        let is_same = turns.iter().all(|turn| *turn == first);
        let mut counted = turns.iter().zip(first.click..);
        let is_counted = turns.len() > 1
            && first.click > 0
            && counted.all(|(turn, click)| turn.after == 0 && turn.click == click)
            && own.is_alone(&turns, all);
        let motion = Motion {
            turns: match is_same || is_counted {
                true => vec![first],
                false => turns,
            },
            one_by_one: !is_same,
            look: own.look.clone(),
        };
        let of_act = motions.iter_mut().find(|(act, _)| *act == own.act);
        of_act.expect("all acts are there").1.push(motion);
    }
    for (act, motions) in motions {
        if !motions.is_empty() {
            let text = Motion::write_all(act, &motions);
            thing.attributes.set(act.name(), Some(&text));
        }
    }
    is_whole
}

/// The clicks are counted from one, also where there was one for nothing, and how all slides
/// follow each other is said once.
pub fn finish(deck: &mut Deck) {
    let count = deck.slides().count();
    for index in 0..count {
        let Some(slide) = deck.slide_mut(index) else {
            continue;
        };
        let entries = slide.entries();
        let starts = Slide::starts(&entries);
        let order: Vec<_> = entries.into_iter().zip(starts).collect();
        if !order.is_empty() {
            slide.set_entries(&order);
        }
    }
    let word = "transition";
    let all = deck.slides().map(|slide| slide.root.attributes.get(word));
    let all: Vec<_> = all.map(|own| own.map(str::to_owned)).collect();
    let is_same = count > 1 && all.iter().all(|own| *own == all[0]);
    let first = all.into_iter().next().flatten();
    let Some(first) = first.filter(|_| is_same) else {
        return;
    };
    for index in 0..count {
        if let Some(slide) = deck.slide_mut(index) {
            let root = slide.root.id;
            slide.set(root, word, None);
        }
    }
    deck.set_look(word, Some(&first));
}

/// A colour as it is said there.
pub fn color(node: Node, theme: &Theme) -> Option<[u8; 3]> {
    let value = node.attribute("val")?.to_owned();
    let share = |name: &str| {
        let own = child(node, name)?;
        Some(f64::from(number(own, "val")?) / 100_000.)
    };
    let is_plain = node.tag_name().name() == "srgbClr";
    super::rgb(
        &ColorValue {
            rgb: is_plain.then(|| value.clone()),
            theme_color: (!is_plain).then_some(value),
            luminance_modulation: share("lumMod"),
            luminance_offset: share("lumOff"),
            ..ColorValue::default()
        },
        theme,
    )
}
