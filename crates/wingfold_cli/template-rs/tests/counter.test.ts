// Components in a page (jsdom): `npm install` once, then `npm test` (wingfold test), which runs these
// and `cargo test`. The Rust side is tested in src/tests.rs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { render } from "@wingfold/runtime/testing";
import Counter from "../app/lib/Counter.wf";

test("Counter: a click adds one", async () => {
  const c = await render(Counter, { start: 1 });
  await c.click("button");
  assert.equal(c.text, "Clicks: 2");
});
