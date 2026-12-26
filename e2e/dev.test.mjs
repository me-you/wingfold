// `wingfold kit dev`: serves the app and, on each change, rebuilds and updates the
// open pages in place (runtime/hmr.js): an edited component is swapped with
// its state kept, CSS is swapped, a server change fetches the data again, and
// anything else reloads. A broken file leaves the last good build running and
// shows the error over the page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { register } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const until = async (f, what, ms = 20000) => {
  const t = Date.now();
  for (;;) {
    try {
      const v = await f();
      if (v) return v;
    } catch {}
    if (Date.now() - t > ms) throw new Error("timed out: " + what);
    await new Promise((r) => setTimeout(r, 50));
  }
};

const port = 3471;
const base = `http://127.0.0.1:${port}`;
// The client modules come from the dev server, as in a browser (`/_wf/…`, `?t=` included).
register(
  "data:text/javascript," +
    encodeURIComponent(`
const base = ${JSON.stringify(base)};
export async function resolve(s, c, next) {
  if (s.startsWith("/_wf/")) return { url: base + s, shortCircuit: true };
  if (c.parentURL?.startsWith(base) && (s.startsWith("./") || s.startsWith("../"))) return { url: new URL(s, c.parentURL).href, shortCircuit: true };
  return next(s, c);
}
export async function load(url, c, next) {
  if (!url.startsWith(base)) return next(url, c);
  const r = await fetch(url);
  if (!r.ok) throw new Error(url + ": " + r.status);
  return { format: "module", source: await r.text(), shortCircuit: true };
}`),
);

// jsdom has no EventSource: the same over fetch.
class EventSource {
  constructor(url) {
    this.ctl = new AbortController();
    fetch(url, { signal: this.ctl.signal }).then(async (r) => {
      let buf = "";
      for await (const chunk of r.body) {
        buf += new TextDecoder().decode(chunk);
        let i;
        while ((i = buf.indexOf("\n\n")) >= 0) {
          const ev = buf.slice(0, i);
          buf = buf.slice(i + 2);
          const data = ev.split("\n").filter((l) => l.startsWith("data: ")).map((l) => l.slice(6)).join("\n");
          if (data) this.onmessage?.({ data });
        }
      }
    }).catch(() => {});
  }
  close() {
    this.ctl.abort();
  }
}

test("wingfold kit dev: components swapped with their state, CSS swapped, data fetched again, reload otherwise, errors over the page", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-dev-test-"));
  cpSync(join(root, "examples/kit-app"), dir, { recursive: true });
  // Its own process group: stopping it stops the server it started too (as Ctrl+C does in a terminal).
  const p = spawn(process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold"), ["kit", "dev", dir, "--port", String(port)], { stdio: ["ignore", "ignore", "pipe"], detached: true });
  let log = "";
  p.stderr.on("data", (d) => (log += d));
  const streams = [];
  try {
    const html = await until(() => fetch(base + "/").then((r) => r.text()), "the dev server answers");
    const url = /m\.connect\("([^"]+)"\)/.exec(html)?.[1];
    assert.ok(url, "the page connects to the dev server for hot updates");
    assert.ok(!html.includes("<style data-wf-css>") && /<link rel="stylesheet" href="\/_wf\/css\/app\.css">/.test(html), "CSS as files (swapped in place), names without hashes");

    // What the server sends, as text.
    const events = [];
    const raw = new EventSource(url);
    raw.onmessage = (e) => events.push(JSON.parse(e.data));
    streams.push(raw);

    // The page, hydrated and connected as in a browser.
    const dom = new JSDOM(html, { url: base + "/" });
    const w = dom.window;
    const reloads = [];
    // jsdom can't reload: the request is recorded.
    const location = new Proxy({}, {
      get: (_, k) => (k === "reload" ? () => reloads.push(1) : typeof w.location[k] === "function" ? w.location[k].bind(w.location) : w.location[k]),
      set: (_, k, v) => ((w.location[k] = v), true),
    });
    Object.assign(globalThis, { window: w, document: w.document, location, history: w.history, scrollTo() {}, EventSource, sessionStorage: w.sessionStorage });
    globalThis.addEventListener = w.addEventListener.bind(w);
    const { start } = await import("/_wf/runtime/index.js");
    const routes = await import("/_wf/routes.js");
    const { default: Layout } = await import("/_wf/app/routes/+layout.js");
    const { default: Page } = await import("/_wf/app/routes/+page.js");
    start(routes, [Layout, Page]);
    const hmr = await import("/_wf/runtime/hmr.js");
    hmr.connect(url);
    await until(() => events.length === 0 && streams.length, "connected");
    await new Promise((r) => setTimeout(r, 200));

    const button = () => document.querySelector("button.counter");
    const header = document.querySelector("header");
    button().dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
    button().dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
    assert.equal(button().textContent, "Clicks: 5");

    // 0. The debug panel (runtime/devtools.js): the components, their state (editable), updates, the page.
    const tools = w.__wf_devtools;
    assert.ok(tools, "window.__wf_devtools");
    const shadow = document.querySelector("[data-wf-devtools]").shadowRoot;
    assert.equal(shadow.querySelector(".btn").getAttribute("aria-label"), "Wingfold debug panel", "the panel's button");
    assert.ok(shadow.querySelector(".btn svg"), "with the logo");
    const all = tools.instances();
    const counterInst = all.find((i) => i.file === "app/lib/Counter.wf");
    assert.ok(counterInst, "the counter, by its file");
    assert.deepEqual(counterInst.state, { count: 5 });
    assert.deepEqual([counterInst.engine, counterInst.engineWhy], ["JS", "auto → JS (no numeric value whose order of computation is known at compile time)"]);
    const pageInst = all.find((i) => i.file === "app/routes/+page.wf");
    const layoutInst = all.find((i) => i.file === "app/routes/+layout.wf");
    assert.equal(layoutInst.parent, null, "the layout at the top");
    assert.equal(pageInst.parent, layoutInst.id, "the page inside the layout");
    assert.equal(counterInst.parent, pageInst.id, "the counter inside the page");
    assert.deepEqual(Object.keys(pageInst.props).sort(), ["data", "error", "form", "params"]);
    assert.equal(tools.at(button().firstChild).id, counterInst.id, "the component under an element (Pick on page)");
    assert.equal(tools.at(document.querySelector("h1")).id, pageInst.id);
    assert.deepEqual(tools.updates().map((u) => [u.name, u.value]), [["count", "4"], ["count", "5"]], "each change of a $state");
    shadow.querySelector(".btn").dispatchEvent(new w.MouseEvent("click"));
    tools.select(counterInst.id);
    const field = shadow.querySelector('input[aria-label="count"]');
    assert.equal(field.value, "5", "the state, editable");
    field.value = "40";
    field.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter" }));
    assert.equal(button().textContent, "Clicks: 40", "written from the panel: the page updates");
    assert.match(shadow.querySelector(".tree").textContent, /app\/lib\/Counter\.wf/);
    assert.match(shadow.querySelector(".tree").textContent, /<button\.counter>Clicks: 40<\/button>/, "the elements and text inside the components");
    assert.equal(shadow.querySelectorAll(".rz").length, 3, "resize handles");
    assert.equal(tools.page().data.users.length, 2, "the page's data");
    assert.equal(tools.visits()[0].how, "load");
    // Back to 5 for what follows.
    shadow.querySelector('input[aria-label="count"]').value = "5";
    shadow.querySelector('input[aria-label="count"]').dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter" }));
    assert.equal(button().textContent, "Clicks: 5");
    shadow.querySelector(".btn").dispatchEvent(new w.MouseEvent("click"));

    // 0b. The DevTools extension's panel (packages/devtools-extension), on a fake chrome.devtools that evaluates in this page.
    const ext = join(root, "packages/devtools-extension");
    const manifest = JSON.parse(readFileSync(join(ext, "manifest.json"), "utf8"));
    assert.equal(manifest.manifest_version, 3);
    assert.equal(manifest.devtools_page, "devtools.html");
    let inspected = null;
    let selectedEl = null;
    const selectionListeners = [];
    const fakeChrome = (target) => ({
      devtools: {
        inspectedWindow: {
          eval(expr, cb) {
            let r;
            try {
              r = new Function("window", "__wf_devtools", "$0", "inspect", `return (${expr});`)(target, target.__wf_devtools, selectedEl, (e) => (inspected = e));
            } catch (e) {
              return cb(undefined, { isException: true, value: String(e) });
            }
            // Only JSON crosses over, as in the browser.
            cb(r === undefined ? undefined : JSON.parse(JSON.stringify(r)));
          },
        },
        panels: { themeName: "dark", elements: { onSelectionChanged: { addListener: (f) => selectionListeners.push(f) } } },
        network: { onNavigated: { addListener() {} } },
      },
    });
    const panelHtml = readFileSync(join(ext, "panel.html"), "utf8").replace('<script src="panel.js"></script>', () => `<script>${readFileSync(join(ext, "panel.js"), "utf8")}</script>`);
    const ext1 = new JSDOM(panelHtml, { runScripts: "dangerously", beforeParse: (pw) => (pw.chrome = fakeChrome(w)) });
    const pd = ext1.window.document;
    const row = (file) => [...pd.querySelectorAll(".row")].find((r) => r.textContent.includes(file));
    await until(() => row("app/lib/Counter.wf"), "the extension's panel lists the components");
    assert.ok(pd.documentElement.classList.contains("dark"), "the DevTools theme");
    assert.equal(row("app/lib/Counter.wf").querySelector(".tag").textContent, "JS", "its engine");
    row("app/lib/Counter.wf").dispatchEvent(new ext1.window.MouseEvent("click"));
    const extField = () => pd.querySelector('input[aria-label="count"]');
    assert.equal(extField().value, "5");
    assert.match(pd.querySelector(".detail").textContent, /auto → JS \(/, "and why");
    extField().value = "7";
    extField().dispatchEvent(new ext1.window.KeyboardEvent("keydown", { key: "Enter" }));
    await until(() => button().textContent === "Clicks: 7", "written from the extension");
    await until(() => extField()?.value === "7", "the panel shows the new value");
    extField().value = "x";
    extField().dispatchEvent(new ext1.window.KeyboardEvent("keydown", { key: "Enter" }));
    await until(() => pd.querySelector(".err")?.textContent.includes("JSON"), "not JSON: said why");
    [...pd.querySelectorAll("button")].find((b) => b.textContent === "Show in Elements").dispatchEvent(new ext1.window.MouseEvent("click"));
    await until(() => inspected === button(), "the component's element in the Elements panel");
    selectedEl = document.querySelector("h1");
    for (const f of selectionListeners) f();
    await until(() => pd.querySelector(".detail")?.textContent.includes("app/routes/+page.wf"), "an element selected in Elements: its component here");
    [...pd.querySelectorAll(".tab")].find((b) => b.textContent === "Page").dispatchEvent(new ext1.window.MouseEvent("click"));
    assert.match(pd.querySelector(".full").textContent, /Linus/, "the page's data");
    [...pd.querySelectorAll(".tab")].find((b) => b.textContent === "Updates").dispatchEvent(new ext1.window.MouseEvent("click"));
    assert.match(pd.querySelector(".full").textContent, /count = 7/);
    // The extension's server tab (below: the timeline itself).
    await fetch(base + "/feed?delay=60").then((r) => r.text());
    [...pd.querySelectorAll(".tab")].find((b) => b.textContent === "Server").dispatchEvent(new ext1.window.MouseEvent("click"));
    await until(() => [...pd.querySelectorAll(".req")].some((r) => r.textContent.includes("/feed?delay=60")), "the server's requests in the extension");
    ext1.window.close();
    tools.setState(counterInst.id, "count", "5");
    assert.equal(button().textContent, "Clicks: 5");
    // 0c. The server's timeline (kit trace.ts): a Server-Timing header, and the record for the panel.
    const timed = await fetch(base + "/account", { headers: { "x-wf-data": "1" } });
    await timed.text();
    const st = timed.headers.get("server-timing");
    assert.match(st, /^hooks;dur=[\d.]+, middleware-1;dur=[\d.]+, load-layout-1;dur=[\d.]+, load-page;dur=[\d.]+, render;dur=[\d.]+, total;dur=[\d.]+$/, st);
    const { records } = await (await fetch(base + "/__wf_dev/timeline?since=0")).json();
    const acc = records.findLast((r) => r.path === "/account");
    assert.equal(acc.kind, "data");
    assert.deepEqual(acc.spans.map((s) => s.label), ["app/hooks.ts", "app/routes/account/+middleware.ts", "load (app/routes/+layout.ts)", "load (app/routes/account/+page.ts)", "data (JSON)"], "each step, by its file");
    assert.ok(acc.spans.every((s) => s.end >= s.start && s.start >= 0));
    const feed = records.findLast((r) => r.path === "/feed?delay=60");
    assert.ok(feed.done > feed.ms && feed.done >= 55, "a streamed page: until its last value");
    assert.deepEqual(feed.spans.filter((s) => s.key.startsWith("value-")).map((s) => s.label), ["streamed value 1", "streamed value 2", "streamed value 3"]);
    assert.deepEqual((await (await fetch(base + "/__wf_dev/timeline?since=" + acc.id)).json()).records.map((r) => r.id).filter((id) => id <= acc.id), [], "since: only newer ones");
    // The in-page panel's server tab.
    shadow.querySelector(".btn").dispatchEvent(new w.MouseEvent("click"));
    [...shadow.querySelectorAll(".tab")].find((b) => b.textContent === "Server").dispatchEvent(new w.MouseEvent("click"));
    await until(() => [...shadow.querySelectorAll(".req")].some((r) => r.textContent.includes("/account")), "the requests in the panel");
    [...shadow.querySelectorAll(".req")].find((r) => r.textContent.includes("/account")).dispatchEvent(new w.MouseEvent("click"));
    assert.deepEqual([...shadow.querySelectorAll(".fall .lbl")].map((e) => e.textContent).slice(0, 2), ["app/hooks.ts", "app/routes/account/+middleware.ts"], "its steps as a waterfall");
    [...shadow.querySelectorAll(".tab")].find((b) => b.textContent === "Components").dispatchEvent(new w.MouseEvent("click"));
    shadow.querySelector(".btn").dispatchEvent(new w.MouseEvent("click"));
    // A page without wingfold: said so.
    const ext2 = new JSDOM(panelHtml, { runScripts: "dangerously", beforeParse: (pw) => (pw.chrome = fakeChrome({})) });
    await until(() => ext2.window.document.querySelector(".empty")?.textContent.includes("wingfold kit dev"), "not a wingfold dev page");
    ext2.window.close();
    const counterFile = join(dir, "lib/Counter.wf");
    const counter = readFileSync(counterFile, "utf8");

    // 1. The component's markup: swapped, its count kept, the rest of the page untouched.
    const old = button();
    writeFileSync(counterFile, counter.replace("Clicks: ", "Pressed: "));
    await until(() => button()?.textContent === "Pressed: 5", "the new markup, the count kept");
    assert.notEqual(button(), old, "a new button: the component was mounted again");
    assert.equal(document.querySelector("header"), header, "the layout was not touched");
    assert.deepEqual(events.at(-1).modules, ["/_wf/app/lib/Counter.js"]);
    assert.equal(events.at(-1).data, false, "its server side is not a change of data");
    assert.equal(reloads.length, 0);

    // 2. Its states changed (renamed): they start over.
    writeFileSync(counterFile, counter.replace(/\bcount\b/g, "total"));
    await until(() => button()?.textContent === "Clicks: 3", "a renamed $state: the count starts over");
    button().dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
    assert.equal(button().textContent, "Clicks: 4", "the new code runs");

    // 3. CSS: the stylesheet is swapped (the component too if its scope class changed), the count kept.
    writeFileSync(counterFile, readFileSync(counterFile, "utf8").replace("font-weight: bold;", "font-weight: bold; color: tomato;"));
    const sheets = () => Promise.all([...document.querySelectorAll('link[rel="stylesheet"]')].filter((l) => /\?t=\d+$/.test(l.getAttribute("href"))).map((l) => fetch(new URL(l.getAttribute("href"), base)).then((r) => r.text())));
    const css = await until(async () => (await sheets()).find((css) => css.includes("tomato")), "the stylesheet with the new rule swapped in");
    // The scope class follows the CSS: the component is swapped to it as well.
    const scope = /\.counter\.(wf-[0-9a-f]{6})\{[^}]*tomato/.exec(css)[1];
    await until(() => button()?.classList.contains(scope), "the component with the new scope class");
    await until(() => button()?.textContent === "Clicks: 4", "the count kept");
    const before = button();

    // 4. The server (load): the page's data fetched again in place, the counter keeps its count.
    writeFileSync(join(dir, "routes/+page.ts"), readFileSync(join(dir, "routes/+page.ts"), "utf8").replace("Users <list>", "Members"));
    await until(() => document.querySelector("h1")?.textContent === "Members", "the new data shown");
    assert.equal(events.at(-1).data, true);
    assert.equal(button(), before, "the counter was not mounted again");
    assert.equal(document.querySelector("header"), header);

    // 5. A broken file: the last good build keeps running, the error is shown over the page.
    const aboutFile = join(dir, "routes/about/+page.wf");
    const about = readFileSync(aboutFile, "utf8");
    writeFileSync(aboutFile, "<p>{#if}</p>\n");
    await until(() => document.querySelector("[data-wf-dev-error]"), "the error over the page");
    assert.match(document.querySelector("[data-wf-dev-error]").textContent, /routes\/about\/\+page\.wf:1:/);
    assert.match(await (await fetch(base + "/")).text(), /Members/, "the last good build still runs");
    writeFileSync(aboutFile, about);
    await until(() => !document.querySelector("[data-wf-dev-error]"), "fixed: the error goes away");
    await until(async () => /a page made at build time/.test(await (await fetch(base + "/about")).text()), "fixed: served again");
    assert.equal(reloads.length, 0, "no reload so far");

    // 6. A plain module the browser runs: can't be swapped, the page reloads.
    writeFileSync(join(dir, "lib/label.ts"), 'export const label = " items";\n');
    writeFileSync(join(dir, "routes/+page.wf"), readFileSync(join(dir, "routes/+page.wf"), "utf8").replace('import Counter from "../lib/Counter.wf"', 'import Counter from "../lib/Counter.wf"\n  import { label } from "../lib/label.ts"').replace("</ul>", "</ul>\n<p>{data.users.length}{label}</p>"));
    await until(() => reloads.length === 1, "a reload");
    assert.equal(events.at(-1).reload, true);

    // 7. The panel's log of pages shown: a link, how it came and how long it took.
    const { navigate } = await import("/_wf/runtime/index.js");
    await navigate("/about");
    await until(() => tools.visits().at(-1)?.how === "navigate", "the move in the panel's log");
    assert.equal(new URL(tools.visits().at(-1).url).pathname, "/about");
    assert.ok(!tools.instances().some((i) => i.file === "app/lib/Counter.wf"), "components gone with their page");
  } finally {
    for (const s of streams) s.close();
    process.kill(-p.pid);
    rmSync(dir, { recursive: true, force: true });
  }
});
