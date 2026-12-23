// Lists the WASM module builds itself (keyed `{#each}` over a state array):
// random edits give the same page as the JS engine, long lists go through in
// several batches, and server-rendered rows are taken over in place.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const runtime = join(root, "packages/runtime/src/index.ts");
const serverRuntime = join(root, "packages/runtime/src/server.ts");
const wf = join(root, "target/debug/wingfold");
const src = mkdtempSync(join(tmpdir(), "wf-lists-src-"));

// A list longer than the command lanes hold (16 Ki words, 4 Ki numbers).
const ROWS = 3000;
const rows = Array.from({ length: ROWS }, (_, i) => `{ id: ${i + 1}, v: ${(i * 7) % 11} }`).join(", ");
writeFileSync(
  join(src, "Big.wf"),
  `<script lang="ts">
  interface R {
    id: i32
    v: i32
  }
  let rows = $state<R[]>([${rows}])
  function clear() {
    rows = []
  }
  function flip() {
    rows.sort((a, b) => b.id - a.id)
  }
  function bump() {
    rows[1].v = rows[1].v + 100
  }
</script>

<button class="clear" onclick={clear}>clear</button>
<button class="flip" onclick={flip}>flip</button>
<button class="bump" onclick={bump}>bump</button>
<ul>{#each rows as r (r.id)}<li class={r.v > 5 ? "hi" : ""}>{r.id}: {r.v}</li>{/each}</ul>
`,
);
writeFileSync(join(src, "Lists.wf"), readFileSync(join(import.meta.dirname, "list-fixtures/Lists.wf")));
const sources = ["Lists.wf", "Big.wf"].map((f) => join(src, f));
const out = {};
for (const engine of ["wasm", "static-js"]) {
  out[engine] = mkdtempSync(join(tmpdir(), `wf-lists-${engine}-`));
  execFileSync(wf, ["build", ...sources, "--out", out[engine], "--runtime", runtime, `--${engine}`], { stdio: "pipe" });
}
const ssr = mkdtempSync(join(tmpdir(), "wf-lists-ssr-"));
execFileSync(wf, ["build", ...sources, "--out", ssr, "--runtime", serverRuntime, "--ssr"], { stdio: "pipe" });

let $;
before(async () => {
  const dom = new JSDOM("<!doctype html><body></body>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtime);
});

const html = (el) => el.innerHTML.replace(/<!--.*?-->/g, "");
const tick = () => new Promise((r) => setTimeout(r, 0));
const click = (el, cls) => el.querySelector("button." + cls).dispatchEvent(new window.MouseEvent("click", { bubbles: true }));

test("the module builds the lists", () => {
  const js = readFileSync(join(out.wasm, "Lists.js"), "utf8");
  assert.equal(js.match(/\$engine\.wasm_node\(\$i, \d+, \$e\d+, 1\)/g)?.length, 5, js);
  assert.doesNotMatch(js, /each_engine/);
});

for (const seed of [1, 2, 3]) {
  test(`random edits, seed ${seed}: the same page as the JS engine`, async () => {
    const { default: A } = await import(join(out.wasm, "Lists.js"));
    const { default: B } = await import(join(out["static-js"], "Lists.js"));
    document.body.innerHTML = "";
    const a = document.createElement("div");
    const b = document.createElement("div");
    document.body.append(a, b);
    $.mount(A, a);
    $.mount(B, b);
    await tick();
    let s = seed;
    const rnd = () => (s = (s * 1103515245 + 12345) >>> 0) / 2 ** 32;
    const input = (el, cls, v) => {
      const i = el.querySelector("input." + cls);
      i.value = String(v);
      i.dispatchEvent(new window.Event("input", { bubbles: true }));
    };
    for (let step = 0; step < 1500; step++) {
      const op = Math.floor(rnd() * 11);
      const x = Math.floor(rnd() * 1000);
      for (const el of [a, b]) {
        // Now and then a row's own button (its handler gets the row's key).
        const rm = el.querySelectorAll("button.rm");
        if (op === 10 && rm.length) rm[x % rm.length].dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
        input(el, "op", op);
        input(el, "x", x);
        click(el, "go");
      }
      await tick();
      assert.equal(html(a), html(b), `step ${step} (op ${op}, x ${x})`);
    }
  });
}

test("a list longer than the lanes: built, reordered, written and removed", async () => {
  const { default: A } = await import(join(out.wasm, "Big.js"));
  const { default: B } = await import(join(out["static-js"], "Big.js"));
  document.body.innerHTML = "";
  const a = document.createElement("div");
  const b = document.createElement("div");
  document.body.append(a, b);
  $.mount(A, a);
  $.mount(B, b);
  await tick();
  assert.equal(a.querySelectorAll("li").length, ROWS);
  assert.equal(html(a), html(b));
  for (const cls of ["flip", "bump", "flip", "clear"]) {
    click(a, cls);
    click(b, cls);
    await tick();
    assert.equal(html(a), html(b), cls);
  }
  assert.equal(a.querySelectorAll("li").length, 0);
});

test("hydration: the server's rows are taken over, then edited", async () => {
  const { default: render } = await import(join(ssr, "Big.js"));
  const { default: A } = await import(join(out.wasm, "Big.js"));
  const { default: B } = await import(join(out["static-js"], "Big.js"));
  document.body.innerHTML = "";
  const target = document.createElement("div");
  const fresh = document.createElement("div");
  document.body.append(target, fresh);
  target.innerHTML = "<!--[-->" + render({}) + "<!--]-->";
  const before = [...target.querySelectorAll("*")];
  const warnings = [];
  const warn = console.warn;
  console.warn = (m) => warnings.push(m);
  try {
    $.hydrate(A, target, {});
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(warnings, []);
  const after = [...target.querySelectorAll("*")];
  assert.equal(after.length, before.length);
  assert.ok(after.every((el, i) => el === before[i]), "every element is the server's, in place");
  $.mount(B, fresh);
  await tick();
  assert.equal(html(target), html(fresh));
  for (const cls of ["bump", "flip", "clear"]) {
    click(target, cls);
    click(fresh, cls);
    await tick();
    assert.equal(html(target), html(fresh), cls);
  }
});
