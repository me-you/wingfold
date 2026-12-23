import { endpoint, v } from "@wingfold/kit";

// GET /api/hello?name=Wingfold → { "hello": "Wingfold" }
export const GET = endpoint({ query: v.object({ name: v.string({ max: 50 }).default("world") }) }, (_ctx, { query }) => ({ hello: query.name }));
