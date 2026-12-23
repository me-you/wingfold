import type { Ctx } from "@wingfold/kit";

// What app/hooks.ts and routes/api/+middleware.ts put in ctx.locals for this request.
export function GET(ctx: Ctx) {
  return { visitor: ctx.locals.visitor, trail: ctx.locals.trail };
}
