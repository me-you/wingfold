import { endpoint, rateLimit, v } from "@wingfold/kit";
import { auth } from "../../../lib/auth.server.ts";
import { NewTodo, TodoOut, nextId, todos } from "../../../lib/todos.server.ts";
import { env } from "../../../$env.server.ts";

// GET /api/todos?done=true&limit=10 — the query is checked (and its strings read as a boolean / a number).
export const GET = endpoint(
  {
    query: v.object({ done: v.boolean().optional(), limit: v.int({ min: 1, max: 100 }).default(env.TODO_LIMIT) }),
    // For the OpenAPI document (/openapi.json, Swagger UI at /api-docs).
    response: v.array(TodoOut),
    doc: { summary: "List todos", tags: ["todos"] },
  },
  (_ctx, { query }) => todos.filter((t) => query.done === undefined || t.done === query.done).slice(0, query.limit),
);

// POST /api/todos — only for a signed-in user (auth adds ctx.locals.user), at most 5 a minute per user.
export const POST = endpoint({ use: [auth, rateLimit({ max: 5, key: (ctx) => (ctx.locals.user as { name: string }).name })], body: NewTodo, response: TodoOut, doc: { summary: "Add a todo", tags: ["todos"], responses: { 401: "Not logged in", 429: "Too many requests" } } }, (ctx, { body }) => {
  const todo = { ...body, id: nextId(), done: false, owner: ctx.locals.user.name, created: new Date() };
  todos.push(todo);
  return todo;
});
