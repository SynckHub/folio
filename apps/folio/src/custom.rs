//! A value the user writes, when none of those in a menu fits.
use folio_format::{
    Fields, Length, PageFont, Side,
    commands::{LookChange, look_state},
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::*,
    *,
};

use crate::{
    document_view::DocumentView,
    explorer::properties,
    l10n::{key, tr},
    preferences::{Measured, Settings},
    slides::ThingMenu,
    workspace::{Overlay, Workspace},
};

/// What the value is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Custom {
    /// The margins, width, size and line spacing of the text while it is edited.
    TextMargins,
    TextWidth,
    RichTextSize,
    PlainTextSize,
    RichTextSpacing,
    PlainTextSpacing,
    TextZoom,
    /// The colour of the selected text.
    TextColor,
    /// Its font.
    TextFont,
    /// A page setup field.
    Page(&'static str),
    /// The margin of the output at one side.
    Margin(Side),
    /// A word of how all slides look.
    Slides(&'static str),
    /// How thick the lines of the chosen things of a slide are.
    Thickness,
    /// The link to a folio that several people edit.
    Room,
}

impl Custom {
    pub fn title(self) -> SharedString {
        tr(match self {
            Self::TextMargins => key("page-margins"),
            Self::TextWidth => key("page-width"),
            Self::RichTextSize | Self::PlainTextSize => key("rich-text-size"),
            Self::RichTextSpacing | Self::PlainTextSpacing => key("rich-text-spacing"),
            Self::TextZoom => key("text-zoom"),
            Self::TextColor => key("text-color"),
            Self::TextFont => key("properties-font"),
            Self::Page(field) => properties::page_label(field).expect("a page setup field"),
            Self::Margin(_) => key("properties-margins"),
            Self::Slides("footer") => key("slides-footer"),
            Self::Slides("stamp") => key("slides-stamp"),
            Self::Slides(_) => key("slides-accent"),
            Self::Thickness => key("slides-thickness"),
            Self::Room => key("open-shared"),
        })
    }

    /// The value it has now, when it is one that can be written.
    fn current(self, settings: &Settings, fields: &Fields) -> Option<String> {
        match self {
            Self::TextMargins => settings.page_margins.own().map(|own| own.to_string()),
            Self::TextWidth => settings.reading_width.own().map(|own| own.to_string()),
            Self::RichTextSize => settings.rich_text_size.map(|size| size.to_string()),
            Self::PlainTextSize => Some(settings.plain_text_size.to_string()),
            Self::RichTextSpacing => settings
                .rich_text_line_spacing
                .map(|spacing| spacing.to_string()),
            Self::PlainTextSpacing => Some(settings.plain_text_line_spacing.to_string()),
            Self::TextZoom => Some(settings.text_zoom.to_string()),
            Self::TextColor | Self::TextFont | Self::Slides(_) | Self::Thickness | Self::Room => {
                None
            }
            // Without a footer of its own a page has its number.
            Self::Page("footer") => Some(fields.value("footer").unwrap_or("{{page}}").to_owned()),
            Self::Page(field) => properties::written(field, fields.value(field)?, fields),
            Self::Margin(side) => Some(margin_at(fields, side)),
        }
    }

    /// The values there can be.
    pub fn hint(self) -> SharedString {
        tr(match self {
            Self::TextMargins => key("custom-text-margins"),
            Self::TextWidth => key("custom-text-width"),
            Self::RichTextSize | Self::PlainTextSize => key("custom-text-size"),
            Self::RichTextSpacing | Self::PlainTextSpacing => key("custom-text-spacing"),
            Self::TextZoom => key("custom-text-zoom"),
            Self::TextColor => key("custom-text-color"),
            Self::TextFont => key("custom-font"),
            Self::Page(field) => properties::written_hint(field).expect("a field to write"),
            Self::Margin(_) => key("custom-margin"),
            Self::Slides("footer") => key("slides-footer-hint"),
            Self::Slides("stamp") => key("slides-stamp-hint"),
            Self::Slides(_) => key("custom-text-color"),
            Self::Thickness => key("custom-thickness"),
            Self::Room => key("open-shared-hint"),
        })
    }
}

/// The margin of the output at one side, as it is written.
pub(crate) fn margin_at(fields: &Fields, side: Side) -> String {
    let points = fields.margins().unwrap_or_default().points(side);
    Length::from_points(points, fields.length_unit()).to_string()
}

/// The name of that side. Paper printed on both sides has no left and right.
pub(crate) fn side_label(fields: &Fields, side: Side) -> SharedString {
    tr(match side {
        Side::Top => key("margin-top"),
        Side::Bottom => key("margin-bottom"),
        Side::Left if fields.two_sided() => key("margin-inside"),
        Side::Right if fields.two_sided() => key("margin-outside"),
        Side::Left => key("margin-left"),
        Side::Right => key("margin-right"),
    })
}

impl Workspace {
    pub(crate) fn open_custom(
        &mut self,
        custom: Custom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.tabs.active().cloned();
        let fields = Self::custom_fields(tab.as_ref(), cx);
        let current = match (custom, &tab) {
            (Custom::TextColor, Some(tab)) => {
                let view = tab.read(cx);
                let state = look_state(view.text_target().0, &view.format_selections(cx));
                state.color.flatten().map(|color| color.to_string())
            }
            (Custom::TextFont, Some(tab)) => {
                let view = tab.read(cx);
                let state = look_state(view.text_target().0, &view.format_selections(cx));
                state.font.flatten().map(|font| font.name().to_owned())
            }
            (Custom::Slides(word), Some(tab)) => tab.read(cx).slides_look_value(word),
            _ => custom.current(cx.global::<Settings>(), &fields),
        };
        let input =
            cx.new(|cx| InputState::new(window, cx).default_value(current.unwrap_or_default()));
        let subscription = cx.subscribe_in(&input, window, |workspace, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                workspace.confirm_custom(window, cx);
            }
        });
        self.remember_overlay_focus(window, cx);
        input.focus_handle(cx).focus(window, cx);
        let settings = match self.overlay.take() {
            Some(Overlay::Settings(view)) => Some(view),
            _ => None,
        };
        self.overlay = Some(Overlay::Custom {
            custom,
            input,
            tab,
            settings,
            invalid: false,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn custom_fields(tab: Option<&Entity<DocumentView>>, cx: &App) -> Fields {
        tab.map_or_else(Fields::default, |tab| tab.read(cx).page_fields(cx))
    }

    pub(crate) fn confirm_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Custom {
            custom, input, tab, ..
        }) = &self.overlay
        else {
            return;
        };
        let (custom, tab) = (*custom, tab.clone());
        let text = input.read(cx).value();
        let fields = Self::custom_fields(tab.as_ref(), cx);
        let done = match custom {
            Custom::TextMargins | Custom::TextWidth => {
                let range = match custom {
                    Custom::TextMargins => Settings::TEXT_MARGINS,
                    _ => Settings::TEXT_WIDTHS,
                };
                Length::read(&text, Some(fields.length_unit()))
                    .filter(|length| range.contains(&length.points()))
                    .map(|length| {
                        self.change_settings(
                            |settings| match custom {
                                Custom::TextMargins => {
                                    settings.page_margins = Measured::Own(length)
                                }
                                _ => settings.reading_width = Measured::Own(length),
                            },
                            window,
                            cx,
                        )
                    })
            }
            Custom::RichTextSize | Custom::PlainTextSize => {
                let text = text.trim().trim_end_matches("pt").trim_end();
                let size: Option<f64> = text.replace(',', ".").parse().ok();
                size.filter(|size| Settings::TEXT_SIZES.contains(size))
                    .map(|size| {
                        self.change_settings(
                            |settings| {
                                if custom == Custom::PlainTextSize {
                                    settings.plain_text_size = size;
                                } else {
                                    settings.rich_text_size = Some(size);
                                }
                            },
                            window,
                            cx,
                        )
                    })
            }
            Custom::RichTextSpacing | Custom::PlainTextSpacing => {
                let spacing: Option<f64> = text.trim().replace(',', ".").parse().ok();
                spacing
                    .filter(|spacing| Settings::LINE_SPACINGS.contains(spacing))
                    .map(|spacing| {
                        self.change_settings(
                            |settings| {
                                if custom == Custom::PlainTextSpacing {
                                    settings.plain_text_line_spacing = spacing;
                                } else {
                                    settings.rich_text_line_spacing = Some(spacing);
                                }
                            },
                            window,
                            cx,
                        )
                    })
            }
            Custom::TextZoom => {
                let zoom: Option<u16> = text.trim().trim_end_matches('%').trim_end().parse().ok();
                zoom.filter(|zoom| Settings::TEXT_ZOOM.contains(zoom))
                    .map(|zoom| self.change_settings(|s| s.text_zoom = zoom, window, cx))
            }
            Custom::TextColor => tab
                .zip(properties::written_color(&text))
                .map(|(tab, color)| {
                    tab.update(cx, |tab, cx| {
                        tab.set_look(LookChange::Color(Some(color)), window, cx);
                    });
                }),
            Custom::TextFont => tab
                .zip(PageFont::from_name(text.trim()))
                .map(|(tab, font)| {
                    tab.update(cx, |tab, cx| {
                        tab.set_look(LookChange::Font(Some(font)), window, cx);
                    });
                }),
            Custom::Room => folio_join::Link::parse(&text).map(|link| {
                self.join(link, window, cx);
            }),
            Custom::Thickness => {
                let number = text
                    .trim()
                    .trim_end_matches("pt")
                    .trim_end()
                    .replace(',', ".");
                let points: Option<f32> = number.parse().ok();
                let points = points.filter(|points| (0.25..=50.).contains(points));
                tab.zip(points).map(|(tab, points)| {
                    tab.update(cx, |tab, cx| {
                        let points = points.to_string();
                        tab.choose_in_menu(ThingMenu::Thickness, Some(&points), window, cx);
                    });
                })
            }
            Custom::Slides(word) => {
                let value = match word {
                    "accent" => properties::written_color(&text).map(|color| color.to_string()),
                    _ => Some(text.trim().to_owned()),
                };
                tab.zip(value).map(|(tab, value)| {
                    tab.update(cx, |tab, cx| {
                        tab.set_slides_look(word, Some(&value), window, cx);
                    });
                })
            }
            Custom::Margin(side) => {
                let length = Length::read(&text, Some(fields.length_unit()))
                    .filter(|length| Fields::MARGINS.contains(&length.points()));
                tab.zip(length).map(|(_, length)| {
                    let margins = fields.margins().unwrap_or_default().with(side, length);
                    self.set_page_setup("margins", &margins.to_string(), window, cx);
                })
            }
            Custom::Page(field) => {
                tab.zip(properties::written(field, &text, &fields))
                    .map(|(tab, value)| {
                        self.set_page_setup(field, &value, window, cx);
                        // The text itself has no header or footer.
                        let margin = matches!(field, "header" | "footer");
                        if margin && tab.read(cx).output_place(cx).is_none() {
                            self.status = Some(tr("header-in-output"));
                        }
                    })
            }
        };
        if done.is_some() {
            self.dismiss_overlay(window, cx);
        } else if let Some(Overlay::Custom { invalid, .. }) = &mut self.overlay {
            *invalid = true;
            cx.notify();
        }
    }
}
