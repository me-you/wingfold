// The AI-facing docs say what is true: the examples of llms-full.txt marked
// `check: <file>` are put together as one app that must build and pass
// `wingfold check --types --json` with no error; those marked `wrong: <code>` must
// get that error (so the "Differences from Svelte" table stays honest). The skill's
// copy of the reference is the same file, and llms.txt links to files that exist.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, existsSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const wf = process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold");
const doc = readFileSync(join(root, "llms-full.txt"), "utf8");

/** Fenced blocks whose first line is `<!-- check: x -->`, `// check: x` or the same with `wrong:`. */
function blocks(text) {
  const out = [];
  for (const m of text.matchAll(/```[a-z]*\n([\s\S]*?)```/g)) {
    const [first, ...rest] = m[1].split("\n");
    const mark = /^(?:<!--|\/\/)\s*(check|wrong):\s*(\S+?)\s*(?:-->)?$/.exec(first.trim());
    if (mark) out.push({ kind: mark[1], what: mark[2], code: rest.join("\n") });
  }
  return out;
}

test("llms-full.txt: the checked examples build as one app and pass wingfold check --types", () => {
  const app = mkdtempSync(join(tmpdir(), "wf-ai-docs-"));
  const files = blocks(doc).filter((b) => b.kind === "check");
  assert.ok(files.length >= 15, "the examples are found: " + files.length);
  for (const f of files) {
    mkdirSync(dirname(join(app, f.what)), { recursive: true });
    writeFileSync(join(app, f.what), f.code);
  }
  writeFileSync(
    join(app, "tsconfig.json"),
    JSON.stringify({
      compilerOptions: {
        target: "ES2022",
        module: "ESNext",
        moduleResolution: "Bundler",
        lib: ["ES2022", "DOM", "DOM.Iterable"],
        strict: true,
        noEmit: true,
        allowImportingTsExtensions: true,
        skipLibCheck: true,
        types: [],
        paths: {
          "@wingfold/kit": [join(root, "packages/kit/src/core.ts")],
          "@wingfold/runtime/server": [join(root, "packages/runtime/src/server.ts")],
          "@wingfold/runtime/router": [join(root, "packages/runtime/src/router.ts")],
        },
      },
    }),
  );
  const out = mkdtempSync(join(tmpdir(), "wf-ai-docs-out-"));
  const build = spawnSync(wf, ["kit", "build", app, "--out", out], { encoding: "utf8" });
  assert.equal(build.status, 0, "wingfold kit build: " + build.stderr);
  for (const g of ["$api.ts", "$env.ts", "$env.server.ts"]) assert.ok(existsSync(join(app, g)), g + " written");
  const check = spawnSync(wf, ["check", app, "--types", "--json", "--root", app, "--tsc", join(root, "e2e/node_modules/typescript/bin/tsc")], { encoding: "utf8" });
  const report = JSON.parse(check.stdout);
  assert.deepEqual(
    report.diagnostics.filter((d) => d.severity === "error"),
    [],
    "no error in the examples",
  );
  assert.equal(check.status, 0);
});

test("llms-full.txt: each `wrong` example gets the error it names (with help where Wingfold has it)", () => {
  const dir = mkdtempSync(join(tmpdir(), "wf-ai-wrong-"));
  const wrong = blocks(doc).filter((b) => b.kind === "wrong");
  assert.ok(wrong.length >= 4);
  wrong.forEach((b, i) => {
    const file = join(dir, `Wrong${i}.wf`);
    writeFileSync(file, b.code);
    const r = spawnSync(wf, ["check", file, "--json"], { encoding: "utf8" });
    const codes = JSON.parse(r.stdout).diagnostics.map((d) => d.code);
    assert.ok(codes.includes(b.what), `${b.code.trim()}\n→ ${codes.join(", ") || "no error"} (expected ${b.what})`);
    assert.equal(r.status, 1, "an error: exit code 1");
  });
});

test("the Svelte table: every row it marks WF5xx is an error Wingfold reports", () => {
  // The rows' left column, as a tiny component each: Wingfold must not accept any of them quietly.
  const cases = {
    WF502: ['<button on:click={() => {}}>x</button>', '<input bind:group={g} />', '<p style:color={c}>x</p>', '<p transition:fade>x</p>', '<div use:tip>x</div>'],
    WF501: ["<div><slot /></div>", "<svelte:head><title>x</title></svelte:head>", "<svelte:window onkeydown={() => {}} />"],
    WF503: [
      '<script lang="ts">\n  export let x = 1\n</script>',
      '<script lang="ts">\n  let x = $state(1)\n  $: y = x * 2\n</script>',
      '<script lang="ts">\n  let { v = $bindable(0) } = $props()\n</script>',
      '<script lang="ts">\n  let x = $state(1)\n  let y = $derived.by(() => x * 2)\n</script>',
      '<script lang="ts">\n  let x = $state(1)\n  $inspect(x)\n</script>',
      '<script lang="ts">\n  import { onMount } from "svelte"\n</script>',
    ],
    WF001: ["<div>{@html s}</div>", "{#each xs as x}{@const y = x}{/each}", "{#key k}<p>x</p>{/key}"],
  };
  const dir = mkdtempSync(join(tmpdir(), "wf-ai-svelte-"));
  for (const [code, list] of Object.entries(cases)) {
    list.forEach((src, i) => {
      const file = join(dir, `${code}_${i}.wf`);
      writeFileSync(file, src + "\n");
      const r = spawnSync(wf, ["check", file, "--json"], { encoding: "utf8" });
      const found = JSON.parse(r.stdout).diagnostics;
      assert.ok(found.some((d) => d.code === code && d.severity === "error"), `${src} → ${found.map((d) => d.code).join(", ") || "nothing"}`);
      if (code !== "WF001") assert.ok(found.find((d) => d.code === code).help, "with what to write instead: " + src);
    });
  }
});

test("llms.txt links to files that exist; the skill carries the same reference", () => {
  const index = readFileSync(join(root, "llms.txt"), "utf8");
  const links = [...index.matchAll(/\]\(([^)]+)\)/g)].map((m) => m[1]).filter((l) => !/^https?:/.test(l));
  assert.ok(links.length >= 3, "links: " + links);
  for (const l of links) assert.ok(existsSync(join(root, l)), l);
  assert.equal(readFileSync(join(root, "docs/ai/skills/wingfold-kit/references/llms-full.txt"), "utf8"), doc, "the skill's copy is up to date (scripts/sync-ai-docs.mjs)");
  assert.match(readFileSync(join(root, "docs/ai/skills/wingfold-kit/SKILL.md"), "utf8"), /^---\nname: wingfold-kit\ndescription: .+\n---/);
});
