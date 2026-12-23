// Chrome over the DevTools protocol, for the tests that need a real browser (no extra dependency).
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { join } from "node:path";

export const chrome = [
  process.env.CHROME_BIN,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/Applications/Chromium.app/Contents/MacOS/Chromium",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].find((p) => p && existsSync(p));

/**
 * `skip` for a test that needs Chrome: false when there is one. Without one the
 * test is skipped, except where REQUIRE_CHROME is set (CI), where that is an error.
 */
export function chromeSkip() {
  if (chrome) return false;
  if (process.env.REQUIRE_CHROME) throw new Error("REQUIRE_CHROME: Chrome が見つからない（CHROME_BIN で指定する）");
  return "Chrome が見つからない（CHROME_BIN で指定する）";
}

/** Starts Chrome; `open(url)` loads a page in a new tab and returns `evaluate(expr)` (awaits promises, returns JSON values). */
export async function launch(profileDir) {
  const browser = spawn(chrome, ["--headless=new", "--no-sandbox", "--remote-debugging-port=0", `--user-data-dir=${join(profileDir, "profile")}`, "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  const url = await new Promise((ok, fail) => {
    let buf = "";
    browser.stderr.on("data", (d) => {
      buf += d;
      const m = buf.match(/DevTools listening on (ws:\/\/\S+)/);
      if (m) ok(m[1]);
    });
    browser.on("exit", () => fail(new Error("Chrome exited:\n" + buf)));
  });
  const ws = new WebSocket(url);
  await new Promise((r) => ws.addEventListener("open", r));
  let nextId = 0;
  const pending = new Map();
  ws.addEventListener("message", (e) => {
    const m = JSON.parse(e.data);
    const p = m.id && pending.get(m.id);
    if (!p) return;
    pending.delete(m.id);
    m.error ? p.fail(new Error(m.error.message)) : p.ok(m.result);
  });
  const send = (method, params = {}, sessionId) => {
    const id = ++nextId;
    ws.send(JSON.stringify({ id, method, params, sessionId }));
    return new Promise((ok, fail) => pending.set(id, { ok, fail }));
  };
  async function open(url) {
    const { targetId } = await send("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
    await send("Page.enable", {}, sessionId);
    await send("Page.navigate", { url }, sessionId);
    const evaluate = async (expression) => {
      const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, sessionId);
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
      return r.result.value;
    };
    for (let i = 0; i < 400 && !(await evaluate("!!window.ready").catch(() => false)); i++) await new Promise((r) => setTimeout(r, 25));
    return evaluate;
  }
  return { open, close: () => (ws.close(), browser.kill()) };
}

/** Bundles the runtime and its parts (index.js, engine.js, …) into a folder for the browser with bun (on the PATH first; the copy in e2e/node_modules may not run). */
export function bundleRuntime(root, outdir, execFileSync) {
  const parts = ["index", "engine", "engine-worker", "heavy"].map((f) => join(root, `packages/runtime/src/${f}.ts`));
  const args = ["build", ...parts, "--outdir", outdir, "--splitting", "--format", "esm"];
  const tried = [];
  for (const bun of ["bun", join(root, "e2e/node_modules/.bin/bun")]) {
    try {
      execFileSync(bun, args, { stdio: "pipe" });
      return;
    } catch (e) {
      tried.push(`${bun}: ${e.code ?? e.message}`);
    }
  }
  throw new Error("bun が実行できない（ランタイムをまとめるのに使う）\n" + tried.join("\n"));
}
