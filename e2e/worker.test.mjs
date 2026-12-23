// `<script worker>` in Chrome (skipped when there is no Chrome; set CHROME_BIN).
// Every example is built twice with --wasm: as written, and with `worker` added.
// Both copies are mounted side by side and get the same random operations;
// after each one (and the Worker's answer) their HTML must be the same.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromeSkip, launch, bundleRuntime } from "./cdp.mjs";

const root = resolve(import.meta.dirname, "..");
const skip = chromeSkip();
const components = ["Counter", "Reorder", "TodoList", "Filter", "Tasks", "Twin", "Board", "Ledger", "Roster", "Sorter", "Theme", "Rows", "ClassToggle", "Focus"];
const steps = Number(process.env.STEPS ?? 60);

let server, port, browser, out;

before(async () => {
  if (skip) return;
  out = mkdtempSync(join(tmpdir(), "wingfold-worker-"));
  const wf = join(root, "target/debug/wingfold");
  const srcs = readdirSync(join(root, "examples")).filter((f) => f.endsWith(".wf") || f.endsWith(".wf.ts"));
  for (const kind of ["main", "worker"]) {
    const src = join(out, "src-" + kind);
    mkdirSync(src);
    for (const f of srcs) {
      let text = readFileSync(join(root, "examples", f), "utf8");
      if (kind === "worker") text = text.replace('<script lang="ts">', '<script lang="ts" worker>');
      writeFileSync(join(src, f), text);
    }
    execFileSync(wf, ["build", ...srcs.map((f) => join(src, f)), "--out", join(out, kind), "--runtime", "/rt/index.js", "--wasm"], { stdio: "pipe" });
  }
  bundleRuntime(root, join(out, "rt"), execFileSync);
  writeFileSync(
    join(out, "index.html"),
    `<!doctype html><body><div id="a"></div><div id="b"></div><script type="module">
import * as $ from "/rt/index.js";
window.$ = $;
window.ready = true;
</script>`,
  );
  server = createServer((req, res) => {
    const page = req.url === "/" || req.url === "/csp";
    const path = join(out, page ? "index.html" : req.url.slice(1));
    if (!existsSync(path)) return res.writeHead(404).end();
    const type = path.endsWith(".js") ? "text/javascript" : path.endsWith(".wasm") ? "application/wasm" : "text/html";
    const headers = { "Content-Type": type };
    // No workers allowed: `worker` components stay on the main thread.
    if (req.url === "/csp") headers["Content-Security-Policy"] = "worker-src 'none'";
    res.writeHead(200, headers).end(readFileSync(path));
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  port = server.address().port;
  browser = await launch(out);
});

after(() => {
  browser?.close();
  server?.close();
});

// Runs in the page: mounts both copies, then applies the same seeded random operations to both.
const scenario = (name, steps, seed) => `(async () => {
  const [A, B] = await Promise.all([import("/main/${name}.js"), import("/worker/${name}.js")]);
  const a = document.getElementById("a"), b = document.getElementById("b");
  a.replaceChildren(); b.replaceChildren();
  $.mount(A.default, a);
  $.mount(B.default, b);
  let s = ${seed};
  const rand = (n) => ((s = (s * 1103515245 + 12345) >>> 0) % n);
  const words = ["", "a", "Buy milk", "zz", "Read a book", "42", "b c"];
  // The scope class is a hash of the file's path, which differs between the two copies.
  const html = (el) => el.innerHTML.replace(/wf-[0-9a-f]{6}/g, "wf-x");
  // A task first: async handlers (await fetch…) send their writes after it.
  const tick = () => new Promise((r) => setTimeout(r, 0));
  const settle = async () => { await tick(); await $.worker_settled(); await tick(); };
  await settle();
  const log = [];
  for (let i = 0; i < ${steps}; i++) {
    const targets = (el) => [...el.querySelectorAll("button, input, select")];
    const ta = targets(a), tb = targets(b);
    if (ta.length !== tb.length) return { step: i, log, why: "different controls", a: html(a), b: html(b) };
    if (!ta.length) break;
    const k = rand(ta.length);
    const word = words[rand(words.length)];
    const opt = rand(1000);
    for (const t of [ta[k], tb[k]]) {
      if (t.tagName === "BUTTON" || t.type === "checkbox" || t.type === "radio") t.click();
      else if (t.tagName === "SELECT") { t.selectedIndex = opt % Math.max(t.options.length, 1); t.dispatchEvent(new Event("change", { bubbles: true })); }
      else { t.value = word; t.dispatchEvent(new Event("input", { bubbles: true })); }
    }
    log.push(ta[k].tagName + "." + (ta[k].className || ta[k].type || ""));
    await settle();
    if (html(a) !== html(b)) return { step: i, log, a: html(a), b: html(b) };
  }
  return { ok: true, html: html(a).length };
})()`;

for (const name of components) {
  test(`${name}: the Worker copy shows the same HTML after every operation`, { skip }, async () => {
    const evaluate = await browser.open(`http://127.0.0.1:${port}/`);
    for (const seed of [1, 2, 3]) {
      const r = await evaluate(scenario(name, steps, seed));
      assert.ok(r.ok, `seed ${seed}, step ${r.step} (${r.log?.slice(-5).join(" → ")}): ${r.why ?? "HTML differs"}\nmain:   ${r.a}\nworker: ${r.b}`);
    }
  });
}

test("the instances really run in the Worker", { skip }, async () => {
  const evaluate = await browser.open(`http://127.0.0.1:${port}/`);
  const moved = await evaluate(`(async () => {
    const B = await import("/worker/Counter.js");
    const b = document.getElementById("b");
    $.mount(B.default, b);
    await new Promise((r) => setTimeout(r, 200)); // the Worker loads the module
    b.querySelector("button").click();
    const before = b.querySelector("button").textContent;
    await $.worker_settled();
    return { before, after: b.querySelector("button").textContent };
  })()`);
  // Moved to the Worker: right after the click the text is still the old one, the answer brings the new one.
  assert.notEqual(moved.before, moved.after);
  assert.match(moved.after, /1/);
});

test("a policy without workers: the component runs on the main thread, as without `worker`", { skip }, async () => {
  const evaluate = await browser.open(`http://127.0.0.1:${port}/csp`);
  const r = await evaluate(`(async () => {
    const B = await import("/worker/Counter.js");
    const b = document.getElementById("b");
    $.mount(B.default, b);
    await new Promise((r) => setTimeout(r, 200));
    b.querySelector("button").click();
    return b.querySelector("button").textContent; // updated at once: no Worker in between
  })()`);
  assert.match(r, /1/);
});
