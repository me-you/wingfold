import { type Ctx, type Result, error } from "@wingfold/kit";

// Around every request under /users (after app/hooks.ts).
export async function handle(ctx: Ctx, next: () => Promise<Result>): Promise<Result> {
  // Stop before the page's load runs.
  if (ctx.params.id === "999") error(404, "No such user");
  const r = await next();
  r.headers = { ...r.headers, "x-area": "users" };
  return r;
}
