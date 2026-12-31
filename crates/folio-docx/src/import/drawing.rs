//! What stands apart from the lines: pictures, texts in boxes, shapes and lines, as Word has
//! them today and as it had them before.

use std::fmt::Write as _;

use folio_format::{
    BoxLook, CellLine, Fade, Fill, LineStyle, Measure, Pattern, TextColor, Weight, is_dark,
    write_word,
};
use roxmltree::Document;

use super::{
    Importer, Inline, LossKind, LossLocation, Sheet, XmlNode, accepted, attr, blip_crop, child,
    drawing_tag, form, named, rel_attr, text, word_drawing, wp_tag,
};
use crate::{DocxError, shapes};

const POINT: f32 = 12_700.;

/// The colours that a theme has names for.
#[derive(Clone, Copy)]
pub(super) struct Palette {
    colors: [Option<[u8; 3]>; 12],
}

/// Those of Office, for a file without a theme.
impl Default for Palette {
    fn default() -> Self {
        let colors = [
            [0x00, 0x00, 0x00],
            [0xff, 0xff, 0xff],
            [0x44, 0x54, 0x6a],
            [0xe7, 0xe6, 0xe6],
            [0x44, 0x72, 0xc4],
            [0xed, 0x7d, 0x31],
            [0xa5, 0xa5, 0xa5],
            [0xff, 0xc0, 0x00],
            [0x5b, 0x9b, 0xd5],
            [0x70, 0xad, 0x47],
            [0x05, 0x63, 0xc1],
            [0x95, 0x4f, 0x72],
        ];
        Self {
            colors: colors.map(Some),
        }
    }
}

const NAMES: [&str; 12] = [
    "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

impl Palette {
    pub fn read(theme: &Document<'_>) -> Self {
        let mut own = Self::default();
        let scheme = theme
            .descendants()
            .find(|node| node.tag_name().name() == "clrScheme");
        for node in scheme.into_iter().flat_map(|scheme| scheme.children()) {
            let place = NAMES
                .iter()
                .position(|name| *name == node.tag_name().name());
            let Some(place) = place else { continue };
            let color = node.children().find(roxmltree::Node::is_element);
            own.colors[place] = color.and_then(|color| {
                rgb(color
                    .attribute("lastClr")
                    .or_else(|| color.attribute("val"))?)
            });
        }
        own
    }

    fn named(&self, name: &str) -> Option<[u8; 3]> {
        let name = match name {
            "tx1" => "dk1",
            "bg1" => "lt1",
            "tx2" => "dk2",
            "bg2" => "lt2",
            name => name,
        };
        let place = NAMES.iter().position(|own| *own == name)?;
        self.colors[place].or(match name {
            "dk1" => Some([0; 3]),
            "lt1" => Some([255; 3]),
            _ => None,
        })
    }

    /// The colour that a node holds, and how much of it is there, of one. `base` is what a style
    /// puts in the place of `phClr`.
    fn color(&self, holder: XmlNode<'_>, base: Option<[u8; 3]>) -> Option<([u8; 3], f32)> {
        let node = holder.children().find(|node| {
            matches!(
                node.tag_name().name(),
                "srgbClr" | "schemeClr" | "sysClr" | "prstClr"
            )
        })?;
        let value = node.attribute("val")?;
        let color = match node.tag_name().name() {
            "srgbClr" => rgb(value)?,
            "schemeClr" if value == "phClr" => base?,
            "schemeClr" => self.named(value)?,
            "sysClr" => rgb(node.attribute("lastClr").unwrap_or("000000"))?,
            _ => css(value)?,
        };
        let mut color = color.map(|part| f32::from(part) / 255.);
        let mut opacity = 1.;
        for change in node.children().filter(roxmltree::Node::is_element) {
            let Some(part) = change
                .attribute("val")
                .and_then(|part| part.parse::<f32>().ok())
                .map(|part| part / 100_000.)
            else {
                continue;
            };
            match change.tag_name().name() {
                "alpha" => opacity = part.clamp(0., 1.),
                "shade" => color = color.map(|own| own * part),
                "tint" => color = color.map(|own| own * part + 1. - part),
                "lumMod" => color = with_light(color, |light| light * part),
                "lumOff" => color = with_light(color, |light| light + part),
                _ => {}
            }
        }
        let color = color.map(|part| (part.clamp(0., 1.) * 255.).round() as u8);
        Some((color, opacity))
    }

    /// `None` where nothing is said, and `Some(None)` where it says that there is no fill.
    fn fill(&self, holder: XmlNode<'_>, base: Option<[u8; 3]>) -> Option<Option<Fill>> {
        holder
            .children()
            .find_map(|node| match node.tag_name().name() {
                "noFill" => Some(None),
                "solidFill" => Some(plain(self.color(node, base))),
                "gradFill" => {
                    let part =
                        |node: XmlNode<'_>, name: &str| node.attribute(name)?.parse::<f32>().ok();
                    let stops = node
                        .descendants()
                        .filter(|node| node.tag_name().name() == "gs");
                    let stops = stops.filter_map(|stop| {
                        let (color, opacity) = self.color(stop, base)?;
                        let at = part(stop, "pos").unwrap_or(0.) / 100_000.;
                        Some((at, color, opacity))
                    });
                    let mut stops: Vec<_> = stops.collect();
                    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let mut ways = node.children();
                    let is_out = ways.any(|node| node.tag_name().name() == "path");
                    let mut ways = node.children();
                    let line = ways.find(|node| node.tag_name().name() == "lin");
                    let angle = line.and_then(|line| part(line, "ang")).unwrap_or(0.) / 60_000.;
                    Some(Fill::of_stops(&stops, (!is_out).then_some(angle)))
                }
                "pattFill" => {
                    let fore = node
                        .children()
                        .find(|node| node.tag_name().name() == "fgClr");
                    Some(plain(fore.and_then(|fore| self.color(fore, base))))
                }
                _ => None,
            })
    }
}

fn plain(color: Option<([u8; 3], f32)>) -> Option<Fill> {
    color.map(|(color, opacity)| Fill::plain(color, opacity))
}

fn rgb(digits: &str) -> Option<[u8; 3]> {
    match TextColor::read(&format!("#{digits}"))? {
        TextColor::Rgb(rgb) => Some(rgb),
        _ => None,
    }
}

/// Colours that Office and the old drawings write with a name.
fn css(name: &str) -> Option<[u8; 3]> {
    Some(match name {
        "black" => [0; 3],
        "white" => [255; 3],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "lime" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "gray" | "grey" => [128; 3],
        "silver" => [192; 3],
        "maroon" => [128, 0, 0],
        "navy" => [0, 0, 128],
        "teal" => [0, 128, 128],
        "purple" => [128, 0, 128],
        "olive" => [128, 128, 0],
        "aqua" => [0, 255, 255],
        "fuchsia" => [255, 0, 255],
        _ => return None,
    })
}

/// The same colour with another lightness.
fn with_light(color: [f32; 3], change: impl Fn(f32) -> f32) -> [f32; 3] {
    let most = color.iter().copied().fold(0., f32::max);
    let least = color.iter().copied().fold(1., f32::min);
    let light = (most + least) / 2.;
    let new = change(light).clamp(0., 1.);
    let spread = most - least;
    if spread == 0. {
        return [new; 3];
    }
    let full = |light: f32| 1. - (2. * light - 1.).abs();
    let scale = full(new) / full(light).max(0.0001);
    color.map(|part| (part - light) * scale + new)
}

/// A place on something that is drawn in its own measure.
#[derive(Clone, Copy)]
struct Map {
    from: [f32; 2],
    scale: [f32; 2],
    to: [f32; 2],
}

impl Map {
    fn place(self, room: Room) -> Room {
        Room {
            x: (room.x - self.from[0]) * self.scale[0] + self.to[0],
            y: (room.y - self.from[1]) * self.scale[1] + self.to[1],
            w: room.w * self.scale[0],
            h: room.h * self.scale[1],
        }
    }

    /// What is in `own` measures and fills `room`.
    fn into(own: Room, room: Room) -> Self {
        let scale = |to: f32, from: f32| if from > 0. { to / from } else { 1. };
        Self {
            from: [own.x, own.y],
            scale: [scale(room.w, own.w), scale(room.h, own.h)],
            to: [room.x, room.y],
        }
    }
}

/// Points from the corner of the whole drawing.
#[derive(Clone, Copy, Debug, Default)]
struct Room {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Where the corner of a drawing is, if not in the text.
#[derive(Clone, Copy, Debug, Default)]
struct Spot {
    /// From the corner of the paper if `on_page`, or else from the margin and the line.
    at: Option<[f32; 2]>,
    on_page: bool,
    around: bool,
    is_behind: bool,
    /// Where one that has the text above and below it stands.
    align: Option<&'static str>,
}

/// How something is drawn, whatever says it.
#[derive(Clone, Debug, Default)]
struct Paint {
    shape: Option<&'static str>,
    corner: Option<f32>,
    turn: f32,
    fill: Option<Fill>,
    line: Option<CellLine>,
}

/// The words of a group, in their order.
#[derive(Default)]
struct Words(String);

impl Words {
    fn push(&mut self, name: &str, value: &str) {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        self.0.push_str(&write_word(name, value));
    }

    fn close(self) -> String {
        match self.0.is_empty() {
            true => String::new(),
            false => format!(" {{{}}}", self.0),
        }
    }
}

fn cm(points: f32) -> Measure {
    Measure::of_points(points.clamp(-1690., 1690.))
}

fn color_word(color: [u8; 3]) -> String {
    form::color_of(color).to_string()
}

impl Spot {
    fn write(self, words: &mut Words, room: Room, has_size: bool) {
        if let Some([x, y]) = self.at {
            words.push("at", &format!("{},{}", cm(x + room.x), cm(y + room.y)));
        }
        if has_size {
            words.push(
                "box",
                &format!("{}x{}", cm(room.w.max(0.3)), cm(room.h.max(0.3))),
            );
        }
        if self.at.is_none() {
            if let Some(align) = self.align.filter(|_| has_size) {
                words.push("align", align);
            }
            return;
        }
        if self.on_page {
            words.push("place", "page");
        }
        if self.around {
            words.push("wrap", "around");
        }
        if self.is_behind {
            words.push("layer", "-1");
        }
    }
}

impl Paint {
    fn write(&self, words: &mut Words) {
        if let Some(shape) = self.shape.filter(|shape| *shape != "rectangle") {
            words.push("shape", shape);
        }
        if let Some(corner) = self.corner {
            words.push("corner", &Measure::new(corner.clamp(0., 500.)).to_string());
        }
        if self.turn != 0. {
            words.push("turn", &Measure::new(self.turn).to_string());
        }
        if let Some(Fill {
            color,
            opacity,
            fade,
        }) = self.fill
        {
            words.push("fill", &color_word(color));
            if let Some((color, way)) = fade {
                let color = form::color_of(color);
                words.push("fade", &Fade { color, way }.to_string());
            }
            if opacity < 0.995 {
                let part = ((1. - opacity) * 100.).round();
                words.push("transparency", &format!("{part}%"));
            }
        }
        if let Some(line) = self.line {
            words.push("border", &CellLine::write(Some(line)));
        }
    }
}

impl<'a> Importer<'a, '_> {
    /// What a drawing holds, and whether it was all understood.
    pub(super) fn drawing(
        &mut self,
        node: XmlNode<'a>,
        location: &LossLocation,
        out: &mut Vec<Inline>,
    ) -> Result<(), DocxError> {
        let is_nested = |inner: XmlNode<'a>| {
            let mut above = inner.ancestors().skip(1).take_while(|above| *above != node);
            above.any(|above| named(above, "txbxContent"))
        };
        let mut is_known = false;
        let drawings: Vec<_> = node
            .descendants()
            .filter(|&inner| word_drawing(inner) && accepted(inner) && !is_nested(inner))
            .collect();
        for drawing in drawings {
            is_known |= self.new_drawing(drawing, location, out)?;
        }
        let is_old = |inner: &XmlNode<'a>| {
            inner.tag_name().namespace() == Some(VML)
                && matches!(
                    inner.tag_name().name(),
                    "shape" | "rect" | "roundrect" | "oval" | "line" | "group"
                )
                && !inner.ancestors().skip(1).any(|above| {
                    above.tag_name().namespace() == Some(VML) && above.tag_name().name() == "group"
                })
        };
        let old: Vec<_> = node
            .descendants()
            .filter(|inner| is_old(inner) && accepted(*inner) && !is_nested(*inner))
            .collect();
        for shape in old {
            is_known |= self.old_drawing(shape, location, out)?;
        }
        if named(node, "object")
            || node.descendants().any(|inner| {
                !is_nested(inner)
                    && (named(inner, "object") || inner.tag_name().name() == "OLEObject")
            })
        {
            self.losses.add(location, LossKind::EmbeddedObjectFlattened);
            is_known = true;
        }
        is_known |= self.charts(node, location, out)?;
        if !is_known {
            let before = out.len();
            let mut paragraph = None;
            let texts = node
                .descendants()
                .filter(|&inner| (drawing_tag(inner, "t") || named(inner, "t")) && accepted(inner));
            for inner in texts {
                let Some(text) = inner.text() else { continue };
                let mut above = inner.ancestors().take_while(|above| above != &node);
                let own = above.find(|above| named(*above, "p") || drawing_tag(*above, "p"));
                if own.is_some() && own != paragraph {
                    let kind = match is_nested(inner) {
                        true => LossKind::TextBoxFlattened,
                        false => LossKind::DrawingFlattened,
                    };
                    self.losses.add(location, kind);
                    if !out.is_empty() {
                        out.push(Inline::Break);
                    }
                    paragraph = own;
                }
                text::push_text(out, text, Default::default());
            }
            if out.len() == before {
                self.losses.add(location, LossKind::DrawingFlattened);
            }
        }
        Ok(())
    }

    fn new_drawing(
        &mut self,
        drawing: XmlNode<'a>,
        location: &LossLocation,
        out: &mut Vec<Inline>,
    ) -> Result<bool, DocxError> {
        let find = |name| drawing.children().find(|&node| wp_tag(node, name));
        let number = |node: XmlNode<'_>, name| {
            node.attribute(name)
                .and_then(|value| value.parse::<f32>().ok())
                .map(|value| value / POINT)
        };
        let extent = find("extent");
        let size = |name| extent.and_then(|extent| number(extent, name));
        let room = Room {
            w: size("cx").unwrap_or(0.),
            h: size("cy").unwrap_or(0.),
            ..Room::default()
        };
        let named_as = find("docPr");
        if named_as.is_some_and(|node| matches!(node.attribute("hidden"), Some("1" | "true"))) {
            return Ok(true);
        }
        let alt = named_as
            .and_then(|node| node.attribute("descr"))
            .unwrap_or("")
            .replace(['\r', '\n'], " ");
        let spot = match wp_tag(drawing, "anchor") {
            true => anchored(drawing, room, self.sheet),
            false => Spot::default(),
        };
        let data = drawing
            .descendants()
            .find(|&node| drawing_tag(node, "graphicData"));
        let things: Vec<_> = data
            .into_iter()
            .flat_map(|data| data.children())
            .filter(roxmltree::Node::is_element)
            .collect();
        let mut is_known = false;
        for thing in things {
            is_known |= self.thing(thing, room, None, spot, &alt, location, out)?;
        }
        Ok(is_known)
    }

    fn thing(
        &mut self,
        node: XmlNode<'a>,
        whole: Room,
        map: Option<Map>,
        spot: Spot,
        alt: &str,
        location: &LossLocation,
        out: &mut Vec<Inline>,
    ) -> Result<bool, DocxError> {
        let part = |name: &str| {
            node.children()
                .find(|child| child.tag_name().name() == name)
        };
        let properties = part("spPr").or_else(|| part("grpSpPr"));
        let xfrm =
            properties.and_then(|own| own.children().find(|&node| drawing_tag(node, "xfrm")));
        let measure = |place: &str, size: &str| {
            let of = |name: &str| xfrm?.children().find(|&node| drawing_tag(node, name));
            let value = |node: XmlNode<'_>, name| {
                let value = node.attribute(name).and_then(|value| value.parse().ok());
                value.map(|value: f32| value / POINT)
            };
            let (at, extent) = (of(place)?, of(size)?);
            Some(Room {
                x: value(at, "x")?,
                y: value(at, "y")?,
                w: value(extent, "cx")?,
                h: value(extent, "cy")?,
            })
        };
        // One that stands alone is as large as the drawing.
        let room = match map {
            Some(map) => measure("off", "ext").map_or(whole, |own| map.place(own)),
            None => whole,
        };
        match node.tag_name().name() {
            "pic" => {
                let blip = node
                    .descendants()
                    .find(|&node| drawing_tag(node, "blip") && accepted(node));
                let Some(blip) = blip else { return Ok(false) };
                let own = node
                    .descendants()
                    .find(|node| node.tag_name().name() == "cNvPr")
                    .and_then(|node| node.attribute("descr"));
                let alt = match alt.is_empty() {
                    true => own.unwrap_or("").replace(['\r', '\n'], " "),
                    false => alt.to_owned(),
                };
                let mut paint = self.paint(node, room);
                paint.fill = None;
                self.picture(blip, &alt, room, map.is_some(), spot, paint, location, out)?;
                Ok(true)
            }
            "wgp" | "grpSp" | "wpc" => {
                let inner = measure("chOff", "chExt").filter(|own| own.w > 0. && own.h > 0.);
                let map = match inner {
                    Some(own) => Map::into(own, room),
                    None => Map::into(
                        Room {
                            x: 0.,
                            y: 0.,
                            ..room
                        },
                        room,
                    ),
                };
                let mut is_known = false;
                for inner in node.children().filter(roxmltree::Node::is_element) {
                    if matches!(
                        inner.tag_name().name(),
                        "pic" | "wgp" | "grpSp" | "wsp" | "cxnSp"
                    ) {
                        is_known |= self.thing(inner, room, Some(map), spot, "", location, out)?;
                    }
                }
                Ok(is_known)
            }
            "wsp" | "cxnSp" => {
                let paint = self.paint(node, room);
                let geometry = geometry(node);
                let is_line = matches!(
                    geometry,
                    Some("line" | "straightConnector1" | "bentConnector3" | "curvedConnector3")
                );
                if is_line {
                    let is_on = |name| {
                        xfrm.and_then(|own| own.attribute(name))
                            .is_some_and(|value| matches!(value, "1" | "true"))
                    };
                    let arrow = self.arrow(node);
                    let ends = [is_on("flipH"), is_on("flipV")];
                    out.extend(line(room, ends, paint.line, arrow, spot));
                    return Ok(true);
                }
                let content = part("txbx")
                    .and_then(|text| child(text, "txbxContent"))
                    .filter(|content| shows_text(*content));
                let body = part("bodyPr");
                let inset = |name, usual: f32| {
                    body.and_then(|body| body.attribute(name))
                        .and_then(|value| value.parse::<f32>().ok())
                        .map_or(usual, |value| value / POINT)
                };
                // The insets are from the room that the form has for words.
                let form = paint.shape.and_then(slide_format::Shape::from_name);
                let free = form.map_or([0.; 4], |form| {
                    let text = shapes::text_room(form, room.w, room.h, paint.corner);
                    [
                        text.top,
                        room.w - text.left - text.width,
                        room.h - text.top - text.height,
                        text.left,
                    ]
                });
                let margins = [
                    inset("tIns", 3.6) + free[0],
                    inset("rIns", 7.2) + free[1],
                    inset("bIns", 3.6) + free[2],
                    inset("lIns", 7.2) + free[3],
                ];
                let vertical = match body.and_then(|body| body.attribute("anchor")) {
                    Some("ctr") => Some("middle"),
                    Some("b") => Some("bottom"),
                    _ => None,
                };
                // The style of a shape can say another colour for its text.
                let ink = part("style")
                    .and_then(|style| style.children().find(|&node| drawing_tag(node, "fontRef")))
                    .and_then(|font| self.palette.color(font, None))
                    .map(|(color, _)| color)
                    .filter(|color| paint.fill.is_some() && is_light(*color));
                self.box_of(content, room, spot, paint, margins, vertical, ink, out)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// How a shape or a picture says that it looks.
    fn paint(&self, node: XmlNode<'a>, room: Room) -> Paint {
        let part = |name: &str| {
            node.children()
                .find(|child| child.tag_name().name() == name)
        };
        let Some(own) = part("spPr") else {
            return Paint::default();
        };
        let of_style = |name: &str| {
            let style = part("style")?;
            let node = style.children().find(|&node| drawing_tag(node, name))?;
            let index: u32 = node.attribute("idx")?.parse().ok()?;
            (index > 0).then(|| (index, self.palette.color(node, None)))
        };
        let fill = self.palette.fill(own, None);
        let fill = fill.unwrap_or_else(|| plain(of_style("fillRef").and_then(|(_, color)| color)));
        let line = own.children().find(|&node| drawing_tag(node, "ln"));
        let styled = of_style("lnRef");
        let color = line.and_then(|line| self.palette.fill(line, None));
        let color = color.map(|fill| fill.map(|fill| (fill.mean(), fill.opacity)));
        let color = color.unwrap_or_else(|| styled.and_then(|(_, color)| color));
        let width = line
            .and_then(|line| line.attribute("w")?.parse::<f32>().ok())
            .map(|width| width / POINT);
        let width = width.unwrap_or(match styled {
            Some((1, _)) => 0.5,
            Some((2, _)) => 1.,
            Some(_) => 1.5,
            None => 0.75,
        });
        let dash = line.and_then(|line| {
            let node = line
                .children()
                .find(|&node| drawing_tag(node, "prstDash"))?;
            node.attribute("val")
        });
        let pattern = match dash {
            None | Some("solid") => Pattern::Solid,
            Some("dot" | "sysDot") => Pattern::Dotted,
            Some(_) => Pattern::Dashed,
        };
        let xfrm = own.children().find(|&node| drawing_tag(node, "xfrm"));
        let flag = |name| {
            xfrm.and_then(|xfrm| xfrm.attribute(name))
                .is_some_and(|value| matches!(value, "1" | "true"))
        };
        let turn = xfrm
            .and_then(|xfrm| xfrm.attribute("rot")?.parse::<f32>().ok())
            .map_or(0., |turn| turn / 60_000.);
        let known =
            geometry(node).and_then(|name| shapes::known(name, (flag("flipH"), flag("flipV"))));
        let turn = (turn + known.map_or(0., |(_, turn)| turn)) % 360.;
        let shape = known.map(|(shape, _)| shape.name());
        let corner = (shape == Some("rounded"))
            .then(|| {
                let adjust = own.descendants().find(|&node| drawing_tag(node, "gd"))?;
                let value = adjust.attribute("fmla")?.strip_prefix("val ")?;
                Some(value.parse::<f32>().ok()? / 100_000. * room.w.min(room.h))
            })
            .flatten();
        // The usual corner of Office is a little smaller than ours.
        let corner = corner.or((shape == Some("rounded")).then(|| room.w.min(room.h) * 0.166_67));
        Paint {
            shape,
            corner,
            turn,
            fill,
            line: color.and_then(|(color, _)| pen(width, pattern, color)),
        }
    }

    fn arrow(&self, node: XmlNode<'a>) -> Option<&'static str> {
        let has = |name: &str| {
            node.descendants().any(|node| {
                drawing_tag(node, name) && node.attribute("type").is_some_and(|kind| kind != "none")
            })
        };
        match (has("headEnd"), has("tailEnd")) {
            (true, true) => Some("both"),
            (true, false) => Some("start"),
            (false, true) => Some("end"),
            (false, false) => None,
        }
    }

    fn picture(
        &mut self,
        blip: XmlNode<'a>,
        alt: &str,
        room: Room,
        is_part: bool,
        spot: Spot,
        paint: Paint,
        location: &LossLocation,
        out: &mut Vec<Inline>,
    ) -> Result<(), DocxError> {
        self.charge_repeated_text(alt.len())?;
        let Some(path) = self.image(rel_attr(blip, "embed"), location)? else {
            text::push_text(out, alt, Default::default());
            return Ok(());
        };
        let crop = blip_crop(blip);
        let is_plain = paint.line.is_none()
            && paint.turn == 0.
            && paint.shape.is_none_or(|shape| shape == "rectangle");
        if self.in_cell || spot.at.is_none() && !is_part && is_plain {
            out.push(Inline::Image(text::Image {
                path,
                alt: alt.to_owned(),
                size: (room.w > 0. && room.h > 0.).then_some((room.w, room.h)),
                crop,
                align: spot.align,
            }));
            return Ok(());
        }
        let mut words = Words::default();
        spot.write(&mut words, room, room.w > 0. && room.h > 0.);
        if !crop.is_none() {
            words.push("crop", &crop.to_string());
        }
        paint.write(&mut words);
        let lines = format!("![{}]({path}){}", text::literal(alt), words.close());
        out.push(Inline::Apart(lines, spot.at.is_none()));
        Ok(())
    }

    /// A text in a box, or a shape without one.
    fn box_of(
        &mut self,
        content: Option<XmlNode<'a>>,
        room: Room,
        spot: Spot,
        paint: Paint,
        margins: [f32; 4],
        vertical: Option<&str>,
        ink: Option<[u8; 3]>,
        out: &mut Vec<Inline>,
    ) -> Result<(), DocxError> {
        if content.is_none() && paint.fill.is_none() && paint.line.is_none() {
            return Ok(());
        }
        // One in another becomes a part of its text.
        if self.boxes > 0 {
            if let Some(content) = content {
                let lines = self.held(content, room.w, self.behind)?;
                out.push(Inline::Apart(lines, true));
            }
            return Ok(());
        }
        // One in the text is a box around lines of the text, which has no other form and no height.
        if spot.at.is_none() {
            let Some(content) = content else {
                self.losses
                    .add(&LossLocation::Document, LossKind::DrawingFlattened);
                return Ok(());
            };
            let [top, right, bottom, left] = margins;
            let look = BoxLook {
                fill: paint.fill.map(|fill| form::color_of(fill.color)),
                border: paint.line,
                corner: paint.corner.unwrap_or_default().clamp(0., 500.),
                padding: [(top + bottom) / 2., (left + right) / 2.].map(|pad| pad.clamp(0., 72.)),
            };
            let ink = std::mem::replace(&mut self.ink, ink.map(form::color_of));
            self.boxes += 1;
            let lines = self.held(content, (room.w - left - right).max(1.), look.fill);
            self.boxes -= 1;
            self.ink = ink;
            let lines = format!("{}\n{}\n:::", look.head(), lines?);
            out.push(Inline::Apart(lines, true));
            return Ok(());
        }
        let mut words = Words::default();
        // There `align` is where the words stand.
        let spot = Spot {
            align: None,
            ..spot
        };
        spot.write(&mut words, room, true);
        paint.write(&mut words);
        let mut lines = String::new();
        if let Some(content) = content {
            let [top, right, bottom, left] = margins;
            let is_framed = paint.fill.is_some() || paint.line.is_some();
            let form = paint.shape.and_then(slide_format::Shape::from_name);
            let form = form.unwrap_or(slide_format::Shape::Rectangle);
            let usual = match is_framed {
                true => form.margins(room.w, room.h, slide_format::PAD),
                false => slide_format::Margins::default(),
            };
            let usual = [usual.top, usual.side, usual.bottom, usual.side];
            let margins = [top, right, bottom, left];
            let is_usual = margins
                .iter()
                .zip(usual)
                .all(|(own, usual)| (own - usual).abs() < 0.3);
            if !is_usual {
                let margins = margins.map(|margin| Measure::new(margin.clamp(0., 500.)));
                words.push(
                    "margin",
                    &margins.map(|margin| margin.to_string()).join(","),
                );
            }
            if let Some(vertical) = vertical {
                words.push("vertical", vertical);
            }
            if let Some(ink) = ink {
                words.push("color", &color_word(ink));
            }
            let ink = ink.map(form::color_of);
            let ink = std::mem::replace(&mut self.ink, ink);
            self.boxes += 1;
            let held = self.held(content, (room.w - left - right).max(1.), None);
            self.boxes -= 1;
            self.ink = ink;
            for line in held?.lines() {
                write!(lines, "\n{}{line}", if line.is_empty() { "" } else { "  " }).unwrap();
            }
        }
        let lines = format!("[text]{}{lines}", words.close());
        out.push(Inline::Apart(lines, false));
        Ok(())
    }
}

fn is_light(color: [u8; 3]) -> bool {
    !is_dark(color)
}

fn pen(width: f32, pattern: Pattern, color: [u8; 3]) -> Option<CellLine> {
    let width = width.clamp(*Weight::POINTS.start(), *Weight::POINTS.end());
    let color = form::color_of(color);
    Some(CellLine {
        style: LineStyle {
            weight: Weight::new((width * 100.).round() / 100.)?,
            pattern,
        },
        color: Some(color).filter(|color| *color != TextColor::Black),
    })
}

/// A line from one corner of its room to the other. In the text only a level one can stand.
fn line(
    room: Room,
    [flip_x, flip_y]: [bool; 2],
    pen: Option<CellLine>,
    arrow: Option<&str>,
    spot: Spot,
) -> Option<Inline> {
    let pen = pen?;
    let mut words = Words::default();
    if let Some([x, y]) = spot.at {
        let (left, right) = (x + room.x, x + room.x + room.w);
        let (top, bottom) = (y + room.y, y + room.y + room.h);
        let (from_x, to_x) = if flip_x { (right, left) } else { (left, right) };
        let (from_y, to_y) = if flip_y { (bottom, top) } else { (top, bottom) };
        words.push("at", &format!("{},{}", cm(from_x), cm(from_y)));
        words.push("to", &format!("{},{}", cm(to_x), cm(to_y)));
        if spot.on_page {
            words.push("place", "page");
        }
        if spot.is_behind {
            words.push("layer", "-1");
        }
    }
    words.push("border", &CellLine::write(Some(pen)));
    if let Some(arrow) = arrow {
        words.push("arrow", arrow);
    }
    Some(Inline::Apart(
        format!("[line]{}", words.close()),
        spot.at.is_none(),
    ))
}

fn geometry<'a>(node: XmlNode<'a>) -> Option<&'a str> {
    let own = node
        .children()
        .find(|child| child.tag_name().name() == "spPr")?;
    let geometry = own.children().find(|&node| drawing_tag(node, "prstGeom"))?;
    geometry.attribute("prst")
}

/// Whether a box has more than an empty line in it.
fn shows_text(content: XmlNode<'_>) -> bool {
    content
        .descendants()
        .filter(|&node| named(node, "p") || named(node, "tbl"))
        .any(super::shows)
}

/// Where a drawing stands that Word anchors to a paragraph.
fn anchored(drawing: XmlNode<'_>, room: Room, sheet: Sheet) -> Spot {
    let find = |name| drawing.children().find(|&node| wp_tag(node, name));
    let is_behind = matches!(drawing.attribute("behindDoc"), Some("1" | "true"));
    let around = ["wrapSquare", "wrapTight", "wrapThrough"]
        .iter()
        .any(|name| find(name).is_some());
    let place = |name| {
        // One that is a part of the page also says how much that was.
        let mut all = drawing
            .descendants()
            .take_while(|node| !drawing_tag(*node, "graphic"))
            .filter(|&node| wp_tag(node, name));
        let has_place = |node: &XmlNode<'_>| {
            let mut own = node.children();
            own.any(|node| wp_tag(node, "posOffset") || wp_tag(node, "align"))
        };
        let node = all.find(has_place)?;
        let from = node.attribute("relativeFrom").unwrap_or("column");
        let said = |name| {
            let node = node.children().find(|&node| wp_tag(node, name));
            node.and_then(|node| node.text()).map(str::trim)
        };
        let offset = said("posOffset").and_then(|text| text.parse::<f32>().ok());
        Some((
            from,
            said("align"),
            offset.map_or(0., |offset| offset / POINT),
        ))
    };
    let (from_x, align_x, x) = place("positionH").unwrap_or(("column", None, 0.));
    let (from_y, align_y, y) = place("positionV").unwrap_or(("paragraph", None, 0.));
    sheet.spot(
        room,
        (from_x, align_x, x),
        (from_y, align_y, y),
        find("wrapTopAndBottom").is_some(),
        around,
        is_behind,
    )
}

impl Sheet {
    /// The words are those that Word has for places on a page.
    fn spot(
        self,
        room: Room,
        (from_x, align_x, x): (&str, Option<&str>, f32),
        (from_y, align_y, y): (&str, Option<&str>, f32),
        is_alone: bool,
        around: bool,
        is_behind: bool,
    ) -> Spot {
        let (start, width) = match from_x {
            "page" => (0., self.width),
            "leftMargin" | "left-margin-area" | "insideMargin" => (0., self.left),
            "rightMargin" | "right-margin-area" | "outsideMargin" => {
                (self.width - self.right, self.right)
            }
            _ => (self.left, self.width - self.left - self.right),
        };
        let place = |start: f32, length: f32, own: f32, align, offset| match align {
            Some("center") => start + (length - own) / 2.,
            Some("right" | "bottom" | "outside") => start + length - own,
            Some(_) => start,
            None => start + offset,
        };
        let x = place(start, width, room.w, align_x, x);
        let on_page = match from_y {
            "page" => Some((0., self.height)),
            "margin" => Some((self.top, self.height - self.top - self.bottom)),
            "topMargin" | "top-margin-area" => Some((0., self.top)),
            "bottomMargin" | "bottom-margin-area" => Some((self.height - self.bottom, self.bottom)),
            _ => None,
        };
        if is_alone && on_page.is_none() {
            // The text is above and below it, as with a line of its own.
            let middle = x + room.w / 2. - self.left;
            let part = middle / (self.width - self.left - self.right).max(1.);
            let is_wide = room.w > (self.width - self.left - self.right) * 0.9;
            return Spot {
                align: match part {
                    _ if is_wide => None,
                    part if (0.4..0.6).contains(&part) => Some("center"),
                    part if part >= 0.6 => Some("right"),
                    _ => None,
                },
                ..Spot::default()
            };
        }
        let at = match on_page {
            Some((start, height)) => [x, place(start, height, room.h, align_y, y)],
            None => [x - self.left, place(0., 0., 0., None, y)],
        };
        Spot {
            at: Some(at),
            on_page: on_page.is_some(),
            around: around || is_alone,
            is_behind,
            align: None,
        }
    }
}

// ---- As it was before ----

const VML: &str = "urn:schemas-microsoft-com:vml";

/// What a `style` says, as in a web page.
fn styled<'a>(node: XmlNode<'a>, name: &str) -> Option<&'a str> {
    let style = node.attribute("style")?;
    let parts = style.split(';').filter_map(|part| part.split_once(':'));
    let mut own = parts.filter(|(own, _)| own.trim().eq_ignore_ascii_case(name));
    own.next().map(|(_, value)| value.trim())
}

/// A length in points. One without a unit is in the measure of its group, or in pixels.
fn length(value: &str) -> Option<f32> {
    let split = value
        .find(|sign: char| sign.is_ascii_alphabetic() || sign == '%')
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let number: f32 = number.trim().parse().ok()?;
    let one = match unit.trim() {
        "pt" | "" => 1.,
        "in" => 72.,
        "cm" => 72. / 2.54,
        "mm" => 7.2 / 2.54,
        "pc" | "pi" => 12.,
        "px" => 0.75,
        "emu" => 1. / POINT,
        _ => return None,
    };
    Some(number * one).filter(|points| points.is_finite())
}

impl<'a> Importer<'a, '_> {
    fn old_drawing(
        &mut self,
        node: XmlNode<'a>,
        location: &LossLocation,
        out: &mut Vec<Inline>,
    ) -> Result<bool, DocxError> {
        // A text that is drawn large behind the page is a field of the page setup.
        if let Some(words) = node.descendants().find_map(|node| node.attribute("string")) {
            if self.holding == 0 {
                text::push_text(out, words, Default::default());
            }
            return Ok(true);
        }
        let measure = |name| styled(node, name).and_then(length).unwrap_or(0.);
        let room = Room {
            x: 0.,
            y: 0.,
            w: measure("width"),
            h: measure("height"),
        };
        let is_placed = styled(node, "position") == Some("absolute");
        let wrap = node
            .children()
            .find(|node| node.tag_name().name() == "wrap");
        let wrap = wrap.and_then(|node| node.attribute("type"));
        let spot = match is_placed {
            false => Spot::default(),
            true => {
                let from = |name, usual| styled(node, name).unwrap_or(usual);
                let align = |name| styled(node, name).filter(|value| *value != "absolute");
                let from_y = match from("mso-position-vertical-relative", "text") {
                    "text" | "line" => "paragraph",
                    from => from,
                };
                let from_x = match from("mso-position-horizontal-relative", "text") {
                    "text" | "char" => "column",
                    from => from,
                };
                let layer = styled(node, "z-index").and_then(|layer| layer.parse::<i64>().ok());
                let left = measure("margin-left") + measure("left");
                let top = measure("margin-top") + measure("top");
                self.sheet.spot(
                    room,
                    (from_x, align("mso-position-horizontal"), left),
                    (from_y, align("mso-position-vertical"), top),
                    wrap == Some("topAndBottom"),
                    matches!(wrap, Some("square" | "tight" | "through")),
                    layer.is_some_and(|layer| layer < 0),
                )
            }
        };
        self.old_thing(node, room, spot, false, location, out)
    }

    fn old_thing(
        &mut self,
        node: XmlNode<'a>,
        room: Room,
        spot: Spot,
        is_part: bool,
        location: &LossLocation,
        out: &mut Vec<Inline>,
    ) -> Result<bool, DocxError> {
        let pair = |name| {
            let (one, other) = node.attribute(name)?.split_once(',')?;
            let number = |text: &str| match text.trim() {
                "" => Some(0.),
                text => length(text),
            };
            Some([number(one)?, number(other)?])
        };
        if node.tag_name().name() == "group" {
            let [w, h] = pair("coordsize").unwrap_or([1000.; 2]);
            let [x, y] = pair("coordorigin").unwrap_or([0.; 2]);
            let map = Map::into(Room { x, y, w, h }, room);
            let mut is_known = false;
            for inner in node.children().filter(roxmltree::Node::is_element) {
                if inner.tag_name().namespace() != Some(VML)
                    || inner.tag_name().name() == "shapetype"
                {
                    continue;
                }
                let measure = |name| styled(inner, name).and_then(length).unwrap_or(0.);
                let own = map.place(Room {
                    x: measure("left"),
                    y: measure("top"),
                    w: measure("width"),
                    h: measure("height"),
                });
                is_known |= self.old_thing(inner, own, spot, true, location, out)?;
            }
            return Ok(is_known);
        }
        let part = |name: &str| {
            node.children()
                .find(|child| child.tag_name().name() == name)
        };
        let paint = old_paint(node, room);
        if node.tag_name().name() == "line" {
            let (Some(from), Some(to)) = (pair("from"), pair("to")) else {
                return Ok(false);
            };
            let own = Room {
                x: from[0].min(to[0]),
                y: from[1].min(to[1]),
                w: (from[0] - to[0]).abs(),
                h: (from[1] - to[1]).abs(),
            };
            let own = Room {
                x: own.x + room.x,
                y: own.y + room.y,
                ..own
            };
            let flips = [from[0] > to[0], from[1] > to[1]];
            out.extend(line(own, flips, paint.line, None, spot));
            return Ok(true);
        }
        if let Some(data) = part("imagedata") {
            let alt = node
                .attribute("alt")
                .unwrap_or("")
                .replace(['\r', '\n'], " ");
            self.charge_repeated_text(alt.len())?;
            let Some(path) = self.image(rel_attr(data, "id"), location)? else {
                text::push_text(out, &alt, Default::default());
                return Ok(true);
            };
            if self.in_cell || spot.at.is_none() && !is_part {
                out.push(Inline::Image(text::Image {
                    path,
                    alt,
                    size: (room.w > 0. && room.h > 0.).then_some((room.w, room.h)),
                    crop: Default::default(),
                    align: spot.align,
                }));
                return Ok(true);
            }
            let mut words = Words::default();
            spot.write(&mut words, room, room.w > 0. && room.h > 0.);
            let lines = format!("![{}]({path}){}", text::literal(&alt), words.close());
            out.push(Inline::Apart(lines, spot.at.is_none()));
            return Ok(true);
        }
        let text = part("textbox");
        let content = text
            .and_then(|text| child(text, "txbxContent"))
            .filter(|content| shows_text(*content));
        let mut margins = [3.6, 7.2, 3.6, 7.2];
        if let Some(inset) = text.and_then(|text| text.attribute("inset")) {
            // From the left, above, from the right and below.
            for (part, at) in inset.split(',').zip([3, 0, 1, 2]) {
                margins[at] = length(part).unwrap_or(margins[at]);
            }
        }
        let vertical = match styled(node, "v-text-anchor") {
            Some("middle") => Some("middle"),
            Some("bottom") => Some("bottom"),
            _ => None,
        };
        if room.w <= 0. || room.h <= 0. {
            return Ok(false);
        }
        self.box_of(content, room, spot, paint, margins, vertical, None, out)?;
        Ok(true)
    }
}

fn old_paint(node: XmlNode<'_>, room: Room) -> Paint {
    let color = |name| {
        let value = node.attribute(name)?;
        // `#4f81bd [3204]` says also which colour of the theme that is.
        let value = value.split_whitespace().next()?;
        value.strip_prefix('#').map_or_else(|| css(value), rgb)
    };
    let is_off = |name| matches!(node.attribute(name), Some("f" | "false"));
    let opacity = node
        .children()
        .find(|node| node.tag_name().name() == "fill")
        .and_then(|node| node.attribute("opacity"));
    let opacity = opacity.and_then(|text| match text.strip_suffix('f') {
        Some(parts) => parts.parse::<f32>().ok().map(|parts| parts / 65_536.),
        None => text.parse().ok(),
    });
    let shape = match node.tag_name().name() {
        "roundrect" => Some("rounded"),
        "oval" => Some("oval"),
        _ => None,
    };
    let is_picture = node
        .children()
        .any(|node| node.tag_name().name() == "imagedata");
    let line = (!is_off("stroked") && !is_picture).then(|| {
        let width = node.attribute("strokeweight").and_then(length);
        pen(
            width.unwrap_or(0.75),
            Pattern::Solid,
            color("strokecolor").unwrap_or([0; 3]),
        )
    });
    let turn = styled(node, "rotation").and_then(|turn| turn.parse::<f32>().ok());
    Paint {
        shape,
        corner: (shape == Some("rounded")).then(|| room.w.min(room.h) * 0.166_67),
        turn: turn.unwrap_or(0.) % 360.,
        fill: (!is_off("filled") && !is_picture)
            .then(|| color("fillcolor").unwrap_or([255; 3]))
            .map(|color| Fill::plain(color, opacity.unwrap_or(1.))),
        line: line.flatten(),
    }
}

/// The text that Word draws behind the pages, if a header has one.
pub(super) fn watermark<'a>(root: XmlNode<'a>) -> Option<&'a str> {
    root.descendants()
        .filter(|node| node.tag_name().name() == "textpath" && accepted(*node))
        .find_map(|node| node.attribute("string"))
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// How far something is from the edge of the paper that a section says, in points.
pub(super) fn sheet_of(section: Option<XmlNode<'_>>) -> Sheet {
    let of = |element: &str, name: &str| {
        let value = attr(child(section?, element)?, name)?;
        Some(value.parse::<f32>().ok()?.abs() / 20.)
    };
    let gutter = of("pgMar", "gutter").unwrap_or(0.);
    Sheet {
        width: of("pgSz", "w").unwrap_or(612.),
        height: of("pgSz", "h").unwrap_or(792.),
        left: of("pgMar", "left").unwrap_or(72.) + gutter,
        right: of("pgMar", "right").unwrap_or(72.),
        top: of("pgMar", "top").unwrap_or(72.),
        bottom: of("pgMar", "bottom").unwrap_or(72.),
    }
}
