// An async load: while it runs, Node sends 103 Early Hints for the page's JS and .wasm.
import type { Ctx } from "@wingfold/kit";

export async function load(ctx: Ctx) {
  await new Promise((r) => setTimeout(r, Number(ctx.query.get("delay") ?? 30)));
  return { season: "Winter 2026" };
}

export function title({ data }: { data: { season: string } }) {
  return `Scores (${data.season}) | Wingfold demo`;
}

export function links() {
  return [{ rel: "canonical", href: "https://example.com/scores" }];
}
