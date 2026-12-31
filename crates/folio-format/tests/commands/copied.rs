use folio_format::{commands::*, parse};

fn at(source: &str, words: &str) -> Selection {
    let anchor = source.find(words).unwrap();
    Selection {
        anchor,
        head: anchor + words.len(),
    }
}

#[test]
fn a_format_goes_to_other_words_and_lines() {
    let source =
        "# Big {align=center}\r\n[**red** one]{color=red}\r\n*plain* words here\r\n- item\r\n";
    let doc = parse(source);
    for (from, to, expected) in [
        // A word, which leaves the line as it is.
        (
            at(source, "red"),
            at(source, "plain"),
            source.replace("*plain*", "[**plain**]{color=red}"),
        ),
        (
            at(source, "words"),
            at(source, "red"),
            source.replace("[**red** one]{color=red}", "red [one]{color=red}"),
        ),
        // A whole line, from the caret in another.
        (
            Selection { anchor: 3, head: 3 },
            at(source, "*plain* words here"),
            source.replace("*plain* words here", "# plain words here {align=center}"),
        ),
        (
            at(source, "- item"),
            at(source, "*plain* words here"),
            source.replace("*plain* words here", "- plain words here"),
        ),
        // A part of a line does not become a heading.
        (
            Selection { anchor: 3, head: 3 },
            at(source, "words"),
            source.to_owned(),
        ),
    ] {
        let format = copy_format(&doc, from);
        let change = paste_format(&doc, &[to], &format);
        assert_eq!(change.apply(source), expected, "{format:?}");
        let selected = change.selections[0];
        let selected = &expected[selected.anchor..selected.head];
        assert!(!selected.contains('\n'), "{selected:?}");
    }
}
