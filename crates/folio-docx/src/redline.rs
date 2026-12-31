//! Merges two versions of the exported body into Word tracked changes.
//!
//! Both versions come from the exporter, so the XML has a small fixed shape:
//! paragraphs of runs and hyperlinks, and tables with one paragraph per cell. A box is a
//! table with one cell that holds any of them.

use crate::Original;
use crate::export::{NAMESPACES, SECTION_SPACING};
use crate::package::{Escaped, OFFICE_REL, WORD};
use folio_format::compare::{align, match_words, split_words};
use folio_package::Author;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::iter::Peekable;
use std::ops::Range;

type XmlNode<'a> = roxmltree::Node<'a, 'a>;
type Links = [(bool, &'static str, String)];

/// Words in the same paragraph must be this similar to be marked one by one.
const REWRITTEN: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Same,
    Insert,
    Delete,
}

impl Mark {
    fn tag(self) -> Option<&'static str> {
        match self {
            Self::Same => None,
            Self::Insert => Some("ins"),
            Self::Delete => Some("del"),
        }
    }
}

/// Whether a place, after those asked for before, is in one of the ranges.
fn is_in(ranges: &mut Peekable<impl Iterator<Item = Range<usize>>>, at: usize) -> bool {
    while ranges.next_if(|range| range.end <= at).is_some() {}
    ranges.peek().is_some_and(|range| range.contains(&at))
}

/// Who made a change, by the place among the authors.
type By = Option<usize>;

struct Link<'a> {
    open: &'a str,
    target: &'a str,
}

enum Piece<'a> {
    Text(&'a str),
    Xml(&'a str),
    Note(usize),
}

struct Token<'a> {
    /// Equal keys are the same content, whatever its formatting.
    key: String,
    style: &'a str,
    link: Option<Link<'a>>,
    piece: Piece<'a>,
    by: By,
}

#[derive(Default)]
struct Paragraph<'a> {
    props: &'a str,
    /// The page setup of the section that the paragraph ends.
    section: &'a str,
    key: String,
    tokens: Vec<Token<'a>>,
    /// Comment and bookmark boundaries, each before the token at its index.
    boundaries: Vec<(usize, &'a str)>,
    by: By,
}

struct Row<'a> {
    props: &'a str,
    key: String,
    cells: Vec<(&'a str, Paragraph<'a>)>,
}

struct Table<'a> {
    head: &'a str,
    columns: usize,
    key: String,
    rows: Vec<Row<'a>>,
}

struct BoxOf<'a> {
    /// Up to its row, and what its cell says.
    head: &'a str,
    props: &'a str,
    key: String,
    blocks: Vec<Block<'a>>,
}

enum Block<'a> {
    Paragraph(Paragraph<'a>),
    Table(Table<'a>),
    /// Lines in a box, which is a table with one cell.
    Box(BoxOf<'a>),
    /// The table of contents, which Word updates: the current one is kept.
    Contents(&'a str),
}

impl Block<'_> {
    fn key(&self) -> &str {
        match self {
            Self::Paragraph(paragraph) => &paragraph.key,
            Self::Table(table) => &table.key,
            Self::Box(one) => &one.key,
            Self::Contents(_) => "\u{1}contents",
        }
    }
}

struct Reader<'a> {
    links: &'a Links,
    /// Original note identifiers and the current notes they became.
    notes: &'a HashMap<usize, usize>,
}

pub(crate) fn merge(
    old: &str,
    new: &str,
    notes: &mut [String],
    first_old_note: usize,
    links: &Links,
    original: &Original<'_>,
    authors: &[&Author],
) -> String {
    let (old, new) = (wrap(old), wrap(new));
    let (old, new) = (parse(&old), parse(&new));
    let wrapped: Vec<_> = notes.iter().map(|note| wrap(note)).collect();
    let parsed: Vec<_> = wrapped.iter().map(|note| parse(note)).collect();
    let text = |range: Range<usize>| -> Vec<String> {
        parsed[range]
            .iter()
            .map(|note| {
                note.descendants()
                    .filter(|node| node.has_tag_name((WORD, "t")))
                    .filter_map(|node| node.text())
                    .collect()
            })
            .collect()
    };
    let current = text(0..first_old_note - 1);
    let earlier = text(first_old_note - 1..parsed.len());
    let pairs = align(
        &earlier.iter().map(String::as_str).collect::<Vec<_>>(),
        &current.iter().map(String::as_str).collect::<Vec<_>>(),
    )
    .into_iter()
    .map(|(old, new)| (old + first_old_note, new + 1))
    .collect();
    let reader = Reader {
        links,
        notes: &pairs,
    };
    let mut merger = Merger {
        out: String::new(),
        next_id: 1,
        original,
        authors,
        reader: &reader,
        source: &parsed,
        notes: vec![None; parsed.len()],
    };
    merger.blocks(&reader.blocks(body(&old)), &reader.blocks(body(&new)));
    let (out, merged) = (merger.out, merger.notes);
    for (note, merged) in notes.iter_mut().zip(merged) {
        if let Some(merged) = merged {
            *note = merged;
        }
    }
    out
}

fn wrap(xml: &str) -> String {
    format!(r#"<w:body xmlns:w="{WORD}" xmlns:r="{OFFICE_REL}"{NAMESPACES}>{xml}</w:body>"#)
}

fn parse(xml: &str) -> roxmltree::Document<'_> {
    roxmltree::Document::parse(xml).expect("the exporter writes well-formed XML")
}

fn body<'a>(document: &'a roxmltree::Document<'a>) -> XmlNode<'a> {
    document.root_element()
}

fn slice<'a>(node: XmlNode<'a>) -> &'a str {
    &node.document().input_text()[node.range()]
}

/// The XML between an element's tags.
fn inner<'a>(node: Option<XmlNode<'a>>) -> &'a str {
    let Some((first, last)) = node.and_then(|node| node.first_child().zip(node.last_child()))
    else {
        return "";
    };
    &first.document().input_text()[first.range().start..last.range().end]
}

/// The opening tag of an element that has children.
fn open_tag<'a>(node: XmlNode<'a>) -> &'a str {
    let end = node
        .first_child()
        .map_or(node.range().end, |child| child.range().start);
    &node.document().input_text()[node.range().start..end]
}

fn by(node: XmlNode<'_>) -> By {
    node.attribute((WORD, "by"))?.parse().ok()
}

fn child<'a>(node: XmlNode<'a>, name: &str) -> Option<XmlNode<'a>> {
    node.children()
        .find(|child| child.has_tag_name((WORD, name)))
}

impl<'a> Reader<'a> {
    fn blocks(&self, root: XmlNode<'a>) -> Vec<Block<'a>> {
        root.children()
            .filter(|node| !node.has_tag_name((WORD, "tcPr")))
            .map(|node| {
                if let Some(cell) = box_cell(node) {
                    let blocks = self.blocks(cell);
                    let keys: Vec<_> = blocks.iter().map(Block::key).collect();
                    Block::Box(BoxOf {
                        head: open_tag_until_rows(node),
                        props: child(cell, "tcPr").map_or("", slice),
                        key: keys.join("\n"),
                        blocks,
                    })
                } else if node.has_tag_name((WORD, "tbl")) {
                    Block::Table(self.table(node))
                } else if node.has_tag_name((WORD, "sdt")) {
                    Block::Contents(slice(node))
                } else {
                    Block::Paragraph(self.paragraph(node))
                }
            })
            .collect()
    }

    fn table(&self, node: XmlNode<'a>) -> Table<'a> {
        let rows: Vec<_> = node
            .children()
            .filter(|child| child.has_tag_name((WORD, "tr")))
            .map(|row| {
                let cells: Vec<_> = row
                    .children()
                    .filter(|child| child.has_tag_name((WORD, "tc")))
                    .map(|cell| {
                        let paragraph = child(cell, "p").expect("a cell has a paragraph");
                        (
                            child(cell, "tcPr").map_or("", slice),
                            self.paragraph(paragraph),
                        )
                    })
                    .collect();
                let key = cells
                    .iter()
                    .map(|(_, paragraph)| paragraph.key.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ");
                Row {
                    props: inner(child(row, "trPr")),
                    key,
                    cells,
                }
            })
            .collect();
        Table {
            head: open_tag_until_rows(node),
            columns: child(node, "tblGrid").map_or(0, |grid| grid.children().count()),
            key: rows
                .iter()
                .map(|row| row.key.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            rows,
        }
    }

    fn paragraph(&self, node: XmlNode<'a>) -> Paragraph<'a> {
        let props = child(node, "pPr");
        let section = props.and_then(|props| child(props, "sectPr"));
        let mut paragraph = Paragraph {
            // The end of a section always looks the same.
            props: if section.is_some() { "" } else { inner(props) },
            section: section.map_or("", slice),
            by: by(node),
            ..Paragraph::default()
        };
        self.inlines(node, &mut paragraph);
        // A clause number is one word, and does not decide which clause is which.
        let mut tokens = paragraph.tokens.as_slice();
        if props.is_some_and(|props| child(props, "tabs").is_some())
            && let Some(tab) = tokens.iter().position(|token| token.key == "\t")
        {
            tokens = &tokens[tab + 1..];
        }
        paragraph.key = tokens.iter().map(|token| token.key.as_str()).collect();
        paragraph
    }

    fn inlines(&self, parent: XmlNode<'a>, paragraph: &mut Paragraph<'a>) {
        for node in parent.children() {
            match node.tag_name().name() {
                "pPr" => {}
                "hyperlink" => self.inlines(node, paragraph),
                "r" if child(node, "commentReference").is_none() => self.run(node, paragraph),
                _ => paragraph
                    .boundaries
                    .push((paragraph.tokens.len(), slice(node))),
            }
        }
    }

    fn run(&self, run: XmlNode<'a>, paragraph: &mut Paragraph<'a>) {
        let style = inner(child(run, "rPr"));
        let link = run
            .parent_element()
            .filter(|parent| parent.has_tag_name((WORD, "hyperlink")));
        let own = by(run);
        let mut push = |key: String, piece: Piece<'a>| {
            // Of a picture, its paragraph knows.
            let by = own.or(match piece {
                Piece::Xml(_) => paragraph.by,
                _ => None,
            });
            paragraph.tokens.push(Token {
                key,
                style,
                link: link.map(|link| Link {
                    open: open_tag(link),
                    target: self.target(link),
                }),
                piece,
                by,
            });
        };
        let label = child(run, "tab").is_some()
            && run.prev_sibling_element().is_none_or(|node| {
                !node.has_tag_name((WORD, "r")) && !node.has_tag_name((WORD, "hyperlink"))
            });
        for node in run.children() {
            match node.tag_name().name() {
                "rPr" => {}
                "t" => {
                    let text = node.text().unwrap_or_default();
                    if label {
                        push(text.to_owned(), Piece::Text(text));
                    } else {
                        for word in split_words(text) {
                            push(word.to_owned(), Piece::Text(word));
                        }
                    }
                }
                "tab" => push("\t".into(), Piece::Xml(slice(node))),
                "footnoteReference" => {
                    let id = node
                        .attribute((WORD, "id"))
                        .and_then(|id| id.parse().ok())
                        .expect("the exporter numbers notes");
                    let id_in_both = self.notes.get(&id).copied().unwrap_or(id);
                    push(format!("\u{1}note {id_in_both}"), Piece::Note(id));
                }
                "drawing" => push(drawing_key(node), Piece::Xml(slice(node))),
                _ => push(format!("\u{1}{}", slice(node)), Piece::Xml(slice(node))),
            }
        }
    }

    fn target(&self, link: XmlNode<'a>) -> &'a str {
        if let Some(anchor) = link.attribute((WORD, "anchor")) {
            return anchor;
        }
        link.attribute((OFFICE_REL, "id"))
            .and_then(|id| id.strip_prefix("rId"))
            .and_then(|id| id.parse::<usize>().ok())
            .map(|id| self.links[id - crate::export::FIRST_DYNAMIC_REL].2.as_str())
            .expect("the exporter records every link")
    }
}

/// The cell of a table that is a box.
fn box_cell<'a>(node: XmlNode<'a>) -> Option<XmlNode<'a>> {
    let style = child(child(node, "tblPr")?, "tblStyle")?;
    let is_box = style.attribute((WORD, "val")) == Some(crate::export::BOX);
    child(child(node, "tr").filter(|_| is_box)?, "tc")
}

fn open_tag_until_rows<'a>(table: XmlNode<'a>) -> &'a str {
    let end = table
        .children()
        .find(|child| child.has_tag_name((WORD, "tr")))
        .map_or(table.range().end, |row| row.range().start);
    &table.document().input_text()[table.range().start..end]
}

/// A picture is the same when its file, size and description are.
fn drawing_key(drawing: XmlNode<'_>) -> String {
    let mut key = "\u{1}drawing".to_owned();
    for node in drawing.descendants() {
        match node.tag_name().name() {
            "blip" => write!(key, " {:?}", node.attribute((OFFICE_REL, "embed"))),
            "extent" => write!(
                key,
                " {:?} {:?}",
                node.attribute("cx"),
                node.attribute("cy")
            ),
            "docPr" => write!(key, " {:?}", node.attribute("descr")),
            "srcRect" => write!(
                key,
                " {:?}",
                ["l", "t", "r", "b"].map(|side| node.attribute(side))
            ),
            _ => Ok(()),
        }
        .unwrap();
    }
    key
}

struct Merger<'a> {
    out: String,
    next_id: usize,
    original: &'a Original<'a>,
    authors: &'a [&'a Author],
    reader: &'a Reader<'a>,
    source: &'a [roxmltree::Document<'a>],
    notes: Vec<Option<String>>,
}

impl<'a> Merger<'a> {
    fn attributes(&mut self, by: By) -> String {
        let id = self.next_id;
        self.next_id += 1;
        let author = by.map(|by| self.authors[by]);
        let time = author.map(Author::time_text);
        format!(
            r#" w:id="{id}" w:author="{}" w:date="{}""#,
            Escaped(author.map_or(self.original.author, Author::name)),
            Escaped(time.as_deref().unwrap_or(self.original.date))
        )
    }

    fn blocks(&mut self, old: &[Block<'a>], new: &[Block<'a>]) {
        let keys = |blocks: &[Block<'a>]| -> Vec<String> {
            blocks.iter().map(|block| block.key().to_owned()).collect()
        };
        let (old_keys, new_keys) = (keys(old), keys(new));
        let pairs: Vec<_> = align(
            &old_keys.iter().map(String::as_str).collect::<Vec<_>>(),
            &new_keys.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .into_iter()
        .filter(|&(a, b)| match (&old[a], &new[b]) {
            (Block::Paragraph(_), Block::Paragraph(_)) => true,
            (Block::Table(old), Block::Table(new)) => old.columns == new.columns,
            (Block::Contents(_), Block::Contents(_)) | (Block::Box(_), Block::Box(_)) => true,
            _ => false,
        })
        .collect();
        let (mut a, mut b) = (0, 0);
        for (index, &(i, j)) in pairs.iter().enumerate() {
            self.unpaired(&old[a..i], Mark::Delete);
            self.unpaired(&new[b..j], Mark::Insert);
            (a, b) = (i + 1, j + 1);
            match (&old[i], &new[j]) {
                (Block::Paragraph(before), Block::Paragraph(after)) => {
                    if index + 1 == pairs.len()
                        && self.last_paragraphs(before, after, &old[a..], &new[b..])
                    {
                        return;
                    }
                    self.paragraph(before, after);
                }
                (Block::Table(before), Block::Table(after)) => self.table(before, after),
                (Block::Box(before), Block::Box(after)) => {
                    write!(self.out, "{}<w:tr><w:tc>{}", after.head, after.props).unwrap();
                    self.blocks(&before.blocks, &after.blocks);
                    self.out.push_str("</w:tc></w:tr></w:tbl>");
                }
                (Block::Contents(_), Block::Contents(xml)) => self.out.push_str(xml),
                _ => unreachable!("pairs have the same kind"),
            }
        }
        let (old, new) = (&old[a..], &new[b..]);
        // The last paragraph mark of a document cannot be inserted or deleted.
        if let Some((Block::Paragraph(before), old)) = old.split_last()
            && let Some((Block::Paragraph(after), new)) = new.split_last()
        {
            self.unpaired(old, Mark::Delete);
            self.unpaired(new, Mark::Insert);
            self.paragraph(before, after);
        } else {
            self.unpaired(old, Mark::Delete);
            self.unpaired(new, Mark::Insert);
        }
    }

    /// Paragraphs added or removed at the very end. Word keeps the last mark
    /// of a document, so the mark before them is the one that changes.
    fn last_paragraphs(
        &mut self,
        before: &Paragraph<'a>,
        after: &Paragraph<'a>,
        old: &[Block<'a>],
        new: &[Block<'a>],
    ) -> bool {
        let (blocks, mark) = match (old, new) {
            (old, []) if !old.is_empty() => (old, Mark::Delete),
            ([], new) if !new.is_empty() => (new, Mark::Insert),
            _ => return false,
        };
        let paragraphs: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph(paragraph) => Some(paragraph),
                Block::Table(_) | Block::Box(_) | Block::Contents(_) => None,
            })
            .collect();
        if paragraphs.len() != blocks.len() {
            return false;
        }
        self.marked_paragraph(before, after, mark, paragraphs[0].by);
        let (last, rest) = paragraphs.split_last().unwrap();
        for paragraph in rest {
            self.whole_paragraph(paragraph, mark);
        }
        let (props, earlier) = if mark == Mark::Delete {
            (after.props, last.props)
        } else {
            (last.props, before.props)
        };
        self.open_paragraph(props, earlier, Mark::Same, last.by);
        self.whole_tokens(last, mark);
        self.out.push_str("</w:p>");
        true
    }

    fn unpaired(&mut self, blocks: &[Block<'a>], mark: Mark) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => self.whole_paragraph(paragraph, mark),
                Block::Contents(xml) if mark == Mark::Insert => self.out.push_str(xml),
                Block::Contents(_) => {}
                Block::Box(one) => {
                    let attributes = self.attributes(None);
                    let tag = mark.tag().unwrap();
                    write!(
                        self.out,
                        "{}<w:tr><w:trPr><w:{tag}{attributes}/></w:trPr><w:tc>{}",
                        one.head, one.props
                    )
                    .unwrap();
                    self.unpaired(&one.blocks, mark);
                    self.out.push_str("</w:tc></w:tr></w:tbl>");
                }
                Block::Table(table) => {
                    self.out.push_str(table.head);
                    for row in &table.rows {
                        self.whole_row(row, mark);
                    }
                    self.out.push_str("</w:tbl>");
                }
            }
        }
    }

    fn table(&mut self, old: &Table<'a>, new: &Table<'a>) {
        self.out.push_str(new.head);
        let keys = |table: &Table<'a>| -> Vec<String> {
            table.rows.iter().map(|row| row.key.clone()).collect()
        };
        let (old_keys, new_keys) = (keys(old), keys(new));
        let (mut a, mut b) = (0, 0);
        for (i, j) in align(
            &old_keys.iter().map(String::as_str).collect::<Vec<_>>(),
            &new_keys.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .into_iter()
        .filter(|&(i, j)| {
            // Word has no tracked change for cells that were merged or split.
            let shape = |row: &Row<'a>| {
                row.cells
                    .iter()
                    .map(|&(props, _)| props)
                    .collect::<Vec<_>>()
            };
            shape(&old.rows[i]) == shape(&new.rows[j])
        }) {
            self.rows(&old.rows[a..i], &new.rows[b..j]);
            (a, b) = (i + 1, j + 1);
            let row = &new.rows[j];
            write!(self.out, "<w:tr><w:trPr>{}</w:trPr>", row.props).unwrap();
            for ((_, before), (props, after)) in old.rows[i].cells.iter().zip(&row.cells) {
                write!(self.out, "<w:tc>{props}").unwrap();
                self.paragraph(before, after);
                self.out.push_str("</w:tc>");
            }
            self.out.push_str("</w:tr>");
        }
        self.rows(&old.rows[a..], &new.rows[b..]);
        self.out.push_str("</w:tbl>");
    }

    fn rows(&mut self, old: &[Row<'a>], new: &[Row<'a>]) {
        for row in old {
            self.whole_row(row, Mark::Delete);
        }
        for row in new {
            self.whole_row(row, Mark::Insert);
        }
    }

    fn whole_row(&mut self, row: &Row<'a>, mark: Mark) {
        let by = row.cells.iter().find_map(|(_, cell)| cell.by);
        let attributes = self.attributes(by);
        let tag = mark.tag().unwrap();
        write!(
            self.out,
            "<w:tr><w:trPr>{}<w:{tag}{attributes}/></w:trPr>",
            row.props
        )
        .unwrap();
        for (props, paragraph) in &row.cells {
            write!(self.out, "<w:tc>{props}").unwrap();
            self.whole_paragraph(paragraph, mark);
            self.out.push_str("</w:tc>");
        }
        self.out.push_str("</w:tr>");
    }

    fn whole_paragraph(&mut self, paragraph: &Paragraph<'a>, mark: Mark) {
        if !paragraph.section.is_empty() {
            self.section(paragraph.section, mark, paragraph.by);
            return;
        }
        self.open_paragraph(paragraph.props, paragraph.props, mark, paragraph.by);
        self.whole_tokens(paragraph, mark);
        self.out.push_str("</w:p>");
    }

    fn whole_tokens(&mut self, paragraph: &Paragraph<'a>, mark: Mark) {
        let empty = Paragraph::default();
        if mark == Mark::Delete {
            self.tokens(paragraph, &empty);
        } else {
            self.tokens(&empty, paragraph);
        }
    }

    /// The end of a section, which has no text. Only the current version's
    /// sections are kept: one that is gone leaves the page break it made.
    fn section(&mut self, section: &str, mark: Mark, by: By) {
        let attributes = mark.tag().map(|tag| (tag, self.attributes(by)));
        self.out.push_str("<w:p><w:pPr>");
        if mark != Mark::Delete {
            self.out.push_str(SECTION_SPACING);
        }
        if let Some((tag, attributes)) = &attributes {
            write!(self.out, "<w:rPr><w:{tag}{attributes}/></w:rPr>").unwrap();
        }
        if mark == Mark::Delete {
            let attributes = self.attributes(by);
            write!(
                self.out,
                r#"</w:pPr><w:del{attributes}><w:r><w:br w:type="page"/></w:r></w:del></w:p>"#
            )
            .unwrap();
        } else {
            write!(self.out, "{section}</w:pPr></w:p>").unwrap();
        }
    }

    fn open_paragraph(&mut self, props: &str, earlier: &str, mark: Mark, by: By) {
        // The exporter derives this from the next paragraph, not from the text.
        let chosen = |props: &str| props.replace("<w:keepNext/>", "");
        let changed = chosen(props) != chosen(earlier);
        self.out.push_str("<w:p>");
        if props.is_empty() && !changed && mark == Mark::Same {
            return;
        }
        self.out.push_str("<w:pPr>");
        self.out.push_str(props);
        if let Some(tag) = mark.tag() {
            let attributes = self.attributes(by);
            write!(self.out, "<w:rPr><w:{tag}{attributes}/></w:rPr>").unwrap();
        }
        if changed {
            let attributes = self.attributes(by);
            write!(
                self.out,
                "<w:pPrChange{attributes}><w:pPr>{earlier}</w:pPr></w:pPrChange>"
            )
            .unwrap();
        }
        self.out.push_str("</w:pPr>");
    }

    fn paragraph(&mut self, old: &Paragraph<'a>, new: &Paragraph<'a>) {
        self.marked_paragraph(old, new, Mark::Same, new.by.or(old.by));
    }

    fn marked_paragraph(&mut self, old: &Paragraph<'a>, new: &Paragraph<'a>, mark: Mark, by: By) {
        if !new.section.is_empty() {
            self.section(new.section, mark, by);
            return;
        }
        self.open_paragraph(new.props, old.props, mark, by);
        self.tokens(old, new);
        self.out.push_str("</w:p>");
    }

    fn tokens(&mut self, old: &Paragraph<'a>, new: &Paragraph<'a>) {
        // A different link target is a change even when the text is the same.
        let keys = |paragraph: &Paragraph<'a>| -> Vec<String> {
            paragraph
                .tokens
                .iter()
                .map(|token| match &token.link {
                    Some(link) => format!("{}\u{1}{}", token.key, link.target),
                    None => token.key.clone(),
                })
                .collect()
        };
        let (old_keys, new_keys) = (keys(old), keys(new));
        let mut equal = match_words(
            &old_keys.iter().map(String::as_str).collect::<Vec<_>>(),
            &new_keys.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let words = |range: &Range<usize>| {
            old.tokens[range.clone()]
                .iter()
                .filter(|token| !token.key.trim().is_empty())
                .count()
        };
        let shared: usize = equal.iter().map(|(range, _)| words(range)).sum();
        let total = words(&(0..old.tokens.len()));
        let rewritten = REWRITTEN * shared < total && shared < REWRITTEN;
        // A space alone between two changes belongs to them.
        let last = equal.len() - 1;
        let mut index = 0;
        let mut kept = [Vec::new(), Vec::new()];
        equal.retain(|(a, b)| {
            let ends = index == 0 || index == last;
            let opens = a.start == 0 && b.start == 0;
            let closes = a.end == old.tokens.len() && b.end == new.tokens.len();
            index += 1;
            let stays = ends
                || (!rewritten || opens || closes)
                    && (opens || closes || a.len() != 1 || old.tokens[a.start].key != " ");
            if !stays {
                kept[0].push(a.clone());
                kept[1].push(b.clone());
            }
            stays
        });
        let [mut old_kept, mut new_kept] = kept.map(|ranges| ranges.into_iter().peekable());
        let mut writer = Runs::default();
        let mut boundaries = new.boundaries.iter().peekable();
        let (mut a, mut b) = (0, 0);
        for (before, after) in equal {
            // Nobody changed these, so they are of who changed what is around them.
            let changed = [&old.tokens[a..before.start], &new.tokens[b..after.start]];
            let mut near = changed
                .iter()
                .find_map(|tokens| tokens.iter().find_map(|t| t.by));
            let mut by = |token: &Token<'a>, is_kept: bool| {
                near = token.by.or(near);
                if is_kept { near } else { token.by }
            };
            for (index, token) in changed[0].iter().enumerate() {
                let by = by(token, is_in(&mut old_kept, a + index));
                self.token(&mut writer, Mark::Delete, token, token, by);
            }
            for (index, token) in changed[1].iter().enumerate() {
                while let Some((_, xml)) = boundaries.next_if(|(at, _)| *at <= b + index) {
                    writer.close(&mut self.out);
                    self.out.push_str(xml);
                }
                let by = by(token, is_in(&mut new_kept, b + index));
                self.token(&mut writer, Mark::Insert, token, token, by);
            }
            for (earlier, index) in old.tokens[before.clone()].iter().zip(after.clone()) {
                while let Some((_, xml)) = boundaries.next_if(|(at, _)| *at <= index) {
                    writer.close(&mut self.out);
                    self.out.push_str(xml);
                }
                let token = &new.tokens[index];
                self.token(
                    &mut writer,
                    Mark::Same,
                    token,
                    earlier,
                    token.by.or(earlier.by),
                );
            }
            (a, b) = (before.end, after.end);
        }
        writer.close(&mut self.out);
        for (_, xml) in boundaries {
            self.out.push_str(xml);
        }
    }

    fn token(
        &mut self,
        writer: &mut Runs<'a>,
        mark: Mark,
        token: &Token<'a>,
        earlier: &Token<'a>,
        by: By,
    ) {
        let target = token.link.as_ref().map(|link| link.target);
        if writer.link != target {
            writer.close(&mut self.out);
            if let Some(link) = &token.link {
                self.out.push_str(link.open);
            }
            writer.link = target;
        }
        if writer.mark != mark || mark != Mark::Same && writer.by != by {
            writer.close_mark(&mut self.out);
            if let Some(tag) = mark.tag() {
                let attributes = self.attributes(by);
                write!(self.out, "<w:{tag}{attributes}>").unwrap();
            }
            (writer.mark, writer.by) = (mark, by);
        }
        let style = (token.style, earlier.style);
        if writer.style != Some(style) {
            writer.close_run(&mut self.out);
            self.out.push_str("<w:r>");
            if style.0 != style.1 {
                let attributes = self.attributes(by);
                write!(
                    self.out,
                    "<w:rPr>{}<w:rPrChange{attributes}><w:rPr>{}</w:rPr></w:rPrChange></w:rPr>",
                    style.0, style.1
                )
                .unwrap();
            } else if !style.0.is_empty() {
                write!(self.out, "<w:rPr>{}</w:rPr>", style.0).unwrap();
            }
            writer.style = Some(style);
        }
        match token.piece {
            Piece::Text(text) => {
                if !writer.text {
                    write!(
                        self.out,
                        r#"<w:{} xml:space="preserve">"#,
                        writer.text_tag()
                    )
                    .unwrap();
                    writer.text = true;
                }
                write!(self.out, "{}", Escaped(text)).unwrap();
            }
            Piece::Xml(xml) => {
                writer.close_text(&mut self.out);
                self.out.push_str(xml);
            }
            Piece::Note(id) => {
                writer.close_text(&mut self.out);
                write!(self.out, r#"<w:footnoteReference w:id="{id}"/>"#).unwrap();
                let before = match earlier.piece {
                    Piece::Note(id) => id,
                    _ => unreachable!("a note only matches a note"),
                };
                self.note(mark, id, before);
            }
        }
    }

    /// Mark the changes inside a note. The unused original becomes empty.
    fn note(&mut self, mark: Mark, id: usize, earlier: usize) {
        let note = |id: usize| body(&self.source[id - 1]).first_element_child().unwrap();
        let (reader, root) = (self.reader, note(id));
        let current = reader.blocks(root);
        let before = reader.blocks(note(earlier));
        let body = std::mem::take(&mut self.out);
        match mark {
            Mark::Same => self.blocks(&before, &current),
            _ => {
                for block in &current {
                    let Block::Paragraph(paragraph) = block else {
                        unreachable!("a note has no tables");
                    };
                    self.open_paragraph(paragraph.props, paragraph.props, Mark::Same, None);
                    self.whole_tokens(paragraph, mark);
                    self.out.push_str("</w:p>");
                }
            }
        }
        let contents = std::mem::replace(&mut self.out, body);
        self.notes[id - 1] = Some(format!("{}{contents}</w:footnote>", open_tag(root)));
        if earlier != id {
            self.notes[earlier - 1] = Some(String::new());
        }
    }
}

/// The elements open around the next piece of a paragraph.
struct Runs<'a> {
    link: Option<&'a str>,
    mark: Mark,
    by: By,
    style: Option<(&'a str, &'a str)>,
    text: bool,
}

impl Default for Runs<'_> {
    fn default() -> Self {
        Self {
            link: None,
            mark: Mark::Same,
            by: None,
            style: None,
            text: false,
        }
    }
}

impl Runs<'_> {
    fn text_tag(&self) -> &'static str {
        if self.mark == Mark::Delete {
            "delText"
        } else {
            "t"
        }
    }

    fn close_text(&mut self, out: &mut String) {
        if std::mem::take(&mut self.text) {
            write!(out, "</w:{}>", self.text_tag()).unwrap();
        }
    }

    fn close_run(&mut self, out: &mut String) {
        self.close_text(out);
        if self.style.take().is_some() {
            out.push_str("</w:r>");
        }
    }

    fn close_mark(&mut self, out: &mut String) {
        self.close_run(out);
        if let Some(tag) = self.mark.tag() {
            write!(out, "</w:{tag}>").unwrap();
        }
        self.mark = Mark::Same;
    }

    fn close(&mut self, out: &mut String) {
        self.close_mark(out);
        if self.link.take().is_some() {
            out.push_str("</w:hyperlink>");
        }
    }
}
