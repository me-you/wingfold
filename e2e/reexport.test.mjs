// Modules of an app reached in other ways than an `import` of a component: `export … from`,
// `import("…")` in a script, a template and a module, and components exported by a `.ts` file. The built server
// starts, the browser finds every file (Chrome), and the components' styles are served.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { chromeSkip, launch } from "./cdp.mjs";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const skip = chromeSkip();
const PORT = 3218;
const styled = (name, color, more = "") => `<p class="${name}">${name}${more}</p>\n<style>\n  .${name} { color: ${color} }\n</style>\n`;
const files = {
  "routes/+page.wf": `<script lang="ts">
  import { more, all, ns, Named } from "../lib/a.ts"
  import { count } from "../lib/b.wf.ts"
  import { parts } from "../lib/parts.ts"
  const lazy: Record<string, any> = {}
  let late = $state(false)
  let latest = $state(false)
  let word = $state("")
  let n = $state(0)
  const props = { onclick: () => { n += 1 } }
  async function later() {
    lazy.Later = (await import("../lib/Later.wf")).default
    latest = true
  }
</script>
<h1>{more} {all} {ns.deep} {count}</h1>
<Named />
<parts.Listed />
<button class="late" onclick={async () => { lazy.Late = (await import("../lib/Late.wf")).default; late = true }}>late</button>
<button class="later" onclick={later}>later</button>
<button class="word" onclick={async () => { word = await (await import("../lib/word.ts")).load() }}>{word || "word"}</button>
<button class="spread" {...props}>{n}</button>
{#if late}<lazy.Late />{/if}
{#if latest}<lazy.Later />{/if}
`,
  "routes/other/+page.wf": "<p>other</p>\n",
  "lib/a.ts": `export { more } from './more.ts';
export * from "./all.ts";
export * as ns from './ns.ts';
export { default as Named } from "./Named.wf";
export type { Kind } from "./types.ts";
`,
  "lib/b.wf.ts": `export { count } from "./state.wf.ts";\n`,
  "lib/more.ts": `export const more = "more";\n`,
  "lib/all.ts": `export const all: string = "all";\n`,
  "lib/ns.ts": `export const deep = "deep";\n`,
  "lib/types.ts": `export type Kind = "a";\n`,
  "lib/state.wf.ts": "export const count = $state(3)\n",
  "lib/word.ts": `export const load = async () => (await import("./deep/word.ts")).word;\n`,
  "lib/deep/word.ts": `export const word = "found";\n`,
  "lib/parts.ts": `import Listed from "./Listed.wf";\nexport const parts = { Listed };\n`,
  "lib/Named.wf": styled("named", "rgb(1, 0, 0)"),
  "lib/Listed.wf": styled("listed", "rgb(2, 0, 0)"),
  "lib/Late.wf": styled("lately", "rgb(3, 0, 0)"),
  "lib/Later.wf": styled("latest", "rgb(4, 0, 0)"),
};

let dir, server, proxy, browser, base;
const missing = [];
const write = (to, text) => {
  mkdirSync(dirname(join(dir, "app", to)), { recursive: true });
  writeFileSync(join(dir, "app", to), text);
};
const build = (out, ...args) => spawnSync(wf, ["kit", "build", join(dir, "app"), "--out", join(dir, out), ...args], { encoding: "utf8" });

before(async () => {
  dir = mkdtempSync(join(tmpdir(), "wf-reexport-"));
  for (const [f, t] of Object.entries(files)) write(f, t);
  const r = build("dist");
  assert.equal(r.status, 0, r.stderr);
  let log = "";
  server = spawn(process.execPath, [join(dir, "dist/server/node.js")], { env: { ...process.env, PORT: String(PORT) }, stdio: ["ignore", "pipe", "pipe"] });
  server.stderr.on("data", (d) => { log += d; });
  for (let i = 0; ; i++) {
    if (await fetch(`http://127.0.0.1:${PORT}/other`).catch(() => null)) break;
    assert.ok(i < 100 && server.exitCode === null, `the server does not start\n${log}`);
    await new Promise((r) => setTimeout(r, 50));
  }
  // Between the browser and the server: what is not found.
  proxy = createServer(async (req, res) => {
    const r = await fetch(`http://127.0.0.1:${PORT}${req.url}`, { headers: { accept: req.headers.accept ?? "*/*" } });
    if (r.status >= 400 && req.url !== "/favicon.ico") missing.push(`${r.status} ${req.url}`);
    res.writeHead(r.status, { "content-type": r.headers.get("content-type") ?? "" });
    res.end(Buffer.from(await r.arrayBuffer()));
  });
  await new Promise((r) => proxy.listen(0, "127.0.0.1", r));
  base = `http://127.0.0.1:${proxy.address().port}`;
  if (!skip) browser = await launch(mkdtempSync(join(tmpdir(), "wf-reexport-chrome-")));
});
after(() => {
  browser?.close();
  proxy?.close();
  server?.kill();
});

test("the server renders what is exported again", async () => {
  const html = (await (await fetch(base + "/")).text()).replace(/<!--[^]*?-->/g, "");
  assert.match(html, /<h1>more all deep 3<\/h1>/);
  assert.match(html, /<p class="named[^"]*">named<\/p>/);
  assert.match(html, /<p class="listed[^"]*">listed<\/p>/);
  assert.doesNotMatch(html, /onclick/, "a handler in {...props} is no attribute");
});

test("in the browser: each module is found, handlers run, components have their styles", { skip }, async () => {
  const ev = await browser.open(base + "/");
  const until = async (expr) => {
    for (let i = 0; i < 200; i++) {
      if (await ev(`!!(${expr})`)) return;
      await new Promise((r) => setTimeout(r, 25));
    }
    assert.fail(`never: ${expr}\nmissing: ${missing}\n${await ev("document.body.innerHTML")}`);
  };
  const color = (s) => ev(`getComputedStyle(document.querySelector("${s}")).color`);
  // (Until the page has started: clicks are kept and given to the components.)
  await ev(`(document.querySelector(".spread").click(), 1)`);
  await until(`document.querySelector(".spread").textContent === "1"`);
  assert.equal(await color(".named"), "rgb(1, 0, 0)");
  assert.equal(await color(".listed"), "rgb(2, 0, 0)");
  for (const [button, p, rgb] of [[".late", ".lately", "rgb(3, 0, 0)"], [".later", ".latest", "rgb(4, 0, 0)"]]) {
    await ev(`(document.querySelector("${button}").click(), 1)`);
    await until(`document.querySelector("${p}")`);
    assert.equal(await color(p), rgb);
  }
  await ev(`(document.querySelector(".word").click(), 1)`);
  await until(`document.querySelector(".word").textContent === "found"`);
  assert.deepEqual(missing, []);
});

test("the styles go to the pages that can show the components", async () => {
  const css = async (path) => {
    const html = await (await fetch(base + path)).text();
    const inline = [...html.matchAll(/<style[^>]*>([^]*?)<\/style>/g)].map((m) => m[1]).join("");
    const linked = await Promise.all([...html.matchAll(/<link rel="stylesheet" href="([^"]+)"/g)].map(async (m) => (await fetch(base + m[1])).text()));
    return inline + linked.join("");
  };
  const home = await css("/");
  for (const c of ["named", "listed", "lately", "latest"]) assert.match(home, new RegExp(`\\.${c}\\b`), c);
  assert.doesNotMatch(await css("/other"), /\.(named|listed|lately|latest)\b/);
});

test("the output names no source file", () => {
  // No specifier of a source file is left, on either side.
  for (const side of ["server/app", "client/_wf/app"]) {
    const at = join(dir, "dist", side);
    for (const f of readdirSync(at, { recursive: true }).filter((f) => f.endsWith(".js"))) {
      assert.doesNotMatch(readFileSync(join(at, f), "utf8"), /(from\s*|import\s*\(\s*)["'`]\.[^"'`]*\.(ts|wf)["'`]/, `${side}/${f}`);
    }
  }
});

test("a server-only module exported again to the browser stops the build", () => {
  write("lib/db.server.ts", `export const secret = "s";\n`);
  write("lib/leak.ts", `export { secret } from "./db.server.ts";\n`);
  const r = build("leak");
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /lib\/leak\.ts[^]*server-only \.\/db\.server\.ts/);
});
