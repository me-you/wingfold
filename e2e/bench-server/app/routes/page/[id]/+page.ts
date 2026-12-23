import type { Ctx } from "@wingfold/kit";
import { pageData } from "../../../data.ts";

export function load(ctx: Ctx) {
  return pageData(ctx.params.id);
}
