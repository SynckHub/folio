//! The tools over the Model Context Protocol: one JSON-RPC message a line, on
//! standard input and output.

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

use crate::{GUIDE, tools};

/// Serves the tools for sheets until the input ends. `call` runs one. With
/// `files`, each request names the file that it is about.
pub fn serve(
    input: impl BufRead,
    output: impl Write,
    files: bool,
    call: impl FnMut(&str, &Value) -> Result<String, String>,
) -> io::Result<()> {
    serve_tools(input, output, &tools::definitions(files), GUIDE, call)
}

/// The same with any tools, and what their client reads first about them.
pub fn serve_tools(
    input: impl BufRead,
    mut output: impl Write,
    tools: &[Value],
    guide: &str,
    mut call: impl FnMut(&str, &Value) -> Result<String, String>,
) -> io::Result<()> {
    // The client says at the start who it is.
    let mut by = None;
    for line in input.lines() {
        let Ok(message) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        // A notification gets no answer.
        let Some(id) = message.get("id").filter(|id| !id.is_null()) else {
            continue;
        };
        let reply = match answer(&message, tools, guide, &mut by, &mut call) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, text)) => {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}})
            }
        };
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
    Ok(())
}

fn answer(
    message: &Value,
    tools: &[Value],
    guide: &str,
    by: &mut Option<String>,
    call: &mut impl FnMut(&str, &Value) -> Result<String, String>,
) -> Result<Value, (i32, String)> {
    let params = &message["params"];
    match message["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let client = &params["clientInfo"];
            let name = client["title"].as_str().or(client["name"].as_str());
            *by = name.map(str::to_string);
            Ok(json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "folio", "version": env!("CARGO_PKG_VERSION")},
                "instructions": guide,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools})),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            if !tools.iter().any(|tool| tool["name"] == name) {
                return Err((-32602, "Unknown tool".into()));
            }
            let mut arguments = params["arguments"].clone();
            if let (Some(by), Some(given)) = (&by, arguments.as_object_mut())
                && name == "edit"
            {
                given.insert("by".into(), by.as_str().into());
            }
            let (text, failed) = match call(name, &arguments) {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": failed}))
        }
        _ => Err((-32601, "Method not found".into())),
    }
}
