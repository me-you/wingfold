// `$state` and `$derived` inside functions: each call has its own, in `.wf.ts` modules and in
// components, in the browser and on the server; names of a function hide the component's.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { JSDOM } from "jsdom";

const root = resolve(import.meta.dirname, "..");
const runtime = join(root, "packages/runtime/src/index.ts");
const serverRuntime = join(root, "packages/runtime/src/server.ts");
const wf = join(root, "target/debug/wingfold");
const src = mkdtempSync(join(tmpdir(), "wf-local-src-"));

writeFileSync(
  join(src, "store.wf.ts"),
  `export function counter(start: number) {
  let n = $state(start)
  const double = $derived(n * 2)
  return { get n() { return n }, get double() { return double }, add() { n++ } }
}
export const todo = (title: string) => {
  let done = $state(false)
  let tags = $state<string[]>([])
  return { title, get done() { return done }, get tags() { return tags }, flip() { done = !done; tags.push("t") } }
}
`,
);
writeFileSync(
  join(src, "Local.wf"),
  `<script lang="ts">
  import { counter, todo } from "./store.wf.ts"
  let n = $state<i32>(100)
  let todos = $state<any[]>([todo("a"), todo("b")])
  const one = counter(1)
  const two = counter(10)
  function toggler() {
    let on = $state(false)
    return { get on() { return on }, flip() { on = !on } }
  }
  const t = toggler()
  function sum(n: number) { n++; return n }
  function add() { todos.push(todo("c")) }
  function up() { n++ }
</script>
<button class="one" onclick={() => one.add()}>1</button><button class="two" onclick={() => two.add()}>2</button>
<button class="t" onclick={() => t.flip()}>t</button><button class="add" onclick={add}>a</button><button class="up" onclick={up}>u</button>
<p>{one.n}/{one.double} {two.n}/{two.double} {t.on ? "on" : "off"} {n} {sum(5)}</p>
<ul>{#each todos as todo (todo.title)}<li onclick={() => todo.flip()}>{todo.title}{todo.done ? "!" : ""}{todo.tags.length}</li>{/each}</ul>
`,
);
const sources = ["store.wf.ts", "Local.wf"].map((f) => join(src, f));
const build = (rt, ...flags) => {
  const dir = mkdtempSync(join(tmpdir(), "wf-local-"));
  execFileSync(wf, ["build", ...sources, "--out", dir, "--runtime", rt, ...flags], { stdio: "pipe" });
  return dir;
};
const ssr = build(serverRuntime, "--ssr");

let $;
before(async () => {
  const dom = new JSDOM("<!doctype html><body></body>");
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  $ = await import(runtime);
});

for (const flag of ["--auto", "--static-js", "--wasm", "--dynamic-js"]) {
  test(`${flag}: each call has its own state, and what shows it updates`, async () => {
    const { default: Local } = await import(join(build(runtime, flag), "Local.js"));
    const el = document.body.appendChild(document.createElement("div"));
    el.innerHTML = "<!--[-->" + (await import(join(ssr, "Local.js"))).default({}) + "<!--]-->";
    const first = el.querySelector("p");
    const text = () => el.querySelector("p").textContent + " " + el.querySelector("ul").textContent;
    assert.equal(text(), "1/2 10/20 off 100 6 a0b0", "the server's");
    $.hydrate(Local, el);
    assert.equal(el.querySelector("p"), first, "taken over");
    const click = async (e) => {
      e.dispatchEvent(new window.MouseEvent("click", { bubbles: true }));
      await new Promise((r) => setTimeout(r, 0));
    };
    const b = (c) => el.querySelector("button." + c);
    await click(b("one"));
    await click(b("one"));
    await click(b("two"));
    await click(b("t"));
    await click(b("up"));
    await click(el.querySelectorAll("li")[1]);
    await click(b("add"));
    assert.equal(text(), "3/6 11/22 on 101 6 a0b!1c0");
    await click(el.querySelectorAll("li")[2]);
    await click(b("t"));
    assert.equal(text(), "3/6 11/22 off 101 6 a0b!1c!1");
  });
}

test("a $state that is not the value of a variable is an error with its place", () => {
  writeFileSync(join(src, "bad.wf.ts"), `export function f() {\n  return { on: $state(false) }\n}\nexport class A { n = $state(0) }\nexport const [a] = $state([1])\n`);
  const r = spawnSync(wf, ["check", join(src, "bad.wf.ts")], { encoding: "utf8" });
  assert.notEqual(r.status, 0);
  const out = r.stdout + r.stderr;
  assert.equal(out.match(/WF104/g)?.length, 3, out);
  assert.match(out, /bad\.wf\.ts:2:16/);
});

test("$derived.heavy in a module works when the server renders", async () => {
  writeFileSync(join(src, "doubled.wf.ts"), `function big(n: number) { return n * 2 }\nlet n = $state(21)\nexport const twice = $derived.heavy(big(n))\n`);
  writeFileSync(join(src, "Heavy.wf"), `<script lang="ts">import { twice } from "./doubled.wf.ts"</script><p>{twice}</p>\n`);
  const dir = mkdtempSync(join(tmpdir(), "wf-heavy-ssr-"));
  execFileSync(wf, ["build", join(src, "doubled.wf.ts"), join(src, "Heavy.wf"), "--out", dir, "--runtime", serverRuntime, "--ssr"], { stdio: "pipe" });
  assert.match((await import(join(dir, "Heavy.js"))).default({}), /42/);
});
