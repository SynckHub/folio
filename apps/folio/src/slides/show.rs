//! Presenting: the slides on the whole screen, and with a second screen what comes next and
//! what to say on the first.

use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    chrome::{button, icon},
    document_view::DocumentView,
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    ui_assets::regular,
};
use fluent_bundle::FluentArgs;
use folio_format::Fields;
use gpui_kit::{
    component::{ActiveTheme, button::Button, tooltip::Tooltip},
    prelude::*,
    *,
};
use slide_format::{Deck, motion::Play};

use super::{
    motion::{Moment, is_moving},
    player::{Plan, Scene, View, elements},
};

/// How long the tools stay after the mouse moved.
const TOOLS: Duration = Duration::from_secs(3);
const SECOND: Duration = Duration::from_secs(1);
/// The sizes of what to say.
const SIZES: [f32; 7] = [14., 16., 20., 24., 28., 34., 42.];

struct Sheet {
    /// Which slide of the presentation it is, and the number that others see.
    index: usize,
    number: Option<usize>,
    plan: Arc<Plan>,
    notes: SharedString,
}

/// What all windows of it show.
pub(crate) struct Show {
    view: WeakEntity<DocumentView>,
    main: AnyWindowHandle,
    sheets: Vec<Sheet>,
    /// Width by height.
    form: f32,
    width: f32,
    /// After the last one comes a black screen.
    at: usize,
    /// How many clicks the slide had, and when the last one was. It starts when there are
    /// pictures to show.
    click: usize,
    since: Option<Instant>,
    /// What was already over then, in seconds.
    skipped: f32,
    /// The slide before it, while it goes and this one comes.
    from: Option<usize>,
    /// The screen has only a colour, so that all look at the one who speaks.
    cover: Option<Hsla>,
    /// The number that somebody is writing, to go to that slide.
    digits: String,
    start: Instant,
    /// While somebody practises: when the slide came, and how long each one was there.
    practice: Option<(Instant, HashMap<usize, Duration>)>,
    scenes: HashMap<(usize, u32), Option<Rc<Scene>>>,
    /// The next slide comes by itself.
    timer: Option<Task<()>>,
    windows: Vec<AnyWindowHandle>,
    awake: Option<ActivityGuard>,
}

/// One window took the other part, so the other window takes the one that it had.
struct Swapped {
    by: EntityId,
    is_for_speaker: bool,
}

impl EventEmitter<Swapped> for Show {}

impl DocumentView {
    /// Presents from the slide on the screen, or from the first.
    pub(crate) fn present(
        &mut self,
        (from_start, practises): (bool, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let (assets, _) = self.assets(cx);
        let none = Fields::default();
        let Some(slides) = &mut self.slides else {
            return;
        };
        if slides
            .show
            .as_ref()
            .is_some_and(|show| show.upgrade().is_some())
        {
            return;
        }
        let deck = &slides.deck;
        let current = if from_start { 0 } else { slides.slide };
        let fields = assets.fields.as_deref().unwrap_or(&none);
        let shown = deck.slides().enumerate().filter(|(index, slide)| {
            // Somebody who starts at a hidden one wants to show it.
            !slide.is_hidden() || !from_start && *index == current
        });
        let mut before = None;
        let sheets: Vec<_> = shown
            .filter_map(|(index, slide)| {
                let plan = Plan::new(deck, index, before, &assets).ok()?;
                before = Some(index);
                let notes = folio_format::parse(&slide.notes());
                let notes = folio_format::plain_texts(&[notes], fields).concat();
                Some(Sheet {
                    index,
                    number: deck.number(index),
                    plan: Arc::new(plan),
                    notes: notes.trim().to_owned().into(),
                })
            })
            .collect();
        if sheets.is_empty() {
            return;
        }
        let (width, height) = slides.size();
        let view = cx.weak_entity();
        let show = cx.new(|cx| {
            let awake = cx.prevent_idle_sleep("Presenting");
            cx.spawn(async move |show: WeakEntity<Show>, cx| {
                let guard = awake.await.ok();
                let _ = show.update(cx, |show, _| show.awake = guard);
            })
            .detach();
            let mut show = Show {
                view,
                main: window.window_handle(),
                at: sheets
                    .iter()
                    .position(|sheet| sheet.index >= current)
                    .unwrap_or(0),
                sheets,
                form: width / height,
                width,
                cover: None,
                digits: String::new(),
                start: Instant::now(),
                practice: practises.then(|| (Instant::now(), HashMap::new())),
                click: 0,
                since: None,
                skipped: 0.,
                from: None,
                scenes: HashMap::new(),
                timer: None,
                windows: Vec::new(),
                awake: None,
            };
            show.arrive(cx);
            show
        });
        slides.show = Some(show.downgrade());
        let own = window.display(cx);
        let own_id = own.as_ref().map(|display| display.id());
        let other = cx
            .displays()
            .into_iter()
            .find(|display| Some(display.id()) != own_id);
        match (other, own) {
            (Some(other), Some(own)) => {
                open(&show, Some(other), false, cx);
                open(&show, Some(own), true, cx);
            }
            // The clock is on the screen of the one who speaks.
            (_, own) => open(&show, own, practises, cx),
        }
    }
}

impl DocumentView {
    /// After practising: the slides can go on by themselves after the times that they took.
    fn ask_to_keep_times(
        &mut self,
        times: HashMap<usize, Duration>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.may_write() {
            return;
        }
        let mut args = FluentArgs::new();
        args.set("time", clock(times.values().sum()));
        let answer = window.prompt(
            PromptLevel::Info,
            &tr_args("rehearse-title", &args),
            Some(&tr("rehearse-detail")),
            &[
                PromptButton::ok(tr("rehearse-keep")),
                PromptButton::cancel(tr("rehearse-discard")),
            ],
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if answer.await.ok() == Some(0) {
                let _ = view.update_in(cx, |view, window, cx| view.keep_times(&times, window, cx));
            }
        })
        .detach();
    }

    pub(crate) fn keep_times(
        &mut self,
        times: &HashMap<usize, Duration>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = |deck: &mut Deck| {
            let mut is_done = false;
            let look = deck.look().cloned();
            for (index, time) in times {
                let slide = deck.slides().nth(*index);
                let crossing = slide.and_then(|slide| slide.transition(look.as_ref()));
                let crossing = crossing.map_or(0., |look| look.0.seconds);
                let Some(slide) = deck.slide_mut(*index) else {
                    continue;
                };
                // The time to come in is not part of it.
                let seconds = (time.as_secs_f32() - crossing).round().max(1.);
                let root = slide.root.id;
                is_done |= slide.set(root, "next", Some(&format!("{seconds}s")));
            }
            is_done
        };
        self.change_deck(false, change, window, cx);
    }
}

/// `2:05`, or `1:02:05`.
fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    match hours {
        0 => format!("{minutes}:{:02}", seconds % 60),
        _ => format!("{hours}:{minutes:02}:{:02}", seconds % 60),
    }
}

/// Opens a window of it that fills a screen.
fn open(
    show: &Entity<Show>,
    display: Option<std::rc::Rc<dyn PlatformDisplay>>,
    is_for_speaker: bool,
    cx: &mut App,
) {
    let bounds = display.as_ref().map(|display| display.bounds());
    let is_mac = cfg!(target_os = "macos");
    let options = WindowOptions {
        window_bounds: bounds.map(|bounds| match is_mac {
            true => WindowBounds::Windowed(bounds),
            false => WindowBounds::Fullscreen(bounds),
        }),
        display_id: display.map(|display| display.id()),
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let show = show.clone();
    let shared = show.clone();
    let opened = gpui_kit::open_window(options, cx, move |window, cx| {
        if is_mac {
            // It covers the menu bar at once, without going to a space of its own.
            window.toggle_simple_fullscreen();
        }
        cx.new(|cx| ShowWindow::new(show, is_for_speaker, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Ok((window, _)) = opened.await {
            shared.update(cx, |show, _| show.windows.push(window));
        }
    })
    .detach();
}

fn now(cx: &App) -> Instant {
    cx.background_executor().now()
}

impl Show {
    /// Adds how long the slide was there since it came.
    fn note_time(&mut self) {
        if let Some((came, times)) = &mut self.practice {
            let now = Instant::now();
            if let Some(sheet) = self.sheets.get(self.at) {
                *times.entry(sheet.index).or_default() += now - *came;
            }
            *came = now;
        }
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        self.note_time();
        self.cover = None;
        self.digits.clear();
        self.at = at.min(self.sheets.len());
        (self.click, self.since, self.skipped, self.from) = (0, None, 0., None);
        self.arrive(cx);
        cx.notify();
    }

    /// Waits for the next slide where it comes by itself.
    fn arrive(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        let Some(plan) = self.plan(self.at) else {
            return;
        };
        let Some(next) = plan.next.filter(|_| self.practice.is_none()) else {
            return;
        };
        let crossing = plan.transition.as_ref().map_or(0., |look| look.0.seconds);
        let own = plan.timeline.first().into_iter().flatten();
        let own = own.map(Play::end).fold(0., f32::max);
        let wait = Duration::from_secs_f32(crossing + own.max(next));
        self.timer = Some(cx.spawn(async move |show, cx| {
            cx.background_executor().timer(wait).await;
            let _ = show.update(cx, |show, cx| {
                if show.cover.is_none() && show.at < show.sheets.len() {
                    show.follow(cx);
                }
            });
        }));
    }

    fn plan(&self, at: usize) -> Option<&Arc<Plan>> {
        Some(&self.sheets.get(at)?.plan)
    }

    /// The next slide, in the way that it comes.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let from = self.at;
        self.go(from + 1, cx);
        let plan = self.plan(self.at);
        self.from = plan
            .is_some_and(|plan| plan.transition.is_some())
            .then_some(from);
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        if self.cover.is_none() && self.at == self.sheets.len() {
            self.end(cx);
            return;
        }
        if self.cover.take().is_some() {
        } else if matches!(self.stand(cx), Stand::Crossing(_)) {
            // It is there at once, and what comes by itself starts.
            (self.from, self.since) = (None, Some(now(cx)));
        } else if self
            .plan(self.at)
            .is_some_and(|plan| self.click + 1 < plan.timeline.len())
        {
            // The slide before it is gone, and does not go once more.
            self.from = None;
            (self.click, self.since, self.skipped) = (self.click + 1, Some(now(cx)), 0.);
        } else {
            self.follow(cx);
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if self.cover.take().is_some() {
            cx.notify();
            return;
        }
        let click = match self.click.checked_sub(1) {
            Some(click) if self.at < self.sheets.len() => click,
            _ if self.at == 0 => return,
            _ => {
                self.go(self.at - 1, cx);
                self.plan(self.at).map_or(0, |plan| plan.timeline.len() - 1)
            }
        };
        self.click = click;
        self.from = None;
        self.since = Some(now(cx));
        // Nothing plays on the way back.
        let plays = self.plan(self.at).and_then(|plan| plan.timeline.get(click));
        let plays = plays.into_iter().flatten();
        self.skipped = plays.map(Play::end).fold(0., f32::max);
        cx.notify();
    }

    /// Where the slide is now.
    fn stand(&self, cx: &App) -> Stand {
        let Some(plan) = self.plan(self.at) else {
            return Stand::Slide(Moment::Paper);
        };
        let crossing = plan.transition.as_ref().filter(|_| self.from.is_some());
        let crossing = crossing.map_or(0., |look| look.0.seconds);
        let Some(since) = self.since else {
            return match crossing > 0. {
                true => Stand::Crossing(0.),
                false => Stand::Slide(Moment::Start),
            };
        };
        let seconds = (now(cx) - since).as_secs_f32();
        if seconds < crossing {
            return Stand::Crossing(seconds / crossing);
        }
        Stand::Slide(Moment::Click(self.click, seconds - crossing + self.skipped))
    }

    fn is_moving(&self, cx: &App) -> bool {
        match (self.stand(cx), self.plan(self.at)) {
            (Stand::Crossing(_), _) => self.since.is_some(),
            (Stand::Slide(Moment::Click(click, seconds)), Some(plan)) => {
                is_moving(&plan.timeline, click, seconds)
            }
            _ => false,
        }
    }

    fn cover(&mut self, color: Hsla, cx: &mut Context<Self>) {
        self.cover = if self.cover == Some(color) {
            None
        } else {
            Some(color)
        };
        cx.notify();
    }

    /// Closes its windows, and shows the slide where it ended.
    fn end(&mut self, cx: &mut Context<Self>) {
        self.note_time();
        let times = self.practice.take().map(|(_, times)| times);
        let last = self.sheets.len() - 1;
        let slide = self.sheets[self.at.min(last)].index;
        let (view, main) = (self.view.clone(), self.main);
        self.awake = None;
        self.timer = None;
        for scene in self.scenes.drain().filter_map(|(_, scene)| scene) {
            scene.free(cx);
        }
        let windows = std::mem::take(&mut self.windows);
        // One of them is what this was asked from.
        cx.defer(move |cx| {
            for window in windows {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
            let _ = main.update(cx, |_, window, cx| {
                window.activate_window();
                let _ = view.update(cx, |view, cx| {
                    view.go_to_slide(slide, window, cx);
                    if let Some(times) = times {
                        view.ask_to_keep_times(times, window, cx);
                    }
                });
            });
        });
    }

    fn press(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let modifiers = event.keystroke.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt {
            return false;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.end(cx),
            "enter" if !self.digits.is_empty() => {
                let number = self.digits.parse().ok();
                let mut sheets = self.sheets.iter();
                let at = sheets.position(|sheet| sheet.number.is_some() && sheet.number == number);
                self.go(at.unwrap_or(self.at), cx);
            }
            "right" | "down" | "space" | "pagedown" | "enter" => self.next(cx),
            "left" | "up" | "backspace" | "pageup" => self.back(cx),
            "home" => self.go(0, cx),
            "end" => self.go(self.sheets.len() - 1, cx),
            "b" | "." => self.cover(black(), cx),
            "w" | "," => self.cover(white(), cx),
            _ if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => self.digits.push_str(key),
            _ => return false,
        }
        true
    }

    /// The pictures of a slide in this size, or in another until those are drawn.
    fn scene(&mut self, at: usize, scale: f32, cx: &mut Context<Self>) -> Option<Rc<Scene>> {
        // Those that are not near any more are drawn again when they are needed.
        let near = self.at.saturating_sub(1)..self.at + 3;
        self.scenes.retain(|(of, _), scene| {
            let stays = near.contains(of) || scene.is_none();
            if let Some(scene) = scene.take_if(|_| !stays) {
                scene.free(cx);
            }
            stays
        });
        let key = (at, scale.to_bits());
        if !self.scenes.contains_key(&key)
            && let Some(plan) = self.plan(at)
        {
            let plan = plan.clone();
            self.scenes.insert(key, None);
            let drawn = cx.background_spawn(async move { plan.draw(scale).ok() });
            cx.spawn(async move |show, cx| {
                let scene = drawn.await.map(Rc::new);
                let _ = show.update(cx, |show, cx| {
                    show.scenes.insert(key, scene);
                    cx.notify();
                });
            })
            .detach();
        }
        self.drawn(at, scale)
    }

    fn drawn(&self, at: usize, scale: f32) -> Option<Rc<Scene>> {
        let own = self.scenes.get(&(at, scale.to_bits())).cloned().flatten();
        own.or_else(|| {
            let mut others = self.scenes.iter().filter(|((of, _), _)| *of == at);
            others.find_map(|(_, scene)| scene.clone())
        })
    }

    fn place(&self) -> SharedString {
        let Some(sheet) = self.sheets.get(self.at) else {
            return tr("show-end");
        };
        let Some(number) = sheet.number else {
            return tr("slides-hidden");
        };
        let mut args = FluentArgs::new();
        args.set("slide", number);
        let numbered = self.sheets.iter().filter_map(|sheet| sheet.number);
        args.set("count", numbered.max().unwrap_or(number));
        tr_args("slides-in-view", &args)
    }
}

/// What a slide does now.
enum Stand {
    Slide(Moment),
    /// It comes in the place of the one before it, and so much of that is done.
    Crossing(f32),
}

struct ShowWindow {
    show: Entity<Show>,
    /// How large the pictures of this slide and of the next one are.
    scales: [Rc<Cell<f32>>; 2],
    /// It shows what to say and what comes next, and not only the slide.
    is_for_speaker: bool,
    /// When the mouse moved last.
    moved: Option<Instant>,
    size: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
    shown: usize,
    _tick: Task<()>,
    _subscriptions: [Subscription; 3],
}

impl ShowWindow {
    fn new(
        show: Entity<Show>,
        is_for_speaker: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        window.set_window_title(&tr("show-title"));
        let tick = cx.spawn(async move |view: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(SECOND).await;
                let is_there = view.update(cx, |view, cx| {
                    let has_rested = view.moved.is_some_and(|moved| moved.elapsed() >= TOOLS);
                    if has_rested {
                        view.moved = None;
                    }
                    if has_rested || view.is_for_speaker {
                        cx.notify();
                    }
                });
                if is_there.is_err() {
                    return;
                }
            }
        });
        let subscriptions = [
            cx.observe(&show, |_, _, cx| cx.notify()),
            cx.subscribe(&show, |view, _, swapped: &Swapped, cx| {
                view.is_for_speaker = (swapped.by == cx.entity_id()) == swapped.is_for_speaker;
                cx.notify();
            }),
            // When one is closed in some other way, the other goes with it.
            cx.on_release(|view, cx| {
                view.show.update(cx, |show, cx| {
                    if !show.windows.is_empty() {
                        show.end(cx);
                    }
                });
            }),
        ];
        Self {
            shown: show.read(cx).at,
            show,
            scales: Default::default(),
            is_for_speaker,
            moved: None,
            size: 2,
            focus,
            scroll: ScrollHandle::new(),
            _tick: tick,
            _subscriptions: subscriptions,
        }
    }

    /// The slide goes to the screen of what to say, and that to the screen of the slide.
    fn swap(&self, cx: &mut Context<Self>) {
        let swapped = Swapped {
            by: cx.entity_id(),
            is_for_speaker: !self.is_for_speaker,
        };
        self.show.update(cx, |_, cx| cx.emit(swapped));
    }

    /// A slide as large as its room allows, as it is now, or as it is on paper if it is only
    /// the one that comes next.
    fn slide(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let is_now = self.show.read(cx).at == at;
        let place = usize::from(!is_now);
        let scale = self.scales[place].get();
        let (scene, from, stand, form, width, count) = self.show.update(cx, |show, cx| {
            let scene = (scale > 0.).then(|| show.scene(at, scale, cx)).flatten();
            let is_first = is_now && show.since.is_none();
            if is_first && scene.is_some() {
                show.since = Some(now(cx));
            }
            let from = show.from.filter(|_| is_now);
            let from =
                from.and_then(|from| Some((show.drawn(from, scale)?, show.plan(from)?.clone())));
            let stand = match is_now {
                true => show.stand(cx),
                false => Stand::Slide(Moment::Paper),
            };
            let count = show.sheets.len();
            (scene, from, stand, show.form, show.width, count)
        });
        let is_for_speaker = self.is_for_speaker;
        let fit = move |bounds: Bounds<Pixels>, factor: f32| {
            let (room, high) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let wide = (room.min(high * form) * factor).floor() / factor;
            let size = size(px(wide), px(wide / form));
            let part = if is_for_speaker { 0. } else { 0.5 };
            let origin = bounds.origin
                + point(
                    (bounds.size.width - size.width) * part,
                    (bounds.size.height - size.height) * part,
                );
            let origin = origin.map(|at| px((f32::from(at) * factor).round() / factor));
            Bounds::new(origin, size)
        };
        let is_moving = is_now && self.show.read(cx).is_moving(cx);
        if is_moving {
            window.request_animation_frame();
        }
        let layers = scene.zip(self.show.read(cx).plan(at).cloned());
        let layers = layers.map(|(scene, plan)| {
            scene.sweep(window, cx);
            let view = match stand {
                Stand::Slide(moment) => View::Slide(moment),
                Stand::Crossing(part) => View::Crossing(from, part),
            };
            elements(&scene, &plan, &view, is_moving, fit)
        });
        // It says how large the pictures have to be, and has the next ones ready.
        let (show, own) = (self.show.clone(), self.scales[place].clone());
        let measure = canvas(
            move |bounds, window, cx| {
                let factor = window.scale_factor();
                let scale = f32::from(fit(bounds, factor).size.width) * factor / width;
                if own.replace(scale) != scale {
                    window.request_animation_frame();
                }
                show.update(cx, |show, cx| {
                    show.scene(at, scale, cx);
                    if at == show.at && at + 1 < count {
                        show.scene(at + 1, scale, cx);
                    }
                });
            },
            |_, (), _, _| {},
        );
        div()
            .relative()
            .size_full()
            .child(measure.absolute().inset(Pixels::ZERO))
            .children(layers.into_iter().flatten())
    }

    fn tool(
        &self,
        id: &'static str,
        glyph: &'static str,
        p: Palette,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Button {
        button(id, p, cx)
            .icon(icon(glyph, metrics::ICON, p.ink))
            .tooltip(tr(id))
            .on_click(cx.listener(move |view, _, window, cx| {
                run(view, cx);
                view.focus.focus(window, cx);
            }))
    }

    fn tools(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let has_two = self.show.read(cx).windows.len() > 1;
        div()
            .flex()
            .items_center()
            .gap(metrics::S4)
            .child(self.tool(
                key("show-back"),
                regular::CHEVRON_LEFT,
                p,
                cx,
                |view, cx| {
                    view.show.update(cx, |show, cx| show.back(cx));
                },
            ))
            .child(self.tool(
                key("show-next"),
                regular::CHEVRON_RIGHT,
                p,
                cx,
                |view, cx| {
                    view.show.update(cx, |show, cx| show.next(cx));
                },
            ))
            .child(
                self.tool(key("show-black"), regular::EYE_OFF, p, cx, |view, cx| {
                    view.show.update(cx, |show, cx| show.cover(black(), cx));
                }),
            )
            .child(self.tool(
                key("show-notes"),
                regular::SPEAKER_NOTES,
                p,
                cx,
                |view, cx| {
                    view.is_for_speaker = !view.is_for_speaker;
                    cx.notify();
                },
            ))
            .when(has_two, |tools| {
                tools.child(
                    self.tool(key("show-swap"), regular::ARROW_SWAP, p, cx, |view, cx| {
                        view.swap(cx);
                    }),
                )
            })
            .child(
                self.tool(key("show-stop"), regular::DISMISS, p, cx, |view, cx| {
                    view.show.update(cx, |show, cx| show.end(cx));
                }),
            )
    }

    fn for_all(&self, p: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let show = self.show.read(cx);
        let (at, cover, count) = (show.at, show.cover, show.sheets.len());
        let has_tools = self.moved.is_some();
        let tools = has_tools.then(|| {
            self.tools(p, cx)
                .absolute()
                .left(metrics::S24)
                .bottom(metrics::S24)
                .p(metrics::S4)
                .rounded(metrics::RADIUS_CARD)
                .bg(p.panel.opacity(0.9))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        });
        div()
            .relative()
            .size_full()
            .bg(cover.unwrap_or(black()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.show.update(cx, |show, cx| show.next(cx))),
            )
            .when(cover.is_none() && at < count, |all| {
                all.child(self.slide(at, window, cx))
            })
            .when(cover.is_none() && at == count, |all| {
                all.flex()
                    .justify_center()
                    .pt(metrics::S24)
                    .text_color(p.muted)
                    .child(tr("show-end-hint"))
            })
            .children(tools)
    }

    fn for_speaker(&mut self, p: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let show = self.show.read(cx);
        let (at, count, cover) = (show.at, show.sheets.len(), show.cover);
        if self.shown != at {
            self.shown = at;
            self.scroll.set_offset(Point::default());
        }
        let notes = show.sheets.get(at).map(|sheet| sheet.notes.clone());
        let notes = notes.unwrap_or_default();
        let place = show.place();
        let elapsed = clock(show.start.elapsed());
        let of_slide = show
            .practice
            .as_ref()
            .filter(|_| at < count)
            .map(|practice| {
                let mut args = FluentArgs::new();
                args.set("time", clock(practice.0.elapsed()));
                tr_args("show-of-slide", &args)
            });
        let now = chrono::Local::now().format("%H:%M").to_string();
        let size = SIZES[self.size];
        let label = |text: SharedString| div().text_color(p.muted).child(text);
        let has_notes = !notes.is_empty();
        let words = div()
            .id("show-words")
            .flex_1()
            .min_h(Pixels::ZERO)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .text_size(px(size))
            .line_height(px(size * 1.4))
            .when(!has_notes, |words| words.text_color(p.muted))
            .child(if has_notes {
                notes
            } else {
                tr("show-no-notes")
            });
        let last = SIZES.len() - 1;
        let sizes = div()
            .flex()
            .items_center()
            .child(label(tr("slides-notes")).flex_1())
            .child(
                self.tool(key("show-smaller"), regular::SUBTRACT, p, cx, |view, cx| {
                    view.size = view.size.saturating_sub(1);
                    cx.notify();
                }),
            )
            .child(
                self.tool(key("show-larger"), regular::ADD, p, cx, move |view, cx| {
                    view.size = (view.size + 1).min(last);
                    cx.notify();
                }),
            );
        let next = at + 1;
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(metrics::S16)
            .p(metrics::S24)
            .bg(p.paper)
            .text_color(p.ink)
            .text_size(metrics::S16)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S24)
                    .child(
                        div()
                            .id("show-elapsed")
                            .text_size(metrics::S24)
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .tooltip(|window, cx| Tooltip::new(tr("show-reset")).build(window, cx))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.show.update(cx, |show, cx| {
                                    show.start = Instant::now();
                                    cx.notify();
                                });
                            }))
                            .child(elapsed),
                    )
                    .children(of_slide.map(label))
                    .child(label(now.into()))
                    .child(div().flex_1())
                    .child(label(place))
                    .child(self.tools(p, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .flex()
                    .gap(metrics::S24)
                    .child(
                        div()
                            .w(relative(0.6))
                            .h_full()
                            .when_some(cover, |now, cover| now.bg(cover))
                            .when(cover.is_none() && at < count, |now| {
                                now.child(self.slide(at, window, cx))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(Pixels::ZERO)
                            .flex()
                            .flex_col()
                            .gap(metrics::S12)
                            .child(label(tr("show-after")))
                            .child(div().h(relative(0.3)).w_full().when(next < count, |after| {
                                after.child(self.slide(next, window, cx))
                            }))
                            .child(sizes)
                            .child(words),
                    ),
            )
    }
}

impl Render for ShowWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::shade(true, cx);
        let shown = match self.is_for_speaker {
            true => self.for_speaker(p, window, cx),
            false => self.for_all(p, window, cx),
        };
        div()
            .id("show")
            .role(Role::Group)
            .aria_label(tr("show-title"))
            .test_support()
            .size_full()
            .font_family(cx.theme().font_family.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                let is_taken = match event.keystroke.key.as_str() {
                    "n" if !event.keystroke.modifiers.modified() => {
                        view.is_for_speaker = !view.is_for_speaker;
                        cx.notify();
                        true
                    }
                    "x" if !event.keystroke.modifiers.modified()
                        && view.show.read(cx).windows.len() > 1 =>
                    {
                        view.swap(cx);
                        true
                    }
                    _ => view.show.update(cx, |show, cx| show.press(event, cx)),
                };
                if is_taken {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|view, _, _, cx| {
                if view.moved.replace(Instant::now()).is_none() {
                    cx.notify();
                }
            }))
            .child(shown)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Arc, time::Duration};

    use folio_format::Fields;
    use gpui_kit::{App, AppContext as _, Empty, Entity, TestAppContext, WeakEntity};
    use slide_format::Deck;

    use super::{Instant, Plan, Sheet, Show, ShowWindow, Stand, now};

    struct Nothing;

    impl folio_format::Resources for Nothing {
        fn fields(&self) -> Option<&Fields> {
            None
        }

        fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    fn show(deck: &Deck, cx: &mut TestAppContext) -> Entity<Show> {
        let window = cx.add_window(|_, _| Empty);
        let sheets = (0..2).map(|index| Sheet {
            index,
            number: Some(index + 1),
            plan: Arc::new(Plan::new(deck, index, index.checked_sub(1), &Nothing).unwrap()),
            notes: "".into(),
        });
        cx.new(|_| Show {
            view: WeakEntity::new_invalid(),
            main: window.into(),
            sheets: sheets.collect(),
            form: 16. / 9.,
            width: 960.,
            at: 0,
            click: 0,
            since: None,
            skipped: 0.,
            from: None,
            cover: None,
            digits: String::new(),
            start: Instant::now(),
            practice: None,
            scenes: HashMap::new(),
            timer: None,
            windows: Vec::new(),
            awake: None,
        })
    }

    /// Each click that showed something new also played the change from the slide before again.
    #[gpui_kit::test]
    fn the_slide_before_goes_only_once(cx: &mut TestAppContext) {
        let deck = Deck::parse(
            "::: look {transition=fade}\n:::\n\n::: slide\n# One\n:::\n\n::: slide\n\
             [text] {enter=\"1 fade\"}\n  A\n[text] {enter=\"2 fade\"}\n  B\n:::\n",
        );
        let show = show(&deck, cx);
        let is_crossing = |show: &Show, cx: &App| matches!(show.stand(cx), Stand::Crossing(_));
        show.update(cx, |show, cx| {
            show.next(cx);
            assert!(is_crossing(show, cx));
            // Its pictures are there.
            show.since = Some(now(cx));
        });
        for click in 1..=2 {
            cx.executor().advance_clock(Duration::from_secs(10));
            show.update(cx, |show, cx| {
                assert!(!is_crossing(show, cx));
                show.next(cx);
                assert_eq!((show.at, show.click), (1, click));
                assert!(!is_crossing(show, cx));
            });
        }
    }

    #[gpui_kit::test]
    fn a_swap_always_leaves_one_screen_for_the_slide(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(shell::settings::Interface::default());
        });
        let deck = Deck::parse("::: slide\n# One\n:::\n\n::: slide\n# Two\n:::\n");
        let show = show(&deck, cx);
        let mut open = |is_for_speaker| {
            let show = show.clone();
            cx.add_window(|window, cx| ShowWindow::new(show, is_for_speaker, window, cx))
        };
        let windows = [open(false), open(true)];
        let mut after_swap = |both_have_notes: bool| {
            if both_have_notes {
                let has_notes = windows[0].update(cx, |view, _, _| view.is_for_speaker = true);
                has_notes.unwrap();
            }
            windows[1].update(cx, |view, _, cx| view.swap(cx)).unwrap();
            windows.map(|window| window.read_with(cx, |view, _| view.is_for_speaker).unwrap())
        };
        assert_eq!(after_swap(false), [true, false]);
        assert_eq!(after_swap(false), [false, true]);
        assert_eq!(after_swap(true), [true, false]);
    }
}
