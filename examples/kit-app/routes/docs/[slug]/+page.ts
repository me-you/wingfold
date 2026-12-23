import { type Ctx, error } from "@wingfold/kit";

const DOCS: Record<string, string> = {
  intro: "Introduction",
  routing: "Routing",
};

// One file per entry: /docs/intro, /docs/routing. Other slugs are rendered on request.
export const prerender = true;

export function entries() {
  return Object.keys(DOCS).map((slug) => ({ slug }));
}

export function load(ctx: Ctx) {
  const name = DOCS[ctx.params.slug];
  if (!name) error(404, `No page "${ctx.params.slug}"`);
  return { slug: ctx.params.slug, name };
}

export function title({ data }: { data: { name: string } }) {
  return `${data.name} | Wingfold demo`;
}
