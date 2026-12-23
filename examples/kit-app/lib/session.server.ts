import { type Session, hashPassword, session, v, verifyPassword } from "@wingfold/kit";
import { env } from "../$env.server.ts";

export interface User {
  id: number;
  name: string;
}

declare global {
  namespace WF {
    interface Locals {
      session?: Session<User>;
      user?: User;
    }
  }
}

// The signed-in user, encrypted in a cookie. The secret: SESSION_SECRET (app/wf.json "env"; the default is for the demo only).
export const login = session<User>({
  secret: env.SESSION_SECRET,
  maxAge: 60 * 60 * 24,
  schema: v.object({ id: v.int(), name: v.string() }),
});

// A demo account (a database in a real app). Fewer rounds than the default so the demo stays quick.
let ada: Promise<string> | null = null;
export async function check(name: string, password: string): Promise<User | null> {
  ada ??= hashPassword("lovelace", 20_000);
  return name === "ada" && (await verifyPassword(password, await ada)) ? { id: 1, name: "ada" } : null;
}
