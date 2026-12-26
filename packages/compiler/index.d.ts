export interface CompileOptions {
  /** The file's path or name: names the component and shows in the source map. */
  filename?: string;
  /** Module the generated code imports the runtime from (default `@wingfold/runtime`, for `server` `@wingfold/runtime/server`). */
  runtime?: string;
  /** How the numeric part runs (default `auto`: chosen per component). */
  engine?: "auto" | "wasm" | "static-js" | "dynamic-js";
  /** Where a WebAssembly component gets its module: inside the JavaScript (default), `new URL("./Name.wasm", import.meta.url)`, or `import`. */
  wasm?: "embed" | "fetch" | "import";
  /** The component adds its own `<style>` (default). `false`: its CSS is in `css`. */
  injectCss?: boolean;
  /** `$derived.heavy` workers as a file (`heavy`, loaded as `./Name.heavy.js`) instead of inside the JavaScript. */
  workerFiles?: boolean;
  /** Return a source map (`map`). */
  sourceMap?: boolean;
  /** Leave imports as written (`./Card.wf`, not `./Card.js`): for bundlers that compile `.wf` files themselves. */
  keepImports?: boolean;
  /** Render to HTML on the server instead (components only). */
  server?: boolean;
}

export interface Diagnostic {
  severity: "error" | "warning";
  /** `WF…`: see the guide's list. */
  code: string;
  message: string;
  help: string | null;
  /** From 1. */
  line: number;
  /** From 0. */
  column: number;
  endLine: number;
  endColumn: number;
}

export interface CompileResult {
  /** The ES module, or null when there are errors. A component is its default export. */
  code: string | null;
  /** The source map as JSON (with `sourceMap`). */
  map: string | null;
  /** The component's scoped CSS (with `injectCss: false`). */
  css: string | null;
  /** The component's WebAssembly module (with `wasm: "fetch"` or `"import"`). */
  wasm: Uint8Array | null;
  /** The worker of its `$derived.heavy` values (with `workerFiles`). */
  heavy: string | null;
  /** Names of its `$state`s and `$derived`s, and the engine it runs on, as code, for `define` of `@wingfold/runtime/hot`. */
  names: string | null;
  diagnostics: Diagnostic[];
}

/** Compiles a component (`.wf`). */
export function compileComponent(source: string, options?: CompileOptions): CompileResult;
/** Compiles a module with runes (`.wf.ts`). */
export function compileModule(source: string, options?: CompileOptions): CompileResult;
/** The function name of a component file: `lib/todo-item.wf` → `todo_item`. */
export function componentName(file: string): string;
