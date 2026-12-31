//! How the cells of an old workbook look, as the styles of the new form of Excel. Such a file has
//! 56 colors, and beside them the ones that Excel meant since it has more.

use std::{collections::HashMap, fmt::Write as _};

use super::{records::Data, xml};

#[derive(Default)]
pub struct Looks {
    fonts: Vec<Font>,
    formats: Vec<(u16, String)>,
    cells: Vec<Cell>,
    /// The colors of the file, if they are not the usual ones.
    palette: Vec<[u8; 3]>,
    /// For cells by their look, what Excel meant by their colors.
    meant: HashMap<usize, Vec<(u16, Color)>>,
    conditional: Vec<Conditional>,
}

#[derive(Clone, Copy)]
enum Color {
    Index(u16),
    Rgb([u8; 3]),
    Theme(u32, f64),
}

struct Font {
    size: u16,
    bold: bool,
    italic: bool,
    strike: bool,
    underline: bool,
    script: u16,
    color: Color,
    name: String,
}

/// The look of the cells for which a condition is true.
#[derive(Default)]
struct Conditional {
    font: String,
    color: Option<Color>,
    fill: Option<Color>,
}

struct Cell {
    font: u16,
    format: u16,
    quoted: bool,
    align: [u8; 3],
    lines: u32,
    lines_too: u32,
    fill: u16,
}

const TEXT: u16 = 13;
const FILL: u16 = 4;
const BACK: u16 = 5;

impl Looks {
    pub fn read(&mut self, kind: u16, data: &mut Data) -> Option<()> {
        match kind {
            0x0031 => {
                let size = data.u16()?;
                let marks = data.u16()?;
                let color = Color::Index(data.u16()?);
                let weight = data.u16()?;
                let script = data.u16()?;
                let underline = data.u8()? != 0;
                data.take(3)?;
                self.fonts.push(Font {
                    size,
                    bold: weight >= 600,
                    italic: marks & 0x02 != 0,
                    strike: marks & 0x08 != 0,
                    underline,
                    script,
                    color,
                    name: data.short_text()?,
                });
            }
            0x041E => self.formats.push((data.u16()?, data.text()?)),
            0x00E0 => {
                let (font, format, about) = (data.u16()?, data.u16()?, data.u16()?);
                let align = [data.u8()?, data.u8()?, data.u8()?];
                data.u8()?;
                self.cells.push(Cell {
                    font,
                    format,
                    quoted: about & 0x08 != 0,
                    align,
                    lines: data.u32()?,
                    lines_too: data.u32()?,
                    fill: data.u16()?,
                });
            }
            0x0092 => {
                for _ in 0..data.u16()? {
                    let [red, green, blue, _] = data.u32()?.to_le_bytes();
                    self.palette.push([red, green, blue]);
                }
            }
            0x087D => {
                data.take(14)?;
                let cell = usize::from(data.u16()?);
                data.u16()?;
                self.meant.insert(cell, all_meant(data));
            }
            _ => {}
        }
        Some(())
    }

    pub fn styles(&self) -> String {
        let [
            mut fonts,
            mut fills,
            mut borders,
            mut cells,
            mut formats,
            mut palette,
        ] = [const { String::new() }; 6];
        for (id, code) in &self.formats {
            let id = own_format(*id);
            _ = write!(
                formats,
                "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
                xml(code)
            );
        }
        for (index, cell) in self.cells.iter().enumerate() {
            let meant = self.meant.get(&index);
            let color = |about: u16, usual: u32| {
                let mut all = meant.into_iter().flatten();
                let found = all.find(|(of, _)| *of == about);
                found.map_or(Color::Index(usual as u16 & 0x7F), |(_, color)| *color)
            };
            fonts += "<font>";
            if let Some(font) = self.font(cell.font) {
                let own = color(TEXT, u32::MAX);
                let own = if let Color::Index(_) = own {
                    font.color
                } else {
                    own
                };
                fonts += &font.write(own);
            }
            fonts += "</font>";
            let pattern = usize::from(cell.lines_too >> 26 & 0x3F != 0);
            let pattern = pattern * (cell.lines_too >> 26) as usize;
            fills += &fill(
                pattern,
                color(FILL, cell.fill.into()),
                color(BACK, u32::from(cell.fill) >> 7),
            );
            borders += &border(cell.lines, cell.lines_too, &color);
            let has_own = self.formats.iter().any(|(id, _)| *id == cell.format);
            let format = if has_own {
                own_format(cell.format)
            } else {
                cell.format.into()
            };
            _ = write!(
                cells,
                "<xf numFmtId=\"{format}\" fontId=\"{index}\" fillId=\"{}\" borderId=\"{index}\" \
                 xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" \
                 applyBorder=\"1\" applyAlignment=\"1\"{}>{}</xf>",
                index + 2,
                if cell.quoted {
                    " quotePrefix=\"1\""
                } else {
                    ""
                },
                alignment(cell.align),
            );
        }
        if !self.palette.is_empty() {
            palette += "<colors><indexedColors>";
            // The first eight are there twice.
            let first = self.palette.iter().take(8);
            for [red, green, blue] in first.chain(&self.palette) {
                _ = write!(
                    palette,
                    "<rgbColor rgb=\"FF{red:02X}{green:02X}{blue:02X}\"/>"
                );
            }
            palette += "</indexedColors></colors>";
        }
        format!(
            "<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
             <numFmts>{formats}</numFmts><fonts>{fonts}</fonts>\
             <fills><fill><patternFill patternType=\"none\"/></fill>\
             <fill><patternFill patternType=\"gray125\"/></fill>{fills}</fills>\
             <borders>{borders}</borders>\
             <cellStyleXfs><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
             <cellXfs>{cells}</cellXfs>\
             <cellStyles><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>\
             <dxfs>{}</dxfs>{palette}</styleSheet>",
            self.conditional
                .iter()
                .map(Conditional::write)
                .collect::<String>()
        )
    }

    /// Number 4 is never there.
    fn font(&self, number: u16) -> Option<&Font> {
        let number = usize::from(number);
        self.fonts.get(number - usize::from(number > 4))
    }

    /// The words of a text that look other than their cell, from a letter on.
    pub fn words(&self, text: &str, runs: &[(u16, u16)]) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut words = String::new();
        let first = (runs[0].0 > 0).then_some((0, None));
        let runs = runs
            .iter()
            .map(|(at, font)| (usize::from(*at), Some(*font)));
        let runs: Vec<_> = first.into_iter().chain(runs).collect();
        for (index, (at, font)) in runs.iter().enumerate() {
            let end = runs.get(index + 1).map_or(units.len(), |(at, _)| *at);
            let Some(part) = units.get(*at..end).filter(|part| !part.is_empty()) else {
                continue;
            };
            words += "<r>";
            if let Some(font) = font.and_then(|font| self.font(font)) {
                let look = font.write(font.color);
                _ = write!(words, "<rPr>{}</rPr>", look.replace("<name ", "<rFont "));
            }
            let part = String::from_utf16_lossy(part);
            _ = write!(words, "<t xml:space=\"preserve\">{}</t></r>", xml(&part));
        }
        words
    }

    /// The look of a condition, by its number.
    pub fn add_conditional(&mut self, data: &mut Data) -> Option<usize> {
        self.conditional.push(Conditional::read(data)?);
        Some(self.conditional.len() - 1)
    }

    /// The same look, with the colors that Excel meant.
    pub fn mean_conditional(&mut self, number: usize, data: &mut Data) -> Option<()> {
        let mut look = Conditional::read(data)?;
        data.take(6)?;
        for (about, color) in all_meant(data) {
            match about {
                TEXT => look.color = Some(color),
                FILL | BACK => look.fill = Some(color),
                _ => {}
            }
        }
        *self.conditional.get_mut(number)? = look;
        Some(())
    }
}

impl Conditional {
    fn read(data: &mut Data) -> Option<Self> {
        let given = data.u32()?;
        let own_format = data.u16()? & 1 != 0;
        let mut look = Conditional::default();
        if given >> 25 & 1 != 0 {
            if own_format {
                let length = usize::from(data.u16()?);
                data.take(length.checked_sub(2)?)?;
            } else {
                data.take(2)?;
            }
        }
        if given >> 26 & 1 != 0 {
            data.take(68)?;
            let marks = data.u32()?;
            let weight = data.u16()?;
            data.u16()?;
            let underline = data.u8()?;
            data.take(3)?;
            let color = data.u32()?;
            data.take(4)?;
            let same_marks = data.u32()?;
            data.u32()?;
            let same_underline = data.u32()? != 0;
            let same_weight = data.u32()? != 0;
            data.take(14)?;
            if !same_weight {
                _ = write!(look.font, "<b val=\"{}\"/>", u8::from(weight >= 600));
            }
            if same_marks & 0x02 == 0 {
                _ = write!(look.font, "<i val=\"{}\"/>", marks >> 1 & 1);
            }
            if same_marks & 0x80 == 0 {
                _ = write!(look.font, "<strike val=\"{}\"/>", marks >> 7 & 1);
            }
            if !same_underline && underline != 0 {
                look.font += "<u/>";
            }
            let color = u16::try_from(color).ok();
            look.color = color.filter(|color| *color < 0x80).map(Color::Index);
        }
        if given >> 27 & 1 != 0 {
            data.take(8)?;
        }
        if given >> 28 & 1 != 0 {
            data.take(8)?;
        }
        if given >> 29 & 1 != 0 {
            let pattern = usize::from(data.u16()? >> 10);
            let colors = data.u16()?;
            let (front, back) = (colors & 0x7F, colors >> 7 & 0x7F);
            // Where a condition gives a whole color, that is the one behind.
            let color = match pattern {
                1 if given >> 18 & 1 != 0 => front,
                _ => back,
            };
            look.fill = Some(Color::Index(color));
        }
        Some(look)
    }

    fn write(&self) -> String {
        let color = self.color.map(|color| color.write("color"));
        let mut text = format!(
            "<dxf><font>{}{}</font>",
            self.font,
            color.unwrap_or_default()
        );
        if let Some(fill) = self.fill {
            let fill = fill.write("bgColor");
            text +=
                &format!("<fill><patternFill patternType=\"solid\">{fill}</patternFill></fill>");
        }
        text + "</dxf>"
    }
}

fn own_format(id: u16) -> u32 {
    164 + u32::from(id)
}

/// Colors with what they are for.
fn all_meant(data: &mut Data) -> Vec<(u16, Color)> {
    let count = data.u16().unwrap_or(0);
    let mut one = || {
        let about = data.u16()?;
        let length = usize::from(data.u16()?).checked_sub(4)?;
        let value = data.take(length)?;
        Some(meant(&mut Data::of(&value)).map(|color| (about, color)))
    };
    (0..count).map_while(|_| one()).flatten().collect()
}

fn meant(data: &mut Data) -> Option<Color> {
    let kind = data.u16()?;
    let tint = data.u16()? as i16;
    let value = data.u32()?;
    let [red, green, blue, _] = value.to_le_bytes();
    match kind {
        2 => Some(Color::Rgb([red, green, blue])),
        3 => Some(Color::Theme(value, f64::from(tint) / 32767.)),
        _ => None,
    }
}

impl Color {
    fn write(self, name: &str) -> String {
        match self {
            // The rest of them are those of the window.
            Color::Index(index @ 0..64) => format!("<{name} indexed=\"{index}\"/>"),
            Color::Index(_) => String::new(),
            Color::Rgb([red, green, blue]) => {
                format!("<{name} rgb=\"FF{red:02X}{green:02X}{blue:02X}\"/>")
            }
            Color::Theme(index, tint) => format!("<{name} theme=\"{index}\" tint=\"{tint}\"/>"),
        }
    }
}

impl Font {
    fn write(&self, color: Color) -> String {
        let mut text = String::new();
        for (is_so, name) in [
            (self.bold, "<b/>"),
            (self.italic, "<i/>"),
            (self.strike, "<strike/>"),
            (self.underline, "<u/>"),
            (self.script == 1, "<vertAlign val=\"superscript\"/>"),
            (self.script == 2, "<vertAlign val=\"subscript\"/>"),
        ] {
            if is_so {
                text += name;
            }
        }
        let size = f64::from(self.size) / 20.;
        _ = write!(text, "<sz val=\"{size}\"/>{}", color.write("color"));
        text + &format!("<name val=\"{}\"/>", xml(&self.name))
    }
}

fn fill(pattern: usize, front: Color, back: Color) -> String {
    let name = [
        "none",
        "solid",
        "mediumGray",
        "darkGray",
        "lightGray",
        "darkHorizontal",
        "darkVertical",
        "darkDown",
        "darkUp",
        "darkGrid",
        "darkTrellis",
        "lightHorizontal",
        "lightVertical",
        "lightDown",
        "lightUp",
        "lightGrid",
        "lightTrellis",
        "gray125",
        "gray0625",
    ];
    let name = name.get(pattern).copied().unwrap_or("none");
    let colors = match pattern {
        0 => String::new(),
        _ => front.write("fgColor") + &back.write("bgColor"),
    };
    format!("<fill><patternFill patternType=\"{name}\">{colors}</patternFill></fill>")
}

fn border(lines: u32, more: u32, color: &dyn Fn(u16, u32) -> Color) -> String {
    let line = |name: &str, kind: u32, color: Color| {
        let kinds = [
            "",
            "thin",
            "medium",
            "dashed",
            "dotted",
            "thick",
            "double",
            "hair",
            "mediumDashed",
            "dashDot",
            "mediumDashDot",
            "dashDotDot",
            "mediumDashDotDot",
            "slantDashDot",
        ];
        match kinds.get(kind as usize & 0xF) {
            None | Some(&"") => format!("<{name}/>"),
            Some(kind) => {
                format!("<{name} style=\"{kind}\">{}</{name}>", color.write("color"))
            }
        }
    };
    [
        "<border>".into(),
        line("left", lines, color(9, lines >> 16)),
        line("right", lines >> 4, color(10, lines >> 23)),
        line("top", lines >> 8, color(7, more)),
        line("bottom", lines >> 12, color(8, more >> 7)),
        "<diagonal/></border>".into(),
    ]
    .concat()
}

fn alignment([place, turn, more]: [u8; 3]) -> String {
    let across = [
        "general",
        "left",
        "center",
        "right",
        "fill",
        "justify",
        "centerContinuous",
        "distributed",
    ][usize::from(place & 7)];
    let down = ["top", "center", "bottom", "justify", "distributed"];
    let down = down.get(usize::from(place >> 4 & 7)).unwrap_or(&"bottom");
    format!(
        "<alignment horizontal=\"{across}\" vertical=\"{down}\" wrapText=\"{}\" \
         textRotation=\"{turn}\" indent=\"{}\"/>",
        place >> 3 & 1,
        more & 0xF
    )
}
