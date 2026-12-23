// Wingfold's WebAssembly components write their DOM changes in the ByteMod command format.
// The Rust side takes the format's values from the bytemod-proto crate; the runtime keeps its
// own small copy (packages/runtime/src/ops.ts) to stay light. These tests check that copy against
// @bytemod/applier, and validate every batch real components write with ByteMod's own applier.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";
import { Applier, MAGIC, Op as BM, VERSION } from "@bytemod/applier";

const root = resolve(import.meta.dirname, "..");
const runtimePath = join(root, "packages/runtime/src/index.ts");
const ops = await import(join(root, "packages/runtime/src/ops.ts"));

test("the runtime's command values are ByteMod's", () => {
  assert.equal(ops.MAGIC, MAGIC);
  assert.equal(ops.FORMAT_VERSION, VERSION);
  assert.equal(ops.HEADER_WORDS, 3);
  for (const name of ["SetText", "SetTextNum", "SetAttr", "SetTextBool", "SetAttrNum", "SetAttrBool"]) {
    assert.equal(ops.Op[name], BM[name], name);
  }
  // User-defined operations (SPEC.md 3.2.1): a code in 0xC0–0xEF, the argument count in bits 8–31.
  for (const [name, args] of [["Notify", 1], ["RowChanged", 2], ["ArrayReshaped", 1], ["Place", 2], ["Event", 3], ["EventKey", 4], ["Drop", 3]]) {
    const head = ops.Op[name];
    assert.ok((head & 0xff) >= 0xc0 && (head & 0xff) <= 0xef, name);
    assert.equal(head >>> 8, args, name);
  }
});

test("every batch the WebAssembly components write passes ByteMod's validation", async () => {
  const dom = new JSDOM("<!doctype html><html><head></head><body></body></html>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;

  // Keep a copy of each batch before the runtime clears it.
  const batches = [];
  const instantiate = WebAssembly.instantiate;
  WebAssembly.instantiate = async function (...args) {
    const r = await instantiate.apply(this, args);
    const inst = r instanceof WebAssembly.Instance ? r : r.instance;
    const x = inst.exports;
    const exports = { ...x };
    // One-letter export names (`WasmExports` in the runtime): a memory, h cmd_len, i clear.
    exports.i = () => {
      const n = x.h();
      if (n > 0) {
        const c = new Uint32Array(x.a.buffer, 0, 3 + n).slice();
        c[2] = n; // the word count is not kept in memory (SPEC.md 6)
        batches.push({ cmds: c, nums: new Float64Array(x.a.buffer, 65536, 4096).slice(), exports });
      }
      return x.i();
    };
    const wrapped = { exports };
    return r instanceof WebAssembly.Instance ? wrapped : { ...r, instance: wrapped };
  };

  let $, $engine;
  try {
    const out = mkdtempSync(join(tmpdir(), "wingfold-bytemod-"));
    const names = ["Counter", "Rows", "Ledger", "Board", "Sorter", "Tasks", "Roster"];
    const files = names.map((n) => join(root, "examples", n + ".wf"));
    execFileSync(join(root, "target/debug/wingfold"), ["build", ...files, join(root, "examples/todos.wf.ts"), "--out", out, "--runtime", runtimePath, "--wasm"], { stdio: "pipe" });
    $ = await import(runtimePath);
    $engine = await import(runtimePath.replace("index.ts", "engine.ts"));
    const tick = () => new Promise((r) => setTimeout(r, 5));
    for (const name of names) {
      const { default: C } = await import(join(out, name + ".js"));
      document.body.innerHTML = "";
      const target = document.createElement("div");
      document.body.append(target);
      $.mount(C, target);
      await tick();
      for (const b of target.querySelectorAll("button")) {
        b.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
        $.flush();
        await tick();
      }
    }
  } finally {
    WebAssembly.instantiate = instantiate;
  }

  assert.ok(batches.length > 0, "the components wrote batches");
  const seen = new Set();
  for (const b of batches) {
    // Node IDs and string references point into the component's own tables: stand-ins are enough to
    // validate, except the IDs a template copy takes (they must be free) and the templates themselves.
    const blocks = [...$engine.wasm_modules].find((m) => m.x === b.exports)?.blocks ?? [];
    const applier = new Applier(document.createElement("div"), { strings: Array(4096).fill("a"), templates: blocks.map((t) => t.words) });
    for (let i = 1; i < 4096; i++) applier.nodes[i] = document.createElement("span");
    for (let at = 3; at < b.cmds.length; ) {
      const head = b.cmds[at];
      const code = head & 0xff;
      if (code === BM.CloneTemplate) {
        for (let k = 0; k <= blocks[b.cmds[at + 2]].marks.length; k++) applier.nodes[b.cmds[at + 1] + k] = undefined;
      }
      at += 1 + (code >= 0xc0 && code <= 0xef ? head >>> 8 : code === BM.SetAttr || code === BM.SetAttrNum || code === BM.SetAttrBool ? 3 : code >= 0x12 && code <= 0x14 ? 1 : 2);
    }
    applier.validate({ cmds: b.cmds, nums: b.nums, spans: new Uint32Array(0), text: "" });
    for (let at = 3; at < b.cmds.length; ) {
      const head = b.cmds[at];
      seen.add(head);
      const code = head & 0xff;
      at += 1 + (code >= 0xc0 && code <= 0xef ? head >>> 8 : code === BM.SetAttr || code === BM.SetAttrNum || code === BM.SetAttrBool ? 3 : code >= 0x12 && code <= 0x14 ? 1 : 2);
    }
  }
  assert.ok(seen.has(ops.Op.Notify), "Notify was written");
  assert.ok(seen.has(BM.CloneTemplate) && seen.has(ops.Op.Place), "blocks were built from templates");
  assert.ok([ops.Op.SetText, ops.Op.SetTextNum, ops.Op.SetTextBool].some((h) => seen.has(h)), "text commands were written");
});
