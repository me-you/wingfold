// Language server for .wf files (LSP over stdin / stdout).
//
// Each open (or imported) component has a shadow: the TypeScript that
// `wingfold check --types` checks, produced by `wingfold shadow --json` together with a
// position map and Wingfold's own diagnostics. The shadows live in memory as
// `<path>.wf.ts`, the name TypeScript looks for when resolving `"./X.wf"`, so
// the TypeScript language service sees components and plain .ts files as one
// project. Requests on a .wf position are mapped into the shadow and answers
// mapped back.
//
// Uses the JavaScript API of TypeScript 5.9 (TypeScript 7 has none yet).
//
// Find references and rename look at the whole workspace: every .wf (its
// shadow, made from disk) and .ts file under the root. A rename edits only
// places whose text in the .wf is the old name, so code Wingfold generates around
// the user's (prop objects, the props type copied for the export) is never
// edited by position alone.
//
// <style> blocks are CSS to vscode-css-languageservice (completion, hover,
// checks), with the class names of the template offered after `.`; and in
// `class="…"` the classes the <style> defines.
//
// Settings (initializationOptions): wfPath (the wingfold command; or $WF_BIN, or
// `wingfold` on the PATH), envPath (wf-env.d.ts; default: the runtime package's).

import ts from "typescript";
import { getCSSLanguageService, type Stylesheet } from "vscode-css-languageservice";
import { TextDocument } from "vscode-languageserver-textdocument";
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

// ------------------------------------------------------------- JSON-RPC

type Json = any;

let input = Buffer.alloc(0);
process.stdin.on("data", (chunk: Buffer) => {
  input = Buffer.concat([input, chunk]);
  for (;;) {
    const head = input.indexOf("\r\n\r\n");
    if (head < 0) return;
    const m = /Content-Length: (\d+)/i.exec(input.subarray(0, head).toString("ascii"));
    const len = m ? Number(m[1]) : 0;
    if (input.length < head + 4 + len) return;
    const body = input.subarray(head + 4, head + 4 + len).toString("utf8");
    input = input.subarray(head + 4 + len);
    try {
      handle(JSON.parse(body));
    } catch (e) {
      log(`wingfold-lsp: ${(e as Error).stack ?? e}`);
    }
  }
});

function send(msg: Json): void {
  const s = JSON.stringify({ jsonrpc: "2.0", ...msg });
  process.stdout.write(`Content-Length: ${Buffer.byteLength(s)}\r\n\r\n${s}`);
}

const reply = (id: number | string, result: Json) => send({ id, result });
const notify = (method: string, params: Json) => send({ method, params });
const log = (message: string) => notify("window/logMessage", { type: 4, message });

// ------------------------------------------------------------- documents

/** `[shadow offset, length, source offset, verbatim]` in UTF-16 units. */
type Seg = [number, number, number, number];

interface WfDiag {
  severity: "error" | "warning";
  code: string;
  message: string;
  help?: string;
  start: number;
  end: number;
}

interface Shadow {
  code: string;
  map: Seg[];
  version: number;
  wfDiags: WfDiag[];
  /** Source text the shadow was made from. */
  source: string;
}

const open = new Map<string, { text: string; version: number }>(); // path → editor buffer
const shadows = new Map<string, Shadow>(); // .wf path → shadow
const diskStamp = new Map<string, number>(); // .wf path → mtime its shadow came from (not open)

let wfBin = process.env.WF_BIN ?? "wingfold";
// Next to the server when bundled into the VS Code extension, else the runtime package's.
const here = dirname(fileURLToPath(import.meta.url));
let envPath = existsSync(join(here, "wf-env.d.ts")) ? join(here, "wf-env.d.ts") : resolve(here, "../../runtime/src/wf-env.d.ts");
let root = process.cwd();

const isWf = (p: string) => p.endsWith(".wf");
const shadowName = (wf: string) => wf + ".ts";
const wfOf = (shadowPath: string) => (shadowPath.endsWith(".wf.ts") && shadows.has(shadowPath.slice(0, -3)) ? shadowPath.slice(0, -3) : null);

/** Runs `wingfold shadow --json` on a text; keeps the last good shadow on syntax errors. */
function makeShadow(path: string, text: string): void {
  let out: { code: string | null; map: Seg[] | null; diagnostics: WfDiag[] };
  try {
    out = JSON.parse(execFileSync(wfBin, ["shadow", path, "--json", "--stdin"], { input: text, encoding: "utf8", maxBuffer: 1 << 26 }));
  } catch (e) {
    log(`wingfold shadow failed for ${path}: ${(e as Error).message}`);
    return;
  }
  const prev = shadows.get(path);
  if (out.code === null || out.map === null) {
    // Doesn't parse right now: keep the old shadow, report Wingfold's error.
    if (prev) prev.wfDiags = out.diagnostics;
    else shadows.set(path, { code: "export {};\n", map: [], version: 1, wfDiags: out.diagnostics, source: text });
    return;
  }
  shadows.set(path, { code: out.code, map: out.map, version: (prev?.version ?? 0) + 1, wfDiags: out.diagnostics, source: text });
}

/** A .wf imported but not open: its shadow from disk, redone when the file changes. */
function diskShadow(wf: string): boolean {
  if (open.has(wf)) return shadows.has(wf);
  let mtime: number;
  try {
    mtime = statSync(wf).mtimeMs;
  } catch {
    return false;
  }
  if (diskStamp.get(wf) !== mtime) {
    diskStamp.set(wf, mtime);
    makeShadow(wf, readFileSync(wf, "utf8"));
  }
  return shadows.has(wf);
}

// ------------------------------------------------------------- positions

function lineStarts(text: string): number[] {
  const starts = [0];
  for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 10) starts.push(i + 1);
  return starts;
}

function offsetAt(text: string, pos: { line: number; character: number }): number {
  const starts = lineStarts(text);
  const line = Math.min(pos.line, starts.length - 1);
  return Math.min(starts[line] + pos.character, text.length);
}

function positionAt(text: string, offset: number): { line: number; character: number } {
  const starts = lineStarts(text);
  let lo = 0;
  let hi = starts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (starts[mid] <= offset) lo = mid;
    else hi = mid - 1;
  }
  return { line: lo, character: offset - starts[lo] };
}

/** Source offset → shadow offset, inside copied text only (end inclusive, for completions). */
function toShadow(sh: Shadow, offset: number): number | undefined {
  for (const [gen, len, src, verbatim] of sh.map) if (verbatim && offset >= src && offset <= src + len) return gen + (offset - src);
  return undefined;
}

/** The end of a shadow span → source: mapped from its last character, so it stays inside copied text. */
function toSourceEnd(sh: Shadow, start: number, end: number): number {
  return end > start ? toSource(sh, end - 1) + 1 : toSource(sh, start);
}

/** Shadow offset → source offset (glue maps to the node it was written for). */
function toSource(sh: Shadow, offset: number): number {
  let best: Seg | undefined;
  for (const s of sh.map) {
    if (s[0] > offset) break;
    best = s;
  }
  if (!best) return 0;
  const [gen, len, src, verbatim] = best;
  return verbatim && offset <= gen + len ? src + (offset - gen) : src;
}

// ------------------------------------------------------------- TypeScript

let options: ts.CompilerOptions = {};

function compilerOptions(): ts.CompilerOptions {
  let base: ts.CompilerOptions = {};
  const config = ts.findConfigFile(root, ts.sys.fileExists);
  if (config) {
    const read = ts.readConfigFile(config, ts.sys.readFile);
    base = ts.parseJsonConfigFileContent(read.config ?? {}, ts.sys, dirname(config)).options;
  }
  return {
    ...base,
    strict: true,
    noEmit: true,
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    allowImportingTsExtensions: true,
    skipLibCheck: true,
    lib: ["lib.es2023.d.ts", "lib.dom.d.ts", "lib.dom.iterable.d.ts"],
    types: [],
  };
}

function text(f: string): string | undefined {
  const wf = wfOf(f) ?? (f.endsWith(".wf.ts") && diskShadow(f.slice(0, -3)) ? f.slice(0, -3) : null);
  if (wf) return shadows.get(wf)!.code;
  const doc = open.get(f);
  if (doc) return doc.text;
  return ts.sys.readFile(f);
}

// ------------------------------------------------------------- workspace

/** Files of the whole workspace, once a request needs them (references, rename). */
const project = new Set<string>();
const SKIP = new Set(["node_modules", "dist", "target", "build"]);

function scan(dir: string, out: string[], depth = 0): void {
  if (depth > 12) return;
  let names: string[];
  try {
    names = readdirSync(dir);
  } catch {
    return;
  }
  for (const n of names) {
    if (n.startsWith(".") || SKIP.has(n)) continue;
    const p = join(dir, n);
    let st;
    try {
      st = statSync(p);
    } catch {
      continue;
    }
    if (st.isDirectory()) scan(p, out, depth + 1);
    else if (n.endsWith(".wf") || (n.endsWith(".ts") && !n.endsWith(".d.ts"))) out.push(p);
  }
}

/** Brings every .wf and .ts file under the root into the TypeScript program. */
function loadProject(): void {
  const files: string[] = [];
  scan(root, files);
  project.clear();
  for (const f of files) {
    if (isWf(f)) {
      if (diskShadow(f)) project.add(shadowName(f));
    } else project.add(f);
  }
}

const host: ts.LanguageServiceHost = {
  getScriptFileNames: () => [
    ...new Set([envPath, ...[...shadows.keys()].filter((p) => open.has(p)).map(shadowName), ...[...open.keys()].filter((p) => !isWf(p)), ...project]),
  ],
  getScriptVersion: (f) => {
    const wf = wfOf(f);
    if (wf) return String(shadows.get(wf)!.version);
    return String(open.get(f)?.version ?? 0);
  },
  getScriptSnapshot: (f) => {
    const t = text(f);
    return t === undefined ? undefined : ts.ScriptSnapshot.fromString(t);
  },
  fileExists: (f) => open.has(f) || (f.endsWith(".wf.ts") && !ts.sys.fileExists(f) && diskShadow(f.slice(0, -3))) || ts.sys.fileExists(f),
  readFile: (f) => text(f),
  directoryExists: ts.sys.directoryExists,
  getDirectories: ts.sys.getDirectories,
  realpath: ts.sys.realpath,
  getCurrentDirectory: () => root,
  getCompilationSettings: () => options,
  getDefaultLibFileName: (o) => ts.getDefaultLibFilePath(o),
};

const service = ts.createLanguageService(host, ts.createDocumentRegistry());

// ------------------------------------------------------------- features

const uriToPath = (uri: string) => fileURLToPath(uri);
const pathToUri = (p: string) => pathToFileURL(p).href;

function range(textOf: string, start: number, end: number) {
  return { start: positionAt(textOf, start), end: positionAt(textOf, Math.max(start, end)) };
}

function publish(path: string): void {
  const doc = open.get(path);
  if (!doc) return;
  const out: Json[] = [];
  if (isWf(path)) {
    const sh = shadows.get(path);
    if (!sh) return;
    for (const d of sh.wfDiags) {
      out.push({
        range: range(doc.text, d.start, d.end),
        severity: d.severity === "error" ? 1 : 2,
        code: d.code,
        source: "wf",
        message: d.help ? `${d.message}\n${d.help}` : d.message,
      });
    }
    const style = styleOf(path, doc.text, doc.version);
    if (style) {
      for (const d of css.doValidation(style.doc, style.sheet)) out.push({ ...d, source: "css" });
    }
    const file = shadowName(path);
    for (const d of [...service.getSyntacticDiagnostics(file), ...service.getSemanticDiagnostics(file)]) {
      if (d.start === undefined) continue;
      const a = toSource(sh, d.start);
      const b = Math.max(a, toSourceEnd(sh, d.start, d.start + (d.length ?? 0)));
      out.push({
        range: range(doc.text, a, b),
        severity: d.category === ts.DiagnosticCategory.Error ? 1 : 2,
        code: `TS${d.code}`,
        source: "ts",
        message: ts.flattenDiagnosticMessageText(d.messageText, "\n"),
      });
    }
  } else {
    for (const d of [...service.getSyntacticDiagnostics(path), ...service.getSemanticDiagnostics(path)]) {
      if (d.start === undefined) continue;
      out.push({
        range: range(doc.text, d.start, d.start + (d.length ?? 0)),
        severity: d.category === ts.DiagnosticCategory.Error ? 1 : 2,
        code: `TS${d.code}`,
        source: "ts",
        message: ts.flattenDiagnosticMessageText(d.messageText, "\n"),
      });
    }
  }
  notify("textDocument/publishDiagnostics", { uri: pathToUri(path), version: doc.version, diagnostics: out });
}

let timer: ReturnType<typeof setTimeout> | undefined;
function publishAllSoon(): void {
  clearTimeout(timer);
  timer = setTimeout(() => {
    for (const p of open.keys()) publish(p);
  }, 100);
}

/** Where a request at `pos` in `path` goes in TypeScript: file and offset. */
function target(path: string, pos: { line: number; character: number }): { file: string; at: number; sh?: Shadow } | null {
  const doc = open.get(path);
  if (!doc) return null;
  const offset = offsetAt(doc.text, pos);
  if (!isWf(path)) return { file: path, at: offset };
  const sh = shadows.get(path);
  if (!sh) return null;
  const at = toShadow(sh, offset) ?? attributeAt(sh, doc.text, offset);
  return at === undefined ? null : { file: shadowName(path), at, sh };
}

/**
 * A prop name where a component is used (`<Greeting name=…>`): not copied into
 * the shadow, but written there as the key `"name"` of the props object, in
 * code mapped to the attribute. Requests on the attribute go to that key.
 */
function attributeAt(sh: Shadow, text: string, offset: number): number | undefined {
  let a = offset;
  let b = offset;
  while (a > 0 && /[\w$-]/.test(text[a - 1])) a--;
  while (b < text.length && /[\w$-]/.test(text[b])) b++;
  if (a === b || !/^\s*=/.test(text.slice(b)) || !/<[A-Z][\w.]*\s[^<>]*$/.test(text.slice(Math.max(0, a - 400), a))) return undefined;
  const key = JSON.stringify(text.slice(a, b));
  for (const [gen, len, src, verbatim] of sh.map) {
    if (verbatim || src !== a) continue;
    const i = sh.code.slice(gen, gen + len + key.length).indexOf(key);
    if (i >= 0) return gen + i + 1 + (offset - a);
  }
  return undefined;
}

/** A span in some TypeScript file → an LSP location in the file the user wrote. */
function location(fileName: string, start: number, length: number): Json | null {
  const wf = fileName.endsWith(".wf.ts") ? fileName.slice(0, -3) : null;
  if (wf && shadows.has(wf)) {
    const sh = shadows.get(wf)!;
    const src = open.get(wf)?.text ?? sh.source;
    const a = toSource(sh, start);
    return { uri: pathToUri(wf), range: range(src, a, Math.max(a, toSourceEnd(sh, start, start + length))) };
  }
  const src = text(fileName);
  return src === undefined ? null : { uri: pathToUri(fileName), range: range(src, start, start + length) };
}

// ------------------------------------------------------------- CSS

const css = getCSSLanguageService();

interface StyleBlock {
  /** The .wf text with everything outside <style>'s content blanked (same offsets). */
  doc: TextDocument;
  sheet: Stylesheet;
  start: number;
  end: number;
}

/** The <style> content of a component, as a CSS document at the same offsets. */
function styleOf(path: string, text: string, version: number): StyleBlock | null {
  const open = /<style(\s[^>]*)?>/i.exec(text);
  if (!open) return null;
  const start = open.index + open[0].length;
  const close = text.indexOf("</style>", start);
  const end = close < 0 ? text.length : close;
  const masked = text.slice(0, start).replace(/[^\n]/g, " ") + text.slice(start, end) + text.slice(end).replace(/[^\n]/g, " ");
  const doc = TextDocument.create(pathToUri(path) + ".css", "css", version, masked);
  return { doc, sheet: css.parseStylesheet(doc), start, end };
}

/** Class names written in the markup: `class="a b"` (static parts) and `class:name`. */
function markupClasses(text: string, style: StyleBlock | null): string[] {
  const out = new Set<string>();
  const markup = style ? text.slice(0, style.start) + text.slice(style.end) : text;
  const noScript = markup.replace(/<script[\s\S]*?<\/script>/gi, "");
  for (const m of noScript.matchAll(/\bclass\s*=\s*"([^"]*)"/g)) for (const c of m[1].replace(/\{[^}]*\}/g, " ").split(/\s+/)) if (/^[A-Za-z_-][\w-]*$/.test(c)) out.add(c);
  for (const m of noScript.matchAll(/\bclass:([A-Za-z_-][\w-]*)/g)) out.add(m[1]);
  return [...out];
}

/** Class names the <style> defines. */
function styleClasses(style: StyleBlock): string[] {
  const out = new Set<string>();
  const body = style.doc.getText().slice(style.start, style.end).replace(/\/\*[\s\S]*?\*\//g, "").replace(/\{[^{}]*\}/g, "{}");
  for (const m of body.matchAll(/\.(-?[A-Za-z_][\w-]*)/g)) out.add(m[1]);
  return [...out];
}

/** A class name under the cursor: in a <style> selector, or in the markup (`class="… x …"`, `class:x`). */
function classTokenAt(path: string, offset: number): { name: string; start: number; end: number; inStyle: boolean } | null {
  const doc = open.get(path);
  if (!doc || !isWf(path)) return null;
  const text = doc.text;
  let a = offset;
  let b = offset;
  while (a > 0 && /[\w-]/.test(text[a - 1])) a--;
  while (b < text.length && /[\w-]/.test(text[b])) b++;
  if (a === b) return null;
  const name = text.slice(a, b);
  const style = styleOf(path, text, doc.version);
  if (style && a >= style.start && b <= style.end) {
    return selectorClasses(style).some((c) => c.start === a) ? { name, start: a, end: b, inStyle: true } : null;
  }
  return markupClassLocations(text, style, name).some((c) => c.start === a) ? { name, start: a, end: b, inStyle: false } : null;
}

/** Every `.name` in the selectors of a <style> (declaration blocks skipped), with its position. */
function selectorClasses(style: StyleBlock): { name: string; start: number }[] {
  const text = style.doc.getText();
  // Blank out comments and declaration blocks, keeping offsets.
  let body = text.slice(style.start, style.end).replace(/\/\*[\s\S]*?\*\//g, (m) => " ".repeat(m.length));
  for (let prev = ""; prev !== body; ) {
    prev = body;
    body = body.replace(/\{[^{}]*\}/g, (m) => " ".repeat(m.length));
  }
  return [...body.matchAll(/\.(-?[A-Za-z_][\w-]*)/g)].map((m) => ({ name: m[1], start: style.start + m.index! + 1 }));
}

/** Where the markup uses a class: static tokens of `class="…"` and `class:name`. */
function markupClassLocations(text: string, style: StyleBlock | null, name: string): { start: number }[] {
  const out: { start: number }[] = [];
  const inScript = (i: number) => [...text.matchAll(/<script[\s\S]*?<\/script>/gi)].some((m) => i >= m.index! && i < m.index! + m[0].length);
  const outside = (i: number) => !(style && i >= style.start && i < style.end) && !inScript(i);
  for (const m of text.matchAll(/\bclass\s*=\s*"([^"]*)"/g)) {
    const base = m.index! + m[0].indexOf('"') + 1;
    if (!outside(base)) continue;
    const value = m[1].replace(/\{[^}]*\}/g, (x) => " ".repeat(x.length));
    for (const t of value.matchAll(/[^\s]+/g)) if (t[0] === name) out.push({ start: base + t.index! });
  }
  for (const m of text.matchAll(/\bclass:([A-Za-z_-][\w-]*)/g)) if (m[1] === name && outside(m.index!)) out.push({ start: m.index! + 6 });
  return out;
}

/** All places of a class in one component (its CSS is scoped, so this is all of them). */
function classPlaces(path: string, name: string): { style: number[]; markup: number[] } {
  const doc = open.get(path)!;
  const style = styleOf(path, doc.text, doc.version);
  return {
    style: style ? selectorClasses(style).filter((c) => c.name === name).map((c) => c.start) : [],
    markup: markupClassLocations(doc.text, style, name).map((c) => c.start),
  };
}

// ------------------------------------------------------------- references, rename

/** An edit range in the user's file, only where its text there is `name`. */
function exactly(fileName: string, start: number, length: number, name: string): { uri: string; range: Json } | null {
  const wf = fileName.endsWith(".wf.ts") ? fileName.slice(0, -3) : null;
  if (wf && shadows.has(wf)) {
    const sh = shadows.get(wf)!;
    const src = open.get(wf)?.text ?? sh.source;
    const a = toSource(sh, start);
    if (src.slice(a, a + length) !== name) return null;
    return { uri: pathToUri(wf), range: range(src, a, a + length) };
  }
  const src = text(fileName);
  if (src === undefined || src.slice(start, start + length) !== name) return null;
  return { uri: pathToUri(fileName), range: range(src, start, start + length) };
}

const key = (l: { uri: string; range: Json }) => `${l.uri} ${l.range.start.line}:${l.range.start.character}`;

/**
 * Other places in a shadow copied from the same source text. The props type
 * is written twice (for the component's variables and for its export), and
 * TypeScript sees two types: a rename or a search from one has to start
 * again from the other.
 */
function twins(fileName: string, offset: number): number[] {
  const wf = fileName.endsWith(".wf.ts") ? fileName.slice(0, -3) : null;
  const sh = wf && shadows.get(wf);
  if (!sh) return [];
  const src = toSource(sh, offset);
  const out: number[] = [];
  for (const [gen, len, from, verbatim] of sh.map) if (verbatim && src >= from && src < from + len && gen + (src - from) !== offset) out.push(gen + (src - from));
  return out;
}

/** Runs `find` from a position and from every copy of what it finds, until nothing new turns up. */
function spread<T extends { fileName: string; textSpan: ts.TextSpan }>(file: string, at: number, find: (file: string, at: number) => readonly T[] | undefined): T[] {
  const all: T[] = [];
  const seen = new Set<string>();
  const queue: [string, number][] = [[file, at]];
  const started = new Set<string>([`${file}:${at}`]);
  while (queue.length && started.size < 50) {
    const [f, a] = queue.shift()!;
    for (const r of find(f, a) ?? []) {
      const k = `${r.fileName}:${r.textSpan.start}`;
      if (seen.has(k)) continue;
      seen.add(k);
      all.push(r);
      for (const t of twins(r.fileName, r.textSpan.start)) {
        const tk = `${r.fileName}:${t}`;
        if (!started.has(tk)) {
          started.add(tk);
          queue.push([r.fileName, t]);
        }
      }
    }
  }
  return all;
}

const KIND: Record<string, number> = {
  [ts.ScriptElementKind.memberFunctionElement]: 2,
  [ts.ScriptElementKind.functionElement]: 3,
  [ts.ScriptElementKind.constructorImplementationElement]: 4,
  [ts.ScriptElementKind.memberVariableElement]: 5,
  [ts.ScriptElementKind.variableElement]: 6,
  [ts.ScriptElementKind.letElement]: 6,
  [ts.ScriptElementKind.constElement]: 21,
  [ts.ScriptElementKind.classElement]: 7,
  [ts.ScriptElementKind.interfaceElement]: 8,
  [ts.ScriptElementKind.moduleElement]: 9,
  [ts.ScriptElementKind.memberGetAccessorElement]: 10,
  [ts.ScriptElementKind.enumElement]: 13,
  [ts.ScriptElementKind.keyword]: 14,
  [ts.ScriptElementKind.typeElement]: 22,
  [ts.ScriptElementKind.parameterElement]: 6,
};

/** The <style> block, if `pos` is inside its content. */
function cssAt(path: string, pos: { line: number; character: number }): StyleBlock | null {
  const doc = open.get(path);
  if (!doc || !isWf(path)) return null;
  const style = styleOf(path, doc.text, doc.version);
  if (!style) return null;
  const at = offsetAt(doc.text, pos);
  return at >= style.start && at <= style.end ? style : null;
}

/** Inside `class="…"` of the markup: the classes the <style> defines. */
function classAt(path: string, pos: { line: number; character: number }): string[] | null {
  const doc = open.get(path);
  if (!doc || !isWf(path)) return null;
  const at = offsetAt(doc.text, pos);
  const before = doc.text.slice(Math.max(0, at - 300), at);
  if (!/<[A-Za-z][^<>]*\bclass\s*=\s*"[^"{}]*$/.test(before)) return null;
  const style = styleOf(path, doc.text, doc.version);
  return style ? styleClasses(style) : [];
}

// ------------------------------------------------------------- formatting

/** One-file language service for formatting a component's script on its own. */
let fmtText = "";
let fmtVersion = 0;
const fmtFile = "/__wf_format__.ts";
const fmtService = ts.createLanguageService(
  {
    getScriptFileNames: () => [fmtFile],
    getScriptVersion: () => String(fmtVersion),
    getScriptSnapshot: (f) => (f === fmtFile ? ts.ScriptSnapshot.fromString(fmtText) : undefined),
    getCurrentDirectory: () => "/",
    getCompilationSettings: () => ({ noLib: true }),
    getDefaultLibFileName: () => "",
    fileExists: (f) => f === fmtFile,
    readFile: (f) => (f === fmtFile ? fmtText : undefined),
  },
  ts.createDocumentRegistry(),
);

function applyEdits(text: string, edits: readonly { span: ts.TextSpan; newText: string }[]): string {
  return [...edits].sort((a, b) => b.span.start - a.span.start).reduce((t, e) => t.slice(0, e.span.start) + e.newText + t.slice(e.span.start + e.span.length), text);
}

/** The indentation of the first non-empty line. */
const indentOf = (text: string) => /^[ \t]*(?=\S)/m.exec(text)?.[0] ?? "";

/** TypeScript in <script> (TypeScript's formatter, at the block's own indentation). */
function formatScript(content: string, opts: { tabSize?: number; insertSpaces?: boolean }): string {
  const size = opts.tabSize ?? 2;
  fmtText = content;
  fmtVersion++;
  // An indented block stays one level in; with tabs, that level is one tab.
  const written = indentOf(content).replace(/\t/g, " ".repeat(size)).length;
  const base = opts.insertSpaces === false && written > 0 ? size : written;
  const edits = fmtService.getFormattingEditsForDocument(fmtFile, {
    ...ts.getDefaultFormatCodeSettings(),
    baseIndentSize: base,
    indentSize: size,
    tabSize: size,
    convertTabsToSpaces: opts.insertSpaces ?? true,
    semicolons: ts.SemicolonPreference.Ignore,
  });
  return applyEdits(content, edits);
}

/** CSS in <style> (the CSS service's formatter), indented as the block was. */
function formatStyle(content: string, opts: { tabSize?: number; insertSpaces?: boolean }): string {
  const written = indentOf(content);
  const indent = opts.insertSpaces === false && written ? "\t" : written;
  const doc = TextDocument.create("file:///__wf_format__.css", "css", 1, content.trim());
  const edits = css.format(doc, undefined, { tabSize: opts.tabSize ?? 2, insertSpaces: opts.insertSpaces ?? true, newlineBetweenRules: false });
  const formatted = TextDocument.applyEdits(doc, edits);
  return "\n" + formatted.split("\n").map((l) => (l.trim() ? indent + l : "")).join("\n") + "\n";
}

/** The markup re-indented by `wingfold fmt` (the text unchanged if it does not parse). */
function formatMarkup(text: string, opts: { tabSize?: number; insertSpaces?: boolean }): string {
  const size = opts.tabSize ?? 2;
  // `--indent n` also sets how wide a tab is; `--tabs` after it indents with tabs.
  const args = ["fmt", "--stdin", "--indent", String(size), ...(opts.insertSpaces === false ? ["--tabs"] : [])];
  try {
    return execFileSync(wfBin, args, { input: text, encoding: "utf8", maxBuffer: 1 << 26, stdio: ["pipe", "pipe", "ignore"] });
  } catch {
    return text;
  }
}

/** Formats a component: the markup (`wingfold fmt`), then its <script> blocks (TypeScript) and <style> (CSS). One edit for the whole text. */
function format(path: string, text: string, opts: { tabSize?: number; insertSpaces?: boolean }): Json[] {
  // Plain .ts files are the editor's own TypeScript support's to format.
  if (!isWf(path)) return [];
  let out = formatMarkup(text, opts);
  out = out.replace(/(<script\b[^>]*>)([\s\S]*?)(<\/script>)/gi, (_, open: string, body: string, close: string) => open + formatScript(body, opts) + close);
  out = out.replace(/(<style\b[^>]*>)([\s\S]*?)(<\/style>)/i, (all: string, open: string, body: string, close: string) => (body.trim() ? open + formatStyle(body, opts) + close : all));
  return out === text ? [] : [{ range: range(text, 0, text.length), newText: out }];
}

// ------------------------------------------------------------- renaming files

/** `from "…"`, `import "…"` and `import("…")`: the quoted specifier and where it starts. */
function specifiers(path: string, text: string): { spec: string; at: number }[] {
  // In a component, only its <script> blocks hold imports.
  const areas = isWf(path) ? [...text.matchAll(/(<script\b[^>]*>)([\s\S]*?)<\/script>/gi)].map((m) => [m.index! + m[1].length, m[2]] as const) : [[0, text] as const];
  const out: { spec: string; at: number }[] = [];
  for (const [base, code] of areas) {
    for (const m of code.matchAll(/(?:\bfrom\s*|\bimport\s*\(?\s*)(["'])([^"'\n]+)\1/g)) {
      if (m[2].startsWith("./") || m[2].startsWith("../")) out.push({ spec: m[2], at: base + m.index! + m[0].length - m[2].length - 1 });
    }
  }
  return out;
}

/** A relative specifier from `dir` to `file`, written as the old one was (`./`, without `.ts`, `/index`). */
function specifier(dir: string, file: string, dropped: string): string {
  if (dropped && file.endsWith(dropped)) file = file.slice(0, -dropped.length);
  let r = relative(dir, file).split(sep).join("/");
  if (!r.startsWith("../")) r = "./" + r;
  return r;
}

/**
 * Edits for `workspace/willRenameFiles`: the imports of renamed (or moved) .wf
 * files everywhere, and every relative import of a moved .wf file. Imports
 * between .ts files are left to the editor's TypeScript support.
 */
function renameEdits(files: { oldUri: string; newUri: string }[]): Json {
  const moves = new Map<string, string>();
  for (const { oldUri, newUri } of files) {
    const from = uriToPath(oldUri);
    const to = uriToPath(newUri);
    let dir = false;
    try {
      dir = statSync(from).isDirectory();
    } catch {}
    if (!dir) {
      moves.set(from, to);
      continue;
    }
    const inside: string[] = [];
    scan(from, inside);
    for (const f of inside) moves.set(f, join(to, relative(from, f)));
  }
  const all: string[] = [];
  scan(root, all);
  for (const f of open.keys()) if (!all.includes(f)) all.push(f);
  const changes: Record<string, Json[]> = {};
  for (const f of all) {
    const t = open.get(f)?.text ?? (existsSync(f) ? readFileSync(f, "utf8") : undefined);
    if (t === undefined) continue;
    const newF = moves.get(f) ?? f;
    for (const { spec, at } of specifiers(f, t)) {
      const base = resolve(dirname(f), spec);
      const hit = ["", ".ts", "/index.ts"].find((x) => moves.has(base + x) || existsSync(base + x) && statSync(base + x).isFile());
      if (hit === undefined) continue;
      const target = base + hit;
      const newTarget = moves.get(target) ?? target;
      if (newF === f && newTarget === target) continue;
      // .ts → .ts is the TypeScript extension's (it would make the same edit twice).
      if (!isWf(f) && !isWf(target)) continue;
      const next = specifier(dirname(newF), newTarget, hit);
      if (next !== spec) (changes[pathToUri(f)] ??= []).push({ range: range(t, at, at + spec.length), newText: next });
    }
  }
  return { changes };
}

function handle(msg: Json): void {
  const { id, method, params } = msg;
  switch (method) {
    case "initialize": {
      const o = params.initializationOptions ?? {};
      if (o.wfPath) wfBin = o.wfPath;
      if (o.envPath) envPath = o.envPath;
      if (params.rootUri) root = uriToPath(params.rootUri);
      options = compilerOptions();
      if (!existsSync(envPath)) log(`wingfold-lsp: wf-env.d.ts not found at ${envPath}`);
      reply(id, {
        capabilities: {
          textDocumentSync: 1, // full text on every change
          hoverProvider: true,
          completionProvider: { triggerCharacters: [".", "\"", "'", "/", "<", ":", " "] },
          definitionProvider: true,
          referencesProvider: true,
          documentFormattingProvider: true,
          renameProvider: { prepareProvider: true },
          workspace: {
            fileOperations: {
              willRename: {
                filters: [
                  { scheme: "file", pattern: { glob: "**/*.{wf,ts}", matches: "file" } },
                  { scheme: "file", pattern: { glob: "**/*", matches: "folder" } },
                ],
              },
            },
          },
        },
        serverInfo: { name: "wingfold-lsp", version: "0.1.0" },
      });
      return;
    }
    case "initialized":
      return;
    case "shutdown":
      reply(id, null);
      return;
    case "exit":
      process.exit(0);
      return;
    case "textDocument/didOpen":
    case "textDocument/didChange": {
      const path = uriToPath(params.textDocument.uri);
      const t = method === "textDocument/didOpen" ? params.textDocument.text : params.contentChanges.at(-1).text;
      open.set(path, { text: t, version: params.textDocument.version });
      if (isWf(path)) makeShadow(path, t);
      publishAllSoon();
      return;
    }
    case "textDocument/didClose": {
      const path = uriToPath(params.textDocument.uri);
      open.delete(path);
      diskStamp.delete(path);
      notify("textDocument/publishDiagnostics", { uri: params.textDocument.uri, diagnostics: [] });
      return;
    }
    case "textDocument/hover": {
      const inStyle = cssAt(uriToPath(params.textDocument.uri), params.position);
      if (inStyle) return reply(id, css.doHover(inStyle.doc, params.position, inStyle.sheet));
      const t = target(uriToPath(params.textDocument.uri), params.position);
      const info = t && service.getQuickInfoAtPosition(t.file, t.at);
      if (!t || !info) return reply(id, null);
      const sig = ts.displayPartsToString(info.displayParts);
      const doc = ts.displayPartsToString(info.documentation);
      const loc = location(t.file, info.textSpan.start, info.textSpan.length);
      reply(id, { contents: { kind: "markdown", value: "```ts\n" + sig + "\n```" + (doc ? "\n\n" + doc : "") }, range: loc?.range });
      return;
    }
    case "textDocument/completion": {
      const path = uriToPath(params.textDocument.uri);
      const inStyle = cssAt(path, params.position);
      if (inStyle) {
        const list = css.doComplete(inStyle.doc, params.position, inStyle.sheet);
        // After `.` in a selector: the classes the template uses.
        const before = inStyle.doc.getText().slice(0, inStyle.doc.offsetAt(params.position));
        const dot = /\.[\w-]*$/.test(before);
        const last = Math.max(before.lastIndexOf("{"), before.lastIndexOf("}"), before.lastIndexOf(";"));
        if (dot && (last < 0 || before[last] === "}")) {
          for (const c of markupClasses(open.get(path)!.text, inStyle)) list.items.push({ label: c, kind: 7, detail: "class used in the template" });
        }
        return reply(id, list);
      }
      const classes = classAt(path, params.position);
      if (classes) return reply(id, { isIncomplete: false, items: classes.map((c) => ({ label: c, kind: 7, detail: "class in <style>" })) });
      const t = target(path, params.position);
      const list = t && service.getCompletionsAtPosition(t.file, t.at, { includeCompletionsWithInsertText: true });
      if (!list) return reply(id, { isIncomplete: false, items: [] });
      reply(id, {
        isIncomplete: false,
        items: list.entries
          .filter((e) => !e.name.startsWith("__wf_"))
          .map((e) => ({ label: e.name, kind: KIND[e.kind] ?? 1, sortText: e.sortText, insertText: e.insertText })),
      });
      return;
    }
    case "textDocument/definition": {
      const path = uriToPath(params.textDocument.uri);
      const cls = open.has(path) ? classTokenAt(path, offsetAt(open.get(path)!.text, params.position)) : null;
      if (cls) {
        // From the markup: the selectors that style it; from a selector: itself.
        const doc = open.get(path)!;
        const at = cls.inStyle ? [cls.start] : classPlaces(path, cls.name).style;
        return reply(id, at.map((a) => ({ uri: params.textDocument.uri, range: range(doc.text, a, a + cls.name.length) })));
      }
      const t = target(path, params.position);
      const defs = t && service.getDefinitionAtPosition(t.file, t.at);
      reply(id, defs ? defs.map((d) => location(d.fileName, d.textSpan.start, d.textSpan.length)).filter(Boolean) : null);
      return;
    }
    case "textDocument/references": {
      const rpath = uriToPath(params.textDocument.uri);
      const rcls = open.has(rpath) ? classTokenAt(rpath, offsetAt(open.get(rpath)!.text, params.position)) : null;
      if (rcls) {
        // Where the class is used in the markup (and, as declarations, its selectors).
        const doc = open.get(rpath)!;
        const places = classPlaces(rpath, rcls.name);
        const at = params.context?.includeDeclaration === false ? places.markup : [...places.style, ...places.markup];
        return reply(id, at.map((a) => ({ uri: params.textDocument.uri, range: range(doc.text, a, a + rcls.name.length) })));
      }
      loadProject();
      const t = target(uriToPath(params.textDocument.uri), params.position);
      const refs = t && spread(t.file, t.at, (f, a) => service.findReferences(f, a)?.flatMap((r) => r.references));
      if (!refs) return reply(id, null);
      const seen = new Map<string, Json>();
      for (const r of refs) {
        if (r.fileName === envPath) continue;
        if (params.context?.includeDeclaration === false && r.isDefinition) continue;
        const l = location(r.fileName, r.textSpan.start, r.textSpan.length);
        if (l) seen.set(key(l), l);
      }
      reply(id, [...seen.values()]);
      return;
    }
    case "textDocument/prepareRename": {
      const ppath = uriToPath(params.textDocument.uri);
      const pcls = open.has(ppath) ? classTokenAt(ppath, offsetAt(open.get(ppath)!.text, params.position)) : null;
      if (pcls) return reply(id, { range: range(open.get(ppath)!.text, pcls.start, pcls.end), placeholder: pcls.name });
      const t = target(uriToPath(params.textDocument.uri), params.position);
      const info = t && service.getRenameInfo(t.file, t.at, { allowRenameOfImportPath: false });
      if (!t || !info || !info.canRename) return reply(id, null);
      // A prop key written by Wingfold ("name") stands for the attribute: its text, without quotes.
      const name = info.displayName.replace(/^["']|["']$/g, "");
      const l = exactly(t.file, info.triggerSpan.start, info.triggerSpan.length, name) ?? location(t.file, info.triggerSpan.start, info.triggerSpan.length);
      reply(id, l ? { range: l.range, placeholder: name } : null);
      return;
    }
    case "textDocument/rename": {
      const npath = uriToPath(params.textDocument.uri);
      const ncls = open.has(npath) ? classTokenAt(npath, offsetAt(open.get(npath)!.text, params.position)) : null;
      if (ncls) {
        // Scoped CSS: the selectors and the markup of this component are every place the class appears.
        if (!/^-?[A-Za-z_][\w-]*$/.test(params.newName)) return send({ id, error: { code: -32602, message: `not a valid class name: ${params.newName}` } });
        const doc = open.get(npath)!;
        const places = classPlaces(npath, ncls.name);
        // `class:x` alone also reads the variable `x`: keep reading it (`class:y={x}`).
        const shorthand = (a: number) => doc.text.slice(a - 6, a) === "class:" && !/^\s*=/.test(doc.text.slice(a + ncls.name.length));
        const edits = [...places.style, ...places.markup].map((a) => ({
          range: range(doc.text, a, a + ncls.name.length),
          newText: shorthand(a) ? `${params.newName}={${ncls.name}}` : params.newName,
        }));
        return reply(id, { changes: { [params.textDocument.uri]: edits } });
      }
      loadProject();
      const t = target(uriToPath(params.textDocument.uri), params.position);
      const info = t && service.getRenameInfo(t.file, t.at, { allowRenameOfImportPath: false });
      if (!t || !info || !info.canRename) return reply(id, null);
      const locs = spread(t.file, t.at, (f, a) => service.findRenameLocations(f, a, false, false, { providePrefixAndSuffixTextForRename: true }));
      const old = (text(t.file) ?? "").slice(info.triggerSpan.start, info.triggerSpan.start + info.triggerSpan.length);
      const changes: Record<string, Json[]> = {};
      const seen = new Set<string>();
      for (const l of locs) {
        if (l.fileName === envPath) continue;
        const shadowText = text(l.fileName) ?? "";
        const name = shadowText.slice(l.textSpan.start, l.textSpan.start + l.textSpan.length);
        if (name !== old && name.replace(/^["']|["']$/g, "") !== old) continue;
        const at = exactly(l.fileName, l.textSpan.start, l.textSpan.length, name);
        if (!at || seen.has(key(at))) continue;
        seen.add(key(at));
        (changes[at.uri] ??= []).push({ range: at.range, newText: (l.prefixText ?? "") + params.newName + (l.suffixText ?? "") });
      }
      reply(id, { changes });
      return;
    }
    case "workspace/willRenameFiles":
      reply(id, renameEdits(params.files ?? []));
      return;
    case "textDocument/formatting": {
      const path = uriToPath(params.textDocument.uri);
      const doc = open.get(path);
      if (!doc) return reply(id, null);
      reply(id, format(path, doc.text, params.options ?? {}));
      return;
    }
    default:
      if (id !== undefined) send({ id, error: { code: -32601, message: `unsupported: ${method}` } });
  }
}
