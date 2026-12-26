// The command line of the app's commands: `node dist/server/run.js <name> [--argument value …]`
// (Node.js, Bun and Deno; `wingfold kit run` starts it too).
//
// Exit code: 0 done, 1 the command failed, 2 wrong arguments or no such command,
// 130 / 143 stopped by Ctrl+C / SIGTERM.

import process from "node:process";
import { type Commands, UsageError, checkArgs, helpText, listText, loadCommand, parseArgs } from "./commands.ts";

/** How long a command has to stop after the first signal. */
const GRACE = 10_000;

/** Ends the process once what was written is out (process.exit alone cuts off a pipe). */
async function exit(code: number): Promise<never> {
  // (`wingfold kit run` of an app on Workers: Wrangler's process, bindings.ts.)
  await (globalThis as { __wf_end?: () => Promise<void> }).__wf_end?.().catch(() => {});
  for (const s of [process.stdout, process.stderr]) await new Promise<void>((done) => s.write("", () => done()));
  process.exit(code);
}

export async function main(commands: Commands, timezone: string): Promise<void> {
  const [name, ...argv] = process.argv.slice(2);
  if (name === undefined || name === "--help" || name === "-h") {
    console.log(listText(commands, timezone));
    return exit(0);
  }
  if (name === "--check-schedules") return checkSchedules(commands);

  const stop = new AbortController();
  let stopped = 0;
  let first = 0;
  const signals = { SIGINT: 130, SIGTERM: 143 } as const;
  for (const [signal, code] of Object.entries(signals)) {
    process.on(signal, () => {
      // Ctrl+C reaches the whole process group, and whoever started this may pass it on as well: once.
      if (stopped) {
        if (Date.now() - first > 500) process.exit(stopped);
        return;
      }
      stopped = code;
      first = Date.now();
      stop.abort(new Error(`stopped by ${signal}`));
      setTimeout(() => process.exit(code), GRACE);
    });
  }
  const due = process.env.WF_SCHEDULED_AT;
  try {
    const run = await loadCommand(commands, name);
    if (argv.includes("--help") || argv.includes("-h")) {
      console.log(helpText(name, commands[name], run, timezone));
      return exit(0);
    }
    const args = await checkArgs(run, parseArgs(argv, run["~args"]));
    await run({ args, signal: stop.signal, scheduledAt: due ? new Date(due) : undefined });
  } catch (e) {
    if (e instanceof UsageError) {
      console.error(`${name}: ${e.message}`);
      if (!Object.hasOwn(commands, name)) console.error(`\n${listText(commands, timezone)}`);
      return exit(2);
    }
    // Stopping by throwing (`signal.throwIfAborted()`, an aborted fetch) is not a failure to report.
    if (!stopped) {
      console.error(e);
      return exit(1);
    }
  }
  // Open connections (a database pool) would keep the process alive.
  return exit(stopped);
}

/** For cron.js, when it starts: every command with a schedule loads, and runs without arguments. */
async function checkSchedules(commands: Commands): Promise<void> {
  let failed = false;
  for (const [name, c] of Object.entries(commands)) {
    if (!c.schedule) continue;
    try {
      await checkArgs(await loadCommand(commands, name), {});
    } catch (e) {
      failed = true;
      console.error(`${name}: a command with a schedule runs without arguments:`, e instanceof UsageError ? e.message : e);
    }
  }
  return exit(failed ? 2 : 0);
}
