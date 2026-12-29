// @wingfold/vite: `.wf` components and `.wf.ts` modules in Vite.
//
//   // vite.config.js
//   import wingfold from "@wingfold/vite";
//   export default { plugins: [wingfold()] };
//
// Files are compiled before other plugins (`enforce: "pre"`), so plugins after
// it see JavaScript: a component is `export default function Name($$props)`.
// A component's CSS becomes a module of its own (`Card.wf?wingfold&lang.css`),
// which Vite handles like any CSS file.
import { existsSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { compileComponent, compileModule, componentName } from "@wingfold/compiler";

const RUNTIME = "@wingfold/runtime";
const STYLE = "?wingfold&lang.css";
/** The worker of a file's `$derived.heavy` values: `Card.wf.heavy.js`, next to it. */
const HEAVY = ".heavy.js";
const HEAVY_FILE = /\.wf(\.ts)?\.heavy\.js(\?(?!(.*&)?worker(&|$)).*)?$/;
/** The runtime's own files, installed or in Wingfold's repository. */
const OWN = /[\\/](@wingfold|packages)[\\/]runtime[\\/](dist|src)[\\/][\w-]+\.[jt]s$/;

/**
 * The runtime without its calls of the hooks only development tools set (`hot.write?.(s);`, a line
 * each), as Kit's production build has it.
 */
const withoutDevHooks = (code) =>
  code
    .replace(/^[ \t]*(if \(o\) )?hot\.\w+\?\.\(.*\);[ \t]*$/gm, "")
    .replace(/^[ \t]*if \(hot\.\w+\) .*;[ \t]*$/gm, "")
    .replace(/^([ \t]*const live = )hot\.live\?\.\(\);/m, "$1undefined;");

/** `Card.wf`, `todos.wf.ts` (Vite adds `?t=…` and the like in dev). */
const SOURCE = /\.wf(\.ts)?(\?(t|v|import)\b.*)?$/;

const clean = (id) => id.replace(/\?.*$/, "");
const slashes = (p) => p.replace(/\\/g, "/");

/**
 * @param {import("./index.d.ts").Options} [options]
 * @returns {import("vite").Plugin[]}
 */
export default function wingfold(options = {}) {
  let root = process.cwd();
  let build = false;
  let maps = true;
  let hmr = false;

  const compile = (source, file, server) =>
    file.endsWith(".ts")
      ? compileModule(source, { filename: file, sourceMap: maps, keepImports: true, workerFiles: true })
      : compileComponent(source, {
          filename: file,
          sourceMap: maps,
          keepImports: true,
          workerFiles: true,
          injectCss: false,
          server,
          // Built: a file of its own, fetched while the page loads. In dev, inside the module.
          wasm: build ? "fetch" : "embed",
        });

  /** A compiler message as Vite shows it (the overlay, the terminal). */
  const problem = (d, file, source) => ({
    message: `${d.message} (${d.code})${d.help ? `\n  ${d.help}` : ""}`,
    id: file,
    loc: { file, line: d.line, column: d.column },
    frame: frame(source, d),
    plugin: "wingfold",
  });

  /** The full path of a file this plugin made up from `file`: the browser asks for it as Vite's URL (`/src/…`, `/@fs/…`). */
  const located = (id, file) => {
    if (id.startsWith("/@fs/")) return id.slice(process.platform === "win32" ? 5 : 4);
    return !existsSync(file) && id.startsWith("/") ? slashes(join(root, id)) : id;
  };

  const heavy = {
    name: "wingfold:heavy",
    resolveId: (id) => (/\.wf(\.ts)?\.heavy\.js(\?|$)/.test(id) ? located(id, clean(id).slice(0, -HEAVY.length)) : null),
    load(id) {
      if (!HEAVY_FILE.test(id)) return null;
      const file = clean(id).slice(0, -HEAVY.length);
      this.addWatchFile(file);
      return { code: compile(readFileSync(file, "utf8"), file, false).heavy ?? "", map: null, moduleType: "js" };
    },
  };

  const main = {
    name: "wingfold",
    enforce: "pre",

    config(user) {
      const plugins = user.worker?.plugins;
      return {
        // Workers are built on their own: they need the part that writes them.
        worker: { format: "es", plugins: () => [...(plugins?.() ?? []), heavy] },
        // One copy of the runtime (its state is the app's), served as it is: a pre-bundled copy would be a second one.
        resolve: { dedupe: [RUNTIME] },
        optimizeDeps: {
          exclude: [RUNTIME, `${RUNTIME}/spa`, `${RUNTIME}/spa/testing`, `${RUNTIME}/testing`, `${RUNTIME}/hot`, `${RUNTIME}/dev`, `${RUNTIME}/engine`, `${RUNTIME}/engine-worker`, `${RUNTIME}/heavy`],
          // Vite's search for the app's npm packages also reads components.
          extensions: [".wf"],
          rolldownOptions: {
            plugins: [
              {
                name: "wingfold:scan",
                load: {
                  filter: { id: /\.wf(\.ts)?$/ },
                  handler(id) {
                    const code = compile(readFileSync(id, "utf8"), id, false).code ?? "";
                    return { code: code.replace(/^import .*\?.*$/gm, ""), moduleType: "js" };
                  },
                },
              },
            ],
          },
        },
      };
    },

    configResolved(config) {
      root = config.root;
      build = config.command === "build";
      maps = !build || !!config.build.sourcemap;
      hmr = !build && config.server?.hmr !== false && !config.isPreview;
    },

    resolveId(id) {
      return id.endsWith(STYLE) ? located(id, clean(id)) : null;
    },

    load(id) {
      if (!id.endsWith(STYLE)) return null;
      const file = clean(id);
      return { code: compile(readFileSync(file, "utf8"), file, false).css ?? "", map: null };
    },

    transform(source, id, opts) {
      if (build && !options.devtools && OWN.test(clean(id)) && /\bhot\./.test(source)) return { code: withoutDevHooks(source), map: null };
      if (!SOURCE.test(id)) return null;
      const file = clean(id);
      const server = !!opts?.ssr;
      const out = compile(source, file, server);
      for (const d of out.diagnostics) if (d.severity === "warning" && !/^WF20/.test(d.code)) this.warn(problem(d, file, source));
      if (out.code === null) return this.error(problem(out.diagnostics.find((d) => d.severity === "error"), file, source));
      // Lines are only added after the code, so the map stays right.
      let code = out.code;
      if (out.wasm) {
        const name = componentName(file);
        const ref = this.emitFile({ type: "asset", name: `${name}.wasm`, source: out.wasm });
        code = code.replace(`new URL("./${name}.wasm", import.meta.url)`, `new URL(import.meta.ROLLUP_FILE_URL_${ref}, import.meta.url)`);
      }
      if (out.heavy) {
        code = code.replace(/new URL\("\.\/[^"]*\.heavy\.js", import\.meta\.url\)\.href/, "__wf_heavy");
        code += `\nimport __wf_heavy from ${JSON.stringify(`${slashes(file)}${HEAVY}?worker&url`)};\n`;
      }
      if (out.css) code += `\nimport ${JSON.stringify(slashes(file) + STYLE)};\n`;
      if (hmr && !server && !file.endsWith(".ts")) code = hot(code, slashes(relative(root, file)), out.names, options.devtools);
      return { code, map: out.map ? JSON.parse(out.map) : null, moduleType: "js" };
    },
  };

  return [main, heavy];
}

/**
 * Hot updates: the component stays `export default function Name($$props)` and
 * runs the newest code of its file (`@wingfold/runtime/hot`), so whatever
 * already holds it, wrapped by another plugin or not, does too.
 */
function hot(code, id, names, devtools) {
  const m = /^export default function ([\w$\p{L}\p{N}]+)\(\$\$props\)/mu.exec(code);
  if (!m) return code; // `<script ssr="client">`: Vite reloads the page
  const key = JSON.stringify(id);
  return (
    code.replace(m[0], "function __wf_impl($$$$props)") +
    `\nimport { define as __wf_define, run as __wf_run, update as __wf_update } from "${RUNTIME}/hot";\n` +
    (devtools ? `import { attach as __wf_attach } from "${RUNTIME}/dev";\n__wf_attach();\n` : "") +
    `__wf_define(${key}, __wf_impl, ${names});\n` +
    `export default function ${m[1]}($$props) {\n\treturn __wf_run(${key}, $$props);\n}\n` +
    `if (import.meta.hot) import.meta.hot.accept(() => __wf_update([${key}]));\n`
  );
}

/** The lines around a message, pointing at it. */
function frame(source, d) {
  const lines = source.split("\n");
  const out = [];
  for (let n = Math.max(1, d.line - 2); n <= Math.min(lines.length, d.line + 2); n++) {
    out.push(`${String(n).padStart(4)} | ${lines[n - 1]}`);
    if (n === d.line) out.push(`     | ${" ".repeat(d.column)}${"^".repeat(d.endLine === d.line ? Math.max(1, d.endColumn - d.column) : 1)}`);
  }
  return out.join("\n");
}
