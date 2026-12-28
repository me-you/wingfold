// What `wingfold test` runs in Node (embedded in the binary, written next to the test build).
//
// Test files share processes: a file is loaded, its tests run, and what it left behind is put
// away before the next one is loaded. `node --test` alone gives every file a process, which loads
// jsdom and builds the app again each time; its `--test-isolation=none` loads all files first,
// so a `beforeEach` of one runs for the tests of the others and they share the app's modules.
import { AsyncLocalStorage } from "node:async_hooks";
import * as nodeModule from "node:module";
import { isAbsolute, relative, sep } from "node:path";
import { after, describe, mock, run } from "node:test";
import * as reporters from "node:test/reporters";
import { pathToFileURL } from "node:url";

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
  const count = (e) => {
    if (e.details?.type !== "suite") tests++;
  };
  stream.on("test:pass", count);
  stream.on("test:fail", count);
  stream.on("end", () => {
    if (tests || process.exitCode) return;
    const { WF_TEST_NAME: name, WF_TEST_SIDE: side } = process.env;
    console.error(name ? `no ${side ? side + " " : ""}test matches ${name}` : side ? `there are no ${side} tests` : "the files have no tests");
    process.exitCode = 2;
  });
  // `spec` is a class (or, called, an instance of it), the others are generator functions.
  const made = report === reporters.spec ? new report() : report;
  (process.env.WF_TEST_NAME || process.env.WF_TEST_SIDE ? stream.compose(withTests) : stream).compose(made).pipe(process.stdout);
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
export async function shard(files, { cwd, app, out, whole }) {
  if (process.env.WF_TEST_NAME || process.env.WF_TEST_SIDE) onlySome(process.env.WF_TEST_NAME, process.env.WF_TEST_SIDE);
  let n = 0;
  for (const file of files) {
    // @wingfold/kit/test reads this: the build to use, the number that makes the app's modules
    // this file's own, and where to say what to put away after it.
    const state = (globalThis.__wf_test = { app, out, file: ++n, cleanups: [], whole: whole.includes(file) });
    const env = { ...process.env };
    const reset = async () => {
      for (const f of state.cleanups.reverse()) await f();
      mock.reset();
      if (process.cwd() !== cwd) process.chdir(cwd);
      for (const k of Object.keys(process.env)) if (!(k in env)) delete process.env[k];
      for (const [k, v] of Object.entries(env)) if (process.env[k] !== v) process.env[k] = v;
    };
    await new Promise((done) => {
      describe(label(cwd, file), async () => {
        try {
          await import(pathToFileURL(file).href);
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
