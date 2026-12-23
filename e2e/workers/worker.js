// Built with `wingfold build --wasm --wasm-load import`: Ledger.js imports
// Ledger.wasm, which workerd hands over as a compiled WebAssembly.Module.
import "./dist/Ledger.js";
import { wasm_modules } from "../../packages/runtime/src/engine.ts";
import { run } from "./sequence.js";

export default {
  fetch() {
    const [m] = wasm_modules;
    return Response.json({ samples: run(m) });
  },
};
