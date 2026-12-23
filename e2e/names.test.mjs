// Names in the user's code and in the code the compiler writes: a component may use another of
// its own name or itself, and a name the compiler keeps is an error, never broken output.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, globSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const modes = [["--auto"], ["--ssr"], ["--static-js"], ["--wasm"], ["--dynamic-js"], ["--wasm", "--wasm-load", "import"], ["--worker-files"], ["--dev"]];

function folder(files) {
  const dir = mkdtempSync(join(tmpdir(), "wf-names-"));
  for (const [f, s] of Object.entries(files)) (mkdirSync(dirname(join(dir, f)), { recursive: true }), writeFileSync(join(dir, f), s));
  return dir;
}
const syntax = (file) => {
  const copy = file + ".check.mjs";
  cpSync(file, copy);
  const r = spawnSync(process.execPath, ["--check", copy], { encoding: "utf8" });
  assert.equal(r.status, 0, file + "\n" + r.stderr);
};

const app = {
  "lib/ui/Button.wf": `<script lang="ts">\n  let { label }: { label: string } = $props()\n</script>\n<button>{label}</button>\n`,
  "lib/Button.wf": `<script lang="ts">\n  import Button from "./ui/Button.wf"\n  let { label }: { label: string } = $props()\n</script>\n<b><Button label={label} /></b>\n`,
  "lib/Tree.wf": `<script lang="ts">\n  import Tree from "./Tree.wf"\n  let { n }: { n: i32 } = $props()\n</script>\n<ul><li>{n}</li>{#if n > 0}<Tree n={n - 1} />{/if}</ul>\n`,
  "lib/todo-item.wf": `<i>item</i>\n`,
  "lib/delete.wf": `<i>delete</i>\n`,
  "routes/+page.wf": `<script lang="ts">\n  import Button from "../lib/Button.wf"\n  import Tree from "../lib/Tree.wf"\n  import Item from "../lib/todo-item.wf"\n  import Delete from "../lib/delete.wf"\n</script>\n<Button label="ok" /><Tree n={2} /><Item /><Delete />\n`,
};

test("a component that wraps one of its own name, one that uses itself, any file name", async () => {
  const dir = folder(app);
  for (const mode of modes) {
    const out = join(dir, "..", dir.split("/").pop() + mode.join(""));
    execFileSync(wf, ["build", join(dir, "lib"), "--out", out, ...mode], { stdio: "pipe" });
    const files = globSync("**/*.js", { cwd: out });
    assert.ok(files.length >= 5, files.join());
    for (const f of files) syntax(join(out, f));
  }
  const report = JSON.parse(spawnSync(wf, ["check", ".", "--types", "--tsc", join(root, "e2e/node_modules/typescript/bin/tsc"), "--json"], { cwd: dir, encoding: "utf8" }).stdout);
  assert.deepEqual(report.diagnostics, []);
  const out = dir + "-kit";
  for (const args of [[], ["--no-minify"]]) {
    execFileSync(wf, ["kit", "build", dir, "--out", out, ...args], { stdio: "pipe" });
    for (const f of globSync("**/*.js", { cwd: out })) syntax(join(out, f));
  }
  const { default: built } = await import(join(out, "server/app.js"));
  const page = { html: built.routes.find((r) => r.path === "/").page({ data: {}, params: {} }).replace(/<!--.*?-->/g, "") };
  assert.match(page.html, /<b><button>ok<\/button><\/b><ul><li>2<\/li><ul><li>1<\/li><ul><li>0<\/li><\/ul><\/ul><\/ul><i>item<\/i><i>delete<\/i>/);
});

const errors = (src, name = "X.wf") => {
  const dir = folder({ [name]: src });
  const r = spawnSync(wf, ["check", join(dir, name), "--json"], { encoding: "utf8" });
  return JSON.parse(r.stdout).diagnostics.map((d) => d.code).filter((c) => c.startsWith("WF10"));
};

test("names the compiler keeps, and export in <script>, are errors", () => {
  assert.deepEqual(errors(`<script>\n  import $ from "jquery"\n</script>\n<p>{$("a").length}</p>\n`), ["WF105"]);
  assert.deepEqual(errors(`<script host>\n  import { $engine } from "./x.js"\n</script>\n<p>{$engine}</p>\n`), ["WF105"]);
  assert.deepEqual(errors(`<script>\n  let xs = $state([1])\n</script>\n{#each xs as $n}<p>{$n}</p>{/each}\n`), ["WF105"]);
  assert.deepEqual(errors(`export let $t0 = $state(0)\n`, "x.wf.ts"), ["WF105"]);
  assert.deepEqual(errors(`<script>\n  const $store = 1\n  const $el = 2\n</script>\n<p>{$store}{$el}</p>\n`), []);
  assert.deepEqual(errors(`<script>\n  export const a = 1\n</script>\n<p>{a}</p>\n`), ["WF106"]);
  assert.deepEqual(errors(`<script lang="ts">\n  export interface A { a: i32 }\n  export type B = string\n  let b = $state<B>("")\n</script>\n<p>{b}</p>\n`), []);
  assert.deepEqual(errors(`export const a = 1\n`, "x.wf.ts"), []);
});

test("every $ name the compiler writes is one it keeps", () => {
  const out = mkdtempSync(join(tmpdir(), "wf-names-out-"));
  const names = new Set();
  for (const [k, mode] of modes.entries()) {
    for (const src of ["examples/*.wf", "e2e/list-fixtures/**/*.wf", "e2e/heavy-fixtures/**/*.wf", "e2e/rs-fixtures/*.wf", "e2e/await-fixtures/**/*.wf"]) {
      for (const f of globSync(src, { cwd: root })) spawnSync(wf, ["build", join(root, f), "--out", join(out, String(k), dirname(f)), ...mode]);
    }
  }
  for (const f of globSync("**/*.js", { cwd: out })) {
    for (const m of readFileSync(join(out, f), "utf8").matchAll(/(?:const|let|function|import|as|,|\()\s*(\$[\w$]*)(?=\s*(?:[=,)(]|from\b))/g)) names.add(m[1]);
  }
  assert.ok(names.has("$t0") && names.has("$engine") && names.size > 20, [...names].join());
  const free = [...names].filter((n) => !errors(`<script host>\n  const ${n} = 1\n</script>\n<p>x</p>\n`).includes("WF105"));
  assert.deepEqual(free, []);
});

test("two sources of one output are an error before anything is written", () => {
  const wrapper = `<script>\n  import { twice } from "./Widget"\n</script>\n<p>{twice}</p>\n`;
  const page = `<p>x</p>\n`;
  for (const [other, all] of [["Widget.wf.ts", 1], ["Widget.ts", 1], ["widget.ts", 1], ["Widget.tsx", 0]]) {
    const dir = folder({ "routes/+page.wf": page, "lib/Widget.wf": wrapper, [`lib/${other}`]: `export const twice = 42\n` });
    // (A folder that does not tell the two names apart has only one of them.)
    if (globSync("lib/*", { cwd: dir }).length < 2) continue;
    const runs = [["kit", "build", dir, "--out", dir + "-kit"], ...(all ? [["build", join(dir, "lib"), "--out", dir + "-out"], ["build", join(dir, "lib"), "--out", dir + "-ssr", "--ssr"]] : [])];
    for (const args of runs) {
      const r = spawnSync(wf, args, { encoding: "utf8" });
      const text = r.stdout + r.stderr;
      assert.notEqual(r.status, 0, args.join(" ") + "\n" + text);
      assert.match(text, /Widget\.wf/);
      assert.ok(text.includes(other) && /Rename one of them/.test(text), text);
      assert.ok(!existsSync(join(args[args.indexOf("--out") + 1], "lib/Widget.js")) && !globSync("**/*idget*.js", { cwd: args[args.indexOf("--out") + 1] }).length, "nothing written");
    }
  }
  // The worker of a component's $derived.heavy is a file too.
  const dir = folder({
    "Sum.wf": `<script lang="ts">\n  let n = $state(3)\n  function big(n: number): number { return n * 2 }\n  let d = $derived.heavy(big(n))\n</script>\n<p>{d}</p>\n`,
    "Sum.heavy.ts": `export const a = 1\n`,
  });
  const r = spawnSync(wf, ["build", dir, "--out", dir + "-out", "--worker-files"], { encoding: "utf8" });
  assert.notEqual(r.status, 0);
  assert.match(r.stderr, /Sum\.heavy\.js/);
  // The same file given twice is not a clash.
  const one = folder({ "a/A.wf": page });
  assert.equal(spawnSync(wf, ["build", one, join(one, "a/A.wf"), "--out", one + "-out"]).status, 0);
});
