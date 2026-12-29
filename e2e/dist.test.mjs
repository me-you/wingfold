// Distribution, the way a user meets it: the npm packages made by
// scripts/npm-pack.mjs are installed into an empty folder, `npx wingfold create`
// makes an app, the app installs them too, and its npm scripts (check, build,
// start, test) work: the launcher finds this machine's binary, the app's code finds
// @wingfold/kit's types, and the server answers.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { mkdirSync, cpSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const platform = `${process.platform}-${process.arch}`;

/**
 * The release binary, built once. npm-pack.mjs refuses one that carries the paths of the
 * computer it was built on. Outside CI they are rewritten and the symbols, which name
 * assembly files, removed (in a target folder of its own: other flags would rebuild
 * target/release each time).
 */
let binary;
function releaseBinary() {
  if (binary) return binary;
  const target = join(root, process.env.CI ? "target" : "target/dist");
  const flags = [`--remap-path-prefix=${homedir()}=~`, `--remap-path-prefix=${root}=wingfold`];
  const env = process.env.CI ? process.env : { ...process.env, CARGO_TARGET_DIR: target, CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f"), CARGO_PROFILE_RELEASE_STRIP: "symbols" };
  execFileSync("cargo", ["build", "--release", "--locked", "-q", "-p", "wingfold_cli"], { cwd: root, stdio: "inherit", env });
  return (binary = join(target, "release/wingfold"));
}
/**
 * For running a new app's own tests: without this test's NODE_TEST_CONTEXT, which would send the
 * results to this runner, and with a fixed output format (Node's default one differs by version).
 */
const { NODE_TEST_CONTEXT: _, ...testEnv } = process.env;
testEnv.NODE_OPTIONS = `${testEnv.NODE_OPTIONS ?? ""} --test-reporter=tap`.trim();
const has = (cmd) => spawnSync(cmd, ["--version"]).status === 0;

test(`npm packages (${platform}): install, wingfold create, check, build, start`, { timeout: 900_000 }, async () => {
  // The release binary: what the packages carry (the debug one is 10x bigger).
  releaseBinary();
  const out = mkdtempSync(join(tmpdir(), "wf-npm-"));
  execFileSync(process.execPath, [join(root, "scripts/npm-pack.mjs"), "--bin", `${platform}=${releaseBinary()}`, "--out", out], { stdio: "pipe" });
  const tgz = readdirSync(out).filter((f) => f.endsWith(".tgz")).map((f) => join(out, f));
  assert.equal(tgz.length, 7, "cli, cli-<platform>, compiler, kit, lsp, runtime, vite: " + tgz.join(", "));

  const npm = (cwd, ...a) => execFileSync("npm", [...a, "--no-audit", "--no-fund", "--loglevel=error"], { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
  const home = mkdtempSync(join(tmpdir(), "wf-user-"));
  const tool = join(home, "tool");
  execFileSync("mkdir", ["-p", tool]);
  npm(tool, "init", "-y");
  npm(tool, "install", ...tgz.filter((t) => /wingfold-cli-/.test(t)));
  assert.match(execFileSync("npx", ["wingfold", "--version"], { cwd: tool, encoding: "utf8" }), /^wingfold \d+\.\d+\.\d+/);
  assert.match(execFileSync("npx", ["wf", "--version"], { cwd: tool, encoding: "utf8" }), /^wingfold \d+\.\d+\.\d+/, "the short alias");

  // A new app, its dependencies from the same packages (as if from the registry).
  execFileSync("npx", ["wingfold", "create", "../my-app"], { cwd: tool, stdio: "pipe" });
  const app = join(home, "my-app");
  assert.ok(existsSync(join(app, "AGENTS.md")) && existsSync(join(app, ".claude/skills/wingfold-kit/references/llms-full.txt")), "the AI files");
  npm(app, "install", ...tgz, "typescript@5.9");
  const pkg = JSON.parse(readFileSync(join(app, "package.json"), "utf8"));
  assert.ok(pkg.devDependencies["@wingfold/kit"] && pkg.scripts.dev === "wingfold kit dev app");

  // The packages are JavaScript to Node (it does not take TypeScript from node_modules).
  for (const m of ["runtime", "runtime/server", "kit", "kit/node", "kit/bun", "kit/deno", "kit/test"]) {
    const r = spawnSync(process.execPath, ["-e", `await import("@wingfold/${m}")`, "--input-type=module"], { cwd: app, encoding: "utf8" });
    assert.equal(r.status, 0, `import "@wingfold/${m}": ${r.stderr}`);
  }

  // Before the first build (a new or cloned app has no $api.ts yet) and after it.
  const check = (when) => {
    const r = spawnSync("npx", ["wingfold", "check", "app", "--types", "--json"], { cwd: app, encoding: "utf8" });
    const report = JSON.parse(r.stdout);
    assert.equal(report.errors, 0, `${when}: ${JSON.stringify(report.diagnostics)}`);
    assert.equal(report.warnings, 0, `${when}: no warning (performance notes are behind --perf)`);
    assert.equal(r.status, 0, when);
  };
  assert.ok(!existsSync(join(app, "app/$api.ts")));
  check("a new app");
  npm(app, "run", "build");
  for (const g of ["$api.ts", "$env.ts", "$env.server.ts"]) assert.ok(existsSync(join(app, "app", g)), g);
  check("after a build");

  // npm test: tests/app.test.ts with @wingfold/kit/test (a build in .wf, jsdom), and its types.
  const t = spawnSync("npm", ["test"], { cwd: app, encoding: "utf8", env: testEnv });
  assert.equal(t.status, 0, t.stdout + t.stderr);
  assert.match(t.stdout, /^ℹ pass 5$/m);
  const tsc = spawnSync("npx", ["tsc", "-p", "tests"], { cwd: app, encoding: "utf8" });
  assert.equal(tsc.status, 0, "the test file and @wingfold/kit/test's types: " + tsc.stdout);

  const server = spawn("npm", ["start"], { cwd: app, env: { ...process.env, PORT: "3216" }, stdio: "ignore", detached: true });
  try {
    let res;
    for (let i = 0; i < 100 && !res; i++) {
      res = await fetch("http://127.0.0.1:3216/api/hello?name=npm").catch(() => null);
      if (!res) await new Promise((r) => setTimeout(r, 100));
    }
    assert.deepEqual(await res.json(), { hello: "npm" });
    const html = await (await fetch("http://127.0.0.1:3216/")).text();
    assert.match(html, /<title>my-app<\/title>/, "the app's name from wf.json's PUBLIC_SITE_NAME");
    assert.match(html.replace(/<!--[^>]*-->/g, ""), /Clicks: 1/);
  } finally {
    process.kill(-server.pid);
  }
});

test("a Vite project with the packages: vite build, the types of @wingfold/vite, wingfold test", { timeout: 900_000 }, () => {
  const out = mkdtempSync(join(tmpdir(), "wf-npm-"));
  execFileSync(process.execPath, [join(root, "scripts/npm-pack.mjs"), "--bin", `${platform}=${releaseBinary()}`, "--out", out], { stdio: "pipe" });
  const tgz = readdirSync(out).filter((f) => /^wingfold-(cli|compiler|runtime|vite)-/.test(f)).map((f) => join(out, f));
  const app = join(mkdtempSync(join(tmpdir(), "wf-vite-")), "app");
  cpSync(join(root, "e2e/vite-fixtures/app"), app, { recursive: true });
  writeFileSync(join(app, "vite.config.ts"), readFileSync(join(app, "vite.config.js"), "utf8"));
  rmSync(join(app, "vite.config.js"));
  writeFileSync(join(app, "tsconfig.json"), JSON.stringify({ compilerOptions: { module: "esnext", moduleResolution: "bundler", target: "es2022", lib: ["es2023", "dom", "dom.iterable"], strict: true, noEmit: true, skipLibCheck: true, allowImportingTsExtensions: true, types: ["@wingfold/runtime/env", "@wingfold/vite/client"] }, include: ["vite.config.ts", "src/main.ts"] }));
  const run = (cmd, ...a) => {
    const r = spawnSync(cmd, a, { cwd: app, encoding: "utf8" });
    assert.equal(r.status, 0, `${cmd} ${a.join(" ")}\n${r.stdout}${r.stderr}`);
    return r.stdout;
  };
  run("npm", "install", "-D", ...tgz, "vite@8", "typescript@5.9", "jsdom@31", "--no-audit", "--no-fund", "--loglevel=error");
  run("npx", "vite", "build");
  const js = readdirSync(join(app, "dist/assets")).filter((f) => f.endsWith(".js")).map((f) => readFileSync(join(app, "dist/assets", f), "utf8")).join("");
  assert.match(js, /Hanako/);
  assert.doesNotMatch(js, /setRoute|__wf_devtools/);
  run("npx", "tsc", "-p", ".");
  // The runtime as published (JavaScript), one copy for the component and `render`.
  mkdirSync(join(app, "tests"));
  writeFileSync(join(app, "src/Clicks.wf"), `<script lang="ts">\n  let n = $state(0)\n</script>\n<button onclick={() => n++}>{n}</button>\n`);
  writeFileSync(join(app, "tests/clicks.test.ts"), `import { test } from "node:test";
import assert from "node:assert/strict";
import { render } from "@wingfold/runtime/testing";
import Clicks from "../src/Clicks.wf";
test("a click", async () => { const c = await render(Clicks); await c.click("button"); assert.equal(c.text, "1"); });
`);
  const t = spawnSync("npx", ["wingfold", "test"], { cwd: app, encoding: "utf8", env: testEnv });
  assert.equal(t.status, 0, t.stdout + t.stderr);
  assert.match(t.stdout, /^ℹ pass 1$/m);
});

// The same packages with pnpm and Bun: the app's devDependencies point at the
// tarballs (and the platform package, an optional dependency of @wingfold/cli, through
// each one's overrides), then build, check and test with that package manager.
for (const pm of ["pnpm", "bun"]) {
  // (CI has both: there, a missing one is a failure.)
  const skip = !process.env.CI && !has(pm) && `${pm} is not installed`;
  test(`${pm}: install the packages, build, check, test`, { timeout: 900_000, skip }, () => {
    const out = mkdtempSync(join(tmpdir(), `wf-${pm}-pack-`));
    execFileSync(process.execPath, [join(root, "scripts/npm-pack.mjs"), "--bin", `${platform}=${releaseBinary()}`, "--out", out], { stdio: "pipe" });
    const file = (re) => "file:" + join(out, readdirSync(out).find((f) => re.test(f)));
    const app = join(mkdtempSync(join(tmpdir(), `wf-${pm}-`)), "my-app");
    execFileSync(releaseBinary(), ["create", app], { stdio: "pipe" });
    const pkg = JSON.parse(readFileSync(join(app, "package.json"), "utf8"));
    const binary = file(/^wingfold-cli-[a-z0-9]+-[a-z0-9]+-/);
    Object.assign(pkg.devDependencies, { "@wingfold/cli": file(/^wingfold-cli-\d/), "@wingfold/kit": file(/^wingfold-kit-/), "@wingfold/runtime": file(/^wingfold-runtime-/) });
    pkg.overrides = { [`@wingfold/cli-${platform}`]: binary, "@wingfold/runtime": file(/^wingfold-runtime-/) };
    pkg.pnpm = { overrides: pkg.overrides }; // pnpm 10
    writeFileSync(join(app, "package.json"), JSON.stringify(pkg, null, 2));
    // pnpm 11 and later read them from here (YAML takes JSON).
    if (pm === "pnpm") writeFileSync(join(app, "pnpm-workspace.yaml"), JSON.stringify({ overrides: pkg.overrides }));
    const run = (...a) => {
      const r = spawnSync(pm, a, { cwd: app, encoding: "utf8", env: testEnv });
      assert.equal(r.status, 0, `${pm} ${a.join(" ")}\n${r.stdout}\n${r.stderr}`);
      return r.stdout + r.stderr;
    };
    run("install");
    run("run", "build");
    run("run", "check");
    assert.match(run("run", "test"), /^ℹ pass 5$/m);
  });
}
