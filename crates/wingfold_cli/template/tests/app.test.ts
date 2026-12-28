// `npm test` (wingfold test): the app built (into .wf) and called in this process (no server).
// @wingfold/kit/test: app.get / post / form / page (requests), app.render (a component in jsdom),
// app.module + app.ctx (call load or an action directly).
import { test } from "node:test";
import assert from "node:assert/strict";
import { testApp } from "@wingfold/kit/test";

const app = await testApp();

test("GET /api/hello", async () => {
  const res = await app.get("/api/hello?name=test");
  assert.deepEqual(await res.json(), { hello: "test" });
  // The query is checked: a name over 50 characters is 400.
  assert.equal((await app.get("/api/hello?name=" + "x".repeat(51))).status, 400);
});

test("the top page", async () => {
  const page = await app.page("/");
  assert.equal(page.status, 200);
  assert.equal(page.title, "{{name}}");
  assert.match(page.html, /<h1>Welcome<\/h1>/);
});

test("load", async () => {
  const mod = await app.module<typeof import("../app/routes/+page.ts")>("app/routes/+page.ts");
  const data = mod.load(app.ctx({ path: "/" }));
  assert.equal(data.items.length, 3);
});

test("Counter: a click adds one", async () => {
  const c = await app.render("app/lib/Counter.wf", { start: 1 });
  assert.equal(c.text, "Clicks: 1");
  await c.click("button");
  assert.equal(c.text, "Clicks: 2");
  c.destroy();
});

test("the page calls the API", async () => {
  const p = await app.render("app/routes/+page.wf", { data: { items: [] } });
  await p.click(p.findAll("button")[1]);
  await p.tick(10);
  assert.equal(p.find("p")?.textContent, "Wingfold");
  p.destroy();
});
