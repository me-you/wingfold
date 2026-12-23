// The files of a GitHub release, each named after its version and platform:
//
//   wingfold-v0.1.0-linux-x64.tar.gz   the command, the licenses and the README (.zip for Windows)
//   wingfold-v0.1.0.vsix               the VS Code extension (packages/vscode: npm run package)
//   wingfold-devtools-v0.1.0.zip       the DevTools extension, as the Chrome Web Store takes it
//   SHA256SUMS                         `sha256sum -c SHA256SUMS`
//
//   node scripts/release-files.mjs --bins <dir with wingfold-<platform>/wingfold[.exe]> --out dist-release
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { versions } from "./version.mjs";

const root = resolve(import.meta.dirname, "..");
const args = process.argv.slice(2);
const opt = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined);
if (!opt("--bins")) throw new Error("--bins <dir> is missing");
const bins = resolve(opt("--bins"));
const out = resolve(opt("--out") ?? join(root, "dist-release"));
const version = versions()[0][2];

mkdirSync(out, { recursive: true });
if (readdirSync(out).length) throw new Error(`${out} is not empty`);
const zip = (file, cwd, ...what) => execFileSync("zip", ["-q", "-r", file, ...what], { cwd });

for (const dir of readdirSync(bins).filter((d) => d.startsWith("wingfold-")).sort()) {
  const windows = dir.includes("win32");
  const exe = windows ? "wingfold.exe" : "wingfold";
  const name = `wingfold-v${version}-${dir.slice("wingfold-".length)}`;
  const tmp = mkdtempSync(join(tmpdir(), "wf-release-"));
  mkdirSync(join(tmp, name));
  copyFileSync(join(bins, dir, exe), join(tmp, name, exe));
  chmodSync(join(tmp, name, exe), 0o755); // (lost on the way through the workflow's artifacts)
  for (const f of ["LICENSE-APACHE", "LICENSE-MIT", "README.md"]) {
    copyFileSync(join(root, f), join(tmp, name, f));
    chmodSync(join(tmp, name, f), 0o644);
  }
  if (windows) zip(join(out, `${name}.zip`), tmp, name);
  else execFileSync("tar", ["czf", join(out, `${name}.tar.gz`), "-C", tmp, name]);
  rmSync(tmp, { recursive: true });
}
copyFileSync(join(root, "packages/vscode/wingfold.vsix"), join(out, `wingfold-v${version}.vsix`));
zip(join(out, `wingfold-devtools-v${version}.zip`), join(root, "packages/devtools-extension"), "manifest.json", "devtools.html", "devtools.js", "panel.html", "panel.js", "icons");

const files = readdirSync(out).sort();
writeFileSync(join(out, "SHA256SUMS"), files.map((f) => `${createHash("sha256").update(readFileSync(join(out, f))).digest("hex")}  ${f}\n`).join(""));
console.log([...files, "SHA256SUMS"].join("\n"));
