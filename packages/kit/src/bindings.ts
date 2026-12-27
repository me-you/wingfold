// `cloudflare:workers` for `wingfold kit run`: the module exists only inside a Worker, so the build for a
// command imports this one instead. Its `env` has the bindings of the Wrangler configuration (KV, D1, R2, …)
// with the data `wrangler dev` keeps in .wrangler/state. They come from the project's own Wrangler, which
// starts (in a second or two) only for a command that imports the module: Wingfold does not depend on it.

import { existsSync } from "node:fs";
import process from "node:process";
import { fileURLToPath } from "node:url";

interface Wrangler {
  getPlatformProxy(o: { configPath: string; environment?: string; persist: { path: string } }): Promise<{ env: Record<string, unknown>; dispose(): Promise<void> }>;
}

// This file: <project>/.wf/run-<pid>/server/_wf/kit/bindings.js
const project = new URL("../../../../../", import.meta.url);
const configPath = ["wrangler.jsonc", "wrangler.json", "wrangler.toml"].map((f) => fileURLToPath(new URL(f, project))).find(existsSync);
if (!configPath) throw new Error(`cloudflare:workers: there is no Wrangler configuration (wrangler.jsonc, .json or .toml) in ${fileURLToPath(project)}`);

const name = "wrangler"; // (not for the type checker, nor for tools that follow imports)
const wrangler = (await import(name).catch((e: { code?: string; message?: string }) => {
  if (e.code !== "ERR_MODULE_NOT_FOUND" || !/['"]wrangler['"]/.test(e.message ?? "")) throw e;
  throw new Error("cloudflare:workers: outside a Worker, its bindings come from Wrangler: npm install -D wrangler");
})) as Wrangler;
// (Its default is the current folder's .wrangler, which need not be the project's.)
const persist = { path: fileURLToPath(new URL(".wrangler/state/v3", project)) };
// No `Request.cf`: a command has no request, and Wrangler would download one and keep it in the current folder.
process.env.CLOUDFLARE_CF_FETCH_ENABLED ??= "false";
const proxy = await wrangler.getPlatformProxy({ configPath, environment: process.env.CLOUDFLARE_ENV, persist });
/** run.ts calls it before the process ends. */
(globalThis as { __wf_end?: () => Promise<void> }).__wf_end = () => proxy.dispose();

export const env = proxy.env;

// The rest of the module, for code that is imported along with a command but serves the Worker.
export const waitUntil = (_: Promise<unknown>): void => {};
export class WorkerEntrypoint {}
export class WorkflowEntrypoint {}
export class DurableObject {}
export class RpcTarget {}
