// Sets one version everywhere it is written: the Cargo workspace (and the
// versions of the Wingfold crates as dependencies of each other), the npm packages
// the DevTools extension's manifest and the language server's serverInfo; then Cargo.lock.
//
//   node scripts/version.mjs 0.1.0     set it
//   node scripts/version.mjs --check   check that all agree (e2e/release.test.mjs)
//   node scripts/version.mjs --check --tag v0.1.0   and that the tag is that version (release.yml)
import { readFileSync, realpathSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const arg = process.argv[2];
// The language server tells editors its version (initialize → serverInfo).
const LSP = "packages/lsp/src/server.ts";
const LSP_VERSION = /(serverInfo: \{ name: "wingfold-lsp", version: ")([^"]+)(")/;
const npm = ["packages/kit", "packages/runtime", "packages/lsp", "packages/compiler", "packages/vite", "packages/vscode", "packages/devtools-extension"];

/** Where each version is: [file, what, version]. */
export function versions() {
  const out = [];
  const cargo = readFileSync(join(root, "Cargo.toml"), "utf8");
  out.push(["Cargo.toml", "workspace.package", cargo.match(/\[workspace\.package\][^[]*?\nversion = "([^"]+)"/)[1]]);
  for (const m of cargo.matchAll(/^(wingfold_\w+) = \{ path = "[^"]+", version = "([^"]+)" \}/gm)) out.push(["Cargo.toml", m[1], m[2]]);
  for (const p of npm) out.push([`${p}/package.json`, "version", JSON.parse(readFileSync(join(root, p, "package.json"), "utf8")).version]);
  out.push(["packages/devtools-extension/manifest.json", "version", JSON.parse(readFileSync(join(root, "packages/devtools-extension/manifest.json"), "utf8")).version]);
  out.push([LSP, "serverInfo", readFileSync(join(root, LSP), "utf8").match(LSP_VERSION)[2]]);
  return out;
}

const main = process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename;
if (!main) {
  // imported (scripts/release-files.mjs)
} else if (arg === "--check") {
  const list = versions();
  const want = list[0][2];
  // Chrome's manifest takes numbers only (0.1.0-beta.1 → 0.1.0).
  const bad = list.filter(([f, , v]) => v !== (f.endsWith("manifest.json") ? want.replace(/-.*$/, "") : want));
  if (bad.length) {
    console.error(`versions differ (${want}):\n${bad.map(([f, w, v]) => `  ${f} ${w}: ${v}`).join("\n")}\nnode scripts/version.mjs ${want} sets them all`);
    process.exit(1);
  }
  if (process.argv.includes("--tag")) {
    const tag = process.argv[process.argv.indexOf("--tag") + 1];
    if (tag !== `v${want}`) {
      console.error(`the tag is ${tag}, the version ${want}: tag v${want}, or set the version first (node scripts/version.mjs <version>)`);
      process.exit(1);
    }
  }
  console.log(`all versions are ${want}`);
} else if (/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(arg ?? "")) {
  const v = arg;
  let cargo = readFileSync(join(root, "Cargo.toml"), "utf8");
  cargo = cargo.replace(/(\[workspace\.package\][^[]*?\nversion = ")[^"]+"/, `$1${v}"`);
  cargo = cargo.replace(/^(wingfold_\w+ = \{ path = "[^"]+", version = ")[^"]+(" \})/gm, `$1${v}$2`);
  writeFileSync(join(root, "Cargo.toml"), cargo);
  for (const p of npm) {
    const f = join(root, p, "package.json");
    const j = JSON.parse(readFileSync(f, "utf8"));
    j.version = v;
    writeFileSync(f, JSON.stringify(j, null, 2) + "\n");
  }
  const mf = join(root, "packages/devtools-extension/manifest.json");
  const m = JSON.parse(readFileSync(mf, "utf8"));
  m.version = v.replace(/-.*$/, "");
  writeFileSync(mf, JSON.stringify(m, null, 2) + "\n");
  const lsp = join(root, LSP);
  writeFileSync(lsp, readFileSync(lsp, "utf8").replace(LSP_VERSION, `$1${v}$3`));
  execFileSync("cargo", ["update", "--workspace", ...(process.env.CARGO_OFFLINE ? ["--offline"] : [])], { cwd: root, stdio: "inherit" });
  console.log(`set the version to ${v}. Next: node scripts/changelog.mjs --version ${v} --write, commit, git tag v${v}`);
} else {
  console.error("usage: node scripts/version.mjs <version (0.1.0, …)> | --check [--tag v<version>]");
  process.exit(2);
}
