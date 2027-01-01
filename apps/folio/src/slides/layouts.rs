//! The layouts that a slide can have, as small pictures to choose from.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};
use shell::{l10n::key, ribbon_keys, widgets::menu_grid};
use slide_format::{Deck, Kind, Slide, Thing};

use super::write::Caret;
use crate::{document_view::DocumentView, l10n::tr, metrics, palette::Palette};

/// A slide whose texts are still empty.
#[derive(Clone, Copy)]
pub(crate) enum Layout {
    Blank,
    Cover,
    Section,
    Text,
    Title,
    Columns,
    Compare,
    Three,
    Wide,
    Numbers,
    Steps,
    Boxes,
}

impl Layout {
    const ALL: [Self; 12] = [
        Self::Blank,
        Self::Cover,
        Self::Section,
        Self::Text,
        Self::Title,
        Self::Columns,
        Self::Compare,
        Self::Three,
        Self::Wide,
        Self::Numbers,
        Self::Steps,
        Self::Boxes,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Cover => key("slides-layout-cover"),
            Self::Section => key("slides-layout-section"),
            Self::Text => key("slides-layout-text"),
            Self::Title => key("slides-layout-title"),
            Self::Columns => key("slides-layout-columns"),
            Self::Compare => key("slides-layout-compare"),
            Self::Three => key("slides-layout-three"),
            Self::Wide => key("slides-layout-wide"),
            Self::Numbers => key("slides-layout-numbers"),
            Self::Steps => key("slides-layout-steps"),
            Self::Boxes => key("slides-layout-boxes"),
            Self::Blank => key("slides-layout-blank"),
        }
    }

    /// The slide, as it is written.
    fn text(self) -> String {
        const HEAD: &str = "[text] {fill=accent align=center}";
        const STEP: &str = "[text] {shape=chevron fill=accent align=center vertical=middle}";
        const BOX: &str = "[text] {fill=accent-10}";
        // Two of them leave room for the title.
        const HALF: &str = "[row] {height=40%}";
        let row = |parts: &[&str]| {
            let parts = parts.iter().map(|part| format!("  {part}\n"));
            format!("[row]\n{}", parts.collect::<String>())
        };
        let column = |head: &str| format!("[column]\n    {head}\n    [text]");
        let body = match self {
            Self::Cover => return "::: slide {cover}\n[title]\n[subtitle]\n:::\n".into(),
            Self::Section => return "::: slide {section}\n[title]\n:::\n".into(),
            Self::Blank => return "::: slide\n:::\n".into(),
            Self::Text => "[text]\n".into(),
            Self::Title => String::new(),
            Self::Columns => row(&["[text]"; 2]),
            Self::Compare => row(&[&column(HEAD), &column(HEAD)]),
            Self::Three => row(&["[text]"; 3]),
            Self::Wide => row(&["[text] {width=35%}", "[text]"]),
            Self::Numbers => row(&["[number]"; 3]) + "[text]\n",
            Self::Steps => row(&[STEP; 3]) + &row(&["[text]"; 3]),
            Self::Boxes => row(&[BOX; 2]).replace("[row]", HALF).repeat(2),
        };
        format!("::: slide\n[title]\n{body}:::\n")
    }

    fn slide(self) -> Slide {
        let deck = Deck::parse(&self.text());
        deck.slide(0).expect("a slide").clone()
    }
}

impl DocumentView {
    /// Puts a slide with this layout behind the one on the screen, to be written.
    pub(crate) fn new_slide(
        &mut self,
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        self.put_slides(&layout.text(), window, cx);
        if !self.may_write() {
            return;
        }
        if let Some(slides) = self.slides.as_ref().filter(|slides| slides.is_all()) {
            self.go_into_slide(slides.slide, window, cx);
        }
        let first = self.slides.as_ref().and_then(|slides| {
            let things = &slides.current()?.root.things;
            things.first().map(|title| title.id)
        });
        if let Some(title) = first {
            self.write_in(title, None, Caret::End, window, cx);
        }
    }

    /// Gives the slide on the screen this layout, with what it says.
    pub(crate) fn lay_slide_out(
        &mut self,
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        if let Some(slides) = &mut self.slides {
            slides.choose(None);
        }
        let like = layout.slide();
        self.change_slide(|slide| slide.arrange_as(&like), window, cx);
    }
}

/// The size of a picture, and of the slide that it is drawn on.
const PICTURE: (f32, f32) = (104., 58.5);
const PAPER: (f32, f32) = (160., 90.);
/// More of them do not fit into a menu, which has a greatest width.
const ACROSS: usize = 3;

/// All layouts, each as a picture with its name.
pub(crate) fn layout_menu(
    menu: PopupMenu,
    accent: [u8; 3],
    p: Palette,
    choose: impl Fn(Layout, &mut Window, &mut App) + 'static,
) -> PopupMenu {
    let pressed = Rc::new(Cell::new(0));
    let taken = pressed.clone();
    let accent: Hsla = {
        let [r, g, b] = accent;
        rgb(u32::from_be_bytes([0, r, g, b])).into()
    };
    let choose: Rc<dyn Fn(Layout, &mut Window, &mut App)> = Rc::new(choose);
    let of_keys = choose.clone();
    let take: Rc<dyn Fn(usize, &mut Window, &mut App)> =
        Rc::new(move |at, window, cx| of_keys(Layout::ALL[at], window, cx));
    let layouts = PopupMenuItem::element(move |_, cx| {
        let marked = ribbon_keys::grid(ACROSS, Layout::ALL.len(), take.clone(), cx);
        let rows = Layout::ALL.chunks(ACROSS).enumerate();
        let rows = rows.map(|(row, layouts)| {
            let layouts = layouts.iter().enumerate();
            div()
                .flex()
                .gap(metrics::S4)
                .children(layouts.map(|(at, layout)| {
                    let index = row * ACROSS + at;
                    let pressed = pressed.clone();
                    let name = tr(layout.key());
                    div()
                        .id(("slide-layout", index))
                        .role(Role::Button)
                        .aria_label(name.clone())
                        .test_support()
                        .p(metrics::S6)
                        .w(px(PICTURE.0) + metrics::S6 * 2.)
                        .rounded(metrics::RADIUS)
                        .hover(|layout| layout.bg(p.hover))
                        .when(marked == Some(index), |layout| layout.bg(p.selection))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(metrics::S4)
                        .on_mouse_down(MouseButton::Left, move |_, _, _| pressed.set(index))
                        .child(picture(*layout, accent, p))
                        .child(
                            div()
                                .text_size(metrics::text_small(cx))
                                .text_color(p.ink)
                                .text_center()
                                .child(name),
                        )
                }))
        });
        menu_grid(cx)
            .flex()
            .flex_col()
            .children(rows.collect::<Vec<_>>())
    });
    menu.item(layouts.on_click(move |_, window, cx| {
        choose(Layout::ALL[taken.take()], window, cx);
    }))
}

/// The menus of a slide with all layouts: for another slide, and for this one.
pub(super) fn layout_menus(
    menu: PopupMenu,
    view: &Entity<DocumentView>,
    p: Palette,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let slides = view.read(cx).slides.as_ref();
    let accent = folio_print::accent(slides.and_then(|slides| slides.deck.look()));
    [true, false].into_iter().fold(menu, |menu, is_new| {
        let label = tr(if is_new {
            "slides-new-with"
        } else {
            "slides-layout"
        });
        let view = view.clone();
        menu.submenu(label, window, cx, move |menu, _, _| {
            let view = view.clone();
            layout_menu(menu, accent, p, move |layout, window, cx| {
                view.update(cx, |view, cx| {
                    if is_new {
                        view.new_slide(layout, window, cx);
                    } else {
                        view.lay_slide_out(layout, window, cx);
                    }
                });
            })
        })
    })
}

fn picture(layout: Layout, accent: Hsla, p: Palette) -> Div {
    let slide = layout.slide();
    let mut bars = Vec::new();
    draw(&slide, accent, &mut bars);
    let scale = PICTURE.0 / PAPER.0;
    let bars = bars.into_iter().map(move |(area, color)| {
        let [left, top, width, height] = area.map(|length| px(length * scale));
        div()
            .absolute()
            .left(left)
            .top(top)
            .w(width)
            .h(height)
            .bg(color)
    });
    div()
        .relative()
        .w(px(PICTURE.0))
        .h(px(PICTURE.1))
        .bg(white())
        .border(metrics::SEPARATOR)
        .border_color(p.border)
        .overflow_hidden()
        .children(bars)
}

/// The left, the top, the width and the height of a bar, and its colour.
type Bar = ([f32; 4], Hsla);

const SIDE: f32 = 10.;
const GAP: f32 = 6.;

fn words() -> Hsla {
    hsla(0., 0., 0.72, 1.)
}

fn draw(slide: &Slide, accent: Hsla, bars: &mut Vec<Bar>) {
    let root = &slide.root;
    let has = |kind| root.things.iter().any(|thing| thing.kind == kind);
    if root.attributes.has("cover") || root.attributes.has("section") {
        bars.push(([SIDE, 36., 104., 10.], accent));
        if has(Kind::Subtitle) {
            bars.push(([SIDE, 52., 70., 4.], words()));
        }
        return;
    }
    if has(Kind::Title) {
        bars.push(([SIDE, 9., 92., 6.], accent));
    }
    let body = root.things.iter();
    let body: Vec<_> = body.filter(|thing| thing.kind != Kind::Title).collect();
    down(&body, [SIDE, 24., PAPER.0 - 2. * SIDE, 56.], accent, bars);
}

/// Things one below the other. One with a colour behind it is as high as its words, unless
/// all are.
fn down(things: &[&Thing], area: [f32; 4], accent: Hsla, bars: &mut Vec<Bar>) {
    const HEAD: f32 = 12.;
    let [left, top, width, height] = area;
    let is_filled = |thing: &Thing| match thing.kind {
        Kind::Row => thing.things.iter().all(|kid| kid.shape().is_some()),
        _ => thing.has_fill(),
    };
    let all_are = things.iter().all(|thing| is_filled(thing));
    let is_head = |thing: &Thing| !all_are && is_filled(thing);
    let heads = things.iter().filter(|thing| is_head(thing)).count() as f32;
    let others = things.len() as f32 - heads;
    let gaps = GAP * (things.len() as f32 - 1.);
    let each = (height - gaps - heads * HEAD) / others.max(1.);
    let mut at = top;
    for thing in things {
        let height = if is_head(thing) { HEAD } else { each };
        one(thing, [left, at, width, height], accent, bars);
        at += height + GAP;
    }
}

fn one(thing: &Thing, area: [f32; 4], accent: Hsla, bars: &mut Vec<Bar>) {
    let [left, top, width, height] = area;
    let kids: Vec<_> = thing.things.iter().collect();
    match thing.kind {
        Kind::Column => down(&kids, area, accent, bars),
        Kind::Row => {
            let room = width - GAP * (kids.len() as f32 - 1.);
            let share = |thing: &Thing| thing.attributes.share("width").map(|part| part as f32);
            let given: f32 = kids.iter().filter_map(|kid| share(kid)).sum();
            let free = kids.iter().filter(|kid| share(kid).is_none()).count() as f32;
            let mut at = left;
            for kid in kids {
                let part = share(kid).unwrap_or((100. - given) / free.max(1.));
                let width = room * part / 100.;
                one(kid, [at, top, width, height], accent, bars);
                at += width + GAP;
            }
        }
        Kind::Number => {
            bars.push(([left, top, width * 0.6, height * 0.5], accent));
            bars.push(([left, top + height * 0.65, width * 0.8, 3.], words()));
        }
        _ if thing.attributes.get("fill") == Some("accent") => bars.push((area, accent)),
        _ if thing.has_fill() => bars.push((area, accent.opacity(0.15))),
        _ => {
            const LINE: f32 = 9.;
            let count = ((height / LINE) as usize).min(5);
            bars.extend((0..count).map(|line| {
                let is_last = line + 1 == count && count > 1;
                let width = if is_last { width * 0.6 } else { width };
                ([left, top + line as f32 * LINE, width, 3.], words())
            }));
        }
    }
}
