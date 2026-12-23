import { type Ctx, error, redirect } from "@wingfold/kit";

export function load(ctx: Ctx) {
  const id = ctx.params.id;
  if (id === "0") redirect(303, "/users/1");
  if (!/^\d+$/.test(id)) error(404, `No user "${id}"`);
  return { id: Number(id) };
}

export function title({ params }: { params: { id: string } }) {
  return `User ${params.id} | Wingfold demo`;
}

// Structured data for search engines: <script type="application/ld+json">.
export function jsonld({ data }: { data: { id: number } }) {
  return { "@context": "https://schema.org", "@type": "Person", identifier: data.id, name: `User ${data.id}` };
}

// An external script this page needs (added once, also when arriving by navigation).
export function scripts() {
  return [{ src: "https://cdn.example.com/profile-card.js", async: true }];
}
