// No framework: the upper bound on each runtime.
import { page } from "./handwritten.mjs";

const port = Number(process.env.PORT);
const text = { "content-type": "text/plain; charset=utf-8" };
const json = { "content-type": "application/json" };
const html = { "content-type": "text/html; charset=utf-8" };
if (typeof Bun !== "undefined") {
  Bun.serve({
    port,
    routes: {
      "/": () => new Response("Hello, World!", { headers: text }),
      "/json": () => new Response(JSON.stringify({ message: "Hello, World!" }), { headers: json }),
      "/users/:id": (req) => new Response(JSON.stringify({ id: req.params.id }), { headers: json }),
      "/page/:id": (req) => new Response(page(req.params.id), { headers: html }),
    },
    fetch: () => new Response("Not Found", { status: 404 }),
  });
} else {
  const { createServer } = await import("node:http");
  const send = (res, type, body) => {
    res.writeHead(200, { "content-type": type["content-type"], "content-length": Buffer.byteLength(body) });
    res.end(body);
  };
  createServer((req, res) => {
    const u = req.url;
    if (u === "/") return send(res, text, "Hello, World!");
    if (u === "/json") return send(res, json, JSON.stringify({ message: "Hello, World!" }));
    if (u.startsWith("/users/")) return send(res, json, JSON.stringify({ id: u.slice(7) }));
    if (u.startsWith("/page/")) return send(res, html, page(u.slice(6)));
    res.writeHead(404);
    res.end();
  }).listen(port);
}
console.log("ready");
