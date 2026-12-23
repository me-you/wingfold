// The database in tests: TEST_DATABASE_URL, a database only for tests (its tables are emptied).
// Without it the tests are skipped. How to start one: the docs ("Databases").
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import postgres from "postgres";
import { sql } from "drizzle-orm";
import { drizzle } from "drizzle-orm/postgres-js";
import { migrate } from "drizzle-orm/postgres-js/migrator";
import { testApp, type TestApp } from "@wingfold/kit/test";

const url = process.env.TEST_DATABASE_URL;
const skip = !url && "TEST_DATABASE_URL is not set";
let app: TestApp;
before(async () => {
  if (!url) return;
  // Before the app starts: the server reads DATABASE_URL when it loads.
  process.env.DATABASE_URL = url;
  const client = postgres(url, { onnotice: () => {} });
  const db = drizzle(client);
  await migrate(db, { migrationsFolder: "db/migrations" });
  await db.execute(sql`TRUNCATE todos RESTART IDENTITY`);
  await client.end();
  app = await testApp();
});
after(async () => {
  if (!url) return;
  // The app's connections: close them so the test process can end.
  const mod = await app.module<typeof import("../app/lib/db.server.ts")>("app/lib/db.server.ts");
  await mod.client.end();
});

test("todos: add, mark done, remove", { skip }, async () => {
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

test("todos: an empty title is refused", { skip }, async () => {
  const res = await app.form("/todos", { title: "  " });
  assert.equal(res.status, 400);
});
