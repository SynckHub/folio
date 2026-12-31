use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::{io, sync::Arc};

use folio_format::{
    Document, Evaluation, FieldValue, Fields, FormulaError, FormulaResult, Kind, Node,
    NumberedLines, Resources, entry_of, parse,
};

use crate::{
    Folio, FolioDocument, INFO, PackageError, PartKind, Source, archive, authors, comments,
    documents, text,
};

#[derive(Clone, Debug)]
pub struct Diagnostic {
    /// Package-relative path, or the path to the standalone text file.
    pub part: PathBuf,
    /// Byte range in the original UTF-8 source.
    pub span: Range<usize>,
    /// The number of its line. The lines of headers and footers have none.
    pub line: Option<usize>,
    /// One-based Unicode scalar column, excluding an initial BOM.
    pub column: usize,
    pub kind: DiagnosticKind,
}

#[derive(Clone, Debug)]
pub enum DiagnosticKind {
    UndefinedReference(String),
    DuplicateLabel(String),
    UnfilledField(String),
    UnfilledFormula(String),
    FormulaError {
        expression: String,
        error: FormulaError,
    },
    InvalidFieldName(String),
    /// The paper or the margins of a document that are none: the name, and what it says.
    WrongPages(&'static str, String),
    /// A word between braces that does nothing, and why.
    UnknownWord(String),
    UnreadableDocument {
        file: String,
        error: Arc<io::Error>,
    },
    UnlistedDocument(String),
    UnlistedComments,
    /// A text with a byte order mark or with CR LF, which the next save writes with LF.
    LineEndings,
    MalformedComments(Arc<io::Error>),
    MalformedAuthors(Arc<io::Error>),
    /// The document was changed by something else, and names of changes lost their place.
    LostAuthors,
    DuplicateDocumentId(String),
    DuplicateDocumentFile(String),
    MissingAsset {
        path: String,
        error: Arc<io::Error>,
    },
}

struct Part {
    path: PathBuf,
    document: Document,
    diagnostics: Vec<(Range<usize>, DiagnosticKind)>,
}

impl DiagnosticKind {
    pub fn is_warning(&self) -> bool {
        matches!(
            self,
            Self::UnlistedDocument(_)
                | Self::UnlistedComments
                | Self::LineEndings
                | Self::LostAuthors
        )
    }
}

fn file_diagnostic(path: impl Into<PathBuf>, kind: DiagnosticKind) -> Diagnostic {
    Diagnostic {
        part: path.into(),
        span: 0..0,
        line: Some(1),
        column: 1,
        kind,
    }
}

/// Check the folio's document list and each listed source in order.
pub fn check(folio: &Folio) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut parts = Vec::new();
    if let Source::Plain(path) = folio.source() {
        return match folio.main_text() {
            Ok(source) => {
                let mut part = Part::new(path.clone(), &source);
                part.check_inline_formulas(&mut Evaluation::new(&Fields::default()));
                part.finish(&mut diagnostics);
                diagnostics
            }
            Err(error) => {
                let file = path.display().to_string();
                vec![file_diagnostic(
                    path,
                    DiagnosticKind::UnreadableDocument {
                        file,
                        error: Arc::new(error),
                    },
                )]
            }
        };
    } else {
        let mut ids = HashSet::new();
        let mut files = HashSet::new();
        let mut checked = HashSet::new();
        // The comments of other parts have places that are not in a text.
        let others: HashSet<_> = folio
            .parts()
            .iter()
            .filter(|part| part.kind() != PartKind::Document)
            .map(FolioDocument::id)
            .collect();
        for entry in folio.parts() {
            if !ids.insert(entry.id()) {
                diagnostics.push(file_diagnostic(
                    INFO,
                    DiagnosticKind::DuplicateDocumentId(entry.id().into()),
                ));
            }
            if !files.insert(archive::case_key(entry.file())) {
                diagnostics.push(file_diagnostic(
                    INFO,
                    DiagnosticKind::DuplicateDocumentFile(entry.file().into()),
                ));
            }
            for (name, value) in entry.wrong_pages() {
                diagnostics.push(file_diagnostic(
                    INFO,
                    DiagnosticKind::WrongPages(name, value.into()),
                ));
            }
            let file = entry.file();
            if checked.insert(file) {
                let source = folio.read_entry(file).and_then(text);
                match source {
                    Ok(source) if entry.kind() == PartKind::Document => {
                        parts.push(Part::new(file.into(), &source));
                    }
                    Err(error)
                        if entry.kind() == PartKind::Other
                            && error.kind() != io::ErrorKind::NotFound => {}
                    Ok(_) => {}
                    Err(error) => diagnostics.push(file_diagnostic(
                        INFO,
                        DiagnosticKind::UnreadableDocument {
                            file: file.into(),
                            error: Arc::new(error),
                        },
                    )),
                }
            }
        }
        for name in &folio.archive().unwrap().unified {
            diagnostics.push(file_diagnostic(name, DiagnosticKind::LineEndings));
        }
        match authors::problems(folio.entries().unwrap()) {
            Ok(lost) => diagnostics.extend(
                lost.iter()
                    .map(|document| file_diagnostic(document.file(), DiagnosticKind::LostAuthors)),
            ),
            Err(error) => diagnostics.push(file_diagnostic(
                authors::AUTHORS,
                DiagnosticKind::MalformedAuthors(Arc::new(error)),
            )),
        }
        for name in folio.entries().unwrap().keys() {
            if let Some(file) = name.strip_prefix(comments::PREFIX) {
                let id = file
                    .strip_suffix(".json")
                    .filter(|id| documents::valid_id(id));
                let kind = match id {
                    Some(id) if others.contains(id) => None,
                    None => Some(DiagnosticKind::MalformedComments(Arc::new(
                        PackageError::InvalidCommentFileName(name.into()).into(),
                    ))),
                    Some(id) => match comments::read(folio.entries().unwrap(), name) {
                        Err(error) => Some(DiagnosticKind::MalformedComments(Arc::new(error))),
                        Ok(_) if !ids.contains(id) => Some(DiagnosticKind::UnlistedComments),
                        Ok(_) => None,
                    },
                };
                if let Some(kind) = kind {
                    diagnostics.push(file_diagnostic(name, kind));
                }
            }
        }
        diagnostics.extend(
            folio
                .part_files()
                .into_iter()
                .filter(|file| !checked.contains(file.as_str()))
                .map(|file| file_diagnostic(INFO, DiagnosticKind::UnlistedDocument(file))),
        );
    }
    let mut labels = HashSet::new();
    for part in &mut parts {
        for (label, node) in part.document.labels() {
            if !labels.insert(label.to_owned()) {
                let token = child(child(node, Kind::Attributes), Kind::Label);
                part.diagnostics.push((
                    token.span(),
                    DiagnosticKind::DuplicateLabel(label.to_owned()),
                ));
            }
        }
    }

    let fields = folio.fields().unwrap();
    let mut assets = HashMap::new();
    diagnostics.extend(fields.invalid_names().map(|name| Diagnostic {
        part: entry_of(name).into(),
        span: 0..0,
        line: Some(1),
        column: 1,
        kind: DiagnosticKind::InvalidFieldName(name.to_owned()),
    }));
    let mut evaluation = Evaluation::new(fields);
    let files: HashMap<_, _> = fields.entries().collect();
    for (name, expression) in fields
        .iter()
        .filter_map(|(name, field)| Some((name, field.formula()?)))
    {
        let outline = fields.get(name).and_then(FieldValue::outline);
        let description = match &outline {
            Some(outline) => format!("{name}{outline}"),
            None => format!("{name} = {expression}"),
        };
        let result = match outline.map(|_| evaluation.check(name)) {
            Some(Err(error)) => FormulaResult::Error(error),
            Some(Ok(())) => continue,
            None => evaluation.field(name),
        };
        if let Some(kind) = formula_diagnostic(result, &description) {
            let (file, span) = fields
                .entry_span(name)
                .unwrap_or_else(|| (entry_of(name), 0..0));
            let json = std::str::from_utf8(&files[&file]).expect("fields JSON is UTF-8");
            let prefix = &json[..span.start];
            diagnostics.push(Diagnostic {
                part: file.into(),
                line: Some(prefix.bytes().filter(|&byte| byte == b'\n').count() + 1),
                column: prefix
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .count()
                    + 1,
                span,
                kind,
            });
        }
    }
    for mut part in parts {
        part.check_inline_formulas(&mut evaluation);
        let found = &mut part.diagnostics;
        for field in part.document.fields() {
            if fields
                .get(field.name)
                .and_then(folio_format::FieldValue::formula)
                .is_none()
                && fields.value(field.name).is_none()
            {
                found.push((
                    field.node.span(),
                    DiagnosticKind::UnfilledField(field.name.to_owned()),
                ));
            }
        }
        for reference in part.document.cross_references() {
            if !labels.contains(reference.target) {
                found.push((
                    reference.node.span(),
                    DiagnosticKind::UndefinedReference(reference.target.to_owned()),
                ));
            }
        }
        let is_picture = |node: &Node<'_>| matches!(node.kind(), Kind::Figure | Kind::Picture);
        for figure in nodes(&part.document).filter(is_picture) {
            let target = child(figure, Kind::Target);
            let path = unescape_target(target.text());
            let error = assets
                .entry(path.clone())
                .or_insert_with(|| folio.asset(&path).err().map(Arc::new));
            if let Some(error) = error {
                found.push((
                    target.span(),
                    DiagnosticKind::MissingAsset {
                        path,
                        error: error.clone(),
                    },
                ));
            }
        }
        part.finish(&mut diagnostics);
    }
    diagnostics
}

impl Part {
    fn check_inline_formulas(&mut self, evaluation: &mut Evaluation<'_>) {
        self.diagnostics
            .extend(self.document.formulas().filter_map(|formula| {
                let kind =
                    formula_diagnostic(evaluation.inline(formula.body), formula.body.trim())?;
                Some((formula.node.span(), kind))
            }));
    }

    fn finish(mut self, diagnostics: &mut Vec<Diagnostic>) {
        self.diagnostics.sort_by_key(|(span, _)| span.start);
        let source = self.document.source();
        let first = source
            .strip_prefix('\u{feff}')
            .map_or(0, |rest| source.len() - rest.len());
        let mut lines = std::iter::once(first)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .peekable();
        let numbers = NumberedLines::of(&self.document);
        let mut line = 0;
        let mut position = lines.next().unwrap();
        let mut column = 1;
        for (span, kind) in self.diagnostics {
            while lines.peek().is_some_and(|&start| start <= span.start) {
                line += 1;
                position = lines.next().unwrap();
                column = 1;
            }
            column += source[position.min(span.start)..span.start].chars().count();
            position = span.start;
            diagnostics.push(Diagnostic {
                part: self.path.clone(),
                span,
                line: numbers.place(line),
                column,
                kind,
            });
        }
    }

    fn new(path: PathBuf, source: &str) -> Self {
        let document = parse(source);
        let unknown = document.unknown_words().into_iter();
        Self {
            path,
            diagnostics: unknown
                .map(|(span, why)| (span, DiagnosticKind::UnknownWord(why)))
                .collect(),
            document,
        }
    }
}

fn formula_diagnostic(result: FormulaResult, expression: &str) -> Option<DiagnosticKind> {
    match result {
        FormulaResult::Filled(_) => None,
        FormulaResult::Unfilled => Some(DiagnosticKind::UnfilledFormula(expression.into())),
        FormulaResult::Error(error) => Some(DiagnosticKind::FormulaError {
            expression: expression.into(),
            error,
        }),
    }
}

pub(super) fn nodes(document: &Document) -> impl Iterator<Item = Node<'_>> {
    document
        .blocks()
        .flat_map(|node| std::iter::once(node).chain(node.descendants()))
}

fn child(node: Node<'_>, kind: Kind) -> Node<'_> {
    node.children().find(|child| child.kind() == kind).unwrap()
}

pub(super) fn unescape_target(raw: &str) -> String {
    let mut result = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            result.push(chars.next().unwrap());
        } else {
            result.push(ch);
        }
    }
    result
}
