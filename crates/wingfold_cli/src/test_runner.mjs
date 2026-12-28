// What `wingfold test` runs in Node (embedded in the binary, written next to the test build).
//
// Test files share processes: a file is loaded, its tests run, and what it left behind is put
// away before the next one is loaded. `node --test` alone gives every file a process, which loads
// jsdom and builds the app again each time; its `--test-isolation=none` loads all files first,
// so a `beforeEach` of one runs for the tests of the others and they share the app's modules.
import { AsyncLocalStorage } from "node:async_hooks";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import * as nodeModule from "node:module";
import { basename, isAbsolute, join, relative, sep } from "node:path";
import { after, describe, mock, run } from "node:test";
import * as reporters from "node:test/reporters";
import { fileURLToPath, pathToFileURL } from "node:url";

/** How long a process may take to end after its last test (an open connection keeps it alive). */
const PATIENCE = 3000;

/** The first process: runs the shards (each a script that calls `shard`) and reports all of them as one. */
export async function main({ shards, workers, reporter = "spec" }) {
  let report = reporters[reporter];
  if (!report) {
    // A reporter of the project: a package or a path.
    const spec = /^\.|^\//.test(reporter) ? pathToFileURL(reporter).href : reporter;
    const from = pathToFileURL(process.cwd() + sep + "package.json").href;
    const found = await import(spec === reporter ? pathToFileURL(nodeModule.createRequire(from).resolve(spec)).href : spec);
    report = found.default;
  }
  let tests = 0;
  const stream = run({ files: shards, concurrency: workers, isolation: "process" });
  stream.on("test:fail", (e) => {
    if (e.todo === undefined || e.todo === false) process.exitCode = 1;
  });
  if (process.env.GITHUB_ACTIONS) stream.on("test:fail", annotate);
  const count = (e) => {
    if (e.details?.type !== "suite") tests++;
  };
  stream.on("test:pass", count);
  stream.on("test:fail", count);
  stream.on("end", () => {
    if (!tests && !process.exitCode) process.exitCode = 3; // (the command says it)
  });
  // `spec` is a class (or, called, an instance of it), the others are generator functions.
  const made = report === reporters.spec ? new report() : report;
  (process.env.WF_TEST_NAME || process.env.WF_TEST_SIDE ? stream.compose(withTests) : stream).compose(made).pipe(process.stdout);
}

/** GitHub Actions: a failed test, shown at its line of the pull request. */
function annotate(e) {
  const error = e.details?.error;
  if (!e.file || e.todo || error?.failureType === "subtestsFailed") return;
  const cause = error?.cause ?? error;
  // Where it failed in the test file, or else where the test is.
  const at = String(cause?.stack ?? "").split("\n").map((l) => /(file:\/\/[^\s()]+?)(?:\?f=\d+)?:(\d+):\d+/.exec(l)).find((m) => m && fileURLToPath(m[1]) === e.file);
  const text = (s) => String(s).replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
  const value = (s) => text(s).replace(/:/g, "%3A").replace(/,/g, "%2C");
  console.error(`::error file=${value(label(process.cwd(), e.file))},line=${at?.[2] ?? e.line ?? 1},title=${value(e.name)}::${text(cause?.message ?? cause ?? "failed")}`);
}

/**
 * A number for this process that no other running one has, from 1 to the number of workers:
 * WF_TEST_WORKER, for a database (or a port, a folder) of its own.
 */
function takeNumber() {
  for (let i = 1; ; i++) {
    const dir = join(import.meta.dirname, `worker-${i}`);
    try {
      mkdirSync(dir);
    } catch (e) {
      if (e.code === "EEXIST") continue;
      throw e;
    }
    process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
    process.env.WF_TEST_WORKER = String(i);
    return;
  }
}

/** `--name`, `--frontend`, `--backend`: leaves out the files that no test is left of. */
async function* withTests(events) {
  let held = [];
  for await (const e of events) {
    const file = e.data?.nesting === 0 && e.data.details?.type === "suite";
    if (file && e.type === "test:pass" && held.every((h) => !h.data?.nesting)) {
      held = [];
      continue;
    }
    held.push(e);
    if (!(file && (e.type === "test:pass" || e.type === "test:fail")) && e.type !== "test:summary") continue;
    yield* held;
    held = [];
  }
  yield* held;
}

/** A process of tests: the files, one after another. `whole`: those whose tests are all of the side asked for. */
export async function shard(files, { cwd, app, out, server, whole, compiled }) {
  if (process.env.WF_TEST_NAME || process.env.WF_TEST_SIDE) onlySome(process.env.WF_TEST_NAME, process.env.WF_TEST_SIDE);
  takeNumber();
  sources(cwd, compiled);
  let n = 0;
  for (const file of files) {
    // @wingfold/kit/test reads this: the build to use, the number that makes the app's modules
    // this file's own, and where to say what to put away after it.
    const state = (globalThis.__wf_test = { app, out, server, file: ++n, cleanups: [], whole: whole.includes(file) });
    const env = { ...process.env };
    const { fetch } = globalThis;
    const reset = async () => {
      globalThis.fetch = fetch; // (@wingfold/kit/test puts its own there again)
      for (const f of state.cleanups.reverse()) await f();
      mock.reset();
      if (process.cwd() !== cwd) process.chdir(cwd);
      for (const k of Object.keys(process.env)) if (!(k in env)) delete process.env[k];
      for (const [k, v] of Object.entries(env)) if (process.env[k] !== v) process.env[k] = v;
    };
    await new Promise((done) => {
      describe(label(cwd, file), async () => {
        try {
          await import(`${pathToFileURL(file).href}?f=${state.file}`);
        } catch (e) {
          // (Its hooks do not run.) The error is the file's failure.
          await reset();
          done();
          throw e;
        }
        // After the file's own `after`s, which may still use the app: hooks run in the order they are given.
        after(async () => {
          try {
            await reset();
          } finally {
            done();
          }
        });
      });
    });
  }
  setTimeout(() => {
    const open = [...new Set(process.getActiveResourcesInfo())].filter((x) => x !== "PipeWrap").join(", "); // (its own output)
    console.error(`the tests are done, but something keeps the process open (${open}): close connections, servers and timers in after()`);
    process.exit();
  }, PATIENCE).unref();
}

/** What a bundler makes of a file that is not code: its address. */
const ASSET = /\.(svg|png|jpe?g|gif|webp|avif|ico|woff2?|ttf|otf|mp[34]|webm|ogg|wav|pdf|txt|md)$/i;
const STYLE = /\.(css|scss|sass|less|styl|pcss)$/i;

/**
 * How test files import the project's sources: components (`.wf`, `.wf.ts`) are compiled, styles are
 * empty, assets are their address, and an extension may be left out as with a bundler.
 *
 * Each test file (`?f=<n>`) gets its own copy of the project's modules and of the runtime; npm packages
 * are loaded once.
 */
function sources(cwd, compiled) {
  const project = pathToFileURL(cwd).href + "/";
  /** Where @wingfold/runtime is (outside the project when it is linked). */
  let runtime = null;
  const mine = (url) => (url.startsWith(project) && !url.includes("/node_modules/")) || (runtime !== null && url.startsWith(runtime));
  const find = (specifier, context, next) => {
    try {
      return next(specifier, context);
    } catch (e) {
      const from = context.parentURL ?? "";
      if (!/^\.\.?(\/|$)/.test(specifier) || !mine(from) || !["ERR_MODULE_NOT_FOUND", "ERR_UNSUPPORTED_DIR_IMPORT"].includes(e.code)) throw e;
      const base = new URL(specifier, from).href.replace(/\/$/, "");
      const tries = [".ts", ".js", ".mjs", ".wf.ts", ".wf", "/index.ts", "/index.js"].map((x) => base + x);
      const url = tries.find((u) => existsSync(fileURLToPath(u)));
      if (!url) throw e;
      return next(url, context);
    }
  };
  nodeModule.registerHooks({
    resolve(specifier, context, next) {
      const file = /\?f=\d+$/.exec(context.parentURL ?? "")?.[0];
      const found = find(specifier, context, next);
      if (!file || found.url.includes("?")) return found;
      if (specifier === "@wingfold/runtime" || specifier.startsWith("@wingfold/runtime/")) runtime ??= new URL("./", found.url).href;
      return mine(found.url) ? { ...found, url: found.url + file } : found;
    },
    load(url, context, next) {
      if (!url.startsWith("file:")) return next(url, context);
      const path = url.replace(/[?#].*$/, "");
      const js = (source) => ({ format: "module", source, shortCircuit: true });
      if (/\.wf(\.ts)?$/.test(path)) return js(component(fileURLToPath(path), compiled));
      if (STYLE.test(path)) return js("export default {};");
      if (ASSET.test(path)) return js(`export default ${JSON.stringify("/" + basename(fileURLToPath(path)))};`);
      return next(url, context);
    },
  });
}

/** A component as JavaScript: compiled before the tests, or now (a package's, a Kit app's own). */
function component(file, compiled) {
  let made = compiled[file];
  if (!made) {
    const r = spawnSync(process.env.WF_BINARY ?? "wingfold", ["test", "--compile", file], { encoding: "utf8", maxBuffer: 1 << 28 });
    if (r.error) throw r.error;
    made = compiled[file] = r.status === 0 ? { code: r.stdout } : { error: r.stderr };
  }
  if (made.error) throw new Error(made.error.trim());
  return made.code ?? readFileSync(made.file, "utf8");
}

function label(cwd, file) {
  const rel = relative(cwd, file);
  return rel && !rel.startsWith("..") && !isAbsolute(rel) ? rel.split(sep).join("/") : file;
}

/**
 * The test files get a `node:test` in which only some tests exist.
 *
 * `--name`: those whose name, or the name of a `describe` around them, matches. (Node's own filter also
 * asks for the name of the suite that holds a file, before the file is loaded.)
 * `--frontend`: those that call `render(…)`; `--backend`: the others. So each test is on one side.
 */
function onlySome(text, side) {
  const parts = /^\/(.*)\/([a-z]*)$/s.exec(text ?? "");
  const re = parts ? new RegExp(parts[1], parts[2].replace("g", "")) : new RegExp(text ?? "");
  const here = (body) => !side || globalThis.__wf_test.whole || /\brender\s*\(/.test(String(body)) === (side === "frontend");
  const inside = new AsyncLocalStorage();
  const wrap = (fn, suite) =>
    new Proxy(fn, {
      get: (t, k) => (["skip", "todo", "only"].includes(k) ? wrap(t[k], suite) : t[k]),
      apply(t, self, args) {
        const body = args.find((a) => typeof a === "function");
        const name = typeof args[0] === "string" ? args[0] : (args[0]?.name ?? body?.name ?? "");
        const named = inside.getStore() || re.test(name);
        if (named && (suite || here(body))) {
          return Reflect.apply(t, self, suite ? args.map((a) => (a === body ? (...x) => inside.run(true, () => body(...x)) : a)) : args);
        }
        return suite && body ? Reflect.apply(t, self, args) : Promise.resolve();
      },
    });
  globalThis.__wf_named = wrap;
  const source = `import * as t from "node:test";
export * from "node:test";
const w = globalThis.__wf_named;
export const test = w(t.test), it = w(t.it), describe = w(t.describe, true), suite = w(t.suite, true);
export default test;`;
  const url = "data:text/javascript," + encodeURIComponent(source);
  const runner = import.meta.url;
  nodeModule.registerHooks({
    resolve: (specifier, context, next) =>
      (specifier === "node:test" && context.parentURL !== runner && context.parentURL !== url ? { url, format: "module", shortCircuit: true } : next(specifier, context)),
  });
}
