use std::{ops::Range, sync::Arc};

use folio_format::{
    HouseStyle, PageFont, RunningLine, RunningText, Script, TAB_STOP, TabAlignment, TabFill,
    TabStop, TextStyle,
};
use hypher::Lang;
use parley::{
    Alignment, FontContext, FontFamily, FontFamilyName, FontFeatures, FontStyle, FontWeight,
    IndentOptions, InlineBox, InlineBoxKind, Layout, LayoutContext, LineHeight, OverflowWrap,
    PositionedLayoutItem, StyleProperty, TextWrapMode, VerticalAlign, fontique::Blob,
};

use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Diagnostic, DiagnosticKind, Rect, SourceRange, TextCluster, TextLine, pictures::Picture,
};

// Sizes are for 12-point body text. The house style scales them.
pub(crate) const BODY_SIZE: f32 = 12.;
pub(crate) const LINE_HEIGHT: f32 = HouseStyle::LINE_HEIGHT;
pub(crate) const INDENT: f32 = HouseStyle::INDENT;
/// How large a small capital is beside the others.
pub(crate) const SMALL_CAPITAL: f32 = 0.8;
pub(crate) const NOTE_SIZE: f32 = 10.;
const DISCRETIONARY_HYPHEN: char = '\u{ad}';
const WATERMARK_SIZE: f32 = 120.;
pub const CODE_FONT: &str = "IBM Plex Mono";
/// Raised and lowered letters are this much of the others.
const SCRIPT_SIZE: f32 = 0.7;

macro_rules! faces {
    ($($family:literal),+ $(,)?) => {
        &[$(
            include_bytes!(concat!("../../../assets/fonts/", $family, "-Regular.ttf")),
            include_bytes!(concat!("../../../assets/fonts/", $family, "-Bold.ttf")),
            include_bytes!(concat!("../../../assets/fonts/", $family, "-Italic.ttf")),
            include_bytes!(concat!("../../../assets/fonts/", $family, "-BoldItalic.ttf")),
        )+]
    };
}

pub(crate) const FONTS: &[&[u8]] = faces!(
    "LiberationSerif",
    "LiberationSans",
    "Carlito",
    "Caladea",
    "LiberationMono",
    "EBGaramond",
    "Gelasio",
    "SourceSerif4",
    "IBMPlexMono",
);

/// The font of the sheets, as on the screen.
const SHEET_FONTS: &[&[u8]] = &[
    include_bytes!("../../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../../../assets/fonts/Inter-Italic.ttf"),
    include_bytes!("../../../assets/fonts/Inter-BoldItalic.ttf"),
];

/// How the text of a cell of a sheet looks. Its size is not that of the house style.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellText<'a> {
    pub family: &'a str,
    pub size: f32,
    pub line_height: f32,
    pub alignment: Alignment,
    pub style: TextStyle,
    pub link: Option<usize>,
}

/// `name`, and what stands in for a sign it does not have, such as ☐. The
/// system's own choice covers other scripts, but not signs.
fn family(name: &'static str) -> StyleProperty<'static, Brush> {
    families([name])
}

/// One of the computer, and the one of ours that is most like it.
fn font(font: PageFont) -> StyleProperty<'static, Brush> {
    match font {
        PageFont::Named(name) => families([name, font.family()]),
        _ => family(font.family()),
    }
}

fn families<const N: usize>(names: [&'static str; N]) -> StyleProperty<'static, Brush> {
    static SIGNS: [&str; 3] = ["Source Serif 4", "Apple Symbols", "Segoe UI Symbol"];
    let names = names.into_iter().chain(SIGNS);
    StyleProperty::FontFamily(FontFamily::List(
        names.map(FontFamilyName::named).collect::<Vec<_>>().into(),
    ))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Brush {
    pub style: TextStyle,
    pub link: Option<usize>,
    pub note: Option<usize>,
    pub error: bool,
    /// Small letters that are drawn as small capitals.
    pub is_small: bool,
    /// Which of its pictures stands here.
    pub picture: Option<usize>,
}

/// What holds the place of a picture in a text.
pub(crate) const PICTURE: &str = "\u{fffc}";

/// A picture among the words of a line, on which it stands as a letter does. In points.
#[derive(Clone)]
pub(crate) struct LinePicture {
    pub image: Picture,
    pub width: f32,
    pub height: f32,
}

struct Span {
    display: Range<usize>,
    source: Range<usize>,
    exact: bool,
    brush: Brush,
}

pub(crate) struct Text {
    pub text: String,
    source: SourceRange,
    spans: Vec<Span>,
    pub prefix_end: usize,
    pub pictures: Vec<LinePicture>,
}

impl Text {
    pub fn new(source: SourceRange) -> Self {
        Self {
            text: String::new(),
            source,
            spans: Vec::new(),
            prefix_end: 0,
            pictures: Vec::new(),
        }
    }

    pub fn push(&mut self, text: &str, source: Range<usize>, exact: bool, brush: Brush) {
        if !text.is_empty() {
            let start = self.text.len();
            self.text.push_str(text);
            self.spans.push(Span {
                display: start..self.text.len(),
                source,
                exact,
                brush,
            });
        }
    }

    /// The same with its small letters as small capitals, if the text has them.
    pub fn push_words(&mut self, text: &str, source: Range<usize>, exact: bool, brush: Brush) {
        if !brush.style.look.small_caps {
            return self.push(text, source, exact, brush);
        }
        let is_small = |ch: char| ch.is_lowercase();
        let mut start = 0;
        while start < text.len() {
            let rest = &text[start..];
            let small = rest.starts_with(is_small);
            let length = rest.find(|ch| is_small(ch) != small).unwrap_or(rest.len());
            let part = &rest[..length];
            let at = match exact {
                true => source.start + start..source.start + start + length,
                false => source.clone(),
            };
            start += length;
            if !small {
                self.push(part, at, exact, brush);
                continue;
            }
            let brush = Brush {
                is_small: true,
                ..brush
            };
            // Each letter keeps its place where its capital has another length.
            if part.is_ascii() {
                self.push(&part.to_ascii_uppercase(), at, exact, brush);
                continue;
            }
            for (offset, letter) in part.char_indices() {
                let from = at.start + offset;
                let at = match exact {
                    true => from..from + letter.len_utf8(),
                    false => at.clone(),
                };
                self.push(&letter.to_uppercase().to_string(), at, false, brush);
            }
        }
    }

    /// Insert layout-only glyphs at source boundaries, retaining the adjacent style.
    fn with_marks(&self, marks: &[usize], mark: char) -> Self {
        let mut output = Self::new(self.source.clone());
        output.prefix_end = self.prefix_end;
        output.pictures = self.pictures.clone();
        let mut marks = marks.iter().copied().peekable();
        let mut buffer = [0; 4];
        let mark = mark.encode_utf8(&mut buffer);
        for span in &self.spans {
            let mut start = span.display.start;
            while let Some(at) = marks.next_if(|at| *at <= span.display.end) {
                let left = self.source(start..at).bytes;
                let anchor = left.end;
                output.push(&self.text[start..at], left, span.exact, span.brush);
                output.push(mark, anchor..anchor, false, span.brush);
                start = at;
            }
            if start < span.display.end {
                output.push(
                    &self.text[start..span.display.end],
                    self.source(start..span.display.end).bytes,
                    span.exact,
                    span.brush,
                );
            }
        }
        output
    }

    /// Where words can be divided. Each is of its own language, or of this one.
    fn hyphenation_points(&self, usual: Option<Lang>) -> Vec<usize> {
        let mut points = Vec::new();
        let mut next_span = 0;
        for (start, word) in self.text.unicode_word_indices() {
            if start < self.prefix_end || !word.chars().all(char::is_alphabetic) {
                continue;
            }
            let end = start + word.len();
            next_span += self.spans[next_span..].partition_point(|span| span.display.end <= start);
            if self.spans[next_span..]
                .iter()
                .take_while(|span| span.display.start < end)
                .any(|span| {
                    span.brush.style.code || span.brush.link.is_some() || span.brush.note.is_some()
                })
            {
                continue;
            }
            let own = self.spans[next_span].brush.style.look.language;
            let Some(language) = own.map_or(usual, |own| own.tag().and_then(patterns)) else {
                continue;
            };
            let mut at = start;
            for syllable in hypher::hyphenate(word, language) {
                at += syllable.len();
                if at < end {
                    points.push(at);
                }
            }
        }
        points
    }

    fn source(&self, range: Range<usize>) -> SourceRange {
        let start = self
            .spans
            .partition_point(|span| span.display.end <= range.start);
        let end = self
            .spans
            .partition_point(|span| span.display.start < range.end);
        let Some(spans) = self.spans.get(start..end).filter(|spans| !spans.is_empty()) else {
            let byte = self.spans.get(start).map_or_else(
                || {
                    self.spans
                        .last()
                        .map_or(self.source.bytes.start, |span| span.source.end)
                },
                |span| span.source.start,
            );
            return SourceRange {
                part: self.source.part.clone(),
                bytes: byte..byte,
            };
        };
        let first = &spans[0];
        let last = &spans[spans.len() - 1];
        let start = if first.exact {
            first.source.start + range.start.saturating_sub(first.display.start)
        } else {
            first.source.start
        };
        let end = if last.exact {
            last.source.end - last.display.end.saturating_sub(range.end)
        } else {
            last.source.end
        };
        SourceRange {
            part: self.source.part.clone(),
            bytes: start..end,
        }
    }
}

pub(crate) struct Shaped {
    pub text: String,
    pub layout: Layout<Brush>,
    pub lines: Vec<TextLine>,
    pub notes: Vec<Vec<usize>>,
    /// What fills the way of a tab in each line, from where and to where.
    pub leaders: Vec<Vec<(f32, f32, TabFill)>>,
    spans: Vec<Span>,
    /// Where its bullet or its number ends.
    pub prefix_end: usize,
    pub size: f32,
    pub bold: bool,
    pub alignment: Alignment,
    /// From one line to the next, as a multiple of the size.
    pub line_spacing: f32,
    pictures: Vec<LinePicture>,
}

impl Shaped {
    /// The parts of its text that look alike, in order.
    pub fn brushes(&self) -> impl Iterator<Item = (Range<usize>, Brush)> {
        let spans = self.spans.iter();
        spans.map(|span| (span.display.clone(), span.brush))
    }

    /// How wide its bullet or its number is.
    pub fn hanging(&self) -> f32 {
        let runs = self.layout.get(0).into_iter().flat_map(|line| line.runs());
        let clusters = runs.flat_map(|run| run.visual_clusters());
        clusters
            .filter(|cluster| cluster.text_range().start < self.prefix_end)
            .map(|cluster| cluster.advance())
            .sum()
    }

    /// The pictures in a line, each with its place from the top of the line.
    pub fn pictures(&self, line: usize) -> impl Iterator<Item = (&LinePicture, f32, f32)> {
        let line = self.layout.get(line).unwrap();
        let top = line.metrics().block_min_coord;
        line.items().filter_map(move |item| match item {
            PositionedLayoutItem::InlineBox(place) => {
                let picture = &self.pictures[place.id as usize];
                Some((picture, place.x, place.y - top))
            }
            PositionedLayoutItem::GlyphRun(_) => None,
        })
    }

    /// How far below the top of a line its letters stand.
    pub fn baseline(&self, line: usize) -> f32 {
        let line = self.layout.get(line).unwrap();
        let metrics = line.metrics();
        metrics.baseline - metrics.block_min_coord
    }
}

pub(crate) struct Shaper {
    fonts: FontContext,
    context: LayoutContext<Brush>,
    language: Option<Lang>,
    divides_words: bool,
    style: HouseStyle,
}

/// Where the first line of a text starts, beside the others.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Indent {
    /// The others start where its bullet or its number ends.
    #[default]
    Prefix,
    /// This much further.
    First(f32),
    /// The others this much further, as do the words after a number.
    Others(f32),
}

/// Room at the sides that something else takes, from here to there down the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Zone {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Typography<'a> {
    pub size: f32,
    pub bold: bool,
    /// Notes and running text stay single spaced.
    pub single: bool,
    pub alignment: Alignment,
    pub indent: Indent,
    /// Its own, instead of that of the house style.
    pub line_spacing: Option<f32>,
    pub tabs: &'a [TabStop],
    pub zones: &'a [Zone],
}

impl Default for Typography<'_> {
    fn default() -> Self {
        Self {
            size: BODY_SIZE,
            bold: false,
            single: false,
            alignment: Alignment::Start,
            indent: Indent::Prefix,
            line_spacing: None,
            tabs: &[],
            zones: &[],
        }
    }
}

/// How a language divides its words, if that is known.
fn patterns(tag: &str) -> Option<Lang> {
    let code = folio_format::language_code(tag).to_ascii_lowercase();
    Lang::from_iso(code.as_bytes().try_into().ok()?)
}

/// How much higher the letters stand, for each of their size.
fn shift(script: Script) -> Option<f32> {
    match script {
        Script::Super => Some(0.33),
        Script::Sub => Some(-0.2),
        Script::Normal => None,
    }
}

impl Shaper {
    pub fn style(&self) -> &HouseStyle {
        &self.style
    }

    /// Words are not divided at the end of a line.
    pub fn keep_words_whole(&mut self) {
        self.divides_words = false;
    }

    pub fn set_style(&mut self, style: HouseStyle) {
        self.style = style;
    }

    /// Whether the computer has a font by this name.
    pub fn has_font(&mut self, name: &str) -> bool {
        self.fonts.collection.family_id(name).is_some()
    }

    pub fn new(language: &str, style: HouseStyle) -> Self {
        thread_local! {
            static FONTS_CONTEXT: FontContext = {
                let mut fonts = FontContext::new();
                for &face in FONTS.iter().chain(SHEET_FONTS) {
                    fonts.collection.register_fonts(Blob::new(Arc::new(face)), None);
                }
                fonts
            };
        }
        Self {
            fonts: FONTS_CONTEXT.with(Clone::clone),
            context: LayoutContext::new(),
            language: patterns(language.trim()),
            divides_words: true,
            style,
        }
    }

    fn size(&self, typography: Typography) -> f32 {
        typography.size * self.style.size / BODY_SIZE
    }

    /// The height of one line of body text.
    pub fn line_height(&self) -> f32 {
        crate::line_height(self.style)
    }

    /// The width kept free for page numbers in the table of contents.
    pub fn page_number_room(&self) -> f32 {
        self.style.size * 3.
    }

    /// A page number at the right of `width`, after dots that fill the line.
    pub fn contents_number(
        &mut self,
        page: usize,
        width: f32,
        source: &SourceRange,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Shaped {
        let text = |dots: usize| {
            let mut text = Text::new(source.clone());
            let label = format!("{} {page}", " .".repeat(dots));
            text.push(&label, source.bytes.clone(), false, Brush::default());
            text
        };
        let typography = Typography {
            alignment: Alignment::Right,
            ..Typography::default()
        };
        let bare = self.measure(&text(0), typography);
        let dots = self.measure(&text(10), typography) - bare;
        let count = ((width - bare) / (dots / 10.) - 0.1).max(0.) as usize;
        self.shape(text(count), width, typography, diagnostics)
    }

    /// The number of a line, at a size in points of its own.
    pub fn line_number(
        &mut self,
        number: &str,
        size: f32,
        source: &SourceRange,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Shaped {
        let mut text = Text::new(source.clone());
        text.push(number, source.bytes.clone(), false, Brush::default());
        let typography = Typography {
            size: size * BODY_SIZE / self.style.size,
            single: true,
            ..Typography::default()
        };
        self.shape(text, f32::MAX, typography, diagnostics)
    }

    pub fn measure(&mut self, text: &Text, typography: Typography) -> f32 {
        let (mut layout, _) = self.build_layout(text, typography, None);
        layout.break_all_lines(None);
        layout.full_width()
    }

    fn line_spacing(&self, typography: Typography) -> f32 {
        let own = typography.line_spacing.unwrap_or(self.style.line_spacing);
        LINE_HEIGHT * if typography.single { 1. } else { own }
    }

    /// The text, and what fills the way of each of its tabs.
    fn build_layout(
        &mut self,
        text: &Text,
        typography: Typography,
        width: Option<f32>,
    ) -> (Layout<Brush>, Vec<Option<TabFill>>) {
        let hanging = match typography.indent {
            Indent::Others(room) => room,
            _ => 0.,
        };
        let is_tab = |at: &Range<usize>| text.text[at.clone()] == *"\t";
        // Fonts have no tab, and Parley has no tab stops: a tab is a space that
        // reaches the next stop from where the text before it ends.
        // Every tab is one stop wide at first, so that both layouts shape alike.
        let tabs = text.text.match_indices('\t');
        let mut gaps: Vec<_> = tabs
            .map(|(at, tab)| (at..at + tab.len(), TAB_STOP))
            .collect();
        if hanging > 0. && text.prefix_end > 0 {
            gaps.insert(0, (text.prefix_end - 1..text.prefix_end, TAB_STOP));
        }
        if gaps.is_empty() {
            return (self.build(text, typography, &[]), Vec::new());
        }
        let mut layout = self.build(text, typography, &gaps);
        layout.break_all_lines(None);
        // Where its text starts is a stop too.
        let stops = typography.tabs.iter().map(|stop| TabStop {
            at: stop.at,
            ..*stop
        });
        let mut stops: Vec<_> = stops
            .map(|stop| (stop.at.points() + hanging, stop.alignment, stop.fill))
            .collect();
        if hanging > 0. {
            stops.push((hanging, TabAlignment::Left, None));
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let mut fills = Vec::new();
        let mut index = 0;
        for (number, line) in layout.lines().enumerate() {
            let clusters: Vec<_> = line
                .runs()
                .flat_map(|run| run.visual_clusters())
                .map(|cluster| (cluster.text_range(), cluster.advance()))
                .collect();
            let mut x = match typography.indent {
                Indent::First(more) if number == 0 => more,
                _ if number > 0 => hanging,
                _ => 0.,
            };
            for (at, (range, advance)) in clusters.iter().enumerate() {
                x += advance;
                let Some((gap, added)) = gaps.get_mut(index) else {
                    continue;
                };
                if gap != range {
                    continue;
                }
                index += 1;
                x -= TAB_STOP;
                if !is_tab(gap) {
                    *added = (hanging - x).max(0.);
                    x += *added;
                    continue;
                }
                let next = stops.iter().find(|(stop, ..)| *stop > x + 0.5);
                let (stop, alignment, fill) = next.copied().unwrap_or_else(|| {
                    let count = ((x - hanging) / TAB_STOP + 0.01).floor() + 1.;
                    (hanging + count * TAB_STOP, TabAlignment::Left, None)
                });
                // Something at the right edge that goes a little further stands at the edge.
                let stop = match (alignment, width) {
                    (TabAlignment::Left, _) | (_, None) => stop,
                    (_, Some(width)) => stop.min(width - 0.05),
                };
                let after = clusters[at + 1..]
                    .iter()
                    .take_while(|(range, _)| !is_tab(range))
                    .map(|(range, advance)| (&text.text[range.clone()], *advance));
                let before = match alignment {
                    TabAlignment::Left => 0.,
                    TabAlignment::Center => after.map(|(_, advance)| advance).sum::<f32>() / 2.,
                    TabAlignment::Right => after.map(|(_, advance)| advance).sum(),
                    TabAlignment::Decimal => {
                        let after: Vec<_> = after.collect();
                        let whole: String = after.iter().map(|(letter, _)| *letter).collect();
                        let mut left = folio_format::before_point(&whole);
                        let before = after.iter().take_while(|(letter, _)| {
                            let is_before = left > 0;
                            left = left.saturating_sub(letter.len());
                            is_before
                        });
                        before.map(|(_, advance)| advance).sum()
                    }
                };
                *added = (stop - x - before).max(0.);
                x += *added;
                fills.push(fill);
            }
        }
        (self.build(text, typography, &gaps), fills)
    }

    fn build(
        &mut self,
        text: &Text,
        typography: Typography,
        tabs: &[(Range<usize>, f32)],
    ) -> Layout<Brush> {
        let size = self.size(typography);
        let spacing = self.line_spacing(typography);
        // One byte for another, so every range stays where it was.
        let shown = text.text.replace('\t', " ");
        let mut builder = self
            .context
            .ranged_builder(&mut self.fonts, &shown, 1., true);
        builder.push_default(font(self.style.font));
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
            spacing,
        )));
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        if text.prefix_end > 0 {
            let body = &text.text[text.prefix_end..];
            let lead = text.text.len() - body.trim_start().len();
            builder.push(StyleProperty::TextWrapMode(TextWrapMode::NoWrap), 0..lead);
        }
        if typography.bold {
            builder.push_default(StyleProperty::FontWeight(FontWeight::BOLD));
        }
        for span in &text.spans {
            let style = span.brush.style;
            builder.push(StyleProperty::Brush(span.brush), span.display.clone());
            if let Some(own) = style.look.font {
                builder.push(font(own), span.display.clone());
            }
            if style.code {
                builder.push(family(CODE_FONT), span.display.clone());
            }
            let mut size = style.look.size.map_or(size, |size| size.points());
            if span.brush.is_small {
                size *= SMALL_CAPITAL;
            }
            if style.look.size.is_some() || span.brush.is_small {
                builder.push(StyleProperty::FontSize(size), span.display.clone());
            }
            if style.bold && !typography.bold {
                builder.push(
                    StyleProperty::FontWeight(FontWeight::BOLD),
                    span.display.clone(),
                );
            }
            if style.italic {
                builder.push(
                    StyleProperty::FontStyle(FontStyle::Italic),
                    span.display.clone(),
                );
            }
            if let Some(shift) = shift(style.script) {
                let small = StyleProperty::FontSize(size * SCRIPT_SIZE);
                builder.push(small, span.display.clone());
                builder.push(
                    StyleProperty::VerticalAlign(VerticalAlign::length(size * shift)),
                    span.display.clone(),
                );
            }
        }
        for span in &text.spans {
            if let Some(index) = span.brush.picture {
                let picture = &text.pictures[index];
                builder.push_inline_box(InlineBox {
                    id: index as u64,
                    kind: InlineBoxKind::InFlow,
                    index: span.display.start,
                    width: picture.width,
                    height: picture.height,
                    baseline: None,
                    vertical_align: VerticalAlign::BASELINE,
                });
            }
        }
        for (range, width) in tabs {
            builder.push(StyleProperty::LetterSpacing(*width), range.clone());
        }
        builder.build(&shown)
    }

    fn wrap(
        &mut self,
        text: &Text,
        width: f32,
        typography: Typography,
    ) -> (Layout<Brush>, Vec<Option<TabFill>>) {
        let (mut layout, fills) = self.build_layout(text, typography, Some(width));
        match typography.indent {
            Indent::Prefix if text.prefix_end > 0 => {
                layout.break_all_lines(None);
                let indent = layout
                    .get(0)
                    .into_iter()
                    .flat_map(|line| line.runs())
                    .flat_map(|run| run.visual_clusters())
                    .filter(|cluster| cluster.text_range().start < text.prefix_end)
                    .map(|cluster| cluster.advance())
                    .sum::<f32>();
                Self::indent(&mut layout, width, indent);
            }
            Indent::Prefix => {}
            Indent::First(more) => {
                layout.set_text_indent(more.min(width * 0.9), IndentOptions::default());
            }
            Indent::Others(room) => Self::indent(&mut layout, width * 2., room.min(width * 0.9)),
        }
        layout.set_alignment(typography.alignment, Default::default());
        if typography.zones.is_empty() {
            layout.break_all_lines(Some(width));
            return (layout, fills);
        }
        let height = self.size(typography) * self.line_spacing(typography);
        let mut breaker = layout.break_lines();
        breaker.state_mut().set_layout_max_advance(width);
        loop {
            let top = breaker.committed_y() as f32;
            let zones = typography.zones.iter();
            let beside = zones.filter(|zone| zone.top < top + height && zone.bottom > top);
            let (left, right) = beside.fold((0_f32, 0_f32), |(left, right), zone| {
                (left.max(zone.left), right.max(zone.right))
            });
            breaker.state_mut().set_line_x(left);
            let room = (width - left - right).max(1.);
            breaker.state_mut().set_line_max_advance(room);
            if breaker.break_next().is_none() {
                break;
            }
        }
        breaker.finish();
        (layout, fills)
    }

    fn indent(layout: &mut Layout<Brush>, width: f32, indent: f32) {
        layout.set_text_indent(
            indent.min(width / 2.),
            IndentOptions {
                each_line: false,
                hanging: true,
            },
        );
    }

    fn hyphenate(
        &mut self,
        text: &Text,
        width: f32,
        typography: Typography,
    ) -> Option<(Text, Layout<Brush>, Vec<Option<TabFill>>)> {
        let points = text.hyphenation_points(self.language);
        if points.is_empty() {
            return None;
        }
        // Parley breaks at a soft hyphen but does not draw it. Reserve room for
        // the visible hyphen, then shape again with only the hyphens it used.
        // Half an em covers the hyphen in all of the bundled serif faces.
        let probe_width = width - self.size(typography) * 0.5;
        let probe = text.with_marks(&points, DISCRETIONARY_HYPHEN);
        let (layout, _) = self.wrap(&probe, probe_width, typography);
        let candidates = points
            .iter()
            .enumerate()
            .map(|(index, at)| at + (index + 1) * DISCRETIONARY_HYPHEN.len_utf8());
        let mut candidates = candidates.enumerate().peekable();
        let mut chosen = Vec::new();
        let mut lengths = Vec::with_capacity(layout.len());
        for (index, line) in layout.lines().enumerate() {
            let range = line.text_range();
            let mut length = probe.text[range.clone()].chars().count();
            while let Some((point, end)) = candidates.next_if(|&(_, end)| end <= range.end) {
                if range.end == end && index + 1 < layout.len() {
                    chosen.push(points[point]);
                } else {
                    length -= 1;
                }
            }
            lengths.push(length as u32);
        }
        if chosen.is_empty() {
            return None;
        }
        let indent = |line| {
            layout
                .get(line)
                .map_or(0., |line: parley::Line<_>| line.metrics().indent)
        };
        let (first, others) = (indent(0), indent(1));
        let text = text.with_marks(&chosen, '-');
        let (mut layout, fills) = self.build_layout(&text, typography, Some(width));
        match first > 0. {
            true => layout.set_text_indent(first, IndentOptions::default()),
            false => Self::indent(&mut layout, width * 2., others),
        }
        layout.set_alignment(typography.alignment, Default::default());
        let mut breaker = layout.break_lines();
        breaker.state_mut().set_layout_max_advance(width);
        breaker.state_mut().set_line_max_advance(width);
        for &length in &lengths {
            breaker.break_next_with_length(length);
        }
        breaker.finish();
        // Re-shaping can join clusters that a probe's unprinted hyphens kept
        // apart. Keep Parley's ordinary wrapping if that changes the breaks.
        (layout.len() == lengths.len()
            && layout.lines().zip(lengths).all(|(line, length)| {
                text.text[line.text_range()].chars().count() == length as usize
            }))
        .then_some((text, layout, fills))
    }

    pub fn shape(
        &mut self,
        mut text: Text,
        width: f32,
        typography: Typography,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Shaped {
        // One that is wider than its line is made smaller.
        for picture in &mut text.pictures {
            let scale = (width / picture.width).min(1.);
            picture.width *= scale;
            picture.height *= scale;
        }
        let is_justified =
            typography.alignment == Alignment::Justify && typography.zones.is_empty();
        let justified = (is_justified && self.divides_words)
            .then(|| self.hyphenate(&text, width, typography))
            .flatten();
        let (text, layout, fills) = justified.unwrap_or_else(|| {
            let (layout, fills) = self.wrap(&text, width, typography);
            (text, layout, fills)
        });
        let line_spacing = self.line_spacing(typography);
        let typography = Typography {
            size: self.size(typography),
            ..typography
        };
        Self::shaped(text, layout, &fills, typography, line_spacing, diagnostics)
    }

    /// The text of a cell of a sheet, in one line if it has no width.
    pub fn cell(
        &mut self,
        text: &str,
        look: CellText<'_>,
        width: Option<f32>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Shaped {
        self.cell_of(&[(text, look.style)], look, width, diagnostics)
    }

    /// The same for one whose words do not all look the same.
    pub fn cell_of(
        &mut self,
        words: &[(&str, TextStyle)],
        look: CellText<'_>,
        width: Option<f32>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Shaped {
        let brush = Brush {
            style: look.style,
            link: look.link,
            ..Brush::default()
        };
        let source = SourceRange {
            part: None,
            bytes: 0..0,
        };
        let mut shown = Text::new(source);
        for (text, style) in words {
            let brush = Brush {
                style: *style,
                ..brush
            };
            shown.push(&text.replace('\t', " "), 0..0, false, brush);
        }
        let mut builder = self
            .context
            .ranged_builder(&mut self.fonts, &shown.text, 1., true);
        let signs = [
            "Inter",
            "Source Serif 4",
            "Apple Symbols",
            "Segoe UI Symbol",
        ];
        let names = std::iter::once(look.family).chain(signs);
        let names: Vec<_> = names.map(FontFamilyName::named).collect();
        builder.push_default(StyleProperty::FontFamily(FontFamily::List(names.into())));
        builder.push_default(StyleProperty::FontSize(look.size));
        builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(
            look.line_height,
        )));
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        // Figures of one width stand under each other.
        builder.push_default(StyleProperty::FontFeatures(FontFeatures::Source(
            "\"tnum\"".into(),
        )));
        builder.push_default(StyleProperty::Brush(brush));
        if look.style.bold {
            builder.push_default(StyleProperty::FontWeight(FontWeight::BOLD));
        }
        if look.style.italic {
            builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
        }
        for span in shown.spans.iter().filter(|span| span.brush != brush) {
            builder.push(StyleProperty::Brush(span.brush), span.display.clone());
            if span.brush.style.bold {
                let bold = StyleProperty::FontWeight(FontWeight::BOLD);
                builder.push(bold, span.display.clone());
            }
            if span.brush.style.italic {
                let italic = StyleProperty::FontStyle(FontStyle::Italic);
                builder.push(italic, span.display.clone());
            }
            if span.brush.style.code {
                builder.push(family(CODE_FONT), span.display.clone());
            }
            if let Some(shift) = shift(span.brush.style.script) {
                let small = StyleProperty::FontSize(look.size * SCRIPT_SIZE);
                builder.push(small, span.display.clone());
                let shift = VerticalAlign::length(look.size * shift);
                builder.push(StyleProperty::VerticalAlign(shift), span.display.clone());
            }
        }
        let mut layout = builder.build(&shown.text);
        layout.set_alignment(look.alignment, Default::default());
        layout.break_all_lines(width);
        let typography = Typography {
            size: look.size,
            bold: look.style.bold,
            alignment: look.alignment,
            ..Typography::default()
        };
        let line_spacing = look.line_height / look.size;
        Self::shaped(shown, layout, &[], typography, line_spacing, diagnostics)
    }

    /// The size is in points here.
    fn shaped(
        text: Text,
        layout: Layout<Brush>,
        fills: &[Option<TabFill>],
        typography: Typography,
        line_spacing: f32,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Shaped {
        let mut lines = Vec::with_capacity(layout.len());
        let mut notes = Vec::with_capacity(layout.len());
        let mut leaders = Vec::with_capacity(layout.len());
        let mut fills = fills.iter();
        for line in layout.lines() {
            let metrics = line.metrics();
            let range = line.text_range();
            let left = metrics.inline_min_coord + metrics.offset;
            let mut x = left;
            let mut clusters = Vec::new();
            let mut ways = Vec::new();
            for run in line.runs() {
                let mut cluster_left = x;
                for cluster in run.visual_clusters() {
                    let right = cluster_left + cluster.advance();
                    if !cluster.is_hard_line_break() {
                        let span = cluster.text_range();
                        let source = text.source(span.clone());
                        let label = &text.text[span];
                        if label == "\t"
                            && let Some(Some(fill)) = fills.next()
                        {
                            ways.push((cluster_left, right, *fill));
                        }
                        if !label
                            .chars()
                            .all(|ch| ch.is_control() || ch.is_whitespace())
                            && cluster.glyphs().any(|glyph| glyph.id == 0)
                        {
                            diagnostics.push(Diagnostic {
                                kind: DiagnosticKind::MissingGlyph(label.to_owned()),
                                source: source.clone(),
                            });
                        }
                        clusters.push(TextCluster {
                            source,
                            left: cluster_left,
                            right,
                            rtl: cluster.is_rtl(),
                        });
                    }
                    cluster_left = right;
                }
                x += run.advance();
            }
            let start = text
                .spans
                .partition_point(|span| span.display.end <= range.start);
            let line_notes = text.spans[start..]
                .iter()
                .take_while(|span| span.display.start < range.end)
                .filter_map(|span| span.brush.note)
                .collect();
            notes.push(line_notes);
            leaders.push(ways);
            lines.push(TextLine {
                text: text.text[range.clone()].trim_end_matches('\n').to_owned(),
                source: text.source(range),
                bounds: Rect {
                    left,
                    top: 0.,
                    width: x - left - metrics.hanging_advance,
                    height: metrics.line_height,
                },
                clusters,
            });
        }
        Shaped {
            text: text.text,
            layout,
            lines,
            notes,
            leaders,
            spans: text.spans,
            prefix_end: text.prefix_end,
            size: typography.size,
            bold: typography.bold,
            alignment: typography.alignment,
            line_spacing,
            pictures: text.pictures,
        }
    }

    /// One page's header or footer, with each part at its place in the text width.
    pub fn running(
        &mut self,
        line: &RunningLine,
        (page, pages): (usize, usize),
        width: f32,
        source: &SourceRange,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<(f32, Shaped)> {
        let [left, centre, right] = &line.parts;
        // Text wraps before it can reach its neighbour.
        let column = match (
            centre.is_empty(),
            left.is_empty() && right.is_empty(),
            left.is_empty() || right.is_empty(),
        ) {
            (false, true, _) | (true, _, true) => width,
            (true, _, false) => width / 2.,
            (false, false, _) => width / 3.,
        };
        let places = [
            (left, 0., Alignment::Left),
            (centre, (width - column) / 2., Alignment::Center),
            (right, width - column, Alignment::Right),
        ];
        places
            .into_iter()
            .filter(|(part, ..)| !part.is_empty())
            .map(|(part, x, alignment)| {
                let mut text = Text::new(source.clone());
                for piece in part {
                    let number;
                    let piece = match piece {
                        RunningText::Text(text) => text.as_str(),
                        RunningText::Page | RunningText::Pages => {
                            let value = if *piece == RunningText::Page {
                                page
                            } else {
                                pages
                            };
                            number = value.to_string();
                            &number
                        }
                    };
                    text.push(piece, source.bytes.clone(), false, Brush::default());
                }
                let typography = Typography {
                    size: self.style.running_size() * BODY_SIZE / self.style.size,
                    single: true,
                    alignment,
                    ..Typography::default()
                };
                (x, self.shape(text, column, typography, diagnostics))
            })
            .collect()
    }

    /// Large text on one line, with the scale that fits it to `width`.
    pub fn watermark(
        &mut self,
        text: &str,
        width: f32,
        source: &SourceRange,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> (f32, Shaped) {
        let mut line = Text::new(source.clone());
        line.push(text, source.bytes.clone(), false, Brush::default());
        let typography = Typography {
            size: WATERMARK_SIZE,
            bold: true,
            single: true,
            ..Typography::default()
        };
        let natural = self.measure(&line, typography);
        let shaped = self.shape(line, natural + 1., typography, diagnostics);
        ((width / natural).min(1.), shaped)
    }
}
