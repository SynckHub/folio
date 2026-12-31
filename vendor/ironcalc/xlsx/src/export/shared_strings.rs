use std::collections::HashMap;

use ironcalc_base::types::{Font, Workbook};

use super::{escape::escape_xml, styles::font_children, xml_constants::XML_DECLARATION};

/// `looks` has the words of the strings that do not all look the same, by the number of the
/// string.
pub(crate) fn get_shared_strings_xml(
    model: &Workbook,
    looks: &HashMap<i32, Vec<(String, Font)>>,
) -> String {
    let mut shared_strings: Vec<String> = vec![];
    let count = &model.shared_strings.len();
    let unique_count = &model.shared_strings.len();
    for (index, shared_string) in (0..).zip(&model.shared_strings) {
        if let Some(runs) = looks.get(&index) {
            let runs = runs.iter().map(|(text, font)| {
                format!(
                    "<r><rPr>{}</rPr><t xml:space=\"preserve\">{}</t></r>",
                    font_children(font, "rFont"),
                    escape_xml(text)
                )
            });
            shared_strings.push(format!("<si>{}</si>", runs.collect::<String>()));
            continue;
        }
        // Some engines drop the leading and trailing whitespace of a `<t>` element
        // unless the element asks for it to be kept.
        let space = if needs_space_preserve(shared_string) {
            r#" xml:space="preserve""#
        } else {
            ""
        };
        shared_strings.push(format!(
            "<si><t{space}>{}</t></si>",
            escape_xml(shared_string)
        ));
    }
    format!("{}\n\
      <sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"{count}\" uniqueCount=\"{unique_count}\">\
        {}\
      </sst>", XML_DECLARATION, shared_strings.join(""))
}

/// True if the string starts or ends with whitespace (including newlines),
/// which XML consumers are allowed to normalize away.
fn needs_space_preserve(s: &str) -> bool {
    s.starts_with(char::is_whitespace) || s.ends_with(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::needs_space_preserve;

    #[test]
    fn preserve_detection() {
        assert!(needs_space_preserve(" girl"));
        assert!(needs_space_preserve("girl "));
        assert!(needs_space_preserve("\n"));
        assert!(!needs_space_preserve("girl"));
        assert!(!needs_space_preserve(""));
        assert!(!needs_space_preserve("a b"));
    }
}
