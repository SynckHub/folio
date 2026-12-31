// [$$-en-US]#,##0.00_);[Red]([$$-en-US]#,##0.00)

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use super::format_number;
use crate::formatter::{
    format::{format_text, Mark},
    lexer::{Lexer, Token},
};
use crate::locale::get_default_locale;

#[test]
fn dollar_en_us() {
    let mut lexer = Lexer::new("[$$-en-US]");
    let token = lexer.next_token();
    assert!(matches!(token, Token::Text(symbol) if symbol == "$"));
}

#[test]
fn dollar_409() {
    let mut lexer = Lexer::new("[$$-409]");
    let token = lexer.next_token();
    assert!(matches!(token, Token::Text(symbol) if symbol == "$"));
}

#[test]
fn what_the_brackets_hold() {
    let en = get_default_locale();
    let show = |value, format: &str| format_number(value, format, en).text;
    assert_eq!(show(46379.0, "[$-409]d\\-mmm\\-yy;@"), "23-Dec-26");
    assert_eq!(show(5.0, "[$USD-409] 0.0"), "USD 5.0");
    assert_eq!(show(5.0, "0 [$€-407]"), "5 €");
    assert_eq!(show(-5.0, "_-[$€-2]* 0_-;-[$€-2]* 0_-"), "-€5 ");
}

/// Formats of real financial models.
#[test]
fn financial_models() {
    let en = get_default_locale();
    let show = |value, format: &str| format_number(value, format, en).text;
    assert_eq!(show(12.35, "0.0x"), "12.4x");
    assert_eq!(show(-2.0, "0.0x;[Red](0.0x);-"), "(2.0x)");
    assert_eq!(show(2026.0, "0\"A\""), "2026A");
    assert_eq!(show(1.0, "0.\"x\""), "1.x");
    // The last of three sections is for text, not for zero.
    assert_eq!(show(0.0, "0.0%_);\\(0.0%\\);@_)"), "0.0% ");
    // Two texts side by side, not a quote inside one.
    assert_eq!(show(0.0, "0;0;\"$\"\"-\""), "$-");
    let limits = "[>=0.05]0.0_);[<=-0.05]\\(0.0\\);\"-\"_)";
    assert_eq!(show(-1.0, limits), "(1.0)");
    assert_eq!(show(0.01, limits), "- ");
}

#[test]
fn what_gives_way_to_the_width_of_the_cell() {
    let en = get_default_locale();
    let accounting = "_($* 0_);_($* (0);_($* \"-\"_);_(@_)";
    let shown = format_number(7.0, accounting, en);
    assert_eq!(shown.text, " $7 ");
    assert_eq!(
        shown.marks,
        [
            (0, Mark::Width('(')),
            (2, Mark::Fill(' ')),
            (3, Mark::Width(')'))
        ]
    );
    let shown = format_text("Cash", accounting);
    assert_eq!(shown.text, " Cash ");
    assert_eq!(shown.marks, [(0, Mark::Width('(')), (5, Mark::Width(')'))]);
}
