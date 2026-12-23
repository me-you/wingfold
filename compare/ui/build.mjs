// Builds every app with the same Vite (same minifier, same target) into dist/<app>/.
// Wingfold's component is compiled by the wingfold CLI first (JS output, and forced WASM output).
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { build } from "vite";
import react from "@vitejs/plugin-react";
import vue from "@vitejs/plugin-vue";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import solid from "@solidjs/vite-plugin";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const wf = process.env.WF_BIN ?? join(root, "target/release/wingfold");
const template = readFileSync(join(here, "shared/index.html"), "utf8");

// wingfold: compile Bench.wf three times.
// The default (auto: for this component, run-time tracking), WASM forced, static JS forced.
for (const [dir, flag] of [["js", "--auto"], ["wasm", "--wasm"], ["static", "--static-js"]]) {
  const out = join(here, "apps/wf/gen", dir);
  rmSync(out, { recursive: true, force: true });
  execFileSync(wf, ["build", join(here, "apps/wf/src/Bench.wf"), "--out", out, "--runtime", "/rt/index.js", flag], { stdio: "inherit" });
  writeFileSync(join(here, `apps/wf/src/main-${dir}.js`), `import { mount } from "/rt/index.js";\nimport Bench from "../gen/${dir}/Bench.js";\nmount(Bench, document.getElementById("main"));\n`);
}

const apps = [
  { name: "react", dir: "react", entry: "/src/main.jsx", plugins: [react()] },
  { name: "vue", dir: "vue", entry: "/src/main.js", plugins: [vue()] },
  { name: "svelte", dir: "svelte", entry: "/src/main.js", plugins: [svelte()] },
  { name: "solid", dir: "solid", entry: "/src/main.jsx", plugins: [solid()] },
  { name: "vanilla", dir: "vanilla", entry: "/src/main.js", plugins: [] },
  { name: "wf-js", dir: "wf", entry: "/src/main-js.js", plugins: [] },
  { name: "wf-wasm", dir: "wf", entry: "/src/main-wasm.js", plugins: [] },
  { name: "wf-static", dir: "wf", entry: "/src/main-static.js", plugins: [] },
];
const only = process.argv[2];
for (const app of apps) {
  if (only && app.name !== only) continue;
  const appRoot = join(here, "apps", app.dir);
  const html = `index-${app.name}.html`;
  writeFileSync(join(appRoot, html), template.replace("__NAME__", app.name).replace("__ENTRY__", app.entry));
  const outDir = join(here, "dist", app.name);
  mkdirSync(outDir, { recursive: true });
  await build({
    root: appRoot,
    publicDir: join(here, "public"),
    logLevel: "warn",
    plugins: app.plugins,
    resolve: { alias: Object.fromEntries(["index", "engine", "heavy", "engine-worker"].map((f) => [`/rt/${f}.js`, join(root, `packages/runtime/src/${f}.ts`)])) },
    define: { "process.env.NODE_ENV": '"production"' },
    build: { outDir, emptyOutDir: true, target: "esnext", minify: process.env.NO_MINIFY ? false : undefined, rollupOptions: { input: join(appRoot, html) } },
  });
  rmSync(join(appRoot, html));
  console.log("built", app.name);
}
