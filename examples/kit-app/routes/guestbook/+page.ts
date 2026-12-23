import { type Ctx, error, fail, redirect } from "@wingfold/kit";

export interface Entry {
  name: string;
  message: string;
}

// Kept in memory: a demo, not a database.
const entries: Entry[] = [{ name: "Ada", message: "Nice to meet you" }];

export function load(ctx: Ctx) {
  ctx.setHeaders({ "cache-control": "no-store" });
  return { entries: entries.slice(), name: ctx.cookies.get("name") ?? "" };
}

export function title() {
  return "Guestbook | Wingfold demo";
}

export function meta({ data }: { data: { entries: Entry[] } }) {
  return { description: `${data.entries.length} entries`, "og:title": "Guestbook" };
}

export const actions = {
  // <form method="post">: one entry. The name is remembered in a cookie.
  async default(ctx: Ctx) {
    const f = await ctx.form();
    const name = String(f.get("name") ?? "").trim();
    const message = String(f.get("message") ?? "").trim();
    if (!name || !message) return fail(400, { missing: !name ? "name" : "message", name, message });
    entries.push({ name, message });
    ctx.cookies.set("name", name, { maxAge: 60 * 60 * 24 * 30 });
    return { added: entries.length };
  },
  // Only for the owner: error(...) shows the error page (in place when the router is running).
  lock() {
    error(403, "Only admins can lock the guestbook");
  },
  // <button formaction="?/clear">: everything gone, back to the top page.
  clear(ctx: Ctx) {
    entries.length = 0;
    ctx.cookies.delete("name");
    redirect(303, "/");
  },
};
