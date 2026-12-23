// The /page/:id HTML written by hand (template literals): what Elysia, Hono
// and the bare servers send. Same shell, markup, escaping and embedded data
// as Wingfold's server-rendered page.
import { pageData } from "./app/data.ts";

const esc = (s) => String(s).replace(/[&<>]/g, (c) => (c === "&" ? "&amp;" : c === "<" ? "&lt;" : "&gt;"));

export function page(id) {
  const data = pageData(id);
  let list = "";
  for (const item of data.items) list += `<li class="item"><span>${esc(item.name)}</span> <b>${item.price}</b></li>`;
  const json = JSON.stringify({ data, params: { id } }).replace(/</g, "\\u003c");
  return (
    `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>wf</title></head><body><div id="wf-app">` +
    `<h1>Page ${esc(data.id)}</h1><ul>${list}</ul>` +
    `<script type="application/json" id="wf-data">${json}</script></div>` +
    `<script type="module">import { mount } from "/_wf/runtime/index.js"; import Page from "/_wf/app/routes/page/[id]/+page.js"; const t = document.getElementById("wf-app"); const d = document.getElementById("wf-data"); t.textContent = ""; mount(Page, t, d ? JSON.parse(d.textContent) : {});</script></body></html>`
  );
}
