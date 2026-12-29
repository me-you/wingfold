// `wingfold test` with a Rust server: a new app's components and `cargo test`, and `testApp()`, whose
// requests (a component's `fetch` too) go to the server's own program, started for each test file.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const bin = join(root, "target/debug", process.platform === "win32" ? "wingfold.exe" : "wingfold");

test("a Rust server: components, cargo test, requests to the program", { timeout: 1_500_000 }, () => {
  const dir = join(realpathSync(mkdtempSync(join(tmpdir(), "wf-test-rust-"))), "rust-app");
  const made = spawnSync(bin, ["create", dir, "--rust", "--ci", "github", "--wingfold-path", root], { encoding: "utf8" });
  assert.equal(made.status, 0, made.stderr);
  const ci = readFileSync(join(dir, ".github/workflows/test.yml"), "utf8");
  assert.match(ci, /rust-cache/);
  assert.match(ci, /npm test/);

  const { TEST_DATABASE_URL: _, GITHUB_ACTIONS: __, ...clean } = process.env;
  const run = (...args) => {
    const r = spawnSync(bin, ["test", "--reporter", "tap", ...args], { cwd: dir, encoding: "utf8", env: { ...clean, CARGO_TARGET_DIR: join(root, "target/create-check") }, timeout: 1_400_000 });
    return { code: r.status, out: r.stdout, err: r.stderr, text: r.stdout + r.stderr };
  };
  // Without the npm packages: the Rust side alone.
  const rust = run("--backend");
  assert.equal(rust.code, 0, rust.text);
  assert.match(rust.out, /test tests::home_page \.\.\. ok/);

  mkdirSync(join(dir, "node_modules/@wingfold"), { recursive: true });
  for (const p of ["kit", "runtime"]) symlinkSync(join(root, "packages", p), join(dir, "node_modules/@wingfold", p), "junction");
  symlinkSync(join(root, "e2e/node_modules/jsdom"), join(dir, "node_modules/jsdom"), "junction");
  const all = run();
  assert.equal(all.code, 0, all.text);
  assert.match(all.out, /ok 1 - Counter: a click adds one/);
  assert.match(all.out, /test tests::home_page \.\.\. ok/);
  assert.match(all.err, /test files: passed, cargo test: passed/);
  const front = run("--frontend");
  assert.equal(front.code, 0, front.text);
  assert.doesNotMatch(front.text, /home_page/);

  // testApp(): the program, with a state, cookies and an environment of its own for each file.
  mkdirSync(join(dir, "app/routes/api/count"), { recursive: true });
  writeFileSync(
    join(dir, "app/routes/api/count/+server.rs"),
    `use std::sync::atomic::{AtomicU32, Ordering};
use wingfold_server::prelude::*;

static N: AtomicU32 = AtomicU32::new(0);

#[derive(Serialize)]
pub struct Count {
    n: u32,
    greeting: String,
}

pub async fn get(_ctx: &mut Ctx) -> Result<Json<Count>> {
    Ok(Json(Count { n: N.load(Ordering::SeqCst), greeting: std::env::var("GREETING").unwrap_or_default() }))
}

pub async fn post(ctx: &mut Ctx) -> Result<Json<Count>> {
    let _ = ctx;
    Ok(Json(Count { n: N.fetch_add(1, Ordering::SeqCst) + 1, greeting: String::new() }))
}
`,
  );
  writeFileSync(join(dir, "app/lib/Count.wf"), `<script lang="ts">
  let n = $state(0)
  async function add() { n = (await (await fetch("/api/count", { method: "POST" })).json()).n }
</script>
<button onclick={add}>{n}</button>
`);
  const file = (name) => `import { test, before } from "node:test";
import assert from "node:assert/strict";
import { testApp } from "@wingfold/kit/test";
let app: Awaited<ReturnType<typeof testApp>>;
before(async () => { process.env.GREETING = "${name}"; app = await testApp(); });
test("a request", async () => {
  assert.deepEqual(await (await app.get("/api/count")).json(), { n: 0, greeting: "${name}" });
  assert.equal((await app.get("/nowhere")).status, 404);
});
test("a page", async () => { const p = await app.page("/"); assert.equal(p.status, 200); assert.match(p.html, /Welcome/); });
test("a component's fetch", async () => {
  const c = await app.render("app/lib/Count.wf");
  await c.click("button");
  await c.tick(100);
  assert.equal(c.text, "1");
});
test("what is Rust", async () => { await assert.rejects(app.run("x"), /cargo test/); });
`;
  writeFileSync(join(dir, "tests/a.test.ts"), file("a"));
  writeFileSync(join(dir, "tests/b.test.ts"), file("b"));
  const requests = run("tests");
  assert.equal(requests.code, 0, requests.text);
  assert.match(requests.out, /^# pass 9$/m);
  assert.doesNotMatch(requests.text, /home_page|keeps the process open/, "files asked for: not cargo test");

  // Outside `wingfold test`, too.
  const { NODE_TEST_CONTEXT: ___, ...plain } = clean;
  const node = spawnSync(process.execPath, ["--test", "tests/a.test.ts"], { cwd: dir, encoding: "utf8", env: { ...plain, WF_BINARY: bin, CARGO_TARGET_DIR: join(root, "target/create-check") } });
  assert.equal(node.status, 0, node.stdout + node.stderr);

  // A failure on the Rust side is the command's.
  const tests = join(dir, "src/tests.rs");
  writeFileSync(tests, readFileSync(tests, "utf8") + "\n#[test]\nfn wrong() {\n    assert_eq!(1, 2);\n}\n");
  const failed = run();
  assert.equal(failed.code, 1);
  assert.match(failed.err, /test files: passed, cargo test: failed/);
  assert.equal(run("--name", "home page").code, 0, "by name, on both sides");
});
