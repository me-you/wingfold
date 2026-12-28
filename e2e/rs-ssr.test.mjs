// The Rust server rendering (wingfold_rs) writes the same HTML as the JS one, byte
// for byte (markers included, so the browser hydrates either): every
// component the Rust backend takes is rendered by both, with several props
// each, and the outputs compared. The Rust side is one cargo project: a
// module per component (`wingfold rs`), and a main that prints every render.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve, basename } from "node:path";

// Dates and times are compared in UTC: the JS side runs here, the Rust side inherits this.
process.env.TZ = "UTC";
// Without a locale, Node takes the language of this computer and the Rust server en-US.
for (const m of ["toLocaleString", "toLocaleDateString", "toLocaleTimeString"]) {
  const original = Date.prototype[m];
  Date.prototype[m] = function (locale = "en-US", options) {
    return original.call(this, locale, options);
  };
}

const root = resolve(import.meta.dirname, "..");
const wf = process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold");
const serverRuntime = join(root, "packages/runtime/src/server.ts");

// Component → the props to render it with (the JS and the Rust side get the same).
const cases = {
  "examples/Counter.wf": [{}, { start: 5 }],
  "examples/ClassToggle.wf": [{}],
  "examples/Filter.wf": [{}],
  "examples/Focus.wf": [{}],
  "examples/Ledger.wf": [{}],
  "examples/Sorter.wf": [{}],
  "examples/Tasks.wf": [{}],
  "examples/Twin.wf": [{}],
  "examples/Board.wf": [{}],
  "examples/Reorder.wf": [{}],
  // $context: Theme sets it for ThemeLabel; ThemeLabel alone finds nothing.
  "examples/Theme.wf": [{}],
  "examples/ThemeLabel.wf": [{}],
  "e2e/rs-fixtures/Spread.wf": [{}, { label: "<&>" }],
  "e2e/rs-fixtures/Dates.wf": [
    {},
    { at: "2025-12-31T23:59:59.999Z" },
    { at: "2026-07-04", names: ["Zebra", "apple", "Äpfel", "ápice", "_x"] },
    { at: "2026-01-02T00:00:00" },
    { at: "2026-11-15T13:30:00+09:00" },
  ],
  "e2e/rs-fixtures/People.wf": [{}, { empty: true }],
  "e2e/rs-fixtures/Table.wf": [{}, { which: 1 }, { which: 2 }],
  "e2e/rs-fixtures/Card.wf": [{ heading: "Heading" }, { heading: "<&>", n: 2.5 }],
  "e2e/rs-fixtures/Select.wf": [{}, { role: "<&\">", many: [], n: 1, maybe: "a" }, { role: "nobody", many: ["member", "admin"], n: 3 }],
  "e2e/rs-fixtures/Exprs.wf": [
    { title: "Test<x>", ratio: 0.1, words: ["a", "b"] },
    { title: "x & \"y\"", count: 7, ratio: 1 / 3, words: [], flag: true, maybe: "yes" },
    { title: "", count: 1, ratio: -2.5, words: ["日本😀"], maybe: null },
    { title: "abcdefghijk", count: 0, ratio: 1e21, words: ["1", "2", "3"] },
  ],
};

test("wingfold_rs: the same HTML as the JS server rendering, for every component it takes", { timeout: 900_000 }, async () => {
  // JS: wingfold build --ssr.
  const files = Object.keys(cases).map((f) => join(root, f));
  const ssr = mkdtempSync(join(tmpdir(), "wf-rs-js-"));
  execFileSync(wf, ["build", ...files, "--out", ssr, "--runtime", serverRuntime, "--ssr"], { stdio: "pipe" });
  // @wingfold/runtime/table: a copy next to e2e/node_modules, where @tanstack/table-core is installed.
  const tableRuntime = join(root, "e2e/.rs-ssr-table.ts");
  copyFileSync(join(root, "packages/runtime/src/table.ts"), tableRuntime);
  for (const f of readdirSync(ssr, { recursive: true })) {
    if (!String(f).endsWith(".js")) continue;
    const path = join(ssr, String(f));
    writeFileSync(path, readFileSync(path, "utf8").replaceAll('"@wingfold/runtime/table"', JSON.stringify(tableRuntime)));
  }

  // Rust: a module per component, and a main that prints every render as JSON.
  const proj = mkdtempSync(join(tmpdir(), "wf-rs-cargo-"));
  mkdirSync(join(proj, "src"));
  writeFileSync(
    join(proj, "Cargo.toml"),
    `[package]\nname = "rs_ssr_check"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\nwingfold_server = { path = ${JSON.stringify(join(root, "crates/wingfold_server"))} }\nserde_json = "1"\n\n[workspace]\n`,
  );
  let main = "use std::borrow::Cow;\n#[allow(unused_imports)]\nuse wingfold_server::rt::{self, R};\n\n";
  const calls = [];
  // Modules by file stem: a component imports its siblings as `super::<stem>`.
  for (const [file, propsList] of Object.entries(cases)) {
    const stem = basename(file, ".wf").toLowerCase();
    const args = ["rs", join(root, file)];
    for (const p of propsList) args.push("--props", JSON.stringify(p));
    const r = spawnSync(wf, args, { encoding: "utf8" });
    assert.equal(r.status, 0, `${file}: ${r.stderr}`);
    main += `#[allow(non_snake_case, dead_code, unused_imports)]\nmod ${stem} {\n#[allow(unused_imports)]\nuse std::borrow::Cow;\n#[allow(unused_imports)]\nuse wingfold_server::rt::{self, R};\n${r.stdout}\n}\n`;
    propsList.forEach((_, i) => calls.push(`{ let mut r = R::new(); ${stem}::render(&${stem}::props_${i}(), &mut r); out.push(serde_json::json!([${JSON.stringify(file)}, ${i}, r.out])); }`));
  }
  main += `fn main() {\n    let mut out = Vec::new();\n${calls.map((c) => "    " + c).join("\n")}\n    println!("{}", serde_json::Value::Array(out));\n}\n`;
  writeFileSync(join(proj, "src/main.rs"), main);
  const run = spawnSync("cargo", ["run", "-q"], { cwd: proj, encoding: "utf8", env: { ...process.env, CARGO_TARGET_DIR: join(root, "target/rs-ssr-check") }, maxBuffer: 64 << 20 });
  assert.equal(run.status, 0, run.stderr.slice(0, 6000));
  const rust = new Map(JSON.parse(run.stdout).map(([f, i, html]) => [`${f}#${i}`, html]));

  let compared = 0;
  for (const [file, propsList] of Object.entries(cases)) {
    // The output keeps the folders of the inputs (examples/…, e2e/…).
    const built = join(ssr, file.replace(/\.wf$/, ".js"));
    const { default: render } = await import(existsSync(built) ? built : join(ssr, basename(file, ".wf") + ".js"));
    propsList.forEach((p, i) => {
      const js = render(p);
      assert.equal(rust.get(`${file}#${i}`), js, `${file} with ${JSON.stringify(p)}`);
      compared++;
    });
  }
  assert.equal(compared, 34);
});
