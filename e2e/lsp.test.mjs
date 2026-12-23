// The language server, driven over LSP like an editor would: diagnostics
// (Wingfold's and TypeScript's) on the right .wf positions, hover, completion in
// template expressions, and go to definition into other .wf and .ts files.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const root = resolve(import.meta.dirname, "..");
const fixtures = join(import.meta.dirname, "types-fixtures");
const kitApp = join(root, "examples/kit-app");
const lspFx = join(import.meta.dirname, "lsp-fixtures");
const uri = (p) => pathToFileURL(p).href;

function client(workspace) {
  const server = process.env.WF_LSP_SERVER ?? join(root, "packages/lsp/src/server.ts");
  const p = spawn(process.execPath, [server], {
    env: { ...process.env, WF_BIN: process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold") },
    stdio: ["pipe", "pipe", "inherit"],
  });
  let buf = Buffer.alloc(0);
  let seq = 0;
  const waiting = new Map();
  const listeners = [];
  p.stdout.on("data", (c) => {
    buf = Buffer.concat([buf, c]);
    for (;;) {
      const h = buf.indexOf("\r\n\r\n");
      if (h < 0) return;
      const len = Number(/Content-Length: (\d+)/.exec(buf.subarray(0, h).toString())[1]);
      if (buf.length < h + 4 + len) return;
      const msg = JSON.parse(buf.subarray(h + 4, h + 4 + len).toString());
      buf = buf.subarray(h + 4 + len);
      if (msg.id !== undefined && waiting.has(msg.id)) {
        waiting.get(msg.id)(msg);
        waiting.delete(msg.id);
      } else for (const l of [...listeners]) l(msg);
    }
  });
  const write = (m) => {
    const s = JSON.stringify({ jsonrpc: "2.0", ...m });
    p.stdin.write(`Content-Length: ${Buffer.byteLength(s)}\r\n\r\n${s}`);
  };
  const c = {
    request: (method, params) =>
      new Promise((ok) => {
        const id = ++seq;
        waiting.set(id, (m) => ok(m.result));
        write({ id, method, params });
      }),
    notify: (method, params) => write({ method, params }),
    /** The next diagnostics published for a file. */
    diagnostics: (file) =>
      new Promise((ok) => {
        const l = (m) => {
          if (m.method === "textDocument/publishDiagnostics" && m.params.uri === uri(file)) {
            listeners.splice(listeners.indexOf(l), 1);
            ok(m.params.diagnostics);
          }
        };
        listeners.push(l);
      }),
    open(file, text = readFileSync(file, "utf8")) {
      const d = c.diagnostics(file);
      c.notify("textDocument/didOpen", { textDocument: { uri: uri(file), languageId: "wf", version: 1, text } });
      return d;
    },
    change(file, text, version) {
      const d = c.diagnostics(file);
      c.notify("textDocument/didChange", { textDocument: { uri: uri(file), version }, contentChanges: [{ text }] });
      return d;
    },
    at: (file, position) => ({ textDocument: { uri: uri(file) }, position }),
    close: () => p.kill(),
    ready: null,
  };
  c.ready = c.request("initialize", { processId: null, rootUri: uri(workspace), capabilities: {} }).then((r) => {
    c.notify("initialized", {});
    return r;
  });
  return c;
}

let fx;
let kit;
let ws;
before(async () => {
  fx = client(fixtures);
  kit = client(kitApp);
  ws = client(lspFx);
  await Promise.all([fx.ready, kit.ready, ws.ready]);
});
after(() => {
  fx.close();
  kit.close();
  ws.close();
});

test("capabilities", async () => {
  const caps = (await fx.ready).capabilities;
  assert.equal(caps.hoverProvider, true);
  assert.equal(caps.definitionProvider, true);
  assert.ok(caps.completionProvider.triggerCharacters.includes("."));
  assert.equal(caps.referencesProvider, true);
  assert.deepEqual(caps.renameProvider, { prepareProvider: true });
});

test("diagnostics: TypeScript's and Wingfold's, on the .wf positions", async () => {
  const diags = await fx.open(join(fixtures, "Bad.wf"));
  const got = diags.map((d) => `${d.source} ${d.code} ${d.range.start.line + 1}:${d.range.start.character + 1}`).sort();
  for (const want of ["ts TS2588 9:20", "ts TS2304 10:5", "ts TS2322 11:7", "ts TS2345 12:1", "ts TS2339 13:29", "ts TS2339 14:30", "wf WF102 9:8", "wf WF301 13:1"]) {
    assert.ok(got.includes(want), `${want} in ${JSON.stringify(got)}`);
  }
  const nmae = diags.find((d) => d.code === "TS2304");
  assert.deepEqual(nmae.range, { start: { line: 9, character: 4 }, end: { line: 9, character: 8 } }, "the whole name is underlined");
  assert.match(nmae.message, /Cannot find name 'nmae'/);
});

test("diagnostics follow unsaved edits", async () => {
  const file = join(fixtures, "Card.wf");
  assert.deepEqual(await fx.open(file), []);
  const broken = readFileSync(file, "utf8").replace("{title}", "{title * 2}");
  const diags = await fx.change(file, broken, 2);
  assert.ok(diags.some((d) => d.code === "TS2362"), JSON.stringify(diags));
  assert.deepEqual(await fx.change(file, readFileSync(file, "utf8"), 3), []);
});

test("hover: the type of what is under the cursor, in the template and the script", async () => {
  const file = join(fixtures, "Bad.wf");
  // line 8: <button onclick={(e) => e.clientX + count}>{count.toFixed(1)} {name}</button>
  const onCount = await fx.request("textDocument/hover", fx.at(file, { line: 7, character: 44 }));
  assert.match(onCount.contents.value, /let count: (number|i32)/);
  assert.deepEqual(onCount.range, { start: { line: 7, character: 44 }, end: { line: 7, character: 49 } });
  const onEvent = await fx.request("textDocument/hover", fx.at(file, { line: 7, character: 18 }));
  assert.match(onEvent.contents.value, /e: (Pointer|Mouse)Event/, "event parameters are typed from the DOM (click is a PointerEvent in TS 5.9)");
  const outside = await fx.request("textDocument/hover", fx.at(file, { line: 7, character: 2 }));
  assert.equal(outside, null, "plain markup has no hover");
});

test("completion inside a template expression, while typing", async () => {
  const file = join(fixtures, "Card.wf");
  const text = readFileSync(file, "utf8").replace("{title}", "{title.}");
  await fx.change(file, text, 4);
  const line = text.split("\n").findIndex((l) => l.includes("{title.}"));
  const character = text.split("\n")[line].indexOf("{title.}") + "{title.".length;
  const list = await fx.request("textDocument/completion", fx.at(file, { line, character }));
  const labels = list.items.map((i) => i.label);
  assert.ok(labels.includes("toUpperCase") && labels.includes("length"), labels.slice(0, 20).join(", "));
  assert.ok(!labels.some((l) => l.startsWith("__wf_")), "helpers of the shadow stay hidden");
  await fx.change(file, readFileSync(file, "utf8"), 5);
});

test("go to definition: a component in another .wf, a field in a .ts file", async () => {
  const bad = join(fixtures, "Bad.wf");
  // line 11: <Card title={count} />
  const card = await fx.request("textDocument/definition", fx.at(bad, { line: 10, character: 2 }));
  assert.ok(card.some((l) => l.uri === uri(join(fixtures, "Card.wf"))), JSON.stringify(card));

  const page = join(kitApp, "routes/+page.wf");
  const text = readFileSync(page, "utf8");
  await kit.open(page, text);
  const line = text.split("\n").findIndex((l) => l.includes("{data.title}"));
  const character = text.split("\n")[line].indexOf("title}");
  const defs = await kit.request("textDocument/definition", kit.at(page, { line, character }));
  const ts = defs.find((l) => l.uri === uri(join(kitApp, "routes/+page.ts")));
  assert.ok(ts, JSON.stringify(defs));
  const pageTs = readFileSync(join(kitApp, "routes/+page.ts"), "utf8").split("\n");
  assert.match(pageTs[ts.range.start.line].slice(ts.range.start.character), /^title: string/, "lands on the interface field");
});

test("the Kit sample has no errors in the editor either", async () => {
  for (const f of ["routes/+layout.wf", "routes/users/[id]/+page.wf", "routes/+error.wf", "lib/Counter.wf"]) {
    const diags = await kit.open(join(kitApp, f));
    assert.deepEqual(diags.filter((d) => d.severity === 1), [], f);
  }
});

/** Line and character of the `n`-th `needle` in a file's text (plus `shift`). */
function find(text, needle, n = 0, shift = 0) {
  let at = -1;
  for (let i = 0; i <= n; i++) at = text.indexOf(needle, at + 1);
  assert.ok(at >= 0, needle);
  const before = text.slice(0, at + shift).split("\n");
  return { line: before.length - 1, character: before.at(-1).length };
}

/** Applies a WorkspaceEdit's edits for one file to its text. */
function applyEdits(text, edits) {
  const lines = text.split("\n");
  const off = (p) => lines.slice(0, p.line).reduce((a, l) => a + l.length + 1, 0) + p.character;
  return [...edits].sort((a, b) => off(b.range.start) - off(a.range.start)).reduce((t, e) => t.slice(0, off(e.range.start)) + e.newText + t.slice(off(e.range.end)), text);
}

const app = join(lspFx, "App.wf");
const greeting = join(lspFx, "Greeting.wf");
const textTs = join(lspFx, "text.ts");

test("find references: across .wf files and .ts, files not open included", async () => {
  const src = readFileSync(app, "utf8");
  await ws.open(app, src);
  const refs = await ws.request("textDocument/references", { ...ws.at(app, find(src, "shout(who)")), context: { includeDeclaration: true } });
  const where = refs.map((r) => `${r.uri.split("/").at(-1)} ${r.range.start.line + 1}:${r.range.start.character + 1}`).sort();
  assert.deepEqual(where, ["App.wf 3:12", "App.wf 8:17", "Greeting.wf 2:12", "Greeting.wf 4:31", "text.ts 1:17"], "Greeting.wf was never opened");
  const who = await ws.request("textDocument/references", { ...ws.at(app, find(src, "who")), context: { includeDeclaration: false } });
  assert.equal(who.length, 3, "three uses in the template, the declaration left out");
});

test("rename: a state variable, its uses in the template", async () => {
  const src = readFileSync(app, "utf8");
  const pos = find(src, "{who}", 0, 1);
  const prep = await ws.request("textDocument/prepareRename", ws.at(app, pos));
  assert.equal(prep.placeholder, "who");
  const edit = await ws.request("textDocument/rename", { ...ws.at(app, pos), newName: "person" });
  assert.deepEqual(Object.keys(edit.changes), [uri(app)]);
  const out = applyEdits(src, edit.changes[uri(app)]);
  assert.equal(out, src.replaceAll("who", "person"));
});

test("rename: a prop, in its component and where the component is used (not open)", async () => {
  const src = readFileSync(greeting, "utf8");
  await ws.open(greeting, src);
  // `name: string` in the props type
  const edit = await ws.request("textDocument/rename", { ...ws.at(greeting, find(src, "name: string")), newName: "who" });
  const g = applyEdits(src, edit.changes[uri(greeting)]);
  assert.match(g, /let \{ who: name, loud = false \}: \{ who: string; loud\?: boolean \} = \$props\(\)/, "the type once (not twice), the shorthand kept as a local");
  assert.match(g, /\{label\}, \{name\}/, "the local is still `name`");
  const a = applyEdits(readFileSync(app, "utf8"), edit.changes[uri(app)]);
  assert.match(a, /<Greeting who=\{who\} loud \/>\n<Greeting who=\{shout\(who\)\} \/>/, "the attribute where the component is used");
  assert.equal(Object.keys(edit.changes).length, 2);
});

test("rename: an exported function, from the .ts file", async () => {
  const src = readFileSync(textTs, "utf8");
  await ws.open(textTs, src);
  const edit = await ws.request("textDocument/rename", { ...ws.at(textTs, find(src, "shout")), newName: "yell" });
  assert.deepEqual(Object.keys(edit.changes).map((u) => u.split("/").at(-1)).sort(), ["App.wf", "Greeting.wf", "text.ts"]);
  assert.equal(applyEdits(readFileSync(app, "utf8"), edit.changes[uri(app)]).match(/yell/g).length, 2);
  assert.equal(applyEdits(readFileSync(greeting, "utf8"), edit.changes[uri(greeting)]).match(/yell/g).length, 2);
});

test("rename: markup is not a name", async () => {
  const src = readFileSync(app, "utf8");
  assert.equal(await ws.request("textDocument/prepareRename", ws.at(app, find(src, "<p class"))), null);
});

test("CSS in <style>: properties, values, hover, checks, and the template's classes", async () => {
  const src = readFileSync(greeting, "utf8");
  const typing = src.replace("color: teal;", "color: teal; font-w");
  await ws.change(greeting, typing, 2);
  const props = await ws.request("textDocument/completion", ws.at(greeting, find(typing, "font-w", 0, 6)));
  assert.ok(props.items.some((i) => i.label === "font-weight"), "property names");
  const values = src.replace("color: teal;", "color: teal; display: ");
  await ws.change(greeting, values, 3);
  const vals = await ws.request("textDocument/completion", ws.at(greeting, find(values, "display: ", 0, 9)));
  assert.ok(vals.items.some((i) => i.label === "flex"), "values of the property");
  const sel = src.replace("  .loud {", "  .\n  .loud {");
  await ws.change(greeting, sel, 4);
  const classes = await ws.request("textDocument/completion", ws.at(greeting, find(sel, "  .\n", 0, 3)));
  const labels = classes.items.map((i) => i.label);
  assert.ok(["greeting", "big", "loud"].every((c) => labels.includes(c)), `classes of the template: ${labels.slice(0, 30)}`);
  await ws.change(greeting, src, 5);
  const hover = await ws.request("textDocument/hover", ws.at(greeting, find(src, "font-weight", 0, 2)));
  assert.match(JSON.stringify(hover.contents), /font-weight/);
  const bad = src.replace("color: teal;", "colr: teal;");
  const diags = await ws.change(greeting, bad, 6);
  const d = diags.find((x) => x.source === "css");
  assert.ok(d, JSON.stringify(diags));
  assert.deepEqual(d.range.start, find(bad, "colr"), "on the unknown property");
  assert.deepEqual((await ws.change(greeting, src, 7)).filter((x) => x.source !== "wf"), [], "no CSS or TS problems in the original");
});

test("class=\"…\" offers the classes the <style> defines", async () => {
  const src = readFileSync(app, "utf8");
  const typing = src.replace('<p class="note">', '<p class="no">');
  await ws.change(app, typing, 2);
  const list = await ws.request("textDocument/completion", ws.at(app, find(typing, 'class="no', 0, 9)));
  assert.deepEqual(list.items.map((i) => i.label), ["note"]);
  await ws.change(app, src, 3);
});

test("on a component's attribute where it is used: hover, definition, references and rename of the prop", async () => {
  const src = readFileSync(app, "utf8");
  await ws.change(app, src, 10);
  const at = ws.at(app, find(src, "name={who}", 0, 1));
  const hover = await ws.request("textDocument/hover", at);
  assert.match(hover.contents.value, /name: string/);
  const def = await ws.request("textDocument/definition", at);
  assert.ok(def.some((d) => d.uri === uri(greeting)), JSON.stringify(def));
  const prep = await ws.request("textDocument/prepareRename", at);
  assert.equal(prep.placeholder, "name");
  assert.deepEqual(prep.range, { start: find(src, "name={who}"), end: find(src, "name={who}", 0, 4) }, "the attribute's name");
  const edit = await ws.request("textDocument/rename", { ...at, newName: "who" });
  assert.match(applyEdits(src, edit.changes[uri(app)]), /<Greeting who=\{who\} loud \/>\n<Greeting who=\{shout\(who\)\} \/>/);
  assert.match(applyEdits(readFileSync(greeting, "utf8"), edit.changes[uri(greeting)]), /let \{ who: name, loud = false \}: \{ who: string; loud\?: boolean \}/, "the same rename as from the component itself");
});

test("<style> classes: where they are used, from the markup to the selector, and rename within the component", async () => {
  const src = readFileSync(greeting, "utf8");
  await ws.change(greeting, src, 20);
  const sel = ws.at(greeting, find(src, ".greeting {", 0, 2));
  const refs = await ws.request("textDocument/references", { ...sel, context: { includeDeclaration: false } });
  assert.deepEqual(refs.map((r) => r.range.start), [find(src, 'greeting big"')], "class=\"greeting big\"");
  const loudRefs = await ws.request("textDocument/references", { ...ws.at(greeting, find(src, ".loud", 0, 2)), context: { includeDeclaration: true } });
  assert.deepEqual(loudRefs.map((r) => r.range.start), [find(src, ".loud", 0, 1), find(src, "class:loud", 0, 6)], "the selector and class:loud");
  const def = await ws.request("textDocument/definition", ws.at(greeting, find(src, "class:loud", 0, 7)));
  assert.deepEqual(def.map((d) => d.range.start), [find(src, ".loud", 0, 1)], "from the markup to the selector");
  assert.deepEqual(await ws.request("textDocument/definition", ws.at(greeting, find(src, "big", 0, 1))), [], "a class no selector styles");
  const edit = await ws.request("textDocument/rename", { ...ws.at(greeting, find(src, ".loud", 0, 2)), newName: "strong" });
  const out = applyEdits(src, edit.changes[uri(greeting)]);
  assert.match(out, /class:strong=\{loud\}/, "class:loud alone also read `loud`: it still does");
  assert.match(out, /\.strong \{ font-weight: bold; \}/);
  const edit2 = await ws.request("textDocument/rename", { ...ws.at(greeting, find(src, 'greeting big"', 0, 1)), newName: "hello" });
  const out2 = applyEdits(src, edit2.changes[uri(greeting)]);
  assert.match(out2, /class="hello big"/);
  assert.match(out2, /\.hello \{ color: teal; \}/);
});

test("formatting: the markup re-indented (wingfold fmt), <script> with TypeScript's formatter and <style> with the CSS one", async () => {
  const file = join(lspFx, "Messy.wf");
  const messy = `<script lang="ts">
  let   count=$state<i32>(0)
    function inc(){count++}
</script>

<div>
<button   onclick={inc}>{count}</button>   
      {#if count > 3}
  <p>
many
        </p>
    {:else}
<p>few</p>
{/if}
</div>

<style>
  .a{color:red;margin:0}
.b   { padding : 1px }
</style>
`;
  await ws.open(file, messy);
  const edits = await ws.request("textDocument/formatting", { textDocument: { uri: uri(file) }, options: { tabSize: 2, insertSpaces: true } });
  const out = applyEdits(messy, edits);
  assert.equal(
    out,
    `<script lang="ts">
  let count = $state<i32>(0)
  function inc() { count++ }
</script>

<div>
  <button   onclick={inc}>{count}</button>
  {#if count > 3}
    <p>
      many
    </p>
  {:else}
    <p>few</p>
  {/if}
</div>

<style>
  .a {
    color: red;
    margin: 0
  }
  .b {
    padding: 1px
  }
</style>
`,
  );
  await ws.change(file, out, 2);
  assert.deepEqual(await ws.request("textDocument/formatting", { textDocument: { uri: uri(file) }, options: { tabSize: 2, insertSpaces: true } }), [], "formatted already: nothing to do");
  // Tabs, as the editor asks.
  const tabbed = applyEdits(out, await ws.request("textDocument/formatting", { textDocument: { uri: uri(file) }, options: { tabSize: 4, insertSpaces: false } }));
  assert.match(tabbed, /<div>\n\t<button {3}onclick=\{inc\}>\{count\}<\/button>\n\t\{#if count > 3\}\n\t\t<p>/);
  assert.match(tabbed, /<script lang="ts">\n\tlet count = \$state<i32>\(0\)\n\tfunction/);
  assert.match(tabbed, /<style>\n\t\.a \{\n\t\tcolor: red;/);
  // A syntax error: the markup is left alone (the script is still formatted).
  await ws.change(file, "<script>\n  let   a=1\n</script>\n<div>\n<p>\n</div>\n", 3);
  const broken = applyEdits("<script>\n  let   a=1\n</script>\n<div>\n<p>\n</div>\n", await ws.request("textDocument/formatting", { textDocument: { uri: uri(file) }, options: { tabSize: 2, insertSpaces: true } }));
  assert.equal(broken, "<script>\n  let a = 1\n</script>\n<div>\n<p>\n</div>\n");
});

test("renaming or moving files: imports of .wf files are rewritten (before the move), .ts → .ts left to TypeScript", async () => {
  const dir = mkdtempSync(join(tmpdir(), "wingfold-lsp-rename-"));
  const w = (p, t) => (mkdirSync(dirname(join(dir, p)), { recursive: true }), writeFileSync(join(dir, p), t));
  w("App.wf", `<script lang="ts">\n  import Card from "./lib/Card.wf"\n  import { fmt } from "./lib/util"\n  import Other from './Other.wf'\n</script>\n<Card />\n<p>import Card from "./lib/Card.wf"</p>\n`);
  w("lib/Card.wf", `<script lang="ts">\n  import { fmt } from "./util"\n  import Other from "../Other.wf"\n</script>\n<b>{fmt(1)}</b>\n`);
  w("lib/util.ts", `export const fmt = (n: number) => String(n)\n`);
  w("lib/index.ts", `export { default as Card } from "./Card.wf"\nexport { fmt } from "./util"\n`);
  w("Other.wf", `<p>other</p>\n`);
  const c = client(dir);
  try {
    const caps = (await c.ready).capabilities;
    assert.ok(caps.workspace.fileOperations.willRename.filters.length >= 1);
    const edit = (files) => c.request("workspace/willRenameFiles", { files: files.map(([a, b]) => ({ oldUri: uri(join(dir, a)), newUri: uri(join(dir, b)) })) });
    const result = (e, p) => applyEdits(readFileSync(join(dir, p), "utf8"), e.changes[uri(join(dir, p))] ?? []);

    // Rename a component: its importers (.wf and .ts) follow; the text in the markup does not.
    let e = await edit([["lib/Card.wf", "lib/ProfileCard.wf"]]);
    assert.deepEqual(Object.keys(e.changes).sort(), [uri(join(dir, "App.wf")), uri(join(dir, "lib/index.ts"))].sort());
    assert.match(result(e, "App.wf"), /import Card from "\.\/lib\/ProfileCard\.wf"\n/);
    assert.match(result(e, "App.wf"), /<p>import Card from "\.\/lib\/Card\.wf"<\/p>/, "markup is not code");
    assert.match(result(e, "lib/index.ts"), /from "\.\/ProfileCard\.wf"/);

    // Move a component to another folder: its own relative imports change too (quotes and the dropped .ts kept).
    e = await edit([["lib/Card.wf", "ui/cards/Card.wf"]]);
    assert.equal(result(e, "lib/Card.wf"), `<script lang="ts">\n  import { fmt } from "../../lib/util"\n  import Other from "../../Other.wf"\n</script>\n<b>{fmt(1)}</b>\n`);
    assert.match(result(e, "App.wf"), /from "\.\/ui\/cards\/Card\.wf"/);

    // A .ts file: only components that import it (TypeScript does the .ts files).
    e = await edit([["lib/util.ts", "lib/format.ts"]]);
    assert.deepEqual(Object.keys(e.changes).sort(), [uri(join(dir, "App.wf")), uri(join(dir, "lib/Card.wf"))].sort());
    assert.match(result(e, "App.wf"), /import \{ fmt \} from "\.\/lib\/format"/);

    // A folder: everything inside moves.
    e = await edit([["lib", "components"]]);
    assert.match(result(e, "App.wf"), /from "\.\/components\/Card\.wf"\n  import \{ fmt \} from "\.\/components\/util"\n  import Other from '\.\/Other\.wf'/);
    assert.match(result(e, "lib/Card.wf"), /from "\.\/util"\n  import Other from "\.\.\/Other\.wf"/, "unchanged relative paths stay");
    assert.equal(e.changes[uri(join(dir, "lib/Card.wf"))], undefined, "nothing to change inside the moved folder");
  } finally {
    c.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
