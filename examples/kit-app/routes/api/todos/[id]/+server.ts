import { endpoint, error, v } from "@wingfold/kit";
import { auth } from "../../../../lib/auth.server.ts";
import { TodoOut, todos } from "../../../../lib/todos.server.ts";

const Params = v.object({ id: v.int({ min: 1 }) });

export const GET = endpoint({ params: Params, response: TodoOut, doc: { summary: "One todo", tags: ["todos"], responses: { 404: "Not found" } } }, (_ctx, { params }) => todos.find((t) => t.id === params.id) ?? error(404, "Not found"));

// PATCH: only the owner may change it.
export const PATCH = endpoint({ use: [auth], params: Params, body: v.object({ done: v.boolean() }) }, (ctx, { params, body }) => {
  const t = todos.find((t) => t.id === params.id) ?? error(404, "Not found");
  if (t.owner !== ctx.locals.user.name) error(403, "You can change only your own items");
  t.done = body.done;
  return t;
});
