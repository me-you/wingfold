import type { Ctx } from "@wingfold/kit";
import { env } from "../$env.ts";

export function load(_ctx: Ctx) {
  return { site: env.PUBLIC_SITE_NAME };
}

export function title() {
  return env.PUBLIC_SITE_NAME;
}
