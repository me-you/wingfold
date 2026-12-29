// Handlers in templates (`event` in packages/runtime/src/index.ts): events that do not bubble
// reach the element they are written on, and `currentTarget` is that element, in every engine.
import { after, before, describe, test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { JSDOM } from "jsdom";
import { bundleRuntime, chromeSkip, launch } from "./cdp.mjs";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const runtime = join(root, "packages/runtime/src/index.ts");
const serverRuntime = join(root, "packages/runtime/src/server.ts");
const fixtures = ["Events", "Edit", "Ready"].map((f) => join(root, "e2e/event-fixtures", f + ".wf"));
const engines = ["dynamic-js", "static-js", "wasm"];
const build = (out, rt, ...flags) => (execFileSync(wf, ["build", ...fixtures, "--out", out, "--runtime", rt, ...flags], { stdio: "pipe" }), out);

let $;
before(async () => {
  const dom = new JSDOM("<!doctype html><body></body>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtime);
});

const ssr = build(mkdtempSync(join(tmpdir(), "wf-events-ssr-")), serverRuntime, "--ssr");
const fire = (el, type, init) => el.dispatchEvent(new window.Event(type, init));
const bubbling = { bubbles: true, cancelable: true };

for (const engine of engines) for (const hydrated of [false, true]) {
  describe(`${engine}${hydrated ? ", hydrated" : ""}`, () => {
    const out = build(mkdtempSync(join(tmpdir(), `wf-events-${engine}-`)), runtime, `--${engine}`);
    async function shown(see = () => {}) {
      const { default: Events } = await import(join(out, "Events.js"));
      const target = document.createElement("div");
      document.body.replaceChildren(target);
      if (hydrated) {
        const { default: render } = await import(join(ssr, "Events.js"));
        target.innerHTML = "<!--[-->" + render({ see }) + "<!--]-->";
        const button = target.querySelector("button");
        $.hydrate(Events, target, { see });
        assert.equal(target.querySelector("button"), button, "the server's elements");
      } else $.mount(Events, target, { see });
      return { q: (s) => target.querySelector(s), out: () => target.querySelector("output").textContent };
    }

    test("events that do not bubble call the handler once and show the change", async () => {
      const { q, out } = await shown();
      let n = 0;
      for (const [el, ...types] of [["dialog", "close", "cancel"], ["img", "load", "error"], [".field", "focus", "blur"], [".box", "scroll"], ["x-item", "ping"]]) {
        for (const type of types) {
          fire(q(el), type);
          assert.equal(out(), `${++n}/0`, type);
        }
      }
      // A custom event that does bubble, too.
      fire(q("x-item"), "ping", { bubbles: true });
      assert.equal(out(), `${++n}/0`);
    });

    test("a parent's onfocus is not called by a child's focus", async () => {
      const { q, out } = await shown();
      fire(q(".field"), "focus");
      assert.equal(out(), "1/0");
      fire(q("section"), "focus");
      assert.equal(out(), "1/1");
    });

    test("inside {#if} and {#each}, also for blocks made again", async () => {
      const { q, out } = await shown();
      fire(q(".inner"), "focus");
      fire(q(".toggle"), "click", bubbling);
      assert.equal(q(".inner"), null);
      fire(q(".toggle"), "click", bubbling);
      fire(q(".inner"), "focus");
      assert.equal(out(), "2/0");
      fire(q("li:last-child"), "pointerenter");
      assert.equal(q("ul").textContent, "01");
    });

    test("currentTarget is the element with the handler, target the one the event is for", async () => {
      const seen = [];
      const { q } = await shown((e, who) => seen.push([who, e.type, e.target, e.currentTarget]));
      fire(q(".see b"), "click", bubbling);
      fire(q(".see"), "mouseenter");
      assert.deepEqual(seen, [
        ["button", "click", q(".see b"), q(".see")],
        ["section", "click", q(".see b"), q("section")],
        ["button", "mouseenter", q(".see"), q(".see")],
      ]);
    });

    test("stopPropagation() keeps the parent's handler from running", async () => {
      const seen = [];
      const { q } = await shown((e, who) => (seen.push(who), e.stopPropagation()));
      fire(q(".see b"), "click", bubbling);
      assert.deepEqual(seen, ["button"]);
    });
  });
}

/** Runs `fn` and returns the errors event listeners threw (jsdom reports them on the window). */
function thrown(fn) {
  const errors = [];
  const on = (e) => (e.preventDefault(), errors.push(e.error.message));
  window.addEventListener("error", on);
  try {
    fn();
  } finally {
    window.removeEventListener("error", on);
  }
  return errors;
}

test("a handler that throws leaves no currentTarget behind", () => {
  for (const type of ["click", "close"]) {
    const el = document.body.appendChild(document.createElement("div"));
    $.event(el, type, () => () => { throw new Error(type); });
    const ev = new window.Event(type, { bubbles: true });
    assert.deepEqual(thrown(() => el.dispatchEvent(ev)), [type]);
    assert.equal(Object.hasOwn(ev, "currentTarget"), false);
    assert.equal(ev.currentTarget, null, "as after any dispatch");
    el.remove();
  }
});

test("registering again replaces the handler", () => {
  for (const type of ["click", "close"]) {
    const el = document.body.appendChild(document.createElement("div"));
    const calls = [];
    $.event(el, type, () => () => calls.push("first"));
    $.event(el, type, () => () => calls.push("second"));
    fire(el, type, bubbling);
    assert.deepEqual(calls, ["second"], type);
    $.event(el, type, () => undefined);
    fire(el, type, bubbling);
    assert.deepEqual(calls, ["second"], "no handler (an optional prop)");
    el.remove();
  }
});

// What only a browser does: real focus, `close` and `load`, and `blur` in the middle of an update.
describe("in Chrome", { skip: chromeSkip() }, () => {
  let server, browser, base;
  before(async () => {
    const dir = mkdtempSync(join(tmpdir(), "wf-events-chrome-"));
    bundleRuntime(root, join(dir, "rt"), execFileSync);
    for (const e of engines) build(join(dir, e), "../rt/index.js", `--${e}`);
    const types = { ".js": "text/javascript", ".wasm": "application/wasm" };
    server = createServer((req, res) => {
      const { pathname, searchParams } = new URL(req.url, "http://x");
      const file = join(dir, pathname);
      if (pathname !== "/" && existsSync(file)) return res.writeHead(200, { "content-type": types[extname(file)] ?? "text/plain" }).end(readFileSync(file));
      if (pathname !== "/") return res.writeHead(404).end();
      res.writeHead(200, { "content-type": "text/html" }).end(`<!doctype html><body><script type="module">
        import * as $ from "/rt/index.js";
        import C from "/${searchParams.get("e")}/${searchParams.get("c")}.js";
        window.errors = [];
        window.names = [];
        addEventListener("error", (e) => errors.push(e.message));
        addEventListener("unhandledrejection", (e) => errors.push(String(e.reason)));
        window.q = (s) => document.querySelector(s);
        window.later = () => new Promise((r) => setTimeout(r, 100));
        customElements.define("x-ready", class extends HTMLElement {
          connectedCallback() { names.push(this.getAttribute("name")); this.dispatchEvent(new Event("ready")); }
        });
        $.mount(C, document.body, { see() {}, ran: (n) => (window.runs = n) });
        window.ready = true;
      </script></body>`);
    }).listen(0);
    await new Promise((r) => server.on("listening", r));
    base = `http://127.0.0.1:${server.address().port}`;
    browser = await launch(dir);
  });
  after(() => (browser?.close(), server?.close()));

  for (const engine of engines) {
    test(`${engine}: a dialog, an image and a field`, async () => {
      const run = await browser.open(`${base}/?e=${engine}&c=Events`);
      // The events of an image take as long as its request: waits for them, then for calls too many.
      const out = (expected) => run(`(async () => {
        for (let i = 0; i < 50 && q("output").textContent !== "${expected}"; i++) await later();
        await later();
        return q("output").textContent;
      })()`);
      await run(`q("dialog").showModal(), q("dialog").close()`);
      assert.equal(await out("1/0"), "1/0", "close");
      await run(`q("img").src = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg'/>"`);
      assert.equal(await out("2/0"), "2/0", "load");
      await run(`q("img").src = "/missing.png"`);
      assert.equal(await out("3/0"), "3/0", "error");
      await run(`q(".field").focus(), q(".field").blur()`);
      assert.equal(await out("5/0"), "5/0", "focus, blur");
      assert.deepEqual(await run("errors"), []);
    });

    /** The Edit page after `code`: its output, the rows' ids, and errors. */
    async function edited(code) {
      const run = await browser.open(`${base}/?e=${engine}&c=Edit`);
      return await run(`later().then(() => { ${code}; return later(); }).then(() => ({
        out: q("output").textContent, ids: [...document.querySelectorAll("li input")].map((e) => e.id), edit: !!q("#edit"), runs, errors,
      }))`);
    }

    test(`${engine}: focus from an $effect calls onfocus, and the effect does not depend on what it reads`, async () => {
      const before = await edited("");
      assert.deepEqual([before.out, before.runs], ["3/0/1", 1]);
      const after = await edited(`q(".bump").click()`);
      assert.deepEqual([after.out, after.runs, after.errors], ["3/0/2", 1, []]);
    });

    test(`${engine}: an update that takes away the focused field is finished, without its onblur`, async () => {
      for (const id of ["r2", "edit"]) {
        assert.deepEqual(await edited(`q("#${id}").focus(); q(".drop").click()`), { out: "2/0/1", ids: ["r1", "r3"], edit: false, runs: 1, errors: [] }, id);
      }
    });

    test(`${engine}: an update that moves the focused field is finished before its onblur`, async () => {
      for (const id of ["r1", "r2", "r3"]) {
        const { out, ids, errors } = await edited(`q("#${id}").focus(); q(".flip").click()`);
        // Which rows move (and so lose focus) is up to the runtime.
        const added = out === "4/1/1" ? ["r11"] : [];
        assert.deepEqual([out, ids, errors], [added.length ? out : "3/0/1", ["r3", "r2", "r1", ...added], []], id);
      }
    });

    test(`${engine}: a custom element's event as it is placed, in {#if} and {#each}`, async () => {
      const run = await browser.open(`${base}/?e=${engine}&c=Ready`);
      const after = (code) => run(`(() => { ${code}; return later(); })().then(() => [q("output").textContent, [...document.querySelectorAll("li")].map((e) => e.textContent), errors])`);
      assert.deepEqual(await after(""), ["0", ["1"], []]);
      assert.deepEqual(await after(`q(".open").click()`), ["1", ["1"], []]);
      assert.deepEqual(await after(`q(".open").click(); q(".open").click()`), ["2", ["1"], []]);
      assert.deepEqual(await after(`q(".add").click()`), ["2", ["1", "1"], []]);
      const [shown, rows, errors] = await after(`q(".swap").click()`);
      // A kept row that is moved is placed again, and says so again: whether it moves is up to the runtime.
      assert.deepEqual([shown, rows.slice(0, 2), rows.length, errors], ["2", ["1", "1"], 3, []]);
      assert.equal(await run(`names.every((n) => n === "a")`), true, "its attributes are there by then");
    });
  }
});
