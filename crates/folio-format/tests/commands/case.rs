use folio_format::{commands::*, parse};

fn changed(source: &str, selected: &str, case: Case) -> String {
    let start = source.find(selected).unwrap();
    let selection = Selection {
        anchor: start,
        head: start + selected.len(),
    };
    change_case(&parse(source), &[selection], case).apply(source)
}

#[test]
fn letters_change_and_the_rest_stays() {
    let source = "The **SELLER's** `Code` (straße) {{name}}. \\*Now* it\r\nEnds.\r\n";
    for (case, expected) in [
        (
            Case::Upper,
            "THE **SELLER'S** `Code` (STRASSE) {{name}}. \\*NOW* IT\r\nENDS.\r\n",
        ),
        (
            Case::Lower,
            "the **seller's** `Code` (straße) {{name}}. \\*now* it\r\nends.\r\n",
        ),
        (
            Case::Words,
            "The **Seller's** `Code` (Straße) {{name}}. \\*Now* It\r\nEnds.\r\n",
        ),
    ] {
        assert_eq!(changed(source, source, case), expected);
    }
    let source = "the BUYER pays 2.5 now. then it\n\n| a b | C D |\n";
    assert_eq!(
        changed(source, source, Case::Sentence),
        "The buyer pays 2.5 now. Then it\n\n| A b | C d |\n"
    );
}

#[test]
fn the_word_at_the_caret_goes_through_all_and_keeps_the_caret() {
    let mut source = "a w**or**d b".to_string();
    let mut caret = Selection { anchor: 5, head: 5 };
    for expected in ["a W**or**d b", "a W**OR**D b", "a w**or**d b"] {
        let change = change_case(&parse(&source), &[caret], Case::Next);
        source = change.apply(&source);
        caret = change.selections[0];
        assert_eq!((source.as_str(), caret.head), (expected, 5));
    }
}
