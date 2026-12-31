//! Headers, footers and the watermark, between page setup fields and Word parts.

use std::fmt::Write as _;

use folio_format::{RunningLine, RunningText};
use roxmltree::Node;

use crate::package::Escaped;

/// The Word field that counts the pages with a number, before it is known which one that is.
pub(crate) const PAGES: &str = "\u{1}PAGES";

/// The rest of a paragraph after its style, with this line on a page where the text has that width.
pub(crate) fn paragraph(xml: &mut String, line: &RunningLine, width: u64, watermark: &str) {
    let filled: Vec<_> = (0..3).filter(|&at| !line.parts[at].is_empty()).collect();
    let tabs = match filled[..] {
        [] | [0] => false,
        [1] => {
            xml.push_str(r#"<w:jc w:val="center"/>"#);
            false
        }
        [2] => {
            xml.push_str(r#"<w:jc w:val="right"/>"#);
            false
        }
        _ => {
            write!(
                xml,
                r#"<w:tabs><w:tab w:val="center" w:pos="{}"/><w:tab w:val="right" w:pos="{width}"/></w:tabs>"#,
                width / 2
            )
            .unwrap();
            true
        }
    };
    xml.push_str("</w:pPr>");
    xml.push_str(watermark);
    for (index, part) in line.parts.iter().enumerate() {
        if index > 0 && tabs {
            xml.push_str("<w:r><w:tab/></w:r>");
        }
        for piece in part {
            let instruction = match piece {
                RunningText::Text(text) => {
                    write!(
                        xml,
                        r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
                        Escaped(text)
                    )
                    .unwrap();
                    continue;
                }
                RunningText::Page => "PAGE",
                RunningText::Pages => PAGES,
            };
            write!(
                xml,
                r#"<w:fldSimple w:instr=" {instruction} "><w:r><w:t>1</w:t></w:r></w:fldSimple>"#
            )
            .unwrap();
        }
    }
}

/// The WordArt shape Word itself writes, under the name its Remove Watermark
/// command looks for.
pub(crate) fn write_watermark(xml: &mut String, text: &str) {
    // Bold capitals are about two thirds of their height wide.
    let aspect = text.chars().count() as f32 * 0.66;
    let height = (460. / aspect).min(150.);
    let width = height * aspect;
    write!(
        xml,
        r##"<w:r><w:pict><v:shapetype id="_x0000_t136" coordsize="21600,21600" o:spt="136" adj="10800" path="m@7,l@8,m@5,21600l@6,21600e"><v:formulas><v:f eqn="sum #0 0 10800"/><v:f eqn="prod #0 2 1"/><v:f eqn="sum 21600 0 @1"/><v:f eqn="sum 0 0 @2"/><v:f eqn="sum 21600 0 @3"/><v:f eqn="if @0 @3 0"/><v:f eqn="if @0 21600 @1"/><v:f eqn="if @0 0 @2"/><v:f eqn="if @0 @4 21600"/><v:f eqn="mid @5 @6"/><v:f eqn="mid @8 @5"/><v:f eqn="mid @7 @8"/><v:f eqn="mid @6 @7"/><v:f eqn="sum @6 0 @5"/></v:formulas><v:path textpathok="t" o:connecttype="custom" o:connectlocs="@9,0;@10,10800;@11,21600;@12,10800" o:connectangles="270,180,90,0"/><v:textpath on="t" fitshape="t"/></v:shapetype><v:shape id="PowerPlusWaterMarkObject1" o:spid="_x0000_s2049" type="#_x0000_t136" style="position:absolute;margin-left:0;margin-top:0;width:{width:.0}pt;height:{height:.0}pt;rotation:315;z-index:-251658752;mso-position-horizontal:center;mso-position-horizontal-relative:margin;mso-position-vertical:center;mso-position-vertical-relative:margin" o:allowincell="f" fillcolor="silver" stroked="f"><v:fill opacity=".5"/><v:textpath style="font-family:&quot;Arial&quot;;font-size:1pt;font-weight:bold" string="{}"/></v:shape></w:pict></w:r>"##,
        Escaped(text)
    )
    .unwrap();
}

/// What a Word header or footer says, when page setup fields can say it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Read {
    pub text: String,
    pub watermark: Option<String>,
}

/// The most characters that several lines may have together on one line.
const ONE_LINE: usize = 110;

/// `None` when the part holds more than a line of plain running text can.
pub(crate) fn read<'a>(
    root: Node<'a, 'a>,
    accepted: impl Fn(Node<'a, 'a>) -> bool,
) -> Option<Read> {
    let mut output = Read::default();
    let mut line: Option<[String; 3]> = None;
    if root
        .descendants()
        .any(|node| node.tag_name().name() == "tbl" && accepted(node))
    {
        return None;
    }
    for paragraph in root
        .descendants()
        .filter(|node| node.tag_name().name() == "p" && accepted(*node))
    {
        let mut reader = Reader {
            place: 0,
            parts: Default::default(),
            field: None,
            right_tab: false,
            output: &mut output,
        };
        let properties = named(paragraph, "pPr");
        let stops: Vec<_> = properties
            .and_then(|node| named(node, "tabs"))
            .into_iter()
            .flat_map(|tabs| tabs.children())
            .filter_map(|tab| value(tab, "val"))
            .collect();
        reader.right_tab = stops.contains(&"right") && !stops.contains(&"center");
        let alignment = properties
            .and_then(|node| named(node, "jc"))
            .and_then(|node| value(node, "val"));
        reader.place = match alignment {
            Some("center") => 1,
            Some("right" | "end") => 2,
            _ => 0,
        };
        reader.children(paragraph, &accepted)?;
        if reader.field.is_some() {
            return None;
        }
        let parts = reader.parts.map(|part: String| part.trim().to_owned());
        if parts.iter().all(String::is_empty) {
            continue;
        }
        match &mut line {
            None => line = Some(parts),
            Some(line) => {
                // Folio has one line: each side takes the lines of its own.
                for (place, part) in line.iter_mut().zip(parts) {
                    if !place.is_empty() && !part.is_empty() {
                        place.push_str(" · ");
                    }
                    place.push_str(&part);
                }
                if line.iter().map(|part| part.chars().count()).sum::<usize>() > ONE_LINE {
                    return None;
                }
            }
        }
    }
    if let Some([left, centre, right]) = line {
        output.text = match (left.as_str(), centre.as_str(), right.as_str()) {
            ("", _, "") => centre,
            (_, "", _) => format!("{left} | {right}").trim().to_owned(),
            _ => format!("{left} | {centre} | {right}").trim().to_owned(),
        };
    }
    Some(output)
}

/// The same text on the back of a sheet, where left and right change places.
pub(crate) fn mirrored(text: &str) -> String {
    let parts: Vec<_> = text.rsplit('|').map(str::trim).collect();
    parts.join(" | ").trim().to_owned()
}

struct Reader<'o> {
    place: usize,
    parts: [String; 3],
    /// The instruction of an open field, and its result once that starts.
    field: Option<(String, Option<String>)>,
    right_tab: bool,
    output: &'o mut Read,
}

impl Reader<'_> {
    fn children<'a>(
        &mut self,
        node: Node<'a, 'a>,
        accepted: &impl Fn(Node<'a, 'a>) -> bool,
    ) -> Option<()> {
        for child in node
            .children()
            .filter(|child| child.is_element() && accepted(*child))
        {
            match child.tag_name().name() {
                "t" => self.text(child.text().unwrap_or_default())?,
                "noBreakHyphen" => self.text("\u{2011}")?,
                "tab" => self.tab(if self.right_tab { 2 } else { self.place + 1 })?,
                "ptab" => self.tab(match value(child, "alignment") {
                    Some("center") => 1,
                    Some("right") => 2,
                    _ => return None,
                })?,
                "instrText" => {
                    let (instruction, _) = self.field.as_mut()?;
                    instruction.push_str(child.text().unwrap_or_default());
                }
                "fldChar" => match value(child, "fldCharType")? {
                    "begin" if self.field.is_none() => {
                        self.field = Some((String::new(), None));
                    }
                    "separate" => self.field.as_mut()?.1 = Some(String::new()),
                    "end" => {
                        let (instruction, result) = self.field.take()?;
                        self.field(&instruction, &result.unwrap_or_default())?;
                    }
                    _ => return None,
                },
                "fldSimple" if self.field.is_none() => {
                    self.field = Some((String::new(), Some(String::new())));
                    self.children(child, accepted)?;
                    let (_, result) = self.field.take()?;
                    self.field(
                        value(child, "instr").unwrap_or_default(),
                        &result.unwrap_or_default(),
                    )?;
                }
                "pict" => {
                    let text = child
                        .descendants()
                        .find_map(|node| node.attribute("string"))
                        .filter(|text| !text.trim().is_empty())?;
                    // Word repeats the shape when a header has several sections.
                    self.output.watermark = Some(text.trim().to_owned());
                }
                "r" | "sdt" | "sdtContent" | "smartTag" | "ins" | "hyperlink"
                | "AlternateContent" | "Choice" | "Fallback" => self.children(child, accepted)?,
                "pPr"
                | "rPr"
                | "sdtPr"
                | "sdtEndPr"
                | "proofErr"
                | "bookmarkStart"
                | "bookmarkEnd"
                | "lastRenderedPageBreak" => {}
                _ => return None,
            }
        }
        Some(())
    }

    fn tab(&mut self, place: usize) -> Option<()> {
        if self.field.is_some() || place > 2 || place < self.place {
            return None;
        }
        self.place = place;
        Some(())
    }

    fn text(&mut self, text: &str) -> Option<()> {
        match &mut self.field {
            Some((_, result)) => {
                if let Some(result) = result {
                    result.push_str(text);
                }
            }
            // These would read as the fields' own syntax.
            None if text.contains('|') || text.contains("{{") => return None,
            None => self.parts[self.place].push_str(text),
        }
        Some(())
    }

    fn field(&mut self, instruction: &str, result: &str) -> Option<()> {
        match instruction
            .split_whitespace()
            .next()
            .map(str::to_ascii_uppercase)
            .as_deref()
        {
            Some("PAGE") => self.parts[self.place].push_str("{{page}}"),
            Some("NUMPAGES" | "SECTIONPAGES") => self.parts[self.place].push_str("{{pages}}"),
            _ => self.text(result)?,
        }
        Some(())
    }
}

fn named<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|child| child.tag_name().name() == name)
}

/// A WordprocessingML attribute, in either of its namespaces.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}
