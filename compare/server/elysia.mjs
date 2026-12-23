import { Elysia } from "elysia";

const onNode = typeof Bun === "undefined";
new Elysia(onNode ? { adapter: (await import("@elysiajs/node")).node() } : {})
  .get("/", () => "Hello, World!")
  .get("/json", () => ({ message: "Hello, World!" }))
  .get("/user/:id", ({ params }) => ({ id: params.id }))
  .post("/echo", ({ body }) => body)
  .listen(Number(process.env.PORT));
console.log("ready");
