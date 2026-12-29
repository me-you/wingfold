// npm packages of Wingfold, the way esbuild and Biome ship native binaries:
//
//   @wingfold/cli           the `wingfold` command (and its short alias `wf`): a small launcher that runs the binary
//                           of this machine (its optionalDependencies, one per platform)
//   @wingfold/cli-<os>-<cpu>      the binary itself (only the one for the machine is installed)
//   @wingfold/lsp          the language server for editors (one bundled file; needs Node.js 20+)
//   @wingfold/kit, @wingfold/runtime    what app code imports (types for the editor and tsc,
//                           and @wingfold/kit's testing helpers); the binary carries its own copy.
//                           @wingfold/runtime also ships plain JavaScript (dist/, types removed), so
//                           components built with `wingfold build` run on Node and in browsers without
//                           a TypeScript step; its .ts sources stay for the types
//
//   @wingfold/compiler     the compiler as WebAssembly, for JavaScript tools (scripts/build-compiler.mjs first)
//   @wingfold/vite         the Vite plugin
//
//   node scripts/npm-pack.mjs --bin linux-x64=target/release/wingfold [--bin darwin-arm64=…] [--version 0.1.0] [--out dist-npm]
//
// Writes each package under --out and an npm tarball of it (`npm pack`), ready
// for `npm publish <tarball> --access public` (the release workflow does that).
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { execFileSync } from "node:child_process";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const args = process.argv.slice(2);
const opt = (name) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
};
const bins = args.flatMap((a, i) => (a === "--bin" ? [args[i + 1]] : [])).map((b) => {
  const [platform, path] = b.split("=");
  const [os, cpu] = platform.split("-");
  if (!os || !cpu || !path) throw new Error(`--bin is <os>-<cpu>=<path> (${b})`);
  return { platform, os, cpu, path };
});
const version = opt("--version") ?? /^version = "(.+)"$/m.exec(readFileSync(join(root, "Cargo.toml"), "utf8"))[1];
const out = resolve(opt("--out") ?? join(root, "dist-npm"));
if (!bins.length) throw new Error("give at least one --bin <os>-<cpu>=<path>");

// A binary built on this computer keeps its source paths (panic locations), and with
// them the user name in the home folder. The release workflow builds on CI; when
// packing a local build, it must have been built with the paths rewritten.
if (!process.env.CI) {
  const home = homedir();
  for (const b of bins) {
    if (home.length > 1 && readFileSync(b.path).includes(home)) {
      throw new Error(
        `${b.path} contains ${home} (source paths of this computer). Build it with\n` +
          `  RUSTFLAGS="--remap-path-prefix=${home}=~ --remap-path-prefix=${root}=wingfold" CARGO_PROFILE_RELEASE_STRIP=symbols cargo build --release -p wingfold_cli\n` +
          "or publish from the release workflow (.github/workflows/release.yml).",
      );
    }
  }
}

rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
const json = (dir, data) => writeFileSync(join(dir, "package.json"), JSON.stringify(data, null, 2) + "\n");
const repo = "https://github.com/me-you/wingfold";
const common = {
  version,
  license: "MIT OR Apache-2.0",
  author: "me-you <m.ueda@yous-f.com>",
  homepage: `${repo}#readme`,
  bugs: { url: `${repo}/issues` },
  repository: { type: "git", url: `git+${repo}.git` },
  keywords: ["wingfold", "web", "framework", "compiler", "webassembly", "ssr"],
};
/** `repository` pointing at the package's folder in the repository. */
const at = (directory) => ({ repository: { ...common.repository, directory } });
const dirs = [];

/** A README for the packages that have no folder of their own in the repository. */
function readme(dir, title, body) {
  writeFileSync(
    join(dir, "README.md"),
    `# ${title}\n\n${body}\n\nPart of [Wingfold](${repo}), an adaptive, compiler-first web framework. ` +
      `See the [guide](${repo}/blob/main/docs/guide.md) ([日本語](${repo}/blob/main/docs/guide.ja.md)).\n\n## License\n\nMIT OR Apache-2.0\n`,
  );
}

// One package per platform: the binary.
for (const b of bins) {
  const dir = join(out, `cli-${b.platform}`);
  const exe = b.os === "win32" ? "wingfold.exe" : "wingfold";
  mkdirSync(join(dir, "bin"), { recursive: true });
  copyFileSync(b.path, join(dir, "bin", exe));
  chmodSync(join(dir, "bin", exe), 0o755);
  json(dir, { name: `@wingfold/cli-${b.platform}`, ...common, description: `The Wingfold binary for ${b.os} ${b.cpu}.`, os: [b.os], cpu: [b.cpu], files: ["bin"], preferUnplugged: true });
  readme(dir, `@wingfold/cli-${b.platform}`, `The \`wingfold\` binary for ${b.os} ${b.cpu}. Install [\`@wingfold/cli\`](https://www.npmjs.com/package/@wingfold/cli) instead: it installs the binary for your platform.`);
  dirs.push(dir);
}

// The launcher.
{
  const dir = join(out, "cli");
  mkdirSync(join(dir, "bin"), { recursive: true });
  mkdirSync(join(dir, "lib"), { recursive: true });
  writeFileSync(
    join(dir, "lib/index.js"),
    `import { createRequire } from "node:module";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);

/** Where this machine's Wingfold binary is (WF_BINARY overrides). */
export function binaryPath() {
  if (process.env.WF_BINARY) return process.env.WF_BINARY;
  const pkg = \`@wingfold/cli-\${process.platform}-\${process.arch}\`;
  try {
    return join(dirname(require.resolve(\`\${pkg}/package.json\`)), "bin", process.platform === "win32" ? "wingfold.exe" : "wingfold");
  } catch {
    throw new Error(\`wingfold: \${pkg} for this platform (\${process.platform}-\${process.arch}) is not installed. Run npm install again (without --no-optional), or give the path of Wingfold in WF_BINARY\`);
  }
}
`,
  );
  writeFileSync(
    join(dir, "bin/wingfold.js"),
    `#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { binaryPath } from "../lib/index.js";

let bin;
try {
  bin = binaryPath();
} catch (e) {
  console.error(e.message);
  process.exit(1);
}
const r = spawnSync(bin, process.argv.slice(2), { stdio: "inherit" });
if (r.error) {
  console.error(r.error.message);
  process.exit(1);
}
process.exit(r.status ?? 1);
`,
  );
  chmodSync(join(dir, "bin/wingfold.js"), 0o755);
  json(dir, {
    name: "@wingfold/cli",
    ...common,
    description: "The Wingfold command (also `wf`): compile .wf components and build Wingfold Kit apps (wingfold create, wingfold kit dev, wingfold kit build, wingfold check).",
    type: "module",
    bin: { wingfold: "bin/wingfold.js", wf: "bin/wingfold.js" },
    exports: { ".": "./lib/index.js" },
    files: ["bin", "lib"],
    optionalDependencies: Object.fromEntries(bins.map((b) => [`@wingfold/cli-${b.platform}`, version])),
  });
  readme(
    dir,
    "@wingfold/cli",
    "The `wingfold` command (and its short alias `wf`). It installs a prebuilt binary for your platform; Rust is not needed.\n\n" +
      "```sh\nnpx @wingfold/cli create my-app\ncd my-app && npm install\nnpm run dev\n```\n\n" +
      "| Command | What it does |\n|---|---|\n" +
      "| `wingfold create <dir>` | A new app (`--db`, `--rust` and more) |\n" +
      "| `wingfold kit dev app` / `wingfold kit build app --out dist` | The development server, and the production build of a Wingfold Kit app |\n" +
      "| `wingfold build <files\\|dirs> --out <dir>` | Compiles `.wf` components to JavaScript (and WebAssembly) |\n" +
      "| `wingfold check <files\\|dirs>` | Diagnostics (`--types` for TypeScript errors, `--json` for tools) |\n" +
      "| `wingfold test [<files\\|dirs>]` | Runs `*.test.ts`: components, requests and pages of an app (`--frontend`, `--backend`, `--watch`) |\n" +
      "| `wingfold fmt <files\\|dirs>` | Formats `.wf` files |\n" +
      "| `wingfold convert <files\\|dirs>` | Vue and React components to `.wf` |\n\n" +
      "Supported platforms: Linux (x64, arm64), macOS (x64, arm64) and Windows (x64). `WF_BINARY` points the command at another binary.",
  );
  dirs.push(dir);
}

/**
 * src/*.ts → dist/*.js with the types removed (the runtime and Kit use erasable syntax only) and
 * `./x.ts` imports pointing at `./x.js`. Exports then give JavaScript to run and the
 * sources to type-check against: `{ types: "./src/x.ts", default: "./dist/x.js" }`.
 */
function withDist(dir, pkg) {
  mkdirSync(join(dir, "dist"), { recursive: true });
  for (const f of readdirSync(join(dir, "src"))) {
    // Vendored JavaScript (ByteMod's applier) goes as it is.
    if (f.endsWith(".js")) {
      copyFileSync(join(dir, "src", f), join(dir, "dist", f));
      continue;
    }
    if (!f.endsWith(".ts") || f.endsWith(".d.ts")) continue;
    const ts = readFileSync(join(dir, "src", f), "utf8");
    const js = stripTypeScriptTypes(ts, { mode: "strip" }).replace(/(from\s*|import\s*\(\s*)(["'])(\.\.?\/[^"']+)\.ts\2/g, "$1$2$3.js$2");
    writeFileSync(join(dir, "dist", f.replace(/\.ts$/, ".js")), js);
  }
  const js = (p) => p.replace(/^\.\/src\/(.+)\.ts$/, "./dist/$1.js");
  const exports = {};
  for (const [k, v] of Object.entries(pkg.exports)) {
    exports[k] = typeof v === "string" && v.endsWith(".ts") && !v.endsWith(".d.ts") ? { types: v, default: js(v) } : v;
  }
  return { ...pkg, ...(pkg.main && { main: js(pkg.main) }), exports };
}

// What app code imports.
for (const [name, extra] of [
  ["runtime", {}],
  ["kit", { dependencies: { "@wingfold/runtime": version } }],
]) {
  const dir = join(out, name);
  let files = ["src", "test"].filter((d) => existsSync(join(root, "packages", name, d)));
  for (const d of files) cpSync(join(root, "packages", name, d), join(dir, d), { recursive: true });
  const pkg = withDist(dir, JSON.parse(readFileSync(join(root, "packages", name, "package.json"), "utf8")));
  files = [...files, "dist"];
  for (const f of ["README.md", "README.ja.md"]) copyFileSync(join(root, "packages", name, f), join(dir, f));
  json(dir, { ...pkg, ...common, ...at(`packages/${name}`), ...extra, files: [...files, "README.ja.md"] });
  dirs.push(dir);
}

// For JavaScript tools: files as they are in the repository.
for (const [name, files, extra] of [
  ["compiler", ["index.js", "index.d.ts", "compiler.wasm"], {}],
  ["vite", ["index.js", "index.d.ts", "client.d.ts"], { dependencies: { "@wingfold/compiler": version }, peerDependencies: { "@wingfold/runtime": version } }],
]) {
  const dir = join(out, name);
  mkdirSync(dir, { recursive: true });
  for (const f of [...files, "README.md", "README.ja.md"]) {
    if (!existsSync(join(root, "packages", name, f))) throw new Error(`packages/${name}/${f} is missing${f.endsWith(".wasm") ? ": node scripts/build-compiler.mjs" : ""}`);
    copyFileSync(join(root, "packages", name, f), join(dir, f));
  }
  const { devDependencies: _, ...pkg } = JSON.parse(readFileSync(join(root, "packages", name, "package.json"), "utf8"));
  json(dir, { ...pkg, ...common, ...at(`packages/${name}`), ...extra, peerDependencies: { ...pkg.peerDependencies, ...extra.peerDependencies }, files: [...files, "README.ja.md"] });
  dirs.push(dir);
}

// The language server, for editors other than VS Code (the extension carries the same
// bundled server): one file with no dependencies, plus the .d.ts files it reads.
{
  const dir = join(out, "lsp");
  const { bundleServer } = await import("../packages/lsp/bundle.mjs");
  await bundleServer(dir);
  for (const f of ["README.md", "README.ja.md"]) copyFileSync(join(root, "packages/lsp", f), join(dir, f));
  const pkg = JSON.parse(readFileSync(join(root, "packages/lsp/package.json"), "utf8"));
  json(dir, {
    name: pkg.name,
    ...common,
    ...at("packages/lsp"),
    keywords: [...common.keywords, "lsp", "language-server"],
    description: pkg.description,
    bin: { "wingfold-lsp": "server.cjs" },
    files: ["server.cjs", "server.cjs.LEGAL.txt", "*.d.ts", "README.ja.md"],
    engines: { node: ">=20" },
  });
  dirs.push(dir);
}

// Every package carries the license texts.
for (const dir of dirs) for (const f of ["LICENSE-APACHE", "LICENSE-MIT"]) copyFileSync(join(root, f), join(dir, f));
for (const dir of dirs) execFileSync("npm", ["pack", "--silent", "--pack-destination", out], { cwd: dir, stdio: ["ignore", "ignore", "inherit"] });
console.log(`${dirs.length} packages (version ${version}) in ${out}`);
