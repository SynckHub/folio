use fluent_bundle::FluentArgs;
use folio_format::{Fields, Length, NumberFormat, OwnPages, PageFont};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[cfg(test)]
pub(crate) use shell::fs::atomic_write;
pub(crate) use shell::fs::read_optional;
use shell::{
    agent, options,
    panels::{SidebarWidths, arrangement::Arrangement},
    settings::Interface,
};

use crate::{
    commands::Command,
    l10n::{tr, tr_args},
    ribbon::HomeControls,
    workspace::Panel,
};

pub(crate) const PIXELS_PER_POINT: f32 = 96. / 72.;

// The page's fonts by the same names, then those for the screen alone.
options!(DocumentFont, Page, [
    Page => "same-as-output", Arial => "font-arial", TimesNewRoman => "font-times-new-roman",
    Calibri => "font-calibri", Cambria => "font-cambria", CourierNew => "font-courier-new",
    Garamond => "font-garamond", Georgia => "font-georgia", SourceSerif => "font-source-serif",
    Inter => "font-inter", JetBrains => "font-jetbrains", Plex => "font-plex",
    Prime => "font-prime", Ia => "font-ia",
]);
options!(PageMargins, Standard, [Page => "same-as-output", Narrow => "narrow", Standard => "standard", Wide => "wide"]);
options!(ReadingWidth, Page, [
    Page => "same-as-output", Narrow => "narrow", Standard => "standard", Wide => "wide",
    FitWindow => "width-fit-window",
]);

// How numbers look in the sheets of a folio that says nothing of it.
options!(Numbers, Computer, [
    Computer => "numbers-computer", Language => "numbers-language",
    Comma => "number-format-comma", Point => "number-format-point",
    Space => "number-format-space", Apostrophe => "number-format-apostrophe",
]);

impl Numbers {
    pub(crate) fn format(self) -> Option<NumberFormat> {
        let [comma, point, space, apostrophe] = NumberFormat::CHOICES;
        let chosen = match self {
            Self::Language => return None,
            Self::Computer => match crate::paper::number_signs() {
                (group, ',') if group.is_whitespace() => space,
                (_, ',') => point,
                ('’' | '\'', _) => apostrophe,
                _ => comma,
            },
            Self::Comma => comma,
            Self::Point => point,
            Self::Space => space,
            Self::Apostrophe => apostrophe,
        };
        Some(NumberFormat::of(
            Some(chosen),
            sys_locale::get_locale().as_deref(),
        ))
    }
}

impl DocumentFont {
    pub(crate) const MONOSPACE: &[Self] = &[
        Self::JetBrains,
        Self::Plex,
        Self::Prime,
        Self::Ia,
        Self::CourierNew,
    ];

    /// Its family, in a document with this font on the page.
    pub(crate) fn family(self, page: PageFont) -> &'static str {
        let page = match self {
            Self::Page => page,
            Self::Arial => PageFont::Arial,
            Self::TimesNewRoman => PageFont::TimesNewRoman,
            Self::Calibri => PageFont::Calibri,
            Self::Cambria => PageFont::Cambria,
            Self::CourierNew => PageFont::CourierNew,
            Self::Garamond => PageFont::Garamond,
            Self::Georgia => PageFont::Georgia,
            Self::SourceSerif => PageFont::SourceSerif,
            Self::Inter => PageFont::Inter,
            Self::JetBrains => return "JetBrains Mono",
            Self::Plex => return "IBM Plex Mono",
            Self::Prime => return "Courier Prime",
            Self::Ia => return "iA Writer Mono S",
        };
        folio_editor::font_family(page)
    }
}

/// One of the choices of a menu, or a length of the user's own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Measured<T> {
    Named(T),
    Own(Length),
}

impl<T: Default> Default for Measured<T> {
    fn default() -> Self {
        Self::Named(T::default())
    }
}

impl<T> From<T> for Measured<T> {
    fn from(name: T) -> Self {
        Self::Named(name)
    }
}

impl<T: PartialEq> PartialEq<T> for Measured<T> {
    fn eq(&self, other: &T) -> bool {
        matches!(self, Self::Named(name) if name == other)
    }
}

impl<T: Copy> Measured<T> {
    /// The length in pixels at 100%.
    pub(crate) fn pixels(self, named: impl FnOnce(T) -> Option<f32>) -> Option<f32> {
        match self {
            Self::Named(name) => named(name),
            Self::Own(length) => Some(length.points() * PIXELS_PER_POINT),
        }
    }

    pub(crate) fn own(self) -> Option<Length> {
        match self {
            Self::Named(_) => None,
            Self::Own(length) => Some(length),
        }
    }

    fn describe(self, label: fn(T) -> SharedString) -> SharedString {
        match self {
            Self::Named(name) => label(name),
            Self::Own(length) => length.to_string().into(),
        }
    }

    pub(crate) fn all(names: &[T]) -> Vec<Self> {
        names.iter().copied().map(Self::Named).collect()
    }
}

impl Measured<PageMargins> {
    pub(crate) fn label(self) -> SharedString {
        self.describe(PageMargins::label)
    }
}

impl Measured<ReadingWidth> {
    pub(crate) fn label(self) -> SharedString {
        self.describe(ReadingWidth::label)
    }
}

impl PageMargins {
    /// Space between the text and every side of the page, in pixels at 100%.
    pub(crate) fn inset(self, fields: &Fields, own: OwnPages) -> f32 {
        match self {
            Self::Page => {
                let page = fields.page_setup(own).page();
                (page.left + page.right) / 2. * PIXELS_PER_POINT
            }
            Self::Narrow => 32.,
            Self::Standard => 48.,
            Self::Wide => 72.,
        }
    }
}

impl ReadingWidth {
    pub(crate) fn width(self) -> Option<f32> {
        match self {
            Self::Narrow => Some(560.),
            Self::Standard => Some(740.),
            Self::Wide => Some(920.),
            Self::Page | Self::FitWindow => None,
        }
    }

    pub(crate) fn page_measure(fields: &Fields, own: OwnPages, zoom: f32) -> f32 {
        fields.page_setup(own).page().column_width() * PIXELS_PER_POINT * zoom
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(crate) struct Settings {
    #[serde(flatten)]
    pub interface: Interface,
    /// The size of the text while writing, in percent.
    pub text_zoom: u16,
    pub editor_font: DocumentFont,
    /// In points, and as in the output when there is none.
    pub rich_text_size: Option<f64>,
    /// As in the output when there is none.
    pub rich_text_line_spacing: Option<f64>,
    pub plain_text_font: DocumentFont,
    pub plain_text_size: f64,
    pub plain_text_line_spacing: f64,
    pub ribbon_collapsed: bool,
    /// The small pictures beside the slides.
    pub slide_thumbnails: bool,
    /// What the one who presents says, below the slide.
    pub slide_notes: bool,
    /// Lines over the slides that somebody puts there, and one at each square.
    pub slide_guides: bool,
    pub slide_gridlines: bool,
    /// The bar to dictate with, over what one writes in.
    pub dictation_bar: bool,
    pub home_controls: HomeControls,
    pub reading_width: Measured<ReadingWidth>,
    pub page_margins: Measured<PageMargins>,
    pub editor: EditorSettings,
    pub formatted: FormattedSettings,
    pub spelling: SpellingSettings,
    pub sidebar_widths: SidebarWidths,
    pub panels: Arrangement<Panel>,
    pub output: OutputPane,
    /// How many lines the bar above a sheet shows.
    pub formula_bar_lines: u16,
    /// How numbers look in sheets.
    pub numbers: Numbers,
    /// Enter goes to the next cell of a sheet.
    pub enter_moves: bool,
    /// A double click on a formula goes to the cells that it reads.
    pub formula_jumps: bool,
    /// Dashed lines around what is printed of a sheet.
    pub print_lines: bool,
    pub assistants: agent::Preferences,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            interface: Interface::default(),
            text_zoom: 100,
            editor_font: DocumentFont::default(),
            rich_text_size: None,
            rich_text_line_spacing: None,
            plain_text_font: DocumentFont::JetBrains,
            plain_text_size: 11.,
            plain_text_line_spacing: 1.5,
            ribbon_collapsed: false,
            slide_thumbnails: true,
            slide_notes: false,
            slide_guides: false,
            slide_gridlines: false,
            dictation_bar: true,
            home_controls: HomeControls::default(),
            reading_width: Measured::default(),
            page_margins: Measured::default(),
            editor: EditorSettings::default(),
            formatted: FormattedSettings::default(),
            spelling: SpellingSettings::default(),
            sidebar_widths: SidebarWidths::default(),
            panels: Arrangement::default(),
            output: OutputPane::default(),
            formula_bar_lines: 1,
            numbers: Numbers::default(),
            enter_moves: false,
            formula_jumps: true,
            print_lines: true,
            assistants: agent::Preferences::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct EditorSettings {
    pub highlight_occurrences: bool,
    /// Curly quotes and proper dashes as one types.
    pub smart_typing: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            highlight_occurrences: true,
            smart_typing: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FormattedSettings {
    pub line_numbers: bool,
}

impl Default for FormattedSettings {
    fn default() -> Self {
        Self { line_numbers: true }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SpellingSettings {
    pub check: bool,
}

impl Default for SpellingSettings {
    fn default() -> Self {
        Self { check: true }
    }
}

/// The output beside the text.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct OutputPane {
    pub open: bool,
    /// Its share of the room for the document, from [`Self::LEAST`] to the
    /// same amount left for the text.
    pub percent: u8,
    /// Whether each side scrolls with the other.
    pub linked: bool,
}

impl OutputPane {
    const LEAST: u8 = 25;

    pub fn fit(percent: f32) -> u8 {
        let least = f32::from(Self::LEAST);
        percent.round().clamp(least, 100. - least) as u8
    }
}

impl Default for OutputPane {
    fn default() -> Self {
        Self {
            open: false,
            percent: 50,
            linked: true,
        }
    }
}

impl Global for Settings {}

pub(crate) fn is_spacing_preset(value: f64) -> bool {
    Command::LINE_SPACINGS
        .iter()
        .any(|&(_, preset)| value == preset)
}

pub(crate) fn rich_size_label(value: Option<f64>) -> SharedString {
    value.map_or_else(|| tr("same-as-output"), text_size_label)
}

pub(crate) fn text_size_label(value: f64) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("value", value.to_string());
    tr_args("text-size-points", &args)
}

/// The font sizes to choose from while writing.
pub(crate) const TEXT_SIZES: [f64; 9] = [9., 10., 11., 12., 13., 14., 16., 18., 20.];

pub(crate) fn rich_sizes() -> Vec<Option<f64>> {
    std::iter::once(None).chain(TEXT_SIZES.map(Some)).collect()
}

pub(crate) fn rich_spacing_label(value: Option<f64>) -> SharedString {
    value.map_or_else(|| tr("same-as-output"), line_spacing_label)
}

pub(crate) fn line_spacing_label(value: f64) -> SharedString {
    let number = if value.fract() == 0. {
        format!("{value:.1}")
    } else {
        value.to_string()
    };
    if is_spacing_preset(value) {
        return number.into();
    }
    let mut args = FluentArgs::new();
    args.set("value", number);
    tr_args("custom-line-spacing", &args)
}

impl Settings {
    pub(crate) const TEXT_ZOOM: std::ops::RangeInclusive<u16> = 50..=200;
    /// In points, as in the output.
    pub(crate) const TEXT_SIZES: std::ops::RangeInclusive<f64> = 6. ..=72.;
    pub(crate) const LINE_SPACINGS: std::ops::RangeInclusive<f64> = 0.8..=3.;
    /// In points: up to 8 cm, and from 5 to 50 cm.
    pub(crate) const TEXT_MARGINS: std::ops::RangeInclusive<f32> = 0. ..=228.;
    pub(crate) const TEXT_WIDTHS: std::ops::RangeInclusive<f32> = 141. ..=1418.;

    pub(crate) fn text_scale(&self) -> f32 {
        f32::from(self.text_zoom) / 100.
    }

    #[cfg(test)]
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        SettingsFile::parse(text)
    }
}

impl agent::AssistantSettings for Settings {
    fn assistants(&self) -> &agent::Preferences {
        &self.assistants
    }

    fn assistants_mut(&mut self) -> &mut agent::Preferences {
        &mut self.assistants
    }
}

impl shell::settings::Settings for Settings {
    fn interface(&self) -> &Interface {
        &self.interface
    }

    fn interface_mut(&mut self) -> &mut Interface {
        &mut self.interface
    }

    fn validate(&self) -> Result<(), String> {
        if !Self::TEXT_ZOOM.contains(&self.text_zoom) {
            return Err(tr("invalid-text-zoom").to_string());
        }
        if !DocumentFont::MONOSPACE.contains(&self.plain_text_font) {
            return Err(tr("invalid-plain-text-font").to_string());
        }
        let sizes = std::iter::once(self.plain_text_size).chain(self.rich_text_size);
        if !sizes
            .into_iter()
            .all(|size| Self::TEXT_SIZES.contains(&size))
        {
            return Err(tr("invalid-text-size").to_string());
        }
        if self
            .rich_text_line_spacing
            .is_some_and(|spacing| !Self::LINE_SPACINGS.contains(&spacing))
            || !Self::LINE_SPACINGS.contains(&self.plain_text_line_spacing)
        {
            return Err(tr("invalid-line-spacing").to_string());
        }
        if let Measured::Own(margins) = self.page_margins
            && !Self::TEXT_MARGINS.contains(&margins.points())
        {
            return Err(tr("custom-text-margins").to_string());
        }
        if let Measured::Own(width) = self.reading_width
            && !Self::TEXT_WIDTHS.contains(&width.points())
        {
            return Err(tr("custom-text-width").to_string());
        }
        Ok(())
    }
}

pub(crate) type SettingsFile = shell::settings::SettingsFile<Settings>;

pub(crate) fn register_fonts(cx: &App) -> Result<()> {
    macro_rules! font_faces {
        ($($family:literal),+ $(,)?) => {
            [$(
                include_bytes!(concat!("../../../assets/fonts/", $family, "-Regular.ttf")).as_slice(),
                include_bytes!(concat!("../../../assets/fonts/", $family, "-Italic.ttf")).as_slice(),
                include_bytes!(concat!("../../../assets/fonts/", $family, "-Bold.ttf")).as_slice(),
                include_bytes!(concat!("../../../assets/fonts/", $family, "-BoldItalic.ttf")).as_slice(),
            )+ include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf").as_slice()]
        };
    }
    let fonts = font_faces!("Inter", "CourierPrime", "iAWriterMonoS", "JetBrainsMono",);
    cx.text_system().add_fonts(
        fonts
            .into_iter()
            .chain(folio_print::FONTS.iter().copied())
            .map(Cow::Borrowed)
            .collect(),
    )
}

pub(crate) use shell::recents::document_dialog_directory;
pub(crate) type Recent = shell::recents::Recent<crate::documents::FolioFiles>;

#[cfg(all(test, unix))]
mod permission_tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn a_new_document_is_not_private_and_an_existing_one_keeps_its_mode() {
        let folder = tempfile::tempdir().unwrap();
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let path = folder.path().join("Draft.folio");
        super::atomic_write(&path, b"one").unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o644
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        super::atomic_write(&path, b"two").unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[cfg(test)]
mod settings_tests {
    use super::{DocumentFont, ReadingWidth, Settings};
    use crate::workspace::Panel;
    use shell::panels::SidebarSide;
    use shell::settings::{InterfaceFont, InterfaceSize};

    #[test]
    fn typography_defaults_and_explicit_choices() {
        let chosen =
            Settings::parse(r#"{"editor-font":"times-new-roman","reading-width":"standard"}"#)
                .unwrap();
        assert!(chosen.editor_font == DocumentFont::TimesNewRoman);
        assert!(chosen.reading_width == ReadingWidth::Standard);
        let other = Settings::parse(r#"{"editor-font":"plex"}"#).unwrap();
        assert!(other.editor_font == DocumentFont::Plex);
        let defaults = Settings::parse("{}").unwrap();
        assert!(defaults.editor_font == DocumentFont::Page);
        assert!(defaults.reading_width == ReadingWidth::Page);
        assert!(defaults.interface.interface_font == InterfaceFont::Inter);
        assert!(defaults.interface.interface_size == InterfaceSize::Standard);
        assert!(defaults.plain_text_font == DocumentFont::JetBrains);
        assert_eq!(defaults.rich_text_line_spacing, None);
        assert_eq!(defaults.plain_text_line_spacing, 1.5);
        assert!(Settings::parse(r#"{"plain-text-font":"times-new-roman"}"#).is_err());
    }

    #[test]
    fn line_spacing_accepts_numeric_ratios_in_range() {
        let settings =
            Settings::parse(r#"{"rich-text-line-spacing":0.8,"plain-text-line-spacing":3}"#)
                .unwrap();
        assert_eq!(settings.rich_text_line_spacing, Some(0.8));
        assert_eq!(settings.plain_text_line_spacing, 3.0);
        for invalid in [
            r#"{"rich-text-line-spacing":0.79}"#,
            r#"{"plain-text-line-spacing":3.01}"#,
            r#"{"rich-text-line-spacing":"1.4"}"#,
        ] {
            assert!(Settings::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn custom_spacing_round_trips_at_full_precision() {
        let settings = Settings::parse(r#"{"rich-text-line-spacing":1.9999999999999998}"#).unwrap();
        assert_eq!(settings.rich_text_line_spacing, Some(1.9999999999999998));
        assert_eq!(
            super::rich_spacing_label(settings.rich_text_line_spacing).as_str(),
            "Custom (1.9999999999999998)",
        );
        assert!(Settings::parse(&serde_json::to_string(&settings).unwrap()).unwrap() == settings);
    }

    #[test]
    fn the_text_zoom_is_remembered_within_its_range() {
        assert_eq!(Settings::parse("{}").unwrap().text_zoom, 100);
        let settings = Settings::parse(r#"{"text-zoom":130}"#).unwrap();
        assert_eq!(settings.text_zoom, 130);
        assert_eq!(serde_json::to_value(settings).unwrap()["text-zoom"], 130);
        assert!(Settings::parse(r#"{"text-zoom":40}"#).is_err());
        assert!(Settings::parse(r#"{"text-zoom":210}"#).is_err());
    }

    #[test]
    fn text_width_settings_round_trip_and_default_missing_values() {
        let initial =
            Settings::parse(r#"{"editor-font":"inter","reading-width":"narrow"}"#).unwrap();
        assert!(initial.reading_width == ReadingWidth::Narrow);
        assert!(initial.editor.highlight_occurrences);
        assert!(Settings::parse("{}").unwrap().reading_width == ReadingWidth::Page);
        for width in ReadingWidth::ALL {
            let settings = Settings {
                reading_width: (*width).into(),
                ..initial.clone()
            };
            let saved = serde_json::to_string(&settings).unwrap();
            assert!(Settings::parse(&saved).unwrap() == settings);
        }
    }

    #[test]
    fn a_length_of_the_users_own_is_kept_as_written() {
        let json = r#"{"page-margins":"2.5 cm","reading-width":"6 in"}"#;
        let settings = Settings::parse(json).unwrap();
        assert_eq!(settings.page_margins.label().as_str(), "2.5 cm");
        let width = settings.reading_width.pixels(ReadingWidth::width);
        assert_eq!(width, Some(576.));
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["page-margins"], "2.5 cm");
        assert_eq!(saved["reading-width"], "6 in");
        for wrong in [
            r#"{"page-margins":"9 cm"}"#,
            r#"{"page-margins":"2.5"}"#,
            r#"{"reading-width":"1 cm"}"#,
        ] {
            assert!(Settings::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn sidebar_settings_round_trip_and_default_missing_values() {
        let defaults = Settings::parse("{}").unwrap();
        assert!(defaults.panels.visible(Panel::Explorer));
        assert!(!defaults.panels.open(SidebarSide::Right));
        assert_eq!(
            defaults.panels.shown(SidebarSide::Right),
            Some(Panel::Outline)
        );

        let partial =
            Settings::parse(r#"{"panels":{"left":{"shown":"search"},"right":{"shown":"review"}}}"#)
                .unwrap();
        assert!(partial.panels.visible(Panel::Search));
        assert!(!partial.panels.open(SidebarSide::Right));
        assert_eq!(
            partial.panels.shown(SidebarSide::Right),
            Some(Panel::Review)
        );

        let settings = Settings::parse(
            r#"{"panels":{"left":{"open":false,"shown":"search"},"right":{"open":true,"shown":"review"}},"sidebar-widths":{"left":280,"right":320}}"#,
        )
        .unwrap();
        assert!(!settings.panels.open(SidebarSide::Left));
        assert_eq!(
            settings.panels.shown(SidebarSide::Left),
            Some(Panel::Search)
        );
        assert!(settings.panels.open(SidebarSide::Right));
        assert_eq!(
            settings.panels.shown(SidebarSide::Right),
            Some(Panel::Review)
        );
        assert_eq!(settings.sidebar_widths.left, 280);
        assert_eq!(settings.sidebar_widths.right, 320);
        assert!(Settings::parse(&serde_json::to_string(&settings).unwrap()).unwrap() == settings);
    }

    #[test]
    fn page_measure_matches_a4_letter_and_zoom() {
        let fields = |json: &str| folio_format::Fields::from_json(json.as_bytes()).unwrap();
        let a4 = fields("{}");
        let letter = fields(r#"{"paper": "letter"}"#);
        let compact_letter = fields(r#"{"paper": "letter", "margins": "compact"}"#);
        let upright = folio_format::OwnPages::default();
        let sideways = folio_format::OwnPages {
            landscape: true,
            ..upright
        };
        let a4_measure = ReadingWidth::page_measure(&a4, upright, 1.);
        assert!((a4_measure - 601.7008).abs() < 0.001);
        assert_eq!(ReadingWidth::page_measure(&letter, upright, 1.), 624.);
        assert_eq!(ReadingWidth::page_measure(&letter, upright, 1.5), 936.);
        assert_eq!(ReadingWidth::page_measure(&letter, sideways, 1.), 864.);
        assert_eq!(
            ReadingWidth::page_measure(&compact_letter, upright, 1.),
            720.
        );

        let narrow = ReadingWidth::Narrow.width().unwrap();
        let standard = ReadingWidth::Standard.width().unwrap();
        let wide = ReadingWidth::Wide.width().unwrap();
        assert!(narrow < a4_measure && a4_measure < standard && standard < wide);
        assert!(ReadingWidth::FitWindow.width().is_none());
    }
}
