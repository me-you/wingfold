// The runtime's parts (engine, heavy, engine-worker): a page fetches the ones its components
// use, components of components included, and is told about them in its HTML.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");

test("pages preload the parts they use, and only those", async () => {
  const app = mkdtempSync(join(tmpdir(), "wf-parts-"));
  const put = (f, s) => (mkdirSync(dirname(join(app, f)), { recursive: true }), writeFileSync(join(app, f), s));
  put("routes/+page.wf", `<script lang="ts">\n  let open = $state(false)\n</script>\n<button onclick={() => (open = !open)}>{open ? "a" : "b"}</button>\n`);
  put("lib/Rows.wf", `<script lang="ts" engine="wasm">\n  interface R { id: i32; n: i32 }\n  let rows = $state<R[]>([{ id: 1, n: 2 }])\n  function up() { rows[0].n++ }\n</script>\n<ul onclick={up}>{#each rows as r (r.id)}<li>{r.n}</li>{/each}</ul>\n`);
  put("lib/Outer.wf", `<script>\n  import Rows from "./Rows.wf"\n</script>\n<Rows />\n`);
  put("routes/rows/+page.wf", `<script>\n  import Outer from "../../lib/Outer.wf"\n</script>\n<Outer />\n`);
  put("routes/heavy/+page.wf", `<script lang="ts">\n  let n = $state("a")\n  let up = $derived.heavy(n.toUpperCase())\n</script>\n<p>{up}</p>\n`);
  const out = join(app, "../", app.split("/").pop() + "-out");
  execFileSync(wf, ["kit", "build", app, "--out", out, "--no-hash"], { stdio: "pipe" });
  const { default: built } = await import(join(out, "server/app.js"));
  const parts = (path) => {
    const view = built.routes.find((r) => r.path === path);
    return view.preload.filter((u) => u.endsWith(".js")).map((u) => u.split("/").pop());
  };
  assert.deepEqual(parts("/"), []);
  assert.deepEqual(parts("/rows"), ["engine.js", "ops.js", "Outer.js", "Rows.js"], "and the components it imports");
  assert.deepEqual(parts("/heavy"), ["heavy.js"]);
  assert.match(readFileSync(join(out, "client/_wf/routes.js"), "utf8"), /runtime\/engine\.js/);
  // What every page loads knows nothing of the parts.
  assert.doesNotMatch(readFileSync(join(out, "client/_wf/runtime/index.js"), "utf8"), /engine\.js|ops\.js|heavy\.js|new Worker/);
});
