// drizzle-kit: npm run db:generate (migrations from app/lib/db/schema.ts), npm run db:migrate.
import { defineConfig } from "drizzle-kit";

export default defineConfig({
  dialect: "mysql",
  schema: "./app/lib/db/schema.ts",
  out: "./db/migrations",
  dbCredentials: { url: process.env.DATABASE_URL ?? "mysql://root:root@localhost:3306/app?allowPublicKeyRetrieval=true" },
});
