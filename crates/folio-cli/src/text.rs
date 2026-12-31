//! A folio as plain text, for `git diff`, and the tree of a document.

use std::{
    error::Error,
    fmt::Display,
    fs,
    io::{self, Write},
    path::Path,
};

use folio_format::parse;
use folio_package::{Comment, Folio, PartKind};
use sha2::{Digest, Sha256};
use sheet_format::{Anchor, Package};

use crate::messages;

pub fn write_tree(path: &Path, mut output: impl Write) -> Result<(), Box<dyn Error>> {
    let extension = path.extension().unwrap_or_default();
    let source = if extension.eq_ignore_ascii_case("folio") {
        let folio = Folio::open(path)?;
        let document = folio.documents().first();
        folio.document_text(document.ok_or("this folio has no documents")?.file())?
    } else if extension.eq_ignore_ascii_case("fdoc") {
        fs::read_to_string(path).map_err(|error| messages::file_failed(path, &error))?
    } else {
        return Err(messages::EXPECTED_FOLIO_TEXT.into());
    };
    output.write_all(parse(&source).dump_tree().as_bytes())?;
    Ok(())
}

pub fn write_text(path: &Path, mut output: impl Write) -> Result<(), Box<dyn Error>> {
    let folio = Folio::open(path)?;
    let fields = folio
        .fields()
        .ok_or_else(|| messages::expected_folio(path))?;
    let sheets = Package::open(path)?;
    for part in folio.parts() {
        let sheet = sheets.tabs.iter().find(|tab| tab.id == part.id());
        let source = match (part.kind(), sheet) {
            (PartKind::Document | PartKind::Slides, _) => {
                std::str::from_utf8(folio.document_bytes(part.file())?)?
            }
            (_, Some(sheet)) => &sheet.text,
            _ => "",
        };
        writeln!(
            output,
            "=== {} ({}) ===",
            one_line(part.name()),
            part.file()
        )?;
        output.write_all(source.as_bytes())?;
        if !source.is_empty() && !source.ends_with('\n') {
            // Put the next header on its own line even after an unterminated line.
            output.write_all(b"\n")?;
        }
        let mut threads = Vec::new();
        if matches!(part.kind(), PartKind::Document | PartKind::Slides) {
            for thread in folio.comments(part.id())? {
                let anchor = &thread.anchor;
                let visibility = if thread.shared { "Shared" } else { "Internal" };
                let state = if thread.resolved { ", resolved" } else { "" };
                let place = format!(
                    "[{visibility}{state}] {}..{} \"{}\"",
                    anchor.start,
                    anchor.end,
                    one_line(&anchor.quote)
                );
                threads.push((place, thread.comments));
            }
        }
        for thread in sheet.map_or(&[][..], |sheet| &sheet.comments) {
            let state = if thread.resolved { "resolved" } else { "open" };
            let place = match &thread.anchor {
                Anchor::Cells { section, cells } => format!("[{state}] {section}!{cells}"),
                Anchor::Text { text } => format!("[{state}] \"{}\"", one_line(&text.quote)),
            };
            threads.push((place, thread.comments.clone()));
        }
        if !threads.is_empty() {
            writeln!(output, "=== comments ({}) ===", part.file())?;
        }
        for (place, comments) in threads {
            writeln!(output, "{place}")?;
            write_comments(&mut output, &comments)?;
        }
    }

    for (name, bytes) in fields.entries() {
        let mut fields: serde_json::Value = serde_json::from_slice(&bytes)?;
        fields.sort_all_objects();
        writeln!(output, "=== {name} ===")?;
        serde_json::to_writer_pretty(&mut output, &fields)?;
        writeln!(output)?;
    }
    writeln!(output, "=== assets ===")?;
    for (name, size) in folio.assets() {
        let hash = Sha256::digest(folio.asset_bytes(name)?);
        writeln!(output, "{name} {size} {hash:x}")?;
    }
    Ok(())
}

fn write_comments(output: &mut impl Write, comments: &[Comment]) -> io::Result<()> {
    for comment in comments {
        writeln!(
            output,
            "  {} ({}): {}",
            one_line(&comment.author),
            comment.created,
            one_line(&comment.text)
        )?;
    }
    Ok(())
}

/// Escape a value so that it stays on one line of the text view.
fn one_line(value: impl Display) -> String {
    let value = value.to_string();
    value
        .replace('\\', "\\\\")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}
