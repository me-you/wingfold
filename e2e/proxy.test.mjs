// app/wf.json "proxy": paths under a prefix that the app has no route for go on to another
// server (for example an API written in Rust), as they are; the app's own routes come first.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const wf = process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold");
const UP = 3291;
const APP = 3292;
let upstream;
let server;
const seen = [];

before(async () => {
  // The server behind the proxy: answers with what it received.
  upstream = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      seen.push({ method: req.method, url: req.url, headers: req.headers, body });
      res.setHeader("content-type", "application/json");
      res.setHeader("x-upstream", "yes");
      res.end(JSON.stringify({ method: req.method, url: req.url, body }));
    });
  });
  await new Promise((ok) => upstream.listen(UP, "127.0.0.1", ok));

  const dir = mkdtempSync(join(tmpdir(), "wf-proxy-"));
  const file = (p, text) => {
    mkdirSync(join(dir, p, ".."), { recursive: true });
    writeFileSync(join(dir, p), text);
  };
  file("app/wf.json", JSON.stringify({ env: { API_URL: { type: "url", default: `http://127.0.0.1:${UP}` } }, proxy: { "/api": "API_URL", "/static-target": `http://127.0.0.1:${UP}` } }));
  file("app/routes/+page.wf", "<h1>home</h1>\n");
  file("app/routes/api/own/+server.ts", 'export function GET() { return { own: true }; }\n');
  execFileSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, "dist")], { stdio: "pipe" });
  server = spawn(process.execPath, [join(dir, "dist/server/node.js")], { env: { ...process.env, PORT: String(APP) }, stdio: "ignore" });
  for (let i = 0; i < 40; i++) {
    await new Promise((ok) => setTimeout(ok, 100));
    if (await fetch(`http://127.0.0.1:${APP}/`).then(() => true, () => false)) break;
  }
});

after(() => {
  server?.kill();
  upstream?.close();
});

const url = (p) => `http://127.0.0.1:${APP}${p}`;

test("GET under the prefix goes on with its path and query; the answer comes back as it is", async () => {
  const res = await fetch(url("/api/users/7?x=1&y=2"));
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("x-upstream"), "yes");
  assert.deepEqual(await res.json(), { method: "GET", url: "/api/users/7?x=1&y=2", body: "" });
  const h = seen.at(-1).headers;
  assert.equal(h["x-forwarded-host"], `127.0.0.1:${APP}`);
  assert.equal(h["x-forwarded-proto"], "http");
});

test("the app's own routes come first; paths outside the prefixes are not sent", async () => {
  assert.deepEqual(await (await fetch(url("/api/own"))).json(), { own: true });
  const before = seen.length;
  assert.equal((await fetch(url("/apixyz"))).status, 404);
  assert.equal(seen.length, before);
});

test("POST with a body; a literal URL works as a target too", async () => {
  const res = await fetch(url("/static-target/save"), { method: "POST", headers: { "content-type": "application/json" }, body: '{"a":1}' });
  assert.deepEqual(await res.json(), { method: "POST", url: "/static-target/save", body: '{"a":1}' });
});

test("a form post from another site is refused before it is sent; one from the page is sent as same-origin", async () => {
  const before = seen.length;
  const evil = await fetch(url("/api/x"), { method: "POST", headers: { origin: "https://evil.example", "content-type": "application/x-www-form-urlencoded" }, body: "a=1" });
  assert.equal(evil.status, 403);
  assert.equal(seen.length, before);
  const ok = await fetch(url("/api/x"), { method: "POST", headers: { origin: `http://127.0.0.1:${APP}`, "content-type": "application/x-www-form-urlencoded" }, body: "a=1" });
  assert.equal(ok.status, 200);
  assert.equal(seen.at(-1).headers["sec-fetch-site"], "same-origin");
});

test("app/wf.json: a target that is not in env stops the build", () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-proxy-bad-"));
  mkdirSync(join(dir, "app/routes"), { recursive: true });
  writeFileSync(join(dir, "app/routes/+page.wf"), "<p>x</p>\n");
  writeFileSync(join(dir, "app/wf.json"), JSON.stringify({ proxy: { "/api": "NOPE" } }));
  let err = "";
  try {
    execFileSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, "dist")], { stdio: "pipe" });
  } catch (e) {
    err = String(e.stderr);
  }
  assert.match(err, /NOPE, which is not in "env"/);
});
