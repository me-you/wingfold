import { Hono } from "hono";
import { page } from "./handwritten.mjs";

const app = new Hono()
  .get("/", (c) => c.text("Hello, World!"))
  .get("/json", (c) => c.json({ message: "Hello, World!" }))
  .get("/users/:id", (c) => c.json({ id: c.req.param("id") }))
  .get("/page/:id", (c) => c.html(page(c.req.param("id"))));
const port = Number(process.env.PORT);
if (typeof Bun !== "undefined") Bun.serve({ port, fetch: app.fetch });
else (await import("@hono/node-server")).serve({ fetch: app.fetch, port });
console.log("ready");
