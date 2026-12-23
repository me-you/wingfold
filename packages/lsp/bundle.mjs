// Bundles the language server into one CommonJS file with what it reads next to it:
// <dir>/server.cjs (TypeScript and the CSS language service inside), TypeScript's lib
// files and wf-env.d.ts. Used for the VS Code extension (packages/vscode/build.mjs) and
// the npm package @wingfold/lsp (scripts/npm-pack.mjs), so both run the same server.
//
//   node packages/lsp/bundle.mjs <dir>
import { build } from "esbuild";
import { chmodSync, copyFileSync, mkdirSync, readdirSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";

const here = import.meta.dirname;

export async function bundleServer(dir) {
  mkdirSync(dir, { recursive: true });
  // The server is ESM; as one CommonJS file it loads TypeScript (CommonJS) as is.
  await build({
    entryPoints: [join(here, "src/server.ts")],
    outfile: join(dir, "server.cjs"),
    bundle: true,
    platform: "node",
    format: "cjs",
    target: "node20",
    // The ESM builds: the UMD ones of the CSS service load their parts with dynamic require.
    mainFields: ["module", "main"],
    define: { "import.meta.url": "__wf_url" },
    banner: { js: '#!/usr/bin/env node\nconst __wf_url = require("node:url").pathToFileURL(__filename).href;' },
    minify: true,
    legalComments: "external",
  });
  chmodSync(join(dir, "server.cjs"), 0o755);
  // TypeScript looks for its lib files next to itself, which is now server.cjs.
  const tsLib = dirname(createRequire(join(here, "package.json")).resolve("typescript"));
  for (const f of readdirSync(tsLib)) if (/^lib\..*\.d\.ts$/.test(f)) copyFileSync(join(tsLib, f), join(dir, f));
  copyFileSync(join(here, "../runtime/src/wf-env.d.ts"), join(dir, "wf-env.d.ts"));
}

if (process.argv[1] && resolve(process.argv[1]) === join(here, "bundle.mjs")) {
  const dir = process.argv[2];
  if (!dir) {
    console.error("usage: node packages/lsp/bundle.mjs <dir>");
    process.exit(1);
  }
  await bundleServer(resolve(dir));
  console.log(`${dir}: server.cjs ready`);
}
