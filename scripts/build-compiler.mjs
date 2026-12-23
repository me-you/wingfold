// Builds packages/compiler/compiler.wasm (crates/wingfold_compiler for
// wasm32-unknown-unknown: `rustup target add wasm32-unknown-unknown` once).
//
//   node scripts/build-compiler.mjs
import { execFileSync } from "node:child_process";
import { copyFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const target = "wasm32-unknown-unknown";
// Panic messages carry source paths: without this computer's folders.
const flags = [process.env.RUSTFLAGS, `--remap-path-prefix=${homedir()}=~`, `--remap-path-prefix=${root}=wingfold`].filter(Boolean).join(" ");
execFileSync("cargo", ["build", "--locked", "--profile", "npm-wasm", "--target", target, "-p", "wingfold_compiler"], {
  cwd: root,
  stdio: "inherit",
  env: { ...process.env, RUSTFLAGS: flags },
});
const out = join(root, "packages/compiler/compiler.wasm");
copyFileSync(join(process.env.CARGO_TARGET_DIR ?? join(root, "target"), target, "npm-wasm/wingfold_compiler.wasm"), out);
console.log(`packages/compiler/compiler.wasm: ${(statSync(out).size / 1e6).toFixed(1)} MB`);
