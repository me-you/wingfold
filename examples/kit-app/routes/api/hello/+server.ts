import { type Ctx, error } from "@wingfold/kit";

export function GET(ctx: Ctx) {
  const name = ctx.query.get("name") ?? "world";
  if (name.length > 20) error(400, "name is too long");
  return { hello: name };
}

export async function POST(ctx: Ctx) {
  const body = (await ctx.json()) as { n: number };
  return { doubled: body.n * 2 };
}
