// `wingfold check --types`: TypeScript errors placed in the .wf source, with the
// project's own tsc. Runs with TypeScript 7 (native) and TypeScript 5.9.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, rmSync, existsSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");
const fixtures = join(import.meta.dirname, "types-fixtures");
// By path: both packages have a .bin/tsc, and only one of them is there.
const compilers = {
  "TypeScript 7": join(import.meta.dirname, "node_modules/typescript/bin/tsc"),
  "TypeScript 5.9": join(import.meta.dirname, "node_modules/ts5/bin/tsc"),
};

function check(args, cwd) {
  const r = spawnSync(wf, ["check", ...args], { cwd, encoding: "utf8" });
  // `file:line:col: error[TSxxxx]: message` → "line:col TSxxxx"
  const ts = [...r.stderr.matchAll(/^(\S+):(\d+):(\d+): error\[(TS\d+)\]/gm)].map((m) => `${m[1].split("/").pop()} ${m[2]}:${m[3]} ${m[4]}`);
  return { status: r.status, ts, stderr: r.stderr };
}

for (const [label, tsc] of Object.entries(compilers)) {
  test(`${label}: the examples type-check`, () => {
    const r = check(["examples", "--types", "--tsc", tsc], root);
    assert.deepEqual(r.ts, [], r.stderr);
    assert.equal(r.status, 0, r.stderr);
  });

  test(`${label}: {#await}: {:then} has the resolved type, destructuring included`, () => {
    const r = check([".", "--types", "--tsc", tsc], join(import.meta.dirname, "await-fixtures"));
    assert.deepEqual(r.ts, [
      "Await.wf 9:9 TS2339", // u.nickname: not on { name, age }
      "Await.wf 13:37 TS2551", // name.toFixed: name is a string (TS suggests another name)
    ], r.stderr);
  });

  test(`${label}: each mistake is reported on its token in the .wf`, () => {
    const r = check([".", "--types", "--tsc", tsc], fixtures);
    assert.deepEqual(r.ts, [
      "Bad.wf 9:20 TS2588", // bind:value={fixed}: a const
      "Bad.wf 10:5 TS2304", // {nmae}
      "Bad.wf 11:7 TS2322", // <Card title={count}>: number for string
      `Bad.wf 12:1 ${label === "TypeScript 7" ? "TS2741" : "TS2345"}`, // <Card />: title missing
      "Bad.wf 13:29 TS2339", // n.toUpperCase() on a number from {#each}
      "Bad.wf 14:30 TS2339", // onkeydown: e is a KeyboardEvent, e.key a string
    ], r.stderr);
    assert.equal(r.status, 1);
  });

  test(`${label}: --emit-dts writes the component's props type`, () => {
    const out = join(fixtures, "Card.d.wf.ts");
    rmSync(out, { force: true });
    try {
      const r = check(["Card.wf", "--emit-dts", "--tsc", tsc], fixtures);
      assert.equal(r.status, 0, r.stderr);
      const dts = readFileSync(out, "utf8").replace(/\s+/g, " ");
      assert.match(dts, /declare const _default: Component<\{ title: string; size\?: i32; \}>; export default _default;/);
    } finally {
      rmSync(out, { force: true });
    }
  });
}

test("the shadow directory stays out of the way", () => {
  assert.ok(existsSync(join(fixtures, ".wf/types/tsconfig.json")));
  assert.match(readFileSync(join(root, ".gitignore"), "utf8"), /^\.wf\/$/m);
});
