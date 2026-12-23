import { endpoint } from "@wingfold/kit";
import { login } from "../../../lib/session.server.ts";

// Only with a session: ctx.locals.user (typed), else 401.
export const GET = endpoint({ use: [login.required()] }, (ctx) => ({ id: ctx.locals.user.id, name: ctx.locals.user.name }));
