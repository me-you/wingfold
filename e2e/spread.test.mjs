// `{...obj}` on an element: functions named `on…` are handlers, not attributes. They follow the
// object (another handler, none), and what is written later on the element wins.
import { before, describe, test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const runtime = join(root, "packages/runtime/src/index.ts");
const build = (rt, ...flags) => {
  const out = mkdtempSync(join(tmpdir(), "wf-spread-"));
  execFileSync(wf, ["build", join(root, "e2e/event-fixtures/Spread.wf"), "--out", out, "--runtime", rt, ...flags], { stdio: "pipe" });
  return import(join(out, "Spread.js"));
};

let $;
before(async () => {
  const dom = new JSDOM("<!doctype html><body></body>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtime);
});

for (const engine of ["auto", "dynamic-js", "static-js"]) for (const hydrated of [false, true]) {
  describe(`${engine}${hydrated ? ", hydrated" : ""}`, () => {
    async function shown() {
      const seen = [];
      const props = { see: (w) => seen.push(w) };
      const { default: Spread } = await build(runtime, `--${engine}`);
      const target = document.createElement("div");
      document.body.replaceChildren(target);
      if (hydrated) {
        const { default: render } = await build(join(root, "packages/runtime/src/server.ts"), "--ssr");
        const html = render(props);
        assert.doesNotMatch(html, /onclick|onfocus|=>/, "no code in the server's HTML");
        target.innerHTML = "<!--[-->" + html + "<!--]-->";
        $.hydrate(Spread, target, props);
      } else $.mount(Spread, target, props);
      const q = (s) => target.querySelector(s);
      return { seen, q, target, click: (s) => q(s).dispatchEvent(new window.MouseEvent("click", { bubbles: true })), n: () => q("output").textContent };
    }

    test("a handler of the object runs, and is no attribute", async () => {
      const { q, click, n, seen, target } = await shown();
      click(".fixed");
      click(".fixed");
      assert.equal(n(), "2");
      assert.equal(q(".fixed").getAttribute("title"), "fixed");
      assert.doesNotMatch(target.innerHTML, /onclick|onfocus/);
      q(".moving").dispatchEvent(new window.Event("focus"));
      assert.deepEqual(seen, ["focus"], "one that does not bubble");
    });

    test("it follows the object: another handler, none, and one again", async () => {
      const { q, click, n, seen } = await shown();
      click(".ten");
      assert.equal(q(".moving").dataset.kind, "ten");
      click(".moving");
      assert.equal(n(), "10");
      q(".moving").dispatchEvent(new window.Event("focus"));
      assert.deepEqual(seen, [], "onfocus is gone");
      click(".none");
      click(".moving");
      assert.equal(n(), "10");
      click(".add");
      click(".moving");
      assert.equal(n(), "11");
    });

    test("what is written later on the element wins", async () => {
      const { click, n, seen } = await shown();
      click(".later");
      assert.deepEqual([seen.splice(0), n()], [["own"], "0"]);
      click(".earlier");
      assert.deepEqual([seen.splice(0), n()], [[], "1"]);
      click(".none");
      click(".later");
      click(".earlier");
      assert.deepEqual([seen.splice(0), n()], [["own", "under"], "1"], "the object has none: the one before it");
      click(".add");
      click(".later");
      click(".earlier");
      assert.deepEqual([seen, n()], [["own"], "2"], "a handler that comes back does not take the later one's place");
    });
  });
}
