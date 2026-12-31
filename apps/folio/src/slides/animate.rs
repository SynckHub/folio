//! What moves on a slide: the Animations panel, the menus of the effects, and trying them on
//! the slide itself. Everything in it is a word of the format.

use std::{rc::Rc, sync::Arc, time::Duration, time::Instant};

use fluent_bundle::FluentArgs;
use folio_format::TextColor;
use gpui_kit::{
    base::StepAction,
    component::{
        Selectable as _,
        input::{InputEvent, InputState, MaskPattern},
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};
use shell::{panels::tools, ribbon::dropdown};
use slide_format::{
    Id, Kind, Slide, Thing,
    motion::{
        Act, Amount, Effect, Entry, Motion, MotionLook, Play, Repeat, Start, Transition, Way,
    },
};

use super::{
    Slides, format,
    motion::Moment,
    player::{Plan, Scene, View, elements},
};
use crate::{
    chrome::{ButtonLabel, button, icon},
    commands::Command,
    document_view::DocumentView,
    l10n::{key, tr, tr_args},
    metrics,
    palette::{CommandFamily, Palette},
    ui_assets::regular,
};

#[derive(Clone, Copy, PartialEq)]
enum Number {
    /// How long the slide takes to come, and how long it stays.
    Crossing,
    Next,
    Seconds,
    Delay,
    Amount,
}

impl Number {
    const ALL: [Self; 5] = [
        Self::Crossing,
        Self::Next,
        Self::Seconds,
        Self::Delay,
        Self::Amount,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Crossing | Self::Seconds => key("motion-duration"),
            Self::Next => key("motion-next"),
            Self::Delay => key("motion-delay"),
            Self::Amount => key("motion-amount"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Crossing => "motion-crossing",
            Self::Next => "motion-next",
            Self::Seconds => "motion-seconds",
            Self::Delay => "motion-delay",
            Self::Amount => "motion-amount",
        }
    }
}

struct Field {
    input: Entity<InputState>,
    written: String,
}

/// An effect in the list: whose it is, of which kind, and which one of those.
type Which = (Id, Act, usize, Option<usize>);

impl AnimatePane {
    /// Somebody writes a number.
    pub fn is_written(&self, window: &Window, cx: &App) -> bool {
        let mut fields = self.fields.iter();
        fields.any(|field| field.input.focus_handle(cx).is_focused(window))
    }
}

pub(super) struct AnimatePane {
    chosen: Option<Which>,
    fields: Vec<Field>,
    _watched: Vec<Subscription>,
}

/// What is played on the slide while somebody works on it.
pub(super) struct Playing {
    slide: usize,
    plan: Arc<Plan>,
    scene: Rc<Scene>,
    /// The slide before, if the way from that one is played too.
    from: Option<(Rc<Scene>, Arc<Plan>)>,
    crossing: f32,
    since: Instant,
}

impl Playing {
    /// What is there now, or nothing when it is over.
    fn view(&self, now: Instant) -> Option<View> {
        let mut seconds = (now - self.since).as_secs_f32();
        if seconds < self.crossing {
            return Some(View::Crossing(self.from.clone(), seconds / self.crossing));
        }
        seconds -= self.crossing;
        for (click, plays) in self.plan.timeline.iter().enumerate() {
            let length = length(plays);
            if seconds < length {
                return Some(View::Slide(Moment::Click(click, seconds)));
            }
            seconds -= length;
        }
        None
    }

    fn length(&self) -> f32 {
        let clicks = self.plan.timeline.iter().map(|plays| length(plays));
        self.crossing + clicks.sum::<f32>()
    }
}

/// How long a click takes when all are played one after another.
fn length(plays: &[Play]) -> f32 {
    match plays.iter().map(Play::end).fold(0., f32::max) {
        0. if plays.is_empty() => 0.,
        end => end + 0.35,
    }
}

/// What of the slide is tried.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Trial {
    All,
    Crossing,
    One(Id, Act, usize),
}

pub(crate) fn act_name(act: Act) -> SharedString {
    tr(match act {
        Act::Enter => "motion-enter",
        Act::Emphasis => "motion-emphasis",
        Act::Move => "motion-move",
        Act::Exit => "motion-exit",
    })
}

pub(crate) fn effect_name(effect: Effect) -> SharedString {
    tr(&format!("motion-effect-{}", effect.name()))
}

fn way_name(way: Way, is_crossing: bool) -> SharedString {
    let name = match way {
        Way::Left | Way::Right | Way::Top | Way::Bottom => format!("motion-from-{}", way.name()),
        Way::TopLeft | Way::TopRight | Way::BottomLeft | Way::BottomRight => {
            format!("motion-from-{}", way.name())
        }
        Way::Black if is_crossing => "motion-through-black".into(),
        _ => format!("motion-way-{}", way.name()),
    };
    tr(&name)
}

fn color(act: Act, p: Palette) -> Hsla {
    let family = match act {
        Act::Enter => CommandFamily::Green,
        Act::Emphasis => CommandFamily::Orange,
        Act::Move => CommandFamily::Blue,
        Act::Exit => CommandFamily::Red,
    };
    family.color(p)
}

/// The paths that a menu has, in squares.
const PATHS: [(&str, &[(f32, f32)]); 6] = [
    (key("motion-path-right"), &[(4., 0.)]),
    (key("motion-path-left"), &[(-4., 0.)]),
    (key("motion-path-down"), &[(0., 3.)]),
    (key("motion-path-up"), &[(0., -3.)]),
    (key("motion-path-corner"), &[(3., 0.), (3., 2.)]),
    (
        key("motion-path-round"),
        &[(2., -1.), (4., 0.), (2., 1.), (0., 0.)],
    ),
];

fn number(value: f32) -> String {
    let rounded = (value * 100.).round() / 100.;
    format!("{rounded}")
}

/// The effects of an act, for the ribbon and the panel.
pub(crate) fn effect_menu(
    menu: PopupMenu,
    act: Act,
    current: Option<&MotionLook>,
    choose: impl Fn(MotionLook, &mut Window, &mut App) + Clone + 'static,
) -> PopupMenu {
    let menu = menu.scrollable(true).max_h(metrics::LONG_MENU_MAX_HEIGHT);
    let looks: Vec<(SharedString, MotionLook)> = match act {
        Act::Move => {
            let paths = PATHS.iter().map(|(name, path)| {
                let look = MotionLook {
                    path: path.to_vec(),
                    ..MotionLook::new(Effect::Path)
                };
                (tr(name), look)
            });
            paths.collect()
        }
        _ => {
            let looks = act.effects().iter().map(|effect| {
                let look = MotionLook {
                    color: effect.has_color().then(|| match effect {
                        Effect::Fill => "accent".into(),
                        _ => "red".into(),
                    }),
                    ..MotionLook::new(*effect)
                };
                (effect_name(*effect), look)
            });
            looks.collect()
        }
    };
    looks.into_iter().fold(menu, |menu, (name, look)| {
        let is_now = current.is_some_and(|now| now.effect == look.effect && now.path == look.path);
        let choose = choose.clone();
        let item = PopupMenuItem::new(name).checked(is_now);
        menu.item(item.on_click(move |_, window, cx| choose(look.clone(), window, cx)))
    })
}

/// The ways from one slide to the next.
pub(crate) fn transition_menu(
    menu: PopupMenu,
    current: Option<Effect>,
    choose: impl Fn(Option<Effect>, &mut Window, &mut App) + Clone + 'static,
) -> PopupMenu {
    let all = Effect::TRANSITIONS.into_iter().map(Some);
    let menu = menu.scrollable(true).max_h(metrics::LONG_MENU_MAX_HEIGHT);
    std::iter::once(None).chain(all).fold(menu, |menu, effect| {
        let name = effect.map_or_else(|| tr("motion-none"), effect_name);
        let choose = choose.clone();
        let item = PopupMenuItem::new(name).checked(effect == current);
        menu.item(item.on_click(move |_, window, cx| choose(effect, window, cx)))
    })
}

impl Slides {
    pub(super) fn crossing(&self) -> Option<Transition> {
        self.current()?.transition(self.deck.look())
    }

    /// The slide that somebody sees before the one on the screen.
    fn seen_before(&self) -> Option<usize> {
        let before = self.deck.slides().enumerate().take(self.slide);
        let before = before.filter(|(_, slide)| !slide.is_hidden());
        before.last().map(|(index, _)| index)
    }

    /// The effect that the panel is about: the one that was clicked, or the first one of what
    /// is chosen on the slide.
    fn chosen_effect(&self, entries: &[Entry]) -> Option<usize> {
        let pane = self.animate.as_ref()?;
        let is_chosen = |entry: &Entry| self.chosen.contains(&entry.id);
        let own = pane.chosen.and_then(|which| {
            entries
                .iter()
                .position(|entry| which_of(entry) == which && is_chosen(entry))
        });
        own.or_else(|| entries.iter().position(is_chosen))
    }

    /// The numbers of the clicks beside what moves.
    pub(super) fn render_turns(&self, p: Palette, cx: &App) -> Vec<AnyElement> {
        let Some(slide) = self
            .current()
            .filter(|_| self.shows_turns && self.playing.is_none())
        else {
            return Vec::new();
        };
        let Some(shown) = self.shown() else {
            return Vec::new();
        };
        let sheet = self.sheet(self.slide);
        let mut all: Vec<(Id, Vec<(Act, String)>)> = Vec::new();
        let entries = slide.entries();
        let clicks = slide.clicks(&entries);
        for (entry, clicks) in entries.iter().zip(clicks) {
            let text = clicks_text(clicks);
            let at = all.iter().position(|(id, _)| *id == entry.id);
            let at = at.unwrap_or_else(|| {
                all.push((entry.id, Vec::new()));
                all.len() - 1
            });
            let marks = &mut all[at].1;
            if !marks.contains(&(entry.act, text.clone())) {
                marks.push((entry.act, text));
            }
        }
        let tags = all.into_iter().filter_map(|(id, marks)| {
            let placed = shown.layout.get(id)?;
            let place = sheet.on_screen(placed.rect);
            let room = self.room.get();
            let marks = marks.into_iter().map(|(act, text)| {
                div()
                    .min_w(metrics::S16)
                    .px(metrics::S4)
                    .rounded(metrics::S4)
                    .bg(color(act, p))
                    .text_color(white())
                    .text_size(metrics::text_small(cx))
                    .flex()
                    .justify_center()
                    .child(text)
            });
            // They end before the thing, so that a wide one does not cover its words.
            let end = (place.left() - room.left() - metrics::S4).max(metrics::S16);
            let width = metrics::ORDER_MARKS_WIDTH;
            let tag = div()
                .absolute()
                .left(end - width)
                .top(place.top() - room.top())
                .w(width)
                .flex()
                .flex_col()
                .items_end()
                .gap(metrics::S2)
                .children(marks);
            Some(tag.into_any_element())
        });
        tags.collect()
    }

    /// What is played over the slide now.
    pub(super) fn render_playing(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let playing = self.playing.as_ref()?;
        if !self.in_view().contains(&playing.slide) {
            return None;
        }
        let view = playing.view(cx.background_executor().now())?;
        window.request_animation_frame();
        let layers = elements(&playing.scene, &playing.plan, &view, true, |bounds, _| {
            bounds
        });
        let place = self.sheet(playing.slide).place(self.paper());
        Some(place.bg(white()).children(layers).into_any_element())
    }
}

fn clicks_text((first, last): (usize, usize)) -> String {
    match last > first {
        true => format!("{first}–{last}"),
        false => first.to_string(),
    }
}

fn which_of(entry: &Entry) -> Which {
    (entry.id, entry.act, entry.index, entry.paragraph)
}

/// What a thing is called in the list.
fn thing_name(thing: &Thing) -> SharedString {
    if let Some(name) = thing.name() {
        return name.to_owned().into();
    }
    let text = thing.lines.join("\n");
    let says = folio_format::plain_texts(
        &[folio_format::parse(&text)],
        &folio_format::Fields::default(),
    );
    let says = says.concat();
    let says = says.trim().lines().next().unwrap_or_default().to_owned();
    if !says.is_empty() {
        return says.into();
    }
    match &thing.kind {
        Kind::Picture(_) => tr("motion-thing-picture"),
        Kind::Window(name) => name.clone().into(),
        Kind::Table => tr("motion-thing-table"),
        Kind::Line => tr("motion-thing-line"),
        _ => tr("motion-thing-shape"),
    }
}

impl DocumentView {
    /// The panel or the ribbon shows what moves, so the slide says it too.
    pub(crate) fn show_turns(&mut self, is_shown: bool, cx: &mut Context<Self>) {
        if let Some(slides) = &mut self.slides
            && slides.shows_turns != is_shown
        {
            slides.shows_turns = is_shown;
            cx.notify();
        }
    }

    pub(crate) fn slide_crossing(&self) -> Option<Effect> {
        let slides = self.slides.as_ref()?;
        slides.crossing().map(|transition| transition.0.effect)
    }

    /// Gives the slide a transition, or all of them the one that it has.
    pub(crate) fn set_crossing(
        &mut self,
        look: Option<MotionLook>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let all = slides.deck.look().and_then(|look| look.get("transition"));
        // Where all have one, a slide without any says so.
        let text = match &look {
            Some(look) => Some(Transition(look.clone()).to_string()),
            None => all.map(|_| "none".to_owned()),
        };
        let text = text.filter(|text| all != Some(text));
        let change = |slide: &mut Slide| {
            let root = slide.root.id;
            slide.set(root, "transition", text.as_deref())
        };
        self.change_slide(change, window, cx);
        if look.is_some() {
            self.play_slide(Trial::Crossing, window, cx);
        }
    }

    fn cross_everywhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &self.slides else {
            return;
        };
        let text = slides.crossing().map(|transition| transition.to_string());
        let change = |deck: &mut slide_format::Deck| {
            let count = deck.slides().count();
            for index in 0..count {
                if let Some(slide) = deck.slide_mut(index) {
                    let root = slide.root.id;
                    slide.set(root, "transition", None);
                }
            }
            deck.set_look("transition", text.as_deref());
            true
        };
        self.change_deck(false, change, window, cx);
    }

    /// Gives what is chosen an effect. What comes or goes does it in one way only.
    pub(crate) fn animate(
        &mut self,
        act: Act,
        look: MotionLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        self.animate_pane(window, cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let ids: Vec<_> = slides.chosen_things().map(|thing| thing.id).collect();
        let Some(slide) = slides.current() else {
            return;
        };
        let Some(first) = ids.first().copied() else {
            return;
        };
        let entries = slide.entries();
        let mut order: Vec<_> = entries
            .iter()
            .cloned()
            .zip(Slide::starts(&entries))
            .collect();
        let mut start = Start::Click;
        for id in &ids {
            let own = |entry: &Entry| (entry.id, entry.act) == (*id, act);
            let is_only = matches!(act, Act::Enter | Act::Exit);
            if is_only && order.iter().any(|(entry, _)| own(entry)) {
                for (entry, _) in order.iter_mut().filter(|(entry, _)| own(entry)) {
                    entry.motion.look = look.clone();
                }
                continue;
            }
            let index = entries
                .iter()
                .filter(|entry| own(entry))
                .map(|entry| entry.index + 1);
            let index = index.max().unwrap_or(0);
            let entry = Entry {
                id: *id,
                act,
                index,
                paragraph: None,
                turn: Default::default(),
                motion: Motion {
                    turns: vec![Default::default()],
                    one_by_one: false,
                    look: look.clone(),
                },
            };
            order.push((entry, start));
            // Those that are chosen together move together.
            start = Start::With;
        }
        let index = order
            .iter()
            .filter(|(entry, _)| (entry.id, entry.act) == (first, act));
        let index = index.map(|(entry, _)| entry.index).max().unwrap_or(0);
        if let Some(pane) = &mut slides.animate {
            pane.chosen = Some((first, act, index, None));
        }
        self.change_slide(|slide| slide.set_entries(&order), window, cx);
        self.play_slide(Trial::One(first, act, index), window, cx);
    }

    /// Changes the list of what happens, by the place of the chosen one in it.
    fn change_order(
        &mut self,
        change: impl FnOnce(&mut Vec<(Entry, Start)>, usize) -> usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let Some(entries) = slides.current().map(Slide::entries) else {
            return;
        };
        let Some(at) = slides.chosen_effect(&entries) else {
            return;
        };
        let starts = Slide::starts(&entries);
        let mut order: Vec<_> = entries.into_iter().zip(starts).collect();
        let now = change(&mut order, at);
        let chosen = order.get(now).map(|(entry, _)| which_of(entry));
        if let Some(pane) = &mut slides.animate {
            pane.chosen = chosen;
        }
        self.change_slide(|slide| slide.set_entries(&order), window, cx);
        cx.notify();
    }

    /// Changes how the chosen effect looks, with all its paragraphs.
    fn change_effect(
        &mut self,
        is_tried: bool,
        change: impl Fn(&mut Motion),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut which = None;
        let change = |order: &mut Vec<(Entry, Start)>, at: usize| {
            let (id, act, index, _) = which_of(&order[at].0);
            which = Some(Trial::One(id, act, index));
            for (entry, _) in order.iter_mut() {
                if (entry.id, entry.act, entry.index) == (id, act, index) {
                    change(&mut entry.motion);
                }
            }
            at
        };
        self.change_order(change, window, cx);
        if let Some(which) = which.filter(|_| is_tried) {
            self.play_slide(which, window, cx);
        }
    }

    fn remove_effect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let change = |order: &mut Vec<(Entry, Start)>, at: usize| {
            let (id, act, index, _) = which_of(&order[at].0);
            let start = order[at].1;
            order.retain(|(entry, _)| (entry.id, entry.act, entry.index) != (id, act, index));
            // What came with it takes its place.
            if start == Start::Click
                && let Some((_, next)) = order.get_mut(at)
                && *next != Start::Click
            {
                *next = Start::Click;
            }
            at.min(order.len().saturating_sub(1))
        };
        self.change_order(change, window, cx);
    }

    fn move_effect(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let change = |order: &mut Vec<(Entry, Start)>, at: usize| {
            let to = at.saturating_add_signed(by).min(order.len() - 1);
            // The first one of a click stays the first one of a click.
            let starts = [order[at].1, order[to].1];
            order.swap(at, to);
            (order[at].1, order[to].1) = (starts[0], starts[1]);
            to
        };
        self.change_order(change, window, cx);
    }

    /// Plays the slide where it is, all of it or only a part.
    pub(crate) fn play_slide(&mut self, trial: Trial, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_playing(cx);
        let (assets, _) = self.assets(cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let (deck, index) = (&slides.deck, slides.slide);
        let is_crossed = matches!(trial, Trial::All | Trial::Crossing);
        let before = slides.seen_before().filter(|_| is_crossed);
        let Ok(mut plan) = Plan::new(deck, index, before, &assets) else {
            return;
        };
        match trial {
            Trial::All => {}
            Trial::Crossing => plan.timeline = Vec::new(),
            Trial::One(id, act, at) => {
                let entry = |entry: &Entry| (entry.id, entry.act, entry.index) == (id, act, at);
                let Some(slide) = slides.current() else {
                    return;
                };
                let mut own: Vec<_> = slide.entries().into_iter().filter(entry).collect();
                own.truncate(1);
                let own = own.into_iter().map(|mut entry| {
                    entry.index = 0;
                    entry.paragraph = None;
                    if entry.motion.look.repeat == Repeat::Always {
                        entry.motion.look.repeat = Repeat::Times(1);
                    }
                    (entry, Start::Click)
                });
                let mut only = slide.clone();
                only.set_entries(&own.collect::<Vec<_>>());
                plan.timeline = only.timeline();
            }
        }
        let crossing = plan.transition.as_ref().filter(|_| is_crossed);
        let crossing = crossing.map_or(0., |transition| transition.0.seconds);
        let plan = Arc::new(plan);
        let from = before.filter(|_| crossing > 0.);
        let from = from.and_then(|before| Plan::new(deck, before, None, &assets).ok());
        let from = from.map(Arc::new);
        let scale = slides.zoom() * window.scale_factor();
        let (own, other) = (plan.clone(), from.clone());
        let drawn = cx.background_spawn(async move {
            let scene = own.draw(scale).ok()?;
            let from = other.and_then(|from| from.draw(scale).ok());
            Some((scene, from))
        });
        let task = cx.spawn(async move |view, cx| {
            let Some((scene, before)) = drawn.await else {
                return;
            };
            let length = view.update(cx, |view, cx| {
                let slides = view.slides.as_mut()?;
                let playing = Playing {
                    slide: index,
                    plan,
                    scene: Rc::new(scene),
                    from: before.map(Rc::new).zip(from),
                    crossing,
                    since: cx.background_executor().now(),
                };
                let length = playing.length();
                slides.playing = Some(playing);
                cx.notify();
                Some(length)
            });
            if let Ok(Some(length)) = length {
                let wait = Duration::from_secs_f32(length);
                cx.background_executor().timer(wait).await;
                let _ = view.update(cx, |view, cx| view.stop_playing(cx));
            }
        });
        if let Some(slides) = &mut self.slides {
            slides.play = Some(task);
        }
    }

    pub(super) fn stop_playing(&mut self, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        if let Some(playing) = slides.playing.take() {
            playing.scene.free(cx);
            if let Some((scene, _)) = playing.from {
                scene.free(cx);
            }
            cx.notify();
        }
    }

    fn animate_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .slides
            .as_ref()
            .is_none_or(|slides| slides.animate.is_some())
        {
            return;
        }
        let mut watched = Vec::new();
        let fields = Number::ALL.map(|number| {
            let input = cx.new(|cx| InputState::new(window, cx).mask_pattern(MaskPattern::None));
            watched.push(cx.subscribe_in(
                &input,
                window,
                move |view, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        view.write_motion(number, None, window, cx);
                    }
                },
            ));
            Field {
                input,
                written: String::new(),
            }
        });
        if let Some(slides) = &mut self.slides {
            slides.animate = Some(AnimatePane {
                chosen: None,
                fields: fields.into(),
                _watched: watched,
            });
        }
    }

    /// Takes a number of the panel, as it was written or one step from it.
    fn write_motion(
        &mut self,
        number: Number,
        step: Option<StepAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slides) = &self.slides else {
            return;
        };
        let Some(pane) = &slides.animate else {
            return;
        };
        let at = Number::ALL.iter().position(|other| *other == number);
        let field = &pane.fields[at.expect("one of them")];
        let text = field.input.read(cx).value().trim().to_owned();
        if step.is_none() && text == field.written {
            return;
        }
        let bare = text.trim_end_matches(|at: char| at.is_alphabetic() || at == '%' || at == '°');
        let read: Option<f32> = bare.trim().replace(',', ".").parse().ok();
        let read = read.filter(|value: &f32| value.is_finite());
        let current = slides.current().map(Slide::entries).unwrap_or_default();
        let effect = slides.chosen_effect(&current);
        let effect = effect.map(|at| current[at].motion.look.effect);
        let by = match (number, effect.and_then(Effect::amount)) {
            (Number::Amount, Some((Amount::Count, _))) => 1.,
            (Number::Amount, Some((Amount::Percent, _))) => 10.,
            (Number::Amount, Some((Amount::Degrees, _))) => 45.,
            (Number::Next, _) => 1.,
            _ => 0.25,
        };
        let value = match step {
            Some(StepAction::Increment) => Some(read.unwrap_or(0.) + by),
            Some(StepAction::Decrement) => Some(read.unwrap_or(0.) - by),
            None => read,
        };
        let seconds = value.map(|value| (value.clamp(0., 600.) * 100.).round() / 100.);
        match number {
            Number::Next => {
                let text = seconds.filter(|seconds| *seconds > 0.);
                let text = text.map(|seconds| format!("{seconds}s"));
                let change = |slide: &mut Slide| {
                    let root = slide.root.id;
                    slide.set(root, "next", text.as_deref())
                };
                self.change_slide(change, window, cx);
            }
            Number::Crossing => {
                if let (Some(mut transition), Some(seconds)) = (slides.crossing(), seconds) {
                    transition.0.seconds = seconds;
                    self.set_crossing(Some(transition.0), window, cx);
                }
            }
            Number::Seconds => {
                if let Some(seconds) = seconds {
                    let change = |motion: &mut Motion| motion.look.seconds = seconds;
                    self.change_effect(true, change, window, cx);
                }
            }
            Number::Delay => {
                let change = |motion: &mut Motion| motion.look.delay = seconds.unwrap_or(0.);
                self.change_effect(false, change, window, cx);
            }
            Number::Amount => {
                let value = value.map(|value| match effect.and_then(Effect::amount) {
                    Some((Amount::Count, _)) => value.round().clamp(1., 8.),
                    Some((Amount::Percent, _)) => value.round().clamp(0., 1000.),
                    _ => value.round().clamp(-3600., 3600.),
                });
                let change = |motion: &mut Motion| motion.look.amount = value;
                self.change_effect(true, change, window, cx);
            }
        }
        // What cannot be read goes back to what it was.
        if let Some(pane) = self
            .slides
            .as_mut()
            .and_then(|slides| slides.animate.as_mut())
        {
            pane.fields[at.expect("one of them")].written = "\0".into();
        }
        cx.notify();
    }

    /// Writes into the fields what is there now.
    fn read_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.animate_pane(window, cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let slide = slides.current();
        let entries = slide.map(Slide::entries).unwrap_or_default();
        let chosen = slides.chosen_effect(&entries).map(|at| &entries[at].motion);
        let seconds = |value: f32| format!("{} s", number(value));
        let texts = Number::ALL.map(|field| {
            let look = chosen.map(|motion| &motion.look);
            let text = match field {
                Number::Crossing => slides.crossing().map(|look| seconds(look.0.seconds)),
                Number::Next => slide.and_then(Slide::next).map(seconds),
                Number::Seconds => look.map(|look| seconds(look.seconds)),
                Number::Delay => look.map(|look| seconds(look.delay)),
                Number::Amount => look.and_then(|look| {
                    let sign = match look.effect.amount()?.0 {
                        Amount::Count => "",
                        Amount::Percent => " %",
                        Amount::Degrees => "°",
                    };
                    Some(format!("{}{sign}", number(look.amount())))
                }),
            };
            text.unwrap_or_default()
        });
        let pane = slides.animate.as_mut().expect("it is there now");
        for (field, text) in pane.fields.iter_mut().zip(texts) {
            if field.written != text {
                field.written.clone_from(&text);
                let write = |input: &mut InputState, cx: &mut Context<InputState>| {
                    input.set_value(text, window, cx);
                };
                field.input.update(cx, write);
            }
        }
    }

    pub(crate) fn animations_panel(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.lay_out(cx);
        self.read_motion(window, cx);
        let slides = self.slides.as_ref().expect("slides");
        let entries = slides.current().map(Slide::entries).unwrap_or_default();
        let form = Form {
            slides,
            pane: slides.animate.as_ref().expect("it is there now"),
            at: slides.chosen_effect(&entries),
            entries,
            p,
        };
        let mut sections = vec![form.crossing(cx), form.list(cx)];
        if let Some(at) = form.at {
            sections.push(form.effect(&form.entries[at], cx));
        }
        format::scrolled(tools::panel().children(sections), cx)
    }
}

type Cx<'a> = Context<'a, DocumentView>;

struct Form<'a> {
    slides: &'a Slides,
    pane: &'a AnimatePane,
    entries: Vec<Entry>,
    at: Option<usize>,
    p: Palette,
}

impl Form<'_> {
    fn number(&self, number: Number, cx: &Cx<'_>) -> Div {
        let at = Number::ALL.iter().position(|other| *other == number);
        let field = &self.pane.fields[at.expect("one of them")];
        let label = tr(number.label());
        let view = cx.entity();
        let control = tools::number(&field.input, label.clone(), self.p, cx, |_, _| None).on_step(
            move |step, window, cx| {
                view.update(cx, |view, cx| {
                    view.write_motion(number, Some(step), window, cx);
                });
            },
        );
        let control = div().id(number.id()).test_support().child(control);
        tools::field(label, control, self.p, cx)
    }

    /// A field that opens a list.
    fn list_of(
        &self,
        id: &'static str,
        now: SharedString,
        cx: &Cx<'_>,
        build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> AnyElement {
        let p = self.p;
        let control = button(id, p, cx)
            .w_full()
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .accessibility_label(now.clone())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(Pixels::ZERO)
                            .truncate()
                            .text_size(metrics::text(cx))
                            .text_left()
                            .child(now),
                    )
                    .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted)),
            );
        dropdown(control, id, Anchor::TopLeft, cx, build)
    }

    fn pair(a: Div, b: Div) -> Div {
        div()
            .flex()
            .gap(metrics::S8)
            .child(a.flex_1().min_w(Pixels::ZERO))
            .child(b.flex_1().min_w(Pixels::ZERO))
    }

    fn ways(
        &self,
        id: &'static str,
        look: &MotionLook,
        act: Option<Act>,
        cx: &Cx<'_>,
        set: impl Fn(&mut DocumentView, Option<Way>, &mut Window, &mut Cx<'_>) + Clone + 'static,
    ) -> Option<Div> {
        let ways = look.effect.ways(act);
        if ways.is_empty() {
            return None;
        }
        let now = look.way(act);
        let is_crossing = act.is_none();
        // Fading has a usual way without a name.
        let plain = is_crossing && matches!(look.effect, Effect::Fade | Effect::Cut);
        let name = move |way: Option<Way>| {
            way.map_or_else(|| tr("motion-way-usual"), |way| way_name(way, is_crossing))
        };
        let view = cx.entity();
        let list = self.list_of(id, name(now), cx, move |menu, _, _| {
            let usual = plain.then_some(None).into_iter();
            let first = ways[0];
            usual
                .chain(ways.iter().copied().map(Some))
                .fold(menu, |menu, way| {
                    let (view, set) = (view.clone(), set.clone());
                    let item = PopupMenuItem::new(name(way)).checked(way == now);
                    // The usual one needs no word.
                    let written = way.filter(|way| plain || *way != first);
                    menu.item(item.on_click(move |_, window, cx| {
                        view.update(cx, |view, cx| set(view, written, window, cx));
                    }))
                })
        });
        Some(tools::field(tr("motion-way"), list, self.p, cx))
    }

    /// How the slide comes, and how long it stays.
    fn crossing(&self, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let transition = self.slides.crossing();
        let effect = transition.as_ref().map(|transition| transition.0.effect);
        let name = effect.map_or_else(|| tr("motion-none"), effect_name);
        let view = cx.entity();
        let list = self.list_of("motion-panel-transition", name, cx, move |menu, _, _| {
            let view = view.clone();
            transition_menu(menu, effect, move |effect, window, cx| {
                let look = effect.map(MotionLook::new);
                view.update(cx, |view, cx| view.set_crossing(look, window, cx));
            })
        });
        let mut section = tools::section(tr("motion-transition"), p, cx).child(list);
        if let Some(Transition(look)) = &transition {
            let own = look.clone();
            let ways = self.ways(
                "motion-crossing-way",
                look,
                None,
                cx,
                move |view, way, window, cx| {
                    let look = MotionLook { way, ..own.clone() };
                    view.set_crossing(Some(look), window, cx);
                },
            );
            section = section.children(ways);
        }
        let next = self.number(Number::Next, cx);
        section = match transition {
            Some(_) => section.child(Self::pair(self.number(Number::Crossing, cx), next)),
            None => section.child(next),
        };
        let everywhere = tools::action("motion-everywhere", tr("motion-everywhere"), p, cx);
        section.child(everywhere.on_click(cx.listener(|view, _, window, cx| {
            view.cross_everywhere(window, cx);
        })))
    }

    /// All that happens on the slide, in its order.
    fn list(&self, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let can = self.slides.chosen_things().next().is_some();
        let view = cx.entity();
        let mut section = tools::section(tr("slides-animations"), p, cx);
        if can {
            let add = self.list_of(
                "motion-panel-add",
                tr("motion-add"),
                cx,
                move |menu, window, cx| {
                    Act::ALL.into_iter().fold(menu, |menu, act| {
                        let view = view.clone();
                        menu.submenu(act_name(act), window, cx, move |menu, _, _| {
                            let view = view.clone();
                            effect_menu(menu, act, None, move |look, window, cx| {
                                view.update(cx, |view, cx| view.animate(act, look, window, cx));
                            })
                        })
                    })
                },
            );
            section = section.child(add);
        } else {
            section = section.child(div().text_color(p.muted).child(tr("motion-choose")));
        }
        let starts = Slide::starts(&self.entries);
        let Some(slide) = self.slides.current() else {
            return section;
        };
        let clicks = slide.clicks(&self.entries);
        let rows = self.entries.iter().zip(starts).zip(clicks).enumerate();
        let rows = rows.filter_map(|(index, ((entry, start), clicks))| {
            let thing = slide.thing(entry.id)?;
            let is_chosen = self.at == Some(index);
            let which = which_of(entry);
            let turn = match start {
                Start::Click => clicks_text(clicks),
                Start::With | Start::After => String::new(),
            };
            let name = match entry.paragraph {
                Some(at) => {
                    let mut args = FluentArgs::new();
                    args.set("name", thing_name(thing).to_string());
                    args.set("number", at + 1);
                    tr_args("motion-paragraph", &args)
                }
                None => thing_name(thing),
            };
            let effect = match entry.motion.look.effect {
                Effect::Path => act_name(Act::Move),
                effect => effect_name(effect),
            };
            let hint: SharedString =
                format!("{} · {}", act_name(entry.act), start_name(start)).into();
            let row = button(("motion-row", index), p, cx)
                .w_full()
                .accessibility_label(name.clone())
                .tooltip(hint)
                .selected(is_chosen)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .items_center()
                        .gap(metrics::S8)
                        .text_size(metrics::text(cx))
                        .child(
                            div()
                                .w(metrics::S24)
                                .flex_none()
                                .text_color(p.muted)
                                .child(turn),
                        )
                        .child(
                            div()
                                .size(metrics::S8)
                                .flex_none()
                                .rounded(metrics::S4)
                                .bg(color(entry.act, p)),
                        )
                        .child(div().flex_1().min_w(Pixels::ZERO).truncate().child(name))
                        .child(div().flex_none().text_color(p.muted).child(effect)),
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(slides) = &mut view.slides {
                        slides.choose([which.0]);
                        if let Some(pane) = &mut slides.animate {
                            pane.chosen = Some(which);
                        }
                    }
                    cx.notify();
                }));
            Some(row)
        });
        section = section.child(div().flex().flex_col().children(rows));
        if self.entries.is_empty() {
            return section;
        }
        let tool =
            |id: &'static str, glyph, run: fn(&mut DocumentView, &mut Window, &mut Cx<'_>)| {
                button(id, p, cx)
                    .icon(icon(glyph, metrics::ICON, p.ink))
                    .accessibility_label(tr(id))
                    .tooltip(tr(id))
                    .on_click(cx.listener(move |view, _, window, cx| run(view, window, cx)))
            };
        let play = button("motion-play", p, cx)
            .icon(icon(regular::PLAY, metrics::ICON, p.ink))
            .label_text(Command::PlaySlide.label(), cx)
            .on_click(cx.listener(|view, _, window, cx| {
                view.play_slide(Trial::All, window, cx);
            }));
        let mut tools = div()
            .flex()
            .items_center()
            .child(play)
            .child(div().flex_1());
        if self.at.is_some() {
            tools = tools
                .child(tool(
                    key("motion-earlier"),
                    regular::ARROW_UP,
                    |view, window, cx| {
                        view.move_effect(-1, window, cx);
                    },
                ))
                .child(tool(
                    key("motion-later"),
                    regular::ARROW_DOWN,
                    |view, window, cx| {
                        view.move_effect(1, window, cx);
                    },
                ))
                .child(tool(
                    key("motion-remove"),
                    regular::DELETE,
                    |view, window, cx| {
                        view.remove_effect(window, cx);
                    },
                ));
        }
        section.child(tools)
    }

    /// What the chosen effect does.
    fn effect(&self, entry: &Entry, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let (act, look) = (entry.act, entry.motion.look.clone());
        let name = match PATHS.iter().find(|(_, path)| **path == *look.path) {
            _ if act != Act::Move => effect_name(look.effect),
            Some((name, _)) => tr(name),
            None => tr("motion-path-own"),
        };
        let view = cx.entity();
        let now = look.clone();
        let list = self.list_of("motion-effect", name, cx, move |menu, _, _| {
            let (view, old) = (view.clone(), now.clone());
            effect_menu(menu, act, Some(&now), move |new, window, cx| {
                let look = MotionLook {
                    delay: old.delay,
                    repeat: old.repeat,
                    ..new
                };
                view.update(cx, |view, cx| {
                    let change = |motion: &mut Motion| motion.look = look.clone();
                    view.change_effect(true, change, window, cx);
                });
            })
        });
        let mut section = tools::section(act_name(act), p, cx).child(list);
        let ways = self.ways(
            "motion-way",
            &look,
            Some(act),
            cx,
            |view, way, window, cx| {
                view.change_effect(true, |motion| motion.look.way = way, window, cx);
            },
        );
        section = section.children(ways);
        if look.effect.amount().is_some() {
            section = section.child(self.number(Number::Amount, cx));
        }
        if let Some(own) = &look.color {
            section = section.child(self.colors(own, cx));
        }
        let start = Slide::starts(&self.entries);
        let start = self.at.and_then(|at| start.get(at).copied());
        let start = start.unwrap_or(Start::Click);
        let view = cx.entity();
        let starts = self.list_of("motion-start", start_name(start), cx, move |menu, _, _| {
            [Start::Click, Start::With, Start::After]
                .into_iter()
                .fold(menu, |menu, choice| {
                    let view = view.clone();
                    let item = PopupMenuItem::new(start_name(choice)).checked(choice == start);
                    menu.item(item.on_click(move |_, window, cx| {
                        view.update(cx, |view, cx| {
                            let change = |order: &mut Vec<(Entry, Start)>, at: usize| {
                                order[at].1 = choice;
                                at
                            };
                            view.change_order(change, window, cx);
                        });
                    }))
                })
        });
        section = section
            .child(tools::field(tr("motion-start"), starts, p, cx))
            .child(Self::pair(
                self.number(Number::Seconds, cx),
                self.number(Number::Delay, cx),
            ));
        let repeat = look.repeat;
        let view = cx.entity();
        let repeats = self.list_of(
            "motion-repeat",
            repeat_name(repeat),
            cx,
            move |menu, _, _| {
                let times = [1, 2, 3, 5, 10].map(Repeat::Times);
                times
                    .into_iter()
                    .chain([Repeat::Always])
                    .fold(menu, |menu, choice| {
                        let view = view.clone();
                        let item =
                            PopupMenuItem::new(repeat_name(choice)).checked(choice == repeat);
                        menu.item(item.on_click(move |_, window, cx| {
                            view.update(cx, |view, cx| {
                                let change = |motion: &mut Motion| motion.look.repeat = choice;
                                view.change_effect(false, change, window, cx);
                            });
                        }))
                    })
            },
        );
        section = section.child(tools::field(tr("motion-repeat"), repeats, p, cx));
        let thing = self
            .slides
            .current()
            .and_then(|slide| slide.thing(entry.id));
        if thing.is_some_and(|thing| thing.paragraphs().len() > 1) {
            let one_by_one = entry.motion.one_by_one;
            let choices = [
                ("motion-together", key("motion-together"), false),
                ("motion-one-by-one", key("motion-one-by-one"), true),
            ];
            let buttons = choices.map(|(id, name, choice)| {
                button(id, p, cx)
                    .h(metrics::control_small(cx))
                    .label_text(tr(name), cx)
                    .selected(one_by_one == choice)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.set_one_by_one(choice, window, cx);
                    }))
            });
            let segments = tools::segments(p, buttons);
            section = section.child(tools::field(tr("motion-paragraphs"), segments, p, cx));
        }
        section
    }

    fn colors(&self, now: &str, cx: &Cx<'_>) -> Div {
        let p = self.p;
        let accent = folio_print::accent(self.slides.deck.look());
        let names = [
            ("accent", key("slides-color-accent")),
            ("red", key("color-red")),
            ("orange", key("color-orange")),
            ("yellow", key("slides-color-yellow")),
            ("green", key("color-green")),
            ("blue", key("color-blue")),
            ("purple", key("color-purple")),
            ("grey", key("color-grey")),
            ("black", key("slides-color-black")),
            ("white", key("slides-color-white")),
        ];
        let swatches = names.into_iter().filter_map(|(name, label)| {
            let color = TextColor::read(name)?.with(accent);
            let label = tr(label);
            let id = SharedString::from(format!("motion-color-{name}"));
            let swatch = tools::swatch(id, label, format::ink(color), now == name, p, cx);
            Some(swatch.on_click(cx.listener(move |view, _, window, cx| {
                let change = |motion: &mut Motion| motion.look.color = Some(name.into());
                view.change_effect(true, change, window, cx);
            })))
        });
        let swatches = tools::segments(p, swatches.collect::<Vec<_>>()).flex_wrap();
        tools::field(tr("motion-color"), swatches, p, cx)
    }
}

impl DocumentView {
    /// The paragraphs of the chosen thing come together, or each after the one before it.
    fn set_one_by_one(&mut self, is_on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut trial = None;
        let change = |order: &mut Vec<(Entry, Start)>, at: usize| {
            let (id, act, index, _) = which_of(&order[at].0);
            trial = Some(Trial::One(id, act, index));
            let own = |entry: &Entry| (entry.id, entry.act, entry.index) == (id, act, index);
            let first = order.iter().position(|(entry, _)| own(entry)).unwrap_or(at);
            let (mut entry, start) = order[first].clone();
            order.retain(|(entry, _)| !own(entry));
            entry.paragraph = None;
            entry.motion.turns.truncate(1);
            entry.motion.one_by_one = is_on;
            order.insert(first, (entry, start));
            first
        };
        self.change_order(change, window, cx);
        if let Some(trial) = trial {
            self.play_slide(trial, window, cx);
        }
    }
}

fn start_name(start: Start) -> SharedString {
    tr(match start {
        Start::Click => "motion-start-click",
        Start::With => "motion-start-with",
        Start::After => "motion-start-after",
    })
}

fn repeat_name(repeat: Repeat) -> SharedString {
    match repeat {
        Repeat::Times(1) => tr("motion-repeat-once"),
        Repeat::Times(times) => {
            let mut args = FluentArgs::new();
            args.set("times", times);
            tr_args("motion-repeat-times", &args)
        }
        Repeat::Always => tr("motion-repeat-always"),
    }
}
