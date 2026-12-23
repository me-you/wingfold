// The tables (Drizzle). After a change: npm run db:generate (writes a migration in db/migrations),
// then npm run db:migrate.
import { integer, sqliteTable, text } from "drizzle-orm/sqlite-core";

export const todos = sqliteTable("todos", {
  id: integer().primaryKey({ autoIncrement: true }),
  title: text().notNull(),
  done: integer({ mode: "boolean" }).notNull().default(false),
  createdAt: integer({ mode: "timestamp" }).notNull().$defaultFn(() => new Date()),
});

export type Todo = typeof todos.$inferSelect;
