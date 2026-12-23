// @wingfold/runtime/react: a React component inside a Wingfold component (an "island").
//
//   import { react } from "@wingfold/runtime/react";
//   import Chart from "./Chart.tsx";            // or a component from npm
//   let { points } = $props();
//   let el = $state<HTMLElement | null>(null);
//   $effect(() => react(el, Chart, { points, onPick: (p) => (picked = p) }));
//   …
//   <div bind:this={el}></div>
//
// The $effect runs again when what it reads changes (here `points`): the same
// React root renders the new props (React keeps its state). Removing the Wingfold
// component unmounts it. Rendered in the browser only (the server sends the
// empty element). The page loads React (about 60 KB compressed).

// @ts-ignore: types come from @types/react when it is installed
import { createElement } from "react";
// @ts-ignore
import { flushSync } from "react-dom";
// @ts-ignore
import { createRoot } from "react-dom/client";

interface Root {
  render(node: unknown): void;
  unmount(): void;
}
interface Island {
  root: Root;
  leaving: boolean;
}

const islands = new WeakMap<Element, Island>();

/** Renders `component` with `props` into `el`; returns what unmounts it (for $effect). */
export function react<P extends object>(el: Element | null | undefined, component: unknown, props?: P): () => void {
  if (!el) return () => {};
  let island = islands.get(el);
  if (!island) {
    island = { root: createRoot(el) as Root, leaving: false };
    islands.set(el, island);
  }
  island.leaving = false;
  const node = createElement(component, props ?? {});
  const root = island.root;
  // Synchronously: the element holds the result when the effect returns.
  flushSync(() => root.render(node));
  const own = island;
  // $effect calls this before running again (then the root is kept) and when the
  // component goes away (then it is unmounted once the current update is over).
  return () => {
    own.leaving = true;
    queueMicrotask(() => {
      if (own.leaving && islands.get(el) === own) {
        islands.delete(el);
        own.root.unmount();
      }
    });
  };
}
