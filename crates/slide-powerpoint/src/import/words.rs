//! What the words of a text look like there, after all that they take from the layout and the
//! template, and how they are written here.

use folio_docx::{Languages, TextPlace, literal_number, page_font, write_text};
use folio_format::{Language, PageFont, Script, TextColor, TextLook, TextSize, TextStyle};
use ooxml_drawingml::{SymbolFont, Theme, ThemeFont};
use pptx_parse::{
    Bullet, LineSpacing, ParagraphProperties, RunProperties, TextBody, TextCaps, TextParagraph,
};

use roxmltree::Node;

use crate::UNCHECKED;

/// A line of a text, before it is known what the whole text says.
#[derive(Clone, Debug)]
pub struct Line {
    pub words: Vec<Words>,
    pub align: Align,
    pub sign: Option<Sign>,
    /// The size of its first letter, or the one that it would have.
    pub size: f32,
    /// What is free above it, in points.
    pub gap: f32,
    /// From one of its lines to the next, where 1 is the distance that they have by themselves.
    pub spacing: f32,
    /// How far it stands to the right without a bullet.
    pub left: f32,
    /// It belongs to an item above it, and starts below its first letter: the item before it, or
    /// one that is this many steps further out.
    pub inside: Option<usize>,
    /// Which paragraph of its text there it is.
    pub paragraph: usize,
}

impl Line {
    pub fn is_blank(&self) -> bool {
        self.words.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct Words {
    pub text: String,
    pub size: f32,
    pub color: Option<[u8; 3]>,
    pub font: Option<PageFont>,
    pub style: TextStyle,
    pub link: Option<String>,
    /// As the file says it.
    pub language: Option<Language>,
}

/// The bullet or the number before a line, and how deep it stands.
#[derive(Clone, Debug)]
pub struct Sign {
    pub depth: usize,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }

    fn read(name: &str) -> Self {
        match name {
            "ctr" => Self::Center,
            "r" => Self::Right,
            "just" | "justLow" | "dist" | "thaiDist" => Self::Justify,
            _ => Self::Left,
        }
    }
}

/// What a text takes its look from, from the farthest to the nearest: one list for each, with
/// what it says of every level.
pub struct Source<'a> {
    pub levels: Vec<&'a [ParagraphProperties]>,
    /// What every text of the file has, before all else.
    pub base: &'a [ParagraphProperties],
    /// The colour of the style of a shape, and whether the style of a table makes it bold.
    pub color: Option<[u8; 3]>,
    pub is_bold: Option<bool>,
    pub theme: &'a Theme,
    pub scale: f32,
    /// Where a link goes.
    pub link: &'a dyn Fn(&str) -> Option<String>,
    pub rgb: &'a dyn Fn(&ooxml_drawingml::ColorValue) -> Option<[u8; 3]>,
}

macro_rules! lay {
    ($over:expr, $onto:expr, $($name:ident)*) => {
        $(if $over.$name.is_some() { $onto.$name = $over.$name.clone(); })*
    };
}

fn lay_run(over: &RunProperties, onto: &mut RunProperties) {
    lay!(over, onto, font_size_pt baseline_pct bold italic underline strike caps font_family color
        language hyperlink_relationship_id);
}

fn lay_paragraph(over: &ParagraphProperties, onto: &mut ParagraphProperties) {
    lay!(over, onto, alignment margin_left indent bullet line_spacing space_before space_after);
    if let Some(run) = &over.default_run {
        lay_run(run, onto.default_run.get_or_insert_default());
    }
}

/// The name of a font of a theme can stand for one of its two.
fn font_name<'a>(name: &'a str, theme: &'a Theme) -> &'a str {
    let of = |font: &'a ThemeFont| font.latin.as_str();
    match name {
        _ if name.starts_with("+mj") => of(&theme.font_scheme.major_font),
        _ if name.starts_with("+mn") => of(&theme.font_scheme.minor_font),
        _ => name,
    }
}

impl Source<'_> {
    /// The lines, and how high the empty ones at the end are, which are not among them.
    pub fn lines(&self, body: &TextBody, fonts: &mut Vec<String>) -> (Vec<Line>, f32) {
        let (scaled, closer) = match &body.autofit {
            Some(pptx_parse::TextAutofit::Normal {
                font_scale,
                line_space_reduction,
            }) => (
                font_scale.unwrap_or(1.) as f32,
                line_space_reduction.unwrap_or(0.) as f32,
            ),
            _ => (1., 0.),
        };
        let mut items = Items::default();
        let mut lines: Vec<Line> = Vec::new();
        let mut below = 0.;
        for (index, paragraph) in body.paragraphs.iter().enumerate() {
            let level = (paragraph.properties.level as usize).min(8);
            let own = self.look_of(paragraph, level);
            let mut run = own.default_run.clone().unwrap_or_default();
            let words = self.words(paragraph, &run, scaled, fonts);
            let is_blank = words.iter().all(|words| words.text.trim().is_empty());
            if let Some(end) = paragraph.end_properties.as_ref().filter(|_| is_blank) {
                lay_run(end, &mut run);
            }
            let size = words
                .first()
                .map_or_else(|| self.size(&run, scaled), |words: &Words| words.size);
            let space = |space: &Option<LineSpacing>| match space {
                Some(LineSpacing::Points { value }) => *value as f32 * self.scale,
                Some(LineSpacing::Percent { value }) => *value as f32 * 1.2 * size,
                None => 0.,
            };
            let spacing = match &own.line_spacing {
                Some(LineSpacing::Points { value }) => *value as f32 * self.scale / size / 1.2,
                Some(LineSpacing::Percent { value }) => *value as f32 - closer,
                None => 1. - closer,
            };
            let left = own.margin_left.unwrap_or(0) as f32 / super::EMU * self.scale;
            let (sign, inside) = match is_blank {
                true => items.end(),
                false => items.next(level, own_bullet(&own), left, size),
            };
            lines.push(Line {
                size,
                gap: below + space(&own.space_before),
                spacing: spacing.clamp(0.5, 3.),
                left: match sign.is_some() || inside.is_some() {
                    true => 0.,
                    false => left.max(0.),
                },
                inside,
                paragraph: index,
                align: Align::read(own.alignment.as_deref().unwrap_or("l")),
                sign,
                words: if is_blank { Vec::new() } else { words },
            });
            below = space(&own.space_after);
        }
        let mut rest = 0.;
        while let Some(line) = lines.pop_if(|line| line.is_blank()) {
            rest += line.gap + line.size * 1.2 * line.spacing;
        }
        settle(&mut lines);
        (lines, rest)
    }

    fn look_of(&self, paragraph: &TextParagraph, level: usize) -> ParagraphProperties {
        let mut own = self.base.get(level).cloned().unwrap_or_default();
        if let Some(run) = own.default_run.as_mut().filter(|_| self.color.is_some()) {
            run.color = None;
        }
        for levels in &self.levels {
            if let Some(level) = levels.get(level) {
                lay_paragraph(level, &mut own);
            }
        }
        lay_paragraph(&paragraph.properties, &mut own);
        own
    }

    fn size(&self, run: &RunProperties, scaled: f32) -> f32 {
        run.font_size_pt.unwrap_or(18.) as f32 * scaled * self.scale
    }

    fn words(
        &self,
        paragraph: &TextParagraph,
        base: &RunProperties,
        scaled: f32,
        fonts: &mut Vec<String>,
    ) -> Vec<Words> {
        let mut all: Vec<Words> = Vec::new();
        for run in &paragraph.runs {
            let mut own = base.clone();
            lay_run(&run.properties, &mut own);
            let mut text = match run.line_break {
                true => "\n".to_owned(),
                false => run.text.replace(['\u{b}', '\r'], "\n"),
            };
            let name = own.font_family.as_deref().unwrap_or("+mn-lt");
            let name = font_name(name, self.theme);
            let font = match SymbolFont::named(name) {
                Some(signs) => {
                    if let Some(shown) = signs.display_text(&text) {
                        text = shown.text;
                    }
                    None
                }
                None => {
                    let font = page_font(name);
                    if !text.trim().is_empty() && !name.is_empty() {
                        let is_ours = font.is_some_and(|font| font.name() == name);
                        if !is_ours && !fonts.iter().any(|own| own == name) {
                            fonts.push(name.to_owned());
                        }
                    }
                    font
                }
            };
            if own.caps == Some(TextCaps::All) {
                text = text.to_uppercase();
            }
            let link = own.hyperlink_relationship_id.as_deref();
            let link = link.and_then(|link| (self.link)(link));
            let is_line = |value: &Option<String>, none: &str| {
                value.as_deref().is_some_and(|value| value != none)
            };
            let style = TextStyle {
                bold: own.bold.or(self.is_bold).unwrap_or(false),
                italic: own.italic.unwrap_or(false),
                underline: is_line(&own.underline, "none") && link.is_none(),
                strike: is_line(&own.strike, "noStrike"),
                script: match own.baseline_pct {
                    Some(up) if up > 0. => Script::Super,
                    Some(down) if down < 0. => Script::Sub,
                    _ => Script::Normal,
                },
                ..TextStyle::default()
            };
            let color = own.color.as_ref().and_then(|color| (self.rgb)(color));
            all.push(Words {
                text,
                size: self.size(&own, scaled),
                color: color.or(self.color).filter(|_| link.is_none()),
                font,
                style,
                link,
                language: own.language.as_deref().and_then(Language::read),
            });
        }
        all
    }
}

/// The highest list starts at the edge, and no line is more than one step deeper.
fn settle(lines: &mut [Line]) {
    let depths = lines
        .iter()
        .filter_map(|line| Some(line.sign.as_ref()?.depth));
    let least = depths.min().unwrap_or(0);
    let mut last = None;
    for sign in lines.iter_mut().filter_map(|line| line.sign.as_mut()) {
        sign.depth = (sign.depth - least).min(last.map_or(0, |last| last + 1));
        last = Some(sign.depth);
    }
}

/// The lists that are open.
#[derive(Default)]
struct Items {
    /// The last number at each level.
    counts: Vec<Option<(String, u32)>>,
    /// The level of each item, and where its words start.
    open: Vec<(usize, f32)>,
}

impl Items {
    /// The sign of the next line, or the item that it belongs to without one.
    fn next(
        &mut self,
        level: usize,
        bullet: Option<&Bullet>,
        left: f32,
        size: f32,
    ) -> (Option<Sign>, Option<usize>) {
        self.counts.truncate(level + 1);
        self.counts.resize(level + 1, None);
        let last = self.counts[level].take();
        let Some(bullet) = bullet else {
            let is_below = |(_, own): &(usize, f32)| left > 0. && (left - own).abs() < size / 8.;
            let out = self.open.iter().rev().position(is_below);
            self.open
                .truncate(self.open.len() - out.unwrap_or(self.open.len()));
            return (None, out);
        };
        let text = match bullet {
            Bullet::AutoNumber {
                scheme, start_at, ..
            } => {
                let number = match last {
                    Some((was, last)) if was == *scheme => last + 1,
                    _ => *start_at,
                };
                self.counts[level] = Some((scheme.clone(), number));
                sign(scheme, number)
            }
            _ => "-".to_owned(),
        };
        self.open.retain(|(own, _)| *own < level);
        self.open.push((level, left));
        (Some(Sign { depth: level, text }), None)
    }

    /// An empty line: what comes after it is in no item.
    fn end(&mut self) -> (Option<Sign>, Option<usize>) {
        self.open.clear();
        (None, None)
    }
}

fn named(node: Node<'_, '_>, name: &str) -> bool {
    node.tag_name().name() == name
}

fn inside<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|node| named(*node, name))
}

/// The notes for the speaker, from the XML of their page.
pub fn notes(xml: &str, link: &dyn Fn(&str) -> Option<String>) -> Option<Vec<String>> {
    const SIZE: f32 = 14.;
    let file = roxmltree::Document::parse(xml).ok()?;
    let body = file.descendants().find(|node| {
        let is_body =
            |node: Node<'_, '_>| named(node, "ph") && node.attribute("type") == Some("body");
        named(*node, "sp") && node.descendants().any(is_body)
    })?;
    let body = inside(body, "txBody")?;
    let mut items = Items::default();
    let mut lines = Vec::new();
    for paragraph in body.children().filter(|node| named(*node, "p")) {
        let mut words = Vec::new();
        for run in paragraph.children() {
            let text = match run.tag_name().name() {
                "r" | "fld" => inside(run, "t")
                    .and_then(|text| text.text())
                    .unwrap_or_default(),
                "br" => "\n",
                _ => continue,
            };
            let look = inside(run, "rPr");
            let says = |name: &str| look.and_then(|look| look.attribute(name));
            let is_on = |name: &str| matches!(says(name), Some("1" | "true"));
            let baseline = says("baseline").and_then(|own| own.parse::<i32>().ok());
            let to = look.and_then(|look| inside(look, "hlinkClick"));
            let to = to.and_then(|to| to.attributes().find(|own| own.name() == "id"));
            words.push(Words {
                text: text.replace(['\u{b}', '\r'], "\n"),
                size: SIZE,
                color: None,
                font: None,
                style: TextStyle {
                    bold: is_on("b"),
                    italic: is_on("i"),
                    underline: says("u").is_some_and(|own| own != "none"),
                    strike: says("strike").is_some_and(|own| own != "noStrike"),
                    script: match baseline.unwrap_or(0) {
                        0 => Script::Normal,
                        1.. => Script::Super,
                        _ => Script::Sub,
                    },
                    ..TextStyle::default()
                },
                link: to.and_then(|to| link(to.value())),
                language: None,
            });
        }
        let is_blank = words.iter().all(|words| words.text.trim().is_empty());
        let look = inside(paragraph, "pPr");
        let level = look.and_then(|look| look.attribute("lvl")?.parse().ok());
        let number = look.and_then(|look| inside(look, "buAutoNum")).map(|own| {
            let start_at = own.attribute("startAt").and_then(|at| at.parse().ok());
            Bullet::AutoNumber {
                scheme: own.attribute("type").unwrap_or("arabicPeriod").to_owned(),
                start_at: start_at.unwrap_or(1),
                restart: false,
            }
        });
        let bullet = number.or_else(|| {
            let value = inside(look?, "buChar")?.attribute("char")?.to_owned();
            Some(Bullet::Character { value })
        });
        let left = look.and_then(|look| look.attribute("marL")?.parse::<f32>().ok());
        let left = left.unwrap_or(0.) / super::EMU;
        let level = level.unwrap_or(0).min(8);
        let (sign, inside) = match is_blank {
            true => items.end(),
            false => items.next(level, bullet.as_ref(), left, SIZE),
        };
        lines.push(Line {
            words: if is_blank { Vec::new() } else { words },
            align: Align::Left,
            sign,
            size: SIZE,
            gap: 0.,
            spacing: 1.,
            left: 0.,
            inside,
            paragraph: lines.len(),
        });
    }
    settle(&mut lines);
    let whole = Whole {
        size: SIZE,
        color: None,
        font: PageFont::default(),
        align: Align::Left,
        is_bold: false,
        ink: [0; 3],
    };
    let color = |[red, green, blue]: [u8; 3]| TextColor::Rgb([red, green, blue]);
    Some(write(&lines, &whole, 1., &color))
}

fn own_bullet(own: &ParagraphProperties) -> Option<&Bullet> {
    let bullet = own.bullet.as_ref();
    bullet.filter(|own| matches!(own, Bullet::Character { .. } | Bullet::AutoNumber { .. }))
}

/// `3.`, `(b)` or `iv)`, if Folio reads it as a number too.
fn sign(scheme: &str, number: u32) -> String {
    let letters = |first: u8| {
        let letter = first + ((number.max(1) - 1) % 26) as u8;
        char::from(letter).to_string()
    };
    let own = match scheme {
        _ if scheme.starts_with("alphaLc") => letters(b'a'),
        _ if scheme.starts_with("alphaUc") => letters(b'A'),
        _ if scheme.starts_with("romanLc") => roman(number),
        _ if scheme.starts_with("romanUc") => roman(number).to_uppercase(),
        _ => number.to_string(),
    };
    let sign = match scheme {
        _ if scheme.ends_with("ParenBoth") => format!("({own})"),
        _ if scheme.ends_with("ParenR") => format!("{own})"),
        _ => format!("{own}."),
    };
    match literal_number(&sign) {
        true => sign,
        false => format!("{number}."),
    }
}

fn roman(mut number: u32) -> String {
    const SIGNS: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, sign) in SIGNS {
        while number >= value {
            out += sign;
            number -= value;
        }
    }
    out
}

/// What a whole text says, so that its words only say what is different.
#[derive(Clone, Copy, Debug)]
pub struct Whole {
    pub size: f32,
    /// None for the one that it has when nothing is said.
    pub color: Option<[u8; 3]>,
    pub font: PageFont,
    pub align: Align,
    /// It is bold without a word.
    pub is_bold: bool,
    /// The colour of words that say nothing.
    pub ink: [u8; 3],
}

/// What most letters of these lines have.
pub fn most<T: PartialEq + Copy>(lines: &[Line], of: impl Fn(&Line, &Words) -> T) -> Option<T> {
    let mut counts: Vec<(T, usize)> = Vec::new();
    for line in lines {
        for words in &line.words {
            let own = of(line, words);
            let count = words.text.trim().chars().count();
            match counts.iter_mut().find(|(other, _)| *other == own) {
                Some((_, counted)) => *counted += count,
                None => counts.push((own, count)),
            }
        }
    }
    let mut most: Option<(T, usize)> = None;
    for (own, count) in counts {
        if most.is_none_or(|(_, most)| count > most) {
            most = Some((own, count));
        }
    }
    most.map(|(own, _)| own)
}

/// Text sizes have steps of a half.
pub fn half(size: f32) -> f32 {
    (size * 2.).round() / 2.
}

impl Words {
    fn style(&self, whole: &Whole, scale: f32, color: &dyn Fn([u8; 3]) -> TextColor) -> TextStyle {
        let size = self.size * scale;
        let sizes = folio_format::HouseStyle::SIZES;
        let size = size.clamp(*sizes.start(), *sizes.end());
        // Such letters in another text are those of code.
        let is_code = self.font == Some(PageFont::CourierNew) && whole.font != PageFont::CourierNew;
        TextStyle {
            code: is_code,
            bold: self.style.bold && !whole.is_bold,
            look: TextLook {
                color: self
                    .color
                    .or(whole
                        .color
                        .map(|_| whole.ink)
                        .filter(|_| self.link.is_none()))
                    .filter(|own| Some(*own) != whole.color)
                    .map(color),
                font: self.font.filter(|own| *own != whole.font && !is_code),
                size: TextSize::new(size)
                    .filter(|_| self.size > 0. && (size - whole.size).abs() > 0.1),
                language: self.language,
                ..TextLook::default()
            },
            ..self.style
        }
    }
}

/// Leaves the marks of a language that say something.
pub fn correct(lines: &mut [Line], languages: &Languages) {
    for line in lines {
        for words in &mut line.words {
            let own = words.language.map(|own| own.to_string());
            words.language = languages.of(own.as_deref(), own.as_deref() == Some(UNCHECKED));
        }
        languages.correct(&mut line.words, |words| {
            Some((words.text.as_str(), &mut words.language))
        });
    }
}

/// These lines as Folio Text, with their letters this much larger or smaller.
pub fn write(
    lines: &[Line],
    whole: &Whole,
    scale: f32,
    color: &dyn Fn([u8; 3]) -> TextColor,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // How wide the signs are of the items that are still open.
    let mut inside: Vec<usize> = Vec::new();
    for line in lines {
        let runs: Vec<_> = line
            .words
            .iter()
            .map(|words| {
                let style = words.style(whole, scale, color);
                (words.text.clone(), style, words.link.clone())
            })
            .collect();
        match line.inside {
            Some(out) => inside.truncate(inside.len().saturating_sub(out)),
            None => inside.truncate(line.sign.as_ref().map_or(0, |sign| sign.depth)),
        }
        let align = (line.align != whole.align).then(|| line.align.name());
        let text = match &line.sign {
            None => {
                let text = write_text(&runs, TextPlace::Line, align);
                let indent = " ".repeat(inside.iter().sum());
                match line.inside.is_some() {
                    true => format!("{indent}{}", text.replace('\n', &format!("\n{indent}"))),
                    false => text,
                }
            }
            Some(sign) => {
                // What belongs to an item starts below its first letter.
                let indent = " ".repeat(inside.iter().sum());
                inside.push(sign.text.chars().count() + 1);
                let words = write_text(&runs, TextPlace::Item, None);
                let next = format!("\n{}", " ".repeat(inside.iter().sum()));
                format!("{indent}{} {}", sign.text, words.replace('\n', &next))
            }
        };
        out.extend(text.split('\n').map(str::to_owned));
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

/// These lines in one cell of a table.
pub fn write_cell(
    lines: &[Line],
    whole: &Whole,
    scale: f32,
    color: &dyn Fn([u8; 3]) -> TextColor,
) -> String {
    let mut runs = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let sign = line.sign.as_ref().map(|sign| match sign.text.as_str() {
            "-" => "• ".to_owned(),
            own => format!("{own} "),
        });
        let before = if index > 0 { "\n" } else { "" };
        let before = format!("{before}{}", sign.unwrap_or_default());
        if !before.is_empty() {
            runs.push((before, TextStyle::default(), None));
        }
        runs.extend(line.words.iter().map(|words| {
            let style = words.style(whole, scale, color);
            (words.text.clone(), style, words.link.clone())
        }));
    }
    write_text(&runs, TextPlace::Cell, None)
}
