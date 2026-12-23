// The tables (Drizzle). After a change: npm run db:generate (writes a migration in db/migrations),
// then npm run db:migrate.
import { boolean, pgTable, serial, text, timestamp } from "drizzle-orm/pg-core";

export const todos = pgTable("todos", {
  id: serial().primaryKey(),
  title: text().notNull(),
  done: boolean().notNull().default(false),
  createdAt: timestamp().notNull().defaultNow(),
});

export type Todo = typeof todos.$inferSelect;
