//! The corpus, and that the format says what the corpus has.

use slide_format::{Deck, Part, Thing};
use std::{collections::BTreeSet, fmt::Write, fs, path::PathBuf};

fn docs() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/format")
}

/// Each thing with its place in the outline, and then what `check` says.
fn tree(deck: &Deck) -> String {
    fn put(thing: &Thing, depth: usize, tree: &mut String) {
        let pad = "  ".repeat(depth);
        write!(tree, "{pad}{:?}", thing.kind).unwrap();
        for (name, value) in thing.attributes.iter() {
            match value {
                Some(value) => write!(tree, " {name}={value:?}").unwrap(),
                None => write!(tree, " {name}").unwrap(),
            }
        }
        tree.push('\n');
        for line in &thing.lines {
            writeln!(tree, "{pad}  {line:?}").unwrap();
        }
        for thing in &thing.things {
            put(thing, depth + 1, tree);
        }
    }
    let mut tree = String::new();
    for part in &deck.parts {
        match part {
            Part::Slide(slide) => put(&slide.root, 0, &mut tree),
            Part::Text(_, text) => writeln!(tree, "Outside {text:?}").unwrap(),
            Part::Broken(_, text, _) => writeln!(tree, "Broken {text:?}").unwrap(),
            Part::Look(_, look, _) => {
                let words: Vec<_> = look.iter().collect();
                writeln!(tree, "Look {words:?}").unwrap();
            }
        }
    }
    for problem in deck.check() {
        writeln!(tree, "{}: {}", problem.line, problem.message).unwrap();
    }
    tree
}

#[test]
fn corpus() {
    let mut cases = 0;
    for entry in fs::read_dir(docs().join("corpus/slides")).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_none_or(|extension| extension != "fslides")
        {
            continue;
        }
        cases += 1;
        let text = fs::read_to_string(&path).unwrap();
        let deck = Deck::parse(&text);
        assert_eq!(deck.text(), text, "{path:?}");
        // `FOLIO_BLESS_CORPUS=1` writes the trees; review every changed tree.
        if std::env::var_os("FOLIO_BLESS_CORPUS").is_some() {
            fs::write(path.with_extension("tree"), tree(&deck)).unwrap();
        }
        let expected = fs::read_to_string(path.with_extension("tree")).unwrap();
        assert_eq!(tree(&deck), expected, "{path:?}");
    }
    assert!(cases >= 6);
}

#[test]
fn the_examples_of_the_format_are_in_the_corpus() {
    let spec = fs::read_to_string(docs().join("slides.md")).unwrap();
    let examples: BTreeSet<_> = spec
        .split("```slides\n")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap())
        .collect();
    assert_eq!(examples.len(), 8);
    let corpus: Vec<_> = fs::read_dir(docs().join("corpus/slides"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    for example in examples {
        assert!(corpus.iter().any(|case| case == example), "{example}");
        assert_eq!(Deck::parse(example).check(), [], "{example}");
    }
}
