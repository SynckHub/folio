use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use chrono::{DateTime, Local};
use fluent_bundle::FluentArgs;
use folio_format::{Fields, HouseStyle, Margins, Measure, PageFont, Paper, TextColor, parse};
use folio_package::Folio;
use gpui_kit::{
    component::{
        input::{Escape, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};

use super::byte_count;
use crate::{
    chrome::{ButtonLabel, button, icon, input, reveal_label, reveal_on_disk},
    custom::Custom,
    documents::DocumentView,
    l10n::{key, tr, tr_args},
    metrics,
    palette::Palette,
    scrollbar::PanelList,
    tabs::TabId,
    ui_assets::regular,
    workspace::Workspace,
};

pub(crate) struct PropertiesTab {
    pub focus: FocusHandle,
    pub facts: PropertiesFacts,
    scroll: ScrollHandle,
    draft: Option<Draft>,
}

struct Draft {
    key: &'static str,
    input: Entity<InputState>,
    _subscription: Subscription,
}

#[derive(Default)]
pub(crate) struct PropertiesFacts {
    pub path: Option<PathBuf>,
    pub size: Option<u64>,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
    pub documents: Vec<String>,
    pub assets: usize,
    pub asset_size: u64,
    pub format_version: Option<u64>,
    used: HashSet<String>,
}

impl PropertiesFacts {
    fn load(view: &DocumentView) -> io::Result<Self> {
        let folio_path = view.folio_path();
        let path = folio_path.as_deref().or_else(|| view.path());
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let mut facts = Self {
            path: view.staged_folio.is_none().then(|| path.to_owned()),
            ..Self::default()
        };
        match fs::metadata(path) {
            Ok(metadata) => {
                facts.size = metadata.is_file().then_some(metadata.len());
                facts.created = metadata.created().ok();
                facts.modified = metadata.modified().ok();
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(facts),
            Err(error) => return Err(error),
        }
        if folio_path.is_some() {
            let package = Folio::open(path)?;
            for (_, size) in package.assets() {
                facts.assets += 1;
                facts.asset_size += size;
            }
            facts.format_version = package.format_version();
            facts.documents = package
                .documents()
                .iter()
                .map(|entry| entry.name().to_owned())
                .collect();
            for entry in package.documents() {
                if let Ok(source) = package.document_text(entry.file()) {
                    facts
                        .used
                        .extend(parse(&source).fields().map(|field| field.name.to_owned()));
                }
            }
        }
        Ok(facts)
    }

    pub fn fields(&self, view: &DocumentView, values: &Fields) -> (usize, usize) {
        let invalid: HashSet<_> = values.invalid_names().collect();
        let names: HashSet<_> = self
            .used
            .iter()
            .map(String::as_str)
            .chain(view.syntax.document.fields().map(|field| field.name))
            .chain(
                values
                    .iter()
                    .filter(|(key, _)| !invalid.contains(key))
                    .map(|(key, _)| key),
            )
            .collect();
        let filled = names
            .iter()
            .filter(|&&key| values.value(key).is_some_and(|value| !value.is_empty()))
            .count();
        (filled, names.len())
    }
}

fn date(time: Option<SystemTime>) -> SharedString {
    time.map_or_else(
        || tr("properties-unknown"),
        |time| {
            DateTime::<Local>::from(time)
                .format("%Y-%m-%d %H:%M")
                .to_string()
                .into()
        },
    )
}

const PAPER: &[(&str, &str)] = &[
    ("a4", key("properties-a4")),
    ("letter", key("properties-letter")),
    ("legal", key("properties-legal")),
    ("a3", key("properties-a3")),
    ("a5", key("properties-a5")),
];
const MARGINS: &[(&str, &str)] = &[
    ("normal", "normal"),
    ("compact", "compact"),
    ("wide", "wide"),
];
const FONT: &[(&str, &str)] = &[
    (PageFont::Arial.name(), key("font-arial")),
    (PageFont::TimesNewRoman.name(), key("font-times-new-roman")),
    (PageFont::Calibri.name(), key("font-calibri")),
    (PageFont::Cambria.name(), key("font-cambria")),
    (PageFont::CourierNew.name(), key("font-courier-new")),
    (PageFont::Garamond.name(), key("font-garamond")),
    (PageFont::Georgia.name(), key("font-georgia")),
    (PageFont::SourceSerif.name(), key("font-source-serif")),
    (PageFont::Inter.name(), key("font-inter")),
];
// Sizes and spacings show as they are stored.
const FONT_SIZE: &[(&str, &str)] = &[
    ("8", key("properties-size-8")),
    ("9", key("properties-size-9")),
    ("10", key("properties-size-10")),
    ("10.5", key("properties-size-10-5")),
    ("11", key("properties-size-11")),
    ("12", key("properties-size-12")),
    ("14", key("properties-size-14")),
    ("16", key("properties-size-16")),
    ("18", key("properties-size-18")),
    ("20", key("properties-size-20")),
    ("24", key("properties-size-24")),
    ("28", key("properties-size-28")),
    ("36", key("properties-size-36")),
    ("48", key("properties-size-48")),
    ("72", key("properties-size-72")),
];
const LINE_SPACING: &[(&str, &str)] = &[
    ("1", key("properties-spacing-single")),
    ("1.15", key("properties-spacing-115")),
    ("1.5", key("properties-spacing-15")),
    ("2", key("properties-spacing-double")),
];
const PARAGRAPH_SPACING: &[(&str, &str)] = &[
    ("0", key("paragraph-spacing-none")),
    ("6", key("paragraph-spacing-6")),
    ("8", key("paragraph-spacing-8")),
    ("12", key("paragraph-spacing-12")),
];
const HEADING_FONT: &[(&str, &str)] = &[
    ("", key("same-as-text")),
    (PageFont::Arial.name(), key("font-arial")),
    (PageFont::TimesNewRoman.name(), key("font-times-new-roman")),
    (PageFont::Calibri.name(), key("font-calibri")),
    (PageFont::Cambria.name(), key("font-cambria")),
    (PageFont::CourierNew.name(), key("font-courier-new")),
    (PageFont::Garamond.name(), key("font-garamond")),
    (PageFont::Georgia.name(), key("font-georgia")),
    (PageFont::SourceSerif.name(), key("font-source-serif")),
    (PageFont::Inter.name(), key("font-inter")),
];
const FONT_COLOR: &[(&str, &str)] = &[
    ("black", key("color-black")),
    ("grey", key("color-grey")),
    ("red", key("color-red")),
    ("orange", key("color-orange")),
    ("green", key("color-green")),
    ("blue", key("color-blue")),
    ("purple", key("color-purple")),
];
const HEADING_COLOR: &[(&str, &str)] = &[
    ("", key("same-as-text")),
    ("grey", key("color-grey")),
    ("red", key("color-red")),
    ("orange", key("color-orange")),
    ("green", key("color-green")),
    ("blue", key("color-blue")),
    ("purple", key("color-purple")),
];
const NUMBER_FORMAT: &[(&str, &str)] = &[
    ("", key("number-format-language")),
    ("1,234.56", key("number-format-comma")),
    ("1.234,56", key("number-format-point")),
    ("1 234,56", key("number-format-space")),
    ("1’234.56", key("number-format-apostrophe")),
];
const OUTPUT: &[(&str, &str)] = &[
    ("paper", key("output-as-paper")),
    ("screen", key("output-as-screen")),
];
const PRINT: &[(&str, &str)] = &[
    ("", key("include-only-documents")),
    ("everything", key("include-whole-folio")),
];
const SIDES: &[(&str, &str)] = &[("one", key("sides-one")), ("two", key("sides-two"))];
const LINE_NUMBERS: &[(&str, &str)] = &[
    ("", key("line-numbers-off")),
    ("written", key("line-numbers-written")),
    ("page", key("line-numbers-page")),
    ("document", key("line-numbers-document")),
];
const LINE_NUMBER_SIZE: &[(&str, &str)] = &[
    ("8", key("line-number-size-8")),
    ("6", key("line-number-size-6")),
    ("10", key("line-number-size-10")),
];
const LINE_NUMBER_INK: &[(&str, &str)] = &[
    ("grey", key("line-number-grey")),
    ("black", key("line-number-black")),
];
const LINE_NUMBER_STEP: &[(&str, &str)] = &[
    ("1", key("line-number-every")),
    ("5", key("line-number-every-5")),
    ("10", key("line-number-every-10")),
];
/// A page setup field, its label and the values to choose from.
type PageChoice = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);
const FOLIO_CHOICES: &[PageChoice] = &[(
    "number_format",
    key("properties-number-format"),
    NUMBER_FORMAT,
)];
const OUTPUT_CHOICES: &[PageChoice] = &[
    ("output", key("properties-output-as"), OUTPUT),
    ("print", key("properties-print"), PRINT),
];
const PAPER_CHOICES: &[PageChoice] = &[
    ("paper", key("properties-paper"), PAPER),
    ("margins", key("properties-margins"), MARGINS),
    ("sides", key("properties-sides"), SIDES),
];
/// A screen has no paper, and no back.
const SCREEN_CHOICES: &[PageChoice] = &[
    ("paper", key("properties-page-size"), PAPER),
    ("margins", key("properties-margins"), MARGINS),
];
const TEXT_CHOICES: &[PageChoice] = &[
    ("font", key("properties-font"), FONT),
    ("font_size", key("properties-font-size"), FONT_SIZE),
    ("font_color", key("properties-font-color"), FONT_COLOR),
    ("line_spacing", key("properties-line-spacing"), LINE_SPACING),
    (
        "paragraph_spacing",
        key("properties-paragraph-spacing"),
        PARAGRAPH_SPACING,
    ),
];
const HEADING_CHOICES: &[PageChoice] = &[
    ("heading_font", key("properties-heading-font"), HEADING_FONT),
    (
        "heading_color",
        key("properties-heading-color"),
        HEADING_COLOR,
    ),
    ("numbering", key("properties-numbering"), NUMBERING),
    ("line_numbers", key("properties-line-numbers"), LINE_NUMBERS),
];
/// How the line numbers look, once there are any.
const LINE_NUMBER_CHOICES: &[PageChoice] = &[
    (
        "line_number_size",
        key("line-number-size"),
        LINE_NUMBER_SIZE,
    ),
    ("line_number_ink", key("line-number-ink"), LINE_NUMBER_INK),
    (
        "line_number_step",
        key("line-number-step"),
        LINE_NUMBER_STEP,
    ),
];

/// Every page setup field with choices.
fn all_choices() -> impl Iterator<Item = &'static PageChoice> {
    let all = [
        FOLIO_CHOICES,
        OUTPUT_CHOICES,
        PAPER_CHOICES,
        TEXT_CHOICES,
        HEADING_CHOICES,
        LINE_NUMBER_CHOICES,
    ];
    all.into_iter().flatten()
}

/// The fields that hold any text the user gives them, and their labels.
const PAGE_TEXTS: &[(&str, &str)] = &[
    ("title", key("properties-title")),
    ("language", key("properties-language")),
    ("header", key("properties-header")),
    ("footer", key("properties-footer")),
    ("watermark", key("properties-watermark")),
];
/// The fields that say more about what prints and how, which Word files, agents and the choices of
/// a PDF give.
const PAGE_LOOKS: &[(&str, &str)] = &[
    ("list_spacing", key("properties-list-spacing")),
    ("hyphenation", key("properties-hyphenation")),
    ("paragraph", key("properties-paragraphs")),
    ("heading_1", key("properties-headings")),
    ("heading_2", key("properties-headings")),
    ("heading_3", key("properties-headings")),
    ("heading_4", key("properties-headings")),
    ("heading_5", key("properties-headings")),
    ("heading_6", key("properties-headings")),
    ("item_1", key("properties-items")),
    ("item_2", key("properties-items")),
    ("item_3", key("properties-items")),
    ("item_4", key("properties-items")),
    ("item_5", key("properties-items")),
    ("item_6", key("properties-items")),
];
const NUMBERING: &[(&str, &str)] = &[
    ("legal", key("properties-numbering-legal")),
    ("decimal", key("properties-numbering-decimal")),
];

/// The values to choose from for a page setup field.
pub(crate) fn page_choices(field: &str) -> Option<&'static [(&'static str, &'static str)]> {
    all_choices()
        .find(|choice| choice.0 == field)
        .map(|choice| choice.2)
}

/// The value that holds when a page setup field is empty.
pub(crate) fn page_default(field: &str) -> &'static str {
    match field {
        "font_size" => "12",
        _ => page_choices(field).expect("a page setup field")[0].0,
    }
}

/// What the user can write for a page setup field that takes more than its
/// choices.
pub(crate) fn written_hint(field: &str) -> Option<&'static str> {
    Some(match field {
        "paper" => key("custom-paper"),
        "margins" => key("custom-margins"),
        "paragraph_spacing" => key("custom-paragraph-spacing"),
        "font_color" | "heading_color" => key("custom-text-color"),
        "font_size" => key("custom-font-size"),
        "line_spacing" => key("custom-line-spacings"),
        "font" | "heading_font" => key("custom-font"),
        "line_number_size" => key("custom-line-number-size"),
        "line_number_step" => key("custom-line-number-step"),
        "header" | "footer" => key("properties-running-hint"),
        _ => return None,
    })
}

/// The value to keep for what the user writes in such a field, if it can be one.
pub(crate) fn written(field: &str, text: &str, fields: &Fields) -> Option<String> {
    let number = |range: std::ops::RangeInclusive<f32>, nearest: fn(f32) -> Measure| {
        let text = text.trim().trim_end_matches("pt").trim_end();
        let value: f32 = text.replace(',', ".").parse().ok()?;
        range.contains(&value).then(|| nearest(value).to_string())
    };
    let points = |range| number(range, Measure::of_tenths);
    match field {
        "paper" => Paper::read(text, Some(fields.length_unit())).map(|paper| paper.to_string()),
        "margins" => {
            Margins::read(text, Some(fields.length_unit())).map(|margins| margins.to_string())
        }
        "paragraph_spacing" => points(HouseStyle::PARAGRAPH_SPACINGS),
        "font_color" | "heading_color" => written_color(text).map(|color| color.to_string()),
        "font_size" => points(HouseStyle::SIZES),
        "line_spacing" => number(HouseStyle::LINE_SPACINGS, Measure::new),
        "font" | "heading_font" => PageFont::from_name(text.trim()).map(|font| font.name().into()),
        "line_number_size" => points(5. ..=12.),
        "line_number_step" => number(1. ..=100., Measure::new).filter(|step| !step.contains('.')),
        "header" | "footer" => Some(text.trim().to_owned()),
        _ => None,
    }
}

/// The colour the user writes: a name, or a code with or without its sign.
pub(crate) fn written_color(text: &str) -> Option<TextColor> {
    let text = text.trim();
    TextColor::read(text).or_else(|| TextColor::read(&format!("#{text}")))
}

/// The label of a page setup field, if it is one.
pub(crate) fn page_label(field: &str) -> Option<&'static str> {
    let mut labels = all_choices()
        .map(|&(name, label, _)| (name, label))
        .chain(PAGE_TEXTS.iter().chain(PAGE_LOOKS).copied());
    labels
        .find(|(name, _)| *name == field)
        .map(|(_, label)| label)
}

impl Workspace {
    pub(crate) fn show_properties(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A sheet in front has those of its folio.
        let root = self.active_root(cx);
        let owner = root.and_then(|root| self.open_folio_primary(&root, window, cx));
        if let Some(owner) = owner.or_else(|| self.tabs.active_id()) {
            self.show_properties_in(owner, window, cx);
        }
    }

    /// The properties at what they say of the output.
    pub(crate) fn show_output_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_properties(window, cx);
        if let Some(TabId::Properties(id)) = self.tabs.active_tab() {
            let scroll = &self.tabs.properties(id).unwrap().scroll;
            scroll.scroll_to_top_of_item(OUTPUT_SECTION);
        }
    }

    pub(super) fn show_properties_in(
        &mut self,
        owner: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.tabs.get(owner).unwrap().read(cx);
        if self.tabs.properties(owner).is_none() {
            match PropertiesFacts::load(view) {
                Ok(facts) => self.tabs.open_properties(
                    owner,
                    PropertiesTab {
                        focus: cx.focus_handle(),
                        facts,
                        scroll: ScrollHandle::new(),
                        draft: None,
                    },
                ),
                Err(error) => {
                    let path = view.path().unwrap_or(Path::new("")).to_owned();
                    self.file_error(&path, error, cx);
                    return;
                }
            }
        }
        self.activate_tab(TabId::Properties(owner), window, cx);
    }

    pub(crate) fn refresh_properties(&mut self, id: EntityId, cx: &App) {
        if self.tabs.properties(id).is_some()
            && let Some(view) = self.tabs.get(id)
            && let Ok(facts) = PropertiesFacts::load(view.read(cx))
        {
            self.tabs.properties_mut(id).unwrap().facts = facts;
        }
    }

    pub(crate) fn commit_properties_draft(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.tabs.properties_mut(id) else {
            return false;
        };
        let Some(draft) = tab.draft.take() else {
            return false;
        };
        if draft.input.focus_handle(cx).is_focused(window) {
            tab.focus.focus(window, cx);
        }
        let value = draft.input.read(cx).value();
        cx.notify();
        self.commit_property(id, draft.key, &value, cx)
    }

    pub(crate) fn cancel_properties_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(TabId::Properties(id)) = self.tabs.active_tab()
            && let Some(tab) = self.tabs.properties_mut(id)
            && tab.draft.take().is_some()
        {
            tab.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn commit_property(
        &self,
        id: EntityId,
        key: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.tabs
            .get(id)
            .unwrap()
            .update(cx, |view, cx| view.commit_field(key, value, cx))
    }

    fn choose_property(
        &mut self,
        id: EntityId,
        key: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_property(id, key, value, cx);
        if key == "print" {
            self.paper_changed(id, window, cx);
        }
    }

    fn edit_property(
        &mut self,
        id: EntityId,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_properties_draft(id, window, cx);
        let view = self.tabs.get(id).unwrap().read(cx);
        let value = view
            .field_values(cx)
            .value(key)
            .unwrap_or_default()
            .to_owned();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(value, window, cx);
            input
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |workspace, input, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
                    && workspace
                        .tabs
                        .properties(id)
                        .and_then(|tab| tab.draft.as_ref())
                        .is_some_and(|draft| draft.input == *input)
                {
                    workspace.commit_properties_draft(id, window, cx);
                }
            },
        );
        self.tabs.properties_mut(id).unwrap().draft = Some(Draft {
            key,
            input: input.clone(),
            _subscription: subscription,
        });
        input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(crate) fn render_properties(
        &self,
        id: EntityId,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let tab = self.tabs.properties(id).unwrap();
        let view = self.tabs.get(id).unwrap().read(cx);
        let facts = &tab.facts;
        let values = view.field_values(cx);
        let (filled, total) = facts.fields(view, &values);
        let row = |key, value: SharedString| {
            div()
                .flex()
                .gap(metrics::S12)
                .min_h(metrics::FORM_ROW)
                .items_center()
                .child(
                    div()
                        .w(metrics::FORM_LABEL)
                        .flex_shrink_0()
                        .text_color(p.muted)
                        .child(tr(key)),
                )
                .child(div().flex_1().min_w(Pixels::ZERO).child(value))
        };
        let mut field_args = FluentArgs::new();
        field_args.set("filled", filled);
        field_args.set("total", total);
        let mut asset_args = FluentArgs::new();
        asset_args.set("count", facts.assets);
        asset_args.set("size", byte_count(facts.asset_size).to_string());
        let file_path = facts
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let about = section(key("properties-about"), None, p)
            .child(
                div()
                    .mt(metrics::S8)
                    .text_color(p.muted)
                    .child(tr("document-path")),
            )
            .child(
                div()
                    .id("document-path")
                    .test_support()
                    .mt(metrics::S4)
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .child(
                        file_path
                            .clone()
                            .map(SharedString::from)
                            .unwrap_or_else(|| tr("untitled-filename")),
                    ),
            )
            .when_some(facts.path.clone(), |about, path| {
                let copy = file_path.clone().unwrap();
                about.child(
                    div()
                        .flex()
                        .gap(metrics::S8)
                        .mt(metrics::S8)
                        .child(
                            button("copy-document-path", p, cx)
                                .label_text(tr("copy-path"), cx)
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                                }),
                        )
                        .child(
                            button("reveal-document-path", p, cx)
                                .label_text(reveal_label(), cx)
                                .on_click(cx.listener(move |workspace, _, _, cx| {
                                    if let Err(error) = reveal_on_disk(&path) {
                                        workspace.file_error(&path, error, cx);
                                    }
                                })),
                        ),
                )
            })
            .child(row(
                key("properties-size"),
                facts
                    .size
                    .map_or_else(|| tr("properties-unknown"), byte_count),
            ))
            .child(row(key("properties-created"), date(facts.created)))
            .child(row(key("properties-modified"), date(facts.modified)))
            .when(facts.format_version.is_some(), |details| {
                details
                    .when(!facts.documents.is_empty(), |details| {
                        let names = facts.documents.join(", ");
                        details.child(row(key("properties-documents"), names.into()))
                    })
                    .child(row(
                        "fields",
                        tr_args("properties-field-count", &field_args),
                    ))
                    .child(row(
                        "contents-assets",
                        tr_args("properties-asset-count", &asset_args),
                    ))
                    .child(row(
                        key("properties-format"),
                        facts.format_version.unwrap().to_string().into(),
                    ))
            });
        let body = div()
            .id("properties-page")
            .text_size(metrics::text(cx))
            .px(metrics::S24)
            .py(metrics::S16)
            .child(
                div()
                    .text_size(metrics::text_title(cx))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("properties")),
            )
            .when(view.folio_path().is_some(), |body| {
                let text_field = |key, label| {
                    let value = if key == "language" {
                        values
                            .language()
                            .map_or_else(|| tr("language-from-text"), crate::language::name)
                    } else {
                        values
                            .value(key)
                            .filter(|value| !value.is_empty())
                            .map_or_else(|| tr("properties-empty"), |value| value.to_owned().into())
                    };
                    let control =
                        if let Some(draft) = tab.draft.as_ref().filter(|draft| draft.key == key) {
                            input(&draft.input, cx)
                                .id(SharedString::from(format!("property-input-{key}")))
                                .aria_label(tr(label))
                                .into_any_element()
                        } else {
                            button(SharedString::from(format!("property-value-{key}")), p, cx)
                                .w_full()
                                .accessibility_label(tr(label))
                                .border(metrics::SEPARATOR)
                                .border_color(p.border)
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(metrics::text(cx))
                                        .child(value),
                                )
                                .on_click(cx.listener(move |workspace, _, window, cx| {
                                    workspace.edit_property(id, key, window, cx)
                                }))
                                .into_any_element()
                        };
                    form_row(label, control, p)
                };
                let choices = |choices: &'static [PageChoice]| {
                    let rows = choices.iter().map(|&(name, label, options)| {
                        choice(id, name, label, values.value(name), options, p, cx)
                    });
                    rows.collect::<Vec<_>>()
                };
                let is_for_screen = values.is_for_screen();
                let hint = match is_for_screen {
                    true => key("output-as-screen-about"),
                    false => key("output-as-paper-about"),
                };
                let paper = match is_for_screen {
                    true => SCREEN_CHOICES,
                    false => PAPER_CHOICES,
                };
                body.child(
                    section(key("properties-folio"), None, p)
                        .child(text_field("title", key("properties-title")))
                        .child(text_field("language", key("properties-language")))
                        .children(choices(FOLIO_CHOICES)),
                )
                // At `OUTPUT_SECTION`.
                .child(
                    section(
                        key("properties-output"),
                        Some(key("properties-output-about")),
                        p,
                    )
                    .child(choices_hint(choices(&OUTPUT_CHOICES[..1]), hint, p))
                    .children(choices(&OUTPUT_CHOICES[1..]))
                    .child(group(key("output-page"), p))
                    .children(choices(paper))
                    .child(group(key("properties-text"), p))
                    .children(choices(TEXT_CHOICES))
                    .child(group(key("properties-headings-numbers"), p))
                    .children(choices(HEADING_CHOICES))
                    .when(values.line_numbers().is_some(), |output| {
                        output.children(choices(LINE_NUMBER_CHOICES))
                    })
                    .child(group(key("properties-every-page"), p))
                    .child(text_field("header", key("properties-header")))
                    .child(text_field("footer", key("properties-footer")))
                    .child(hint_line(key("properties-running-hint"), p))
                    .child(text_field("watermark", key("properties-watermark"))),
                )
            })
            .child(about);
        let width = px(values.page(false).text_width()) + metrics::FORM_LABEL;
        div()
            .id("properties-tab")
            .test_support()
            .track_focus(&tab.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .py(metrics::S16)
            .px(metrics::S24)
            .text_color(p.ink)
            .capture_action(cx.listener(|workspace, _: &Escape, window, cx| {
                workspace.cancel_properties_draft(window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .w_full()
                    .max_w(width)
                    .bg(p.paper)
                    .rounded(metrics::RADIUS_CARD)
                    .shadow_sm()
                    .overflow_hidden()
                    .child(PanelList::new("properties-scroll", body).tracked(&tab.scroll)),
            )
            .into_any_element()
    }
}

/// Where the output is among what the page holds.
const OUTPUT_SECTION: usize = 2;

/// A part of the page, with what it is about.
fn section(title: &'static str, about: Option<&'static str>, p: Palette) -> Div {
    div()
        .mt(metrics::S16)
        .pt(metrics::S12)
        .border_t(metrics::SEPARATOR)
        .border_color(p.border)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .pb(metrics::S4)
                .child(tr(title)),
        )
        .children(about.map(|about| div().pb(metrics::S4).text_color(p.muted).child(tr(about))))
}

fn group(title: &'static str, p: Palette) -> Div {
    div()
        .mt(metrics::S12)
        .pb(metrics::S2)
        .text_color(p.accent)
        .font_weight(FontWeight::MEDIUM)
        .child(tr(title))
}

fn hint_line(hint: &'static str, p: Palette) -> Div {
    div()
        .ml(metrics::FORM_LABEL)
        .pl(metrics::S12)
        .py(metrics::S4)
        .text_color(p.muted)
        .child(tr(hint))
}

fn choices_hint(rows: Vec<Div>, hint: &'static str, p: Palette) -> Div {
    div().children(rows).child(hint_line(hint, p))
}

fn form_row(label: &'static str, control: AnyElement, p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(metrics::S12)
        .h(metrics::FORM_ROW)
        .child(
            div()
                .w(metrics::FORM_LABEL)
                .flex_shrink_0()
                .text_color(p.muted)
                .child(tr(label)),
        )
        .child(div().flex_1().min_w(Pixels::ZERO).child(control))
}

fn choice(
    id: EntityId,
    key: &'static str,
    label: &'static str,
    value: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    p: Palette,
    cx: &Context<Workspace>,
) -> Div {
    let workspace = cx.weak_entity();
    let current = value
        .filter(|value| !value.is_empty())
        .unwrap_or(page_default(key));
    let current = options
        .iter()
        .find(|(value, _)| *value == current)
        .map_or_else(
            || SharedString::from(current.to_owned()),
            |(_, key)| tr(key),
        );
    let control = button(SharedString::from(format!("property-value-{key}")), p, cx)
        .w_full()
        .border(metrics::SEPARATOR)
        .border_color(p.border)
        .accessibility_label(tr(label))
        .child(
            div()
                .flex()
                .items_center()
                .w_full()
                .gap(metrics::ICON_GAP)
                .text_size(metrics::text(cx))
                .child(div().flex_1().min_w(Pixels::ZERO).truncate().child(current))
                .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted)),
        )
        .dropdown_menu(move |menu, _, _| {
            let menu = options.iter().fold(menu, |menu, &(value, option)| {
                let workspace = workspace.clone();
                menu.item(
                    PopupMenuItem::new(tr(option)).on_click(move |_, window, cx| {
                        workspace
                            .update(cx, |workspace, cx| {
                                workspace.choose_property(id, key, value, window, cx)
                            })
                            .ok();
                    }),
                )
            });
            if written_hint(key).is_none() {
                return menu;
            }
            let workspace = workspace.clone();
            let custom = PopupMenuItem::new(tr("custom-value"));
            menu.separator().item(custom.on_click(move |_, window, cx| {
                let open = |workspace: &mut Workspace, cx: &mut Context<Workspace>| {
                    workspace.open_custom(Custom::Page(key), window, cx)
                };
                workspace.update(cx, open).ok();
            }))
        });
    form_row(label, control.into_any_element(), p)
}
