// Cloudflare Workers: a fetch handler over the generated matcher. Client
// files (/_wf/...) are served by Workers Static Assets from the built
// `client` directory before the Worker runs.

import type { App, Ctx, Route } from "./core.ts";
import { handler as fetchHandler, send } from "./fetch.ts";
import { accept } from "./socket.ts";
// The bindings (vars, secrets) at module scope: app/$env.server.ts reads them when the app's modules load.
import { env as bindings } from "cloudflare:workers";

(globalThis as { __wf_env?: Record<string, unknown> }).__wf_env ??= bindings as Record<string, unknown>;

interface CfSocket {
  accept(): void;
  send(d: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  addEventListener(type: "message", f: (e: { data: string | ArrayBuffer }) => void): void;
  addEventListener(type: "close", f: (e: { code: number; reason: string }) => void): void;
}
declare const WebSocketPair: { new (): { 0: CfSocket; 1: CfSocket } };

/** A WebSocket request: accepted (the Worker keeps the server end), or the answer instead. */
async function upgrade(app: App, route: Route, ctx: Ctx): Promise<Response> {
  const r = await accept(app, route, ctx);
  if (!("open" in r)) return send(r);
  const pair = new WebSocketPair();
  const [client, server] = [pair[0], pair[1]];
  server.accept();
  server.addEventListener("message", (e) => r.message(typeof e.data === "string" ? e.data : new Uint8Array(e.data)));
  server.addEventListener("close", (e) => {
    r.close(e.code, e.reason);
    // Closing back completes the handshake (the runtime does not do it for us).
    try {
      server.close(e.code === 1005 ? 1000 : e.code, e.reason);
    } catch {}
  });
  r.open({ send: (d) => server.send(d), close: (code, reason) => server.close(code, reason) });
  return new Response(null, { status: 101, webSocket: client } as ResponseInit);
}

export function handler(app: App) {
  return fetchHandler(app, upgrade);
}
