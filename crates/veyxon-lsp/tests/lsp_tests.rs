use std::fs;
use std::path::PathBuf;
use std::thread;

use lsp_server::{Connection, Message, Notification, Request, RequestId};
use lsp_types::{
    ClientCapabilities, CompletionParams, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DocumentSymbolParams, GotoDefinitionParams, HoverParams,
    InitializeParams, PartialResultParams, Position, TextDocumentContentChangeEvent,
    TextDocumentIdentifier, TextDocumentItem, TextDocumentPositionParams, Uri,
    VersionedTextDocumentIdentifier, WorkDoneProgressParams,
};
use veyxon_diag::Span;
use veyxon_lsp::position::{lsp_position_to_line_char, path_to_uri, span_to_lsp_range};
use veyxon_lsp::serve_connection;

fn test_uri(name: &str) -> Uri {
    format!("file:///F:/veyxon_lsp_test/{}", name)
        .parse::<Uri>()
        .unwrap()
}

fn recv_msg(client: &Connection) -> Message {
    client
        .receiver
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("timed out waiting for LSP message")
}

fn join_with_timeout(handle: thread::JoinHandle<i32>, secs: u64) -> i32 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while !handle.is_finished() {
        if std::time::Instant::now() >= deadline {
            panic!("LSP server thread did not exit within {}s", secs);
        }
        thread::sleep(std::time::Duration::from_millis(10));
    }
    handle.join().unwrap()
}

fn do_init(client: &Connection) {
    let init_params = InitializeParams {
        capabilities: ClientCapabilities::default(),
        ..Default::default()
    };
    let req = Request::new(
        RequestId::from(1),
        "initialize".to_string(),
        serde_json::to_value(init_params).unwrap(),
    );
    client.sender.send(Message::Request(req)).unwrap();
    let msg = recv_msg(client);
    match msg {
        Message::Response(r) => {
            let res = r.response_result.expect("initialize error");
            assert_eq!(res["serverInfo"]["name"], "veyxon-lsp");
        }
        other => panic!("expected initialize response, got {:?}", other),
    }
    let inited = Notification::new("initialized".to_string(), serde_json::json!({}));
    client.sender.send(Message::Notification(inited)).unwrap();
}

#[test]
fn lsp_utf16_unicode_hindi_and_emoji_positions() {
    let src = "msg = \"नमस्ते 🚀\"\nshow msg";
    // Line 1: `msg = "नमस्ते 🚀"`
    // `m`(0) `s`(1) `g`(2) ` `(3) `=`(4) ` `(5) `"`(6) `न`(7) `म`(8) `स`(9) `्`(10) `त`(11) `े`(12) ` `(13) `🚀`(14, 2 UTF-16 units) `"`(16)
    // Verify `show` on line 2 col 1:
    let r_show = span_to_lsp_range(src, Span::new(2, 1, 4));
    assert_eq!(r_show.start, Position::new(1, 0));
    assert_eq!(r_show.end, Position::new(1, 4));

    // Verify `🚀` at line 1, 1-based char col 15:
    // 14 chars before `🚀` -> UTF-16 start 14, end 16 (surrogate pair = 2 UTF-16 units).
    let r_emoji = span_to_lsp_range(src, Span::new(1, 15, 1));
    assert_eq!(r_emoji.start, Position::new(0, 14));
    assert_eq!(r_emoji.end, Position::new(0, 16));

    // Verify char at line 1, 1-based char col 16 (`"` right after `🚀`):
    // 15 chars before `"`, where `🚀` takes 2 UTF-16 units -> UTF-16 offset 16.
    let r_quote = span_to_lsp_range(src, Span::new(1, 16, 1));
    assert_eq!(r_quote.start, Position::new(0, 16));
    assert_eq!(r_quote.end, Position::new(0, 17));

    // Round-trip UTF-16 position back to 1-based char col
    assert_eq!(
        lsp_position_to_line_char(src, Position::new(0, 16)),
        (1, 16)
    );
    assert_eq!(
        lsp_position_to_line_char(src, Position::new(0, 14)),
        (1, 15)
    );
    // Mid-surrogate UTF-16 offset 15 snaps to start of `🚀` (1-based char col 15)
    assert_eq!(
        lsp_position_to_line_char(src, Position::new(0, 15)),
        (1, 15)
    );
}

#[test]
fn lsp_initialize_diagnostics_completion_hover_definition_symbols_and_shutdown() {
    let (server, client) = Connection::memory();
    let handle = thread::spawn(move || serve_connection(&server).unwrap());

    do_init(&client);
    let uri = test_uri("main.ve");

    let valid_src = r#"use math

function add(a, b)
    return a + b
end

var score = add(10, 20)
show math.sqrt(25.0)
show score
"#;

    // 1. didOpen valid document -> empty diagnostics
    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didOpen".to_string(),
            serde_json::to_value(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: uri.clone(),
                    language_id: "veyxon".to_string(),
                    version: 1,
                    text: valid_src.to_string(),
                },
            })
            .unwrap(),
        )))
        .unwrap();

    match recv_msg(&client) {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            assert_eq!(n.params["diagnostics"].as_array().unwrap().len(), 0);
        }
        other => panic!("expected publishDiagnostics, got {:?}", other),
    }

    // 2. Completion after `math.`
    let dot_src = format!("{}\nshow math.", valid_src);
    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didChange".to_string(),
            serde_json::to_value(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 2,
                },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: dot_src.clone(),
                }],
            })
            .unwrap(),
        )))
        .unwrap();

    // Parse error on incomplete `show math.` publishes diagnostics
    match recv_msg(&client) {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            assert!(!n.params["diagnostics"].as_array().unwrap().is_empty());
        }
        other => panic!("expected publishDiagnostics, got {:?}", other),
    }

    let comp_req = Request::new(
        RequestId::from(2),
        "textDocument/completion".to_string(),
        serde_json::to_value(CompletionParams {
            text_document_position: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                position: Position::new(10, 10),
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
            context: None,
        })
        .unwrap(),
    );
    client.sender.send(Message::Request(comp_req)).unwrap();
    match recv_msg(&client) {
        Message::Response(r) => {
            let arr = r.response_result.unwrap().as_array().unwrap().clone();
            assert!(arr.iter().any(|it| it["label"] == "sqrt"));
            assert!(arr.iter().any(|it| it["label"] == "abs"));
            assert!(!arr.iter().any(|it| it["label"] == "function"));
        }
        other => panic!("expected completion response, got {:?}", other),
    }

    // 3. Stale version (version 1 < 2) must be ignored
    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didChange".to_string(),
            serde_json::to_value(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 1,
                },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: "stale = 1".to_string(),
                }],
            })
            .unwrap(),
        )))
        .unwrap();

    // 4. Introduce semantic error (undefined variable) at version 3 -> diagnostics emitted
    let bad_src = format!("{}\nshow missing_var", valid_src);
    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didChange".to_string(),
            serde_json::to_value(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 3,
                },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: bad_src,
                }],
            })
            .unwrap(),
        )))
        .unwrap();
    match recv_msg(&client) {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            let diags = n.params["diagnostics"].as_array().unwrap();
            assert!(!diags.is_empty());
            assert_eq!(diags[0]["code"], "S001");
        }
        other => panic!("expected S001 diagnostic, got {:?}", other),
    }

    // 5. Fix error at version 4 -> diagnostics cleared
    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didChange".to_string(),
            serde_json::to_value(DidChangeTextDocumentParams {
                text_document: VersionedTextDocumentIdentifier {
                    uri: uri.clone(),
                    version: 4,
                },
                content_changes: vec![TextDocumentContentChangeEvent {
                    range: None,
                    range_length: None,
                    text: valid_src.to_string(),
                }],
            })
            .unwrap(),
        )))
        .unwrap();
    match recv_msg(&client) {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            assert_eq!(n.params["diagnostics"].as_array().unwrap().len(), 0);
        }
        other => panic!("expected cleared diagnostics, got {:?}", other),
    }

    // 6. Hover on `add` (line 6 `var score = add(10, 20)`)
    let hover_req = Request::new(
        RequestId::from(3),
        "textDocument/hover".to_string(),
        serde_json::to_value(HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                position: Position::new(6, 13),
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        })
        .unwrap(),
    );
    client.sender.send(Message::Request(hover_req)).unwrap();
    match recv_msg(&client) {
        Message::Response(r) => {
            let val = r.response_result.unwrap()["contents"]["value"]
                .as_str()
                .unwrap()
                .to_string();
            assert!(
                val.contains("function add(a: i32, b: i32) -> i32"),
                "hover={}",
                val
            );
        }
        other => panic!("expected hover response, got {:?}", other),
    }

    // 7. Go to Definition on `add` -> jumps to line 2 (`function add`)
    let def_req = Request::new(
        RequestId::from(4),
        "textDocument/definition".to_string(),
        serde_json::to_value(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                position: Position::new(6, 13),
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        })
        .unwrap(),
    );
    client.sender.send(Message::Request(def_req)).unwrap();
    match recv_msg(&client) {
        Message::Response(r) => {
            let res = r.response_result.unwrap();
            assert_eq!(res["range"]["start"]["line"], 2);
        }
        other => panic!("expected definition response, got {:?}", other),
    }

    // 8. Document Symbols
    let sym_req = Request::new(
        RequestId::from(5),
        "textDocument/documentSymbol".to_string(),
        serde_json::to_value(DocumentSymbolParams {
            text_document: TextDocumentIdentifier { uri: uri.clone() },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        })
        .unwrap(),
    );
    client.sender.send(Message::Request(sym_req)).unwrap();
    match recv_msg(&client) {
        Message::Response(r) => {
            let syms = r.response_result.unwrap().as_array().unwrap().clone();
            assert!(syms.iter().any(|s| s["name"] == "math"));
            assert!(syms.iter().any(|s| s["name"] == "add"));
            assert!(syms.iter().any(|s| s["name"] == "score"));
        }
        other => panic!("expected documentSymbol response, got {:?}", other),
    }

    // 9. Unsupported method returns MethodNotFound without crashing
    client
        .sender
        .send(Message::Request(Request::new(
            RequestId::from(6),
            "workspace/nonexistent".to_string(),
            serde_json::json!({}),
        )))
        .unwrap();
    match recv_msg(&client) {
        Message::Response(r) => {
            assert!(r.response_result.is_err());
        }
        other => panic!("expected error response, got {:?}", other),
    }

    // 10. didClose clears diagnostics, shutdown + exit returns 0
    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didClose".to_string(),
            serde_json::to_value(DidCloseTextDocumentParams {
                text_document: TextDocumentIdentifier { uri },
            })
            .unwrap(),
        )))
        .unwrap();
    match recv_msg(&client) {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            assert_eq!(n.params["diagnostics"].as_array().unwrap().len(), 0);
        }
        other => panic!("expected cleared diagnostics on close, got {:?}", other),
    }

    client
        .sender
        .send(Message::Request(Request::new(
            RequestId::from(7),
            "shutdown".to_string(),
            serde_json::Value::Null,
        )))
        .unwrap();
    let _ = recv_msg(&client);
    client
        .sender
        .send(Message::Notification(Notification::new(
            "exit".to_string(),
            serde_json::Value::Null,
        )))
        .unwrap();

    assert_eq!(join_with_timeout(handle, 5), 0);
}

#[test]
fn lsp_cross_file_definition_and_exit_without_shutdown() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("veyxon_lsp_cross_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let helper_path = dir.join("helpers.ve");
    let main_path = dir.join("main.ve");
    fs::write(
        &helper_path,
        "function double_it(x)\n    return x * 2\nend\n",
    )
    .unwrap();
    let main_src = "use \"helpers.ve\"\nshow double_it(21)\n";
    fs::write(&main_path, main_src).unwrap();

    let helper_uri = path_to_uri(&helper_path).unwrap();
    let main_uri = path_to_uri(&main_path).unwrap();

    let (server, client) = Connection::memory();
    let handle = thread::spawn(move || serve_connection(&server).unwrap());
    do_init(&client);

    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didOpen".to_string(),
            serde_json::to_value(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: main_uri.clone(),
                    language_id: "veyxon".to_string(),
                    version: 1,
                    text: main_src.to_string(),
                },
            })
            .unwrap(),
        )))
        .unwrap();
    let _ = recv_msg(&client);

    let def_req = Request::new(
        RequestId::from(10),
        "textDocument/definition".to_string(),
        serde_json::to_value(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: main_uri },
                position: Position::new(1, 7),
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        })
        .unwrap(),
    );
    client.sender.send(Message::Request(def_req)).unwrap();
    match recv_msg(&client) {
        Message::Response(r) => {
            let loc = r.response_result.unwrap();
            assert_eq!(loc["uri"].as_str().unwrap(), helper_uri.as_str());
            assert_eq!(loc["range"]["start"]["line"], 0);
        }
        other => panic!("expected cross-file definition, got {:?}", other),
    }

    // Exit without shutdown -> exit code 1 per LSP 3.17
    client
        .sender
        .send(Message::Notification(Notification::new(
            "exit".to_string(),
            serde_json::Value::Null,
        )))
        .unwrap();
    assert_eq!(join_with_timeout(handle, 5), 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lsp_large_document_and_repeated_edits_responsiveness() {
    let (server, client) = Connection::memory();
    let handle = thread::spawn(move || serve_connection(&server).unwrap());
    do_init(&client);

    let uri = test_uri("large.ve");
    let mut base = String::new();
    for i in 0..300 {
        base.push_str(&format!("v_{i} = {i}\n"));
    }
    base.push_str("function sum_pair(a, b)\n    return a + b\nend\nshow sum_pair(v_1, v_2)\n");

    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didOpen".to_string(),
            serde_json::to_value(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: uri.clone(),
                    language_id: "veyxon".to_string(),
                    version: 1,
                    text: base.clone(),
                },
            })
            .unwrap(),
        )))
        .unwrap();
    match recv_msg(&client) {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            assert_eq!(n.params["diagnostics"].as_array().unwrap().len(), 0);
        }
        other => panic!("expected publishDiagnostics, got {:?}", other),
    }

    for v in 2..=21 {
        let updated = format!("{base}show sum_pair(v_{v}, 10)\n");
        client
            .sender
            .send(Message::Notification(Notification::new(
                "textDocument/didChange".to_string(),
                serde_json::to_value(DidChangeTextDocumentParams {
                    text_document: VersionedTextDocumentIdentifier {
                        uri: uri.clone(),
                        version: v,
                    },
                    content_changes: vec![TextDocumentContentChangeEvent {
                        range: None,
                        range_length: None,
                        text: updated,
                    }],
                })
                .unwrap(),
            )))
            .unwrap();
        match recv_msg(&client) {
            Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
                assert_eq!(n.params["diagnostics"].as_array().unwrap().len(), 0);
            }
            other => panic!("expected publishDiagnostics on edit {}, got {:?}", v, other),
        }
    }

    client
        .sender
        .send(Message::Request(Request::new(
            RequestId::from(99),
            "shutdown".to_string(),
            serde_json::Value::Null,
        )))
        .unwrap();
    let _ = recv_msg(&client);
    client
        .sender
        .send(Message::Notification(Notification::new(
            "exit".to_string(),
            serde_json::Value::Null,
        )))
        .unwrap();
    assert_eq!(join_with_timeout(handle, 5), 0);
}

#[test]
fn lsp_and_loader_package_dependency_resolution() {
    let dir = std::env::temp_dir().join(format!(
        "veyxon_lsp_pkg_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let pkg_dir = dir.join("math_utils");
    let app_dir = dir.join("app");
    fs::create_dir_all(pkg_dir.join("src")).unwrap();
    fs::create_dir_all(&app_dir).unwrap();

    fs::write(
        pkg_dir.join("veyxon.toml"),
        "[package]\nname = \"math_utils\"\nversion = \"0.1.0\"\nedition = \"1\"\n",
    )
    .unwrap();
    let lib_vy = pkg_dir.join("src").join("lib.ve");
    fs::write(&lib_vy, "function pkg_double(x)\n    return x * 2\nend\n").unwrap();
    let lib_uri = veyxon_lsp::position::path_to_uri(&lib_vy.canonicalize().unwrap()).unwrap();

    fs::write(
        app_dir.join("veyxon.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"1\"\n\n[dependencies]\nmath_utils = { path = \"../math_utils\" }\n",
    )
    .unwrap();
    let main_vy = app_dir.join("main.ve");
    let main_src = "use math_utils\nshow pkg_double(21)\n";
    fs::write(&main_vy, main_src).unwrap();
    assert!(veyxon_syntax::load_project(&main_vy).is_err()); // no implicit dependency resolution
    let cache = veyxon_pkg::PackageCache::from_env().unwrap();
    veyxon_pkg::install_project(&app_dir, &cache).unwrap();

    // 1. Verify veyxon_syntax::load_project + veyxon_sema::Checker
    let loaded = veyxon_syntax::load_project(&main_vy).unwrap();
    let checker = veyxon_sema::Checker::new(&loaded.entry_file);
    let sema = checker.check_for_lsp(&loaded.program);
    assert!(sema.diagnostics.is_empty(), "{:?}", sema.diagnostics);

    // 2. Verify LSP diagnostics + Go to Definition into installed package
    let main_uri = veyxon_lsp::position::path_to_uri(&main_vy.canonicalize().unwrap()).unwrap();

    let (server, client) = Connection::memory();
    let handle = thread::spawn(move || serve_connection(&server).unwrap());
    do_init(&client);

    client
        .sender
        .send(Message::Notification(Notification::new(
            "textDocument/didOpen".to_string(),
            serde_json::to_value(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: main_uri.clone(),
                    language_id: "veyxon".to_string(),
                    version: 1,
                    text: main_src.to_string(),
                },
            })
            .unwrap(),
        )))
        .unwrap();
    match recv_msg(&client) {
        Message::Notification(n) if n.method == "textDocument/publishDiagnostics" => {
            assert_eq!(n.params["diagnostics"].as_array().unwrap().len(), 0);
        }
        other => panic!("expected publishDiagnostics, got {:?}", other),
    }

    let def_req = Request::new(
        RequestId::from(11),
        "textDocument/definition".to_string(),
        serde_json::to_value(GotoDefinitionParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: main_uri },
                position: Position::new(1, 7),
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        })
        .unwrap(),
    );
    client.sender.send(Message::Request(def_req)).unwrap();
    match recv_msg(&client) {
        Message::Response(r) => {
            let loc = r.response_result.unwrap();
            assert_eq!(
                loc["uri"].as_str().unwrap().to_lowercase(),
                lib_uri.as_str().to_lowercase()
            );
            assert_eq!(loc["range"]["start"]["line"], 0);
        }
        other => panic!("expected package definition location, got {:?}", other),
    }

    client
        .sender
        .send(Message::Request(Request::new(
            RequestId::from(12),
            "shutdown".to_string(),
            serde_json::Value::Null,
        )))
        .unwrap();
    let _ = recv_msg(&client);
    client
        .sender
        .send(Message::Notification(Notification::new(
            "exit".to_string(),
            serde_json::Value::Null,
        )))
        .unwrap();
    assert_eq!(join_with_timeout(handle, 5), 0);

    let _ = fs::remove_dir_all(&dir);
}
