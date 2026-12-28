// @wingfold/runtime/testing: components in tests.
//
//   import { test } from "node:test";
//   import assert from "node:assert/strict";
//   import { render } from "@wingfold/runtime/testing";
//   import Counter from "../src/Counter.wf";
//
//   test("a click adds one", async () => {
//     const c = await render(Counter, { start: 1 });
//     await c.click("button");
//     assert.equal(c.text, "Clicks: 2");
//   });
//
// `wingfold test` runs such files as they are (Vitest does with @wingfold/vite).

import { mount } from "./index.ts";
import { ensureDom, show, type Rendered } from "./testing-dom.ts";

export type { Rendered } from "./testing-dom.ts";

/** Mounts a component in the page (jsdom, or the one the test runner set up), in a new element of the body or in `target`. */
export async function render(component: Parameters<typeof mount>[0], props: Record<string, unknown> = {}, options: { target?: HTMLElement } = {}): Promise<Rendered> {
  await ensureDom();
  return show((el) => mount(component, el, props), options.target);
}
