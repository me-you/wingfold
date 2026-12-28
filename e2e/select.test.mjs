// The value of a <select>: its options may come from blocks and components, come later, move or go
// away, and the right one is chosen, in every engine, in the server's HTML and when hydrating.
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
const wf = process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold");
const runtime = join(root, "packages/runtime/src/index.ts");
const fixtures = ["Option", "Selects"].map((f) => join(root, "e2e/select-fixtures", f + ".wf"));
const engines = ["dynamic-js", "static-js", "wasm"];
const build = (out, rt, ...flags) => (execFileSync(wf, ["build", ...fixtures, "--out", out, "--runtime", rt, ...flags], { stdio: "pipe" }), out);

/** Id → the chosen values (as a string: also run in the browser). */
const chosen = (el) => Object.fromEntries([...el.querySelectorAll("select[id]")].map((s) => [s.id, [...s.selectedOptions].map((o) => o.value).join("+")]));
const all = (v) => Object.fromEntries(["bind", "attr", "quoted", "if", "group", "text", "child", "written", "values", "spread"].map((k) => [k, v]));
const start = { ...all("admin"), late: "", unset: "admin", multi: "admin+guest" };
const tick = () => new Promise((r) => setTimeout(r, 5));

let $;
const ssr = build(mkdtempSync(join(tmpdir(), "wf-select-ssr-")), join(root, "packages/runtime/src/server.ts"), "--ssr");
const { select } = await import(join(root, "packages/runtime/src/server.ts"));
const html = async () => (await import(join(ssr, "Selects.js"))).default({});
before(async () => {
  const { window } = new JSDOM("<!doctype html><body></body>");
  globalThis.window = window;
  globalThis.document = window.document;
  $ = await import(runtime);
});

test("the server's HTML has the options chosen", async () => {
  const el = document.createElement("div");
  el.innerHTML = await html();
  assert.deepEqual(chosen(el), start);
  assert.deepEqual([...el.querySelectorAll(".row")].map((s) => s.value), ["member", "admin", "guest"]);
});

test("$.select of the server", () => {
  const opts = '<option value="a">1</option><option>b &amp;  <!--t-->c<!----> </option><option value="&quot;&lt;" selected>3</option>';
  assert.equal(select(opts, "a"), '<option value="a" selected>1</option><option>b &amp;  <!--t-->c<!----> </option><option value="&quot;&lt;">3</option>');
  assert.equal(select(opts, "b & c"), '<option value="a">1</option><option selected>b &amp;  <!--t-->c<!----> </option><option value="&quot;&lt;">3</option>');
  assert.equal(select(opts, '"&lt;'), opts.replace(" selected", ""), "not unescaped twice, and the value decides over `selected`");
  assert.equal(select(opts, undefined), opts);
  // One option for a value that two have; what looks like a tag in an attribute is not one.
  const twice = '<optgroup label="<option value=&quot;a&quot;>"><option value="a">1</option><option value="a">2</option></optgroup>';
  assert.equal(select(twice, "a"), twice.replace(">1<", " selected>1<"));
  assert.equal(select(twice, ["a"]), twice.replace(">1<", " selected>1<").replace(">2<", " selected>2<"));
  assert.equal(select('<option value="1">1</option>', 1), '<option value="1" selected>1</option>');
});

for (const engine of engines) for (const hydrated of [false, true]) {
  describe(`${engine}${hydrated ? ", hydrated" : ""}`, () => {
    const out = build(mkdtempSync(join(tmpdir(), `wf-select-${engine}-`)), runtime, `--${engine}`);
    async function shown() {
      const { default: C } = await import(join(out, "Selects.js"));
      const target = document.createElement("div");
      document.body.replaceChildren(target);
      if (hydrated) {
        target.innerHTML = "<!--[-->" + (await html()) + "<!--]-->";
        const [el, warn, warnings] = [target.querySelector("#bind"), console.warn, []];
        console.warn = (m) => warnings.push(m);
        $.hydrate(C, target, {});
        console.warn = warn;
        assert.deepEqual(warnings, []);
        assert.equal(target.querySelector("#bind"), el, "the server's elements");
      } else $.mount(C, target, {});
      const click = async (c) => (target.querySelector("." + c).dispatchEvent(new window.Event("click", { bubbles: true })), await tick());
      const pick = async (id, ...values) => {
        const s = target.querySelector("#" + id);
        for (const o of s.options) o.selected = values.includes(o.value);
        s.dispatchEvent(new window.Event("change", { bubbles: true }));
        await tick();
      };
      return { target, click, pick, text: (c) => target.querySelector("." + c).textContent };
    }

    test("the first value is chosen, at once", async () => {
      const { target } = await shown();
      assert.deepEqual(chosen(target), start);
      assert.deepEqual([...target.querySelectorAll(".row")].map((s) => s.value), ["member", "admin", "guest"]);
    });

    test("options that come later, move, change their value or go away", async () => {
      const { target, click } = await shown();
      await click("late");
      assert.equal(chosen(target).late, "admin");
      await click("more");
      assert.deepEqual(chosen(target), { ...start, late: "admin", multi: "guest+admin" });
      await click("swap");
      assert.equal(chosen(target).values, "admin");
      assert.equal(target.querySelector("#values").selectedIndex, 1);
      await click("flip");
      assert.equal(chosen(target).if, "");
      await click("flip");
      assert.equal(chosen(target).if, "admin");
      await click("less");
      assert.equal(chosen(target).bind, "", "none has the value");
      await click("more");
      assert.equal(chosen(target).bind, "admin");
    });

    test("the variable changes", async () => {
      const { target, click } = await shown();
      await click("set");
      assert.deepEqual(chosen(target), { ...start, ...all("guest"), values: "" });
    });

    test("the user chooses", async () => {
      const { target, click, pick, text } = await shown();
      await pick("bind", "member");
      assert.equal(text("role"), "member");
      assert.deepEqual(chosen(target), { ...start, ...all("member") });
      // Not bound: the choice stays when the options change.
      await pick("attr", "guest");
      assert.equal(text("role"), "member");
      await click("more");
      assert.equal(chosen(target).attr, "guest");
      assert.equal(chosen(target).bind, "member");
    });

    test("multiple: an array", async () => {
      const { target, pick, text } = await shown();
      await pick("multi", "member", "guest");
      assert.equal(text("picked"), '["member","guest"]');
      await pick("multi");
      assert.equal(text("picked"), "[]");
      assert.equal(chosen(target).multi, "");
    });
  });
}

describe("in Chrome", { skip: chromeSkip() }, () => {
  let server, browser, base;
  before(async () => {
    const dir = mkdtempSync(join(tmpdir(), "wf-select-chrome-"));
    bundleRuntime(root, join(dir, "rt"), execFileSync);
    for (const e of engines) build(join(dir, e), "../rt/index.js", `--${e}`);
    const body = await html();
    const types = { ".js": "text/javascript", ".wasm": "application/wasm" };
    server = createServer((req, res) => {
      const { pathname, searchParams } = new URL(req.url, "http://x");
      const file = join(dir, pathname);
      if (pathname !== "/" && existsSync(file)) return res.writeHead(200, { "content-type": types[extname(file)] ?? "text/plain" }).end(readFileSync(file));
      if (pathname !== "/") return res.writeHead(404).end();
      const how = searchParams.get("how");
      res.writeHead(200, { "content-type": "text/html" }).end(`<!doctype html><body><main>${how === "hydrate" ? `<!--[-->${body}<!--]-->` : ""}</main><script type="module">
        import * as $ from "/rt/index.js";
        import C from "/${searchParams.get("e")}/Selects.js";
        window.chosen = ${chosen};
        const main = document.querySelector("main");
        window.server = chosen(main);
        $.${how}(C, main, {});
        window.now = chosen(main);
        window.ready = true;
      </script></body>`);
    }).listen(0);
    await new Promise((r) => server.on("listening", r));
    base = `http://127.0.0.1:${server.address().port}`;
    browser = await launch(dir);
  });
  after(() => (browser?.close(), server?.close()));

  for (const engine of engines) for (const how of ["mount", "hydrate"]) {
    test(`${engine}, ${how}: before the first paint, and after the options change`, async () => {
      const run = await browser.open(`${base}/?e=${engine}&how=${how}`);
      if (how === "hydrate") assert.deepEqual(await run("server"), start);
      assert.deepEqual(await run("now"), start);
      const click = (c) => run(`document.querySelector(".${c}").click(), new Promise((r) => requestAnimationFrame(() => r(chosen(document.body))))`);
      assert.equal((await click("late")).late, "admin");
      assert.deepEqual(await click("more"), { ...start, late: "admin", multi: "guest+admin" });
    });
  }
});
