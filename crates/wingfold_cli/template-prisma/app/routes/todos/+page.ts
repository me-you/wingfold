// A page backed by the database: load reads it, the actions write it.
import { type Ctx, fail } from "@wingfold/kit";
import { db } from "../../lib/db.server.ts";

export async function load(ctx: Ctx) {
  ctx.setHeaders({ "cache-control": "no-store" });
  return { todos: await db.todo.findMany({ orderBy: { id: "desc" } }) };
}

export function title() {
  return "To do";
}

export const actions = {
  // <form method="post">: one todo.
  async default(ctx: Ctx) {
    const title = String((await ctx.form()).get("title") ?? "").trim();
    if (!title) return fail(400, { missing: true });
    if (title.length > 200) return fail(400, { tooLong: true, title });
    const row = await db.todo.create({ data: { title } });
    return { added: row.id };
  },
  // <button formaction="?/toggle" name="id" value={id}>
  async toggle(ctx: Ctx) {
    const id = Number((await ctx.form()).get("id"));
    const row = await db.todo.findUnique({ where: { id } });
    if (row) await db.todo.update({ where: { id }, data: { done: !row.done } });
  },
  async remove(ctx: Ctx) {
    const id = Number((await ctx.form()).get("id"));
    await db.todo.deleteMany({ where: { id } });
  },
};
