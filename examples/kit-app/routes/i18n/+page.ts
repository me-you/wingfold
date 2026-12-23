import type { Ctx } from "@wingfold/kit";
import { type Locale, translator } from "../../$i18n.ts";

// Server code (load, actions, endpoints): translator(ctx.locale).
export function load(ctx: Ctx) {
  const { t, d } = translator(ctx.locale as Locale);
  return { heading: t("greeting", { name: "Ada" }), day: d(Date.UTC(2026, 11, 9), { dateStyle: "long", timeZone: "UTC" }) };
}

export function title({ data }: { data: { heading: string } }) {
  return data.heading;
}
