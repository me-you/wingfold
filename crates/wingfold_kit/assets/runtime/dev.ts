// `wingfold build --dev`: the debug panel (the logo button at the bottom right, Alt+Shift+D) and the
// DevTools extension for components built with `wingfold build`, whatever serves
// the page (Vite, a plain page, your own server).
//
// Each component module of such a build ends with
// `export default register("src/App.wf", App)`: the component runs as usual and
// tells the panel it was created (its file, props, $state and $derived).
// The Components and Updates tabs work as with `wingfold kit dev`; the Page tab
// appears with the SPA router (`@wingfold/runtime/spa`); the Server tab and hot
// updates come with Kit. Production builds (without --dev) contain none of this.

import { hot, type Component, type Derived, type Props, type Signal } from "./index.ts";
import type { WasmInstance } from "./engine.ts";
import { created, start } from "./devtools.ts";
import { onCreated } from "./hot.ts";

/** `@wingfold/vite` with `devtools: true`: the panel for components updated in place (hot.ts). */
export function attach(): void {
  start({ kit: false });
  onCreated(created);
}

export function register(file: string, impl: Component, names?: { state?: string[]; derived?: string[]; engine?: [string, boolean][] }): Component {
  start({ kit: false });
  return ((props: Props) => {
    const states: Signal<unknown>[] = [];
    const deriveds: Derived<unknown>[] = [];
    let engine: WasmInstance | null = null;
    const prevS = hot.state;
    const prevD = hot.derived;
    const prevE = hot.engine;
    hot.state = (s) => void states.push(s);
    hot.derived = (d) => void deriveds.push(d);
    // Its own engine instance is the first one made while its script runs.
    hot.engine = (e) => void (engine ??= e);
    const o = hot.owner();
    try {
      return impl(props);
    } finally {
      hot.state = prevS;
      hot.derived = prevD;
      hot.engine = prevE;
      created(file, impl, o, props, states, deriveds, names, engine);
    }
  }) as Component;
}
