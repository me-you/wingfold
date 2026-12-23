// End-to-end: compile examples/*.wf with `wingfold build`, run them in jsdom.
// Every test runs for each engine: JS runtime only, the compiled schedule in JS,
// the compiled schedule in WASM (its own file or embedded), and the default
// (per component: WASM where it pays off, else JS).
import { test, before, describe } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const runtimePath = join(root, "packages/runtime/src/index.ts");
const tick = () => new Promise((r) => setTimeout(r, 5));
let $, $engine; // runtime

before(async () => {
  const dom = new JSDOM("<!doctype html><html><head></head><body></body></html>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtimePath);
  $engine = await import(runtimePath.replace("index.ts", "engine.ts"));
});

function compile(engine) {
  const out = mkdtempSync(join(tmpdir(), `wingfold-e2e-${engine}-`));
  const files = ["Counter.wf", "Reorder.wf", "TodoList.wf", "TodoItem.wf", "Filter.wf", "Tasks.wf", "Twin.wf", "Board.wf", "Ledger.wf", "Roster.wf", "Sorter.wf", "Loader.wf", "Theme.wf", "ThemeLabel.wf", "Rows.wf", "ClassToggle.wf", "Focus.wf", "todos.wf.ts"].map((f) => join(root, "examples", f));
  const args = ["build", ...files, "--out", out, "--runtime", runtimePath];
  // "wasm" loads each component's .wasm file (the default), "wasm-embed" the base64 copy in the JS.
  args.push(...{ js: ["--dynamic-js"], "static-js": ["--static-js"], wasm: ["--wasm"], "wasm-embed": ["--wasm", "--wasm-load", "embed"], auto: [] }[engine]);
  execFileSync(join(root, "target/debug/wingfold"), args, { stdio: "pipe" });
  return out;
}

for (const backend of ["js", "static-js", "wasm", "wasm-embed", "auto"]) {
describe(`backend: ${backend}`, () => {
const out = compile(backend);
const load = (name) => import(join(out, name + ".js"));

function fresh() {
  document.body.innerHTML = "";
  const target = document.createElement("div");
  document.body.appendChild(target);
  return target;
}

const click = (el) => el.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
const type = (el, v) => {
  el.value = v;
  el.dispatchEvent(new window.Event("input", { bubbles: true }));
};

test("Counter: event, derived, if/else, bind:value", async () => {
  const { default: Counter } = await load("Counter");
  const target = fresh();
  $.mount(Counter, target);
  const button = target.querySelector("button");
  assert.equal(button.textContent, "Click: 0");
  assert.match(target.textContent, /3 more/);

  click(button);
  click(button);
  assert.equal(button.textContent, "Click: 2");
  assert.match(target.textContent, /Doubled: 4/);
  assert.match(target.textContent, /1 more/);

  click(button);
  assert.ok(target.querySelector("p.many"), "else-branch swapped for if-branch");
  assert.doesNotMatch(target.textContent, /\d more/);

  type(target.querySelector("input"), "Pressed");
  assert.equal(button.textContent, "Pressed: 3");
});

test("Reorder: keyed each reuses DOM nodes, fallback", async () => {
  const { default: Reorder } = await load("Reorder");
  const target = fresh();
  $.mount(Reorder, target);
  const lis = () => [...target.querySelectorAll("li")];
  assert.deepEqual(lis().map((l) => l.textContent), ["0:a", "1:b", "2:c"]);
  const [a, b, c] = lis();

  click(target.querySelector("button"));
  assert.deepEqual(lis().map((l) => l.textContent), ["0:c", "1:b", "2:a"]);
  const [c2, b2, a2] = lis();
  assert.equal(c2, c, "row for id 3 moved, not recreated");
  assert.equal(b2, b);
  assert.equal(a2, a);

  click(target.querySelector("button.clear"));
  assert.deepEqual(lis().map((l) => l.textContent), ["empty"]);
});

test("TodoList: .wf.ts shared state, child components, scoped CSS", async () => {
  const { default: TodoList } = await load("TodoList");
  const todos = await load("todos");
  const target = fresh();
  $.mount(TodoList, target);

  const input = target.querySelector("input");
  const [addBtn] = target.querySelectorAll("button");
  assert.match(target.querySelector("p.summary").textContent, /0 \/ 0 done/);
  assert.equal(target.querySelector("li").textContent, "No matches");

  type(input, "Buy milk");
  click(addBtn);
  type(input, "Read a book");
  click(addBtn);
  const items = () => [...target.querySelectorAll("li")];
  assert.deepEqual(items().map((l) => l.textContent), ["Buy milk", "Read a book"]);
  assert.equal(input.value, "", "query reset after add");

  // Click a TodoItem: it calls toggle() from todos.wf.ts.
  click(items()[0]);
  assert.match(items()[0].className, /\bdone\b/);
  assert.match(target.querySelector("p.summary").textContent, /1 \/ 2 done/);
  assert.equal($.get(todos.remaining), 1);

  // Filter through the derived `visible`.
  type(input, "book");
  assert.deepEqual(items().map((l) => l.textContent), ["Read a book"]);

  // Scoped CSS was injected and rewritten.
  const css = [...document.head.querySelectorAll("style[data-wf]")].map((s) => s.textContent).join("\n");
  assert.match(css, /\.summary\.wf-[0-9a-f]{6}/);
  assert.match(css, /\.done\.wf-[0-9a-f]{6}/);

  // $derived.heavy publishes asynchronously.
  await tick();
});

test("Filter: strings — equality, ternaries, folded constants, string attributes", async () => {
  const { default: Filter } = await load("Filter");
  const target = fresh();
  $.mount(Filter, target);
  const h2 = target.querySelector("h2");
  const p = target.querySelector("p");
  assert.equal(h2.textContent, "All");
  assert.match(h2.className, /^low wf-[0-9a-f]{6}$/, "class folded with the scope class at compile time");
  assert.equal(p.getAttribute("data-mode"), "all");
  assert.equal(p.textContent, "Count 3");

  click(target.querySelector("button.toggle"));
  assert.equal(h2.textContent, "Done only");
  assert.equal(p.getAttribute("data-mode"), "done");
  click(target.querySelector("button.toggle"));
  assert.equal(h2.textContent, "All");

  const inc = target.querySelector("button.inc");
  click(inc);
  assert.match(h2.className, /^mid /);
  click(inc);
  click(inc);
  assert.match(h2.className, /^high /);
});

test("Tasks: arrays of structs — filter, count, reduce, every, push, element edits, compaction, JS writes", async () => {
  const { default: Tasks } = await load("Tasks");
  const target = fresh();
  $.mount(Tasks, target);
  const stats = () => target.querySelector("p.stats").textContent;
  const items = () => [...target.querySelectorAll("li")];
  assert.equal(stats(), "1 / 2 done, 8 points in all");
  assert.deepEqual(items().map((l) => l.textContent), ["Design", "Build"]);
  assert.equal(items()[0].className, "done");

  // push from a compiled handler, string field from a string slot
  type(target.querySelector("input.draft"), "Test");
  click(target.querySelector("button.add"));
  assert.equal(stats(), "1 / 3 done, 9 points in all");
  assert.deepEqual(items().map((l) => l.textContent), ["Design", "Build", "Test"]);
  assert.equal(target.querySelector("input.draft").value, "");

  // toggle(id): handler with a parameter, findIndex, element field edit
  click(items()[1]);
  assert.equal(stats(), "2 / 3 done, 9 points in all");
  assert.equal(items()[1].className, "done");

  // derived filter depending on a boolean
  const show = target.querySelector("input.show");
  show.checked = false;
  show.dispatchEvent(new window.Event("change", { bubbles: true }));
  assert.deepEqual(items().map((l) => l.textContent), ["Test"]);
  show.checked = true;
  show.dispatchEvent(new window.Event("change", { bubbles: true }));

  // tasks = tasks.filter(...) compacts in place
  click(target.querySelector("button.clear"));
  assert.deepEqual(items().map((l) => l.textContent), ["Test"]);
  assert.equal(stats(), "0 / 1 done, 1 points in all");

  // every(): all done
  click(items()[0]);
  assert.equal(stats(), "1 / 1 done, 1 points in all (all done)");

  // A JS array assigned from async JS code is copied into the engine.
  click(target.querySelector("button.reload"));
  await tick();
  assert.deepEqual(items().map((l) => l.textContent), ["Loaded 1", "Loaded 2"]);
  assert.equal(stats(), "1 / 2 done, 6 points in all");
  click(items()[0]);
  assert.equal(stats(), "2 / 2 done, 6 points in all (all done)");
});

test("Tasks: changing one row touches only that row's DOM", async () => {
  const { default: Tasks } = await load("Tasks");
  const target = fresh();
  $.mount(Tasks, target);
  for (const title of ["a", "b", "c", "d"]) {
    type(target.querySelector("input.draft"), title);
    click(target.querySelector("button.add"));
  }
  const before = [...target.querySelectorAll("li")];
  const changed = [];
  const obs = new window.MutationObserver((recs) => recs.forEach((r) => changed.push(r.target)));
  obs.observe(target.querySelector("ul"), { subtree: true, childList: true, characterData: true, attributes: true });
  click(before[3]); // toggle "b"
  await tick();
  obs.disconnect();
  const after = [...target.querySelectorAll("li")];
  assert.deepEqual(after, before, "same <li> nodes, same order");
  assert.equal(after[3].className, "done");
  assert.ok(changed.length > 0 && changed.every((n) => n === before[3] || n.parentNode === before[3]), `only the toggled row changed (${changed.length} writes)`);
});

test("ClassToggle: class:name={cond} and the shorthand toggle classes next to the static class", async () => {
  const mod = await load("ClassToggle");
  const target = fresh();
  $.mount(mod.default, target);
  const p = target.querySelector("p");
  const b = target.querySelector("button");
  assert.equal(p.className, "lamp on");
  assert.equal(b.className, "up");
  click(p);
  await tick();
  assert.equal(p.className, "lamp off");
  click(b);
  click(b);
  await tick();
  assert.equal(p.className, "lamp off hot");
  assert.equal(b.className, "up max");
  assert.ok(![...p.attributes].some((a) => a.name.startsWith("class:")), "no class:… attribute left");
});

test("Rows: every kind of list edit renders like plain JS; edits re-render only the rows they touch", async () => {
  const mod = await load("Rows");
  const target = fresh();
  $.mount(mod.default, target);
  const press = async (id) => {
    click(target.querySelector("#" + id));
    await tick();
  };
  // The same edits on plain objects.
  let model = [];
  const ops = {
    fill: () => (model = Array.from({ length: 20 }, (_, i) => ({ id: i + 1, label: "r" + (i + 1) }))),
    tenth: () => model.forEach((r, i) => i % 10 === 0 && (r.label += "!")),
    swap: () => ([model[1], model[18]] = [model[18], model[1]]),
    remove: () => model.splice(2, 1),
    hide: () => (model[0].label += "x"),
    relabel: () => (model = model.map((r) => ({ id: r.id, label: r.label.toUpperCase() }))),
    sort: () => model.sort((a, b) => b.id - a.id),
    rename: () => model.forEach((r) => (r.label += "?")),
    five: () => {
      const t = model.find((r) => r.id === 5);
      if (t) t.label += "#";
    },
    tilde: () => model.forEach((r) => r.id % 2 === 1 && (r.label += "~")),
  };
  const check = (step) => {
    const all = [...target.querySelectorAll("#all tr")].map((tr) => tr.textContent);
    assert.deepEqual(all, model.map((r) => r.id + r.label), step);
    const vis = [...target.querySelectorAll("#visible li")].map((li) => li.textContent);
    assert.deepEqual(vis, model.filter((r) => !r.label.endsWith("x")).map((r) => r.label), step + " (derived list)");
  };
  // Runtime tracking (the "js" backend) re-renders only what changed.
  const counted = backend === "js";
  const reads = { fill: 20, tenth: 2, swap: 2, remove: 0, hide: 1, relabel: 19, sort: 0, rename: 19, five: 19, tilde: 19 };
  for (const step of ["fill", "tenth", "swap", "remove", "hide", "relabel", "sort", "rename", "five", "tilde"]) {
    mod.takeReads();
    const nodes = new Map([...target.querySelectorAll("#all tr")].map((tr) => [tr.firstChild.textContent, tr]));
    ops[step]();
    await press(step);
    check(step);
    if (counted) assert.equal(mod.takeReads(), reads[step], `${step}: rows re-rendered`);
    // Rows that stayed keep their elements.
    for (const tr of target.querySelectorAll("#all tr")) {
      const old = nodes.get(tr.firstChild.textContent);
      if (old) assert.equal(tr, old, `${step}: row ${tr.firstChild.textContent} kept its <tr>`);
    }
  }
  // Selecting a row: with runtime tracking, only the row left and the row reached re-render.
  const trs = [...target.querySelectorAll("#all tr")];
  const sel = (i) => trs.map((tr) => tr.className === "on" && tr.lastChild.textContent === "*").map((on, j) => on === (j === i));
  mod.takeMarks();
  click(trs[4]);
  await tick();
  assert.ok(sel(4).every(Boolean), "row 4 selected");
  if (counted) assert.equal(mod.takeMarks(), 0, "selecting re-renders only the selected row");
  click(trs[7]);
  await tick();
  assert.ok(sel(7).every(Boolean), "row 7 selected, row 4 not");
  if (counted) assert.equal(mod.takeMarks(), 1, "the row left and the row reached");
});

test("Twin: two lists on one array, in-place key changes, push + edit in one handler", async () => {
  const { default: Twin } = await load("Twin");
  const target = fresh();
  $.mount(Twin, target);
  const a = () => [...target.querySelectorAll("ul.a li")];
  const b = () => [...target.querySelectorAll("ul.b li")];
  const text = (els) => els.map((l) => l.textContent);
  assert.deepEqual(text(a()), ["a=0", "b=0", "c=0"]);
  assert.deepEqual(text(b()), ["1:0", "2:0", "3:0"]);

  const bBefore = b();
  click(a()[1]);
  assert.deepEqual(text(a()), ["a=0", "b=1", "c=0"]);
  assert.deepEqual(text(b()), ["1:0", "2:1", "3:0"], "the second list sees the same row change");
  assert.deepEqual(b(), bBefore, "rows reused in both lists");

  // Changing the key field in place: that row is re-created under its new key.
  click(target.querySelector("button.rekey"));
  assert.deepEqual(text(b()), ["1:0", "12:1", "3:0"]);
  assert.equal(b()[0], bBefore[0]);
  assert.notEqual(b()[1], bBefore[1]);
  click(a()[1]);
  assert.deepEqual(text(a()), ["a=0", "b=2", "c=0"], "handlers in the re-created row use the new key");

  // Shape change and an in-place edit in the same handler.
  click(target.querySelector("button.both"));
  assert.deepEqual(text(a()), ["a=5", "b=2", "c=0", "z=0"]);
  assert.deepEqual(text(b()), ["1:5", "12:2", "3:0", "99:0"]);
});

test("Board: stable sort (copy and in place), map into another interface, nested loops", async () => {
  const { default: Board } = await load("Board");
  const target = fresh();
  $.mount(Board, target);
  const rows = () => [...target.querySelectorAll("ol li")];
  const labels = () => rows().map((l) => l.textContent).join("");
  const raw = () => [...target.querySelectorAll("p.raw span")].map((s) => s.textContent).join("");
  const leaders = () => target.querySelector("p.leaders").textContent;

  assert.equal(labels(), "BCEAD", "sorted by score, ties (C, E) keep their order");
  assert.deepEqual(rows().map((l) => l.className), ["top", "", "", "", ""]);
  assert.equal(raw(), "ABCDE", "toSorted does not touch the source");
  assert.equal(leaders(), "3 / 50");

  click(rows()[4]); // boost D: 10 → 35
  assert.equal(labels(), "BCEDA");
  assert.equal(leaders(), "3 / 50");

  click(target.querySelector("button.by-score"));
  assert.equal(raw(), "ADCEB", "in-place stable sort");
  assert.equal(labels(), "BCEDA");
  click(target.querySelector("button.by-id"));
  assert.equal(raw(), "ABCDE");

  click(rows()[4]); // boost A: 30 → 55, now ahead of B (50)
  assert.equal(labels(), "ABCED");
  click(rows()[0]); // A again: 55 → 80
  assert.equal(labels(), "ABCED");
  assert.deepEqual(rows().map((l) => l.className), ["top", "top", "", "", ""]);
  assert.equal(leaders(), "3 / 80");
});

test("Roster: string order (<, localeCompare) matches plain JS through adds, renames and sweeps", async () => {
  const { default: Roster } = await load("Roster");
  const target = fresh();
  $.mount(Roster, target);
  const spans = (cls) => [...target.querySelectorAll(`p.${cls} span`)].map((s) => s.textContent);
  // Plain-JS model of the same state.
  let people = [
    { id: 1, name: "bob", score: 3 },
    { id: 2, name: "Alice", score: 5 },
    { id: 3, name: "émile", score: 5 },
    { id: 4, name: "Zoe", score: 1 },
  ];
  let nextId = 100;
  let draft = "";
  const check = (i) => {
    const byCode = people.toSorted((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
    const byLocale = people.toSorted((a, b) => a.name.localeCompare(b.name) || a.id - b.id);
    const byScore = people.toSorted((a, b) => b.score - a.score || a.name.localeCompare(b.name));
    assert.deepEqual(spans("code"), byCode.map((p) => p.name), `code order, step ${i}`);
    assert.deepEqual(spans("locale"), byLocale.map((p) => p.name), `locale order, step ${i}`);
    assert.deepEqual(spans("score"), byScore.map((p) => String(p.id)), `score order, step ${i}`);
    assert.deepEqual(spans("raw"), people.map((p) => String(p.id)), `source, step ${i}`);
    const first = byCode.length > 0 && byCode[0].name <= draft;
    assert.equal(target.querySelector("p.early").textContent, `${people.filter((p) => p.name < "m").length} ${first}`, `early, step ${i}`);
  };
  check(-1);
  assert.deepEqual(spans("code"), ["Alice", "Zoe", "bob", "émile"]);
  assert.deepEqual(spans("locale"), ["Alice", "bob", "émile", "Zoe"]);

  let r = 2024;
  const rand = (n) => ((r = (Math.imul(r, 1103515245) + 12345) >>> 0), (r >>> 8) % n);
  // Case, accents, a decomposed é (collates equal to é), kana, digits, spaces.
  const seen = new Set();
  const parts = ["a", "A", "b", "B", "e", "é", "é", "z", "Z", "あ", "ア", "1", "10", " ", "ß", "ss"];
  for (let i = 0; i < 1000; i++) {
    let name = "";
    for (let j = rand(3); j >= 0; j--) name += parts[rand(parts.length)];
    if (rand(4) === 0) name = people.length ? people[rand(people.length)].name : name; // reuse a name
    const o = [0, 0, 1, 1, 2, 3, 4][rand(7)];
    const k = rand(1000);
    draft = name;
    type(target.querySelector("input.name"), name);
    type(target.querySelector("input.op"), String(o));
    type(target.querySelector("input.x"), String(k));
    click(target.querySelector("button.go"));
    const n = people.length;
    if (o === 0) people.push({ id: nextId++, name, score: k % 7 });
    if (o === 1 && n > 0) people[k % n] = { ...people[k % n], name };
    if (o === 2 && n > 0) people.splice(k % n, 1);
    if (o === 3) people.sort((a, b) => (a.name > b.name ? -1 : a.name < b.name ? 1 : 0));
    if (o === 4 && n > 0) people[k % n] = { ...people[k % n], score: k % 5 };
    check(i);
    seen.add(name);
  }
  if (backend !== "js") {
    // Unused names were swept, so ranks were rebuilt after ids were freed and reused.
    const m = [...$engine.wasm_modules].at(-1);
    assert.ok(seen.size > 256 && $engine.wasm_string_count(m) < seen.size, `swept: ${$engine.wasm_string_count(m)} of ${seen.size}`);
  }
});

test("Sorter: keyed sorts (radix, merge on keys, NaN fallback) order exactly as the comparator", async () => {
  const { default: Sorter } = await load("Sorter");
  const target = fresh();
  $.mount(Sorter, target);
  const ids = (cls) => [...target.querySelectorAll(`p.${cls} span`)].map((s) => Number(s.textContent));
  // The compiled engines sort by bottom-up merge sort (`b` first only if
  // cmp(a, b) > 0), so where NaN makes a comparator inconsistent, order
  // follows that algorithm; the JS runtime uses the engine's own sort.
  const msort = (arr, cmp) => {
    if (backend === "js") return arr.toSorted(cmp);
    let idx = arr.map((_, i) => i), n = arr.length;
    for (let wd = 1; wd < n; wd *= 2) {
      const tmp = [];
      for (let lo = 0; lo < n; lo += 2 * wd) {
        const mid = Math.min(lo + wd, n), hi = Math.min(lo + 2 * wd, n);
        // Runs already in order are kept as they are.
        if (mid >= hi || !(cmp(arr[idx[mid - 1]], arr[idx[mid]]) > 0)) { tmp.push(...idx.slice(lo, hi)); continue; }
        let i = lo, j = mid;
        while (i < mid && j < hi) tmp.push(cmp(arr[idx[i]], arr[idx[j]]) > 0 ? idx[j++] : idx[i++]);
        while (i < mid) tmp.push(idx[i++]);
        while (j < hi) tmp.push(idx[j++]);
      }
      idx = tmp;
    }
    return idx.map((i) => arr[i]);
  };
  let items = [
    { id: 1, v: 2.5, w: 1, g: 3 },
    { id: 2, v: -1, w: 0.5, g: 3 },
    { id: 3, v: 2.5, w: 2, g: -7 },
  ];
  let nextId = 10;
  const orders = {
    v: (a, b) => a.v - b.v,
    gw: (a, b) => a.g - b.g || b.w - a.w,
    neg: (a, b) => -(a.g - b.g) || a.id - b.id,
    tern: (a, b) => (a.w < b.w ? -1 : a.w > b.w ? 1 : a.id - b.id),
    cond: (a, b) => (a.g === b.g ? b.id - a.id : a.g - b.g),
  };
  const check = (i) => {
    for (const [cls, cmp] of Object.entries(orders)) assert.deepEqual(ids(cls), msort(items, cmp).map((p) => p.id), `${cls}, step ${i}`);
    assert.deepEqual(ids("raw"), items.map((p) => p.id), `source, step ${i}`);
  };
  check(-1);
  let r = 777;
  const rand = (n) => ((r = (Math.imul(r, 1103515245) + 12345) >>> 0), (r >>> 8) % n);
  let nans = 0;
  for (let i = 0; i < 600; i++) {
    // Grow to a couple of hundred rows; NaN now and then, and cleared again.
    const o = i < 250 ? [0, 0, 0, 1, 5][rand(5)] : [0, 1, 1, 2, 3, 4, 5][rand(7)];
    const k = rand(1000);
    // NaN only in the first half; then the rows holding it are removed.
    const code = i < 300 && rand(60) === 0 ? 1 : rand(12) === 0 ? 2 + rand(4) : 0;
    const go = (o, k, code) => {
      for (const [cls, v] of [["op", o], ["x", k], ["c", code]]) type(target.querySelector(`input.${cls}`), String(v));
      click(target.querySelector("button.go"));
    };
    if (i === 300) {
      for (let at; (at = items.findIndex((p) => Number.isNaN(p.v))) >= 0; ) {
        go(2, at, 0);
        items.splice(at, 1);
      }
    }
    go(o, k, code);
    const v = [(k - 500) / 7, NaN, Infinity, -Infinity, -0, k][code];
    const n = items.length;
    if (o === 0) items.push({ id: nextId++, v, w: (k % 13) / 4, g: k % 2 === 0 ? k % 9 : k * 100003 });
    if (o === 1 && n > 0) items[k % n] = { ...items[k % n], v };
    if (o === 2 && n > 0) items.splice(k % n, 1);
    if (o === 3) items = msort(items, (a, b) => a.w - b.w);
    if (o === 4) items = msort(items, (a, b) => b.g - a.g || a.id - b.id);
    if (o === 5 && n > 0) items[k % n] = { ...items[k % n], g: k % 4 };
    if (items.some((p) => Number.isNaN(p.v))) nans++;
    check(i);
  }
  assert.ok(items.length > 100 && nans > 50 && nans <= 300, `rows ${items.length}, steps with NaN ${nans}`);
});

test("Theme: $effect runs after mount and on change (cleanup first, and on destroy); $context reaches the child", async () => {
  const { default: Theme } = await load("Theme");
  const target = fresh();
  delete document.body.dataset.theme;
  delete document.body.dataset.cleanups;
  const app = $.mount(Theme, target);
  const label = () => target.querySelector("span.label").textContent;
  assert.equal(label(), "Theme: light", "the child read the context");
  assert.equal(document.body.dataset.theme, undefined, "not yet: effects run once the component is in the document");
  await tick();
  assert.equal(document.body.dataset.theme, "light");
  assert.equal(document.body.dataset.cleanups, undefined);
  click(target.querySelector("button.toggle"));
  await tick();
  assert.equal(document.body.dataset.theme, "dark", "ran again when what it read changed");
  assert.equal(document.body.dataset.cleanups, "1", "the cleanup of the previous run first");
  assert.equal(label(), "Theme: dark", "the context value is live");
  app.destroy();
  assert.equal(document.body.dataset.cleanups, "2", "and the cleanup on destroy");
  click(target.querySelector("button.toggle") ?? document.createElement("button"));
  await tick();
  assert.equal(document.body.dataset.theme, "dark", "a destroyed component's effect is gone");
});

test("Loader: {#await} shows pending, then the value or the error; stale promises are ignored", async () => {
  const { default: Loader } = await load("Loader");
  const target = fresh();
  $.mount(Loader, target);
  const text = (sel) => target.querySelector(sel)?.textContent ?? null;
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  assert.equal(text("p.value"), "first value", "not a promise: the value at once");
  assert.equal(text("span.short"), "11 characters");
  assert.equal(text("p.pending"), null);

  click(target.querySelector("button.ok"));
  await wait(0);
  assert.equal(text("p.pending"), "Loading… (run 1)");
  assert.equal(text("p.value"), null);
  assert.equal(text("span.short"), null, "the short form shows nothing while pending");
  await wait(40);
  assert.equal(text("p.value"), "run 1: value after 20ms");
  assert.equal(text("p.pending"), null);
  const valueEl = target.querySelector("p.value");

  click(target.querySelector("button.ng"));
  await wait(40);
  assert.equal(text("p.error"), "run 2: failed");
  assert.equal(text("p.value"), null);

  // A slow promise replaced by a fast one: only the fast one shows, even after the slow one settles.
  click(target.querySelector("button.slow"));
  click(target.querySelector("button.ok"));
  await wait(40);
  assert.equal(text("p.value"), "run 4: value after 20ms");
  await wait(80);
  assert.equal(text("p.value"), "run 4: value after 20ms", "the replaced promise was ignored");

  click(target.querySelector("button.now"));
  await wait(0);
  assert.equal(text("p.value"), "immediate value");
  assert.notEqual(target.querySelector("p.value"), valueEl, "new branch block after the error");
  const same = target.querySelector("p.value");
  click(target.querySelector("button.ok"));
  await wait(40);
  assert.equal(text("p.value"), "run 5: value after 20ms");
  assert.notEqual(target.querySelector("p.value"), same, "pending in between: the then-block is made again");
});

test("Ledger: delta-maintained counts and sums always equal a full recount", async () => {
  const { default: Ledger } = await load("Ledger");
  const target = fresh();
  $.mount(Ledger, target);
  const incr = () => target.querySelector("p.incr").textContent;
  const full = () => target.querySelector("p.full").textContent;
  let r = 12345;
  const rand = (n) => ((r = (Math.imul(r, 1103515245) + 12345) >>> 0), (r >>> 8) % n);
  for (let i = 0; i < 1000; i++) {
    // Mostly in-place edits and pushes, sometimes reshaping operations.
    const o = rand(10) < 7 ? [0, 1, 2, 7][rand(4)] : 3 + rand(4);
    type(target.querySelector("input.op"), String(o));
    type(target.querySelector("input.x"), String(rand(1000)));
    click(target.querySelector("button.go"));
    assert.equal(incr(), full(), `after step ${i} (op ${o})`);
  }
});

test("destroying instances frees their frames and arrays for reuse", async () => {
  const { default: Tasks } = await load("Tasks");
  const target = fresh();
  const memory = () => Math.max(0, ...[...$engine.wasm_modules].map((m) => m.x.a.buffer.byteLength));
  for (let i = 0; i < 50; i++) $.mount(Tasks, target).destroy();
  const after50 = memory();
  for (let i = 0; i < 500; i++) $.mount(Tasks, target).destroy();
  assert.equal(memory(), after50, "no growth: freed memory is reused");
});

test("strings typed from JS do not pile up in the string table", async () => {
  const { default: Counter } = await load("Counter");
  const target = fresh();
  const app = $.mount(Counter, target);
  const input = target.querySelector("input");
  for (let i = 0; i < 2000; i++) type(input, "input" + i);
  assert.equal(target.querySelector("button").textContent.split(":")[0], "input1999");
  if (backend !== "js") {
    const max = Math.max(...[...$engine.wasm_modules].map((m) => $engine.wasm_string_count(m)));
    assert.ok(max < 400, `string table stays bounded (largest: ${max})`);
  }
  app.destroy();
});

test("Focus: bind:this sets the element after mount, null when its block goes away", async () => {
  const { default: Focus } = await load("Focus");
  const target = fresh();
  const m = $.mount(Focus, target);
  await tick();
  const input = target.querySelector("input");
  assert.equal(document.activeElement, input, "the $effect saw the element and focused it");
  assert.equal(target.querySelector("span").textContent, "12");
  assert.equal(target.querySelector("output").textContent, "Note");
  click(target.querySelector("button"));
  await tick();
  assert.equal(target.querySelector("p"), null);
  assert.equal(target.querySelector("output").textContent, "none", "the {#if} block went away: back to null");
  click(target.querySelector("button"));
  await tick();
  assert.equal(target.querySelector("output").textContent, "Note", "a new <p>: set again");
  m.destroy?.();
});

test("destroy removes DOM and stops effects", async () => {
  const { default: Counter } = await load("Counter");
  const target = fresh();
  const app = $.mount(Counter, target);
  assert.ok(target.querySelector("button"));
  app.destroy();
  assert.equal(target.innerHTML, "");
});
});
}
