// @wingfold/runtime/vue: a Vue component inside a Wingfold component (an "island").
//
//   import { vue } from "@wingfold/runtime/vue";
//   import { DatePicker } from "some-vue-library";
//   let { value } = $props();
//   let el = $state<HTMLElement | null>(null);
//   $effect(() => vue(el, DatePicker, { modelValue: value, "onUpdate:modelValue": (v) => (value = v) }));
//   …
//   <div bind:this={el}></div>
//
// The $effect runs again when what it reads changes: the same Vue app gets the
// new props (Vue updates on its next tick, keeping its state). Removing the Wingfold
// component unmounts it. Rendered in the browser only. Components from npm
// (built); .vue files of the app are converted with `wingfold convert` instead.

// @ts-ignore: types come from vue when it is installed
import { createApp, h, shallowReactive } from "vue";

interface App {
  mount(el: Element): unknown;
  unmount(): void;
}
interface Island {
  app: App;
  props: Record<string, unknown>;
  leaving: boolean;
}

const islands = new WeakMap<Element, Island>();

/** Mounts `component` with `props` in `el` (or gives it new props); returns what unmounts it. */
export function vue(el: Element | null | undefined, component: unknown, props: Record<string, unknown> = {}): () => void {
  if (!el) return () => {};
  let island = islands.get(el);
  if (!island) {
    const live = shallowReactive({ ...props }) as Record<string, unknown>;
    const app = createApp({ render: () => h(component, live) }) as App;
    app.mount(el);
    island = { app, props: live, leaving: false };
    islands.set(el, island);
  } else {
    for (const k of Object.keys(island.props)) if (!(k in props)) delete island.props[k];
    Object.assign(island.props, props);
  }
  island.leaving = false;
  const own = island;
  return () => {
    own.leaving = true;
    queueMicrotask(() => {
      if (own.leaving && islands.get(el) === own) {
        islands.delete(el);
        own.app.unmount();
      }
    });
  };
}
