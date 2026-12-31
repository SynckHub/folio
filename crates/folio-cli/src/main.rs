use std::{
    fs,
    io::{self, Read as _, Write as _},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Parser, Subcommand, ValueEnum};
use folio_package::PartKind;
use parts::Result;
use serde_json::json;

mod convert;
mod edit;
mod fields;
mod follow;
mod merge;
mod messages;
mod on_cells;
mod parts;
mod text;
mod tools;

/// What a folio is and how to work on one.
const GUIDE: &str = include_str!("guide.txt");
/// How documents are written.
const DOCUMENTS: &str = include_str!("documents.txt");
/// What `edit` can do, one on each line.
const CHANGES: &str = concat!(
    include_str!("changes.txt"),
    include_str!("../../sheet-tools/src/changes.txt")
);

#[derive(Parser)]
#[command(name = "folio", version, about = messages::ABOUT)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = messages::GUIDE)]
    Guide {
        #[arg(help = messages::GUIDE_ABOUT)]
        about: Option<About>,
    },
    #[command(about = messages::NEW)]
    New {
        file: PathBuf,
        #[arg(long, help = messages::TEXT)]
        text: Option<PathBuf>,
        #[arg(long, help = messages::SHEET)]
        sheet: bool,
        #[arg(long, conflicts_with = "sheet", help = messages::SLIDES)]
        slides: bool,
        #[arg(long, help = messages::TITLE)]
        title: Option<String>,
    },
    #[command(about = messages::READ)]
    Read {
        file: PathBuf,
        #[arg(help = messages::NAME)]
        name: Option<String>,
        #[arg(long, help = messages::FROM_LINE)]
        from: Option<usize>,
        #[arg(long, help = messages::PRINTED)]
        printed: bool,
    },
    #[command(about = messages::SHOW)]
    Show {
        file: PathBuf,
        #[arg(help = messages::CELLS)]
        name: Option<String>,
        #[arg(long, help = messages::FORMULAS)]
        formulas: bool,
    },
    #[command(about = messages::FIND)]
    Find {
        file: PathBuf,
        text: String,
        #[arg(help = messages::NAME)]
        name: Option<String>,
    },
    #[command(about = messages::EDIT, after_help = format!("{}\n{CHANGES}", messages::EACH_CHANGE))]
    Edit {
        file: PathBuf,
        #[arg(help = messages::CHANGES)]
        changes: String,
        #[arg(long, help = messages::BY)]
        by: Option<String>,
    },
    #[command(about = messages::CHECK)]
    Check { file: PathBuf },
    #[command(about = messages::REPAIR)]
    Repair {
        file: PathBuf,
        #[arg(help = messages::REPAIRED)]
        into: Option<PathBuf>,
    },
    #[command(about = messages::ASK)]
    Ask {
        file: PathBuf,
        name: Option<String>,
        #[arg(long, help = messages::ALL)]
        all: bool,
        #[arg(long, help = messages::PART)]
        part: Option<usize>,
    },
    #[command(about = messages::QUERY)]
    Query { file: PathBuf, sql: String },
    #[command(about = messages::IMPORT)]
    Import {
        #[arg(help = messages::FROM)]
        from: PathBuf,
        #[arg(help = messages::INTO)]
        into: Option<PathBuf>,
    },
    #[command(about = messages::EXPORT)]
    Export {
        file: PathBuf,
        #[arg(help = messages::OUT)]
        out: PathBuf,
        #[arg(long, help = messages::WHICH)]
        name: Option<String>,
        #[arg(long, help = messages::REPLACE)]
        replace: bool,
    },
    #[command(about = messages::MERGE, after_help = messages::MERGE_MORE)]
    Merge {
        #[arg(help = messages::MERGE_BASE)]
        base: PathBuf,
        #[arg(help = messages::MERGE_MINE)]
        mine: PathBuf,
        #[arg(help = messages::MERGE_THEIRS)]
        theirs: PathBuf,
        #[arg(long, help = messages::MERGE_OUTPUT)]
        output: Option<PathBuf>,
        #[arg(long, value_name = "ID=mine|theirs", help = messages::MERGE_TAKE)]
        take: Vec<String>,
    },
    #[command(about = messages::PLAIN)]
    Text { file: PathBuf },
    #[command(about = messages::TREE)]
    Tree { file: PathBuf },
    #[command(about = messages::MCP)]
    Mcp,
}

#[derive(Clone, Copy, ValueEnum)]
enum About {
    Documents,
    Sheets,
    Slides,
}

fn main() -> ExitCode {
    match run(Arguments::parse().command) {
        Ok((text, code)) => {
            // A reader that has seen enough closes the pipe.
            _ = io::stdout().write_all(text.as_bytes());
            code
        }
        Err(message) => {
            messages::failed(&message);
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<(String, ExitCode)> {
    let text = match command {
        Command::Guide { about } => tools::guide(match about {
            None => None,
            Some(About::Documents) => Some("documents"),
            Some(About::Sheets) => Some("sheets"),
            Some(About::Slides) => Some("slides"),
        })?,
        Command::New {
            file,
            text,
            sheet,
            slides,
            title,
        } => {
            let text = text.map(|path| read_input(&path)).transpose()?;
            convert::new(
                &file,
                text.unwrap_or_default(),
                title.as_deref(),
                kind(sheet, slides),
            )?
        }
        Command::Read {
            file,
            name,
            from,
            printed,
        } => {
            let read = json!({"name": name, "from": from, "printed": printed});
            parts::call(&file, "read", &read)?
        }
        Command::Show {
            file,
            name,
            formulas,
        } => parts::call(&file, "show", &json!({"name": name, "formulas": formulas}))?,
        Command::Find { file, text, name } => {
            parts::call(&file, "find", &json!({"text": text, "name": name}))?
        }
        Command::Edit { file, changes, by } => {
            let changes = match changes.as_str() {
                "-" => read_input(Path::new("-"))?,
                text if text.trim_start().starts_with(['[', '{']) => changes,
                file => read_input(Path::new(file))?,
            };
            parts::call(&file, "edit", &json!({"changes": changes, "by": by}))?
        }
        Command::Check { file } => {
            let (text, is_wrong) = parts::check(&file)?;
            let code = match is_wrong {
                true => ExitCode::FAILURE,
                false => ExitCode::SUCCESS,
            };
            return Ok((text, code));
        }
        Command::Repair { file, into } => convert::repair(&file, into)?,
        Command::Ask {
            file,
            name,
            all,
            part,
        } => {
            let asked = json!({"name": name, "all": all, "part": part});
            parts::call(&file, "ask", &asked)?
        }
        Command::Query { file, sql } => parts::call(&file, "query", &json!({"sql": sql}))?,
        Command::Import { from, into } => {
            let into = into.unwrap_or_else(|| from.with_extension("folio"));
            convert::import(&from, &into)?
        }
        Command::Export {
            file,
            out,
            name,
            replace,
        } => convert::export(&file, &out, name.as_deref(), replace)?,
        Command::Merge {
            base,
            mine,
            theirs,
            output,
            take,
        } => {
            let files = merge::Files {
                base: &base,
                mine: &mine,
                theirs: &theirs,
                output: output.as_deref(),
            };
            let takes = take.iter().map(|take| merge::take(take)).collect();
            let merged = Result::and_then(takes, |takes| merge::merge(&files, &takes));
            return Ok(match merged {
                Ok(report) => (merge::written(&report), u8::from(report.is_open()).into()),
                Err(message) => {
                    messages::failed(&message);
                    (String::new(), ExitCode::from(2))
                }
            });
        }
        Command::Text { file } => {
            text::write_text(&file, io::stdout().lock()).map_err(|error| error.to_string())?;
            String::new()
        }
        Command::Tree { file } => {
            text::write_tree(&file, io::stdout().lock()).map_err(|error| error.to_string())?;
            String::new()
        }
        Command::Mcp => {
            tools::serve().map_err(|error| error.to_string())?;
            String::new()
        }
    };
    Ok((text, ExitCode::SUCCESS))
}

/// The kind of the one part that a new folio has.
fn kind(is_sheet: bool, is_slides: bool) -> PartKind {
    match (is_sheet, is_slides) {
        (true, _) => PartKind::Sheet,
        (_, true) => PartKind::Slides,
        _ => PartKind::Document,
    }
}

fn read_input(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut text = String::new();
        let read = io::stdin().read_to_string(&mut text);
        return read.map(|_| text).map_err(|error| error.to_string());
    }
    fs::read_to_string(path).map_err(|error| messages::file_failed(path, &error))
}
