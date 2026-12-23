// The database (Drizzle over libSQL / SQLite): import { db } from "../lib/db.server.ts" in
// load, actions and +server.ts. A .server.ts file: the browser's code can't import it.
// DATABASE_URL (app/wf.json "env"): file:local.db by default; a Turso URL
// (libsql://….turso.io, with DATABASE_AUTH_TOKEN) works the same.
import { createClient } from "@libsql/client";
import { drizzle } from "drizzle-orm/libsql";
import { env } from "../$env.server.ts";
import * as schema from "./db/schema.ts";

export const client = createClient({ url: env.DATABASE_URL, authToken: env.DATABASE_AUTH_TOKEN });
export const db = drizzle(client, { schema });
export { schema };
