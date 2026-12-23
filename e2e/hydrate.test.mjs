// Hydration: every example is rendered by its server build, then taken over by
// its client build (each engine). The test checks that no element is
// re-created, nothing mismatched, the text equals a fresh client render, and
// clicking each button does the same as on a freshly rendered copy.
import { test, before, describe } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const runtime = join(root, "packages/runtime/src/index.ts");
const serverRuntime = join(root, "packages/runtime/src/server.ts");
const wf = join(root, "target/debug/wingfold");
const files = ["Counter", "Reorder", "Filter", "Tasks", "Twin", "Board", "Ledger", "Roster", "TodoItem", "TodoList", "Loader", "Theme", "ThemeLabel", "ClassToggle"];
const sources = [...files.map((f) => join(root, "examples", f + ".wf")), join(root, "examples/todos.wf.ts")];
const props = { TodoItem: { todo: { id: 1, title: "Milk <2 bottles>", done: true } } };
// Share state through a .wf.ts module, so clicks would leak between the two copies.
const noClicks = new Set(["TodoItem", "TodoList"]);

let $;
before(async () => {
  const dom = new JSDOM("<!doctype html><body></body>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtime);
});

const ssrOut = mkdtempSync(join(tmpdir(), "wf-ssr-"));
execFileSync(wf, ["build", ...sources, "--out", ssrOut, "--runtime", serverRuntime, "--ssr"], { stdio: "pipe" });

const normalize = (el) => el.textContent.replace(/\s+/g, " ").trim();

for (const engine of ["dynamic-js", "static-js", "wasm"]) {
  describe(`hydration, ${engine}`, () => {
    const out = mkdtempSync(join(tmpdir(), `wf-hyd-${engine}-`));
    execFileSync(wf, ["build", ...sources, "--out", out, "--runtime", runtime, `--${engine}`], { stdio: "pipe" });

    for (const name of files) {
      test(name, async () => {
        const { default: render } = await import(join(ssrOut, name + ".js"));
        const { default: Comp } = await import(join(out, name + ".js"));
        const p = props[name] ?? {};
        document.body.innerHTML = "";
        const target = document.createElement("div");
        const fresh = document.createElement("div");
        document.body.append(target, fresh);
        target.innerHTML = "<!--[-->" + render(p) + "<!--]-->";
        const before = [...target.querySelectorAll("*")];

        const warnings = [];
        const warn = console.warn;
        console.warn = (m) => warnings.push(m);
        try {
          $.hydrate(Comp, target, p);
        } finally {
          console.warn = warn;
        }
        assert.deepEqual(warnings, [], "the server HTML matched");
        const after = [...target.querySelectorAll("*")];
        assert.equal(after.length, before.length);
        assert.ok(after.every((el, i) => el === before[i]), "every element is the server's, in place");

        $.mount(Comp, fresh, p);
        assert.equal(normalize(target), normalize(fresh), "same text as a fresh render");
        if (noClicks.has(name)) return;
        const count = target.querySelectorAll("button").length;
        for (let i = 0; i < count; i++) {
          for (const el of [target, fresh]) el.querySelectorAll("button")[i].dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
          await new Promise((r) => setTimeout(r, 0));
          assert.equal(normalize(target), normalize(fresh), `after clicking button ${i}`);
        }
      });
    }
  });
}
