// Copies the files that crates embed with include_str! (the runtime and kit's
// TypeScript, the AI docs) into each crate's assets/ folder, and the license
// files into each crate, so every crate holds what it embeds and can be
// published to crates.io as it is.
// e2e/release.test.mjs checks that the copies are up to date.
//
//   node scripts/sync-crate-assets.mjs           copy
//   node scripts/sync-crate-assets.mjs --check   only check (exit 1 when out of date)
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const check = process.argv.includes("--check");

/** [crate, path under its assets/ (or, starting with "/", under the crate itself), source in the repository] */
export function assets() {
  const list = [];
  for (const f of readdirSync(join(root, "packages/runtime/src"))) {
    if (f.endsWith(".ts") || f.endsWith(".js")) list.push(["wingfold_kit", `runtime/${f}`, `packages/runtime/src/${f}`]);
  }
  for (const f of readdirSync(join(root, "packages/kit/src"))) {
    if (f.endsWith(".ts")) list.push(["wingfold_kit", `kit/${f}`, `packages/kit/src/${f}`]);
  }
  list.push(["wingfold_types", "wf-env.d.ts", "packages/runtime/src/wf-env.d.ts"]);
  list.push(["wingfold_cli", "llms-full.txt", "llms-full.txt"]);
  list.push(["wingfold_cli", "SKILL.md", "docs/ai/skills/wingfold-kit/SKILL.md"]);
  for (const c of readdirSync(join(root, "crates")).filter((c) => existsSync(join(root, "crates", c, "Cargo.toml")))) {
    for (const f of ["LICENSE-APACHE", "LICENSE-MIT"]) list.push([c, `/${f}`, f]);
  }
  return list;
}

const stale = [];
for (const [crate, to, from] of assets()) {
  const dest = to.startsWith("/") ? join(root, "crates", crate, to.slice(1)) : join(root, "crates", crate, "assets", to);
  const src = readFileSync(join(root, from));
  if (existsSync(dest) && readFileSync(dest).equals(src)) continue;
  if (check) {
    stale.push(to.startsWith("/") ? `crates/${crate}${to}` : `crates/${crate}/assets/${to}`);
  } else {
    mkdirSync(dirname(dest), { recursive: true });
    copyFileSync(join(root, from), dest);
  }
}
if (check && stale.length) {
  console.error(`out of date (run node scripts/sync-crate-assets.mjs):\n  ${stale.join("\n  ")}`);
  process.exit(1);
}
if (!check) console.log("updated crates/*/assets and the crates' license files");
