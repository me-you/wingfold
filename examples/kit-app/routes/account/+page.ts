import { type Ctx, action, fail, v } from "@wingfold/kit";
import { check } from "../../lib/session.server.ts";

export function load(ctx: Ctx) {
  return { user: ctx.locals.session?.data ?? null };
}

export const actions = {
  login: action({ form: v.object({ name: v.string({ min: 1 }), password: v.string({ min: 1 }) }) }, async (ctx, f) => {
    const user = await check(f.name, f.password);
    if (!user) return fail(400, { wrong: true });
    ctx.locals.session!.set(user);
    return { ok: true };
  }),
  logout(ctx: Ctx) {
    ctx.locals.session!.destroy();
    return { ok: true };
  },
};
