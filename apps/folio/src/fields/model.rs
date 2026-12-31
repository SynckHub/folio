use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use folio_format::{Document, Evaluation, FieldValue, Fields, FormulaResult, field_name, parse};
use sheet_core::FieldUse;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Target {
    pub key: String,
    pub group: bool,
}

impl Target {
    pub fn field(key: &str) -> Self {
        Self {
            key: key.to_owned(),
            group: false,
        }
    }

    /// All that a file has.
    pub fn file(name: &str) -> Self {
        Self {
            key: name.to_owned(),
            group: true,
        }
    }

    /// The line of a file where a field is added. No field has such a name.
    pub fn adding(file: &str) -> Self {
        Self::field(&format!("{file}."))
    }

    pub fn is_adding(&self) -> bool {
        !self.group && self.key.ends_with('.')
    }

    pub fn is_field(&self) -> bool {
        !self.group && !self.is_adding()
    }

    pub fn is_file(&self) -> bool {
        self.group && !self.key.contains('.')
    }

    pub fn matches(&self, key: &str) -> bool {
        if self.group {
            key.strip_prefix(&self.key)
                .is_some_and(|tail| tail.starts_with('.'))
        } else {
            key == self.key
        }
    }

    pub fn renamed(&self, key: &str, name: &str) -> Option<String> {
        self.matches(key)
            .then(|| format!("{name}{}", &key[self.key.len()..]))
    }
}

#[derive(Clone)]
pub(super) struct Part {
    pub file: String,
    pub name: String,
    pub source: String,
}

impl Part {
    pub fn edits(&self, target: &Target, name: &str) -> Vec<(Range<usize>, String)> {
        let document = parse(&self.source);
        let mut edits: Vec<_> = document
            .fields()
            .filter_map(|field| {
                let new = target.renamed(field.name, name)?;
                let span = field.node.span();
                Some((span.start + 2..span.end - 2, new))
            })
            .chain(
                document
                    .formulas()
                    .flat_map(|formula| formula.references())
                    .filter_map(|(key, span)| Some((span, target.renamed(key, name)?))),
            )
            .collect();
        edits.sort_by_key(|(span, _)| span.start);
        edits
    }
}

pub(super) fn source_uses(document: &Document) -> Vec<(&str, Range<usize>)> {
    let mut uses: Vec<_> = document
        .fields()
        .map(|field| (field.name, field.node.span()))
        .chain(document.formulas().flat_map(|formula| formula.references()))
        .collect();
    uses.sort_by_key(|(_, span)| span.start);
    uses
}

#[derive(Clone)]
pub(super) enum UseSource {
    Document {
        file: String,
        document: String,
        line: usize,
    },
    Formula {
        field: String,
    },
    /// A formula of a sheet, by its cell.
    Sheet {
        place: String,
    },
}

#[derive(Clone)]
pub(super) struct Use {
    order: usize,
    pub key: String,
    pub span: Range<usize>,
    pub excerpt: String,
    pub source: UseSource,
}

struct Entry {
    target: Target,
    uses: Vec<Use>,
}

#[derive(Default)]
pub(super) struct List {
    entries: Vec<Entry>,
}

#[derive(Default)]
struct Group {
    children: Vec<(Target, Group)>,
    positions: HashMap<String, usize>,
}

impl Group {
    fn insert(&mut self, field: &Target) {
        let mut group = self;
        for (index, _) in field.key.match_indices('.') {
            let prefix = &field.key[..index];
            let index = *group.positions.entry(prefix.into()).or_insert_with(|| {
                let index = group.children.len();
                group.children.push((
                    Target {
                        key: prefix.into(),
                        group: true,
                    },
                    Group::default(),
                ));
                index
            });
            group = &mut group.children[index].1;
        }
        group.children.push((field.clone(), Group::default()));
    }

    fn flatten(self, collapsed: &HashSet<String>, depth: usize, rows: &mut Vec<Row>) {
        for (target, group) in self.children {
            let closed = target.group && collapsed.contains(&target.key);
            rows.push(Row {
                target,
                depth,
                closed,
            });
            if !closed {
                group.flatten(collapsed, depth + 1, rows);
            }
        }
    }
}

pub(super) struct Row {
    pub target: Target,
    pub depth: usize,
    pub closed: bool,
}

pub(super) fn overlaps(left: &str, right: &str) -> bool {
    left == right
        || left
            .strip_prefix(right)
            .is_some_and(|rest| rest.starts_with('.'))
        || right
            .strip_prefix(left)
            .is_some_and(|rest| rest.starts_with('.'))
}

impl List {
    pub fn new(parts: &[Part], sheets: &[FieldUse], values: &Fields) -> Self {
        let mut entries: Vec<Entry> = Vec::new();
        let mut positions = HashMap::new();
        for (order, part) in parts.iter().enumerate() {
            let mut line = 1;
            let mut line_start = 0;
            let mut scanned = 0;
            let mut line_end = 0;
            let parsed = parse(&part.source);
            for (key, span) in source_uses(&parsed) {
                for (offset, _) in part.source[scanned..span.start].match_indices('\n') {
                    line += 1;
                    line_start = scanned + offset + 1;
                }
                scanned = span.start;
                if line_end <= line_start {
                    line_end = part.source[span.end..]
                        .find('\n')
                        .map_or(part.source.len(), |offset| span.end + offset);
                }
                let index = *positions.entry(key.to_owned()).or_insert_with(|| {
                    let index = entries.len();
                    entries.push(Entry {
                        target: Target::field(key),
                        uses: Vec::new(),
                    });
                    index
                });
                entries[index].uses.push(Use {
                    order,
                    key: key.to_owned(),
                    span,
                    excerpt: part.source[line_start..line_end].trim().to_owned(),
                    source: UseSource::Document {
                        file: part.file.clone(),
                        document: part.name.clone(),
                        line,
                    },
                });
            }
        }
        for (order, there) in sheets.iter().enumerate() {
            for key in &there.names {
                let index = *positions.entry(key.clone()).or_insert_with(|| {
                    let index = entries.len();
                    entries.push(Entry {
                        target: Target::field(key),
                        uses: Vec::new(),
                    });
                    index
                });
                entries[index].uses.push(Use {
                    order: parts.len() + order,
                    key: key.clone(),
                    span: 0..0,
                    excerpt: format!("={}", there.formula),
                    source: UseSource::Sheet {
                        place: there.place.clone(),
                    },
                });
            }
        }
        for (key, _) in values.of_files().filter(|(key, _)| field_name(key)) {
            positions.entry(key.to_owned()).or_insert_with(|| {
                let index = entries.len();
                entries.push(Entry {
                    target: Target::field(key),
                    uses: Vec::new(),
                });
                index
            });
        }
        for (index, (owner, field)) in values.iter().enumerate() {
            let Some(expression) = field.formula() else {
                continue;
            };
            for (key, span) in field.references() {
                let entry = *positions.entry(key.to_owned()).or_insert_with(|| {
                    let index = entries.len();
                    entries.push(Entry {
                        target: Target::field(key),
                        uses: Vec::new(),
                    });
                    index
                });
                entries[entry].uses.push(Use {
                    order: parts.len() + sheets.len() + index,
                    key: key.to_owned(),
                    span,
                    excerpt: expression.into(),
                    source: UseSource::Formula {
                        field: owner.into(),
                    },
                });
            }
        }
        Self { entries }
    }

    pub fn rows(
        &self,
        values: &Fields,
        collapsed: &HashSet<String>,
        unfilled: bool,
        query: &str,
        file: Option<&str>,
    ) -> Vec<Row> {
        let of_file = file.map(Target::file);
        let mut tree = Group::default();
        let mut evaluation = Evaluation::new(values);
        for entry in &self.entries {
            let key = &entry.target.key;
            if of_file.as_ref().is_some_and(|file| !file.matches(key)) {
                continue;
            }
            if unfilled && evaluation.field(key) != FormulaResult::Unfilled {
                continue;
            }
            if !query.is_empty()
                && !key.contains(query)
                && !key.replace('_', " ").contains(query)
                && !evaluation
                    .field(key)
                    .display()
                    .is_some_and(|value| value.to_lowercase().contains(query))
                && !values
                    .get(key)
                    .and_then(FieldValue::formula)
                    .is_some_and(|formula| formula.contains(query))
            {
                continue;
            }
            tree.insert(&entry.target);
        }
        let mut rows = Vec::new();
        match file {
            // Its name is on the tab.
            Some(_) => {
                for (_, group) in tree.children {
                    group.flatten(collapsed, 0, &mut rows);
                }
            }
            None => tree.flatten(collapsed, 0, &mut rows),
        }
        rows
    }

    pub fn use_count(&self, target: &Target) -> usize {
        self.entries
            .iter()
            .filter(|entry| target.matches(&entry.target.key))
            .map(|entry| entry.uses.len())
            .sum()
    }

    pub fn uses(&self, target: &Target) -> Vec<Use> {
        let mut uses: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| target.matches(&entry.target.key))
            .flat_map(|entry| entry.uses.iter().cloned())
            .collect();
        uses.sort_by_key(|occurrence| (occurrence.order, occurrence.span.start));
        uses
    }

    pub fn has(&self, target: &Target) -> bool {
        self.entries
            .iter()
            .any(|entry| target.matches(&entry.target.key))
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.target.key.as_str())
    }

    pub fn rename_valid(&self, target: &Target, name: &str) -> bool {
        field_name(name)
            && target.key != name
            && (target.is_file() || self.has(target))
            && !self
                .keys()
                .filter(|key| !target.matches(key))
                .any(|key| overlaps(key, name))
    }
}

pub(super) fn field_value(values: &Fields, target: &Target) -> FieldValue {
    values.get(&target.key).cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_rows_follow_first_use_and_append_unused_in_file_order() {
        let fields =
            Fields::from_json(br#"{"unused.z":"","beta.q":"","alpha.unused":"","unused.a":""}"#)
                .unwrap();
        let parts = [
            Part {
                file: "a.fdoc".into(),
                name: "Agreement".into(),
                source: "{{alpha.deep.first}} {{beta.q}}\r\n{{alpha.second}}\n".into(),
            },
            Part {
                file: "b.fdoc".into(),
                name: "Annex".into(),
                source: "{{alpha.second}} {{alpha.deep.first}}\n".into(),
            },
        ];
        let list = List::new(&parts, &[], &fields);
        let rows = list.rows(&fields, &HashSet::new(), false, "", None);
        assert_eq!(
            rows.iter()
                .map(|row| (row.target.key.as_str(), row.depth))
                .collect::<Vec<_>>(),
            [
                ("alpha", 0),
                ("alpha.deep", 1),
                ("alpha.deep.first", 2),
                ("alpha.second", 1),
                ("alpha.unused", 1),
                ("beta", 0),
                ("beta.q", 1),
                ("unused", 0),
                ("unused.z", 1),
                ("unused.a", 1),
            ]
        );
        let collapsed = list.rows(&fields, &HashSet::from(["alpha".into()]), false, "", None);
        assert_eq!(
            collapsed
                .iter()
                .map(|row| row.target.key.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "beta", "beta.q", "unused", "unused.z", "unused.a"]
        );
        assert_eq!(
            folio_editor::field_label("completion.long_stop_date").as_ref(),
            "Long stop date"
        );
        let uses = list.uses(&Target {
            key: "alpha".into(),
            group: true,
        });
        assert_eq!(
            uses.iter()
                .map(|usage| match &usage.source {
                    UseSource::Document { document, line, .. } => (document.as_str(), *line),
                    _ => panic!("expected document use"),
                })
                .collect::<Vec<_>>(),
            [
                ("Agreement", 1),
                ("Agreement", 2),
                ("Annex", 1),
                ("Annex", 1)
            ]
        );
        assert_eq!(uses[1].excerpt, "{{alpha.second}}");
        assert!(uses[2].span.start < uses[3].span.start);
    }
}
