// The database in tests: each run uses a new SQLite file with the migrations applied
// (prisma/migrations, as npm run db:deploy does), so tests never touch local.db.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { testApp, type TestApp } from "@wingfold/kit/test";

let app: TestApp;
before(async () => {
  // Before the app starts: the server reads DATABASE_URL when it loads.
  process.env.DATABASE_URL = "file:" + join(mkdtempSync(join(tmpdir(), "db-test-")), "test.db");
  execFileSync("npx", ["prisma", "migrate", "deploy"], { stdio: "ignore", env: process.env });
  app = await testApp();
});
after(async () => {
  const { db } = await app.module<typeof import("../app/lib/db.server.ts")>("app/lib/db.server.ts");
  await db.$disconnect();
});

test("todos: add, mark done, remove", async () => {
  assert.equal((await app.form("/todos", { title: "Buy milk" })).status, 200);
  let page = await app.page("/todos");
  assert.match(page.html, />Buy milk<\/span>/);

  const mod = await app.module<typeof import("../app/routes/todos/+page.ts")>("app/routes/todos/+page.ts");
  const { todos } = await mod.load(app.ctx({ path: "/todos" }));
  assert.equal(todos.length, 1);
  assert.equal(todos[0].done, false);

  await app.form("/todos?/toggle", { id: String(todos[0].id) });
  assert.equal((await mod.load(app.ctx({ path: "/todos" }))).todos[0].done, true);

  await app.form("/todos?/remove", { id: String(todos[0].id) });
  page = await app.page("/todos");
  assert.doesNotMatch(page.html, /Buy milk/);
});

test("todos: an empty title is refused", async () => {
  const res = await app.form("/todos", { title: "  " });
  assert.equal(res.status, 400);
});
