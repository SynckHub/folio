use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

use fluent_bundle::FluentArgs;
use folio_format::{Document, Kind, Node as Syntax, RunKind, table};
use gpui_kit::accesskit::{Action, Node, NodeId, Role};

use super::{Run, Text};

thread_local! {
    static CATALOGUE: shell::l10n::Catalogue = shell::l10n::Catalogue::new(&[
        include_str!("../../locales/en-US/accessibility.ftl"),
    ]);
}

pub(super) fn message(key: &str, value: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("value", value);
    CATALOGUE.with(|catalogue| catalogue.translate(key, Some(&args)).to_string())
}

#[derive(Default)]
pub(super) struct Structure {
    pub objects: Vec<Object>,
    pub edges: Vec<Edge>,
}

#[derive(Clone)]
pub(super) struct Object {
    pub id: NodeId,
    pub node: Node,
    pub offset: Option<usize>,
}

pub(super) struct Edge {
    pub at: usize,
    pub open: Option<usize>,
}

struct Capture<'a> {
    text: &'a Text,
    snapshot: &'a crate::buffer::Buffer,
    scope: u64,
    structure: Structure,
    rich: bool,
}

impl Structure {
    pub fn capture(
        syntax: &Document,
        text: &Text,
        snapshot: &crate::buffer::Buffer,
        scope: u64,
        rich: bool,
    ) -> Self {
        let mut capture = Capture {
            text,
            snapshot,
            scope,
            structure: Self::default(),
            rich,
        };
        for block in syntax.blocks() {
            capture.visit(block);
        }
        capture.structure
    }

    pub fn attach(&self, text: &Text, runs: &[Run]) -> (Vec<NodeId>, Vec<Object>) {
        let mut objects = self.objects.clone();
        let mut children = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        let mut edges = self.edges.iter().peekable();
        for run in runs {
            let part = &text.parts[run.part];
            let start = part.value_start + part.boundaries[run.characters.start].0;
            while edges.peek().is_some_and(|edge| edge.at <= start) {
                attach_edge(
                    edges.next().unwrap(),
                    &mut stack,
                    &mut children,
                    &mut objects,
                );
            }
            if let Some(&parent) = stack.last() {
                let parent = &mut objects[parent].node;
                parent.push_child(run.id);
                if let Some(bounds) = run.node.as_ref().and_then(Node::bounds) {
                    parent.set_bounds(parent.bounds().map_or(bounds, |old| old.union(bounds)));
                }
            } else {
                children.push(run.id);
            }
        }
        for edge in edges {
            attach_edge(edge, &mut stack, &mut children, &mut objects);
        }
        (children, objects)
    }
}

fn attach_edge(
    edge: &Edge,
    stack: &mut Vec<usize>,
    children: &mut Vec<NodeId>,
    objects: &mut [Object],
) {
    if let Some(index) = edge.open {
        let id = objects[index].id;
        if let Some(&parent) = stack.last() {
            objects[parent].node.push_child(id);
        } else {
            children.push(id);
        }
        stack.push(index);
    } else {
        let child = stack.pop().unwrap();
        if let Some(&parent) = stack.last()
            && let Some(bounds) = objects[child].node.bounds()
        {
            let parent = &mut objects[parent].node;
            parent.set_bounds(parent.bounds().map_or(bounds, |old| old.union(bounds)));
        }
    }
}

impl Capture<'_> {
    fn visit(&mut self, syntax: Syntax<'_>) {
        match syntax.kind() {
            Kind::Heading(level) => {
                let mut node = Node::new(Role::Heading);
                node.set_level(usize::from(level));
                let span = syntax.span();
                let offset = syntax
                    .visible_runs()
                    .into_iter()
                    .find(|run| matches!(run.kind, RunKind::Visible(_)))
                    .map_or(span.start, |run| run.source.start);
                node.set_label(self.name(syntax, span.clone()));
                let end = self.open(syntax, span, node, Some(offset));
                self.visit_children(syntax);
                self.close(end);
            }
            Kind::Table => self.table(syntax),
            Kind::Link | Kind::Autolink | Kind::CrossReference => self.link(syntax),
            Kind::Footnote => self.footnote(syntax),
            Kind::Label => self.metadata(syntax, "ax-label", syntax.text()),
            Kind::Start(value) => self.metadata(syntax, "ax-start", &value.to_string()),
            Kind::FieldName => self.metadata(syntax, "ax-field", syntax.text()),
            Kind::FormulaBody => self.metadata(syntax, "ax-formula", syntax.text()),
            Kind::Alt => self.metadata(syntax, "ax-alt", syntax.text()),
            Kind::CodeInfo => self.metadata(syntax, "ax-code-language", syntax.text()),
            Kind::AutomaticNumber => self.metadata(syntax, "ax-automatic-number", ""),
            Kind::LiteralNumber => self.metadata(syntax, "ax-literal-number", syntax.text()),
            _ => self.visit_children(syntax),
        }
    }

    fn visit_children(&mut self, syntax: Syntax<'_>) {
        for child in syntax.children() {
            self.visit(child);
        }
    }

    fn table(&mut self, syntax: Syntax<'_>) {
        let mut table = Node::new(Role::Table);
        table.set_row_count(syntax.children().count());
        let grid = table::grid(syntax);
        let columns = table::columns(&grid).len();
        table.set_column_count(columns);
        if let Some(source) = table::source(syntax) {
            table.set_description(message("ax-source", source));
        }
        let end = self.open(syntax, syntax.span(), table, None);
        let cells_start = self.structure.objects.len();
        let mut headers = vec![None; columns];
        let rows = syntax.children().zip(grid);
        for (row_index, (row, cells)) in rows.enumerate() {
            let mut node = Node::new(Role::Row);
            node.set_row_index(row_index);
            let row_end = self.open(row, row.span(), node, None);
            for place in cells {
                let (column, cell) = (place.column, place.node);
                let role = if cell.kind() == Kind::HeaderCell {
                    Role::ColumnHeader
                } else {
                    Role::Cell
                };
                let content = table::cell_content(cell);
                let mut node = Node::new(role);
                node.set_row_index(row_index);
                node.set_column_index(column);
                if place.columns > 1 {
                    node.set_column_span(place.columns);
                }
                if place.rows > 1 {
                    node.set_row_span(place.rows);
                }
                node.set_label(self.name(cell, content.clone()));
                let cell_end = self.open(cell, content.clone(), node, Some(content.start));
                if role == Role::ColumnHeader && place.columns == 1 {
                    headers[column].get_or_insert(self.structure.objects.last().unwrap().id);
                }
                for child in cell.children().filter(|child| {
                    let span = child.span();
                    content.start <= span.start && span.end <= content.end
                }) {
                    self.visit(child);
                }
                self.close(cell_end);
            }
            self.close(row_end);
        }
        for object in &mut self.structure.objects[cells_start..] {
            if object.node.role() == Role::Cell
                && let Some(header) = headers[object.node.column_index().unwrap()]
            {
                object.node.push_described_by(header);
            }
        }
        self.close(end);
    }

    fn link(&mut self, syntax: Syntax<'_>) {
        let span = syntax.span();
        let mut node = Node::new(Role::Link);
        let label_span = syntax
            .children()
            .find(|child| child.kind() == Kind::LinkText)
            .map_or(span.clone(), Syntax::span);
        let mut label = self.name(syntax, label_span);
        let target = syntax.children().find(|child| child.kind() == Kind::Target);
        if label.is_empty() {
            label = target.map_or(syntax.text(), Syntax::text).to_owned();
        }
        node.set_label(label);
        match syntax.kind() {
            Kind::CrossReference => {
                if let Some(target) = target {
                    node.set_description(message("ax-reference", target.text()));
                }
            }
            Kind::Autolink => node.set_url(folio_format::autolink_href(syntax.text()).as_ref()),
            _ => {
                if let Some(target) = target {
                    node.set_url(crate::projection::unescape(target.text()));
                }
            }
        }
        let end = self.open(syntax, span.clone(), node, Some(span.start));
        self.visit_children(syntax);
        self.close(end);
    }

    /// Its number, which says its text. As plain text, all of it shows.
    fn footnote(&mut self, syntax: Syntax<'_>) {
        if !self.rich {
            return self.visit_children(syntax);
        }
        let span = syntax.span();
        let mut node = Node::new(Role::Link);
        node.set_label(message("ax-footnote", &self.name(syntax, span.clone())));
        node.set_description(syntax.note_lines());
        let end = self.open(syntax, span.clone(), node, Some(span.start));
        self.close(end);
    }

    fn name(&self, syntax: Syntax<'_>, source: Range<usize>) -> String {
        if self.rich {
            let start = self.text.display_at(source.start);
            let end = self.text.display_at(source.end);
            self.text.value[start..end].trim().to_owned()
        } else {
            let span = syntax.span();
            syntax
                .visible_runs()
                .into_iter()
                .filter(|run| {
                    matches!(run.kind, RunKind::Visible(_))
                        && run.source.start >= source.start
                        && run.source.end <= source.end
                })
                .map(|run| {
                    &syntax.text()[run.source.start - span.start..run.source.end - span.start]
                })
                .collect::<String>()
                .trim()
                .to_owned()
        }
    }

    fn metadata(&mut self, syntax: Syntax<'_>, key: &str, value: &str) {
        let span = syntax.span();
        let mut node = Node::new(Role::Button);
        node.set_label(message(key, value));
        let end = self.open(syntax, span.end..span.end, node, Some(span.start));
        self.close(end);
    }

    fn open(
        &mut self,
        syntax: Syntax<'_>,
        source: Range<usize>,
        mut node: Node,
        offset: Option<usize>,
    ) -> usize {
        let mut hash = DefaultHasher::new();
        (
            "folio-structure",
            self.scope,
            self.snapshot.anchor_after(syntax.span().start),
            node.role(),
            node.label(),
        )
            .hash(&mut hash);
        if offset.is_some() {
            node.add_action(Action::Click);
            node.add_action(Action::ScrollIntoView);
        }
        let index = self.structure.objects.len();
        self.structure.objects.push(Object {
            id: NodeId(hash.finish()),
            node,
            offset,
        });
        self.structure.edges.push(Edge {
            at: self.text.display_at(source.start),
            open: Some(index),
        });
        self.text.display_at(source.end)
    }

    fn close(&mut self, at: usize) {
        self.structure.edges.push(Edge { at, open: None });
    }
}
