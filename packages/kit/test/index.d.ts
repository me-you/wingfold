// Types for @wingfold/kit/test (index.js).

import type { Ctx } from "../src/core.ts";

export interface TestAppOptions {
  /** The app folder (default "app"). */
  app?: string;
  /** Where the test build goes (default: a folder in ".wf" for this process and app, removed at its end; ".wf/test" with `build: false`). */
  out?: string;
  /** The project folder (default the current one). */
  cwd?: string;
  /** false: use the build already in `out` (made with `wingfold kit build app --out .wf/test --no-hash`). */
  build?: boolean;
  /** Put into process.env before the app's modules load ($env.server.ts reads them). */
  env?: Record<string, string>;
}

export interface CtxInit {
  /** "/users/1?tab=a" (path and query). */
  url?: string;
  path?: string;
  method?: string;
  params?: Record<string, string>;
  headers?: HeadersInit;
  cookies?: Record<string, string>;
  /** An object is sent as JSON; FormData / URLSearchParams / string as they are. */
  body?: unknown;
  locals?: Record<string, unknown>;
}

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
  tick(ms?: number): Promise<void>;
  destroy(): void;
}

export interface TestApp {
  /** The build folder. */
  readonly out: string;
  /** A request to the app in this process: "/path" or a Request. Cookies are kept between calls. */
  fetch(input: string | Request, init?: RequestInit): Promise<Response>;
  get(path: string, init?: RequestInit): Promise<Response>;
  /** An object is sent as JSON. */
  post(path: string, data?: unknown, init?: RequestInit): Promise<Response>;
  put(path: string, data?: unknown, init?: RequestInit): Promise<Response>;
  patch(path: string, data?: unknown, init?: RequestInit): Promise<Response>;
  delete(path: string, init?: RequestInit): Promise<Response>;
  /** A page: its HTML without Wingfold's hydration markers, and its <title>. */
  page(path: string, init?: RequestInit): Promise<{ response: Response; status: number; html: string; title: string | undefined }>;
  /** A form post (for a page's actions): `form("/login?/signin", { user: "a" })`. */
  form(path: string, fields: Record<string, string> | FormData, init?: RequestInit): Promise<Response>;
  /** The cookies the app has set so far. */
  readonly cookies: Record<string, string>;
  clearCookies(): void;
  /** A ctx for calling `load`, an action or an endpoint directly. */
  ctx(init?: CtxInit): Ctx;
  /**
   * A command of app/commands, in this process: `run("cleanup", { days: 1 })`. The arguments are checked
   * as on the command line; gives what the command returns, and fails with what it throws.
   */
  run(name: string, args?: Record<string, unknown>, options?: { signal?: AbortSignal; scheduledAt?: Date }): Promise<unknown>;
  /** The built module of a source file: `module("app/routes/+page.ts")` → its `load`, `actions`, …. */
  module<M = Record<string, any>>(src: string): Promise<M>;
  /** Mount a component (`"app/lib/Counter.wf"`) in a DOM (jsdom, or the one the test set up). */
  render(src: string, props?: Record<string, unknown>, opts?: { target?: HTMLElement }): Promise<Rendered>;
}

/** Build the app (once per process) and test it without a server. */
export function testApp(options?: TestAppOptions): Promise<TestApp>;
