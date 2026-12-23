// The database in tests: each run uses a new SQLite file with the migrations applied
// (db/migrations, as npm run db:migrate does), so tests never touch local.db.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createClient } from "@libsql/client";
import { drizzle } from "drizzle-orm/libsql";
import { migrate } from "drizzle-orm/libsql/migrator";
import { testApp, type TestApp } from "@wingfold/kit/test";

let app: TestApp;
before(async () => {
  // Before the app starts: the server reads DATABASE_URL when it loads.
  process.env.DATABASE_URL = "file:" + join(mkdtempSync(join(tmpdir(), "db-test-")), "test.db");
  await migrate(drizzle(createClient({ url: process.env.DATABASE_URL })), { migrationsFolder: "db/migrations" });
  app = await testApp();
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
