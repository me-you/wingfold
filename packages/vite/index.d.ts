import type { Plugin } from "vite";

export interface Options {
  /**
   * Show Wingfold's debug panel in dev (the button at the bottom right,
   * Alt+Shift+D; the DevTools extension works with it too). Default: false.
   */
  devtools?: boolean;
}

/** Wingfold for Vite: compiles `.wf` components and `.wf.ts` modules. */
export default function wingfold(options?: Options): Plugin[];
