// The database (Prisma over PostgreSQL, with node-postgres): import { db } from "../lib/db.server.ts"
// in load, actions and +server.ts. A .server.ts file: the browser's code can't import it.
// DATABASE_URL (app/wf.json "env"): postgres://user:password@host:5432/database.
import { PrismaPg } from "@prisma/adapter-pg";
import { env } from "../$env.server.ts";
import { PrismaClient } from "./generated/prisma/client.ts";

export const db = new PrismaClient({ adapter: new PrismaPg({ connectionString: env.DATABASE_URL }) });
export type { Todo } from "./generated/prisma/client.ts";
