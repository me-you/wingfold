import { Hono } from "hono";

const app = new Hono()
  .get("/", (c) => c.text("Hello, World!"))
  .get("/json", (c) => c.json({ message: "Hello, World!" }))
  .get("/user/:id", (c) => c.json({ id: c.req.param("id") }))
  .post("/echo", async (c) => c.json(await c.req.json()));
const port = Number(process.env.PORT);
if (typeof Bun !== "undefined") Bun.serve({ port, fetch: app.fetch });
else (await import("@hono/node-server")).serve({ fetch: app.fetch, port });
console.log("ready");
