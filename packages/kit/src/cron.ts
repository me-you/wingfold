// `node dist/server/cron.js`: runs the commands that have a `schedule`, each in a process of its own
// (dist/server/run.js), so one that crashes or leaks leaves the others alone. Start one of these,
// next to the web servers: they do not run schedules, or every copy of them would.

import { type ChildProcess, spawn } from "node:child_process";
import process from "node:process";
import type { Commands } from "./commands.ts";
import { matcher, minuteOf } from "./schedule.ts";

const log = (name: string, text: string) => console.log(`${new Date().toISOString()} ${name}: ${text}`);

export async function serve(commands: Commands, timezone: string, script: string): Promise<void> {
  const jobs = Object.entries(commands).flatMap(([name, c]) => (c.schedule ? [{ name, schedule: c.schedule, due: matcher(c.schedule, timezone) }] : []));
  const running = new Map<string, ChildProcess>();
  let stopping = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const start = (args: string[], env: Record<string, string> = {}) =>
    spawn(process.execPath, ["Deno" in globalThis ? ["run", "-A"] : [], script, args].flat(), { stdio: "inherit", env: { ...process.env, ...env } });
  const ended = (child: ChildProcess) =>
    new Promise<string | null>((done) => {
      child.on("error", (e) => done(e.message));
      child.on("exit", (code, signal) => done(code === 0 ? null : signal ? `stopped by ${signal}` : `exit code ${code}`));
    });

  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.on(signal, () => {
      stopping = true;
      clearTimeout(timer);
      // They end by themselves, 10 seconds from now at the latest (run.ts).
      for (const child of running.values()) child.kill(signal);
      if (!running.size) process.exit(0);
    });
  }

  // Said now, not at three in the morning.
  const wrong = await ended(start(["--check-schedules"]));
  if (stopping) process.exit(0);
  if (wrong) process.exit(1);

  const run = async (name: string, at: number) => {
    if (running.has(name)) return log(name, `skipped (the run before is not finished)`);
    log(name, "started");
    const child = start([name], { WF_SCHEDULED_AT: new Date(at).toISOString() });
    running.set(name, child);
    const began = Date.now();
    const failure = await ended(child);
    running.delete(name);
    log(name, `${failure ? `failed (${failure})` : "finished"} after ${((Date.now() - began) / 1000).toFixed(1)} s`);
    if (stopping && !running.size) process.exit(0);
  };

  let last = minuteOf(Date.now());
  const wait = () => {
    timer = setTimeout(() => {
      const now = minuteOf(Date.now());
      // (A timer may be a little early; after a sleep, only the current minute counts.)
      if (now > last) {
        last = now;
        for (const j of jobs) if (j.due(now)) void run(j.name, now);
      }
      wait();
    }, last + 60_000 - Date.now() > 0 ? last + 60_000 - Date.now() : 0);
  };
  for (const j of jobs) console.log(`${j.name}  ${j.schedule}`);
  console.log(`${jobs.length} scheduled ${jobs.length === 1 ? "command" : "commands"} (${timezone}). Run only one of these.`);
  wait();
}
