import { Elysia } from "elysia";
import { page } from "./handwritten.mjs";

const html = { "content-type": "text/html; charset=utf-8" };
const onNode = typeof Bun === "undefined";
const app = new Elysia(onNode ? { adapter: (await import("@elysiajs/node")).node() } : {})
  .get("/", () => "Hello, World!")
  .get("/json", () => ({ message: "Hello, World!" }))
  .get("/users/:id", ({ params }) => ({ id: params.id }))
  .get("/page/:id", ({ params, set }) => {
    set.headers["content-type"] = html["content-type"];
    return page(params.id);
  })
  .listen(Number(process.env.PORT));
console.log("ready");
