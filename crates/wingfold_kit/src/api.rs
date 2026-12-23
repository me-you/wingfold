//! `app/$api.ts`: typed calls to the app's endpoints from the browser, and
//! typed connections to its WebSockets, written by `wingfold kit build` (and
//! `wingfold kit dev`) from `routes/**/+server.ts` and `routes/**/+socket.ts`.
//!
//! ```ts
//! import { api, socket, ApiError } from "../$api.ts";
//! const user = await api("/api/users/:id").GET({ params: { id: 1 } });
//! const chat = socket("/chat/:room").connect({ params: { room: "general" } });
//! ```

use std::path::{Path, PathBuf};

fn find(dir: &Path, base: &Path, name: &str, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            find(&p, base, name, out);
        } else if p.file_name().is_some_and(|n| n == name) {
            out.push(p.strip_prefix(base).unwrap().to_path_buf());
        }
    }
}

pub(crate) const RUNTIME: &str = r#"
/** An endpoint answered with a status other than 2xx. */
export class ApiError extends Error {
  status: number;
  /** The body, parsed when it is JSON (`{ error: "invalid", where, issues }` for invalid input). */
  body: unknown;
  constructor(status: number, body: unknown) {
    super(`${status} ${typeof body === "string" ? body : JSON.stringify(body)}`);
    this.status = status;
    this.body = body;
  }
}

type Args = { params?: Record<string, unknown>; query?: Record<string, unknown>; body?: unknown };

/** `/api/users/:id` + params and query → the URL. */
function urlOf(path: string, args: Args): string {
  let url = path.replace(/:(\w+)/g, (_, name: string) => {
    const v = args.params?.[name];
    if (v === undefined) throw new TypeError(`${path}: params.${name} is missing`);
    return encodeURIComponent(String(v));
  });
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(args.query ?? {})) {
    if (v === undefined) continue;
    for (const x of Array.isArray(v) ? v : [v]) q.append(k, String(x));
  }
  if (q.size) url += "?" + q;
  return url;
}

async function send(path: string, method: string, args: Args = {}): Promise<unknown> {
  const url = urlOf(path, args);
  const init: RequestInit = { method, headers: { accept: "application/json" }, credentials: "same-origin" };
  if (args.body instanceof FormData) init.body = args.body;
  else if (args.body !== undefined) {
    init.body = JSON.stringify(args.body);
    (init.headers as Record<string, string>)["content-type"] = "application/json";
  }
  const res = await fetch(url, init);
  const type = res.headers.get("content-type") ?? "";
  const body = res.status === 204 || method === "HEAD" ? undefined : type.includes("json") ? await res.json() : type.startsWith("text/") ? await res.text() : new Uint8Array(await res.arrayBuffer());
  if (!res.ok) throw new ApiError(res.status, body);
  return body;
}

/** The endpoint at `path` (as in routes/, `:id` for `[id]`): its methods as typed calls. */
export function api<P extends keyof Routes & string>(path: P): ApiMethods<Routes[P], P> {
  return new Proxy({}, { get: (_, method) => (args?: Args) => send(path, String(method), args) }) as ApiMethods<Routes[P], P>;
}
"#;

pub(crate) const SOCKET_RUNTIME: &str = r#"
/** The WebSocket at `path` (its +socket.ts): connect, then send and receive typed messages (JSON). */
export function socket<P extends keyof Sockets & string>(path: P): SocketConnect<Sockets[P], P> {
  return { connect: (args: Args = {}) => live(urlOf(path, args)) } as SocketConnect<Sockets[P], P>;
}

function live(path: string): LiveSocket<unknown, unknown> {
  const url = new URL(path, location.href);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(url);
  ws.binaryType = "arraybuffer";
  const waiting: (string | BufferSource)[] = [];
  const listeners = new Set<(v: unknown) => void>();
  const opened = new Promise<void>((ok, fail) => {
    ws.addEventListener("open", () => {
      for (const m of waiting.splice(0)) ws.send(m);
      ok();
    });
    ws.addEventListener("error", () => fail(new Error(`${path}: cannot connect the WebSocket`)));
  });
  opened.catch(() => {});
  ws.addEventListener("message", (e) => {
    let v: unknown = e.data;
    if (typeof v === "string") {
      try {
        v = JSON.parse(v);
      } catch {}
    } else v = new Uint8Array(v as ArrayBuffer);
    for (const f of listeners) f(v);
  });
  return {
    ws,
    opened,
    send(v) {
      const m = v instanceof Uint8Array ? (v as BufferSource) : JSON.stringify(v);
      if (ws.readyState === WebSocket.OPEN) ws.send(m);
      else waiting.push(m);
    },
    on(f) {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    close: (code, reason) => ws.close(code, reason),
  };
}
"#;

/// Writes `app/$api.ts` if the endpoints changed (not otherwise: `wingfold kit dev` watches app/).
/// No endpoints or sockets: no file (and an old one is removed).
pub fn write(app: &Path, route_path: impl Fn(&Path) -> String) -> Result<(), String> {
    let mut files = Vec::new();
    find(&app.join("routes"), app, "+server.ts", &mut files);
    let mut sockets = Vec::new();
    find(&app.join("routes"), app, "+socket.ts", &mut sockets);
    let target = app.join("$api.ts");
    if files.is_empty() && sockets.is_empty() {
        if target.exists() {
            let old = std::fs::read_to_string(&target).unwrap_or_default();
            if old.starts_with("// Written by `wingfold kit build`") {
                let _ = std::fs::remove_file(&target);
            }
        }
        return Ok(());
    }
    let entries = |files: &[PathBuf], suffix: &str| -> String {
        let mut out = String::new();
        for f in files {
            let dir = f
                .parent()
                .unwrap()
                .strip_prefix("routes")
                .unwrap_or(Path::new(""));
            let spec = f.to_string_lossy().replace('\\', "/");
            let spec = spec.trim_end_matches(".ts");
            out.push_str(&format!(
                "  {}: typeof import(\"./{spec}\"){suffix};\n",
                serde_json::to_string(&route_path(dir)).unwrap()
            ));
        }
        out
    };
    let routes = entries(&files, "");
    let (imports, socket_types, socket_runtime) = if sockets.is_empty() {
        ("ApiMethods", String::new(), "")
    } else {
        (
            "ApiMethods, LiveSocket, SocketConnect",
            format!(
                "\n/** Path → its +socket.ts. */\nexport type Sockets = {{\n{}}};\n",
                entries(&sockets, ".default")
            ),
            SOCKET_RUNTIME,
        )
    };
    let text = format!(
        "// Written by `wingfold kit build` from app/routes/**/+server.ts and +socket.ts: typed calls to this\n// app's endpoints from the browser. Do not edit: it is written again on each build.\n\nimport type {{ {imports} }} from \"@wingfold/kit\";\n\n/** Path (as the server matches it) → its +server.ts. */\nexport type Routes = {{\n{routes}}};\n{socket_types}{RUNTIME}{socket_runtime}"
    );
    if std::fs::read_to_string(&target).ok().as_deref() != Some(text.as_str()) {
        crate::replace_file(&target, &text)?;
    }
    Ok(())
}
