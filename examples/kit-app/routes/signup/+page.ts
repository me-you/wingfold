import { type FormInvalid, action, v } from "@wingfold/kit";

const Signup = v.object({
  name: v.string({ min: 2, max: 20 }),
  email: v.string({ email: true }),
  age: v.int({ min: 13, max: 120 }),
  plan: v.enum(["free", "pro"]),
  agree: v.boolean().refine((b) => b, "Please accept the terms"),
});

export const actions = {
  // Invalid input: fail(400, { invalid, issues, errors, values }) for the page's `form`.
  default: action({ form: Signup }, (ctx, s) => {
    ctx.cookies.set("name", s.name, { maxAge: 60 * 60 });
    return { welcome: `Welcome, ${s.name} (${s.age}, ${s.plan})` };
  }),
};

export type Form = { welcome: string } | FormInvalid;
