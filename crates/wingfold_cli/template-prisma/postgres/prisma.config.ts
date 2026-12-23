// The Prisma CLI: npm run db:migrate (prisma migrate dev), db:deploy (prisma migrate deploy), db:studio.
// The app itself reads DATABASE_URL through app/wf.json "env" (with the same default).
import { defineConfig } from "prisma/config";

export default defineConfig({
  schema: "prisma/schema.prisma",
  migrations: { path: "prisma/migrations" },
  datasource: { url: process.env.DATABASE_URL ?? "postgres://postgres:postgres@localhost:5432/app" },
});
