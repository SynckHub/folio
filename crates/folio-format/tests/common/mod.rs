use folio_format::{Document, Node};

fn assert_partition<'a>(
    source: &str,
    parent: std::ops::Range<usize>,
    children: impl Iterator<Item = Node<'a>>,
    pending: &mut Vec<Node<'a>>,
) {
    let mut at = parent.start;
    for child in children {
        let span = child.span();
        assert_eq!(span.start, at, "non-contiguous children in {parent:?}");
        assert!(source.get(span.clone()).is_some());
        assert!(span.end <= parent.end);
        at = span.end;
        pending.push(child);
    }
    assert_eq!(at, parent.end);
}

pub fn check(document: &Document) {
    let source = document.source();
    assert_eq!(document.span(), 0..source.len());
    let mut pending = Vec::new();
    assert_partition(source, document.span(), document.blocks(), &mut pending);
    while let Some(node) = pending.pop() {
        let mut children = node.children().peekable();
        if children.peek().is_some() {
            assert_partition(source, node.span(), children, &mut pending);
        }
    }
    let mut reproduced = String::new();
    for block in document.blocks() {
        for node in std::iter::once(block).chain(block.descendants()) {
            if node.children().next().is_none() {
                reproduced.push_str(node.text());
            }
        }
        let mut at = block.span().start;
        for run in block.visible_runs() {
            assert_eq!(run.source.start, at, "{:?}", block.kind());
            assert!(source.get(run.source.clone()).is_some());
            at = run.source.end;
        }
        assert_eq!(at, block.span().end);
    }
    assert_eq!(reproduced, source);
}
