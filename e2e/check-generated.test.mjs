// `wingfold check --types` writes the files a Kit app imports but does not have in git ($api.ts,
// $env.ts, $env.server.ts, $i18n.ts), so a new or cloned app is checked without a build first.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const compilers = {
  "TypeScript 7": join(import.meta.dirname, "node_modules/typescript/bin/tsc"),
  "TypeScript 5.9": join(import.meta.dirname, "node_modules/ts5/bin/tsc"),
};
const tsc = compilers["TypeScript 5.9"];

/** An empty folder where `@wingfold/*` is this checkout's packages. */
function temp() {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "wf-check-")));
  symlinkSync(join(root, "node_modules"), join(dir, "node_modules"), "junction");
  return dir;
}
function put(dir, files) {
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, name)), { recursive: true });
    writeFileSync(join(dir, name), typeof text === "string" ? text : JSON.stringify(text, null, 2));
  }
}
/** Every file below, without .wf/ (the shadows) and node_modules. */
const list = (dir, at = "") =>
  readdirSync(join(dir, at), { withFileTypes: true })
    .filter((e) => e.name !== ".wf" && e.name !== "node_modules")
    .flatMap((e) => (e.isDirectory() ? list(dir, join(at, e.name)) : [join(at, e.name)]))
    .sort();
const run = (args, cwd, env = {}) => spawnSync(wf, args, { cwd, encoding: "utf8", env: { ...process.env, ...env } });
/** `check … --types --json`: stdout must be one JSON document. */
function check(args, cwd, { env, compiler = tsc } = {}) {
  const r = run(["check", ...args, "--types", "--json", "--tsc", compiler], cwd, env);
  return { status: r.status, stderr: r.stderr, ...JSON.parse(r.stdout) };
}
function clean(r) {
  assert.deepEqual(r.diagnostics, []);
  assert.equal(r.status, 0, r.stderr);
}

const env = {
  SESSION_SECRET: { min: 32 },
  TODO_LIMIT: { type: "int", default: 20 },
  PUBLIC_SITE_NAME: { public: true, default: "Demo" },
};
const endpoint = (value) => `import { endpoint } from "@wingfold/kit";\nexport const GET = endpoint({}, () => ({ value: ${value} }));\n`;
/** An app that uses each generated file. */
const app = {
  "app/wf.json": { env, i18n: { locales: ["en", "ja"] } },
  "app/i18n/en.json": { hello: "Hello, {name}" },
  "app/i18n/ja.json": { hello: "こんにちは、{name}" },
  "app/routes/api/one/+server.ts": endpoint(1),
  "app/routes/live/+socket.ts": `import { socket } from "@wingfold/kit";\nexport default socket({}, { message(ws, data) { ws.send(data); } });\n`,
  "app/routes/+page.ts": `import { env } from "../$env.server.ts";\nexport const load = () => ({ limit: env.TODO_LIMIT.toFixed(0) });\n`,
  "app/routes/+page.wf": `<script lang="ts">
  import { api, socket } from "../$api.ts"
  import { env } from "../$env.ts"
  import { t } from "../$i18n.ts"
  let one = $state(0)
  async function load() {
    one = (await api("/api/one").GET()).value
    socket("/live").connect()
  }
</script>
<h1>{env.PUBLIC_SITE_NAME.toUpperCase()}</h1>
<button onclick={load}>{t("hello", { name: "x" })} {one}</button>
`,
  // Server code is checked where a checked file imports it.
  "app/lib/limit.wf.ts": `import type { load } from "../routes/+page.ts";\nexport const limit: ReturnType<typeof load>["limit"] = "20";\n`,
};
const written = ["app/$api.ts", "app/$env.server.ts", "app/$env.ts", "app/$i18n.ts"];
function newApp(more = {}) {
  const dir = temp();
  put(dir, { ...app, ...more });
  return dir;
}

for (const [label, compiler] of Object.entries(compilers)) {
  test(`${label}: an app that was never built has no errors`, () => {
    const dir = newApp();
    const before = list(dir);
    clean(check(["app"], dir, { compiler }));
    assert.deepEqual(list(dir), [...before, ...written].sort());
  });

  test(`${label}: public variables without a value: check passes for every type, kit build stops as before`, () => {
    const dir = newApp({
      "app/wf.json": {
        env: {
          PUBLIC_A: { public: true },
          PUBLIC_B: { public: true, type: "int" },
          PUBLIC_C: { public: true, type: "boolean" },
          PUBLIC_D: { public: true, type: "enum", values: ["x", "y"] },
          PUBLIC_E: { public: true, type: "url", optional: true },
          PUBLIC_F: { public: true, type: "int" },
        },
      },
      "app/routes/+page.wf": `<script lang="ts">
  import { env } from "../$env.ts"
  const a: string = env.PUBLIC_A
  const b: number = env.PUBLIC_B
  const c: boolean = env.PUBLIC_C
  const d: "x" | "y" = env.PUBLIC_D
  const e: string | undefined = env.PUBLIC_E
</script>
<p>{a} {b} {c} {d} {e}</p>
`,
      "app/routes/+page.ts": "export const load = () => ({ limit: \"1\" });\n",
    });
    // One has a value of the wrong type: the build's concern too.
    clean(check(["app"], dir, { compiler, env: { PUBLIC_F: "abc" } }));
    const r = run(["kit", "build", "app", "--out", "dist"], dir);
    assert.equal(r.status, 1);
    assert.match(r.stderr, /wf\.json.*a public environment variable is missing .*: PUBLIC_A, PUBLIC_B, PUBLIC_C, PUBLIC_D, PUBLIC_F$/m);
    assert.ok(!existsSync(join(dir, "dist")));
    // With the values, the build replaces what check wrote.
    const values = { PUBLIC_A: "aaa", PUBLIC_B: "7", PUBLIC_C: "true", PUBLIC_D: "y", PUBLIC_F: "9" };
    const ok = run(["kit", "build", "app", "--out", "dist", "--no-minify"], dir, values);
    assert.equal(ok.status, 0, ok.stderr);
    const text = readFileSync(join(dir, "app/$env.ts"), "utf8");
    assert.match(text, /PUBLIC_A: "aaa",\n {2}PUBLIC_B: 7,\n {2}PUBLIC_C: true,\n {2}PUBLIC_D: "y",\n {2}PUBLIC_E: undefined,\n {2}PUBLIC_F: 9,/);
    assert.doesNotMatch(text, /never/);
  });
}

test("an endpoint added after the last build is typed", () => {
  const dir = newApp();
  clean(check(["app"], dir));
  put(dir, {
    "app/routes/api/two/+server.ts": endpoint('"two"'),
    "app/routes/two/+page.wf": `<script lang="ts">
  import { api } from "../../$api.ts"
  const two = async (): Promise<string> => (await api("/api/two").GET()).value
</script>
<button onclick={two}>two</button>
`,
  });
  clean(check(["app"], dir));
});

test("other values with the same types leave $env.ts alone", () => {
  const dir = newApp();
  const b = run(["kit", "build", "app", "--out", "dist"], dir, { PUBLIC_SITE_NAME: "Built" });
  assert.equal(b.status, 0, b.stderr);
  const file = join(dir, "app/$env.ts");
  const text = readFileSync(file, "utf8");
  assert.match(text, /"Built"/);
  const old = new Date("2020-01-01T00:00:00Z");
  for (const g of written) utimesSync(join(dir, g), old, old);
  clean(check(["app"], dir, { env: { PUBLIC_SITE_NAME: "Other" } }));
  clean(check(["app"], dir));
  assert.equal(readFileSync(file, "utf8"), text);
  for (const g of written) assert.equal(statSync(join(dir, g)).mtimeMs, old.getTime(), `${g} was written again`);
  // Another type: written again.
  put(dir, { "app/wf.json": { ...app["app/wf.json"], env: { ...env, PUBLIC_MAX: { public: true, type: "int", default: 3 } } } });
  clean(check(["app"], dir));
  assert.match(readFileSync(file, "utf8"), /readonly PUBLIC_MAX: number;/);
});

test("a mistake in wf.json is one error, and the types are still checked", () => {
  const page = "<script lang=\"ts\">\n  const n: number = \"x\"\n</script>\n<p>{n}</p>\n";
  for (const [text, message] of [
    ["{ \"env\": ", /EOF/],
    [JSON.stringify({ env: { lower: {} } }), /env: lower must be a name of capital letters/],
    [JSON.stringify({ i18n: { locales: ["en", "fr"] } }), /fr\.json/],
  ]) {
    const dir = newApp({ "app/wf.json": text, "app/routes/bad/+page.wf": page });
    const r = check(["app/routes/bad"], dir);
    assert.equal(r.status, 1);
    assert.deepEqual(r.diagnostics.map((d) => [d.code, d.severity, d.file]), [
      ["KIT", "error", join("app", "wf.json")],
      ["TS2322", "error", join("app/routes/bad", "+page.wf")],
    ]);
    assert.match(r.diagnostics[0].message, message);
    assert.equal(r.errors, 2);
    // $api.ts does not need wf.json.
    assert.ok(existsSync(join(dir, "app/$api.ts")));
    const plain = run(["check", "app/routes/bad", "--types", "--tsc", tsc], dir);
    assert.equal(plain.status, 1);
    assert.match(plain.stderr, /^app[\\/]wf\.json: /m);
    assert.match(plain.stderr, /1 files: 2 errors/);
    assert.equal(plain.stdout, "");
  }
});

test("--json: notes about missing translations do not appear next to the JSON", () => {
  const dir = newApp({ "app/i18n/ja.json": {} });
  const r = check(["app"], dir);
  clean(r);
  assert.equal(r.stderr, "");
});

test("without --types nothing is written", () => {
  const dir = newApp();
  const before = list(dir);
  const r = run(["check", "app"], dir);
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(list(dir), before);
});

test("projects without Kit: nothing is written, with or without a routes folder", () => {
  const dir = temp();
  put(dir, {
    "package.json": {},
    "src/routes/Home.wf": "<h1>Home</h1>\n",
    "src/lib/Card.wf": "<p>Card</p>\n",
    "src/routes/$api.ts": "export const mine = 1;\n",
    "src/$env.ts": "export const env = {};\n",
  });
  const before = list(dir);
  clean(check(["src"], dir));
  clean(check(["src/lib"], dir));
  assert.deepEqual(list(dir), before);
});

test("the app is found from the files, wherever the command runs", () => {
  for (const [args, cwd] of [
    [["app"], "."],
    [["."], "."],
    [["app/routes/+page.wf"], "."],
    [["."], "app"],
    [["+page.wf"], "app/routes"],
    [["."], "app/routes"],
    [["../../routes/+page.wf"], "app/routes/api"],
    [["routes/+page.wf"], "app"],
  ]) {
    const dir = newApp();
    const r = check(args, join(dir, cwd));
    assert.deepEqual(r.diagnostics, [], `check ${args} in ${cwd}`);
    for (const g of written) assert.ok(existsSync(join(dir, g)), `check ${args} in ${cwd}: ${g}`);
  }
});

test("several apps, a page at /routes, and a project inside a folder named routes", () => {
  const dir = temp();
  const page = (up) => `<script lang="ts">\n  import { api } from "${up}$api.ts"\n  const go = () => api("/x").GET()\n</script>\n<button onclick={go}>x</button>\n`;
  put(dir, {
    "one/routes/x/+server.ts": endpoint(1),
    "one/routes/routes/+page.wf": page("../../"),
    "routes/two/package.json": {},
    "routes/two/app/routes/x/+server.ts": endpoint(2),
    "routes/two/app/routes/+page.wf": page("../"),
  });
  const before = list(dir);
  clean(check(["one", "routes"], dir));
  assert.deepEqual(list(dir), [...before, "one/$api.ts", "routes/two/app/$api.ts"].sort());
});

test("a new Rust app: $env.ts is written, and a missing $api.ts or $types says to run cargo build", () => {
  const dir = join(temp(), "app-rs");
  const made = run(["create", dir, "--rust"], root);
  assert.equal(made.status, 0, made.stderr);
  put(dir, { "app/wf.json": { env, i18n: { locales: ["en"] } }, "app/i18n/en.json": { a: "A" } });
  const help = "run cargo build once: it writes $api.ts and $types.ts";
  const r = check(["app"], dir);
  assert.equal(r.status, 1);
  assert.deepEqual(r.diagnostics.map((d) => [d.code, d.help]), [["TS2307", help], ["TS2307", help], ["TS2307", help]]);
  assert.ok(existsSync(join(dir, "app/$env.ts")) && existsSync(join(dir, "app/$i18n.ts")));
  assert.ok(!existsSync(join(dir, "app/$api.ts")) && !existsSync(join(dir, "app/$env.server.ts")));
  const plain = run(["check", "app", "--types", "--tsc", tsc], dir);
  assert.equal(plain.stderr.split(`= help: ${help}`).length, 4, plain.stderr);
  // Another missing module: no such help.
  put(dir, { "app/lib/Other.wf": "<script lang=\"ts\">\n  import { x } from \"./nothing.ts\"\n</script>\n<p>{x}</p>\n" });
  const other = check(["app/lib/Other.wf"], dir);
  assert.deepEqual(other.diagnostics.map((d) => [d.code, d.help]), [["TS2307", null]]);
});

test("the examples' generated files, which are in git, stay as they are", () => {
  const files = ["kit-app/$api.ts", "kit-app/$env.ts", "kit-app/$env.server.ts", "kit-app/$i18n.ts", "kit-app-rs/app/$api.ts", "kit-app-rs/app/$env.ts", "kit-app-rs/app/$i18n.ts"].map((f) => join(root, "examples", f));
  const read = () => files.map((f) => readFileSync(f, "utf8"));
  const before = read();
  const r = check(["examples"], root);
  assert.equal(r.errors, 0, JSON.stringify(r.diagnostics));
  assert.deepEqual(read(), before);
  assert.ok(!existsSync(join(root, "examples/kit-app-rs/app/$env.server.ts")));
});
