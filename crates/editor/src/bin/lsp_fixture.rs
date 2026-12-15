// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Deterministic stdio LSP fixture used by the Editor process tests.
//! This is intentionally tiny and has no shell or installed-tool dependency.

use std::io::{self, Read, Write};
use std::time::Duration;

use serde_json::{json, Value};

fn main() -> io::Result<()> {
    let arguments = std::env::args().collect::<Vec<_>>();
    let minimal = arguments.iter().any(|argument| argument == "minimal");
    let pull_diagnostics = arguments
        .iter()
        .any(|argument| argument == "pull-diagnostics");
    let no_range_formatting = arguments
        .iter()
        .any(|argument| argument == "no-range-formatting");
    let no_organize_imports = arguments
        .iter()
        .any(|argument| argument == "no-organize-imports");
    let slow = arguments.iter().any(|argument| argument == "slow");
    let malformed = arguments.iter().any(|argument| argument == "malformed");
    let refresh_diagnostics = arguments
        .iter()
        .any(|argument| argument == "refresh-diagnostics");
    let mut refreshed = false;
    let crash_after_open = arguments
        .iter()
        .any(|argument| argument == "crash-after-open");
    let stdin = io::stdin();
    let mut stdin = stdin.lock();
    while let Some(body) = read_frame(&mut stdin)? {
        let message: Value = match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match method {
            "initialize" => write_message(&json!({
                "jsonrpc": "2.0",
                "id": message.get("id").cloned().unwrap_or(Value::Null),
                "result": { "capabilities": {
                    "completionProvider": if !minimal { json!({}) } else { Value::Null },
                    "signatureHelpProvider": if !minimal { json!({}) } else { Value::Null },
                    "hoverProvider": !minimal,
                    "definitionProvider": !minimal,
                    "declarationProvider": !minimal,
                    "implementationProvider": !minimal,
                    "referencesProvider": !minimal,
                    "callHierarchyProvider": !minimal,
                    "codeLensProvider": if !minimal { json!({ "resolveProvider": true }) } else { Value::Null },
                    "executeCommandProvider": if !minimal { json!({ "commands": ["fixture.run"] }) } else { Value::Null },
                    "documentLinkProvider": if !minimal { json!({ "resolveProvider": true }) } else { Value::Null },
                    "renameProvider": !minimal,
                    "codeActionProvider": if !minimal && !no_organize_imports { json!(true) } else if !minimal { json!({ "codeActionKinds": ["quickfix"] }) } else { Value::Null },
                    "semanticTokensProvider": if !minimal { json!({ "legend": { "tokenTypes": ["function"] }, "full": true }) } else { Value::Null },
                    "documentSymbolProvider": !minimal,
                    "foldingRangeProvider": !minimal,
                    "documentFormattingProvider": !minimal,
                    "documentRangeFormattingProvider": !minimal && !no_range_formatting,
                    "diagnosticProvider": if pull_diagnostics {
                        json!({ "identifier": "fixture", "interFileDependencies": false, "workspaceDiagnostics": false })
                    } else {
                        Value::Null
                    },
                }},
            }))?,
            "textDocument/didOpen" | "textDocument/didChange" => {
                if malformed {
                    write_raw(b"Content-Length: 4\r\n\r\nnope")?;
                }
                let document = message
                    .get("params")
                    .and_then(|params| params.get("textDocument"));
                let uri = document
                    .and_then(|document| document.get("uri"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let version = document
                    .and_then(|document| document.get("version"))
                    .cloned()
                    .unwrap_or(json!(1));
                write_message(&json!({
                    "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                    "params": { "uri": uri, "version": version, "diagnostics": [{
                        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
                        "severity": 2, "message": "fixture diagnostic", "source": "fixture"
                    }] }
                }))?;
                if crash_after_open {
                    return Ok(());
                }
            }
            "shutdown" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": null }),
            )?,
            "exit" => return Ok(()),
            "textDocument/completion" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "isIncomplete": false, "items": [{ "label": "fixture", "kind": 3 }] } }),
            )?,
            "textDocument/diagnostic" if refresh_diagnostics && !refreshed => {
                refreshed = true;
                write_message(&json!({
                    "jsonrpc": "2.0",
                    "id": message.get("id"),
                    "result": { "kind": "full", "items": [] },
                }))?;
                write_message(&json!({
                    "jsonrpc": "2.0", "id": 9000,
                    "method": "workspace/diagnostic/refresh",
                }))?;
            }
            "textDocument/diagnostic" => {
                let previous_result_id = message
                    .get("params")
                    .and_then(|params| params.get("previousResultId"))
                    .and_then(Value::as_str);
                let result = if previous_result_id == Some("fixture-diagnostics-v1") {
                    json!({ "kind": "unchanged", "resultId": "fixture-diagnostics-v1" })
                } else {
                    json!({
                        "kind": "full",
                        "resultId": "fixture-diagnostics-v1",
                        "items": [{
                            "range": { "start": { "line": 0, "character": 1 }, "end": { "line": 0, "character": 2 } },
                            "severity": 1,
                            "message": "pull fixture diagnostic",
                            "source": "fixture-pull"
                        }]
                    })
                };
                write_message(&json!({
                    "jsonrpc": "2.0",
                    "id": message.get("id"),
                    "result": result
                }))?;
            }
            "textDocument/definition"
            | "textDocument/declaration"
            | "textDocument/implementation"
            | "textDocument/typeDefinition"
            | "textDocument/references" => write_message(&json!({
                "jsonrpc": "2.0",
                "id": message.get("id"),
                "result": [{
                    "uri": "file:///fixture-target.rs",
                    "range": { "start": { "line": 2, "character": 3 }, "end": { "line": 2, "character": 8 } }
                }]
            }))?,
            "textDocument/signatureHelp" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "signatures": [{ "label": "fixture()", "documentation": { "kind": "markdown", "value": "fixture docs" } }] } }),
            )?,
            "textDocument/hover" => {
                if slow {
                    std::thread::sleep(Duration::from_millis(250));
                }
                write_message(
                    &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "contents": { "kind": "markdown", "value": "fixture hover" } } }),
                )?;
            }
            "textDocument/prepareCallHierarchy" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "name": "root", "kind": 12, "uri": "file:///fixture", "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 8 } }, "selectionRange": { "start": { "line": 0, "character": 3 }, "end": { "line": 0, "character": 7 } }, "data": { "symbol": "root" } }] }),
            )?,
            "callHierarchy/incomingCalls" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "from": { "name": "caller", "kind": 12, "uri": "file:///caller.rs", "range": { "start": { "line": 2, "character": 0 }, "end": { "line": 2, "character": 12 } }, "selectionRange": { "start": { "line": 2, "character": 3 }, "end": { "line": 2, "character": 9 } } }, "fromRanges": [{ "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 8 } }] }] }),
            )?,
            "callHierarchy/outgoingCalls" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "to": { "name": "callee", "kind": 12, "uri": "file:///callee.rs", "range": { "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 12 } }, "selectionRange": { "start": { "line": 5, "character": 3 }, "end": { "line": 5, "character": 9 } } }, "fromRanges": [{ "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 9 } }] }] }),
            )?,
            "textDocument/codeLens" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 10 } }, "data": { "lens": "run" } }] }),
            )?,
            "codeLens/resolve" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 10 } }, "command": { "title": "Run tests", "command": "fixture.run", "arguments": [{ "target": "main" }] }, "data": { "lens": "run" } } }),
            )?,
            "workspace/executeCommand" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "completed": true } }),
            )?,
            "textDocument/documentLink" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } }, "data": { "link": "fixture" } }] }),
            )?,
            "documentLink/resolve" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } }, "target": "file:///fixture-target.rs", "tooltip": "Open fixture target", "data": { "link": "fixture" } } }),
            )?,
            "textDocument/rename" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "changes": { "file:///fixture": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "newText": "renamed" }] } } }),
            )?,
            "textDocument/codeAction" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "title": "fixture action", "kind": "quickfix", "edit": { "changes": { "file:///fixture": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "newText": "organized" }] } } }] }),
            )?,
            "textDocument/semanticTokens/full" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": { "data": [0, 0, 1, 0, 0] } }),
            )?,
            "textDocument/documentSymbol" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "name": "fixture", "kind": 12, "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "selectionRange": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } } }] }),
            )?,
            "textDocument/foldingRange" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "startLine": 0, "endLine": 1, "kind": "region" }] }),
            )?,
            "textDocument/formatting" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "newText": "f" }] }),
            )?,
            "textDocument/rangeFormatting" => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } }, "newText": "range" }] }),
            )?,
            _ if message.get("id").is_some() => write_message(
                &json!({ "jsonrpc": "2.0", "id": message.get("id"), "error": { "code": -32601, "message": "unsupported" } }),
            )?,
            _ => {}
        }
    }
    Ok(())
}

fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut header = Vec::new();
    let mut byte = [0_u8; 1];
    loop {
        if input.read(&mut byte)? == 0 {
            return Ok(None);
        }
        header.push(byte[0]);
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let length = header
        .split(|byte| *byte == b'\n')
        .find_map(|line| {
            let colon = line.iter().position(|byte| *byte == b':')?;
            if line[..colon].eq_ignore_ascii_case(b"content-length") {
                std::str::from_utf8(&line[colon + 1..])
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            } else {
                None
            }
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut body = vec![0_u8; length];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

fn write_message(message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(io::Error::other)?;
    write_raw_body(&body)
}

fn write_raw(body: &[u8]) -> io::Result<()> {
    write_raw_body(body)
}

fn write_raw_body(body: &[u8]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    write!(stdout, "Content-Length: {}\r\n\r\n", body.len())?;
    stdout.write_all(body)?;
    stdout.flush()
}
