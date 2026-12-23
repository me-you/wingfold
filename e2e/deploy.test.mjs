// wingfold kit build --adapter vercel | netlify, on examples/kit-app plus a route that
// imports an npm package (with a dependency of its own):
// - Vercel: .vercel/output follows the Build Output API v3; the function folder,
//   moved somewhere else on its own (Vercel ships nothing above it), answers
//   through node:http as Vercel's Node.js launcher calls it; config.json's routes,
//   applied the way Vercel applies them, give the headers, the prerendered pages,
//   the files, then the function.
// - Netlify: the function answers Requests; netlify.toml publishes dist/client;
//   NETLIFY=true in the build's environment is enough.
import { test, before } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const root = resolve(import.meta.dirname, "..");
const wf = join(root, "target/debug/wingfold");

/** A project folder: app/ (the kit-app), node_modules with a package the server imports. */
function project() {
  const dir = mkdtempSync(join(tmpdir(), "wf-deploy-"));
  cpSync(join(root, "examples/kit-app"), join(dir, "app"), { recursive: true, filter: (p) => !p.includes("/$") });
  mkdirSync(join(dir, "app/routes/api/pkg"), { recursive: true });
  writeFileSync(join(dir, "app/routes/api/pkg/+server.ts"), 'import { hi } from "greet";\n\nexport function GET() {\n  return { hi: hi("wf") };\n}\n');
  for (const [name, code, deps] of [
    ["greet", 'import { upper } from "shout";\nexport const hi = (n) => "hello " + upper(n);\n', { shout: "1.0.0" }],
    ["shout", "export const upper = (s) => s.toUpperCase();\n", {}],
  ]) {
    mkdirSync(join(dir, "node_modules", name), { recursive: true });
    writeFileSync(join(dir, "node_modules", name, "package.json"), JSON.stringify({ name, version: "1.0.0", type: "module", main: "index.js", dependencies: deps }));
    writeFileSync(join(dir, "node_modules", name, "index.js"), code);
  }
  writeFileSync(join(dir, "package.json"), JSON.stringify({ name: "p", private: true, type: "module" }));
  return dir;
}

function build(dir, args = [], env = {}) {
  const r = spawnSync(wf, ["kit", "build", "app", "--out", "dist", ...args], { cwd: dir, encoding: "utf8", env: { ...process.env, VERCEL: "", NETLIFY: "", ...env } });
  assert.equal(r.status, 0, r.stderr);
  return r.stderr;
}

const origin = { origin: "http://localhost:3217" };

test("Vercel: Build Output API v3, a self-contained function, routes as Vercel applies them", async () => {
  const dir = project();
  const log = build(dir, ["--adapter", "vercel"]);
  assert.match(log, /Vercel: \.vercel\/output/);
  assert.match(log, /npm packages put in the function: greet, shout/);
  const out = join(dir, ".vercel/output");
  const config = JSON.parse(readFileSync(join(out, "config.json"), "utf8"));
  assert.equal(config.version, 3);
  const vc = JSON.parse(readFileSync(join(out, "functions/index.func/.vc-config.json"), "utf8"));
  assert.deepEqual(vc, { runtime: "nodejs22.x", handler: "index.mjs", launcherType: "Nodejs", supportsResponseStreaming: true });
  const statics = join(out, "static");
  assert.ok(existsSync(join(statics, "favicon.svg")) && existsSync(join(statics, "_wf")));
  const all = (d) => readdirSync(d, { recursive: true }).map(String);
  assert.deepEqual(all(statics).filter((f) => /\.(br|gz)$/.test(f) || f === "_headers"), [], "no precompressed copies, no _headers");

  // The function alone, somewhere else: nothing outside its folder.
  const alone = mkdtempSync(join(tmpdir(), "wf-vercel-func-"));
  cpSync(join(out, "functions/index.func"), alone, { recursive: true });
  const { default: handle } = await import(pathToFileURL(join(alone, "index.mjs")).href);
  const server = createServer(handle).listen(3217);
  try {
    // What Vercel does with config.json: header routes go on, a dest rewrites, "filesystem" serves a file, the rest is the function.
    async function vercel(path, init) {
      const headers = {};
      let target = path.split("?")[0];
      for (const r of config.routes) {
        if (r.handle === "filesystem") {
          const file = join(statics, decodeURIComponent(target));
          if (target !== "/" && existsSync(file) && !readdirSync(join(file, "..")).includes(target.split("/").pop() + "/")) {
            try {
              return { file: readFileSync(file, "utf8"), headers };
            } catch {}
          }
          continue;
        }
        if (!new RegExp(r.src).test(target)) continue;
        if (r.headers) Object.assign(headers, r.headers);
        if (r.dest) {
          if (r.dest === "/index") {
            const res = await fetch("http://localhost:3217" + path, init);
            return { res, headers };
          }
          target = r.dest;
        }
        if (!r.continue && !r.dest) break;
      }
      throw new Error("no route: " + path);
    }

    const api = await vercel("/api/hello?name=v");
    assert.deepEqual(await api.res.json(), { hello: "v" });
    const post = await vercel("/api/hello", { method: "POST", headers: { "content-type": "application/json", ...origin }, body: '{"n":21}' });
    assert.deepEqual(await post.res.json(), { doubled: 42 });
    assert.deepEqual(await (await vercel("/api/pkg")).res.json(), { hi: "hello WF" }, "the npm package and its dependency, copied into the function");
    const page = await vercel("/scores?delay=0");
    assert.equal(page.res.status, 200);
    assert.match(await page.res.text(), /<title>Scores/);
    const missing = await vercel("/nope");
    assert.equal(missing.res.status, 404);
    // A prerendered page: its file, at its clean path.
    const about = await vercel("/about");
    assert.ok(about.file, "about.html from the static files");
    assert.match(about.file, /<html/);
    // Client files: from the static files, with the long cache from _headers.
    const js = readdirSync(join(statics, "_wf/runtime")).find((f) => f.endsWith(".js"));
    const asset = await vercel("/_wf/runtime/" + js);
    assert.ok(asset.file);
    assert.equal(asset.headers["cache-control"], "public, max-age=31536000, immutable");
  } finally {
    server.close();
  }
});

test("Netlify: a fetch function over the build, netlify.toml, found from NETLIFY=true", async () => {
  const dir = project();
  const log = build(dir, [], { NETLIFY: "true" });
  assert.match(log, /Netlify: \.netlify\/v1\/functions\/wf-server\.mjs/);
  assert.match(readFileSync(join(dir, "netlify.toml"), "utf8"), /publish = "dist\/client"/);
  assert.ok(existsSync(join(dir, "dist/client/_headers")), "the publish folder's _headers: Netlify reads it as it is");
  const mod = await import(pathToFileURL(join(dir, ".netlify/v1/functions/wf-server.mjs")).href);
  assert.deepEqual(mod.config.path, "/*");
  assert.equal(mod.config.preferStatic, true);
  assert.deepEqual(mod.config.includedFiles, ["dist/server/**"]);
  const call = (path, init) => mod.default(new Request("https://site.netlify.app" + path, init), {});
  assert.deepEqual(await (await call("/api/hello?name=n")).json(), { hello: "n" });
  assert.deepEqual(await (await call("/api/pkg")).json(), { hi: "hello WF" });
  const post = await call("/api/hello", { method: "POST", headers: { "content-type": "application/json", origin: "https://site.netlify.app" }, body: '{"n":4}' });
  assert.deepEqual(await post.json(), { doubled: 8 });
  const page = await call("/scores?delay=0");
  assert.match(await page.text(), /<title>Scores/);
  // A second build keeps the user's netlify.toml.
  writeFileSync(join(dir, "netlify.toml"), "[build]\n  publish = \"dist/client\"\n  # mine\n");
  build(dir, ["--adapter", "netlify"]);
  assert.match(readFileSync(join(dir, "netlify.toml"), "utf8"), /# mine/);
});

test("--adapter with an unknown name: an error that says what runs without one", () => {
  const dir = project();
  const r = spawnSync(wf, ["kit", "build", "app", "--out", "dist", "--adapter", "leapcell"], { cwd: dir, encoding: "utf8" });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /Leapcell/);
});
