// No framework: each runtime's own server, the upper bound.
const port = Number(process.env.PORT);
const text = { "content-type": "text/plain; charset=utf-8" };
const json = { "content-type": "application/json" };
if (typeof Bun !== "undefined") {
  Bun.serve({
    port,
    routes: {
      "/": () => new Response("Hello, World!", { headers: text }),
      "/json": () => Response.json({ message: "Hello, World!" }),
      "/user/:id": (req) => Response.json({ id: req.params.id }),
      "/echo": { POST: async (req) => Response.json(await req.json()) },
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
    if (u.startsWith("/user/")) return send(res, json, JSON.stringify({ id: u.slice(6) }));
    if (u === "/echo" && req.method === "POST") {
      let b = "";
      req.setEncoding("utf8");
      req.on("data", (c) => (b += c));
      req.on("end", () => send(res, json, JSON.stringify(JSON.parse(b))));
      return;
    }
    res.writeHead(404);
    res.end();
  }).listen(port);
}
console.log("ready");
