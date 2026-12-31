//! Equations as one line of text that means the same: `(a+b)/(2c)`, `√(x)`.

use super::{Inline, XmlNode, math};
use folio_format::{Script, TextStyle};

fn child<'a>(node: XmlNode<'a>, name: &str) -> Option<XmlNode<'a>> {
    node.children()
        .find(|child| math(*child) && child.tag_name().name() == name)
}

/// Writes what `node` holds.
pub(super) fn write(node: XmlNode<'_>, style: TextStyle, out: &mut Vec<Inline>) {
    let part = |name| child(node, name);
    match node.tag_name().name() {
        // How the parts below look, not what they say.
        name if name.ends_with("Pr") => {}
        "t" => text(node.text().unwrap_or_default(), style, out),
        "f" => fraction(node, style, out),
        "sSup" | "sSub" | "sSubSup" | "limLow" | "limUpp" => {
            if let Some(base) = part("e") {
                group(base, style, out);
            }
            scripts(node, style, out);
        }
        "sPre" => {
            scripts(node, style, out);
            if let Some(base) = part("e") {
                group(base, style, out);
            }
        }
        "rad" => {
            if let Some(degree) = part("deg") {
                script(degree, Script::Super, style, out);
            }
            text("√", style, out);
            if let Some(base) = part("e") {
                bracketed(base, style, out);
            }
        }
        "nary" => {
            text(property(node, "chr").unwrap_or("∫"), style, out);
            scripts(node, style, out);
            if let Some(base) = part("e") {
                group(base, style, out);
            }
        }
        "d" => {
            text(property(node, "begChr").unwrap_or("("), style, out);
            list(
                node,
                "e",
                property(node, "sepChr").unwrap_or("|"),
                style,
                out,
            );
            text(property(node, "endChr").unwrap_or(")"), style, out);
        }
        "func" => {
            if let Some(name) = part("fName") {
                write(name, style, out);
            }
            text(" ", style, out);
            if let Some(argument) = part("e") {
                write(argument, style, out);
            }
        }
        "acc" => {
            if let Some(base) = part("e") {
                group(base, style, out);
            }
            text(property(node, "chr").unwrap_or("\u{302}"), style, out);
        }
        "bar" => {
            if let Some(base) = part("e") {
                group(base, style, out);
            }
            text("\u{305}", style, out);
        }
        "m" => list(node, "mr", "; ", style, out),
        "mr" => list(node, "e", ", ", style, out),
        "eqArr" => list(node, "e", "; ", style, out),
        _ => {
            for child in node.children() {
                write(child, style, out);
            }
        }
    }
}

fn text(text: &str, style: TextStyle, out: &mut Vec<Inline>) {
    if !text.is_empty() {
        out.push(Inline::Text(text.into(), style));
    }
}

/// The setting `name` of the part `node`, which may be set to nothing.
fn property<'a>(node: XmlNode<'a>, name: &str) -> Option<&'a str> {
    let settings = node
        .children()
        .find(|child| math(*child) && child.tag_name().name().ends_with("Pr"))?;
    let mut values = child(settings, name)?.attributes();
    values
        .find(|value| value.name() == "val")
        .map(|value| value.value())
}

fn list(node: XmlNode<'_>, name: &str, between: &str, style: TextStyle, out: &mut Vec<Inline>) {
    let parts = node
        .children()
        .filter(|child| math(*child) && child.tag_name().name() == name);
    for (index, part) in parts.enumerate() {
        if index > 0 {
            text(between, style, out);
        }
        for child in part.children() {
            write(child, style, out);
        }
    }
}

fn fraction(node: XmlNode<'_>, style: TextStyle, out: &mut Vec<Inline>) {
    // `(1/2)x`: what follows must not read as part of the lower half.
    let binds = node.next_sibling_element().is_some_and(|next| {
        next.tag_name().name() != "r"
            || plain(next).starts_with(|ch: char| ch.is_alphanumeric() || ch == '(')
    });
    let choice = property(node, "type") == Some("noBar");
    // Word puts the brackets of `(n¦k)` around it.
    let bracketed = node.next_sibling_element().is_none()
        && node.prev_sibling_element().is_none()
        && node
            .ancestors()
            .nth(2)
            .is_some_and(|outer| math(outer) && outer.tag_name().name() == "d");
    let open = binds || choice && !bracketed;
    if open {
        text("(", style, out);
    }
    if let Some(upper) = child(node, "num") {
        group(upper, style, out);
    }
    text(if choice { "¦" } else { "/" }, style, out);
    if let Some(lower) = child(node, "den") {
        group(lower, style, out);
    }
    if open {
        text(")", style, out);
    }
}

fn scripts(node: XmlNode<'_>, style: TextStyle, out: &mut Vec<Inline>) {
    let limit = if node.tag_name().name() == "limUpp" {
        Script::Super
    } else {
        Script::Sub
    };
    for (name, to) in [("lim", limit), ("sub", Script::Sub), ("sup", Script::Super)] {
        if let Some(part) = child(node, name) {
            script(part, to, style, out);
        }
    }
}

/// Raises or lowers `node`. What is raised already is written out: `x^(a^2)`.
fn script(node: XmlNode<'_>, to: Script, style: TextStyle, out: &mut Vec<Inline>) {
    if plain(node).trim().is_empty() {
        return;
    }
    if style.script == Script::default() {
        write(
            node,
            TextStyle {
                script: to,
                ..style
            },
            out,
        );
    } else {
        let sign = if to == Script::Super { "^" } else { "_" };
        text(sign, style, out);
        group(node, style, out);
    }
}

/// Puts `node` in brackets unless it is one number, one letter or in brackets.
fn group(node: XmlNode<'_>, style: TextStyle, out: &mut Vec<Inline>) {
    let mut parts = node
        .children()
        .filter(|child| child.is_element() && !child.tag_name().name().ends_with("Pr"));
    let only = parts.next().filter(|_| parts.next().is_none());
    let whole = match only.map(|part| (part.tag_name().name(), plain(part))) {
        Some(("d", _)) => true,
        Some(("r", text)) => {
            let text = text.trim();
            text.chars().count() <= 1 || text.chars().all(|ch| ch.is_numeric() || ch == '.')
        }
        _ => plain(node).trim().is_empty(),
    };
    if whole {
        write(node, style, out);
    } else {
        bracketed(node, style, out);
    }
}

fn bracketed(node: XmlNode<'_>, style: TextStyle, out: &mut Vec<Inline>) {
    text("(", style, out);
    write(node, style, out);
    text(")", style, out);
}

fn plain(node: XmlNode<'_>) -> String {
    node.descendants()
        .filter(|node| node.tag_name().name() == "t")
        .filter_map(|node| node.text())
        .collect()
}
