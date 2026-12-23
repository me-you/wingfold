// Run by `wingfold kit build` (with Node, or Bun) when a route has
// `export const prerender = true`: renders those pages once and writes them
// into dist/client, where every adapter (and a static host) serves them.
//
//   /          → client/index.html, client/__data.json
//   /about     → client/about.html, client/about/__data.json
//   /users/:id → one pair per `entries()` item (`[{ id: "1" }, …]`)
//   with "i18n" in app/wf.json, every other locale too: /ja → client/ja.html, /ja/about → client/ja/about.html
//
// Prints one line per page: `<path>\t<bytes of HTML>`.

import { mkdir, writeFile } from "node:fs/promises";
import { type App, dataFile, pageFile, prepare, prerender } from "./core.ts";

declare const process: { argv: string[]; exitCode: number };

const { default: app } = (await import(new URL("../../app.js", import.meta.url).href)) as { default: App };
const out = new URL("../../../client/", import.meta.url);
prepare(app);

/** The path in each locale: the default's has no prefix (`/about`, `/ja/about`). */
function localized(path: string): string[] {
  const i18n = app.i18n;
  if (!i18n) return [path];
  return [path, ...i18n.locales.filter((l) => l !== i18n.default).map((l) => `/${l}${path === "/" ? "" : path}`)];
}

/** `/users/:id` with `{ id: "1" }` → `/users/1`. */
function fill(path: string, params: Record<string, string>): string {
  return path.replace(/:(\w+)/g, (_, k: string) => {
    const v = params[k];
    if (v === undefined || v === "") throw new Error(`${path}: an item of entries() lacks ${k}`);
    return encodeURIComponent(v);
  });
}

async function write(rel: string, text: string): Promise<void> {
  const url = new URL(rel, out);
  await mkdir(new URL(".", url), { recursive: true });
  await writeFile(url, text);
}

let failed = false;
for (const route of app.routes) {
  if (!route.prerender) continue;
  try {
    if (route.actions) throw new Error(`${route.path}: a page with form actions cannot be prerendered`);
    let list: Record<string, string>[] = [{}];
    if (route.path.includes(":")) {
      if (!route.entries) throw new Error(`${route.path}: to prerender a page with parameters, list their values in entries()`);
      list = await route.entries();
    }
    for (const params of list) {
      for (const path of localized(fill(route.path, params))) {
        const m = app.match(path);
        const { html, data } = await prerender(app, route, path, m ? m[1] : params);
        await write(pageFile(path), html);
        await write(dataFile(path), data);
        console.log(`${path}\t${html.length}`);
      }
    }
  } catch (e) {
    console.error(e instanceof Error ? e.message : String(e));
    failed = true;
  }
}
if (failed) process.exitCode = 1;
