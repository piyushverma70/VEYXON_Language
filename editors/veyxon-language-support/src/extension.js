"use strict";
const cp = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const vscode = require("vscode");

function stripQuotes(p) {
  const s = (p || "").trim();
  if ((s.startsWith('"') && s.endsWith('"')) || (s.startsWith("'") && s.endsWith("'"))) {
    return s.slice(1, -1).trim();
  }
  return s;
}

function findInPath(exeName) {
  const raw = process.env.PATH || process.env.Path || "";
  for (const dir of raw.split(path.delimiter)) {
    if (!dir) continue;
    const candidate = path.join(dir, exeName);
    try {
      if (fs.statSync(candidate).isFile()) {
        return candidate;
      }
    } catch (_) {}
  }
  return null;
}

function resolveServerCommand(configuredRaw, legacyConfiguredRaw) {
  const configured = stripQuotes(configuredRaw);
  if (configured.length > 0) {
    return { command: configured, source: "veyxon.serverPath", exists: fs.existsSync(configured) || !path.isAbsolute(configured) };
  }
  const legacyConfigured = stripQuotes(legacyConfiguredRaw);
  if (legacyConfigured.length > 0) {
    return { command: legacyConfigured, source: "vyron.serverPath (deprecated)", exists: fs.existsSync(legacyConfigured) || !path.isAbsolute(legacyConfigured) };
  }
  const exeName = process.platform === "win32" ? "veyxon.exe" : "veyxon";
  const onPath = findInPath(exeName);
  if (onPath) {
    return { command: onPath, source: "PATH", exists: true };
  }
  const legacyExeName = process.platform === "win32" ? "vyron.exe" : "vyron";
  const legacyOnPath = findInPath(legacyExeName);
  if (legacyOnPath) {
    return { command: legacyOnPath, source: "PATH (deprecated vyron)", exists: true };
  }
  const standardCandidates =
    process.platform === "win32"
      ? [
          process.env.LOCALAPPDATA
            ? path.join(process.env.LOCALAPPDATA, "Programs", "VEYXON", "bin", "veyxon.exe")
            : null,
          process.env.ProgramFiles
            ? path.join(process.env.ProgramFiles, "VEYXON", "bin", "veyxon.exe")
            : null,
          process.env.LOCALAPPDATA
            ? path.join(process.env.LOCALAPPDATA, "Programs", "VYRON", "bin", "vyron.exe")
            : null,
        ]
      : [
          path.join(os.homedir(), ".local", "veyxon", "bin", "veyxon"),
          "/usr/local/bin/veyxon",
          "/usr/bin/veyxon",
          path.join(os.homedir(), ".local", "vyron", "bin", "vyron"),
        ];
  for (const cand of standardCandidates) {
    if (cand && fs.existsSync(cand)) {
      return { command: cand, source: "standard-install", exists: true };
    }
  }
  return { command: "veyxon", source: "PATH", exists: false };
}

class VeyxonLspClient {
  constructor(serverCommand, outputChannel, diagnosticCollection) {
    this.serverCommand = serverCommand;
    this.outputChannel = outputChannel;
    this.diagnosticCollection = diagnosticCollection;
    this.nextId = 1;
    this.pending = new Map();
    this.buffer = Buffer.alloc(0);
    this.proc = null;
    this.started = false;
  }

  async start() {
    this.outputChannel.appendLine(`[veyxon-lsp] Starting: ${this.serverCommand} lsp`);
    this.proc = cp.spawn(this.serverCommand, ["lsp"], {
      stdio: ["pipe", "pipe", "pipe"],
      shell: false,
    });

    this.proc.on("error", (err) => {
      const msg = `Failed to start VEYXON Language Server ('${this.serverCommand} lsp'): ${err.message}`;
      this.outputChannel.appendLine(`[veyxon-lsp] ${msg}`);
      vscode.window
        .showErrorMessage(
          `${msg}. Install VEYXON 1.0 or configure 'veyxon.serverPath' in settings.`,
          "Open Settings"
        )
        .then((choice) => {
          if (choice === "Open Settings") {
            vscode.commands.executeCommand("workbench.action.openSettings", "veyxon.serverPath");
          }
        });
      this.rejectAll(new Error(msg));
    });

    this.proc.stderr.on("data", (chunk) => {
      this.outputChannel.append(chunk.toString("utf8"));
    });

    this.proc.stdout.on("data", (chunk) => {
      this.buffer = Buffer.concat([this.buffer, chunk]);
      this.drainBuffer();
    });

    this.proc.on("exit", (code) => {
      this.outputChannel.appendLine(`[veyxon-lsp] Server exited with code ${code}`);
      this.rejectAll(new Error(`veyxon lsp exited with code ${code}`));
    });

    const rootUri =
      vscode.workspace.workspaceFolders && vscode.workspace.workspaceFolders[0]
        ? vscode.workspace.workspaceFolders[0].uri.toString()
        : null;

    await this.sendRequest("initialize", {
      processId: process.pid,
      rootUri,
      capabilities: {
        textDocument: {
          publishDiagnostics: {},
          completion: {},
          hover: {},
          definition: {},
          documentSymbol: {},
        },
      },
    });
    this.sendNotification("initialized", {});
    this.started = true;
    this.outputChannel.appendLine("[veyxon-lsp] Initialized.");
  }

  rejectAll(err) {
    for (const entry of this.pending.values()) {
      entry.reject(err);
    }
    this.pending.clear();
  }

  drainBuffer() {
    while (true) {
      const sep = this.buffer.indexOf("\r\n\r\n");
      if (sep < 0) break;
      const header = this.buffer.subarray(0, sep).toString("ascii");
      const m = /Content-Length:\s*(\d+)/i.exec(header);
      if (!m) {
        this.buffer = this.buffer.subarray(sep + 4);
        continue;
      }
      const len = Number(m[1]);
      const msgEnd = sep + 4 + len;
      if (this.buffer.length < msgEnd) break;
      const body = this.buffer.subarray(sep + 4, msgEnd).toString("utf8");
      this.buffer = this.buffer.subarray(msgEnd);
      try {
        const msg = JSON.parse(body);
        this.handleMessage(msg);
      } catch (e) {
        this.outputChannel.appendLine(`[veyxon-lsp] Invalid JSON from server: ${e.message}`);
      }
    }
  }

  handleMessage(msg) {
    if (Object.prototype.hasOwnProperty.call(msg, "id") && this.pending.has(msg.id)) {
      const { resolve, reject } = this.pending.get(msg.id);
      this.pending.delete(msg.id);
      if (msg.error) reject(new Error(msg.error.message || "LSP error"));
      else resolve(msg.result);
    } else if (msg.method === "textDocument/publishDiagnostics" && msg.params) {
      const uri = vscode.Uri.parse(msg.params.uri);
      const diags = (msg.params.diagnostics || []).map((d) => {
        const range = new vscode.Range(
          d.range.start.line,
          d.range.start.character,
          d.range.end.line,
          d.range.end.character
        );
        const sev =
          d.severity === 2 ? vscode.DiagnosticSeverity.Warning : vscode.DiagnosticSeverity.Error;
        const vd = new vscode.Diagnostic(range, d.message, sev);
        vd.code = d.code;
        vd.source = "veyxon";
        return vd;
      });
      this.diagnosticCollection.set(uri, diags);
    }
  }

  writeRaw(obj) {
    if (!this.proc || !this.proc.stdin.writable) return;
    const json = JSON.stringify(obj);
    const bytes = Buffer.byteLength(json, "utf8");
    this.proc.stdin.write(`Content-Length: ${bytes}\r\n\r\n${json}`);
  }

  sendRequest(method, params) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.writeRaw({ jsonrpc: "2.0", id, method, params });
    });
  }

  sendNotification(method, params) {
    this.writeRaw({ jsonrpc: "2.0", method, params });
  }

  async stop() {
    if (!this.proc) return;
    try {
      await this.sendRequest("shutdown", null);
      this.sendNotification("exit", null);
    } catch (_) {
      this.proc.kill();
    }
  }
}

let activeClient = null;

async function activate(context) {
  const outputChannel = vscode.window.createOutputChannel("VEYXON Language Server");
  const diagnostics = vscode.languages.createDiagnosticCollection("veyxon");
  context.subscriptions.push(outputChannel, diagnostics);

  const cfg = vscode.workspace.getConfiguration("veyxon");
  const legacyCfg = vscode.workspace.getConfiguration("vyron");
  const resolved = resolveServerCommand(cfg.get("serverPath"), legacyCfg.get("serverPath"));
  outputChannel.appendLine(
    `[veyxon-lsp] Resolved CLI '${resolved.command}' via ${resolved.source} (found=${resolved.exists})`
  );
  if (!resolved.exists) {
    outputChannel.appendLine(
      "[veyxon-lsp] VEYXON CLI was not found on PATH or in standard install locations; syntax highlighting remains active."
    );
  }

  const client = new VeyxonLspClient(resolved.command, outputChannel, diagnostics);
  activeClient = client;

  try {
    await client.start();
  } catch (_) {
    return;
  }

  const syncOpen = (doc) => {
    if (doc.languageId !== "veyxon") return;
    client.sendNotification("textDocument/didOpen", {
      textDocument: {
        uri: doc.uri.toString(),
        languageId: "veyxon",
        version: doc.version,
        text: doc.getText(),
      },
    });
  };

  for (const doc of vscode.workspace.textDocuments) {
    syncOpen(doc);
  }

  context.subscriptions.push(
    vscode.workspace.onDidOpenTextDocument(syncOpen),
    vscode.workspace.onDidChangeTextDocument((ev) => {
      if (ev.document.languageId !== "veyxon") return;
      client.sendNotification("textDocument/didChange", {
        textDocument: { uri: ev.document.uri.toString(), version: ev.document.version },
        contentChanges: [{ text: ev.document.getText() }],
      });
    }),
    vscode.workspace.onDidCloseTextDocument((doc) => {
      if (doc.languageId !== "veyxon") return;
      client.sendNotification("textDocument/didClose", {
        textDocument: { uri: doc.uri.toString() },
      });
    }),
    vscode.languages.registerCompletionItemProvider(
      "veyxon",
      {
        async provideCompletionItems(doc, pos) {
          const res = await client.sendRequest("textDocument/completion", {
            textDocument: { uri: doc.uri.toString() },
            position: { line: pos.line, character: pos.character },
          });
          if (!Array.isArray(res)) return [];
          return res.map((it) => {
            const ci = new vscode.CompletionItem(
              it.label,
              mapCompletionKind(it.kind)
            );
            if (it.detail) ci.detail = it.detail;
            return ci;
          });
        },
      },
      "."
    ),
    vscode.languages.registerHoverProvider("veyxon", {
      async provideHover(doc, pos) {
        const res = await client.sendRequest("textDocument/hover", {
          textDocument: { uri: doc.uri.toString() },
          position: { line: pos.line, character: pos.character },
        });
        if (!res || !res.contents) return null;
        return new vscode.Hover(new vscode.MarkdownString(res.contents.value));
      },
    }),
    vscode.languages.registerDefinitionProvider("veyxon", {
      async provideDefinition(doc, pos) {
        const res = await client.sendRequest("textDocument/definition", {
          textDocument: { uri: doc.uri.toString() },
          position: { line: pos.line, character: pos.character },
        });
        if (!res) return null;
        return new vscode.Location(
          vscode.Uri.parse(res.uri),
          new vscode.Range(
            res.range.start.line,
            res.range.start.character,
            res.range.end.line,
            res.range.end.character
          )
        );
      },
    }),
    vscode.languages.registerDocumentSymbolProvider("veyxon", {
      async provideDocumentSymbols(doc) {
        const res = await client.sendRequest("textDocument/documentSymbol", {
          textDocument: { uri: doc.uri.toString() },
        });
        if (!Array.isArray(res)) return [];
        return res.map(
          (s) =>
            new vscode.DocumentSymbol(
              s.name,
              s.detail || "",
              mapSymbolKind(s.kind),
              new vscode.Range(
                s.range.start.line,
                s.range.start.character,
                s.range.end.line,
                s.range.end.character
              ),
              new vscode.Range(
                s.selectionRange.start.line,
                s.selectionRange.start.character,
                s.selectionRange.end.line,
                s.selectionRange.end.character
              )
            )
        );
      },
    })
  );
}

function mapCompletionKind(lspKind) {
  switch (lspKind) {
    case 3:
      return vscode.CompletionItemKind.Function;
    case 6:
      return vscode.CompletionItemKind.Variable;
    case 9:
      return vscode.CompletionItemKind.Module;
    case 14:
      return vscode.CompletionItemKind.Keyword;
    case 25:
      return vscode.CompletionItemKind.TypeParameter;
    default:
      return vscode.CompletionItemKind.Text;
  }
}

function mapSymbolKind(lspKind) {
  switch (lspKind) {
    case 2:
      return vscode.SymbolKind.Module;
    case 12:
      return vscode.SymbolKind.Function;
    case 13:
      return vscode.SymbolKind.Variable;
    default:
      return vscode.SymbolKind.Variable;
  }
}

async function deactivate() {
  if (activeClient) {
    await activeClient.stop();
    activeClient = null;
  }
}

module.exports = { activate, deactivate, resolveServerCommand };
