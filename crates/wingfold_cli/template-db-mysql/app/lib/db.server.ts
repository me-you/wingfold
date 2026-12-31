// The database (Drizzle over MySQL, with mysql2): import { db } from "../lib/db.server.ts"
// in load, actions and +server.ts. A .server.ts file: the browser's code can't import it.
// DATABASE_URL (app/wf.json "env"): mysql://user:password@host:3306/database.
// (allowPublicKeyRetrieval=true in the default: for a database on this computer, without TLS. Use TLS elsewhere.)
import mysql from "mysql2/promise";
import { drizzle } from "drizzle-orm/mysql2";
import { env } from "../$env.server.ts";
import * as schema from "./db/schema.ts";

export const client = mysql.createPool({ uri: env.DATABASE_URL });
export const db = drizzle(client, { schema, mode: "default" });
export { schema };
