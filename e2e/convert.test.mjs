// wingfold convert (crates/wingfold_convert): Vue SFCs and React function components → .wf.
// The fixtures (e2e/convert-fixtures) are converted, checked (wingfold check), built
// (wingfold build) and run in jsdom: what they did in Vue / React, they do in wf.
// What can't be converted is reported (WF701–WF704, as wingfold check --json).
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const runtimePath = join(root, "packages/runtime/src/index.ts");
const out = mkdtempSync(join(tmpdir(), "wf-convert-"));
let report;
let $;

before(async () => {
  const r = spawnSync(wf, ["convert", join(root, "e2e/convert-fixtures"), "--out", out, "--json"], { encoding: "utf8" });
  report = JSON.parse(r.stdout);
  assert.equal(r.status, 1, "errors (the Hard fixtures): exit 1");
  const dom = new JSDOM("<!doctype html><html><head></head><body></body></html>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtimePath);
});

const read = (p) => readFileSync(join(out, p), "utf8");
const at = (file) => report.diagnostics.filter((d) => d.file.endsWith(file));

test("the report: every file, wingfold check run on the output, what could not be converted (in wingfold check --json's shape)", () => {
  assert.equal(report.checked, true, "wingfold fmt and wingfold check ran on what was written");
  assert.deepEqual(report.files.map((f) => f.outputs.map((o) => o.slice(out.length + 1))).flat().sort(), ["react/Card.wf", "react/Hard.wf", "react/TodoApp.wf", "vue/Badge.wf", "vue/Counter.wf", "vue/Hard.wf", "vue/Options.wf"]);
  for (const f of ["Counter.vue", "Badge.vue", "Options.vue", "TodoApp.tsx", "Card.tsx"]) {
    assert.deepEqual(at(f).filter((d) => d.severity === "error"), [], `${f}: converted without errors`);
  }
  for (const f of ["Counter.wf", "Badge.wf", "Options.wf", "TodoApp.wf", "Card.wf"]) assert.deepEqual(at(f), [], `${f}: wingfold check has nothing to say`);
  const d = at("Counter.vue")[0];
  assert.deepEqual([d.code, d.severity, d.line, d.column, d.source], ["WF701", "warning", 23, 1, "wingfold convert"], "watch → $effect: an approximation, with where it was");
  assert.ok(d.help && d.endLine >= d.line);
  const vueHard = at("vue/Hard.vue").map((x) => [x.code, x.line]);
  assert.deepEqual(vueHard, [["WF702", 2], ["WF702", 4], ["WF702", 8], ["WF702", 8], ["WF702", 9]], "nextTick, defineExpose, v-html, a custom directive, <component :is>");
  const reactHard = at("react/Hard.tsx").map((x) => x.message);
  assert.ok(reactHard.some((m) => m.includes("a class component")) && reactHard.some((m) => m.includes("useTodos")) && reactHard.some((m) => m.includes("dangerouslySetInnerHTML")));
  assert.equal(report.errors, report.diagnostics.filter((x) => x.severity === "error").length);
});

test("Vue: what the converted code says (props, emits, refs, computed, watch, template)", () => {
  const c = read("vue/Counter.wf");
  assert.match(c, /let \{ label = 'Count', start = 0, onchange, footer \}: \{ label\?: string; start\?: number; onchange\?: \(value: number\) => void; footer\?: Snippet<\[any\]> \} = \$props\(\)/);
  assert.match(c, /let count = \$state\(start\)/);
  assert.match(c, /let double = \$derived\(count \* 2\)/);
  assert.match(c, /onchange\?\.\(count\)/, "emit('change', …)");
  assert.match(c, /import Badge from "\.\/Badge\.wf"/);
  assert.match(c, /class:big=\{big\}/);
  assert.match(c, /\{#each items as it, i \(i\)\}/);
  assert.match(c, /\{#if footer\}\{@render footer\(\{ count: count \}\)\}\{:else\}/);
  assert.doesNotMatch(c, /\.value\b/);
  const o = read("vue/Options.wf");
  assert.match(o, /let total = \$state\(0\)/);
  assert.match(o, /let label = \$derived\(`Total \$\{total\}`\)/);
  assert.match(o, /onreached\?\.\(total\)/, "this.$emit('reached', …)");
  assert.doesNotMatch(o, /this\./);
});

test("React: what the converted code says (useState, useMemo, derived values, bind:value, map, &&, snippets)", () => {
  const t = read("react/TodoApp.wf");
  assert.match(t, /let todos = \$state<Todo\[\]>\(\[\]\)/);
  assert.match(t, /let visible = \$derived\(todos\.filter/);
  assert.match(t, /let left = \$derived\(todos\.filter\(\(t\) => !t\.done\)\.length\)/, "a value computed from state: $derived");
  assert.match(t, /todos = \[\.\.\.todos, \{ id: todos\.length \+ 1/, "setTodos(prev => …): prev is the state");
  assert.match(t, /<input bind:this=\{input\} bind:value=\{draft\} \/>/, "value + onChange: bind:value");
  assert.match(t, /bind:checked=\{showDone\}/);
  assert.match(t, /\{#each visible as t \(t\.id\)\}/);
  assert.match(t, /\{#snippet heading\(\)\}<h2 class="title">\{title\}<\/h2>\{\/snippet\}/, "JSX as a prop: a snippet");
  assert.match(t, /style="color: red; font-size: 12px"/);
  assert.match(t, /function add\(e: Event\)/, "React.FormEvent → Event");
  assert.match(read("react/Card.wf"), /heading\?: Snippet;[\s\S]*\{@render heading\?\.\(\)\}[\s\S]*\{@render children\?\.\(\)\}/);
});

test("the converted components run: Vue (Counter, Options) and React (TodoApp in Card), built with wingfold build", async () => {
  const built = mkdtempSync(join(tmpdir(), "wf-convert-built-"));
  const files = ["vue/Counter.wf", "vue/Badge.wf", "vue/Options.wf", "react/TodoApp.wf", "react/Card.wf"].map((f) => join(out, f));
  execFileSync(wf, ["build", ...files, "--out", built, "--runtime", runtimePath, "--dynamic-js"], { stdio: "pipe" });
  // wingfold build keeps the inputs' folders under --out (vue/, react/)
  const load = async (name) => (await import(join(built, name + ".js"))).default;
  const fresh = () => {
    document.body.innerHTML = "";
    const t = document.createElement("div");
    document.body.append(t);
    return t;
  };
  const click = (el) => el.dispatchEvent(new window.MouseEvent("click", { bubbles: true, cancelable: true }));
  const tick = () => new Promise((r) => setTimeout(r, 5));

  // Vue: Counter
  const changes = [];
  let t = fresh();
  $.mount(await load("vue/Counter"), t, { start: 2, onchange: (v) => changes.push(v) });
  await tick(); // $effect's first run (after mounting, as in a browser)
  const q = (s) => t.querySelector(s);
  assert.equal(q(".inc").textContent, "Count: 2");
  assert.equal(q(".msg").textContent, "a few");
  assert.equal(q(".fallback").textContent, "footer", "the slot's fallback");
  click(q(".inc"));
  $.flush();
  await tick();
  assert.equal(q(".inc").textContent, "Count: 3");
  assert.equal(q(".double").textContent, "Doubled 6");
  assert.equal(q(".msg").textContent, "lots");
  assert.ok(q(".counter").classList.contains("big"), ":class");
  assert.deepEqual(changes, [3], "emit → the callback prop");
  assert.equal(q(".badge").textContent, "Changes 1", "watch: not on its first run, once per change");
  const input = q("input");
  input.value = "Yu";
  input.dispatchEvent(new window.Event("input", { bubbles: true }));
  $.flush();
  assert.equal(q(".hello").textContent, "Hello Yu", "v-model");
  assert.equal(q(".hello").getAttribute("style"), "font-weight: bold");
  assert.deepEqual([...t.querySelectorAll("li")].map((l) => l.textContent), ["0:a", "1:b"], "v-for");

  // Vue: the Options API
  const reached = [];
  t = fresh();
  $.mount(await load("vue/Options"), t, { step: 2, onreached: (v) => reached.push(v) });
  click(t.querySelector("button"));
  $.flush();
  click(t.querySelector("button"));
  $.flush();
  assert.equal(t.querySelector("button").textContent, "Total 4");
  assert.deepEqual([...t.querySelectorAll("li")].map((l) => l.textContent), ["2", "4"]);
  assert.deepEqual(reached, [4]);

  // React: TodoApp inside Card
  t = fresh();
  $.mount(await load("react/TodoApp"), t, {});
  assert.equal(t.querySelector(".card h2.title").textContent, "To do", "JSX as a prop: rendered by the child");
  assert.equal(t.querySelector(".none").textContent, "Nothing yet");
  const add = (title) => {
    const box = t.querySelector("form input");
    box.value = title;
    box.dispatchEvent(new window.Event("input", { bubbles: true }));
    t.querySelector("form").dispatchEvent(new window.Event("submit", { bubbles: true, cancelable: true }));
    $.flush();
  };
  add("one");
  add("two");
  add("three");
  assert.deepEqual([...t.querySelectorAll(".body li")].map((l) => l.textContent.trim()), ["one", "two", "three"]);
  assert.equal(t.querySelector("form input").value, "", "setDraft('') clears the bound input");
  assert.equal(t.querySelector(".left").textContent, "Left 3");
  assert.ok(t.querySelector(".many"), "left > 2 && …");
  click(t.querySelectorAll(".body li")[0]);
  $.flush();
  assert.equal(t.querySelector(".left").textContent, "Left 2");
  assert.ok(t.querySelectorAll(".body li")[0].classList.contains("done"));
  assert.equal(t.querySelector(".many"), null);
  const check = t.querySelector("label input");
  check.checked = false;
  check.dispatchEvent(new window.Event("change", { bubbles: true }));
  $.flush();
  assert.deepEqual([...t.querySelectorAll(".body li")].map((l) => l.textContent.trim()), ["two", "three"], "the checkbox (bind:checked) filters");
});
