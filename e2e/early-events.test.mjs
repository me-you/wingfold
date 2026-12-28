// What the user does before a page's JavaScript has started is kept and given to the
// components afterwards: clicks, typing, boxes, Enter, submits (packages/runtime/src/router.ts).
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { chromeSkip, launch } from "./cdp.mjs";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const skip = chromeSkip();

const part = `
<script lang="ts">
  let n = $state(0)
  let name = $state("a")
  let done = $state(false)
  let size = $state("s")
  let list = $state<string[]>([])
  let draft = $state("")
  let sent = $state("")
  let clicks = $state("")
  let checks = $state(0)
  function add(e: KeyboardEvent) {
    if (e.key !== "Enter") return
    e.preventDefault()
    list = [...list, draft]
    draft = ""
  }
  function send(e: SubmitEvent) {
    e.preventDefault()
    sent = sent + "[" + draft + "]"
  }
  function where(e: MouseEvent) { clicks = clicks + e.button + ":" + e.clientX + ";" }
</script>
<button id="n" onclick={() => n++}>{n}</button>
<button id="where" onclick={where}>{clicks}</button>
<input id="name" bind:value={name} />
<p id="hello">{name}</p>
<input id="done" type="checkbox" bind:checked={done} onclick={() => checks++} />
<p id="isdone">{done ? "yes" : "no"} {checks}</p>
<select id="size" bind:value={size}>{#each ["s", "l"] as v (v)}<option value={v}>{v}</option>{/each}</select>
<p id="sized">{size}</p>
<form id="form" onsubmit={send}>
  <input id="draft" bind:value={draft} onkeydown={add} />
  <button id="go">go</button>
  <button id="no" onclick={(e: MouseEvent) => e.preventDefault()}>no</button>
</form>
<p id="list">{list.join(",")}</p>
<p id="sent">{sent}</p>
<a id="link" href="/other">other</a>
`;
let server, node, browser, base, gate, posts;
let broken = false;

before(async () => {
  if (skip) return;
  const app = mkdtempSync(join(tmpdir(), "wf-early-"));
  const put = (f, s) => (mkdirSync(dirname(join(app, f)), { recursive: true }), writeFileSync(join(app, f), s));
  put("lib/Part.wf", part);
  put("lib/Wasm.wf", part.replace('lang="ts"', 'lang="ts" engine="wasm"').replaceAll("list.join(\",\")", "list.length"));
  put("routes/+page.wf", `<script>\n  import Part from "../lib/Part.wf"\n</script>\n<Part />\n`);
  put("routes/wasm/+page.wf", `<script>\n  import Part from "../../lib/Wasm.wf"\n</script>\n<Part />\n`);
  put("routes/other/+page.wf", `<h1>other</h1>\n`);
  put("routes/post/+page.wf", `<form id="post" method="post"><input name="a" value="1" /><button id="go">go</button></form>\n`);
  put("routes/post/+page.ts", `export const actions = { default: async () => ({ ok: true }) };\n`);
  const out = app + "-out";
  execFileSync(wf, ["kit", "build", app, "--out", out], { stdio: "pipe" });
  const port = await new Promise((r) => { const t = createServer().listen(0, () => { const p = t.address().port; t.close(() => r(p)); }); });
  node = spawn(process.execPath, [join(out, "server/node.js")], { env: { ...process.env, PORT: String(port) }, stdio: "ignore" });
  const inner = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 200 && !(await fetch(inner).catch(() => null)); i++) await new Promise((r) => setTimeout(r, 25));
  server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    if (url.pathname.startsWith("/_wf/")) {
      await gate?.wait;
      if (broken) return res.writeHead(500).end();
      res.writeHead(200, { "content-type": "text/javascript" }).end(readFileSync(join(out, "client", url.pathname)));
      return;
    }
    if (req.method === "POST") posts++;
    const body = [];
    for await (const c of req) body.push(c);
    const type = req.headers["content-type"];
    const r = await fetch(inner + req.url, { method: req.method, headers: type ? { "content-type": type, origin: inner } : {}, body: body.length ? Buffer.concat(body) : undefined });
    const html = (await r.text()).replace("</body>", "<script>window.ready = true</script></body>");
    res.writeHead(r.status, { "content-type": r.headers.get("content-type") ?? "text/plain" }).end(html);
  }).listen(0);
  await new Promise((r) => server.on("listening", r));
  base = `http://127.0.0.1:${server.address().port}`;
  browser = await launch(mkdtempSync(join(tmpdir(), "wf-early-chrome-")));
});
after(() => (browser?.close(), server?.close(), node?.kill()));

/** Opens a page whose JavaScript waits for `go()`. */
async function opened(path) {
  posts = 0;
  let open;
  gate = { wait: new Promise((r) => (open = r)) };
  const run = await browser.open(base + path);
  assert.equal(await run("!!window.__wf_q"), true);
  return { run, open, go: async () => (open(), await run("new Promise((r) => { const t = setInterval(() => { if (!__wf_q.q.length) { clearInterval(t); setTimeout(r, 50) } }, 10) })")) };
}
const helpers = `
  const $ = (id) => document.getElementById(id);
  const type = (id, v) => { const e = $(id); for (const c of v) { e.value += c; e.dispatchEvent(new InputEvent("input", { bubbles: true, data: c })); } };
  const enter = (id) => $(id).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
`;
const text = (run, id) => run(`document.getElementById("${id}").textContent`);

for (const path of ["/", "/wasm"]) test(`${path}: clicks, typing, boxes and selects are handled once the page has started`, { skip }, async () => {
  const { run, go } = await opened(path);
  await run(`(() => { ${helpers}
    $("n").click(); $("n").click(); $("n").click();
    $("where").dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: 7 }));
    type("name", "bc");
    $("done").click();
    $("size").value = "l"; $("size").dispatchEvent(new Event("input", { bubbles: true })); $("size").dispatchEvent(new Event("change", { bubbles: true }));
  })()`);
  assert.equal(await text(run, "n"), "0", "nothing has started");
  await go();
  assert.equal(await text(run, "n"), "3");
  assert.equal(await text(run, "where"), "0:7;", "the event's own fields");
  assert.equal(await run(`document.getElementById("name").value`), "abc", "what was typed stays");
  assert.equal(await text(run, "hello"), "abc");
  assert.equal(await run(`document.getElementById("done").checked`), true, "ticked once, not back");
  assert.equal(await text(run, "isdone"), "yes 1");
  assert.equal(await run(`document.getElementById("size").value`), "l");
  assert.equal(await text(run, "sized"), "l");
  // And from now on once each.
  await run(`document.getElementById("n").click()`);
  assert.equal(await text(run, "n"), "4");
});

test("Enter and submits: in order, without loading the page again", { skip }, async () => {
  const { run, go } = await opened("/");
  await run(`(() => { ${helpers} window.same = true; type("draft", "milk"); enter("draft"); })()`);
  await go();
  assert.equal(await text(run, "list"), "milk");
  assert.equal(await run(`document.getElementById("draft").value`), "");
  const b = await opened("/");
  await b.run(`(() => { ${helpers} window.same = true; type("draft", "x"); $("no").click(); $("go").click(); })()`);
  await b.go();
  assert.equal(await b.run("window.same"), true, "the page was not loaded again");
  assert.equal(await text(b.run, "sent"), "[x]", "one submit: the other's click was cancelled by its handler");
});

test("a link and a form that posts are the browser's, as without JavaScript", { skip }, async () => {
  const { run, open } = await opened("/");
  await run(`document.getElementById("link").click()`);
  for (let i = 0; i < 200 && !(await run("location.pathname === '/other'").catch(() => false)); i++) await new Promise((r) => setTimeout(r, 25));
  assert.equal(await run("location.pathname"), "/other");
  open(); // (held requests take the browser's connections)
  const p = await opened("/post");
  await p.run(`document.getElementById("go").click()`);
  for (let i = 0; i < 200 && !posts; i++) await new Promise((r) => setTimeout(r, 25));
  assert.equal(posts, 1);
  p.open();
});

test("the JavaScript cannot load: a kept submit goes to the server", { skip }, async () => {
  broken = true;
  const { run, open } = await opened("/");
  await run(`(() => { ${helpers} window.same = true; $("go").click(); })()`);
  assert.equal(await run("window.same"), true, "kept while the JavaScript may still come");
  open();
  for (let i = 0; i < 200 && (await run("window.same").catch(() => true)); i++) await new Promise((r) => setTimeout(r, 25));
  broken = false;
  assert.equal(await run("window.same ?? null"), null, "the page was loaded again, by the browser");
});

test("both servers write the same script", () => {
  const ts = readFileSync(join(root, "packages/kit/src/core.ts"), "utf8").match(/const EARLY_EVENTS =\s+'(.*)';/)[1];
  const rs = readFileSync(join(root, "crates/wingfold_server/src/lib.rs"), "utf8").match(/const EARLY_EVENTS: &str = r#"(.*)"#;/)[1];
  assert.equal(rs, ts);
});
