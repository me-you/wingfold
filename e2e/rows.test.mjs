// `{#each}` rows that the list writes itself (no effect per binding): whatever a row reads —
// its item, the index, signals of the component, a function of another module, signals inside
// the items — the page stays the same as a freshly rendered one.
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
const src = mkdtempSync(join(tmpdir(), "wf-rows-src-"));

writeFileSync(
  join(src, "unit.wf.ts"),
  `export const unit = $state({ name: "pt" })
export function withUnit(n: number) { return n + unit.name }
export function setUnit(v: string) { unit.name = v }
`,
);
writeFileSync(
  join(src, "Rows.wf"),
  `<script lang="ts">
  import { withUnit, setUnit } from "./unit.wf.ts"
  interface R { id: i32; name: string; n: i32; ok: boolean }
  let rows = $state<R[]>([{ id: 1, name: "a", n: 2, ok: true }, { id: 2, name: "b", n: 3, ok: false }, { id: 3, name: "c", n: 4, ok: true }])
  let next = $state<i32>(4)
  let sel = $state<i32>(1)
  let at = $state<i32>(0)
  let log = $state<string>("")
  let { sign = "!" }: { sign?: string } = $props()
  function double(n: number) { return (n * 2) + sign }
  function bump() { rows[at % rows.length].n++; at = at + 1 }
  function swap() { const t = rows[0]; rows[0] = rows[rows.length - 1]; rows[rows.length - 1] = t }
  function push() { rows.push({ id: next, name: "n", n: next * 3, ok: next % 2 === 0 }); next = next + 1 }
  function drop() { rows.splice(at % rows.length, 1) }
  function pick() { sel = rows[at % rows.length].id; at = at + 1 }
  function rev() { rows = [...rows].reverse(); sel = rows[0].id }
  function unit() { setUnit(next % 2 === 0 ? "pt" : "px"); next = next + 1 }
</script>

<button class="bump" onclick={bump}>1</button><button class="swap" onclick={swap}>2</button>
<button class="push" onclick={push}>3</button><button class="drop" onclick={drop}>4</button>
<button class="pick" onclick={pick}>5</button><button class="rev" onclick={rev}>6</button><button class="unit" onclick={unit}>7</button>
<ol>{#each rows as r (r.id)}<li class={r.ok ? "ok" : ""} title={r.id > sel ? "after" : null} onclick={() => { log = "row " + r.id + r.name }}><b>{r.name}</b> {r.n} {double(r.n)}</li>{:else}<li>none</li>{/each}</ol>
<ul>{#each rows as r, i (r.id)}<li onclick={() => { log = "at " + i }}>{i + 1}. {r.name}{sel} {withUnit(r.n)}</li>{/each}</ul>
<dl>{#each rows as r, i (r.id)}<dt>{r.name}</dt>{#if r.ok}<dd>{r.n}</dd>{/if}{/each}</dl>
<menu>{#each rows as sel}<li>{sel.id}{#each rows as r (r.id)}<i>{r.n + sel.n}</i>{/each}</li>{/each}</menu>
<ol class="sel">{#each rows as r (r.id)}<li class={sel === r.id ? "on" : ""} title={r.id !== sel ? r.name : null}>{r.name}{sel === r.id ? "*" : ""}</li>{/each}</ol>
<ol class="name">{#each rows as r (r.id)}<li class={at === r.n ? "on" : ""}>{r.name}</li>{/each}</ol>
<p>{log}</p>
`,
);
writeFileSync(
  join(src, "Edit.wf"),
  `<script lang="ts">
  import { store } from "./store.js"
  let rows = $state<any[]>([{ id: 1, done: false, tags: ["x"] }, { id: 2, done: true, tags: [] }])
  let stores = $state<any[]>(Array.from({ length: 60 }, (_, i) => store(i)))
</script>
<ul>{#each rows as r (r.id)}<li class={r.done ? "done" : ""} onclick={() => { r.done = !r.done; r.tags.push("y") }}>{r.id}: {r.tags.length}</li>{/each}</ul>
<ol>{#each stores as s (s.id)}<li onclick={() => s.flip()}>{s.on ? "on" : "off"}</li>{/each}</ol>
`,
);
const sources = ["unit.wf.ts", "Rows.wf", "Edit.wf"].map((f) => join(src, f));
const build = (rt, ...flags) => {
  const dir = mkdtempSync(join(tmpdir(), "wf-rows-"));
  execFileSync(wf, ["build", ...sources, "--out", dir, "--runtime", rt, ...flags], { stdio: "pipe" });
  return dir;
};
const engines = ["static-js", "dynamic-js", "wasm"];
const out = Object.fromEntries(engines.map((e) => [e, build(runtime, `--${e}`)]));
const ssr = build(serverRuntime, "--ssr");

let $;
before(async () => {
  const dom = new JSDOM("<!doctype html><body></body>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtime);
});

const html = (el) => el.innerHTML.replace(/<!--.*?-->/g, "").replace(/ class=""/g, "");
const tick = () => new Promise((r) => setTimeout(r, 0));
const click = (el) => el.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
const div = () => document.body.appendChild(document.createElement("div"));
const OPS = ["bump", "swap", "push", "drop", "pick", "rev", "unit"];

/** What the page should show, from the edits alone. */
function model() {
  const m = { rows: [[1, "a", 2, true], [2, "b", 3, false], [3, "c", 4, true]].map(([id, name, n, ok]) => ({ id, name, n, ok })), next: 4, sel: 1, at: 0, unit: "pt" };
  const at = () => m.at % m.rows.length;
  const ops = {
    bump: () => (m.rows[at()].n++, m.at++),
    swap: () => ([m.rows[0], m.rows[m.rows.length - 1]] = [m.rows[m.rows.length - 1], m.rows[0]]),
    push: () => (m.rows.push({ id: m.next, name: "n", n: m.next * 3, ok: m.next % 2 === 0 }), m.next++),
    drop: () => m.rows.splice(at(), 1),
    pick: () => ((m.sel = m.rows[at()].id), m.at++),
    rev: () => (m.rows.reverse(), (m.sel = m.rows[0].id)),
    unit: () => ((m.unit = m.next % 2 === 0 ? "pt" : "px"), m.next++),
  };
  return {
    m,
    run: (op) => ops[op](),
    lists: () => [
      m.rows.map((r) => `<li${r.ok ? ' class="ok"' : ""}${r.id > m.sel ? ' title="after"' : ""}><b>${r.name}</b> ${r.n} ${r.n * 2}!</li>`).join("") || "<li>none</li>",
      m.rows.map((r, i) => `<li>${i + 1}. ${r.name}${m.sel} ${r.n}${m.unit}</li>`).join(""),
      m.rows.map((r) => `<dt>${r.name}</dt>${r.ok ? `<dd>${r.n}</dd>` : ""}`).join(""),
      m.rows.map((r) => `<li${r.id === m.sel ? ' class="on"' : ""}${r.id !== m.sel ? ` title="${r.name}"` : ""}>${r.name}${r.id === m.sel ? "*" : ""}</li>`).join(""),
      m.rows.map((r) => `<li${r.n === m.at ? ' class="on"' : ""}>${r.name}</li>`).join(""),
      m.rows.map((s) => `<li>${s.id}${m.rows.map((r) => `<i>${r.n + s.n}</i>`).join("")}</li>`).join(""),
    ],
  };
}
const lists = (el) => ["ol", "ul", "dl", "ol.sel", "ol.name", "menu"].map((t) => html(el.querySelector(t)));

for (const engine of engines) {
  for (const from of ["mount", "hydrate"]) {
    test(`${engine}, ${from}: random edits`, async () => {
      const { default: Rows } = await import(join(out[engine], "Rows.js"));
      const { setUnit } = await import(join(out[engine], "unit.js"));
      setUnit("pt");
      const el = div();
      let app;
      if (from === "mount") app = $.mount(Rows, el);
      else {
        const { default: render } = await import(join(ssr, "Rows.js"));
        el.innerHTML = "<!--[-->" + render({}) + "<!--]-->";
        const first = el.querySelector("li");
        app = $.hydrate(Rows, el);
        assert.equal(el.querySelector("li"), first, "taken over, not drawn again");
      }
      const want = model();
      assert.deepEqual(lists(el), want.lists());
      let seed = 7;
      for (let i = 0; i < 250; i++) {
        // One to three edits before the page updates.
        const done = [];
        for (let n = 1 + (i % 3); n > 0; n--) {
          seed = (seed * 48271) % 2147483647;
          let op = OPS[seed % OPS.length];
          if (want.m.rows.length < 2) op = "push";
          want.run(op);
          done.push(op);
          click(el.querySelector("button." + op));
        }
        await tick();
        assert.deepEqual(lists(el), want.lists(), `after edit ${i}: ${done}`);
      }
      // Handlers see the row and the position as they are now.
      const { rows } = want.m;
      click(el.querySelector("ol").lastElementChild);
      await tick();
      assert.equal(el.querySelector("p").textContent, `row ${rows.at(-1).id}${rows.at(-1).name}`);
      click(el.querySelector("ul").lastElementChild);
      await tick();
      assert.equal(el.querySelector("p").textContent, `at ${rows.length - 1}`);
      app.destroy();
      assert.equal(el.querySelector("li"), null);
    });
  }
}

test("items edited in a row's handler, and items with signals of their own", async () => {
  // Each item holds a signal: its row updates alone.
  writeFileSync(
    join(out["dynamic-js"], "store.js"),
    `import { state, get, set } from ${JSON.stringify(runtime)};
export const reads = { n: 0 };
export const store = (id) => {
  const on = state(false);
  return { id, get on() { reads.n++; return get(on); }, flip() { set(on, !get(on)); } };
};`,
  );
  const { reads } = await import(join(out["dynamic-js"], "store.js"));
  const { default: Edit } = await import(join(out["dynamic-js"], "Edit.js"));
  const el = div();
  $.mount(Edit, el);
  const [a, b] = el.querySelector("ul").children;
  click(a);
  click(b);
  await tick();
  assert.equal(html(el.querySelector("ul")), '<li class="done">1: 2</li><li>2: 1</li>');
  const stores = el.querySelector("ol").children;
  reads.n = 0;
  click(stores[40]);
  await tick();
  assert.equal(reads.n, 1, "one row read again");
  click(stores[40]);
  for (const i of [0, 5, 20, 59]) click(stores[i]);
  await tick();
  assert.deepEqual([...stores].flatMap((s, i) => (s.textContent === "on" ? [i] : [])), [0, 5, 20, 59]);
});

test("the output: rows without effects", () => {
  const js = readFileSync(join(out["static-js"], "Rows.js"), "utf8");
  assert.match(js, /\$engine\.each_engine\(/);
  assert.equal(js.match(/\$p\.push\(/g).length, 7, js);
  const first = js.slice(js.indexOf("function $b1("), js.indexOf("function $b2("));
  assert.doesNotMatch(first, /\$\.(text|el_text|attr)\(/);
});

test("a selected row: only the rows it leaves and reaches are written; keys of any type", async () => {
  writeFileSync(
    join(src, "Pick.wf"),
    `<script lang="ts">
  interface R { id: string; n: i32 }
  let rows = $state<R[]>([{ id: "a", n: 1 }, { id: "b", n: 2 }, { id: "c", n: 3 }])
  let sel = $state<string>("")
  let kept = $derived(sel)
  function pick(id: string) { sel = id }
  function all() { rows = [{ id: "c", n: 9 }, { id: "x", n: 1 }]; sel = "x" }
</script>
<button class="all" onclick={all}>all</button>
<ul>{#each rows as r (r.id)}<li class={kept === r.id ? "on" : ""} onclick={() => pick(r.id)}>{r.id}{r.n}</li>{/each}</ul>
<b>before</b>{#each rows as r (r.id)}<i class={sel !== r.id ? "" : "on"}>{r.id}</i>{/each}<b>after</b>
`,
  );
  for (const flag of ["--static-js", "--dynamic-js", "--auto"]) {
    const dir = mkdtempSync(join(tmpdir(), "wf-pick-"));
    execFileSync(wf, ["build", join(src, "Pick.wf"), "--out", dir, "--runtime", runtime, flag], { stdio: "pipe" });
    const { default: Pick } = await import(join(dir, "Pick.js"));
    const el = div();
    const app = $.mount(Pick, el);
    const on = () => [...el.querySelectorAll(".on")].map((x) => x.textContent).join(" ");
    let changes = 0;
    const seen = new window.MutationObserver((r) => void (changes += r.length));
    click(el.querySelectorAll("li")[1]);
    await tick();
    assert.equal(on(), "b2 b", flag);
    seen.observe(el, { subtree: true, childList: true, characterData: true, attributes: true });
    click(el.querySelectorAll("li")[2]);
    await tick();
    assert.equal(on(), "c3 c", flag);
    assert.equal(changes, 4, `${flag}: two rows in each list`);
    click(el.querySelector(".all"));
    await tick();
    assert.equal(on(), "x1 x", flag);
    assert.match(html(el), /<ul><li>c9<\/li><li class="on">x1<\/li><\/ul>\s*<b>before<\/b><i>c<\/i><i class="on">x<\/i><b>after<\/b>/, flag);
    app.destroy();
    assert.equal(html(el).trim(), "");
  }
});

test("a list with its element to itself is emptied and filled again; what its rows hold is cleaned up", async () => {
  writeFileSync(join(src, "Kid.wf"), `<script>\n  let { n } = $props()\n  $effect(() => { globalThis.up.push(n); return () => globalThis.down.push(n) })\n</script>\n<i>{n}</i>\n`);
  writeFileSync(join(src, "Many.wf"), `<script>\n  import Kid from "./Kid.wf"\n  let list = $state([1, 2, 3])\n  function other() { list = [4, 5] }\n  function none() { list = [] }\n</script>\n<button class="other" onclick={other}>o</button><button class="none" onclick={none}>n</button><p>{#each list as n (n)}<Kid {n} />{:else}none{/each}</p>\n`);
  const dir = mkdtempSync(join(tmpdir(), "wf-many-"));
  execFileSync(wf, ["build", join(src, "Kid.wf"), join(src, "Many.wf"), "--out", dir, "--runtime", runtime], { stdio: "pipe" });
  Object.assign(globalThis, { up: [], down: [] });
  const el = div();
  const app = $.mount((await import(join(dir, "Many.js"))).default, el);
  await tick();
  const step = async (c) => (click(el.querySelector("button." + c)), await tick(), el.querySelector("p").textContent.trim());
  assert.equal(await step("other"), "45");
  assert.deepEqual([globalThis.up, globalThis.down.sort()], [[1, 2, 3, 4, 5], [1, 2, 3]]);
  assert.equal(await step("none"), "none");
  assert.equal(await step("other"), "45");
  app.destroy();
  assert.deepEqual(globalThis.down.sort(), [1, 2, 3, 4, 4, 5, 5]);
});
