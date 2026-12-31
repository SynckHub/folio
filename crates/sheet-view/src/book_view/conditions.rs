//! The box for looks that depend on a value: those that a section has, and a
//! new one for the selected cells.
use gpui_kit::{
    base::ScrollBounce,
    component::input::{InputEvent, InputState},
    prelude::*,
    *,
};
use sheet_core::{Among, Ask, Conditional, Id, Of, Period, Sign, formula_at};
use sheet_format::{Area, Attribute, Cells, Look, Scale};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{ButtonLabel as _, button, icon, input, primary_button, tooltip},
};

use super::{BookView, ask::Popup};
use crate::{
    asks::{Content, PERIODS, about, content_of, is_same_sort, name_of, offered, read, values_for},
    cells::ICON,
    l10n::tr,
    signs,
    swatches::{COLORS, FILLS},
    typed::Habits,
};

const ROW: Pixels = px(28.);
const SEEN_ROWS: usize = 5;

/// The colours that Excel offers first.
const LOOKS: &[(&str, Option<&str>, Option<&str>)] = &[
    ("look-red-text", Some("#c00000"), None),
    ("look-red", Some("#9c0006"), Some("#ffc7ce")),
    ("look-yellow", Some("#9c5700"), Some("#ffeb9c")),
    ("look-green", Some("#006100"), Some("#c6efce")),
];
const COLOR_FIELDS: [Attribute; 2] = [Attribute::Color, Attribute::Fill];
const SCALES: &[&str] = &[
    "#f8696b #ffeb84 #63be7b",
    "#63be7b #ffeb84 #f8696b",
    "#5a8ac6 #fcfcff #f8696b",
    "#ffffff #63be7b",
    "#ffffff #f8696b",
    "#ffffff #5a8ac6",
];
const BARS: &[&str] = &[
    "bar #5b9bd5",
    "bar #63be7b",
    "bar #f8a94e",
    "bar #f8696b",
    "bar #9a7fd1",
    "bar #a5a5a5",
];
const ICONS: &[&str] = &["arrows", "lights", "marks", "triangles", "flags"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Ask(Ask),
    Formula,
    Scale,
    Bar,
    Icons,
}

impl Sort {
    /// The ones that say how high a number is among the others, with what is
    /// offered for each and how it is written.
    fn scales(self) -> Option<(&'static [&'static str], &'static str)> {
        match self {
            Self::Scale => Some((SCALES, "scale-about")),
            Self::Bar => Some((BARS, "bar-about")),
            Self::Icons => Some((ICONS, "icons-about")),
            Self::Ask(_) | Self::Formula => None,
        }
    }

    fn of_scale(scale: &str) -> Self {
        match Scale::parse(scale) {
            Some(Scale::Bar(_)) => Self::Bar,
            Some(Scale::Icons(_)) => Self::Icons,
            _ => Self::Scale,
        }
    }
}

/// Those that are not about one value.
const OTHERS: &[(Sort, &str)] = &[
    (Sort::Formula, "rule-formula"),
    (Sort::Scale, "rule-scale"),
    (Sort::Bar, "rule-bar"),
    (Sort::Icons, "rule-icons"),
];

/// `$A$1:$A$9`
fn fixed(area: &Area) -> String {
    let side = |text: &str| -> String {
        let row = text
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(text.len());
        let part = |text: &str| match text {
            "" => String::new(),
            text => format!("${text}"),
        };
        part(&text[..row]) + &part(&text[row..])
    };
    let text = area.to_string();
    let (first, last) = text.split_once(':').unwrap_or((&text, &text));
    format!("{}:{}", side(first), side(last))
}

/// The first cell of an area, which its formula is written for.
fn first_of(area: Area) -> Cells {
    match area {
        Area::Cells(cells) => Cells::cell(cells.row, cells.column),
        Area::Columns { first, .. } => Cells::cell(1, first),
        Area::Rows { first, .. } => Cells::cell(first, 1),
    }
}

pub(super) struct Rules {
    id: Id,
    /// The columns that the values are in, if it is not a grid.
    columns: Vec<(String, Among)>,
    /// What the cells have, to offer what can be asked about it.
    content: Content,
    is_record: bool,
    /// The cells of a grid.
    place: Entity<InputState>,
    sort: Sort,
    values: [Entity<InputState>; 2],
    formula: Entity<InputState>,
    look: Look,
    colors: [Entity<InputState>; 2],
    scale: Entity<InputState>,
    /// The one of the list that is changed.
    editing: Option<usize>,
    scroll: ScrollHandle,
}

impl Rules {
    fn is_grid(&self) -> bool {
        self.columns.is_empty()
    }

    fn look_of(color: Option<&str>, fill: Option<&str>) -> Look {
        let mut look = Look::default();
        for (attribute, value) in [(Attribute::Color, color), (Attribute::Fill, fill)] {
            if let Some(value) = value {
                look.set(attribute, value);
            }
        }
        look
    }

    /// The colours that are chosen, where one can write others.
    fn write_colors(&self, window: &mut Window, cx: &mut App) {
        for (field, attribute) in self.colors.iter().zip(COLOR_FIELDS) {
            let color = self.look.get(attribute).unwrap_or_default();
            let color = color.trim_start_matches('#').to_uppercase();
            field.update(cx, |field, cx| field.set_value(color, window, cx));
        }
    }

    fn all_inputs(&self) -> [&Entity<InputState>; 7] {
        let [first, second] = &self.values;
        let [color, fill] = &self.colors;
        [
            &self.place,
            first,
            second,
            &self.formula,
            color,
            fill,
            &self.scale,
        ]
    }

    /// What is asked now, one for each area or column.
    fn asked(&self, habits: Habits, cx: &App) -> Result<Vec<Conditional>, SharedString> {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let texts = self.values.each_ref().map(text);
        let formula = text(&self.formula);
        let formula = formula.trim_start_matches('=').trim();
        let formula = |among: &Among| match self.sort {
            Sort::Ask(ask) => {
                let [first, second] = values_for(ask, &texts, habits)?;
                Some(ask.formula(among, [&first, &second]))
            }
            _ => (!formula.is_empty()).then(|| formula.to_owned()),
        };
        let mut look = self.look.clone();
        let scales = self.sort.scales();
        let is_scale = scales.is_some();
        if let Some((_, about)) = scales {
            let scale = Scale::parse(&text(&self.scale)).ok_or_else(|| tr(about))?;
            look = Look::default();
            look.set(Attribute::Scale, &scale.write());
        } else if look.is_empty() {
            return Err(tr("rule-needs-look"));
        }
        let when = |among: &Among| match is_scale {
            true => Ok(None),
            false => (formula(among).map(Some)).ok_or_else(|| tr("rule-needs-value")),
        };
        if !self.is_grid() {
            let is_record = self.is_record && !is_scale;
            let columns = self.columns.iter().take(match is_record {
                true => 1,
                false => usize::MAX,
            });
            return columns
                .map(|(name, among)| {
                    Ok(Conditional {
                        of: match is_record {
                            true => Of::Record,
                            false => Of::Column(name.clone()),
                        },
                        look: look.clone(),
                        when: when(among)?,
                    })
                })
                .collect();
        }
        let place = text(&self.place);
        let areas = place.split([',', ';']).map(|text| Area::parse(text.trim()));
        let areas: Option<Vec<Area>> = areas.collect();
        let areas = areas.ok_or_else(|| tr("rule-needs-cells"))?;
        let first = first_of(areas[0]);
        areas
            .iter()
            .map(|area| {
                let here = first_of(*area);
                let when = when(&Among {
                    cell: here.to_string(),
                    all: areas.iter().map(fixed).collect(),
                })?;
                Ok(Conditional {
                    of: Of::Cells(*area),
                    look: look.clone(),
                    when: match self.sort {
                        // One writes it for the first of all.
                        Sort::Formula => when.map(|when| formula_at(&when, first, here)),
                        _ => when,
                    },
                })
            })
            .collect()
    }
}

impl BookView {
    pub(super) fn open_conditions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.range() else {
            return;
        };
        let Ok(section) = self.book.section(id) else {
            return;
        };
        let mut columns = Vec::new();
        if section.grid().is_none() {
            let cells = self.selected_cells();
            let names = (1u32..).zip(section.columns()).filter(|(index, _)| {
                cells
                    .iter()
                    .any(|cells| (cells.column..=cells.last_column).contains(index))
            });
            let among = |column| self.book.among(id, column, Cells::cell(2, 1));
            let names =
                names.filter_map(|(index, column)| Some((column.name.clone(), among(index)?)));
            columns = names.collect();
            if columns.is_empty() {
                return;
            }
        }
        let areas = self.areas();
        let content = content_of(&self.book, id, &self.selected_cells());
        let place: Vec<_> = areas.iter().map(Area::to_string).collect();
        let mut line = |text: &str, example: SharedString| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(text.to_string())
                    .placeholder(example)
            })
        };
        let first = areas.first().map(|area| first_of(*area));
        let example = match (columns.first(), first) {
            (Some((_, among)), _) => format!("={}>100", among.cell),
            (None, Some(cell)) => format!("={cell}>100"),
            _ => String::new(),
        };
        let rules = Rules {
            id,
            is_record: false,
            place: line(&place.join(", "), "B2:B9".into()),
            sort: Sort::Ask(offered(content, None)[0]),
            content,
            values: [
                line("", tr("rule-value-example")),
                line("", tr("rule-value-example")),
            ],
            formula: line("", example.into()),
            look: Rules::look_of(LOOKS[1].1, LOOKS[1].2),
            colors: [line("", tr("color-example")), line("", tr("color-example"))],
            scale: line(SCALES[0], SCALES[0].into()),
            editing: None,
            scroll: ScrollHandle::new(),
            columns,
        };
        let mut subscriptions = Vec::new();
        for field in rules.all_inputs() {
            let on_event = |view: &mut Self,
                            field: &Entity<InputState>,
                            event: &InputEvent,
                            window: &mut Window,
                            cx: &mut Context<Self>| match event {
                InputEvent::PressEnter { .. } => view.save_condition(window, cx),
                InputEvent::Change => view.condition_typed(field, cx),
                _ => {}
            };
            subscriptions.push(cx.subscribe_in(field, window, on_event));
        }
        rules.write_colors(window, cx);
        rules.values[0].update(cx, |field, cx| field.focus(window, cx));
        let at = self.right_of_selection();
        self.popup = Some((at, Popup::Rules(Box::new(rules)), subscriptions));
        self.notice = None;
        cx.notify();
    }

    fn rules_box(&mut self) -> Option<&mut Rules> {
        match &mut self.popup {
            Some((_, Popup::Rules(rules), _)) => Some(rules),
            _ => None,
        }
    }

    /// A colour that is written takes effect when it is all there.
    fn condition_typed(&mut self, field: &Entity<InputState>, cx: &mut Context<Self>) {
        let text = field.read(cx).value().trim().to_lowercase();
        let Some(rules) = self.rules_box() else {
            return;
        };
        for (color, attribute) in rules.colors.iter().zip(COLOR_FIELDS) {
            let hex = text.trim_start_matches('#');
            if color != field {
                continue;
            }
            if hex.is_empty() {
                rules.look.remove(attribute);
            } else if hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                rules.look.set(attribute, &format!("#{hex}"));
            }
        }
        cx.notify();
    }

    fn choose_sort(&mut self, sort: Sort, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        let Some(rules) = self.rules_box() else {
            return;
        };
        rules.sort = sort;
        let field = match sort {
            Sort::Formula => Some(rules.formula.clone()),
            Sort::Scale | Sort::Bar | Sort::Icons => Some(rules.scale.clone()),
            Sort::Ask(ask) => (ask.values() > 0).then(|| rules.values[0].clone()),
        };
        if let Some((first, _)) = sort.scales().and_then(|(all, _)| all.split_first())
            && Sort::of_scale(&rules.scale.read(cx).value()) != sort
        {
            let field = rules.scale.clone();
            field.update(cx, |field, cx| field.set_value(*first, window, cx));
        }
        if let Some(field) = field {
            field.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_all(window, cx);
            });
        }
        cx.notify();
    }

    /// The condition of one that is there, by what the box asks, what is written for it, and the
    /// column that one for whole records is about.
    fn asked_of(&self, id: Id, rule: &Conditional) -> (Sort, [String; 2], Option<String>) {
        let none = || [String::new(), String::new()];
        let Some(when) = &rule.when else {
            let scale = rule.look.get(Attribute::Scale).unwrap_or_default();
            return (Sort::of_scale(scale), none(), None);
        };
        let habits = Habits::of(&self.book);
        let of_column = |column| self.book.among(id, column, Cells::cell(2, 1));
        let columns = self.book.section(id).map_or(&[][..], |s| s.columns());
        let read = |among: &Among| read(when, among, habits);
        let found = match &rule.of {
            Of::Cells(area) => {
                let among = Among {
                    cell: first_of(*area).to_string(),
                    all: vec![fixed(area)],
                };
                read(&among).map(|(ask, texts)| (ask, texts, None))
            }
            Of::Column(_) | Of::Record => (1..).zip(columns).find_map(|(index, column)| {
                let is_of = match &rule.of {
                    Of::Column(name) => name.to_lowercase() == column.name.to_lowercase(),
                    _ => true,
                };
                let (ask, texts) = read(&of_column(index).filter(|_| is_of)?)?;
                let name = (rule.of == Of::Record).then(|| column.name.clone());
                Some((ask, texts, name))
            }),
        };
        match found {
            Some((ask, texts, column)) => (Sort::Ask(ask), texts, column),
            None => (Sort::Formula, [format!("={when}"), String::new()], None),
        }
    }

    pub(crate) fn edit_condition(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.rules_box().map(|rules| rules.id) else {
            return;
        };
        let Some(rule) = self.book.conditionals(id).into_iter().nth(index) else {
            return;
        };
        let (sort, texts, tested) = self.asked_of(id, &rule);
        let named = |name: &String| {
            let columns = self.book.section(id).ok()?.columns();
            let is_same = |there: &str| there.to_lowercase() == name.to_lowercase();
            let index = columns.iter().position(|column| is_same(&column.name))? as u32 + 1;
            let among = self.book.among(id, index, Cells::cell(2, 1))?;
            Some((columns[index as usize - 1].name.clone(), among))
        };
        let named = match &rule.of {
            Of::Column(name) => named(name),
            Of::Record => tested.as_ref().and_then(named),
            Of::Cells(_) => None,
        };
        let Some(rules) = self.rules_box() else {
            return;
        };
        rules.editing = Some(index);
        rules.is_record = rule.of == Of::Record;
        let mut set = |field: &Entity<InputState>, text: &str| {
            field.update(cx, |field, cx| {
                field.set_value(text.to_string(), window, cx)
            });
        };
        if let Of::Cells(area) = &rule.of {
            set(&rules.place, &area.to_string());
        }
        if let Some(named) = named {
            rules.columns = vec![named];
        }
        match sort {
            Sort::Scale | Sort::Bar | Sort::Icons => {
                set(&rules.scale, rule.look.get(Attribute::Scale).unwrap_or(""))
            }
            Sort::Formula => set(&rules.formula, &texts[0]),
            Sort::Ask(_) => {
                for (field, text) in rules.values.iter().zip(&texts) {
                    set(field, text);
                }
            }
        }
        if sort.scales().is_none() {
            rules.look = rule.look;
        }
        rules.write_colors(window, cx);
        self.choose_sort(sort, window, cx);
    }

    pub(crate) fn remove_condition(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(rules) = self.rules_box() else {
            return;
        };
        let id = rules.id;
        rules.editing = match rules.editing {
            Some(editing) if editing == index => None,
            Some(editing) if editing > index => Some(editing - 1),
            same => same,
        };
        let mut all = self.book.conditionals(id);
        if index < all.len() {
            all.remove(index);
            self.edit("step-conditions", cx, |book| {
                book.set_conditionals(id, &all)
            });
        }
    }

    pub(super) fn save_condition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, Popup::Rules(rules), _)) = &self.popup else {
            return;
        };
        let (id, editing) = (rules.id, rules.editing);
        let new = match rules.asked(Habits::of(&self.book), cx) {
            Ok(new) => new,
            Err(why) => {
                self.notice = Some(why);
                cx.notify();
                return;
            }
        };
        let mut all = self.book.conditionals(id);
        let at = match editing.filter(|index| *index < all.len()) {
            Some(index) => index..index + 1,
            None => all.len()..all.len(),
        };
        all.splice(at, new);
        let widths = self.widths_for_icons(id, &all, window);
        let saved = self.edit("step-conditions", cx, |book| {
            book.set_conditionals(id, &all)?;
            let mut widths = widths.into_iter();
            widths.try_for_each(|(column, width)| book.set_width(id, column, column, Some(width)))
        });
        if saved.is_some() {
            self.close_popup(window, cx);
        }
    }

    /// How wide the columns of a grid must be to have an icon beside each number.
    fn widths_for_icons(
        &mut self,
        id: Id,
        all: &[Conditional],
        window: &Window,
    ) -> Vec<(u32, f64)> {
        /// The rows that are measured.
        const MOST: usize = 500;
        let Some(shape) = self.shape(id, window) else {
            return Vec::new();
        };
        let mut widths = Vec::new();
        for rule in all {
            let scale = rule.look.get(Attribute::Scale).unwrap_or_default();
            let Of::Cells(area) = &rule.of else { continue };
            let Some(cells) = area.within(shape.real.0, shape.real.1) else {
                continue;
            };
            if Sort::of_scale(scale) != Sort::Icons {
                continue;
            }
            for column in cells.column..=cells.last_column {
                let rows = (cells.row..=cells.last_row).take(MOST);
                let needed = rows.map(|row| {
                    let has_icon = matches!(self.book.sign(id, row, column), Some(Sign::Icon(..)));
                    let there = self
                        .painter
                        .needed_width(&self.book, (id, row, column), window);
                    f32::from(there) / self.zoom + if has_icon { 0. } else { ICON }
                });
                let needed = needed.fold(0., f32::max).ceil();
                let now = shape.columns.start(column + 1) - shape.columns.start(column);
                if f64::from(needed) > now {
                    widths.push((column, f64::from(needed)));
                }
            }
        }
        widths
    }

    // How it looks ---------------------------------------------------------------

    pub(super) fn conditions_box(
        &self,
        rules: &Rules,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = |key: &str| {
            div()
                .text_size(metrics::text_small(cx))
                .text_color(p.muted)
                .child(tr(key))
        };
        let part = |key: &str| div().flex().flex_col().gap(metrics::S4).child(label(key));
        let all = self.book.conditionals(rules.id);
        let field = |field: &Entity<InputState>, key: &str| input(field, cx).aria_label(tr(key));
        shell::interaction::floating_surface(p)
            .id("conditions")
            .test_support()
            .role(Role::Dialog)
            .aria_label(tr("conditions"))
            .shadow_lg()
            .w(px(392.))
            .p(metrics::S12)
            .flex()
            .flex_col()
            .gap(metrics::S12)
            .font_family(super::FAMILY)
            .text_size(metrics::text(cx))
            .text_color(p.ink)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("conditions")),
            )
            .when(!all.iter().all(Conditional::is_filter), |content| {
                content.child(self.conditions_list(rules, &all, p, cx))
            })
            .child(if rules.is_grid() {
                part("rule-cells").child(field(&rules.place, "rule-cells"))
            } else {
                let columns = rules.columns.iter().map(|(name, _)| name.as_str());
                let columns = columns.collect::<Vec<_>>().join(", ");
                let is_record = rules.is_record && rules.sort.scales().is_none();
                let choice = |id, text: SharedString, is_on: bool, record: bool| {
                    chip(id, text, is_on, p, cx).on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(rules) = view.rules_box() {
                            rules.is_record = record;
                        }
                        cx.notify();
                    }))
                };
                part("rule-cells").child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(metrics::S4)
                        .child(choice("rule-column", columns.into(), !is_record, false))
                        .when(rules.sort.scales().is_none(), |row| {
                            row.child(choice("rule-record", tr("rule-record"), is_record, true))
                        }),
                )
            })
            .child(
                part("rule-when")
                    .child(div().flex().flex_wrap().gap(metrics::S4).children({
                        let chosen = match rules.sort {
                            Sort::Ask(ask) => Some(ask),
                            _ => None,
                        };
                        let asks = offered(rules.content, chosen).into_iter();
                        let asks = asks.map(|ask| (Sort::Ask(ask), name_of(ask)));
                        let others = OTHERS.iter().map(|(sort, key)| (*sort, tr(key)));
                        let all = asks.chain(others).enumerate();
                        all.map(move |(index, (sort, name))| {
                            let is_on = match (sort, chosen) {
                                (Sort::Ask(ask), Some(chosen)) => is_same_sort(ask, chosen),
                                _ => rules.sort == sort,
                            };
                            chip(("rule-sort", index), name, is_on, p, cx).on_click(cx.listener(
                                move |view, _, window, cx| view.choose_sort(sort, window, cx),
                            ))
                        })
                    }))
                    .children(match rules.sort {
                        Sort::Scale | Sort::Bar | Sort::Icons => None,
                        Sort::Formula => {
                            Some(field(&rules.formula, "rule-formula").into_any_element())
                        }
                        Sort::Ask(Ask::During(now)) => {
                            let choose =
                                cx.listener(|view: &mut Self, period: &Period, window, cx| {
                                    view.choose_sort(Sort::Ask(Ask::During(*period)), window, cx)
                                });
                            Some(periods(now, choose, p, cx))
                        }
                        Sort::Ask(ask) if ask.values() == 0 => None,
                        Sort::Ask(ask) if ask.values() == 2 => Some(
                            div()
                                .flex()
                                .items_center()
                                .gap(metrics::S8)
                                .child(field(&rules.values[0], "rule-from"))
                                .child(div().text_color(p.muted).child(tr("rule-and")))
                                .child(field(&rules.values[1], "rule-to"))
                                .into_any_element(),
                        ),
                        Sort::Ask(_) => {
                            Some(field(&rules.values[0], "rule-value").into_any_element())
                        }
                    }),
            )
            .child(if let Some((scales, about)) = rules.sort.scales() {
                let now = rules.scale.read(cx).value();
                part("rule-colors")
                    .child(
                        div()
                            .flex()
                            .gap(metrics::S6)
                            .children(scales.iter().enumerate().map(|(index, scale)| {
                                swatch(("rule-scale", index), now == *scale, p)
                                    .aria_label(SharedString::from(*scale))
                                    .w(px(52.))
                                    .child(self.scale_strip(scale))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if let Some(rules) = view.rules_box() {
                                            rules.scale.clone().update(cx, |field, cx| {
                                                field.set_value(*scale, window, cx)
                                            });
                                        }
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(field(&rules.scale, "rule-colors"))
                    .child(
                        div()
                            .text_size(metrics::text_small(cx))
                            .text_color(p.muted)
                            .child(tr(about)),
                    )
            } else {
                part("rule-look")
                    .child(div().flex().gap(metrics::S6).children(LOOKS.iter().map(
                        |(key, color, fill)| {
                            let look = Rules::look_of(*color, *fill);
                            swatch(*key, rules.look == look, p)
                                .aria_label(tr(key))
                                .tooltip(move |window, cx| tooltip(tr(key), cx).build(window, cx))
                                .flex_1()
                                .child(self.sample(&look, tr("rule-sample")))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if let Some(rules) = view.rules_box() {
                                        rules.look = look.clone();
                                        rules.write_colors(window, cx);
                                    }
                                    cx.notify();
                                }))
                        },
                    )))
                    .child(self.color_row(rules, 0, p, cx))
                    .child(self.color_row(rules, 1, p, cx))
            })
            .children(self.notice.clone().map(|notice| {
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(CommandFamily::Red.color(p))
                    .child(notice)
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(metrics::S8)
                    .child(
                        button("rule-cancel", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.close_popup(window, cx);
                            })),
                    )
                    .child(
                        primary_button("rule-save", p, cx)
                            .label_text(
                                tr(match rules.editing {
                                    Some(_) => "rule-save",
                                    None => "rule-add",
                                }),
                                cx,
                            )
                            .on_click(
                                cx.listener(|view, _, window, cx| view.save_condition(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Those that the section has.
    fn conditions_list(
        &self,
        rules: &Rules,
        all: &[Conditional],
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = all.iter().enumerate();
        let rows = rows
            .filter(|(_, rule)| !rule.is_filter())
            .map(|(index, rule)| {
                let of = match &rule.of {
                    Of::Cells(area) => area.to_string().into(),
                    Of::Column(name) => name.clone().into(),
                    Of::Record => tr("rule-record"),
                };
                let about = self.condition_text(rules.id, rule);
                let label: SharedString = format!("{of}: {about}").into();
                div()
                    .id(("condition", index))
                    .role(Role::Button)
                    .aria_label(label)
                    .h(ROW)
                    .flex_none()
                    .pl(metrics::S6)
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .rounded(metrics::RADIUS)
                    .when(rules.editing == Some(index), |row| row.bg(p.selection))
                    .when(rules.editing != Some(index), |row| {
                        row.hover(|row| row.bg(p.hover))
                    })
                    .child(div().w(px(36.)).flex_none().h(px(18.)).child(
                        match rule.look.get(Attribute::Scale) {
                            Some(scale) => self.scale_strip(scale),
                            None => self.sample(&rule.look, tr("rule-sample-short")),
                        },
                    ))
                    .child(div().flex_none().max_w(px(130.)).truncate().child(of))
                    .child(
                        div()
                            .flex_1()
                            .min_w(Pixels::ZERO)
                            .truncate()
                            .text_color(p.muted)
                            .child(about),
                    )
                    .child(
                        button(("remove-condition", index), p, cx)
                            .size(metrics::control_small(cx))
                            .p(Pixels::ZERO)
                            .accessibility_label(tr("rule-remove"))
                            .tooltip(tr("rule-remove"))
                            .child(icon(regular::DELETE, metrics::ICON, p.muted))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.remove_condition(index, cx);
                            })),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.edit_condition(index, window, cx);
                    }))
            });
        let list = div()
            .id("conditions-list")
            .max_h(ROW * SEEN_ROWS as f32 + ROW / 2.)
            .overflow_y_scroll()
            .track_scroll(&rules.scroll)
            .flex()
            .flex_col()
            .children(rows);
        div()
            .pb(metrics::S8)
            .border_b_1()
            .border_color(p.border)
            .child(ScrollBounce::new("conditions-scroll", &rules.scroll, list))
            .into_any_element()
    }

    fn condition_text(&self, id: Id, rule: &Conditional) -> SharedString {
        let (sort, texts, tested) = self.asked_of(id, rule);
        let text = match sort {
            Sort::Ask(ask) => about(ask, &texts),
            Sort::Formula => texts[0].clone().into(),
            Sort::Scale => tr("rule-scale"),
            Sort::Bar => tr("rule-bar"),
            Sort::Icons => tr("rule-icons"),
        };
        match tested {
            Some(column) => format!("{column} {text}").into(),
            None => text,
        }
    }

    /// A few letters as cells would show them, on this page.
    fn sample(&self, look: &Look, text: SharedString) -> AnyElement {
        let color = |attribute| look.get(attribute).and_then(|c| self.painter.color(c));
        let fill = color(Attribute::Fill);
        let ink = self.painter.text_color(color(Attribute::Color), fill);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .bg(fill.unwrap_or(transparent_black()))
            .text_color(ink)
            .when(look.has(Attribute::Bold), |text| {
                text.font_weight(FontWeight::BOLD)
            })
            .when(look.has(Attribute::Italic), |text| text.italic())
            .when(look.has(Attribute::Underline), |text| text.underline())
            .when(look.has(Attribute::Strike), |text| text.line_through())
            .child(text)
            .into_any_element()
    }

    /// What a scale shows from the lowest to the highest.
    fn scale_strip(&self, scale: &str) -> AnyElement {
        let colors = match Scale::parse(scale) {
            None => Vec::new(),
            Some(Scale::Colors(scale)) => scale.colors,
            Some(Scale::Bar(bar)) => {
                let color = signs::hex(&bar.color).opacity(signs::BAR);
                let bar = |part: f32| div().h(px(6.)).w(relative(part)).rounded(px(1.)).bg(color);
                return div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .children([0.4, 0.9].map(bar))
                    .into_any_element();
            }
            Some(Scale::Icons(icons)) => {
                let icons = icons.icons().unwrap_or_default();
                let few = icons.into_iter().take(3).map(|(icon, color)| {
                    let paint = move |square, _: (), window: &mut Window, _: &mut App| {
                        signs::paint_icon(icon, signs::hex(color), square, window);
                    };
                    canvas(|_, _, _| (), paint).size(px(11.)).flex_none()
                });
                return div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .children(few)
                    .into_any_element();
            }
        };
        let colors: Vec<Hsla> = colors
            .iter()
            .filter_map(|(color, _)| self.painter.color(color))
            .collect();
        div()
            .size_full()
            .flex()
            .rounded(px(3.))
            .overflow_hidden()
            .children(colors.windows(2).map(|pair| {
                div().h_full().flex_1().bg(linear_gradient(
                    90.,
                    linear_color_stop(pair[0], 0.),
                    linear_color_stop(pair[1], 1.),
                ))
            }))
            .into_any_element()
    }

    /// The colours of the text, or of what is behind it.
    fn color_row(&self, rules: &Rules, index: usize, p: Palette, cx: &Context<Self>) -> AnyElement {
        let (key, attribute, colors, none) = match index {
            0 => ("text", Attribute::Color, COLORS, "automatic-color"),
            _ => ("fill", Attribute::Fill, FILLS, "no-fill"),
        };
        let now = rules.look.get(attribute);
        let choices = std::iter::once((None, none))
            .chain(colors.iter().map(|(color, label)| (Some(*color), *label)));
        let dots = choices.enumerate().map(|(place, (color, label))| {
            let shown = color.and_then(|color| self.painter.color(color));
            swatch((key, place), now == color, p)
                .size(px(20.))
                .rounded_full()
                .aria_label(tr(label))
                .tooltip(move |window, cx| tooltip(tr(label), cx).build(window, cx))
                .child(match shown {
                    Some(color) => div()
                        .size_full()
                        .rounded_full()
                        .bg(color)
                        .border_1()
                        .border_color(p.border)
                        .into_any_element(),
                    None => icon(regular::DISMISS, metrics::SMALL_ICON, p.muted).into_any_element(),
                })
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Some(rules) = view.rules_box() {
                        match color {
                            Some(color) => rules.look.set(attribute, color),
                            None => _ = rules.look.remove(attribute),
                        }
                        rules.write_colors(window, cx);
                    }
                    cx.notify();
                }))
        });
        div()
            .flex()
            .items_center()
            .gap(metrics::S4)
            .child(
                div()
                    .w(px(32.))
                    .flex_none()
                    .text_size(metrics::text_small(cx))
                    .text_color(p.muted)
                    .child(tr(key)),
            )
            .children(dots)
            .child(div().flex_1())
            .child(
                div()
                    .w(px(76.))
                    .flex_none()
                    .child(input(&rules.colors[index], cx).aria_label(tr(key))),
            )
            .into_any_element()
    }
}

/// The days that a condition can be about.
pub(super) fn periods(
    now: Period,
    choose: impl Fn(&Period, &mut Window, &mut App) + 'static,
    p: Palette,
    cx: &App,
) -> AnyElement {
    let choose = std::rc::Rc::new(choose);
    let chips = PERIODS.iter().map(|(period, key)| {
        let (period, choose) = (*period, choose.clone());
        chip(*key, tr(key), period == now, p, cx)
            .on_click(move |_, window, cx| choose(&period, window, cx))
    });
    let chips = div().flex().flex_wrap().gap(metrics::S4).children(chips);
    chips.into_any_element()
}

pub(super) fn chip(
    id: impl Into<ElementId>,
    text: SharedString,
    is_on: bool,
    p: Palette,
    cx: &App,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::Selectable as _;
    button(id, p, cx)
        .label_text(text, cx)
        .selected(is_on)
        .when(is_on, |button| button.bg(p.selection))
}

/// Something to choose by its colour, with a line around the chosen one.
fn swatch(id: impl Into<ElementId>, is_on: bool, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::RadioButton)
        .aria_selected(is_on)
        .h(px(28.))
        .p(px(2.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(if is_on { p.accent_ink } else { p.border })
        .hover(|swatch| swatch.border_color(p.muted))
}
