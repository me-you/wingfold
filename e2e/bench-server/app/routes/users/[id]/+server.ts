import type { Ctx } from "@wingfold/kit";

export function GET(ctx: Ctx) {
  return { id: ctx.params.id };
}
