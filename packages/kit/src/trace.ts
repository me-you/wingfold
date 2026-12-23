// `wingfold kit dev`: the server's timeline. Each request to a route is recorded:
// how long app/hooks.ts and each +middleware.ts took (with what they wrapped),
// each `load`, an action, an endpoint, the rendering, the page cache, and the
// values sent after the page (streaming). The record goes out as a
// `Server-Timing` header (the browser's Network panel shows it) and is kept
// (the last 200) for the debug panel: `GET /__wf_dev/timeline?since=<id>`.
//
// Only when the app runs under `wingfold kit dev` (`app.dev`): otherwise no trace
// is made and every `span` is a plain call.

import type { Ctx, Result } from "./core.ts";

export interface Span {
  /** For the Server-Timing header (ASCII). */
  key: string;
  label: string;
  /** Milliseconds from the start of the request. */
  start: number;
  end: number;
  error?: boolean;
}

export interface Trace {
  id: number;
  /** When it came (ms since the epoch). */
  at: number;
  method: string;
  path: string;
  kind: "page" | "data" | "action" | "api";
  status: number;
  /** Until the response's headers (the page itself, without later values). */
  ms: number;
  /** Until its last byte (a streamed page: when the last value went). */
  done: number | null;
  cache: string | null;
  spans: Span[];
  t0: number;
  /** The route's files (for the labels): not sent. */
  files?: { layouts: string[]; load: string | null };
}

const records: Trace[] = [];
let nextId = 1;
const now = () => performance.now();
const round = (n: number) => Math.round(n * 100) / 100;

/** The trace of a request, if it is being recorded. */
export const traceOf = (ctx: Ctx): Trace | undefined => (ctx as { trace?: Trace }).trace;

export function begin(ctx: Ctx, kind: Trace["kind"]): Trace {
  const t: Trace = { id: nextId++, at: Date.now(), method: ctx.method, path: ctx.path + (ctx.query.size ? "?" + ctx.query : ""), kind, status: 0, ms: 0, done: null, cache: null, spans: [], t0: now() };
  (ctx as { trace?: Trace }).trace = t;
  return t;
}

/** Runs `fn`, recorded as a span of the trace (until its promise settles); a plain call without one. */
export function span<T>(t: Trace | undefined, key: string, label: string, fn: () => T): T {
  if (!t) return fn();
  const s: Span = { key, label, start: round(now() - t.t0), end: 0 };
  t.spans.push(s);
  const close = (error: boolean) => {
    s.end = round(now() - t.t0);
    if (error) s.error = true;
  };
  let v: T;
  try {
    v = fn();
  } catch (e) {
    close(true);
    throw e;
  }
  if (v instanceof Promise) {
    return v.then(
      (x) => (close(false), x),
      (e) => {
        close(true);
        throw e;
      },
    ) as T;
  }
  close(false);
  return v;
}

/** The response is ready: the header, the record; a stream is followed to its end. */
export function end(t: Trace, r: Result): Result {
  t.ms = round(now() - t.t0);
  t.status = r.response?.status ?? r.status;
  const h = r.response ? r.response.headers.get("x-wf-cache") : r.headers?.["x-wf-cache"];
  t.cache = h ?? t.cache;
  const timing = [...t.spans.filter((s) => s.end).map((s) => `${s.key};dur=${round(s.end - s.start)}`), `total;dur=${t.ms}`].join(", ");
  records.push(t);
  if (records.length > 200) records.splice(0, records.length - 200);
  if (r.response) {
    const res = new Response(r.response.body, r.response);
    res.headers.set("server-timing", timing);
    t.done = t.ms;
    return { ...r, response: res };
  }
  const out: Result = { ...r, headers: { ...r.headers, "server-timing": timing } };
  if (!r.chunks) {
    t.done = t.ms;
    return out;
  }
  // Each later value as it goes, then the end of the stream.
  const chunks = r.chunks;
  out.chunks = (async function* () {
    // The last chunk closes the page (`</body></html>`, or nothing for NDJSON): not a value.
    let n = 0;
    let last: number | null = null;
    try {
      for await (const c of chunks) {
        if (last !== null) t.spans.push({ key: `value-${n}`, label: `streamed value ${++n}`, start: t.ms, end: last });
        last = round(now() - t.t0);
        yield c;
      }
    } finally {
      t.done = round(now() - t.t0);
    }
  })();
  return out;
}

/** The records after `since` (GET /__wf_dev/timeline). */
export function timeline(since: number): Omit<Trace, "t0">[] {
  return records.filter((t) => t.id > since).map(({ t0: _, files: __, ...rest }) => ({ ...rest, spans: rest.spans.map((s) => ({ ...s })) }));
}
