import type { Ctx } from "@wingfold/kit";

export function load(_ctx: Ctx) {
  return { items: ["Page: app/routes/+page.wf", "Data: app/routes/+page.ts", "API: app/routes/api/hello/+server.ts"] };
}
