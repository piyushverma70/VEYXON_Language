pub mod analysis;
pub mod handlers;
pub mod position;

use std::collections::HashMap;
use std::error::Error;

use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    Completion, DocumentSymbolRequest, GotoDefinition, HoverRequest, Request as _, Shutdown,
};
use lsp_types::{
    CompletionOptions, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, HoverProviderCapability, InitializeParams, OneOf,
    PublishDiagnosticsParams, ServerCapabilities, TextDocumentSyncCapability, TextDocumentSyncKind,
    Uri,
};

use crate::analysis::{analyze_document, DocumentState};
use crate::handlers::{
    handle_completion, handle_definition, handle_document_symbol, handle_hover, to_lsp_diagnostics,
};

/// Start the VEYXON Language Server over stdio (`stdin`/`stdout`, logs on `stderr`).
/// Returns `Ok(0)` after a clean `shutdown` -> `exit`, or `Ok(1)` if `exit` arrived without `shutdown`.
pub fn run_stdio_server() -> Result<i32, Box<dyn Error>> {
    let (connection, io_threads) = Connection::stdio();
    let code = serve_connection(&connection)?;
    // Drop `connection` so the writer channel closes, flush stdout, and detach `io_threads`
    // because `IoThreads::join()` blocks on `reader.join()` if the parent keeps stdin open on Windows.
    drop(connection);
    let _ = std::io::Write::flush(&mut std::io::stdout());
    drop(io_threads);
    Ok(code)
}

pub fn server_capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".to_string()]),
            ..Default::default()
        }),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        ..Default::default()
    }
}

/// Serve a single LSP `Connection` (used by `run_stdio_server` and in-process protocol tests).
pub fn serve_connection(connection: &Connection) -> Result<i32, Box<dyn Error>> {
    let (init_id, init_params) = connection.initialize_start()?;
    let _init: InitializeParams = serde_json::from_value(init_params)?;
    let init_result = serde_json::json!({
        "capabilities": server_capabilities(),
        "serverInfo": {
            "name": "veyxon-lsp",
            "version": env!("CARGO_PKG_VERSION"),
        }
    });
    connection.initialize_finish(init_id, init_result)?;

    let mut docs: HashMap<Uri, DocumentState> = HashMap::new();

    for msg in &connection.receiver {
        match msg {
            Message::Request(req) => {
                if connection.handle_shutdown(&req)? {
                    return Ok(0);
                }
                handle_request(connection, req, &docs);
            }
            Message::Notification(not) => {
                if not.method == "exit" {
                    return Ok(1);
                }
                handle_notification(connection, not, &mut docs);
            }
            Message::Response(_) => {}
        }
    }

    Ok(1)
}

fn handle_notification(
    connection: &Connection,
    not: Notification,
    docs: &mut HashMap<Uri, DocumentState>,
) {
    match not.method.as_str() {
        DidOpenTextDocument::METHOD => {
            if let Ok(params) = serde_json::from_value::<DidOpenTextDocumentParams>(not.params) {
                let uri = params.text_document.uri;
                let version = params.text_document.version;
                let text = params.text_document.text;
                let analysis = analyze_document(&uri, &text, docs);
                publish_doc_diagnostics(connection, &uri, version, &text, &analysis);
                docs.insert(
                    uri,
                    DocumentState {
                        version,
                        text,
                        analysis,
                    },
                );
            }
        }
        DidChangeTextDocument::METHOD => {
            if let Ok(params) = serde_json::from_value::<DidChangeTextDocumentParams>(not.params) {
                let uri = params.text_document.uri;
                let version = params.text_document.version;
                if let Some(existing) = docs.get(&uri) {
                    if version < existing.version {
                        // Ignore stale out-of-order document versions.
                        return;
                    }
                }
                if let Some(change) = params.content_changes.into_iter().last() {
                    let unchanged = docs
                        .get(&uri)
                        .map(|d| d.text == change.text && d.version == version)
                        .unwrap_or(false);
                    if unchanged {
                        return;
                    }
                    let analysis = analyze_document(&uri, &change.text, docs);
                    publish_doc_diagnostics(connection, &uri, version, &change.text, &analysis);
                    docs.insert(
                        uri,
                        DocumentState {
                            version,
                            text: change.text,
                            analysis,
                        },
                    );
                }
            }
        }
        DidCloseTextDocument::METHOD => {
            if let Ok(params) = serde_json::from_value::<DidCloseTextDocumentParams>(not.params) {
                let uri = params.text_document.uri;
                docs.remove(&uri);
                let clear = PublishDiagnosticsParams {
                    uri,
                    diagnostics: Vec::new(),
                    version: None,
                };
                if let Ok(val) = serde_json::to_value(clear) {
                    let _ = connection
                        .sender
                        .send(Message::Notification(Notification::new(
                            PublishDiagnostics::METHOD.to_string(),
                            val,
                        )));
                }
            }
        }
        _ => {}
    }
}

fn publish_doc_diagnostics(
    connection: &Connection,
    uri: &Uri,
    version: i32,
    text: &str,
    analysis: &crate::analysis::DocumentAnalysis,
) {
    let lsp_diags = to_lsp_diagnostics(text, &analysis.diagnostics);
    let params = PublishDiagnosticsParams {
        uri: uri.clone(),
        diagnostics: lsp_diags,
        version: Some(version),
    };
    if let Ok(val) = serde_json::to_value(params) {
        let _ = connection
            .sender
            .send(Message::Notification(Notification::new(
                PublishDiagnostics::METHOD.to_string(),
                val,
            )));
    }
}

fn handle_request(connection: &Connection, req: Request, docs: &HashMap<Uri, DocumentState>) {
    let id = req.id.clone();
    let resp = match req.method.as_str() {
        Completion::METHOD => {
            match serde_json::from_value::<lsp_types::CompletionParams>(req.params) {
                Ok(p) => {
                    let uri = &p.text_document_position.text_document.uri;
                    let pos = p.text_document_position.position;
                    let result = docs
                        .get(uri)
                        .map(|d| handle_completion(&d.text, pos, &d.analysis));
                    ok_or_null(id, result)
                }
                Err(e) => invalid_params(id, e),
            }
        }
        HoverRequest::METHOD => {
            match serde_json::from_value::<lsp_types::HoverParams>(req.params) {
                Ok(p) => {
                    let uri = &p.text_document_position_params.text_document.uri;
                    let pos = p.text_document_position_params.position;
                    let result = docs
                        .get(uri)
                        .and_then(|d| handle_hover(&d.text, pos, &d.analysis));
                    ok_or_null(id, result)
                }
                Err(e) => invalid_params(id, e),
            }
        }
        GotoDefinition::METHOD => {
            match serde_json::from_value::<lsp_types::GotoDefinitionParams>(req.params) {
                Ok(p) => {
                    let uri = &p.text_document_position_params.text_document.uri;
                    let pos = p.text_document_position_params.position;
                    let result = docs
                        .get(uri)
                        .and_then(|d| handle_definition(uri, &d.text, pos, &d.analysis, docs));
                    ok_or_null(id, result)
                }
                Err(e) => invalid_params(id, e),
            }
        }
        DocumentSymbolRequest::METHOD => {
            match serde_json::from_value::<lsp_types::DocumentSymbolParams>(req.params) {
                Ok(p) => {
                    let uri = &p.text_document.uri;
                    let result = docs
                        .get(uri)
                        .map(|d| handle_document_symbol(uri, &d.text, &d.analysis));
                    ok_or_null(id, result)
                }
                Err(e) => invalid_params(id, e),
            }
        }
        Shutdown::METHOD => Response::new_ok(id, serde_json::Value::Null),
        other => Response::new_err(
            id,
            lsp_server::ErrorCode::MethodNotFound as i32,
            format!("Method '{}' is not supported by veyxon-lsp.", other),
        ),
    };
    let _ = connection.sender.send(Message::Response(resp));
}

fn ok_or_null<T: serde::Serialize>(id: RequestId, val: Option<T>) -> Response {
    match val {
        Some(v) => match serde_json::to_value(v) {
            Ok(json) => Response::new_ok(id, json),
            Err(e) => Response::new_err(
                id,
                lsp_server::ErrorCode::InternalError as i32,
                e.to_string(),
            ),
        },
        None => Response::new_ok(id, serde_json::Value::Null),
    }
}

fn invalid_params(id: RequestId, err: serde_json::Error) -> Response {
    Response::new_err(
        id,
        lsp_server::ErrorCode::InvalidParams as i32,
        format!("Invalid parameters: {}", err),
    )
}
