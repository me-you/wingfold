import { type Ctx, type Result, error, securityHeaders, sequence } from "@wingfold/kit";

// What ctx.locals holds, for every handler (typed).
declare global {
  namespace WF {
    interface Locals {
      visitor?: string;
      trail?: string[];
    }
  }
}

// Around every page, data and API request (not static files).
async function app(ctx: Ctx, next: () => Promise<Result>): Promise<Result> {
  // Values for the loads and endpoints of this request.
  ctx.locals.visitor = ctx.cookies.get("name") ?? "Guest";
  ctx.locals.trail = ["hooks"];
  // Stop a request before any load runs.
  if (ctx.path.startsWith("/admin")) error(403, "Admins only");
  const r = await next();
  // Change the response on the way out.
  r.headers = { ...r.headers, "x-handled-by": "hooks.ts" };
  return r;
}

export const handle = sequence(securityHeaders(), app);
