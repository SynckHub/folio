//! The sections of the Word file: pages that are alike, with what stands at their top and foot.

use std::fmt::Write as _;

use folio_format::{
    Columns, Cover, Kind, LineCount, Node, NotePlace, Page, PageSetup, RunningLine, RunningPages,
};

use super::Writer;
use crate::{
    DocxError,
    package::{OFFICE_REL, WORD},
    running, twips,
};

/// How high a line is, in twips, that only holds the end of a section.
pub(crate) const SECTION_LINE: &str = "20";
/// The spacing of a line that only ends a section or holds what stands apart.
pub(crate) const SECTION_SPACING: &str =
    r#"<w:spacing w:after="0" w:line="20" w:lineRule="exact"/>"#;

/// How the pages of a section follow those before them.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum Start {
    #[default]
    Page,
    /// A new sheet of paper that is printed on both sides.
    Sheet,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Section {
    pub setup: PageSetup,
    pub cover: Option<Cover>,
    pub notes: NotePlace,
    /// The number of its first footnote, if it has one.
    pub first_note: usize,
    pub start: Start,
    /// Counts its pages from one again.
    pub restarts: bool,
}

impl Section {
    pub fn page(&self) -> Page {
        self.setup.page()
    }

    pub fn text_width(&self) -> u64 {
        let page = self.page();
        twips(page.width) - twips(page.left) - twips(page.right)
    }
}

/// Which part stands at the top or at the foot: on all pages, on the first one and on those with
/// an even number.
#[derive(Clone, Copy, Default)]
pub(super) struct Standing {
    all: Option<usize>,
    first: Option<usize>,
    even: Option<usize>,
}

/// A header or a footer of the Word file.
pub(super) struct Edge {
    pub is_footer: bool,
    /// All of it but its beginning and its end.
    pub body: String,
    /// Its number in the relationships of the document.
    pub id: usize,
}

const NAMES: [&str; 2] = ["header", "footer"];

impl Edge {
    pub fn name(&self) -> &'static str {
        NAMES[usize::from(self.is_footer)]
    }

    pub fn xml(&self, total: &str) -> String {
        let root = if self.is_footer { "ftr" } else { "hdr" };
        let body = self.body.replace(running::PAGES, total);
        format!(
            r#"<w:{root} xmlns:w="{WORD}" xmlns:r="{OFFICE_REL}" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"{}>{body}</w:{root}>"#,
            super::drawing::NAMESPACES
        )
    }
}

impl<'a> Writer<'a> {
    /// Lets those of a document that starts stand there. The ones that it does not have go on from
    /// the documents before it, but not on a cover.
    pub(super) fn stand(
        &mut self,
        part: usize,
        blocks: &[(Node<'a>, usize, bool)],
        is_cover: bool,
    ) -> Result<(), DocxError> {
        let mut before = match is_cover {
            true => {
                self.kept = self.kept.or(Some(self.standing));
                Default::default()
            }
            false => self.kept.take().unwrap_or(self.standing),
        };
        for (side, kind) in [Kind::Header, Kind::Footer].into_iter().enumerate() {
            let own = |pages| {
                let mut own = blocks.iter().map(|&(node, ..)| node);
                own.find(|node| node.kind() == kind && node.running_pages() == pages)
            };
            let [all, first, even] =
                [RunningPages::All, RunningPages::First, RunningPages::Even].map(own);
            if all.or(even).is_some() {
                before[side] = Standing::default();
            }
            before[side].first = None;
            let place = &mut before[side];
            for (node, place) in [
                (all, &mut place.all),
                (first, &mut place.first),
                (even, &mut place.even),
            ] {
                if let Some(node) = node {
                    *place = Some(self.edge_block(part, node)?);
                }
            }
        }
        self.standing = before;
        Ok(())
    }

    fn edge_block(&mut self, part: usize, node: Node<'a>) -> Result<usize, DocxError> {
        let is_footer = node.kind() == Kind::Footer;
        let apart = std::mem::take(&mut self.waiting);
        if !is_footer {
            self.waiting = self.watermark();
        }
        self.in_edges = true;
        let body = self.held(part, node, self.section.page().text_width(), None)?;
        self.in_edges = false;
        self.waiting = apart;
        Ok(self.edge(is_footer, body))
    }

    fn watermark(&self) -> String {
        let mut xml = String::new();
        if let Some(text) = self.fields.watermark() {
            running::write_watermark(&mut xml, text);
        }
        xml
    }

    /// The part with this in it.
    fn edge(&mut self, is_footer: bool, body: String) -> usize {
        // Those of the original are not shown: only the current ones are kept.
        if self.is_original {
            return 0;
        }
        let known = |own: &Edge| own.is_footer == is_footer && own.body == body;
        if let Some(at) = self.edges.iter().position(known) {
            return at;
        }
        let name = NAMES[usize::from(is_footer)];
        let target = format!("{name}{}.xml", self.edges.len() + 1);
        let id = self.relationship(name, target, false);
        self.edges.push(Edge {
            is_footer,
            body,
            id,
        });
        self.edges.len() - 1
    }

    /// What the page setup says stands there, as Folio shows it.
    fn edge_line(&mut self, is_footer: bool, line: &RunningLine) -> usize {
        let style = if is_footer { "Footer" } else { "Header" };
        let watermark = match is_footer {
            true => String::new(),
            false => self.watermark(),
        };
        let mut body = format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>"#);
        running::paragraph(&mut body, line, self.section.text_width(), &watermark);
        body.push_str("</w:p>");
        self.edge(is_footer, body)
    }

    /// Ends the pages so far, which Word describes at their end. The paragraph that holds that
    /// takes next to no room.
    pub(super) fn end_section(&mut self) {
        self.flush_waiting();
        write!(
            self.body,
            r#"<w:p><w:pPr>{SECTION_SPACING}<w:rPr><w:sz w:val="2"/></w:rPr>"#
        )
        .unwrap();
        self.write_section();
        self.body.push_str("</w:pPr></w:p>");
    }

    pub(super) fn write_section(&mut self) {
        let section = self.section;
        let is_cover = section.cover.is_some();
        let fields = self.fields;
        let standing = self.standing;
        let has_first = standing.iter().any(|own| own.first.is_some());
        let mut references = String::new();
        for (side, line) in [fields.header(), fields.footer()].into_iter().enumerate() {
            let is_footer = side == 1;
            let own = standing[side];
            let line = if is_cover {
                RunningLine::default()
            } else {
                line
            };
            let back = match fields.two_sided() {
                true => line.clone().mirrored(),
                false => line.clone(),
            };
            let has_even = fields.two_sided() || self.has_even;
            let kinds = [
                ("default", true, own.all, line.clone()),
                ("even", has_even, own.even.or(own.all), back),
                ("first", has_first, own.first.or(own.all), line),
            ];
            for (at, (kind, is_there, block, line)) in kinds.into_iter().enumerate() {
                if !is_there {
                    continue;
                }
                let is_empty = block.is_none()
                    && line.is_empty()
                    && (is_footer || fields.watermark().is_none());
                // Without one of its own a section has that of the pages before it.
                if is_empty && !self.has_edge[side][at] {
                    continue;
                }
                let edge = block.unwrap_or_else(|| self.edge_line(is_footer, &line));
                if self.is_original {
                    continue;
                }
                let id = self.edges[edge].id;
                self.has_edge[side][at] = true;
                write!(
                    references,
                    r#"<w:{}Reference w:type="{kind}" r:id="rId{id}"/>"#,
                    NAMES[side]
                )
                .unwrap();
            }
        }
        let out = &mut self.body;
        write!(out, "<w:sectPr>{references}").unwrap();
        // Folio counts on from one document to the next, and Word counts each kind by itself.
        let start = match self.has_both_notes {
            true => format!(
                r#"<w:numStart w:val="{}"/><w:numRestart w:val="eachSect"/>"#,
                section.first_note
            ),
            false => String::new(),
        };
        match section.notes {
            NotePlace::Page if start.is_empty() => {}
            NotePlace::Page => write!(out, "<w:footnotePr>{start}</w:footnotePr>").unwrap(),
            // Word takes i, ii and iii in a section that does not say it itself.
            NotePlace::End => write!(
                out,
                r#"<w:endnotePr><w:numFmt w:val="decimal"/>{start}</w:endnotePr>"#
            )
            .unwrap(),
        }
        match section.start {
            Start::Page => {}
            Start::Sheet => out.push_str(r#"<w:type w:val="oddPage"/>"#),
        }
        let page = section.page();
        let [width, height, top, bottom, left, right] = [
            page.width,
            page.height,
            page.top,
            page.bottom,
            page.left,
            page.right,
        ]
        .map(twips);
        // As in print, a line of the page setup stands in the middle of the margin.
        let is_said = [!fields.header().is_empty(), !fields.footer().is_empty()];
        let place = |side: usize, margin: u64, own: f32| match standing[side].all {
            None if is_said[side] => (margin / 2).saturating_sub(100),
            _ => twips(own),
        };
        let (header, footer) = (place(0, top, page.header), place(1, bottom, page.footer));
        let orient = if section.setup.landscape {
            r#" w:orient="landscape""#
        } else {
            ""
        };
        write!(out, r#"<w:pgSz w:w="{width}" w:h="{height}"{orient}/><w:pgMar w:top="{top}" w:right="{right}" w:bottom="{bottom}" w:left="{left}" w:header="{header}" w:footer="{footer}" w:gutter="0"/>"#).unwrap();
        if let Some(lines) = fields.line_numbers()
            && !is_cover
        {
            let restart = match lines.count {
                LineCount::Page => "newPage",
                LineCount::Written | LineCount::Document => "continuous",
            };
            write!(
                out,
                r#"<w:lnNumType w:countBy="{}" w:distance="360" w:restart="{restart}"/>"#,
                lines.every
            )
            .unwrap();
        }
        if section.restarts {
            out.push_str(r#"<w:pgNumType w:start="1"/>"#);
        }
        if page.columns != Columns::One && !is_cover {
            write!(
                out,
                r#"<w:cols w:num="{}" w:space="{}"/>"#,
                page.columns.count(),
                twips(Columns::GAP)
            )
            .unwrap();
        }
        match section.cover {
            None | Some(Cover::Top) => {}
            Some(Cover::Middle) => out.push_str(r#"<w:vAlign w:val="center"/>"#),
            Some(Cover::Bottom) => out.push_str(r#"<w:vAlign w:val="bottom"/>"#),
        }
        if has_first {
            out.push_str("<w:titlePg/>");
        }
        out.push_str("</w:sectPr>");
    }
}
