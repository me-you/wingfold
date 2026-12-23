// Written by `wingfold kit build` from app/wf.json "env". Do not edit: it is written again on each build.
// The server's values, read from the environment when the server starts and checked
// (a missing or wrong one stops it, with the list). Server only: the browser never gets this file.

import { readEnv } from "@wingfold/kit";

export const env = readEnv<{
  readonly SESSION_SECRET: string;
  readonly TODO_LIMIT: number;
}>({
  SESSION_SECRET: {"default":"dev-only-secret-change-me-0123456789abcdef","min":32},
  TODO_LIMIT: {"default":20,"max":100,"min":1,"type":"int"},
});
