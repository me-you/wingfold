// The database (Prisma over MySQL, with the mariadb driver, which works with MySQL too):
// import { db } from "../lib/db.server.ts" in load, actions and +server.ts. A .server.ts file:
// the browser's code can't import it.
// DATABASE_URL (app/wf.json "env"): mysql://user:password@host:3306/database.
// (allowPublicKeyRetrieval=true in the default: for a database on this computer, without TLS. Use TLS elsewhere.)
import { PrismaMariaDb } from "@prisma/adapter-mariadb";
import { env } from "../$env.server.ts";
import { PrismaClient } from "./generated/prisma/client.ts";

export const db = new PrismaClient({ adapter: new PrismaMariaDb(env.DATABASE_URL) });
export type { Todo } from "./generated/prisma/client.ts";
