import type { Ctx } from "@wingfold/kit";

export async function POST(ctx: Ctx) {
  return await ctx.json();
}
