//! All functions that a formula can use: how each is written, what it does, an example with its
//! result, and the box to look for one.
use std::{borrow::Cow, sync::LazyLock};

use gpui_kit::{
    base::ScrollBounce,
    component::input::{InputEvent, InputState},
    prelude::*,
    *,
};
use sheet_core::{Book, Piece, pieces};
use sheet_format::TabFile;
use shell::{
    icons::regular,
    metrics,
    palette::Palette,
    widgets::{ButtonLabel as _, icon, input, primary_button},
};

use super::{BookView, ask::Popup};
use crate::{
    l10n::tr,
    typed::{self, Habits},
};

const ROW: Pixels = px(24.);
const LIST: Size<Pixels> = size(px(230.), px(360.));
const WIDTH: Pixels = px(650.);

#[derive(Clone, Default)]
pub(super) struct Help {
    /// The key of the name of its group.
    pub group: &'static str,
    pub name: Cow<'static, str>,
    pub arguments: Cow<'static, str>,
    pub about: Cow<'static, str>,
    pub example: Option<&'static str>,
}

/// `# group`, then `NAME(arguments) What it does`, and under it an example.
pub(super) static HELP: LazyLock<Vec<Help>> = LazyLock::new(|| {
    let mut group = "";
    let mut all: Vec<Help> = Vec::new();
    for line in include_str!("../../locales/en-US/functions.txt").lines() {
        if let Some(name) = line.strip_prefix("# ") {
            group = name;
        } else if let Some(example) = line.strip_prefix("  ") {
            all.last_mut().expect("a function").example = Some(example);
        } else {
            let (name, rest) = line.split_once('(').expect("a name");
            let (arguments, about) = rest.split_once(") ").expect("arguments");
            all.push(Help {
                group,
                name: name.into(),
                arguments: arguments.into(),
                about: about.into(),
                example: None,
            });
        }
    }
    all
});

impl Help {
    pub fn is_old(&self) -> bool {
        self.group == "functions-old"
    }
}

/// What a function does, for a list to choose from.
pub(crate) fn function_help(name: &str) -> &'static str {
    help(name).map_or("", |help| &*help.about)
}

pub(super) fn help(name: &str) -> Option<&'static Help> {
    HELP.iter()
        .find(|help| help.name.eq_ignore_ascii_case(name))
}

/// Those that have the words in their name, in what they do or in their group. The best ones are
/// first.
fn found(words: &str) -> Vec<&'static Help> {
    let whole = words.trim().trim_start_matches('=').to_lowercase();
    let words: Vec<_> = whole.split_whitespace().collect();
    let mut found: Vec<_> = HELP
        .iter()
        .filter_map(|help| {
            let name = help.name.to_lowercase();
            let about = help.about.to_lowercase();
            let group = tr(help.group).to_lowercase();
            let rank = if name == whole {
                0
            } else if name.starts_with(&whole) {
                1
            } else if name.contains(&whole) {
                2
            } else if words
                .iter()
                .all(|word| about.split(' ').any(|of| of.starts_with(word)))
            {
                3
            } else if words.iter().all(|word| {
                [&name, &about, &group]
                    .iter()
                    .any(|text| text.contains(word))
            }) {
                4
            } else {
                return None;
            };
            Some(((rank, help.is_old()), help))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, help)| help).collect()
}

/// Whether an example is about cells, which are not there, so that it has no result to show.
fn is_about_cells(example: &str) -> bool {
    let is_reference = |piece: &Piece| matches!(piece, Piece::Reference { .. });
    pieces(example).iter().any(is_reference)
}

/// What a formula gives in an empty sheet: `1, 2; 3, 4` for several cells.
fn worked_out(formula: &str) -> String {
    let mut book = Book::open(&[TabFile {
        file: "Example.fsheet".into(),
        name: "Example".into(),
        text: "::: grid Example {rows=1 columns=1}\n:::\n".into(),
        ..Default::default()
    }]);
    let Some(id) = book.doc().sections().next().map(|section| section.id) else {
        return String::new();
    };
    let input = typed::read(&format!("={formula}"), Habits::of(&book));
    if let Err(problem) = book.change("", |book| book.set_input(id, 1, 1, input)) {
        return problem;
    }
    let cells = book.filled(id, 1, 1);
    let rows = (cells.row..=cells.last_row).map(|row| {
        let row = (cells.column..=cells.last_column).map(|column| book.shown_text(id, row, column));
        row.collect::<Vec<_>>().join(", ")
    });
    rows.collect::<Vec<_>>().join("; ")
}

#[derive(Clone)]
enum Row {
    Group(&'static str),
    Function(&'static Help),
}

/// Looks for a function, says how it works and writes it.
pub(super) struct FunctionBox {
    view: WeakEntity<BookView>,
    search: Entity<InputState>,
    rows: Vec<Row>,
    chosen: &'static Help,
    /// What the example of the chosen one gives.
    result: String,
    scroll: UniformListScrollHandle,
    _events: Subscription,
}

impl BookView {
    /// Opens the box at this function, or with these words looked for.
    pub(super) fn show_functions(
        &mut self,
        at: Option<&'static Help>,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        // In the middle, under the bar.
        let card = self.pane.frame.card;
        let place = point(card.center().x - WIDTH / 2., self.under_functions(cx).y);
        let content = cx.new(|cx| {
            let search = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr("find-function"))
                    .default_value(words.to_owned())
            });
            search.update(cx, |search, cx| search.focus(window, cx));
            let events = cx.subscribe_in(
                &search,
                window,
                |this: &mut FunctionBox, _, event, window, cx| match event {
                    InputEvent::Change => this.look(None, cx),
                    InputEvent::PressEnter { .. } => this.insert(window, cx),
                    _ => {}
                },
            );
            let mut this = FunctionBox {
                view,
                search,
                rows: Vec::new(),
                chosen: &HELP[0],
                result: String::new(),
                scroll: UniformListScrollHandle::new(),
                _events: events,
            };
            this.look(at, cx);
            this
        });
        self.popup = Some((place, Popup::Own(content.into()), Vec::new()));
        self.notice = None;
        cx.notify();
    }
}

impl FunctionBox {
    /// Lists what is looked for, and chooses this one or the first.
    fn look(&mut self, at: Option<&'static Help>, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value();
        self.rows.clear();
        if words.trim().is_empty() {
            let mut group = "";
            for help in HELP.iter() {
                if group != help.group {
                    group = help.group;
                    self.rows.push(Row::Group(group));
                }
                self.rows.push(Row::Function(help));
            }
        } else {
            self.rows
                .extend(found(&words).into_iter().map(Row::Function));
        }
        let first = self.rows.iter().find_map(|row| match row {
            Row::Function(help) => Some(*help),
            Row::Group(_) => None,
        });
        if at.is_none() {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        if let Some(help) = at.or(first) {
            self.choose(help, cx);
        }
        if at.is_some()
            && let Some(place) = self.place()
        {
            self.scroll.scroll_to_item(place, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn place(&self) -> Option<usize> {
        let is_chosen =
            |row: &Row| matches!(row, Row::Function(help) if help.name == self.chosen.name);
        self.rows.iter().position(is_chosen)
    }

    fn choose(&mut self, help: &'static Help, cx: &mut Context<Self>) {
        self.chosen = help;
        self.result = help
            .example
            .filter(|example| !is_about_cells(example))
            .map(worked_out)
            .unwrap_or_default();
        cx.notify();
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(place) = self.place() else {
            return;
        };
        let function = |(at, row): (usize, &Row)| match row {
            Row::Function(help) => Some((at, *help)),
            Row::Group(_) => None,
        };
        let mut rows = self.rows.iter().enumerate();
        let next = match down {
            true => rows.skip(place + 1).find_map(function),
            false => rows.by_ref().take(place).rev().find_map(function),
        };
        if let Some((at, help)) = next {
            // The name of its group too.
            let seen = if at == 1 { 0 } else { at };
            self.scroll.scroll_to_item(seen, ScrollStrategy::Nearest);
            self.choose(help, cx);
        }
    }

    /// Writes the chosen one in the cell.
    fn insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let (view, name) = (self.view.clone(), &*self.chosen.name);
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.close_popup(window, cx);
                view.start_function(name, window, cx);
            });
        });
    }

    fn list(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let (rows, chosen) = (self.rows.clone(), &self.chosen.name);
        let list = uniform_list("functions", rows.len(), move |range, _, cx| {
            let row = |index: usize| match &rows[index] {
                Row::Group(name) => div()
                    .id(("function-group", index))
                    .h(ROW)
                    .px(metrics::S8)
                    .flex()
                    .items_center()
                    .text_size(metrics::text_small(cx))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.muted)
                    .child(tr(name))
                    .into_any_element(),
                Row::Function(help) => {
                    let (this, help) = (this.clone(), *help);
                    let is_on = help.name == *chosen;
                    div()
                        .id(&*help.name)
                        .test_support()
                        .role(Role::ListBoxOption)
                        .aria_label(&*help.name)
                        .aria_selected(is_on)
                        .h(ROW)
                        .w_full()
                        .px(metrics::S8)
                        .flex()
                        .items_center()
                        .rounded(metrics::RADIUS)
                        .hover(|row| row.bg(p.hover))
                        .when(is_on, |row| row.bg(p.selection))
                        .child(div().truncate().child(&*help.name))
                        .on_click(move |event, window, cx| {
                            let twice = event.click_count() >= 2;
                            let _ = this.update(cx, |this, cx| {
                                this.choose(help, cx);
                                if twice {
                                    this.insert(window, cx);
                                }
                            });
                        })
                        .into_any_element()
                }
            };
            range.map(row).collect::<Vec<_>>()
        });
        let list = list.track_scroll(&self.scroll).size_full();
        div()
            .id("function-list")
            .size_full()
            .role(Role::ListBox)
            .aria_label(tr("functions"))
            .child(ScrollBounce::new("functions-scroll", &self.scroll, list))
    }

    fn about(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let help = self.chosen;
        let small = metrics::text_small(cx);
        let title = |text: &str| {
            div()
                .pt(metrics::S8)
                .text_size(small)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(tr(text))
        };
        let code = |text: String| {
            div()
                .font_family("JetBrains Mono")
                .text_size(small)
                .child(text)
        };
        div()
            .id("function-about")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(metrics::S4)
            .child(
                div()
                    .text_size(metrics::text(cx) + metrics::S2)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(&*help.name),
            )
            .child(&*help.about)
            .child(title("function-written"))
            .child(code(format!("={}({})", help.name, help.arguments)))
            .when(help.arguments.contains('['), |about| {
                about.child(
                    div()
                        .text_size(small)
                        .text_color(p.muted)
                        .child(tr("function-optional")),
                )
            })
            .when_some(help.example, |about, example| {
                about
                    .child(title("function-example"))
                    .child(code(format!("={example}")))
            })
            .when(!self.result.is_empty(), |about| {
                about.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(metrics::S6)
                        .child(icon(regular::ARROW_RIGHT, metrics::SMALL_ICON, p.muted))
                        .child(code(self.result.clone()).font_weight(FontWeight::SEMIBOLD)),
                )
            })
    }
}

impl Render for FunctionBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let is_empty = self.rows.is_empty();
        shell::interaction::floating_surface(p)
            .id("function-box")
            .test_support()
            .role(Role::Dialog)
            .aria_label(tr("functions"))
            .shadow_lg()
            .w(WIDTH)
            .p(metrics::S12)
            .flex()
            .flex_col()
            .gap(metrics::S8)
            .font_family(super::FAMILY)
            .text_size(metrics::text(cx))
            .text_color(p.ink)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let down = match event.keystroke.key.as_str() {
                    "down" => true,
                    "up" => false,
                    _ => return,
                };
                cx.stop_propagation();
                window.prevent_default();
                this.step(down, cx);
            }))
            .child(input(&self.search, cx).prefix(icon(regular::SEARCH, metrics::ICON, p.muted)))
            .child(
                div()
                    .flex()
                    .gap(metrics::S12)
                    .h(LIST.height)
                    .child(div().flex_none().w(LIST.width).map(|list| {
                        match is_empty {
                            true => list.child(
                                div()
                                    .px(metrics::S8)
                                    .text_color(p.muted)
                                    .child(tr("no-functions")),
                            ),
                            false => list.child(self.list(p, cx)),
                        }
                    }))
                    .child(div().w(metrics::SEPARATOR).h_full().bg(p.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w(Pixels::ZERO)
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap(metrics::S8)
                            .when(!is_empty, |side| {
                                side.child(
                                    div().flex_1().min_h(Pixels::ZERO).child(self.about(p, cx)),
                                )
                                .child(
                                    div().flex().justify_end().child(
                                        primary_button("insert-function", p, cx)
                                            .label_text(tr("insert"), cx)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.insert(window, cx);
                                            })),
                                    ),
                                )
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{HELP, found, is_about_cells, worked_out};

    #[test]
    fn every_function_has_help() {
        let mut named: Vec<_> = HELP.iter().map(|help| help.name.to_string()).collect();
        named.sort();
        assert_eq!(named, sheet_core::function_names());
    }

    #[test]
    fn every_example_gives_a_result() {
        let mut wrong = Vec::new();
        for help in HELP.iter() {
            let Some(example) = help.example else {
                continue;
            };
            assert!(example.contains(&*help.name), "{example}");
            let result = worked_out(example);
            let is_wrong = match is_about_cells(example) {
                // What comes of cells that are empty, but no mistake in how it is written.
                true => matches!(&*result, "#ERROR!" | "#NAME?"),
                false => result.is_empty() || result.contains('#'),
            };
            if is_wrong {
                wrong.push(format!("{example}: {result}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_function_is_found_by_what_it_does() {
        let names = |words| {
            found(words)
                .iter()
                .map(|help| &*help.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("sum")[0], "SUM");
        assert_eq!(names("=xlook"), ["XLOOKUP"]);
        assert!(names("loan").contains(&"PMT"));
        assert!(names("working days").contains(&"NETWORKDAYS"));
        assert!(names("nothing like this").is_empty());
    }
}
