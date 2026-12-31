//! Documents as they read: plain text without markup, with the numbers of the
//! clauses and the values of the fields in it.

use std::collections::{BTreeSet, HashMap};

use crate::{
    ClauseNumber, Document, Evaluation, Fields, FormulaResult, Kind, Node, NumberingStyle,
    RunningText, document_clause_numbers, reference_text, table,
};

/// The clauses of documents, each with its document, and with its number after
/// those above it: `8.4(a)` where the document prints `(a)`. They go on from one
/// document to the next.
pub fn whole_clause_numbers<'a>(
    documents: impl IntoIterator<Item = &'a Document>,
    style: &NumberingStyle,
) -> impl Iterator<Item = (usize, ClauseNumber<'a>, String)> {
    let mut above: Vec<String> = Vec::new();
    let mut of = 0;
    document_clause_numbers(documents, style).map(move |(document, number)| {
        if document != of {
            above.clear();
            of = document;
        }
        let own = &number.display;
        above.truncate(number.clause.level - 1);
        let whole = match above.last() {
            Some(parent) if own.starts_with('(') => format!("{parent}{own}"),
            _ => own.clone().into_owned(),
        };
        above.push(reference_text(&whole).to_owned());
        (document, number, whole)
    })
}

/// The text of each of these documents of a folio.
pub fn plain_texts(documents: &[Document], fields: &Fields) -> Vec<String> {
    let mut numbers = HashMap::new();
    let mut labels = HashMap::new();
    let style = fields.numbering_style();
    for (document, number, whole) in whole_clause_numbers(documents, &style) {
        let node = number.clause.node;
        if let Some(label) = node.label() {
            labels
                .entry(label)
                .or_insert_with(|| reference_text(&number.display).to_owned());
        }
        numbers.insert((document, node.span().start), whole);
    }
    let mut writer = Writer {
        document: 0,
        box_ends: BTreeSet::new(),
        numbers,
        labels,
        fields,
        evaluation: Evaluation::new(fields),
        notes: Vec::new(),
        note_count: 0,
        text: String::new(),
    };
    let texts = documents.iter().enumerate().map(|(index, document)| {
        writer.document = index;
        let boxes = document.boxes().into_iter();
        writer.box_ends = boxes.map(|one| one.end.span().start).collect();
        for block in document.blocks() {
            writer.write(block);
            for note in std::mem::take(&mut writer.notes) {
                writer.line(&note);
            }
        }
        writer.end_line();
        std::mem::take(&mut writer.text)
    });
    texts.collect()
}

/// The lines around the pages of a folio, each once.
pub fn running_texts(fields: &Fields) -> Vec<String> {
    let lines = [fields.header(), fields.footer()];
    let mut texts: Vec<String> = Vec::new();
    let around = lines.iter().map(|line| {
        let parts = line.parts.iter().map(|part| {
            part.iter()
                .filter_map(|piece| match piece {
                    RunningText::Text(text) => Some(text.as_str()),
                    RunningText::Page | RunningText::Pages => None,
                })
                .collect::<String>()
        });
        parts.collect::<Vec<_>>().join("\t")
    });
    for text in around.chain(fields.watermark().map(str::to_owned)) {
        let text = text.trim();
        if text.contains(char::is_alphanumeric) && !texts.iter().any(|other| other == text) {
            texts.push(text.to_owned());
        }
    }
    texts
}

/// The fields that a document shows, in its text or around its pages, with those
/// that these are calculated from.
pub fn shown_fields(document: &Document, fields: &Fields) -> BTreeSet<String> {
    let mut wait: Vec<String> = fields.running_fields().map(str::to_owned).collect();
    wait.extend(document.fields().map(|field| field.name.to_owned()));
    for formula in document.formulas() {
        wait.extend(formula.references().map(|(name, _)| name.to_owned()));
    }
    let mut shown = BTreeSet::new();
    while let Some(name) = wait.pop() {
        if let Some(field) = fields.get(&name)
            && !shown.contains(&name)
        {
            wait.extend(field.references().map(|(name, _)| name.to_owned()));
        }
        shown.insert(name);
    }
    shown
}

/// The places in sheets of what a document shows, as it names them.
pub fn shown_sources(document: &Document, fields: &Fields) -> BTreeSet<String> {
    let of_fields = shown_fields(document, fields);
    let of_fields = of_fields
        .iter()
        .filter_map(|name| fields.get(name)?.source());
    let of_tables = table::tables(document).filter_map(table::source);
    let of_records = document.record_sources().into_iter();
    let sources = of_fields.map(str::to_owned);
    sources
        .chain(of_tables.map(Into::into))
        .chain(of_records.map(Into::into))
        .collect()
}

struct Writer<'a> {
    document: usize,
    /// Where the boxes of the document end.
    box_ends: BTreeSet<usize>,
    /// Of the clauses, by document and place.
    numbers: HashMap<(usize, usize), String>,
    labels: HashMap<&'a str, String>,
    fields: &'a Fields,
    evaluation: Evaluation<'a>,
    /// The footnotes of this block. They would cut its sentences.
    notes: Vec<String>,
    note_count: usize,
    text: String,
}

impl Writer<'_> {
    fn end_line(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn line(&mut self, text: &str) {
        self.end_line();
        self.text.push_str(text);
        self.text.push('\n');
    }

    fn children(&mut self, node: Node<'_>) {
        for child in node.children() {
            self.write(child);
        }
    }

    fn write(&mut self, node: Node<'_>) {
        match node.kind() {
            Kind::Bom
            | Kind::Attributes
            | Kind::CodeInfo
            | Kind::ClauseEscape
            | Kind::Title
            | Kind::Target
            | Kind::Contents => {}
            // Its number is a part of it, so its start has it.
            Kind::Heading(_) | Kind::Clause | Kind::Bullet => {
                if let Some(number) = self.numbers.get(&(self.document, node.span().start)) {
                    self.text.push_str(number);
                    self.text.push(' ');
                }
                self.children(node);
            }
            Kind::AutomaticNumber | Kind::LiteralNumber => {}
            Kind::Markup | Kind::Blank => {
                if node.text().contains('\n') {
                    self.text.push('\n');
                }
            }
            Kind::Box => {}
            Kind::BlockEnd if self.box_ends.contains(&node.span().start) => {}
            // One that says nothing of any records stands as it is written.
            Kind::Repeat | Kind::BlockEnd => self.line(node.text().trim()),
            Kind::LineBreak => self.text.push(' '),
            Kind::Autolink => self.text.push_str(node.child(Kind::Target).unwrap().text()),
            Kind::Field | Kind::Formula => self.value(node),
            Kind::CrossReference if node.child(Kind::LinkText).is_none() => {
                let target = &node.child(Kind::Target).unwrap().text()[1..];
                match self.labels.get(target) {
                    Some(number) => self.text.push_str(number),
                    None => self.text.extend(["[", target, "]"]),
                }
            }
            Kind::Footnote => {
                let text = std::mem::take(&mut self.text);
                self.children(node);
                let note = std::mem::replace(&mut self.text, text);
                self.note_count += 1;
                let (number, note) = (self.note_count, note.trim());
                self.notes.push(format!("Footnote {number}: {note}"));
            }
            Kind::Alt => {
                self.text.push_str(node.text());
                self.text.push(' ');
            }
            Kind::HeaderRow | Kind::Row => {
                for (index, cell) in table::cells(node).enumerate() {
                    if index > 0 {
                        self.text.push('\t');
                    }
                    if !table::is_joined(cell) {
                        self.children(cell);
                    }
                }
                self.text.push('\n');
            }
            _ if node.children().next().is_none() => self.text.push_str(node.text()),
            _ => self.children(node),
        }
    }

    fn value(&mut self, node: Node<'_>) {
        let name = node.child(Kind::FieldName).map(Node::text);
        let result = match (name, node.formula()) {
            (Some(name), _) => self.evaluation.field(name),
            (None, Some(formula)) => self.evaluation.inline(formula.body),
            (None, None) => return,
        };
        match (result, name) {
            (FormulaResult::Filled(value), _) => self.text.push_str(&value),
            (FormulaResult::Unfilled, Some(name))
                if self
                    .fields
                    .get(name)
                    .is_none_or(|field| field.formula().is_none()) =>
            {
                self.text.extend(["[", name, "]"]);
            }
            (FormulaResult::Unfilled, _) => self.text.push_str(&FormulaResult::unfilled_label()),
            (FormulaResult::Error(_), _) => self.text.push_str(&FormulaResult::error_label()),
        }
    }
}
