// The database (Drizzle over PostgreSQL, with postgres.js): import { db } from "../lib/db.server.ts"
// in load, actions and +server.ts. A .server.ts file: the browser's code can't import it.
// DATABASE_URL (app/wf.json "env"): postgres://user:password@host:5432/database.
import postgres from "postgres";
import { drizzle } from "drizzle-orm/postgres-js";
import { env } from "../$env.server.ts";
import * as schema from "./db/schema.ts";

export const client = postgres(env.DATABASE_URL);
export const db = drizzle(client, { schema });
export { schema };
