use folio_format::{commands::*, parse};

fn check(source: &str, selected: &str, expected: &str) {
    let start = source.find(selected).unwrap();
    let selection = Selection {
        anchor: start,
        head: start + selected.len(),
    };
    let change = insert_checkboxes(&parse(source), &[selection]);
    assert_eq!(change.apply(source), expected);
    // What was selected stays selected, with the checkboxes inside it.
    let after = change.selections[0];
    let text = &expected[after.anchor..after.head];
    assert_eq!(
        text.trim_start_matches(CHECKBOX).replace(CHECKBOX, ""),
        selected
    );
}

#[test]
fn a_checkbox_goes_before_the_selected_text() {
    check("Agree or not\r\n", "not", "Agree or ☐ not\r\n");
    check("- Read it\n", "- Read it", "- ☐ Read it\n");
    check("| A | B |\n| c | d |\n", "d", "| A | B |\n| c | ☐ d |\n");
}

#[test]
fn every_selected_line_has_its_own_checkbox() {
    check(
        "# Tasks\r\n\r\n- Read\r\n- #. **Sign** it\r\nSend\r\nKeep\r\n",
        "Tasks\r\n\r\n- Read\r\n- #. **Sign** it\r\nSend",
        "# ☐ Tasks\r\n\r\n- ☐ Read\r\n- #. ☐ **Sign** it\r\n☐ Send\r\nKeep\r\n",
    );
}

#[test]
fn a_tick_goes_on_and_off() {
    assert_eq!(ticked('☐'), Some('☑'));
    assert_eq!(ticked('☑'), Some('☐'));
    assert_eq!(ticked('☒'), Some('☐'));
    assert_eq!(ticked('x'), None);
}
