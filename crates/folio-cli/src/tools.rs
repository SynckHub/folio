//! The commands as tools over the Model Context Protocol.

use std::{io, path::Path};

use serde_json::{Value, json};

use crate::{
    CHANGES, DOCUMENTS, GUIDE, convert, kind, merge, messages,
    parts::{self, Result},
};

/// The guide of one kind of part, or the one to begin with.
pub fn guide(about: Option<&str>) -> Result<String> {
    Ok(match about {
        None => GUIDE.into(),
        Some("documents") => DOCUMENTS.into(),
        Some("sheets") => format!(
            "{}\nCHANGES OF `edit` FOR SHEETS, IN A JSON LIST\n{}",
            sheet_tools::GUIDE,
            sheet_tools::CHANGES
        ),
        Some("slides") => slide_format::GUIDE.into(),
        Some(other) => {
            return Err(format!(
                "there is no guide about `{other}`: there is one about \"documents\", one about \"sheets\" and one about \"slides\""
            ));
        }
    })
}

pub fn serve() -> io::Result<()> {
    let call = |name: &str, arguments: &Value| {
        let given = |name: &str| arguments[name].as_str();
        if name == "guide" {
            return guide(given("about").filter(|about| !about.is_empty()));
        }
        let needed = |name: &str| given(name).ok_or(format!("give the `{name}`"));
        if name == "merge" {
            let files = merge::Files {
                base: Path::new(needed("base")?),
                mine: Path::new(needed("mine")?),
                theirs: Path::new(needed("theirs")?),
                output: given("output").map(Path::new),
            };
            let takes = arguments["take"].as_object().into_iter().flatten();
            let takes = takes.map(|(id, side)| {
                let side = side.as_str().and_then(merge::side_of);
                let side = side.ok_or_else(|| messages::no_take(id))?;
                Ok((id.clone(), side))
            });
            let report = merge::merge(&files, &takes.collect::<Result<_>>()?)?;
            return Ok(merge::written(&report));
        }
        let file = Path::new(needed("file")?);
        match name {
            "new" => {
                let text = needed("text")?.to_owned();
                let kind = kind(arguments["sheet"] == true, arguments["slides"] == true);
                convert::new(file, text, given("title"), kind)
            }
            "import" => convert::import(Path::new(needed("from")?), file),
            "export" => {
                let to = Path::new(needed("to")?);
                convert::export(file, to, given("name"), arguments["replace"] == true)
            }
            _ => parts::call(file, name, arguments),
        }
    };
    sheet_tools::serve_tools(
        io::stdin().lock(),
        io::stdout().lock(),
        &definitions(),
        GUIDE,
        call,
    )
}

fn definitions() -> Vec<Value> {
    let text = |about: &str| json!({"type": "string", "description": about});
    let is = |about: &str| json!({"type": "boolean", "description": about});
    let file = text("Path of the .folio, .fsheet or .fslides file.");
    let tool = |name: &str, about: &str, mut properties: Value, required: &[&str]| {
        let mut required = required.to_vec();
        if !["guide", "merge"].contains(&name) {
            properties["file"] = file.clone();
            required.insert(0, "file");
        }
        json!({
            "name": name,
            "description": about,
            "inputSchema": {"type": "object", "properties": properties, "required": required},
        })
    };
    // What is only about sheets says it itself.
    let of_sheets = |name: &str| {
        let tools = sheet_tools::definitions(true).into_iter();
        let mut tools = tools.filter(|tool| tool["name"] == name);
        tools.next().expect("a tool for sheets")
    };
    vec![
        tool(
            "guide",
            "How documents, sheets, or slides are written, with an example. Read the one that you need once, before your first edit.",
            json!({"about": {"type": "string", "enum": ["documents", "sheets", "slides"]}}),
            &[],
        ),
        tool(
            "read",
            "The text of a folio as it is saved, which `edit` changes: of everything, or with `name` of one document, sheet, presentation or section. Long tables are cut short. It does not have the results of the formulas of sheets: use `show`.",
            json!({
                "name": text("The name or file of a document, a sheet or a presentation, a section of a sheet, `settings.json` for the page and its look, `fields` for all the fields or `fields/price.json` for one file of them, or the path of a file that a cell of a {file} column has (`contracts/a.pdf`)."),
                "from": {"type": "integer", "description": "The line to go on from, when an answer says there is more."},
                "printed": is("A document as it prints, without its markup. The quotes of answers are words of this."),
            }),
            &[],
        ),
        tool(
            "show",
            "Cells of sheets with their results, and with column letters and row numbers. Without `name`, a list of the documents, the presentations, the sheets and all their sections.",
            json!({
                "name": text("A section (`Sellers`), or cells of it (`Sellers!B2:D9`, `Sellers!4:20`, `Payments[Total]`)."),
                "formulas": is("Also show the formula of each result."),
            }),
            &[],
        ),
        tool(
            "find",
            "Where a text is, also through bold, colours and links: whole lines of documents, as they are written, with the clause number that each prints, those of presentations with their slide, fields, and cells, formulas, names and comments of sheets. For cells, a column or a name (`Terms!B1`, `Payments[Total]`, `Rate`) it also gives the formulas that use them.",
            json!({
                "text": text("What to look for, whatever its capitals."),
                "name": text("Only there: a document, a presentation, a sheet, a section, or the path of a file that a cell of a {file} column has."),
            }),
            &["text"],
        ),
        tool(
            "edit",
            &format!(
                "Changes documents, fields, presentations and sheets, all of `changes` or nothing, brings what documents show of the sheets up to date, and answers with what changed and what is wrong now. Each change is one of:\n{CHANGES}"
            ),
            json!({"changes": {"type": "array", "items": {"type": "object"}}}),
            &["changes"],
        ),
        of_sheets("ask"),
        tool(
            "check",
            "Everything that is wrong. In documents: references to nothing, names that are there twice, fields without a value, errors in calculations, missing pictures, values and tables that are not what the sheets have now or whose source is gone. In presentations: words that do nothing, what is not shown, is empty, does not fit or covers something else. In sheets: errors and where they come from, loops, checks that fail, values that do not fit, answers that are out of date.",
            json!({}),
            &[],
        ),
        of_sheets("query"),
        tool(
            "new",
            "Makes a folio with one document, one sheet or one presentation, and answers with what is wrong in it. It never replaces a file. To add to a folio that is there use `edit`, with `new_document`, `new_sheet` or `new_presentation`.",
            json!({
                "text": text("The whole text of the document, sheet or presentation, as `guide` says."),
                "sheet": is("The text is that of a sheet. A .fsheet file always is one."),
                "slides": is("The text is that of a presentation. A .fslides file always is one."),
                "title": text("The title of a document."),
            }),
            &["text"],
        ),
        tool(
            "import",
            "Makes the folio `file` from a Word, PowerPoint, Excel or CSV file, and answers with what it has and with what is not the same.",
            json!({"from": text("Path of the .docx, .pptx, .xlsx, .xlsm, .csv or .tsv file.")}),
            &["from"],
        ),
        tool(
            "export",
            "Writes the documents as a PDF or Word file, one presentation as PDF or PowerPoint, the sheets as an Excel file, or one section as CSV.",
            json!({
                "to": text("Path of the .pdf, .docx, .pptx, .xlsx or .csv file to make."),
                "name": text("The section that goes in the CSV file, the presentation that goes in the PDF or PowerPoint file, or a document in Support that goes in a PDF or Word file on its own."),
                "replace": is("Write over a file that is there."),
            }),
            &["to"],
        ),
        tool(
            "merge",
            "Brings two versions of a file together that were both made of the same earlier one, and never changes any of the three. Answers with JSON: `changes` has what each side did, and `cases` what both changed, each with its value before, in mine and in theirs, and with what is in the result. Show the cases to the user and let them choose: then merge the same three files again with `take`. Without `output` it only answers.",
            json!({
                "base": text("Path of the version that both began with: a .folio, .fdoc, .fsheet or .fslides file."),
                "mine": text("Path of one version."),
                "theirs": text("Path of the other version."),
                "output": text("Path of the file to make. It never replaces one."),
                "take": {
                    "type": "object",
                    "description": "What stays in each case, by its id: `mine` or `theirs`. In a case that is not here, mine stays, and what one deleted and the other changed stays too.",
                    "additionalProperties": {"type": "string", "enum": ["mine", "theirs"]},
                },
            }),
            &["base", "mine", "theirs"],
        ),
    ]
}
