// The tables (Drizzle). After a change: npm run db:generate (writes a migration in db/migrations),
// then npm run db:migrate.
import { boolean, int, mysqlTable, timestamp, varchar } from "drizzle-orm/mysql-core";

export const todos = mysqlTable("todos", {
  id: int().primaryKey().autoincrement(),
  title: varchar({ length: 200 }).notNull(),
  done: boolean().notNull().default(false),
  createdAt: timestamp().notNull().defaultNow(),
});

export type Todo = typeof todos.$inferSelect;
