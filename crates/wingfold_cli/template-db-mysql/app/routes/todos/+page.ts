// A page backed by the database: load reads it, the actions write it.
import { type Ctx, fail } from "@wingfold/kit";
import { desc, eq, not } from "drizzle-orm";
import { db, schema } from "../../lib/db.server.ts";

const { todos } = schema;

export async function load(ctx: Ctx) {
  ctx.setHeaders({ "cache-control": "no-store" });
  return { todos: await db.select().from(todos).orderBy(desc(todos.id)) };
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
    // MySQL has no RETURNING: $returningId() gives the new id.
    const [row] = await db.insert(todos).values({ title }).$returningId();
    return { added: row.id };
  },
  // <button formaction="?/toggle" name="id" value={id}>
  async toggle(ctx: Ctx) {
    const id = Number((await ctx.form()).get("id"));
    await db.update(todos).set({ done: not(todos.done) }).where(eq(todos.id, id));
  },
  async remove(ctx: Ctx) {
    const id = Number((await ctx.form()).get("id"));
    await db.delete(todos).where(eq(todos.id, id));
  },
};
