//! How things come, move and go while somebody presents: `enter="2 fly left"`, and how one slide
//! follows another: `transition="push left"`.

use std::fmt;

use folio_format::TextColor;

use crate::{Attributes, Id, Slide, Thing};

/// When something happens: with the second click, `2`, or on its own when all of that is over,
/// `2.1`. What has the number zero comes with the slide.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Turn {
    pub click: u16,
    pub after: u16,
}

impl Turn {
    fn read(text: &str) -> Option<Self> {
        let (click, after) = text.split_once('.').unwrap_or((text, "0"));
        let number = |text: &str| {
            let is_number = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
            text.parse().ok().filter(|_| is_number)
        };
        Some(Self {
            click: number(click)?,
            after: number(after)?,
        })
    }
}

impl fmt::Display for Turn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.click)?;
        match self.after {
            0 => Ok(()),
            after => write!(f, ".{after}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Act {
    Enter,
    Emphasis,
    Exit,
    Move,
}

impl Act {
    pub const ALL: [Self; 4] = [Self::Enter, Self::Emphasis, Self::Move, Self::Exit];

    pub fn name(self) -> &'static str {
        match self {
            Self::Enter => "enter",
            Self::Emphasis => "emphasis",
            Self::Exit => "exit",
            Self::Move => "move",
        }
    }

    pub fn effects(self) -> &'static [Effect] {
        use Effect::*;
        match self {
            Self::Enter | Self::Exit => &[
                Appear,
                Fade,
                Fly,
                Float,
                Wipe,
                Split,
                Zoom,
                Grow,
                Bounce,
                Swivel,
                Spiral,
                Flip,
                Stretch,
                Circle,
                Box,
                Diamond,
                Plus,
                Wheel,
                Wedge,
                Bars,
                Blinds,
                Checkerboard,
                Strips,
                Dissolve,
                Peek,
            ],
            Self::Emphasis => &[
                Pulse,
                Scale,
                Spin,
                Teeter,
                Flash,
                Wave,
                Transparent,
                Darken,
                Lighten,
                Desaturate,
                Fill,
                Color,
            ],
            Self::Move => &[Path],
        }
    }
}

macro_rules! effects {
    ($($effect:ident => $name:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum Effect { $($effect),* }

        impl Effect {
            const NAMED: &[(Self, &str)] = &[$((Self::$effect, $name)),*];
        }
    };
}

effects! {
    Appear => "appear",
    Fade => "fade",
    Fly => "fly",
    Float => "float",
    Wipe => "wipe",
    Split => "split",
    Zoom => "zoom",
    Grow => "grow-turn",
    Bounce => "bounce",
    Swivel => "swivel",
    Spiral => "spiral",
    Flip => "flip",
    Stretch => "stretch",
    Circle => "circle",
    Box => "box",
    Diamond => "diamond",
    Plus => "plus",
    Wheel => "wheel",
    Wedge => "wedge",
    Bars => "bars",
    Blinds => "blinds",
    Checkerboard => "checkerboard",
    Strips => "strips",
    Dissolve => "dissolve",
    Peek => "peek",
    Pulse => "pulse",
    Scale => "grow",
    Spin => "spin",
    Teeter => "teeter",
    Flash => "flash",
    Wave => "wave",
    Transparent => "transparent",
    Darken => "darken",
    Lighten => "lighten",
    Desaturate => "desaturate",
    Fill => "fill",
    Color => "color",
    Path => "path",
    Cut => "cut",
    Push => "push",
    Cover => "cover",
    Uncover => "uncover",
    Clock => "clock",
    Cube => "cube",
    Doors => "doors",
    Morph => "morph",
}

/// From where something comes, or along which side it opens.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Way {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Horizontal,
    Vertical,
    In,
    Out,
    HorizontalOut,
    VerticalOut,
    /// Over a black screen.
    Black,
}

impl Way {
    const NAMED: [(Self, &'static str); 15] = [
        (Self::Left, "left"),
        (Self::Right, "right"),
        (Self::Top, "top"),
        (Self::Bottom, "bottom"),
        (Self::TopLeft, "top-left"),
        (Self::TopRight, "top-right"),
        (Self::BottomLeft, "bottom-left"),
        (Self::BottomRight, "bottom-right"),
        (Self::Horizontal, "horizontal"),
        (Self::Vertical, "vertical"),
        (Self::In, "in"),
        (Self::Out, "out"),
        (Self::HorizontalOut, "horizontal-out"),
        (Self::VerticalOut, "vertical-out"),
        (Self::Black, "black"),
    ];

    pub fn name(self) -> &'static str {
        named(&Self::NAMED, self)
    }

    /// Which side of a slide it is, from the middle: to the right and down.
    pub fn side(self) -> (f32, f32) {
        match self {
            Self::Left => (-1., 0.),
            Self::Right => (1., 0.),
            Self::Top => (0., -1.),
            Self::Bottom => (0., 1.),
            Self::TopLeft => (-1., -1.),
            Self::TopRight => (1., -1.),
            Self::BottomLeft => (-1., 1.),
            Self::BottomRight => (1., 1.),
            _ => (0., 0.),
        }
    }
}

fn named<T: PartialEq + Copy>(all: &[(T, &'static str)], one: T) -> &'static str {
    let found = all.iter().find(|(own, _)| *own == one);
    found.map_or("", |(_, name)| name)
}

const SIDES: &[Way] = &[Way::Right, Way::Left, Way::Top, Way::Bottom];
const AROUND: &[Way] = &[
    Way::Bottom,
    Way::Left,
    Way::Right,
    Way::Top,
    Way::BottomLeft,
    Way::BottomRight,
    Way::TopLeft,
    Way::TopRight,
];
const CORNERS: &[Way] = &[
    Way::BottomLeft,
    Way::BottomRight,
    Way::TopLeft,
    Way::TopRight,
];
const ALONG: &[Way] = &[Way::Horizontal, Way::Vertical];

impl Effect {
    pub fn name(self) -> &'static str {
        named(Self::NAMED, self)
    }

    /// The effects of one slide after another.
    pub const TRANSITIONS: [Self; 20] = [
        Self::Morph,
        Self::Fade,
        Self::Push,
        Self::Wipe,
        Self::Split,
        Self::Cover,
        Self::Uncover,
        Self::Cube,
        Self::Doors,
        Self::Zoom,
        Self::Clock,
        Self::Circle,
        Self::Box,
        Self::Diamond,
        Self::Plus,
        Self::Bars,
        Self::Blinds,
        Self::Checkerboard,
        Self::Dissolve,
        Self::Cut,
    ];

    /// The ways that it knows. The first one is what it does when nothing is said.
    pub fn ways(self, act: Option<Act>) -> &'static [Way] {
        use Effect::*;
        match self {
            Fly => AROUND,
            Peek | Stretch => &[Way::Bottom, Way::Left, Way::Right, Way::Top],
            Wipe if act.is_some() => &[Way::Bottom, Way::Left, Way::Right, Way::Top],
            Wipe | Push => SIDES,
            Cover | Uncover => &[
                Way::Right,
                Way::Left,
                Way::Top,
                Way::Bottom,
                Way::TopLeft,
                Way::TopRight,
                Way::BottomLeft,
                Way::BottomRight,
            ],
            Float => &[Way::Bottom, Way::Top],
            Split => &[
                Way::Vertical,
                Way::VerticalOut,
                Way::Horizontal,
                Way::HorizontalOut,
            ],
            Doors => &[Way::Vertical, Way::Horizontal],
            Bars | Blinds | Checkerboard => ALONG,
            Strips => CORNERS,
            Circle | Box | Diamond | Plus if act.is_some() => &[Way::In, Way::Out],
            Zoom => &[Way::In, Way::Out],
            Cube => &[Way::Right, Way::Left, Way::Top, Way::Bottom],
            Fade | Cut if act.is_none() => &[Way::Black],
            _ => &[],
        }
    }

    /// Whether it does something else when nothing is said than any of its ways.
    fn has_plain_way(self, act: Option<Act>) -> bool {
        act.is_none() && matches!(self, Self::Fade | Self::Cut)
    }

    /// What its number means, and the usual one.
    pub fn amount(self) -> Option<(Amount, f32)> {
        Some(match self {
            Self::Wheel => (Amount::Count, 1.),
            Self::Scale => (Amount::Percent, 150.),
            Self::Transparent => (Amount::Percent, 50.),
            Self::Spin => (Amount::Degrees, 360.),
            _ => return None,
        })
    }

    /// How many seconds it takes when nothing is said.
    pub fn seconds(self) -> f32 {
        use Effect::*;
        match self {
            Appear | Cut => 0.,
            Float | Grow | Swivel | Teeter | Spiral | Flip | Transparent | Clock | Doors => 1.,
            Cube => 1.2,
            Bounce | Wheel | Circle | Box | Diamond | Plus | Scale | Spin | Path | Fill | Color
            | Morph => 2.,
            Fade | Push => 0.7,
            _ => 0.5,
        }
    }

    pub fn has_color(self) -> bool {
        matches!(self, Self::Fill | Self::Color)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Amount {
    Count,
    Percent,
    Degrees,
}

/// How often it happens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Repeat {
    Times(u16),
    /// Until the next slide.
    Always,
}

/// One effect of a thing.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    /// One, or one for each paragraph.
    pub turns: Vec<Turn>,
    /// Each paragraph comes after the one before it, and not all of them together.
    pub one_by_one: bool,
    pub look: MotionLook,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotionLook {
    pub effect: Effect,
    pub way: Option<Way>,
    pub amount: Option<f32>,
    pub color: Option<String>,
    /// Where it goes, in squares from its place.
    pub path: Vec<(f32, f32)>,
    pub seconds: f32,
    /// How long it waits, in seconds.
    pub delay: f32,
    pub repeat: Repeat,
}

impl MotionLook {
    pub fn new(effect: Effect) -> Self {
        Self {
            effect,
            way: None,
            amount: None,
            color: None,
            path: Vec::new(),
            seconds: effect.seconds(),
            delay: 0.,
            repeat: Repeat::Times(1),
        }
    }

    /// The way that it takes, also when nothing is said.
    pub fn way(&self, act: Option<Act>) -> Option<Way> {
        if self.effect.has_plain_way(act) {
            return self.way;
        }
        self.way.or(self.effect.ways(act).first().copied())
    }

    pub fn amount(&self) -> f32 {
        self.amount
            .or(self.effect.amount().map(|(_, usual)| usual))
            .unwrap_or_default()
    }

    /// Reads one word of it.
    fn read_word(&mut self, word: &str, act: Option<Act>) -> Result<(), String> {
        let number = |text: &str| -> Option<f32> {
            text.parse().ok().filter(|number: &f32| number.is_finite())
        };
        let seconds = |text: &str| {
            let number = number(text.strip_suffix('s')?)?;
            (0. ..=600.).contains(&number).then_some(number)
        };
        if let Some(delay) = word.strip_prefix('+') {
            self.delay = seconds(delay).ok_or_else(|| {
                format!("`{word}` is how long it waits: write seconds, such as `+0.5s`")
            })?;
            return Ok(());
        }
        if let Some(own) = seconds(word) {
            self.seconds = own;
            return Ok(());
        }
        if act.is_some() {
            if word == "loop" {
                self.repeat = Repeat::Always;
                return Ok(());
            }
            let times = word.strip_prefix('x').and_then(|times| times.parse().ok());
            if let Some(times) = times.filter(|times| (1..=99).contains(times)) {
                self.repeat = Repeat::Times(times);
                return Ok(());
            }
        }
        let name = self.effect.name();
        if self.effect.has_color() && TextColor::read(word).is_some() {
            self.color = Some(word.to_owned());
            return Ok(());
        }
        let bare = word.strip_suffix('%').unwrap_or(word);
        if let Some((kind, _)) = self.effect.amount()
            && let Some(value) = number(bare)
            && (kind == Amount::Percent) == (bare.len() < word.len())
        {
            let is_right = match kind {
                Amount::Count => (1. ..=8.).contains(&value) && value.fract() == 0.,
                Amount::Percent => (0. ..=1000.).contains(&value),
                Amount::Degrees => value.abs() <= 36_000.,
            };
            if is_right {
                self.amount = Some(value);
                return Ok(());
            }
        }
        let ways = self.effect.ways(act);
        let way = Way::NAMED.iter().find(|(_, own)| *own == word);
        if let Some((way, _)) = way.filter(|(way, _)| ways.contains(way)) {
            self.way = Some(*way);
            return Ok(());
        }
        let mut can: Vec<String> = ways.iter().map(|way| format!("`{}`", way.name())).collect();
        if let Some((kind, usual)) = self.effect.amount() {
            let sign = if kind == Amount::Percent { "%" } else { "" };
            can.push(format!("a number such as `{usual}{sign}`"));
        }
        if self.effect.has_color() {
            can.push("a colour".into());
        }
        can.push("seconds, `0.5s`".into());
        Err(format!(
            "`{word}` means nothing for `{name}`, which can have {}",
            can.join(", ")
        ))
    }

    fn write(&self, words: &mut Vec<String>) {
        words.push(self.effect.name().into());
        words.extend(self.way.map(|way| way.name().into()));
        if let Some((kind, _)) = self.effect.amount() {
            let sign = if kind == Amount::Percent { "%" } else { "" };
            words.extend(self.amount.map(|amount| format!("{amount}{sign}")));
        }
        words.extend(self.color.clone());
        self.write_time(words);
    }

    fn write_time(&self, words: &mut Vec<String>) {
        if self.seconds != self.effect.seconds() {
            words.push(format!("{}s", self.seconds));
        }
        if self.delay != 0. {
            words.push(format!("+{}s", self.delay));
        }
        match self.repeat {
            Repeat::Times(1) => {}
            Repeat::Times(times) => words.push(format!("x{times}")),
            Repeat::Always => words.push("loop".into()),
        }
    }
}

const ONE_BY_ONE: &str = "one-by-one";

impl Motion {
    /// Several are written with `;` between them.
    pub fn read_all(act: Act, text: &str) -> Result<Vec<Self>, String> {
        text.split(';').map(|text| Self::read(act, text)).collect()
    }

    fn read(act: Act, text: &str) -> Result<Self, String> {
        let example = match act {
            Act::Enter | Act::Exit => "1 fade",
            Act::Emphasis => "1 pulse",
            Act::Move => "1 4,0",
        };
        let mut words = text.split_whitespace();
        let turns = words.next().unwrap_or_default().split(',').map(Turn::read);
        let turns: Option<Vec<_>> = turns.collect();
        let turns = turns.ok_or_else(|| {
            format!(
                "`{}` starts with when it happens, which is the number of the click: `{example}`",
                act.name()
            )
        })?;
        let mut look = match act {
            Act::Move => MotionLook::new(Effect::Path),
            _ => {
                let word = words.next().unwrap_or_default();
                let effects = act.effects().iter();
                let mut effects = effects.filter(|effect| effect.name() == word);
                let effect = effects.next().ok_or_else(|| {
                    let names = act.effects().iter().map(|effect| effect.name());
                    let names = names.collect::<Vec<_>>().join(", ");
                    format!("`{}` is one of these: {names}", act.name())
                })?;
                MotionLook::new(*effect)
            }
        };
        let mut one_by_one = turns.len() > 1;
        for word in words {
            let point = word.split_once(',').and_then(|(x, y)| {
                let (x, y): (f32, f32) = (x.parse().ok()?, y.parse().ok()?);
                (x.abs() <= 100. && y.abs() <= 100.).then_some((x, y))
            });
            match point {
                Some(point) if act == Act::Move => look.path.push(point),
                _ if word == ONE_BY_ONE => one_by_one = true,
                _ => look.read_word(word, Some(act))?,
            }
        }
        if act == Act::Move && look.path.is_empty() {
            return Err(
                "`move` says where it goes, in squares from its place: `1 4,0` goes four to the right"
                    .into(),
            );
        }
        if look.effect.has_color() && look.color.is_none() {
            let name = look.effect.name();
            return Err(format!("`{name}` needs a colour: `1 {name} accent`"));
        }
        Ok(Self {
            turns,
            one_by_one,
            look,
        })
    }

    pub fn write_all(act: Act, all: &[Self]) -> String {
        let all = all.iter().map(|motion| motion.write(act));
        all.collect::<Vec<_>>().join("; ")
    }

    fn write(&self, act: Act) -> String {
        let turns = self.turns.iter().map(Turn::to_string);
        let mut words = vec![turns.collect::<Vec<_>>().join(",")];
        if act == Act::Move {
            words.extend(self.look.path.iter().map(|(x, y)| format!("{x},{y}")));
            self.look.write_time(&mut words);
        } else {
            self.look.write(&mut words);
        }
        if self.one_by_one && self.turns.len() == 1 {
            words.push(ONE_BY_ONE.into());
        }
        words.join(" ")
    }
}

/// How a slide follows the one before it.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition(pub MotionLook);

impl Transition {
    /// `none` is no transition where the presentation has one.
    pub fn read(text: &str) -> Result<Option<Self>, String> {
        let mut words = text.split_whitespace();
        let word = words.next().unwrap_or_default();
        if word == "none" && words.next().is_none() {
            return Ok(None);
        }
        let mut effects = Effect::TRANSITIONS.iter();
        let effect = effects.find(|effect| effect.name() == word);
        let effect = effect.ok_or_else(|| {
            let names = Effect::TRANSITIONS.iter().map(|effect| effect.name());
            let names = names.collect::<Vec<_>>().join(", ");
            format!("`transition` is one of these: {names}, none")
        })?;
        let mut look = MotionLook::new(*effect);
        for word in words {
            if word.starts_with('+') {
                return Err(
                    "a transition does not wait: `next=5s` on the slide before it does".into(),
                );
            }
            look.read_word(word, None)?;
        }
        Ok(Some(Self(look)))
    }
}

impl fmt::Display for Transition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut words = Vec::new();
        self.0.write(&mut words);
        f.write_str(&words.join(" "))
    }
}

/// After how many seconds the next slide comes by itself.
pub(crate) fn next(text: &str) -> Option<f32> {
    let seconds: f32 = text.strip_suffix('s')?.parse().ok()?;
    (0. ..=86_400.).contains(&seconds).then_some(seconds)
}

impl Thing {
    /// What it does while somebody presents. What cannot be read does nothing.
    pub fn motions(&self) -> Vec<(Act, Vec<Motion>)> {
        let all = Act::ALL.into_iter().filter_map(|act| {
            let text = self.attributes.get(act.name())?;
            Some((act, Motion::read_all(act, text).ok()?))
        });
        all.collect()
    }

    pub fn has_motion(&self) -> bool {
        !self.motions().is_empty()
    }

    /// The lines of each paragraph, with those that stand under it. Only a text has some.
    pub fn paragraphs(&self) -> Vec<std::ops::Range<usize>> {
        let mut all: Vec<std::ops::Range<usize>> = Vec::new();
        if !self.kind.is_text() {
            return all;
        }
        for (index, line) in self.lines.iter().enumerate() {
            let is_new = !line.trim().is_empty() && !line.starts_with(char::is_whitespace);
            match all.last_mut() {
                Some(last) if !is_new => last.end = index + 1,
                None if line.trim().is_empty() => {}
                _ => all.push(index..index + 1),
            }
        }
        all
    }
}

/// One effect of one thing while the slide is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Play {
    pub id: Id,
    /// Which one of its paragraphs, if not all of it.
    pub paragraph: Option<usize>,
    pub act: Act,
    pub look: MotionLook,
    /// The seconds from the click until it starts.
    pub start: f32,
}

impl Play {
    /// When it is over. What never ends counts once.
    pub fn end(&self) -> f32 {
        let times = match self.look.repeat {
            Repeat::Times(times) => f32::from(times),
            Repeat::Always => 1.,
        };
        self.start + self.look.seconds * times
    }
}

/// One effect in the order in which they happen, and where it is written.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: Id,
    pub act: Act,
    /// Which of those that the thing has of this act.
    pub index: usize,
    /// The paragraph, if each has a turn of its own.
    pub paragraph: Option<usize>,
    pub turn: Turn,
    pub motion: Motion,
}

/// When an entry starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Start {
    Click,
    /// With the one before it.
    With,
    /// When all before it are over.
    After,
}

impl Slide {
    /// What happens on the slide, in its order.
    pub fn entries(&self) -> Vec<Entry> {
        let mut all = Vec::new();
        for thing in self.root.painted() {
            for (act, motions) in thing.motions() {
                for (index, motion) in motions.into_iter().enumerate() {
                    let is_list = motion.turns.len() > 1;
                    let turns = motion.turns.iter().copied().enumerate();
                    all.extend(turns.map(|(at, turn)| Entry {
                        id: thing.id,
                        act,
                        index,
                        paragraph: is_list.then_some(at),
                        turn,
                        motion: motion.clone(),
                    }));
                }
            }
        }
        // Those that go come before those that come in their place.
        all.sort_by_key(|entry| entry.turn);
        all
    }

    /// When each entry starts, as somebody would say it.
    pub fn starts(entries: &[Entry]) -> Vec<Start> {
        let mut before = Turn::default();
        let starts = entries.iter().map(|entry| {
            let start = match entry.turn {
                turn if turn.click != before.click => Start::Click,
                turn if turn.after != before.after => Start::After,
                _ => Start::With,
            };
            before = entry.turn;
            start
        });
        starts.collect()
    }

    /// The first and the last click of each entry, as somebody counts them who presents. What
    /// comes one by one takes a click for each paragraph, and what follows counts on from there.
    pub fn clicks(&self, entries: &[Entry]) -> Vec<(usize, usize)> {
        let (mut before, mut first, mut more) = (0, 0, 0);
        let clicks = entries.iter().map(|entry| {
            let Turn { click, after } = entry.turn;
            if click != before {
                (before, first, more) = (click, first + more + 1, 0);
            }
            if click == 0 || after > 0 {
                return (first + more, first + more);
            }
            let is_list = entry.motion.one_by_one && entry.paragraph.is_none();
            let thing = self.thing(entry.id).filter(|_| is_list);
            let own = thing.map_or(0, |thing| thing.paragraphs().len().saturating_sub(1));
            more = more.max(own);
            (first, first + own)
        });
        clicks.collect()
    }

    /// Writes the entries in this order, with their turns counted anew.
    pub fn set_entries(&mut self, entries: &[(Entry, Start)]) -> bool {
        let mut turn = Turn::default();
        let mut written: Vec<(Id, Act, Vec<(usize, Motion)>)> = Vec::new();
        for (entry, start) in entries {
            match start {
                Start::Click => {
                    turn = Turn {
                        click: turn.click + 1,
                        after: 0,
                    };
                }
                Start::After => turn.after += 1,
                Start::With => {}
            }
            let at = written
                .iter()
                .position(|(id, act, _)| (*id, *act) == (entry.id, entry.act));
            let at = at.unwrap_or_else(|| {
                written.push((entry.id, entry.act, Vec::new()));
                written.len() - 1
            });
            let own = &mut written[at].2;
            let place = own.iter().position(|(index, _)| *index == entry.index);
            let place = place.unwrap_or_else(|| {
                own.push((entry.index, entry.motion.clone()));
                own.len() - 1
            });
            let motion = &mut own[place].1;
            match entry.paragraph {
                Some(paragraph) if paragraph < motion.turns.len() => {
                    motion.turns[paragraph] = turn;
                }
                _ => motion.turns = vec![turn],
            }
        }
        let things = self.root.all().into_iter();
        let ids: Vec<_> = things.map(|thing| thing.id).collect();
        let mut has_changed = false;
        for id in ids {
            for act in Act::ALL {
                let own = written
                    .iter()
                    .find(|(own, other, _)| (*own, *other) == (id, act));
                match own {
                    Some((_, _, motions)) => {
                        let mut motions = motions.clone();
                        motions.sort_by_key(|(index, _)| *index);
                        let motions: Vec<_> =
                            motions.into_iter().map(|(_, motion)| motion).collect();
                        let text = Motion::write_all(act, &motions);
                        has_changed |= self.set(id, act.name(), Some(&text));
                    }
                    None if self.thing(id).is_some_and(|thing| {
                        let text = thing.attributes.get(act.name());
                        text.is_some_and(|text| Motion::read_all(act, text).is_ok())
                    }) =>
                    {
                        has_changed |= self.set(id, act.name(), None);
                    }
                    None => {}
                }
            }
        }
        has_changed
    }

    /// Everything that happens: first with the slide, and then with each click.
    pub fn timeline(&self) -> Vec<Vec<Play>> {
        // Paragraphs that come one by one have a click each, and what follows waits for them.
        let mut turns: Vec<((Turn, usize), Play)> = Vec::new();
        for entry in self.entries() {
            let play = |paragraph| Play {
                id: entry.id,
                paragraph,
                act: entry.act,
                look: entry.motion.look.clone(),
                start: 0.,
            };
            let count = self
                .thing(entry.id)
                .map_or(0, |thing| thing.paragraphs().len());
            match entry.paragraph {
                Some(at) if at + 1 == entry.motion.turns.len() => {
                    // Those that have no turn come with the last one that has.
                    let rest = at..count.max(at + 1);
                    turns.extend(rest.map(|at| ((entry.turn, 0), play(Some(at)))));
                }
                Some(at) => turns.push(((entry.turn, 0), play(Some(at)))),
                None if entry.motion.one_by_one && count > 1 => {
                    let own = (0..count).map(|at| ((entry.turn, at), play(Some(at))));
                    turns.extend(own);
                }
                None => turns.push(((entry.turn, 0), play(None))),
            }
        }
        turns.sort_by_key(|(at, _)| *at);
        let mut clicks: Vec<Vec<Play>> = vec![Vec::new()];
        let mut before = (Turn::default(), 0);
        let mut from = 0.;
        for (at, mut play) in turns {
            let (turn, place) = at;
            let is_click = turn.click != before.0.click
                || place != before.1 && turn.after == 0 && turn.click > 0;
            // What follows paragraphs with a click each waits for the last of them.
            if is_click {
                clicks.push(Vec::new());
                from = 0.;
            } else if at != before {
                let plays = clicks.last().into_iter().flatten();
                from = plays.map(Play::end).fold(from, f32::max);
            }
            before = at;
            play.start = from + play.look.delay;
            clicks.last_mut().expect("one at least").push(play);
        }
        clicks
    }

    /// How it follows the one before, with what the presentation says of all of them.
    pub fn transition(&self, look: Option<&Attributes>) -> Option<Transition> {
        let own = self.root.attributes.get("transition");
        let text = own.or(look.and_then(|look| look.get("transition")))?;
        Transition::read(text).ok().flatten()
    }

    /// After how many seconds the next one comes by itself.
    pub fn next(&self) -> Option<f32> {
        next(self.root.attributes.get("next")?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Deck;

    fn slide(text: &str) -> Slide {
        Deck::parse(text).slides().next().unwrap().clone()
    }

    #[test]
    fn effects_are_written_as_they_are_read() {
        for (act, text) in [
            (Act::Enter, "1 fade"),
            (Act::Enter, "2.1 fly top-left 0.4s +0.2s"),
            (Act::Enter, "2,4,5.1 wipe left"),
            (Act::Exit, "3 wheel 4 one-by-one"),
            (Act::Emphasis, "1 pulse loop; 2 spin -90 x3; 3 fill accent"),
            (Act::Move, "1 4,0 4,2.5 1s"),
        ] {
            let read = Motion::read_all(act, text).unwrap();
            assert_eq!(Motion::write_all(act, &read), text);
        }
        for (act, text) in [
            (Act::Enter, "fade"),
            (Act::Enter, "1 fade left"),
            (Act::Enter, "1 pulse"),
            (Act::Emphasis, "1 fill"),
            (Act::Emphasis, "1 grow 150"),
            (Act::Move, "1 1s"),
            (Act::Enter, "1.x fade"),
        ] {
            assert!(Motion::read_all(act, text).is_err(), "{text}");
        }
        for text in ["push left 0.4s", "fade black", "morph"] {
            let read = Transition::read(text).unwrap().unwrap();
            assert_eq!(read.to_string(), text);
        }
        assert_eq!(Transition::read("none"), Ok(None));
        assert!(Transition::read("fade left").is_err());
    }

    #[test]
    fn what_comes_one_by_one_moves_what_follows() {
        let slide = slide(
            "::: slide\n[text] {enter=\"1 fade 0.5s one-by-one\"}\n  - One\n    - Under it\n  - Two\n\
             [number] {enter=\"1.1 fly 1s +0.5s\"}\n  4\n[text] {enter=\"2 appear\" exit=\"0 fade\"}\n  Last\n:::\n",
        );
        let shape: Vec<Vec<_>> = slide
            .timeline()
            .iter()
            .map(|plays| {
                let plays = plays.iter();
                plays
                    .map(|play| (play.look.effect.name(), play.paragraph, play.start))
                    .collect()
            })
            .collect();
        assert_eq!(
            shape,
            [
                vec![("fade", None, 0.)],
                vec![("fade", Some(0), 0.)],
                vec![("fade", Some(1), 0.), ("fly", None, 1.)],
                vec![("appear", None, 0.)],
            ]
        );
        // What goes with the slide, the list, the number after it and the last.
        let clicks = slide.clicks(&slide.entries());
        assert_eq!(clicks, [(0, 0), (1, 2), (2, 2), (3, 3)]);
    }

    #[test]
    fn a_new_order_counts_the_turns_anew() {
        let mut slide = slide(
            "::: slide\n[text] {enter=\"1 fade\"}\n  A\n[text] {fill=accent enter=\"3,5 fly\"}\n  B\n  C\n:::\n",
        );
        let entries = slide.entries();
        let starts = Slide::starts(&entries);
        assert_eq!(starts, [Start::Click, Start::Click, Start::Click]);
        let order = [
            (entries[1].clone(), Start::Click),
            (entries[0].clone(), Start::With),
            (entries[2].clone(), Start::After),
        ];
        assert!(slide.set_entries(&order));
        let said = |index: usize| {
            let thing = &slide.root.things[index];
            thing.attributes.get("enter").unwrap().to_owned()
        };
        assert_eq!((said(0), said(1)), ("1 fade".into(), "1,1.1 fly".into()));
        // Without entries nothing is left of them.
        assert!(slide.set_entries(&[]));
        assert!(!slide.root.all().iter().any(|thing| thing.has_motion()));
        assert_eq!(slide.root.things[1].attributes.get("fill"), Some("accent"));
    }
}
