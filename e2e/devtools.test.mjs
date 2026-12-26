// The debug panel (packages/runtime/src/devtools.ts) and the engines: how often each component
// updated, which engine it runs on and why, and the message about Wasm on a small array.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const wf = process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold");
const runtime = join(root, "packages/runtime/src/index.ts");
const names = ["Ranked", "RankedJs", "RankedWasm", "Filled", "Plain"];
const out = mkdtempSync(join(tmpdir(), "wf-devtools-"));
const warnings = [];
const warn = console.warn;
let $, tools;

const build = (dir, ...flags) =>
  execFileSync(wf, ["build", ...names.map((n) => join(root, "e2e/devtools-fixtures", n + ".wf")), "--out", join(out, dir), "--dev", "--runtime", runtime, ...flags], { stdio: "pipe" });

before(async () => {
  const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
  const w = dom.window;
  Object.assign(globalThis, { window: w, document: w.document, location: w.location, sessionStorage: w.sessionStorage, localStorage: w.localStorage });
  globalThis.addEventListener = w.addEventListener.bind(w);
  build("auto");
  build("static-js", "--static-js");
  build("wasm", "--wasm");
  $ = await import(runtime);
  console.warn = (...a) => warnings.push(a.join(" "));
});
after(() => {
  console.warn = warn;
  rmSync(out, { recursive: true, force: true });
});

async function shown(dir, name) {
  const { default: C } = await import(join(out, dir, name + ".js"));
  const host = document.body.appendChild(document.createElement("div"));
  const known = new Set(window.__wf_devtools?.instances().map((i) => i.id));
  const app = $.mount(C, host);
  tools = window.__wf_devtools;
  const { id } = tools.instances().find((i) => !known.has(i.id));
  return {
    app,
    host,
    info: () => tools.instances().find((i) => i.id === id),
    snap: () => tools.snapshot().instances.find((i) => i.id === id),
    click: (q = ".row") => host.querySelector(q).dispatchEvent(new window.MouseEvent("click", { bubbles: true })),
    select: () => {
      tools.select(id);
      const shadow = document.querySelector("[data-wf-devtools]").shadowRoot;
      return { row: shadow.querySelector('.row[aria-current="true"]'), detail: shadow.querySelector(".detail") };
    },
  };
}

for (const [dir, name] of [["auto", "Ranked"], ["auto", "RankedJs"], ["auto", "RankedWasm"], ["static-js", "Ranked"], ["wasm", "Ranked"], ["auto", "Plain"], ["wasm", "Plain"]]) {
  test(`${dir} ${name}: one update per change of the page`, async () => {
    const c = await shown(dir, name);
    assert.equal(c.info().updates, 0, "the first render is not one");
    for (let n = 0; n < 3; n++) c.click();
    assert.equal(c.info().updates, 3);
    assert.equal(c.snap().updates, 3, "the extension's");
    if (name !== "Plain") {
      const text = c.host.textContent;
      c.click(".note");
      assert.equal(c.host.textContent, text);
      assert.equal(c.info().updates, 3, "nothing on the page changed");
      assert.equal(c.info().state.seen, 1);
    }
    assert.match(c.select().row.textContent, /×3/);
  });
}

test("Flash updates shows the updates of WebAssembly components too", async () => {
  const c = await shown("wasm", "Plain");
  const root = document.querySelector("[data-wf-devtools]").shadowRoot;
  const before = root.childElementCount;
  // jsdom has no layout: give the component a box.
  const rects = window.Range.prototype.getClientRects;
  const rect = window.Range.prototype.getBoundingClientRect;
  const box = { left: 1, top: 1, right: 11, bottom: 11, width: 10, height: 10, x: 1, y: 1 };
  window.Range.prototype.getBoundingClientRect = () => box;
  window.Range.prototype.getClientRects = () => [box];
  const own = window.Element.prototype.getBoundingClientRect;
  window.Element.prototype.getBoundingClientRect = () => box;
  try {
    tools.flash(true);
    c.click();
    assert.equal(root.childElementCount, before + 1);
  } finally {
    tools.flash(false);
    window.Range.prototype.getBoundingClientRect = rect;
    window.Range.prototype.getClientRects = rects;
    window.Element.prototype.getBoundingClientRect = own;
  }
});

test("which engine each component runs on, and why", async () => {
  const why = async (dir, name) => {
    const c = await shown(dir, name);
    const { row, detail } = c.select();
    const { engine, engineWhy } = c.info();
    assert.equal(row.querySelector(".tag").textContent, engine, "the label in the tree");
    assert.ok(detail.textContent.includes(engineWhy), "the reason in the detail");
    assert.deepEqual([c.snap().engine, c.snap().engineWhy], [engine, engineWhy], "the extension's");
    return [engine, engineWhy];
  };
  assert.deepEqual(await why("auto", "Ranked"), ["Wasm", "auto → Wasm (sorts an array)"]);
  assert.deepEqual(await why("auto", "RankedJs"), ["static JS", 'static JS (the component sets engine="js")']);
  assert.deepEqual(await why("auto", "RankedWasm"), ["Wasm", 'Wasm (the component sets engine="wasm")']);
  assert.deepEqual(await why("auto", "Plain"), ["JS", "auto → JS (a few values and no engine array: the smallest output)"]);
  assert.deepEqual(await why("static-js", "Ranked"), ["static JS", "static JS (set for the whole build)"]);
  assert.deepEqual(await why("wasm", "Plain"), ["Wasm", "Wasm (set for the whole build)"]);
});

test("Wasm picked for a small array: said once, after a few updates", async () => {
  // The components of the tests above, which updated too little or were told not to.
  warnings.length = 0;
  const c = await shown("auto", "Ranked");
  const mine = () => warnings.filter((w) => w.includes("Wasm was picked"));
  for (let n = 0; n < 4; n++) c.click();
  assert.deepEqual(mine(), [], "the data may still be loading");
  for (let n = 0; n < 10; n++) c.click();
  assert.equal(mine().length, 1);
  assert.ok(mine()[0].endsWith(c.info().engineNote), "the same text for the panel");
  assert.equal(c.snap().engineNote, c.info().engineNote, "and the extension's");
  const { row, detail } = c.select();
  assert.match(row.textContent, /few items/);
  assert.ok(detail.textContent.includes(c.info().engineNote));
  assert.match(mine()[0], /^wingfold: Ranked \(.*Ranked\.wf\): Wasm was picked \(sorts an array\), but its largest array has only 2 items\. .*engine="js"/);
  const again = await shown("auto", "Ranked");
  for (let n = 0; n < 10; n++) again.click();
  assert.equal(mine().length, 1, "once per file");

  const filled = await shown("auto", "Filled");
  filled.click(".fill");
  for (let n = 0; n < 10; n++) filled.click();
  for (const [dir, name] of [["auto", "RankedJs"], ["auto", "RankedWasm"], ["static-js", "Filled"], ["wasm", "Filled"], ["auto", "Plain"]]) {
    const o = await shown(dir, name);
    for (let n = 0; n < 10; n++) o.click();
    assert.equal(o.info().engineNote, null);
  }
  assert.equal(filled.info().engineNote, null);
  assert.equal(mine().length, 1, "enough items, or not picked automatically");
  c.click(".fill");
  assert.equal(c.info().engineNote, null, "the array grew: the panel no longer says so");
  assert.doesNotMatch(c.select().row.textContent, /few items/);
});
