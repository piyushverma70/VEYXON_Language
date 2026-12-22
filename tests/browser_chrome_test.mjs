// Reproducible real-browser verification for VEYXON M8.6 (Google Chrome + CDP, zero npm deps).
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";

const CHROME_CANDIDATES = [
  process.env.VEYXON_CHROME_PATH,
  "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
  "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].filter(Boolean);

const chromeExe = CHROME_CANDIDATES.find((p) => fs.existsSync(p));
if (!chromeExe) {
  console.error("Chrome/Chromium executable not found; skipping real-browser probe.");
  process.exit(2);
}

const repoRoot = path.resolve(import.meta.dirname, "..");
const veyxonExe = process.env.VEYXON
  || path.join(repoRoot, "target", "release", process.platform === "win32" ? "veyxon.exe" : "veyxon");

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "veyxon_m86_chrome_"));
const distDir = path.join(tmpDir, "dist");
const profileDir = path.join(tmpDir, "chrome_profile");
fs.mkdirSync(distDir, { recursive: true });
fs.mkdirSync(profileDir, { recursive: true });

execFileSync(
  veyxonExe,
  [
    "build",
    path.join(repoRoot, "examples", "wasm", "browser_storage.vy"),
    "--target",
    "wasm32-web",
    "--release",
    "-o",
    path.join(distDir, "browser_storage.wasm"),
  ],
  { stdio: "inherit" }
);
execFileSync(
  veyxonExe,
  [
    "build",
    path.join(repoRoot, "examples", "wasm", "browser_fetch.vy"),
    "--target",
    "wasm32-web",
    "--release",
    "-o",
    path.join(distDir, "browser_fetch.wasm"),
  ],
  { stdio: "inherit" }
);

const mainServer = http.createServer((req, res) => {
  if (req.url === "/" || req.url === "/test.html") {
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
    res.end(`<!DOCTYPE html><html><head><meta charset="utf-8"><title>VEYXON M8.6 Chrome Test</title></head><body><script src="/browser_storage.js"></script></body></html>`);
  } else if (req.url === "/browser_storage.js") {
    res.writeHead(200, { "Content-Type": "application/javascript; charset=utf-8" });
    res.end(fs.readFileSync(path.join(distDir, "browser_storage.js")));
  } else if (req.url === "/browser_storage.wasm") {
    res.writeHead(200, { "Content-Type": "application/wasm" });
    res.end(fs.readFileSync(path.join(distDir, "browser_storage.wasm")));
  } else if (req.url === "/browser_fetch.wasm") {
    res.writeHead(200, { "Content-Type": "application/wasm" });
    res.end(fs.readFileSync(path.join(distDir, "browser_fetch.wasm")));
  } else if (req.url === "/api/ok") {
    res.writeHead(200, { "Content-Type": "text/plain; charset=utf-8" });
    res.end("chrome-ok");
  } else if (req.url === "/api/large") {
    res.writeHead(200, { "Content-Type": "text/plain; charset=utf-8" });
    res.end("x".repeat(128));
  } else if (req.url === "/api/slow") {
    setTimeout(() => {
      res.writeHead(200, { "Content-Type": "text/plain" });
      res.end("too-late");
    }, 1200);
  } else {
    res.writeHead(404);
    res.end("not found");
  }
});

const corsServer = http.createServer((_req, res) => {
  // Intentionally omit Access-Control-Allow-Origin to trigger real browser CORS rejection.
  res.writeHead(200, { "Content-Type": "text/plain" });
  res.end("cors-blocked");
});

await new Promise((r) => mainServer.listen(0, "127.0.0.1", r));
await new Promise((r) => corsServer.listen(0, "127.0.0.1", r));
const mainOrigin = `http://127.0.0.1:${mainServer.address().port}`;
const corsOrigin = `http://127.0.0.1:${corsServer.address().port}`;

const chromeArgs = [
  "--headless=new",
  "--remote-debugging-port=0",
  "--no-first-run",
  "--no-default-browser-check",
  `--user-data-dir=${profileDir}`,
];
if (process.env.VEYXON_CHROME_NO_SANDBOX === "1") {
  chromeArgs.push("--no-sandbox");
}
chromeArgs.push("about:blank");

const chrome = spawn(chromeExe, chromeArgs, {
  stdio: ["ignore", "pipe", "pipe"],
});

try {
  const wsUrl = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("Timed out waiting for Chrome DevTools WS")), 10000);
    let buf = "";
    chrome.stderr.on("data", (chunk) => {
      buf += chunk.toString("utf8");
      const m = buf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
    chrome.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Chrome exited early with code ${code}: ${buf}`));
    });
  });

  const port = new URL(wsUrl).port;
  const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
  const pageTarget = targets.find((t) => t.type === "page");
  assert.ok(pageTarget, "Chrome page target not found");

  const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", reject, { once: true });
  });

  let nextId = 1;
  function cdp(method, params = {}, timeoutMs = 15000) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        cleanup();
        reject(new Error(`CDP '${method}' timed out after ${timeoutMs}ms`));
      }, timeoutMs);
      const onMessage = (ev) => {
        const msg = JSON.parse(ev.data);
        if (msg.id === id) {
          cleanup();
          if (msg.error) reject(new Error(JSON.stringify(msg.error)));
          else resolve(msg.result);
        }
      };
      const onClose = () => {
        cleanup();
        reject(new Error(`CDP socket closed while waiting for '${method}'`));
      };
      const onError = (err) => {
        cleanup();
        reject(new Error(`CDP socket error during '${method}': ${err && err.message ? err.message : String(err)}`));
      };
      function cleanup() {
        clearTimeout(timer);
        ws.removeEventListener("message", onMessage);
        ws.removeEventListener("close", onClose);
        ws.removeEventListener("error", onError);
      }
      ws.addEventListener("message", onMessage);
      ws.addEventListener("close", onClose);
      ws.addEventListener("error", onError);
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  await cdp("Runtime.enable");
  await cdp("Page.enable");
  const loadPromise = new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      cleanup();
      reject(new Error("Timed out waiting for Page.loadEventFired"));
    }, 15000);
    const onMsg = (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.method === "Page.loadEventFired") {
        cleanup();
        resolve();
      }
    };
    const onClose = () => {
      cleanup();
      reject(new Error("CDP socket closed before Page.loadEventFired"));
    };
    function cleanup() {
      clearTimeout(timer);
      ws.removeEventListener("message", onMsg);
      ws.removeEventListener("close", onClose);
    }
    ws.addEventListener("message", onMsg);
    ws.addEventListener("close", onClose);
  });
  await cdp("Page.navigate", { url: `${mainOrigin}/test.html` });
  await loadPromise;

  const expr = `
  (async () => {
    for (let i = 0; i < 50 && !window.VeyxonWasm; i++) {
      await new Promise((r) => setTimeout(r, 50));
    }
    if (!window.VeyxonWasm) throw new Error("VeyxonWasm script did not load");
    const mainOrigin = ${JSON.stringify(mainOrigin)};
    const corsOrigin = ${JSON.stringify(corsOrigin)};
    const out = { opfs: {}, fileAccess: {}, network: {}, wasm: {} };

    // 1. Default deny-by-default
    const lines = [];
    const defApp = await window.VeyxonWasm.create({
      source: "./browser_storage.wasm",
      onOutput: (l) => lines.push(l),
    });
    out.wasm.defaultLines = lines;
    out.wasm.defaultCaps = defApp.capabilities;
    out.wasm.storageNullWhenDisabled = defApp.storage === null;

    // 2. OPFS create/write/read/Unicode/empty/list/delete/bounds/traversal
    const stApp = await window.VeyxonWasm.create({
      source: "./browser_storage.wasm",
      onOutput: () => {},
      capabilities: { storage: { maxBytes: 128 } },
    });
    await stApp.storage.createDir("sub/nested");
    await stApp.storage.writeText("sub/nested/hello.txt", "Hello OPFS नमस्ते 🚀");
    out.opfs.existsAfterWrite = await stApp.storage.exists("sub/nested/hello.txt");
    out.opfs.readUnicode = await stApp.storage.readText("sub/nested/hello.txt");
    await stApp.storage.writeText("empty.txt", "");
    out.opfs.readEmpty = await stApp.storage.readText("empty.txt");
    out.opfs.listNested = await stApp.storage.listDir("sub/nested");
    await stApp.storage.deleteFile("sub/nested/hello.txt");
    out.opfs.existsAfterDelete = await stApp.storage.exists("sub/nested/hello.txt");
    try {
      await stApp.storage.writeText("big.txt", "x".repeat(256));
    } catch (e) {
      out.opfs.quotaBoundErr = e.message;
    }
    try {
      await stApp.storage.writeText("../escape.txt", "x");
    } catch (e) {
      out.opfs.traversalErr = e.message;
    }

    // 3. File System Access API (Chrome supports showOpenFilePicker; requires user gesture)
    const faApp = await window.VeyxonWasm.create({
      source: "./browser_storage.wasm",
      onOutput: () => {},
      capabilities: { fileAccess: true },
    });
    out.fileAccess.isSupported = faApp.fileAccess.isSupported();
    try {
      await faApp.fileAccess.pickAndReadText();
    } catch (e) {
      out.fileAccess.noGestureErr = e.name + ": " + e.message;
    }

    // 4. Network fetch (allowed, disallowed, CORS, oversized, timeout)
    const fetchLines = [];
    const netApp = await window.VeyxonWasm.create({
      source: "./browser_fetch.wasm",
      onOutput: (l) => fetchLines.push(l),
      capabilities: {
        network: {
          allowedOrigins: [mainOrigin, corsOrigin],
          allowedMethods: ["GET"],
          maxResponseBytes: 32,
          timeoutMs: 500,
        },
      },
    });
    out.wasm.fetchLines = fetchLines;
    out.network.okRes = await netApp.network.fetchText(mainOrigin + "/api/ok");
    try {
      await netApp.network.fetchText("https://example.com/");
    } catch (e) {
      out.network.disallowedErr = e.message;
    }
    try {
      await netApp.network.fetchText(corsOrigin + "/no-cors");
    } catch (e) {
      out.network.corsErr = e.message;
    }
    try {
      await netApp.network.fetchText(mainOrigin + "/api/large");
    } catch (e) {
      out.network.largeErr = e.message;
    }
    try {
      await netApp.network.fetchText(mainOrigin + "/api/slow");
    } catch (e) {
      out.network.timeoutErr = e.message;
    }

    return out;
  })()`;

  const evalRes = await cdp("Runtime.evaluate", {
    expression: expr,
    awaitPromise: true,
    returnByValue: true,
  });
  ws.close();

  assert.equal(evalRes.exceptionDetails, undefined, JSON.stringify(evalRes.exceptionDetails));
  const res = evalRes.result.value;

  assert.deepEqual(res.wasm.defaultCaps, { storage: false, fileAccess: false, network: false });
  assert.equal(res.wasm.storageNullWhenDisabled, true);
  assert.deepEqual(res.wasm.defaultLines, [
    "OPFS STORAGE CAPABILITY READY",
    "Origin-private storage requires explicit capabilities.storage = true",
  ]);
  assert.deepEqual(res.wasm.fetchLines, [
    "BROWSER FETCH CAPABILITY READY",
    "Network fetch requires explicit allowedOrigins allowlist",
  ]);

  assert.equal(res.opfs.existsAfterWrite, true);
  assert.equal(res.opfs.readUnicode, "Hello OPFS नमस्ते 🚀");
  assert.equal(res.opfs.readEmpty, "");
  assert.deepEqual(res.opfs.listNested, ["hello.txt"]);
  assert.equal(res.opfs.existsAfterDelete, false);
  assert.match(res.opfs.quotaBoundErr, /error\[B003\]/);
  assert.match(res.opfs.traversalErr, /error\[B001\]/);

  assert.equal(res.fileAccess.isSupported, true);
  assert.match(res.fileAccess.noGestureErr, /SecurityError|gesture|activation/i);

  assert.deepEqual(res.network.okRes, { ok: true, status: 200, text: "chrome-ok" });
  assert.match(res.network.disallowedErr, /error\[B001\]/);
  assert.match(res.network.corsErr, /error\[B004\]/);
  assert.match(res.network.largeErr, /error\[B003\]/);
  assert.match(res.network.timeoutErr, /error\[B004\]/);

  console.log("CHROME_BROWSER_TEST_PASSED:", JSON.stringify(res, null, 2));
} finally {
  chrome.kill();
  await new Promise((resolve) => {
    if (chrome.exitCode !== null || chrome.signalCode !== null) return resolve();
    chrome.once("exit", resolve);
    setTimeout(resolve, 1000);
  });
  mainServer.close();
  corsServer.close();
  try {
    fs.rmSync(tmpDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  } catch (_) {}
}
