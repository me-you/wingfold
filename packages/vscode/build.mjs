// Bundles the extension and the language server into dist/, so the .vsix
// needs nothing else: dist/extension.cjs (vscode-languageclient inside),
// dist/server.cjs (TypeScript and the CSS language service inside), the
// TypeScript lib files the server loads, and wf-env.d.ts (the server part is
// packages/lsp/bundle.mjs, shared with the npm package @wingfold/lsp).
import { build } from "esbuild";
import { mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { bundleServer } from "../lsp/bundle.mjs";

const here = import.meta.dirname;
const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });
mkdirSync(dist);

await build({
  entryPoints: [join(here, "extension.cjs")],
  outfile: join(dist, "extension.cjs"),
  bundle: true,
  platform: "node",
  format: "cjs",
  target: "node20",
  external: ["vscode"],
  minify: true,
});

await bundleServer(dist);
console.log("dist/ ready");
