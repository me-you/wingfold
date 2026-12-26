// The "Wingfold" panel of the browser's developer tools.
//
// It reads the inspected page's `window.__wf_devtools` (runtime/devtools.js,
// only in `wingfold kit dev` builds) through chrome.devtools.inspectedWindow.eval:
// `version()` every 300 ms, and `snapshot()` (JSON) when it went up. Writes go
// the same way (`setState`, `highlight`, `pick`, `flash`, …). Nothing is
// injected into the page.
//
// Elements panel: selecting an element there selects its component here;
// "Show in Elements" selects the component's first element there.

"use strict";

(() => {
  const dt = chrome.devtools;
  if (dt.panels.themeName === "dark") document.documentElement.classList.add("dark");

  /** Evaluates in the page; resolves to { r } or { err }. */
  const call = (expr) => new Promise((ok) => dt.inspectedWindow.eval(expr, (r, err) => ok(err ? { err } : { r })));
  const api = (fn, ...args) => call(`window.__wf_devtools && __wf_devtools.${fn}(${args.map((a) => JSON.stringify(a)).join(", ")})`);

  /** The page's snapshot (null: not a wingfold dev page). */
  let snap = null;
  let version = -1;
  let tab = "tree";
  let selected = null;
  let pageSelected = null;
  const errors = new Map();

  const opened = new Set();

  async function poll() {
    // The server tab: the page fetches the server's timeline while it is shown.
    if (tab === "server") await api("watchServer");
    const { r } = await call("window.__wf_devtools ? __wf_devtools.version() : -1");
    if (typeof r !== "number" || r < 0) {
      if (snap !== null || version !== -2) {
        snap = null;
        version = -2;
        render();
      }
      return;
    }
    if (r === version) return;
    const s = await api("snapshot");
    if (!s.r) return;
    snap = s.r;
    version = snap.version;
    // Picked on the page ("Pick on page"): follow it.
    if (snap.selected !== null && snap.selected !== pageSelected) selected = snap.selected;
    pageSelected = snap.selected;
    if (selected !== null && !snap.instances.some((i) => i.id === selected)) selected = null;
    render();
  }

  function refresh() {
    version = -1;
    return poll();
  }

  setInterval(poll, 300);
  void poll();
  dt.network?.onNavigated?.addListener(() => {
    selected = null;
    pageSelected = null;
    void refresh();
  });
  // The Elements panel's selection: its component.
  dt.panels.elements?.onSelectionChanged?.addListener(async () => {
    const { r } = await call("window.__wf_devtools ? (__wf_devtools.at($0) || {}).id : undefined");
    if (typeof r !== "number") return;
    selected = r;
    tab = "tree";
    render();
  });

  function el(tag, attrs = {}, ...kids) {
    const e = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
    e.append(...kids);
    return e;
  }

  function render() {
    // Typing into a state: wait (a render would take the field away).
    if (document.activeElement?.tagName === "INPUT") return;
    const head = el("div", { class: "head" });
    // Page needs a router, Server needs Kit: the page says which it has (older pages: all).
    const shown = snap?.tabs ?? ["tree", "updates", "page", "server"];
    if (!shown.includes(tab)) tab = "tree";
    const labels = { tree: "Components", updates: "Updates", page: "Page", server: "Server" };
    for (const [k, label] of shown.map((k) => [k, labels[k]])) {
      const b = el("button", { class: "tab", "aria-selected": String(tab === k) }, label);
      b.onclick = () => {
        tab = k;
        render();
        if (k === "server") void poll();
      };
      head.append(b);
    }
    head.append(el("span", { class: "sp" }));
    if (snap && tab === "tree") {
      const pick = el("button", { class: "tool", "aria-pressed": String(snap.picking), title: "Click an element on the page to pick its component (Esc to stop)" }, "Pick on page");
      pick.onclick = () => api("pick", !snap.picking).then(refresh);
      head.append(pick);
    }
    if (snap && tab === "updates") {
      const f = el("button", { class: "tool", "aria-pressed": String(snap.flash), title: "Flash updated components on the page" }, "Flash updates");
      f.onclick = () => api("flash", !snap.flash).then(refresh);
      const c = el("button", { class: "tool" }, "Clear");
      c.onclick = () => api("clearUpdates").then(refresh);
      head.append(f, c);
    }
    if (snap && tab === "server") {
      const c = el("button", { class: "tool" }, "Clear");
      c.onclick = () => api("clearServer").then(refresh);
      head.append(c);
    }
    const main = el("main");
    if (!snap) {
      main.append(el("div", { class: "empty" }, "This page has no Wingfold debugging information. Open a page of `wingfold kit dev`, or of components built with `wingfold build --dev` (production builds do not include it)."));
    } else if (tab === "tree") renderTree(main);
    else if (tab === "updates") renderUpdates(main);
    else if (tab === "server") renderServer(main);
    else renderPage(main);
    document.body.replaceChildren(head, main);
  }

  function renderTree(main) {
    const tree = el("div", { class: "tree" });
    const kids = new Map();
    for (const i of snap.instances) {
      const l = kids.get(i.parent) ?? [];
      l.push(i);
      kids.set(i.parent, l);
    }
    const add = (i, depth) => {
      const r = el("div", { class: "row", "aria-current": String(i.id === selected), style: `padding-left:${4 + depth * 14}px`, "data-id": String(i.id) }, el("span", { class: "name" }, `<${i.name}>`), " ", el("span", { class: "dim" }, i.file));
      // Pages built with an older Wingfold do not say.
      if (i.engine) r.append(" ", el("span", { class: "tag", title: i.engineWhy }, i.engine));
      if (i.engineNote) r.append(" ", el("span", { class: "n", title: i.engineNote }, "few items"));
      if (i.updates) r.append(" ", el("span", { class: "n", title: "Times updated" }, `×${i.updates}`));
      r.onclick = () => {
        selected = i.id;
        render();
      };
      r.onmouseenter = () => api("highlight", i.id);
      r.onmouseleave = () => api("highlight", null);
      tree.append(r);
      for (const c of kids.get(i.id) ?? []) add(c, depth + 1);
    };
    for (const i of kids.get(null) ?? []) add(i, 0);
    if (!snap.instances.length) tree.append(el("div", { class: "empty" }, "No components yet"));
    const detail = el("div", { class: "detail" });
    const cur = snap.instances.find((i) => i.id === selected);
    if (cur) renderDetail(detail, cur);
    else detail.append(el("div", { class: "empty" }, "Pick a component to see its props, $state and $derived. Selecting an element in the Elements panel picks its component here too."));
    main.append(tree, detail);
  }

  function renderDetail(d, i) {
    d.append(el("div", {}, el("span", { class: "name" }, `<${i.name}>`), " ", el("span", { class: "dim" }, i.file)));
    const acts = el("div", { class: "actions" });
    const inspect = el("button", { class: "tool" }, "Show in Elements");
    inspect.onclick = () => call(`inspect(__wf_devtools.element(${i.id}))`);
    acts.append(inspect);
    d.append(acts);
    if (i.engineWhy) d.append(el("h3", {}, "engine"), el("div", {}, i.engineWhy));
    if (i.engineNote) d.append(el("div", { class: "n" }, i.engineNote));
    if (i.props.length) {
      d.append(el("h3", {}, "props"));
      const kv = el("div", { class: "kv" });
      for (const [k, v] of i.props) kv.append(el("span", { class: "k" }, k), el("span", { class: "v" }, v));
      d.append(kv);
    }
    if (i.state.length) {
      d.append(el("h3", {}, "$state (enter JSON and press Enter to change)"));
      const kv = el("div", { class: "kv" });
      for (const [name, v] of i.state) {
        const inp = el("input", { class: "v", spellcheck: "false", "aria-label": name });
        inp.value = v;
        const key = `${i.id}:${name}`;
        const err = errors.get(key);
        if (err) {
          inp.classList.add("bad");
          inp.title = err;
        }
        inp.onkeydown = async (e) => {
          if (e.key === "Enter") {
            const { r } = await api("setState", i.id, name, inp.value);
            if (typeof r === "string") errors.set(key, r);
            else errors.delete(key);
            inp.blur();
            await refresh();
            render();
          } else if (e.key === "Escape") {
            inp.blur();
            render();
          }
        };
        inp.onblur = () => setTimeout(render);
        const cell = el("div", {}, inp);
        if (err) cell.append(el("div", { class: "err" }, err));
        kv.append(el("span", { class: "k" }, name), cell);
      }
      d.append(kv);
    }
    if (i.derived.length) {
      d.append(el("h3", {}, "$derived"));
      const kv = el("div", { class: "kv" });
      for (const [k, v] of i.derived) kv.append(el("span", { class: "k" }, k), el("span", { class: "v" }, v));
      d.append(kv);
    }
  }

  function renderUpdates(main) {
    const box = el("div", { class: "full" });
    if (!snap.updates.length) box.append(el("div", { class: "empty" }, "Changes of $state show up here"));
    for (const u of snap.updates.slice().reverse()) {
      const r = el("div", { class: "log" }, el("span", { class: "dim" }, time(u.t)), " ", el("span", { class: "name" }, `<${u.component ?? "(removed component)"}>`), " ", el("span", { class: "k" }, u.name), " = ", el("span", { class: "v" }, u.value));
      if (u.component) {
        r.style.cursor = "pointer";
        r.onclick = () => {
          selected = u.inst;
          tab = "tree";
          render();
        };
      }
      box.append(r);
    }
    main.append(box);
  }

  const howLabel = { load: "first load", navigate: "navigation", back: "back / forward", submit: "form submission", refresh: "reloaded after a server change" };

  function renderPage(main) {
    const box = el("div", { class: "full" });
    box.append(el("h3", {}, "Current page"));
    const kv = el("div", { class: "kv" });
    kv.append(el("span", { class: "k" }, "URL"), el("span", { class: "v" }, snap.url));
    for (const [k, v] of Object.entries(snap.page)) kv.append(el("span", { class: "k" }, k), el("span", { class: "v" }, v));
    box.append(kv, el("h3", {}, "Pages shown"));
    for (const v of snap.visits.slice().reverse()) {
      const u = new URL(v.url);
      box.append(el("div", { class: "log" }, el("span", { class: "dim" }, time(v.t)), " ", el("span", { class: "k" }, howLabel[v.how] ?? v.how), " ", u.pathname + u.search, " ", el("span", { class: "n" }, `${Math.round(v.ms)} ms`)));
    }
    main.append(box);
  }

  const kindLabel = { page: "page", data: "data", action: "action", api: "API" };

  function renderServer(main) {
    const box = el("div", { class: "full" });
    if (snap.serverError) box.append(el("div", { class: "empty" }, snap.serverError));
    if (!snap.server.length) box.append(el("div", { class: "empty" }, "When a page, data or API request comes in, the time it took on the server shows up here (hooks, middleware, load, actions, rendering, cache, streamed values)"));
    for (const r of snap.server.slice().reverse()) {
      const total = Math.max(r.done ?? r.ms, r.ms, ...r.spans.map((s) => s.end), 0.01);
      const row = el("div", { class: "log req", "data-id": String(r.id) }, el("span", { class: "dim" }, time(r.at)), " ", el("span", { class: "k" }, r.method), " ", r.path, " ", el("span", { class: "dim" }, kindLabel[r.kind] ?? r.kind), " ", el("span", { class: r.status >= 400 ? "bad" : "dim" }, String(r.status)), " ", el("span", { class: "n" }, `${r.ms} ms`));
      if (r.done !== null && r.done > r.ms) row.append(el("span", { class: "dim" }, ` (${r.done} ms to the last value)`));
      if (r.done === null) row.append(el("span", { class: "dim" }, " (still sending)"));
      if (r.cache) row.append(" ", el("span", { class: "tag" }, `cache: ${r.cache}`));
      row.style.cursor = "pointer";
      row.onclick = () => {
        if (opened.has(r.id)) opened.delete(r.id);
        else opened.add(r.id);
        render();
      };
      box.append(row);
      if (!opened.has(r.id)) continue;
      const fall = el("div", { class: "fall" });
      const spans = r.spans.slice().sort((a, b) => a.start - b.start || (a.key.startsWith("value-") && b.key.startsWith("value-") ? a.end - b.end : b.end - a.end));
      if (!spans.length) fall.append(el("div", { class: "dim" }, r.cache === "hit" || r.cache === "stale" ? "Served from the cache, so no app code ran" : "No stages recorded"));
      for (const sp of spans) {
        const bar = el("div", { class: "bar" + (sp.error ? " err" : "") });
        bar.style.left = `${(sp.start / total) * 100}%`;
        bar.style.width = `max(2px, ${((sp.end - sp.start) / total) * 100}%)`;
        fall.append(el("div", { class: "step" }, el("span", { class: "lbl" }, sp.label), el("span", { class: "track" }, bar), el("span", { class: "n" }, `${Math.round((sp.end - sp.start) * 100) / 100} ms`)));
      }
      box.append(fall);
    }
    main.append(box);
  }

  function time(t) {
    const d = new Date(t);
    return [d.getHours(), d.getMinutes(), d.getSeconds()].map((n) => String(n).padStart(2, "0")).join(":");
  }

  render();
})();
