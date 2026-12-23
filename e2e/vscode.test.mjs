// The VS Code extension as it ships: builds the .vsix contents (dist/),
// runs the bundled language server over LSP, and loads the bundled extension
// with a stand-in `vscode` module to see it start that server.
// (VS Code itself is not started here.)
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const root = resolve(import.meta.dirname, "..");
const ext = join(root, "packages/vscode");
const dist = join(ext, "dist");

test("bundle: extension, server, TypeScript libs and wf-env.d.ts in dist/", () => {
  execFileSync(process.execPath, [join(ext, "build.mjs")], { stdio: "pipe" });
  for (const f of ["extension.cjs", "server.cjs", "wf-env.d.ts", "lib.es2023.d.ts", "lib.dom.d.ts"]) assert.ok(existsSync(join(dist, f)), f);
  const pkg = JSON.parse(readFileSync(join(ext, "package.json"), "utf8"));
  assert.equal(pkg.main, "./dist/extension.cjs");
  const ignore = readFileSync(join(ext, ".vscodeignore"), "utf8");
  assert.match(ignore, /^!dist\/\*\*$/m, "dist goes into the .vsix");
});

test("the bundled server answers over LSP on its own (no repository around it)", async () => {
  const p = spawn(process.execPath, [join(dist, "server.cjs")], { env: { ...process.env, WF_BIN: process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold") }, stdio: ["pipe", "pipe", "inherit"] });
  const fixtures = join(import.meta.dirname, "lsp-fixtures");
  const file = join(fixtures, "App.wf");
  const text = readFileSync(file, "utf8");
  let buf = "";
  const msgs = [];
  p.stdout.on("data", (c) => {
    buf += c;
    for (let h; (h = buf.indexOf("\r\n\r\n")) >= 0; ) {
      const len = Number(/Content-Length: (\d+)/.exec(buf.slice(0, h))[1]);
      if (Buffer.byteLength(buf.slice(h + 4)) < len) return;
      const body = Buffer.from(buf.slice(h + 4)).subarray(0, len).toString();
      buf = Buffer.from(buf.slice(h + 4)).subarray(len).toString();
      msgs.push(JSON.parse(body));
    }
  });
  const send = (m) => {
    const s = JSON.stringify({ jsonrpc: "2.0", ...m });
    p.stdin.write(`Content-Length: ${Buffer.byteLength(s)}\r\n\r\n${s}`);
  };
  const wait = async (pred) => {
    for (let i = 0; i < 500; i++) {
      const m = msgs.find(pred);
      if (m) return m;
      await new Promise((r) => setTimeout(r, 10));
    }
    assert.fail("no answer");
  };
  try {
    send({ id: 1, method: "initialize", params: { rootUri: pathToFileURL(fixtures).href, capabilities: {} } });
    assert.equal((await wait((m) => m.id === 1)).result.serverInfo.name, "wingfold-lsp");
    send({ method: "textDocument/didOpen", params: { textDocument: { uri: pathToFileURL(file).href, languageId: "wf", version: 1, text } } });
    const line = text.split("\n").findIndex((l) => l.includes("<p class"));
    send({ id: 2, method: "textDocument/hover", params: { textDocument: { uri: pathToFileURL(file).href }, position: { line, character: text.split("\n")[line].indexOf("who") } } });
    assert.match((await wait((m) => m.id === 2)).result.contents.value, /let who: string/, "TypeScript and its lib files work from the bundle");
    send({ id: 3, method: "textDocument/completion", params: { textDocument: { uri: pathToFileURL(file).href }, position: { line: text.split("\n").findIndex((l) => l.includes(".note")), character: 9 } } });
    assert.ok((await wait((m) => m.id === 3)).result.items.some((i) => i.label === "margin"), "the CSS service works from the bundle");
  } finally {
    p.kill();
  }
});

test("the bundled extension loads, and starts the bundled server with VS Code's Node.js", () => {
  // A stand-in for the `vscode` module: the extension only needs to load here.
  const require = createRequire(import.meta.url);
  const Module = require("node:module");
  const load = Module._load;
  const anything = new Proxy(function () {}, { get: (_, k) => (k === "__esModule" ? false : anything), construct: () => anything, apply: () => anything });
  Module._load = function (req, ...rest) {
    return req === "vscode" ? anything : load.call(this, req, ...rest);
  };
  try {
    const extension = require(join(dist, "extension.cjs"));
    assert.equal(typeof extension.activate, "function");
    const context = { extensionPath: ext };
    const settings = (s) => ({ get: (k) => s[k] ?? "" });
    const mine = extension.serverOptions(context, settings({}));
    assert.equal(mine.module, join(dist, "server.cjs"), "the server inside the extension");
    assert.equal(mine.command, undefined, "run as a module: VS Code's own Node.js");
    const own = extension.serverOptions(context, settings({ nodePath: "/usr/bin/node", serverPath: "/x/server.js" }));
    assert.deepEqual([own.command, own.args], ["/usr/bin/node", ["/x/server.js"]]);
  } finally {
    Module._load = load;
  }
});
