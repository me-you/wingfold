// The database (Prisma over libSQL / SQLite): import { db } from "../lib/db.server.ts" in
// load, actions and +server.ts. A .server.ts file: the browser's code can't import it.
// DATABASE_URL (app/wf.json "env"): file:local.db by default; a Turso URL
// (libsql://….turso.io, with DATABASE_AUTH_TOKEN) works the same.
import { PrismaLibSql } from "@prisma/adapter-libsql";
import { env } from "../$env.server.ts";
import { PrismaClient } from "./generated/prisma/client.ts";

export const db = new PrismaClient({
  adapter: new PrismaLibSql({ url: env.DATABASE_URL, authToken: env.DATABASE_AUTH_TOKEN }),
});
export type { Todo } from "./generated/prisma/client.ts";
