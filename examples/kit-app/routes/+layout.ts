import type { Ctx } from "@wingfold/kit";
import { env } from "../$env.ts";

export function load(ctx: Ctx) {
  return { site: env.PUBLIC_SITE_NAME, name: ctx.cookies.get("name") ?? null };
}

export function title() {
  return "Wingfold demo";
}

export function meta() {
  return { description: "The Wingfold demo app", "og:site_name": "Wingfold demo" };
}

export function links() {
  return [{ rel: "icon", href: "/favicon.svg", type: "image/svg+xml" }];
}
