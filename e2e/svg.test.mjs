// Blocks inside an <svg> (or <math>): their elements are SVG's, in every engine and when
// hydrating, also in components, snippets and what a component is given.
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
const fixtures = ["Child", "Wrap", "Shapes", "Num"].map((f) => join(root, "e2e/svg-fixtures", f + ".wf"));
const engines = ["dynamic-js", "static-js", "wasm"];
const build = (out, rt, ...flags) => (execFileSync(wf, ["build", ...fixtures, "--out", out, "--runtime", rt, ...flags], { stdio: "pipe" }), out);

/** Class → namespace of every element with a class (as a string: also run in the browser). */
const kinds = (el) => {
  const short = { "http://www.w3.org/2000/svg": "svg", "http://www.w3.org/1999/xhtml": "html", "http://www.w3.org/1998/Math/MathML": "math" };
  return Object.fromEntries([...el.querySelectorAll("[class]:not(button)")].map((e) => [e.getAttribute("class"), short[e.namespaceURI]]));
};
const always = { direct: "svg", each: "svg", then: "svg", child: "svg", children: "svg", snippet: "svg" };
const on = { ...always, if: "svg", case: "svg", box: "svg", image: "svg", nested: "svg", "in-g": "svg", foreign: "html", whole: "svg", math: "math", html: "html" };
const off = { ...always, else: "svg" };
const tick = () => new Promise((r) => setTimeout(r, 5));

let $;
const ssr = build(mkdtempSync(join(tmpdir(), "wf-svg-ssr-")), join(root, "packages/runtime/src/server.ts"), "--ssr");
before(async () => {
  const { window } = new JSDOM("<!doctype html><body></body>");
  globalThis.window = window;
  globalThis.document = window.document;
  $ = await import(runtime);
});

for (const engine of engines) for (const hydrated of [false, true]) {
  describe(`${engine}${hydrated ? ", hydrated" : ""}`, () => {
    const out = build(mkdtempSync(join(tmpdir(), `wf-svg-${engine}-`)), runtime, `--${engine}`);
    async function shown(name) {
      const { default: C } = await import(join(out, name + ".js"));
      const target = document.createElement("div");
      document.body.replaceChildren(target);
      if (hydrated) {
        const { default: render } = await import(join(ssr, name + ".js"));
        target.innerHTML = "<!--[-->" + render({}) + "<!--]-->";
        const [shape, warn, warnings] = [target.querySelector(".if"), console.warn, []];
        console.warn = (m) => warnings.push(m);
        $.hydrate(C, target, {});
        console.warn = warn;
        assert.deepEqual(warnings, []);
        assert.equal(target.querySelector(".if"), shape, "the server's elements");
      } else $.mount(C, target, {});
      await tick();
      const click = (q) => target.querySelector(q).dispatchEvent(new window.Event("click", { bubbles: true }));
      return { target, click, q: (s) => target.querySelector(s) };
    }

    test("each element is what its place says", async () => {
      const { target, click, q } = await shown("Shapes");
      assert.deepEqual(kinds(target), on);
      assert.equal(q(".image").localName, "image", "not <img>");
      assert.equal(q(".case").getAttribute("gradientUnits"), "userSpaceOnUse");
      assert.equal(q(".case").localName, "linearGradient");
      click(".flip");
      assert.deepEqual(kinds(target), off);
      click(".flip");
      assert.deepEqual(kinds(target), on);
    });

    test("attributes and lists change", async () => {
      const { target, click, q } = await shown("Shapes");
      assert.equal(q(".if").getAttribute("d"), "M9 3v18");
      click(".change");
      assert.equal(q(".if").getAttribute("d"), "M1 1h9");
      assert.equal(q(".box").getAttributeNames().join(), "class,viewBox");
      assert.equal(q(".box").getAttribute("viewBox"), "0 0 5 5");
      const dots = [...target.querySelectorAll(".each")];
      assert.deepEqual(dots.map((c) => c.getAttribute("r")), ["2", "3", "4"]);
      assert.ok(dots.every((c) => c.namespaceURI === "http://www.w3.org/2000/svg"));
      // Anchors aside, nothing else came along with the shapes.
      assert.equal(target.querySelectorAll("svg").length, 2);
    });

    test("a component with numbers (what WebAssembly draws)", async () => {
      const { target, click, q } = await shown("Num");
      assert.deepEqual(kinds(target), { if: "svg", each: "svg" });
      click("button");
      assert.equal(q(".if").getAttribute("stroke-width"), "2");
    });
  });
}

describe("in Chrome", { skip: chromeSkip() }, () => {
  let server, browser, base;
  before(async () => {
    const dir = mkdtempSync(join(tmpdir(), "wf-svg-chrome-"));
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
        import C from "/${searchParams.get("e")}/Shapes.js";
        $.mount(C, document.body, {});
        window.kinds = ${kinds};
        window.ready = true;
      </script></body>`);
    }).listen(0);
    await new Promise((r) => server.on("listening", r));
    base = `http://127.0.0.1:${server.address().port}`;
    browser = await launch(dir);
  });
  after(() => (browser?.close(), server?.close()));

  for (const engine of engines) {
    test(`${engine}: the shapes are drawn`, async () => {
      const run = await browser.open(`${base}/?e=${engine}`);
      assert.deepEqual(await run(`new Promise((r) => setTimeout(r, 50)).then(() => kinds(document.body))`), on);
      assert.equal(await run(`document.querySelector(".if").getBBox().height`), 18);
      assert.equal(await run(`document.querySelector(".each").getBBox().width`), 4);
    });
  }
});
