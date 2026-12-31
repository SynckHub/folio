//! Pictures, texts in boxes and lines, as Word draws them.

use std::fmt::Write as _;

use folio_format::{
    BlockAlignment, CellLine, Crop, Fade, HouseStyle, Kind, Measure, Node, PageFont, Pattern,
    Placed, TextColor, TextSize, Word, picture_size,
};
use folio_print::Rect;
use slide_format::Shape;

use super::{Holding, PIC, Writer, child, stand::hex, unescape_target, visible};
use crate::{DocxError, LossKind, package::Escaped, shapes};

/// For what is drawn, in the document and in its headers and footers.
pub(crate) const NAMESPACES: &str = concat!(
    r#" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#,
    r#" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#,
    r#" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#,
    r#" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#,
    r#" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape""#,
);

const SHAPE: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";

fn emu(points: f32) -> i64 {
    (points * 12_700.).round() as i64
}

/// The words of something that stands apart.
struct Words<'a>(Vec<Word<'a>>);

impl Words<'_> {
    fn get(&self, name: &str) -> Option<&str> {
        let word = self.0.iter().find(|word| word.name == name)?;
        word.value.as_deref()
    }

    /// Two lengths in centimetres, in points.
    fn pair(&self, name: &str, between: char) -> Option<[f32; 2]> {
        let (one, other) = self.get(name)?.split_once(between)?;
        let points = |text: &str| Some(Measure::new(text.parse().ok()?).points());
        Some([points(one)?, points(other)?])
    }

    fn number(&self, name: &str) -> Option<f32> {
        self.get(name)?.parse().ok()
    }

    fn color(&self, name: &str) -> Option<TextColor> {
        TextColor::read(self.get(name)?)
    }

    /// `None` where nothing is said, and `Some(None)` for no line.
    fn line(&self, name: &str) -> Option<Option<CellLine>> {
        CellLine::read(self.get(name)?)
    }

    fn shape(&self) -> Shape {
        let shape = self.get("shape").and_then(Shape::from_name);
        shape.unwrap_or(Shape::Rectangle)
    }

    fn paint(&self) -> Paint {
        let part = self
            .get("transparency")
            .and_then(|part| part.strip_suffix('%'));
        Paint {
            shape: self.shape(),
            corner: self.number("corner"),
            turn: self.number("turn").unwrap_or(0.),
            fill: self.color("fill"),
            fade: self.get("fade").and_then(Fade::read),
            opacity: 1. - part.and_then(|part| part.parse::<f32>().ok()).unwrap_or(0.) / 100.,
            line: self.line("border").flatten(),
        }
    }
}

struct Paint {
    shape: Shape,
    corner: Option<f32>,
    turn: f32,
    fill: Option<TextColor>,
    fade: Option<Fade>,
    opacity: f32,
    line: Option<CellLine>,
}

fn tone(color: TextColor, opacity: f32) -> String {
    let color = hex(color);
    match opacity < 0.995 {
        true => format!(
            r#"<a:srgbClr val="{color}"><a:alpha val="{}"/></a:srgbClr>"#,
            (opacity * 100_000.).round()
        ),
        false => format!(r#"<a:srgbClr val="{color}"/>"#),
    }
}

fn solid(color: TextColor, opacity: f32) -> String {
    format!("<a:solidFill>{}</a:solidFill>", tone(color, opacity))
}

fn outline(line: Option<CellLine>, heads: [bool; 2]) -> String {
    let Some(line) = line else {
        return "<a:ln><a:noFill/></a:ln>".into();
    };
    let dash = match line.style.pattern {
        Pattern::Dotted => r#"<a:prstDash val="sysDot"/>"#,
        Pattern::Dashed => r#"<a:prstDash val="dash"/>"#,
        _ => "",
    };
    let mut out = format!(
        r#"<a:ln w="{}">{}{dash}"#,
        emu(line.style.width()),
        solid(line.color.unwrap_or(TextColor::Black), 1.)
    );
    for (name, _) in ["headEnd", "tailEnd"]
        .iter()
        .zip(heads)
        .filter(|(_, is_on)| *is_on)
    {
        write!(out, r#"<a:{name} type="triangle"/>"#).unwrap();
    }
    out.push_str("</a:ln>");
    out
}

impl Paint {
    /// The properties of a shape or a picture of this size, but for their tag.
    fn write(&self, [width, height]: [f32; 2], is_picture: bool) -> String {
        let form = shapes::preset(self.shape, width, height, self.corner);
        let turn = match self.turn {
            0. => String::new(),
            turn => format!(r#" rot="{}""#, (turn.rem_euclid(360.) * 60_000.).round()),
        };
        let mut out = format!(
            r#"<a:xfrm{turn}><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="{}"><a:avLst>"#,
            emu(width),
            emu(height),
            form.name
        );
        for (name, value) in form.adjust {
            write!(out, r#"<a:gd name="{name}" fmla="val {}"/>"#, value.round()).unwrap();
        }
        out.push_str("</a:avLst></a:prstGeom>");
        match self.fill {
            Some(fill) => out.push_str(&match self.fade {
                Some(fade) => shapes::gradient(
                    &tone(fill, self.opacity),
                    &tone(fade.color, self.opacity),
                    fade.way,
                ),
                None => solid(fill, self.opacity),
            }),
            None if !is_picture => out.push_str("<a:noFill/>"),
            None => {}
        }
        if self.line.is_some() || !is_picture {
            out.push_str(&outline(self.line, [false; 2]));
        }
        out
    }
}

/// Where the corner of a drawing is, if not in the text.
struct Spot {
    /// In points.
    at: [f32; 2],
    on_page: bool,
    around: bool,
    layer: i32,
    /// At this side of the text, wherever that is.
    side: Option<&'static str>,
}

impl Spot {
    fn of(placed: Placed) -> Self {
        Self {
            at: placed.at.map(Measure::points),
            on_page: placed.on_page,
            around: placed.around,
            layer: placed.layer,
            side: None,
        }
    }
}

/// A shape, which Word has had since 2010.
fn modern(drawing: &str) -> String {
    format!(
        r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps">{drawing}</mc:Choice></mc:AlternateContent></w:r>"#
    )
}

impl<'a> Writer<'a> {
    /// A drawing in the text, or at its spot. `size` is in points.
    fn place_drawing(
        &mut self,
        spot: Option<&Spot>,
        size: [f32; 2],
        (name, alt): (&str, &str),
        (uri, graphic): (&str, &str),
    ) -> String {
        self.drawing_id += 1;
        let id = self.drawing_id;
        let [cx, cy] = size.map(|length| emu(length).max(0));
        let alt = match alt {
            "" => String::new(),
            alt => format!(r#" descr="{}""#, Escaped(alt)),
        };
        let extent = format!(r#"<wp:extent cx="{cx}" cy="{cy}"/>"#);
        let end = format!(
            r#"<wp:docPr id="{id}" name="{name} {id}"{alt}/><wp:cNvGraphicFramePr>{}</wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="{uri}">{graphic}</a:graphicData></a:graphic>"#,
            if uri == PIC {
                r#"<a:graphicFrameLocks noChangeAspect="1"/>"#
            } else {
                ""
            }
        );
        let Some(spot) = spot else {
            return format!(
                r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0">{extent}{end}</wp:inline></w:drawing>"#
            );
        };
        // What has more is in front of what has less, and in the order they are written.
        let height = 251_658_240 + i64::from(spot.layer.clamp(-1000, 1000)) * 10_000 + id as i64;
        let (from_x, from_y) = match spot.on_page {
            true => ("page", "page"),
            false => ("column", "paragraph"),
        };
        let x = match spot.side {
            Some(side) => format!("<wp:align>{side}</wp:align>"),
            None => format!("<wp:posOffset>{}</wp:posOffset>", emu(spot.at[0])),
        };
        let wrap = match spot.around {
            true => r#"<wp:wrapSquare wrapText="bothSides"/>"#,
            false => "<wp:wrapNone/>",
        };
        format!(
            r#"<w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="{height}" behindDoc="{}" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="{from_x}">{x}</wp:positionH><wp:positionV relativeFrom="{from_y}"><wp:posOffset>{}</wp:posOffset></wp:positionV>{extent}<wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}{end}</wp:anchor></w:drawing>"#,
            u8::from(spot.layer < 0),
            emu(spot.at[1]),
        )
    }

    /// A run with a picture, and how wide it is. None if Word cannot show it.
    fn picture(
        &mut self,
        node: Node<'a>,
        spot: Option<&Spot>,
        size: impl FnOnce(Option<[f32; 2]>) -> [f32; 2],
    ) -> Result<Option<(String, f32)>, DocxError> {
        let path = unescape_target(child(node, Kind::Target).unwrap().text());
        let alt = child(node, Kind::Alt).map_or_else(String::new, visible);
        let crop = node.crop();
        let Some(image) = self.figure_image(path)? else {
            self.warn(LossKind::UnsupportedFigure);
            return Ok(None);
        };
        let rid = image.relationship;
        // At the nominal image resolution of 96 pixels per inch.
        let own = image.dimensions.map(|(width, height)| {
            let (_, (width, height)) = crop.pixels(width, height);
            [width as f32 * 0.75, height as f32 * 0.75]
        });
        if own.is_none() {
            self.warn(LossKind::EstimatedFigure);
        }
        let size = size(own);
        let mut paint = Words(node.apart()).paint();
        paint.fill = None;
        let cut = cut(crop);
        let alpha = match paint.opacity < 0.995 {
            true => format!(
                r#"<a:alphaModFix amt="{}"/>"#,
                (paint.opacity * 100_000.).round()
            ),
            false => String::new(),
        };
        let id = self.drawing_id + 1;
        let properties = paint.write(size, true);
        let graphic = format!(
            r#"<pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId{rid}">{alpha}</a:blip>{cut}<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr>{properties}</pic:spPr></pic:pic>"#
        );
        let drawing = self.place_drawing(spot, size, ("Picture", &alt), (PIC, &graphic));
        Ok(Some((format!("<w:r>{drawing}</w:r>"), size[0])))
    }

    /// One among the words of a line, no wider than that.
    pub(super) fn line_picture(
        &mut self,
        out: &mut String,
        node: Node<'a>,
    ) -> Result<(), DocxError> {
        let said = Words(node.apart()).pair("box", 'x');
        let most = self.width;
        let picture = self.picture(node, None, |own| {
            let [width, height] = picture_size(said, own.unwrap_or([72.; 2]));
            let part = (most / width.max(0.01)).min(1.);
            [width * part, height * part]
        })?;
        match picture {
            Some((run, _)) => out.push_str(&run),
            None => {
                let alt = child(node, Kind::Alt).map_or_else(String::new, visible);
                self.text(out, &alt, Default::default());
            }
        }
        Ok(())
    }

    pub(super) fn figure(
        &mut self,
        part: usize,
        node: Node<'a>,
        depth: usize,
    ) -> Result<(), DocxError> {
        let words = Words(node.apart());
        let caption = child(node, Kind::Caption).map(visible);
        let room = self.width;
        let said = words.pair("box", 'x');
        let requested = node.width().map(|percent| room * f32::from(percent) / 100.);
        let size = |own: Option<[f32; 2]>| match (said, own) {
            (Some(_), _) => picture_size(said, own.unwrap_or([72.; 2])),
            (None, Some([width, height])) => {
                let shown = requested.unwrap_or_else(|| width.min(room));
                [shown, height * shown / width.max(0.01)]
            }
            (None, None) => [requested.unwrap_or(216.); 2],
        };
        let is_right = node.alignment() == Some(BlockAlignment::Right);
        let at_side = words.get("wrap").is_some()
            && node.has_alignment()
            && node.alignment() != Some(BlockAlignment::Center);
        let spot = match node.placed() {
            Some(placed) => Some(Spot::of(placed)),
            None => at_side.then_some(Spot {
                at: [0.; 2],
                on_page: false,
                around: true,
                layer: 0,
                side: Some(if is_right { "right" } else { "left" }),
            }),
        };
        if let Some(spot) = &spot {
            match self.picture(node, Some(spot), size)? {
                Some((run, _)) => {
                    self.waiting.push_str(&run);
                    // The words under a picture that stands apart are not a part of it in Word.
                    if let Some(caption) = caption.filter(|caption| !caption.is_empty()) {
                        self.caption(&caption, super::block_end(node), 0, "");
                    }
                }
                None => {
                    let alt = child(node, Kind::Alt).map_or_else(String::new, visible);
                    let mut run = String::new();
                    self.text(&mut run, &alt, Default::default());
                    self.waiting.push_str(&run);
                }
            }
            return Ok(());
        }
        let justification = match node.alignment() {
            Some(BlockAlignment::Center) => r#"<w:jc w:val="center"/>"#,
            Some(BlockAlignment::Right) => r#"<w:jc w:val="right"/>"#,
            None | Some(BlockAlignment::Justify) => "",
        };
        let mut contents = std::mem::take(&mut self.waiting);
        let bookmark = self.bookmark_start(&mut contents, (part, node.span().start));
        self.comments.place(&mut contents, node.span().start);
        let mut indent = depth as i64 * super::stand::INDENT;
        match self.picture(node, None, size)? {
            Some((run, width)) => {
                // A wide figure may use the space occupied by its list indentation.
                indent = indent.min(super::stand::signed((room - width).max(0.)));
                contents.push_str(&run);
            }
            None => {
                let alt = child(node, Kind::Alt).map_or_else(String::new, visible);
                self.text(&mut contents, &alt, Default::default());
            }
        }
        let body_end = child(node, Kind::Caption)
            .map_or_else(|| super::block_end(node), |caption| caption.span().start);
        self.comments.place(&mut contents, body_end);
        if let Some(id) = bookmark {
            write!(contents, r#"<w:bookmarkEnd w:id="{id}"/>"#).unwrap();
        }
        let tight = self.no_space();
        let open = self.open("p", Some(&node.span()));
        write!(
            self.body,
            r#"{open}<w:pPr>{tight}<w:ind w:left="{indent}"/>{justification}</w:pPr>{contents}</w:p>"#,
        )
        .unwrap();
        if let Some(caption) = caption {
            self.caption(&caption, super::block_end(node), indent, justification);
        }
        Ok(())
    }

    /// `[text]`: its lines in a box or a shape.
    pub(super) fn text_box(&mut self, part: usize, node: Node<'a>) -> Result<(), DocxError> {
        // A box in another one is not something that Word has.
        if self.holding.is_some_and(|holding| holding.is_box) {
            let body = self.held(part, node, self.width, None)?;
            self.body.push_str(&body);
            return Ok(());
        }
        let words = Words(node.apart());
        let paint = words.paint();
        let at = words.pair("at", ',');
        let said = words.pair("box", 'x');
        let rest = (self.width - at.map_or(0., |at| at[0])).max(self.width * 0.1);
        let width = said.map_or(rest, |size| size[0].max(1.));
        let is_framed = paint.fill.is_some() || paint.line.is_some();
        let own = words.get("margin").map(|margins| {
            let parts = margins.split(',').filter_map(|part| part.parse().ok());
            parts.collect::<Vec<f32>>()
        });
        let height = said.map_or(0., |size| size[1]);
        let margins = |height: f32| match own.as_deref() {
            Some(&[top, right, bottom, left]) => [top, right, bottom, left],
            own => {
                let usual = if is_framed { slide_format::PAD } else { 0. };
                let pad = own.and_then(|own| own.first().copied()).unwrap_or(usual);
                if pad == 0. && paint.shape == Shape::Rectangle {
                    [0.; 4]
                } else {
                    let own = paint.shape.margins(width, height, pad);
                    [own.top, own.side, own.bottom, own.side]
                }
            }
        };
        let [top, right, bottom, left] = margins(height);
        let house = HouseStyle {
            font: words
                .get("font")
                .and_then(PageFont::from_name)
                .unwrap_or(self.house.font),
            size: words
                .get("size")
                .and_then(TextSize::read)
                .map_or(self.house.size, TextSize::points),
            ..self.house
        };
        let inner = (width - left - right).max(1.);
        let holding = Holding {
            house,
            ink: words.color("color"),
            alignment: match words.get("align") {
                Some("center") => Some(BlockAlignment::Center),
                Some("right") => Some(BlockAlignment::Right),
                Some("justify") => Some(BlockAlignment::Justify),
                _ => None,
            },
            is_box: true,
        };
        let is_empty = node
            .children()
            .all(|child| !super::block_kind(child.kind()));
        let body = self.held(part, node, inner, Some(holding))?;
        let height = match said {
            Some(size) => size[1].max(1.),
            None => height_of(node, &house, inner) + top + bottom,
        };
        let room = match paint.shape {
            Shape::Rectangle => Rect {
                left: 0.,
                top: 0.,
                width,
                height,
            },
            shape => shapes::text_room(shape, width, height, paint.corner),
        };
        // The room of its words is measured from the one that the form gives them.
        let insets = [
            ("lIns", left - room.left),
            ("tIns", top - room.top),
            ("rIns", right - (width - room.left - room.width)),
            ("bIns", bottom - (height - room.top - room.height)),
        ];
        let insets: String = insets
            .iter()
            .map(|(name, inset)| format!(r#" {name}="{}""#, emu(*inset)))
            .collect();
        let anchor = match words.get("vertical") {
            Some("middle") => "ctr",
            Some("bottom") => "b",
            _ => "t",
        };
        let text = match is_empty {
            true => String::new(),
            false => format!("<wps:txbx><w:txbxContent>{body}</w:txbxContent></wps:txbx>"),
        };
        // Word fits the height of one that says none.
        let fit = if said.is_none() { "<a:spAutoFit/>" } else { "" };
        let graphic = format!(
            r#"<wps:wsp><wps:cNvSpPr/><wps:spPr>{}</wps:spPr>{text}<wps:bodyPr rot="0" wrap="square"{insets} anchor="{anchor}">{fit}</wps:bodyPr></wps:wsp>"#,
            paint.write([width, height], false)
        );
        let spot = node.placed().map(Spot::of);
        let drawing = self.place_drawing(
            spot.as_ref(),
            [width, height],
            ("Text", ""),
            (SHAPE, &graphic),
        );
        self.put_apart(node, &modern(&drawing), spot.is_some());
        Ok(())
    }

    /// Something that waits for the line that it stands by, or a paragraph of its own.
    fn put_apart(&mut self, node: Node<'a>, run: &str, is_apart: bool) {
        if is_apart {
            self.waiting.push_str(run);
            return;
        }
        let mut contents = std::mem::take(&mut self.waiting);
        self.comments.place(&mut contents, node.span().start);
        contents.push_str(run);
        self.comments.place(&mut contents, super::block_end(node));
        let tight = self.no_space();
        write!(self.body, "<w:p><w:pPr>{tight}</w:pPr>{contents}</w:p>").unwrap();
    }

    /// `[line]`, across the text or from one place to another.
    pub(super) fn rule(&mut self, node: Node<'a>, depth: usize) {
        let words = Words(node.apart());
        let line = match words.line("border") {
            Some(None) => return,
            Some(line) => line,
            None => None,
        };
        let arrow = words.get("arrow");
        let heads = [
            matches!(arrow, Some("start" | "both")),
            matches!(arrow, Some("end" | "both")),
        ];
        let at = words.pair("at", ',');
        if at.is_none() && heads == [false; 2] {
            let indent = depth as i64 * super::stand::INDENT;
            let mut border = String::new();
            match line {
                Some(line) => super::stand::line(&mut border, "bottom", Some(line), 1),
                None => border
                    .push_str(r#"<w:bottom w:val="single" w:sz="4" w:space="1" w:color="auto"/>"#),
            }
            let mut contents = std::mem::take(&mut self.waiting);
            self.comments.place(&mut contents, node.span().start);
            self.comments.place(&mut contents, super::block_end(node));
            let tight = self.no_space();
            write!(
                self.body,
                r#"<w:p><w:pPr><w:pBdr>{border}</w:pBdr>{tight}<w:ind w:left="{indent}"/></w:pPr>{contents}</w:p>"#,
            )
            .unwrap();
            return;
        }
        let from = at.unwrap_or_default();
        let to = words
            .pair("to", ',')
            .unwrap_or([from[0] + self.width, from[1]]);
        let size = [(to[0] - from[0]).abs(), (to[1] - from[1]).abs()];
        let flips: String = ["flipH", "flipV"]
            .iter()
            .zip([to[0] < from[0], to[1] < from[1]])
            .filter(|(_, is_on)| *is_on)
            .map(|(name, _)| format!(r#" {name}="1""#))
            .collect();
        let pen = line.or_else(|| CellLine::read("0.5 #b1b5bb").flatten());
        let graphic = format!(
            r#"<wps:wsp><wps:cNvCnPr/><wps:spPr><a:xfrm{flips}><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="line"><a:avLst/></a:prstGeom>{}</wps:spPr><wps:bodyPr/></wps:wsp>"#,
            emu(size[0]),
            emu(size[1]),
            outline(pen, heads)
        );
        let spot = node.placed().map(|placed| Spot {
            at: [from[0].min(to[0]), from[1].min(to[1])],
            ..Spot::of(placed)
        });
        let drawing = self.place_drawing(spot.as_ref(), size, ("Line", ""), (SHAPE, &graphic));
        self.put_apart(node, &modern(&drawing), spot.is_some());
    }
}

/// About how high the lines are that this holds, which Word measures itself.
fn height_of(node: Node<'_>, house: &HouseStyle, width: f32) -> f32 {
    let lines = node
        .children()
        .filter(|child| super::block_kind(child.kind()));
    lines
        .map(|line| {
            let size = house.line_size(line.kind());
            let long = folio_print::text_width(&visible(line), house.font, size, false);
            (long / width).ceil().max(1.) * size * 1.25 * house.line_spacing
                + house.paragraph_spacing
        })
        .sum()
}

/// What is cut away of a picture, in thousandths of a percent.
fn cut(crop: Crop) -> String {
    if crop.is_none() {
        return String::new();
    }
    let [l, t, r, b] =
        [crop.left, crop.top, crop.right, crop.bottom].map(|side| u32::from(side) * 100);
    format!(r#"<a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/>"#)
}
