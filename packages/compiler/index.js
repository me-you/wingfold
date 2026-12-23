// @wingfold/compiler: the `.wf` compiler for Node.js, Bun and Deno (WebAssembly,
// so one package for every platform). See README.md.
import { readFileSync } from "node:fs";

let module;
let x;

function instance() {
  if (x) return x;
  module ??= new WebAssembly.Module(readFileSync(new URL("./compiler.wasm", import.meta.url)));
  // A dependency declares imports for browsers that the compiler never calls.
  const imports = {};
  for (const i of WebAssembly.Module.imports(module)) {
    (imports[i.module] ??= {})[i.name] = () => {
      throw new Error(`@wingfold/compiler: ${i.name} is not available`);
    };
  }
  return (x = new WebAssembly.Instance(module, imports).exports);
}

const bytes = (ptr, len) => new Uint8Array(x.memory.buffer, ptr, len);
const text = (ptr, len) => new TextDecoder().decode(bytes(ptr, len));

function call(request) {
  instance();
  const input = new TextEncoder().encode(JSON.stringify(request));
  let out;
  try {
    const at = x.alloc(input.length);
    bytes(at, input.length).set(input);
    x.compile();
    out = JSON.parse(text(x.out_ptr(), x.out_len()));
  } catch (e) {
    const why = text(x.panic_ptr(), x.panic_len());
    x = undefined; // its memory may be in any state: the next call starts afresh
    throw new Error(`@wingfold/compiler: internal error in ${request.name}${why ? `: ${why}` : ""}`, { cause: e });
  }
  if (out.error) throw new TypeError(`@wingfold/compiler: ${out.error}`);
  const wasm = x.wasm_len() ? bytes(x.wasm_ptr(), x.wasm_len()).slice() : null;
  return { ...out, wasm };
}

/** The function name of a component file: `lib/todo-item.wf` → `todo_item`. */
export function componentName(file) {
  const base = file.split(/[\\/]/).pop().replace(/\.wf$/, "");
  return base.replace(/[^\p{L}\p{N}_$]/gu, "_").replace(/^(?=\p{N}|$)/u, "_");
}

/** Compiles a component (`.wf`). */
export function compileComponent(source, { filename = "Component.wf", ...options } = {}) {
  return call({ source, name: componentName(filename), ...options });
}

/** Compiles a module with runes (`.wf.ts`). */
export function compileModule(source, { filename = "module.wf.ts", ...options } = {}) {
  return call({ source, name: filename.split(/[\\/]/).pop(), module: true, ...options });
}
