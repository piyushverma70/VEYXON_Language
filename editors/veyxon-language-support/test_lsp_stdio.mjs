// End-to-end stdio protocol & extension asset verification for veyxon-language-support.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const extDir = import.meta.dirname;
const repoRoot = path.resolve(extDir, "..", "..");
const veyxonExe = process.env.VEYXON_EXE || process.env.VYRON_EXE
  ? (process.env.VEYXON_EXE || process.env.VYRON_EXE)
  : path.join(repoRoot, "target", "release", process.platform === "win32" ? "veyxon.exe" : "veyxon");
console.log("Using veyxon executable:", veyxonExe);

// 1. Validate combined extension JSON files, SVG icons, icon theme, and JS syntax
const pkgJson = JSON.parse(fs.readFileSync(path.join(extDir, "package.json"), "utf8"));
assert.equal(pkgJson.name, "veyxon-extension");
assert.equal(pkgJson.version, "1.0.0");
assert.equal(pkgJson.contributes.languages.length, 1);
assert.equal(pkgJson.contributes.languages[0].id, "veyxon");
assert.deepEqual(pkgJson.contributes.languages[0].extensions, [".vy"]);
assert.equal(pkgJson.contributes.languages[0].icon.light, "./icons/veyxon.svg");
assert.equal(pkgJson.contributes.languages[0].icon.dark, "./icons/veyxon.svg");
assert.equal(pkgJson.contributes.grammars.length, 1);
assert.equal(pkgJson.contributes.snippets.length, 1);
assert.equal(pkgJson.contributes.iconThemes.length, 1);
assert.equal(pkgJson.contributes.iconThemes[0].id, "veyxon-icon-theme");
assert.equal(pkgJson.contributes.iconThemes[0].label, "VEYXON Icons");

const iconTheme = JSON.parse(fs.readFileSync(path.join(extDir, "themes/veyxon-icon-theme.json"), "utf8"));
assert.equal(iconTheme.fileExtensions.vy, "veyxon");
assert.equal(iconTheme.languageIds.veyxon, "veyxon");
for (const svgRel of [
  "icons/veyxon.svg",
  "icons/file.svg",
  "icons/folder.svg",
  "icons/folder-open.svg",
]) {
  const svgText = fs.readFileSync(path.join(extDir, svgRel), "utf8");
  assert.ok(svgText.includes("<svg") && svgText.includes("</svg>"), `Invalid SVG: ${svgRel}`);
}

for (const rel of [
  "package.json",
  "language-configuration.json",
  "syntaxes/veyxon.tmLanguage.json",
  "snippets/veyxon.code-snippets",
  "themes/veyxon-icon-theme.json",
]) {
  JSON.parse(fs.readFileSync(path.join(extDir, rel), "utf8"));
}
execFileSync(process.execPath, ["--check", path.join(extDir, "src", "extension.js")], {
  stdio: "inherit",
});

// 2. Spawn real `veyxon lsp` over stdio and run full JSON-RPC session
const proc = spawn(veyxonExe, ["lsp"], { stdio: ["pipe", "pipe", "pipe"] });
let stdoutBuf = Buffer.alloc(0);
let stderrBuf = "";
const pending = new Map();
const notifications = [];

proc.stderr.on("data", (d) => {
  stderrBuf += d.toString("utf8");
});

proc.stdout.on("data", (chunk) => {
  stdoutBuf = Buffer.concat([stdoutBuf, chunk]);
  while (true) {
    const sep = stdoutBuf.indexOf("\r\n\r\n");
    if (sep < 0) break;
    const header = stdoutBuf.subarray(0, sep).toString("ascii");
    const m = /Content-Length:\s*(\d+)/i.exec(header);
    assert.ok(m, `Non-LSP output on stdout: ${header}`);
    const len = Number(m[1]);
    const end = sep + 4 + len;
    if (stdoutBuf.length < end) break;
    const msg = JSON.parse(stdoutBuf.subarray(sep + 4, end).toString("utf8"));
    stdoutBuf = stdoutBuf.subarray(end);
    if (Object.prototype.hasOwnProperty.call(msg, "id") && pending.has(msg.id)) {
      const { resolve } = pending.get(msg.id);
      pending.delete(msg.id);
      resolve(msg);
    } else {
      notifications.push(msg);
    }
  }
});

function sendRaw(obj) {
  const json = JSON.stringify(obj);
  const bytes = Buffer.byteLength(json, "utf8");
  proc.stdin.write(`Content-Length: ${bytes}\r\n\r\n${json}`);
}

let nextId = 1;
function request(method, params) {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`LSP timeout: ${method}`)), 5000);
    pending.set(id, {
      resolve: (v) => {
        clearTimeout(timer);
        resolve(v);
      },
    });
    sendRaw({ jsonrpc: "2.0", id, method, params });
  });
}

function waitNotification(method, countBefore) {
  return new Promise((resolve, reject) => {
    const deadline = Date.now() + 5000;
    const iv = setInterval(() => {
      const found = notifications.slice(countBefore).find((n) => n.method === method);
      if (found) {
        clearInterval(iv);
        resolve(found);
      } else if (Date.now() > deadline) {
        clearInterval(iv);
        reject(new Error(`Timed out waiting for ${method}`));
      }
    }, 10);
  });
}

const init = await request("initialize", { processId: process.pid, rootUri: null, capabilities: {} });
assert.equal(init.result.serverInfo.name, "veyxon-lsp");
sendRaw({ jsonrpc: "2.0", method: "initialized", params: {} });

const uri = "file:///F:/veyxon_stdio_e2e/sample.vy";
const badSrc = "function add(a, b)\n    return a + b\nend\nx = add(10, 20)\nshow missing_var\n";
let n0 = notifications.length;
sendRaw({
  jsonrpc: "2.0",
  method: "textDocument/didOpen",
  params: { textDocument: { uri, languageId: "veyxon", version: 1, text: badSrc } },
});
const diag1 = await waitNotification("textDocument/publishDiagnostics", n0);
assert.equal(diag1.params.diagnostics[0].code, "S001");

const comp = await request("textDocument/completion", {
  textDocument: { uri },
  position: { line: 4, character: 5 },
});
assert.ok(comp.result.some((c) => c.label === "add"));
assert.ok(comp.result.some((c) => c.label === "function"));

const hov = await request("textDocument/hover", {
  textDocument: { uri },
  position: { line: 3, character: 5 },
});
assert.ok(hov.result.contents.value.includes("function add(a: i32, b: i32) -> i32"));

const def = await request("textDocument/definition", {
  textDocument: { uri },
  position: { line: 3, character: 5 },
});
assert.equal(def.result.range.start.line, 0);

// Fix error -> diagnostics cleared
n0 = notifications.length;
sendRaw({
  jsonrpc: "2.0",
  method: "textDocument/didChange",
  params: {
    textDocument: { uri, version: 2 },
    contentChanges: [{ text: "function add(a, b)\n    return a + b\nend\nx = add(10, 20)\nshow x\n" }],
  },
});
const diag2 = await waitNotification("textDocument/publishDiagnostics", n0);
assert.equal(diag2.params.diagnostics.length, 0);

const shut = await request("shutdown", null);
assert.equal(shut.result, null);
sendRaw({ jsonrpc: "2.0", method: "exit", params: null });
// Test 1: Keep stdin open after `exit` and verify `veyxon lsp` still exits within 5s.
const exitCode = await new Promise((resolve, reject) => {
  const t = setTimeout(() => {
    proc.kill();
    reject(new Error("veyxon lsp did not exit within 5s with stdin open"));
  }, 5000);
  proc.on("exit", (code) => {
    clearTimeout(t);
    resolve(code);
  });
});
assert.equal(exitCode, 0);
assert.equal(stderrBuf, "");

// Test 2: Close stdin after `exit` and verify clean exit within 5s.
const proc2 = spawn(veyxonExe, ["lsp"], { stdio: ["pipe", "pipe", "pipe"] });
let buf2 = Buffer.alloc(0);
const init2 = await new Promise((resolve, reject) => {
  const t = setTimeout(() => {
    proc2.kill();
    reject(new Error("proc2 initialize timeout"));
  }, 5000);
  proc2.stdout.on("data", (chunk) => {
    buf2 = Buffer.concat([buf2, chunk]);
    const sep = buf2.indexOf("\r\n\r\n");
    if (sep >= 0) {
      const m = /Content-Length:\s*(\d+)/i.exec(buf2.subarray(0, sep).toString("ascii"));
      if (m && buf2.length >= sep + 4 + Number(m[1])) {
        const msg = JSON.parse(buf2.subarray(sep + 4, sep + 4 + Number(m[1])).toString("utf8"));
        buf2 = buf2.subarray(sep + 4 + Number(m[1]));
        if (msg.id === 1) {
          clearTimeout(t);
          resolve(msg);
        }
      }
    }
  });
  const reqJson = JSON.stringify({
    jsonrpc: "2.0",
    id: 1,
    method: "initialize",
    params: { processId: process.pid, rootUri: null, capabilities: {} },
  });
  proc2.stdin.write(`Content-Length: ${Buffer.byteLength(reqJson, "utf8")}\r\n\r\n${reqJson}`);
});
assert.equal(init2.result.serverInfo.name, "veyxon-lsp");
const initedJson = JSON.stringify({ jsonrpc: "2.0", method: "initialized", params: {} });
proc2.stdin.write(`Content-Length: ${Buffer.byteLength(initedJson, "utf8")}\r\n\r\n${initedJson}`);
const shutJson = JSON.stringify({ jsonrpc: "2.0", id: 2, method: "shutdown", params: null });
proc2.stdin.write(`Content-Length: ${Buffer.byteLength(shutJson, "utf8")}\r\n\r\n${shutJson}`);
const exitJson = JSON.stringify({ jsonrpc: "2.0", method: "exit", params: null });
proc2.stdin.write(`Content-Length: ${Buffer.byteLength(exitJson, "utf8")}\r\n\r\n${exitJson}`);
proc2.stdin.end();
const exitCode2 = await new Promise((resolve, reject) => {
  const t = setTimeout(() => {
    proc2.kill();
    reject(new Error("veyxon lsp did not exit within 5s after stdin.end()"));
  }, 5000);
  proc2.on("exit", (code) => {
    clearTimeout(t);
    resolve(code);
  });
});
assert.equal(exitCode2, 0);

// Test resolveServerCommand (with mocked vscode) and space-containing binary path
{
  const { createRequire } = await import("node:module");
  const fsMod = await import("node:fs");
  const osMod = await import("node:os");
  const pathMod = await import("node:path");
  const { spawn } = await import("node:child_process");
  const { fileURLToPath } = await import("node:url");

  let origLoad;
  const req = createRequire(import.meta.url);
  const Module = req("node:module");
  origLoad = Module._load;
  Module._load = function (request, parent, isMain) {
    if (request === "vscode") {
      return {
        workspace: {
          getConfiguration: () => ({ get: () => "" }),
          createFileSystemWatcher: () => ({ dispose() {} }),
          onDidChangeWorkspaceFolders: () => ({ dispose() {} }),
          openTextDocument: async () => ({}),
        },
        window: {
          createOutputChannel: () => ({
            appendLine() {},
            show() {},
            dispose() {},
          }),
          showErrorMessage: async () => undefined,
        },
        commands: { executeCommand: async () => undefined },
        Uri: { file: (p) => ({ fsPath: p, toString: () => p }) },
      };
    }
    return origLoad.call(this, request, parent, isMain);
  };

  try {
    const extPath = pathMod.join(
      pathMod.dirname(fileURLToPath(import.meta.url)),
      "src",
      "extension.js"
    );
    const extMod = req(extPath);
    assert.equal(typeof extMod.resolveServerCommand, "function");

    const resolvedQuoted = extMod.resolveServerCommand('"C:\\Program Files\\VEYXON\\veyxon.exe"');
    assert.equal(resolvedQuoted.command, "C:\\Program Files\\VEYXON\\veyxon.exe");
    assert.equal(resolvedQuoted.source, "veyxon.serverPath");

    const resolvedExisting = extMod.resolveServerCommand(`"${veyxonExe}"`);
    assert.equal(resolvedExisting.command, veyxonExe);
    assert.equal(resolvedExisting.source, "veyxon.serverPath");
    assert.equal(resolvedExisting.exists, true);

    const resolvedLegacyCfg = extMod.resolveServerCommand("", '"C:\\Legacy\\vyron.exe"');
    assert.equal(resolvedLegacyCfg.command, "C:\\Legacy\\vyron.exe");
    assert.equal(resolvedLegacyCfg.source, "vyron.serverPath (deprecated)");

    const resolvedFallback = extMod.resolveServerCommand("  ");
    assert.ok(typeof resolvedFallback.command === "string" && resolvedFallback.command.length > 0);
  } finally {
    Module._load = origLoad;
  }

  // Launch `veyxon lsp` from a path containing spaces
  if (fsMod.existsSync(veyxonExe)) {
    const spaceDir = fsMod.mkdtempSync(pathMod.join(osMod.tmpdir(), "veyxon path test "));
    try {
      const copiedBin = pathMod.join(spaceDir, pathMod.basename(veyxonExe));
      fsMod.copyFileSync(veyxonExe, copiedBin);
      const child = spawn(copiedBin, ["lsp"], {
        stdio: ["pipe", "pipe", "pipe"],
        windowsHide: true,
      });
      const chunks = [];
      child.stdout.on("data", (d) => chunks.push(d));
      const sendMsg = (obj) => {
        const body = Buffer.from(JSON.stringify(obj), "utf8");
        child.stdin.write(`Content-Length: ${body.length}\r\n\r\n`);
        child.stdin.write(body);
      };
      sendMsg({
        jsonrpc: "2.0",
        id: 1,
        method: "initialize",
        params: { processId: null, rootUri: null, capabilities: {} },
      });
      await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("Space-path LSP initialize timeout")), 10000);
        const poll = setInterval(() => {
          const out = Buffer.concat(chunks).toString("utf8");
          if (out.includes('"id":1')) {
            clearInterval(poll);
            clearTimeout(timer);
            resolve();
          }
        }, 25);
      });
      sendMsg({ jsonrpc: "2.0", method: "initialized", params: {} });
      sendMsg({ jsonrpc: "2.0", id: 2, method: "shutdown", params: null });
      await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("Space-path LSP shutdown timeout")), 10000);
        const poll = setInterval(() => {
          const out = Buffer.concat(chunks).toString("utf8");
          if (out.includes('"id":2')) {
            clearInterval(poll);
            clearTimeout(timer);
            resolve();
          }
        }, 25);
      });
      sendMsg({ jsonrpc: "2.0", method: "exit", params: null });
      const spaceExit = await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("Space-path LSP exit timeout")), 10000);
        child.on("exit", (code) => {
          clearTimeout(timer);
          resolve(code);
        });
      });
      assert.equal(spaceExit, 0);
    } finally {
      fsMod.rmSync(spaceDir, { recursive: true, force: true });
    }
  }
}

console.log("VEYXON_LSP_STDIO_E2E_PASSED");
