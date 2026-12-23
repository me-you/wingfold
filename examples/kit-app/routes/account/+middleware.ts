import { login } from "../../lib/session.server.ts";

// Every request under /account gets ctx.locals.session.
export const handle = login;
