// `wingfold kit dev`: hot updates. Only dev builds load this file.
//
// Each component module of a dev build ends with
// `export default register(import.meta.url, Component)`: what the app gets is
// a stand-in that runs the newest code of that file (hot.ts). When a file
// changes, the dev server says which modules did; they are imported again and
// every place the component is mounted is mounted again with the new code.
//
// CSS files are swapped in place; a change to the server (a `load`, an
// endpoint) fetches the page's data again; anything else (a plain .ts module,
// a new route) reloads the page.

import type { Component } from "./index.ts";
import { define, has, onCreated, run, update, type Names } from "./hot.ts";
import { refresh } from "./router.ts";
import { created, start as startDevtools } from "./devtools.ts";

onCreated(created);

const idOf = (url: string) => new URL(url, location.href).pathname;
const stands = new Map<string, Component>();

/** The stand-in for a component module (the first time) or its new code (after an edit). */
export function register(url: string, impl: Component, names?: Names): Component {
  const id = idOf(url);
  define(id, impl, names);
  let c = stands.get(id);
  if (!c) stands.set(id, (c = (props) => run(id, props)));
  return c;
}

interface Message {
  /** Component modules that changed. */
  modules?: string[];
  css?: string[];
  /** The server changed: fetch the page's data again. */
  data?: boolean;
  /** Something that can't be swapped changed. */
  reload?: boolean;
  /** The build failed: what it said (null: fixed). */
  error?: string | null;
}

let box: HTMLElement | null = null;

/** The build's errors over the page, until the next good build. */
function overlay(text: string | null): void {
  box?.remove();
  box = null;
  if (text === null) return;
  box = document.createElement("div");
  box.setAttribute("data-wf-dev-error", "");
  box.style.cssText = "position:fixed;inset:0;z-index:2147483647;background:rgba(20,20,24,.92);color:#fdd;font:13px/1.5 ui-monospace,monospace;padding:24px;overflow:auto;white-space:pre-wrap";
  box.textContent = "wingfold kit dev: the build failed (this goes away once you fix it)\n\n" + text;
  document.body.append(box);
}

/** Listens to the dev server's event stream. */
export function connect(url: string): void {
  startDevtools();
  const es = new EventSource(url);
  let queue = Promise.resolve();
  es.onmessage = (ev) => {
    const m = JSON.parse(ev.data) as Message;
    queue = queue.then(() => apply(m)).catch(() => location.reload());
  };
}

async function apply(m: Message): Promise<void> {
  if (m.error !== undefined) {
    overlay(m.error);
    if (m.error !== null) return;
  }
  if (m.reload) {
    location.reload();
    return;
  }
  const t = Date.now();
  for (const c of m.css ?? []) {
    for (const l of document.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')) {
      if (idOf(l.href) === c) l.href = c + "?t=" + t;
    }
  }
  // Only modules this page has loaded: the others are fetched fresh when first needed.
  const ids = (m.modules ?? []).filter((u) => has(u));
  for (const u of ids) await import(u + "?t=" + t);
  update(ids);
  if (m.data) await refresh();
}
