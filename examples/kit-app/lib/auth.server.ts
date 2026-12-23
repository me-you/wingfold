import { derive, error } from "@wingfold/kit";

export interface User {
  name: string;
}

// Adds a typed `ctx.locals.user` for the handlers that `use` it (server only: *.server.ts).
export const auth = derive((ctx) => {
  const name = ctx.cookies.get("name");
  if (!name) error(401, "Login required");
  return { user: { name } satisfies User };
});
