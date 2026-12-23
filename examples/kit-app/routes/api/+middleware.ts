import { type Ctx, type Handle, cors, sequence } from "@wingfold/kit";

// Records the order the handles ran in (hooks.ts first).
const trail: Handle = (ctx: Ctx, next) => {
  (ctx.locals.trail as string[] | undefined)?.push("api");
  return next();
};

// CORS for every endpoint under /api (the preflight is answered there), then the trail.
export const handle = sequence(cors({ methods: ["GET", "POST"] }), trail);
