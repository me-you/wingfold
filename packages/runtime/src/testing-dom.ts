// The page and the handle of a rendered component in tests: shared by testing.ts and
// @wingfold/kit/test. No runtime in here: Kit's tests render with the one of the app's build.

/** Set by `wingfold test`: what to do after the test file that runs now. */
const cleanups = (): (() => void)[] | undefined => (globalThis as any).__wf_test?.cleanups;

/** Classes of the page that tests and components use by name, as far as Node.js has none of its own. */
const CLASSES = /^(HTML|SVG|DOM|CSS)\w*|\w*(Event|Observer|Node|List)$|^(Node|Element|Text|Comment|Document|DocumentFragment|ShadowRoot|Attr|Range|Selection|FormData|File|Image|XMLSerializer)$/;
const FUNCTIONS = ["getComputedStyle", "getSelection", "matchMedia", "requestAnimationFrame", "cancelAnimationFrame", "customElements", "location", "history"];

/** A page: the one already there (jsdom or happy-dom set up by the test runner), or jsdom from the project. */
export async function ensureDom(cwd?: string): Promise<void> {
  const g = globalThis as any;
  if (g.document) return;
  let JSDOM: any;
  try {
    // (Not named as literals: a type check without Node's types, and bundlers, leave them alone.)
    const { createRequire } = await import("node:module" as string);
    const { pathToFileURL } = await import("node:url" as string);
    const from = createRequire(pathToFileURL(`${cwd ?? g.process.cwd()}/package.json`));
    ({ JSDOM } = await import(pathToFileURL(from.resolve("jsdom")).href));
  } catch (e) {
    if ((e as any)?.code !== "MODULE_NOT_FOUND") throw e;
    throw new Error("render() needs a browser DOM: npm i -D jsdom (or set up globalThis.document with happy-dom or similar before the tests)");
  }
  const w = new JSDOM("<!doctype html><html><head></head><body></body></html>", { url: "http://localhost/", pretendToBeVisual: true }).window;
  const set = ["window", "document"];
  g.window = w;
  g.document = w.document;
  for (const k of [...Object.getOwnPropertyNames(w).filter((k) => CLASSES.test(k)), ...FUNCTIONS]) {
    if (k in g || !(k in w)) continue;
    g[k] = typeof w[k] === "function" && /^[a-z]/.test(k) ? w[k].bind(w) : w[k];
    set.push(k);
  }
  // The page's own, also where Node.js has these names (25 and later: `localStorage` is undefined
  // without a file for it, and `sessionStorage` is the process's).
  const nodes = ["localStorage", "sessionStorage"].map((k) => {
    const had = Object.getOwnPropertyDescriptor(g, k);
    Object.defineProperty(g, k, { configurable: true, enumerable: true, writable: true, value: w[k] });
    return () => (had ? Object.defineProperty(g, k, had) : delete g[k]);
  });
  // The next test file gets a page of its own.
  cleanups()?.push(() => {
    for (const k of set) delete g[k];
    for (const back of nodes) back();
    w.close();
  });
}

/** A component in the page of a test. */
export interface Rendered {
  container: HTMLElement;
  /** The HTML inside, without Wingfold's marker comments. */
  readonly html: string;
  readonly text: string;
  find<E extends Element = HTMLElement>(selector: string): E | null;
  findAll<E extends Element = HTMLElement>(selector: string): E[];
  /** Click, then let the updates run. */
  click(target: string | Element): Promise<void>;
  /** Set an input's value and send input + change. */
  type(target: string | Element, value: string): Promise<void>;
  fire(target: string | Element, event: string | Event): Promise<void>;
  /** Lets effects, `{#await}` and pending fetches run. */
  tick(ms?: number): Promise<void>;
  destroy(): void;
}

function withoutComments(node: Node): void {
  for (const n of [...node.childNodes]) {
    if (n.nodeType === 8) n.remove();
    else withoutComments(n);
  }
}

/**
 * Mounts with `mount` in `target` (default: a new element in the body) and gives the handle.
 * `within` runs what the test causes (Kit keeps which app a component's `fetch` goes to).
 */
export async function show(
  mount: (container: HTMLElement) => { destroy(): void },
  target?: HTMLElement,
  within: <T>(fn: () => T) => T = (fn) => fn(),
): Promise<Rendered> {
  const container = target ?? document.body.appendChild(document.createElement("div"));
  const mounted = within(() => mount(container));
  const w = document.defaultView!;
  const el = (s: string | Element): Element => {
    const e = typeof s === "string" ? container.querySelector(s) : s;
    if (!e) throw new Error(`${s} not found: ${container.innerHTML}`);
    return e;
  };
  const tick = (ms = 0) => new Promise<void>((r) => setTimeout(r, ms));
  const send = (e: Element, event: Event) => within(() => e.dispatchEvent(event));
  let live = true;
  const destroy = () => {
    if (!live) return;
    live = false;
    within(() => mounted.destroy());
    if (!target) container.remove();
  };
  cleanups()?.push(destroy);
  await tick();
  return {
    container,
    get html() {
      // (A copy in a document of its own: nothing in it runs or loads.)
      const copy = document.implementation.createHTMLDocument("").importNode(container, true);
      withoutComments(copy);
      return copy.innerHTML;
    },
    get text() {
      return container.textContent ?? "";
    },
    find: (s) => container.querySelector(s),
    findAll: (s) => [...container.querySelectorAll(s)] as any[],
    async click(s) {
      send(el(s), new w.MouseEvent("click", { bubbles: true, cancelable: true }));
      await tick();
    },
    async type(s, value) {
      const e = el(s) as HTMLInputElement;
      e.value = value;
      send(e, new w.Event("input", { bubbles: true }));
      send(e, new w.Event("change", { bubbles: true }));
      await tick();
    },
    async fire(s, event) {
      send(el(s), typeof event === "string" ? new w.Event(event, { bubbles: true }) : event);
      await tick();
    },
    tick,
    destroy,
  };
}
