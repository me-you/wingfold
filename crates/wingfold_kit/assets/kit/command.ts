// `command()`: a command of the app (app/commands/<name>.ts), run without the server by
// `wingfold kit run app <name>`, by `node dist/server/run.js <name>`, or on its `schedule`.
//
//   export const description = "Delete old sessions";
//   export const schedule = "0 3 * * *";
//   export const run = command({ days: v.int({ min: 1 }).default(30) }, async ({ args }) => { … });
//
// Only what an app's module needs is here: what runs commands is in commands.ts, and only in the
// build of an app that has some.

import { type Infer, type ObjectOf, type Schema, type StandardSchemaV1, v } from "./validate.ts";

type Shape = Record<string, Schema<unknown, unknown>>;

/** What a command's `run` gets. */
export interface RunInfo<A = Record<string, never>> {
  /** The checked arguments. */
  args: A;
  /** Aborted on Ctrl+C and SIGTERM: stop soon (the process ends 10 seconds later). */
  signal: AbortSignal;
  /** The time it was due, for a run by `schedule`; undefined when started by hand. */
  scheduledAt: Date | undefined;
}

/** The arguments of a `v` shape, or of any Standard Schema of an object. */
export type ArgsOf<S> = S extends StandardSchemaV1 ? Infer<S> : S extends Shape ? ObjectOf<S> : never;

export interface Command<A = unknown> {
  (info: RunInfo<A>): unknown;
  /** The schema of its arguments. */
  readonly "~args"?: StandardSchemaV1;
}

/**
 * A command with arguments: `--days 30 --dry-run` arrive as `{ days: 30, dryRun: true }`, checked and typed.
 * (Without arguments a plain `export async function run({ signal }: RunInfo) { … }` does.)
 */
export function command<const S extends Shape | StandardSchemaV1>(args: S, fn: (info: RunInfo<ArgsOf<S>>) => unknown): Command<ArgsOf<S>> {
  const schema = "~standard" in args ? (args as StandardSchemaV1) : v.object(args as Shape, { strict: true });
  return Object.assign((info: RunInfo<ArgsOf<S>>) => fn(info), { "~args": schema });
}
