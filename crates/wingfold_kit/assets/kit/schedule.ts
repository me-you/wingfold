// When a command's `schedule` is due, and the platforms' schedulers: Cloudflare Workers' `scheduled`,
// Vercel Schedules, Netlify Scheduled Functions. (On a server of your own: cron.ts.)
//
// `wingfold kit build` has checked the expressions: five fields of digits, `*`, `,`, `-`, `/`; days of the
// week 0-6 from Sunday; not both a day of the month and a day of the week.

import { type Commands, invoke } from "./commands.ts";

const RANGES: [number, number][] = [
  [0, 59],
  [0, 23],
  [1, 31],
  [1, 12],
  [0, 6],
];

function field(text: string, [min, max]: [number, number]): Set<number> {
  const out = new Set<number>();
  for (const part of text.split(",")) {
    const [range, step] = part.split("/");
    const [a, b] = range === "*" ? [min, max] : range.split("-").map(Number);
    for (let n = a; n <= (b ?? (step ? max : a)); n += Number(step ?? 1)) out.add(n);
  }
  return out;
}

/** The clock of a timezone: `[minute, hour, day, month, day of the week]` of a time. */
export function clock(timezone: string): (t: number) => number[] {
  if (timezone === "UTC") {
    return (t) => {
      const d = new Date(t);
      return [d.getUTCMinutes(), d.getUTCHours(), d.getUTCDate(), d.getUTCMonth() + 1, d.getUTCDay()];
    };
  }
  const format = new Intl.DateTimeFormat("en-US", { timeZone: timezone, hourCycle: "h23", minute: "numeric", hour: "numeric", day: "numeric", month: "numeric", weekday: "short" });
  return (t) => {
    const p = Object.fromEntries(format.formatToParts(t).map((x) => [x.type, x.value]));
    return [Number(p.minute), Number(p.hour), Number(p.day), Number(p.month), ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].indexOf(p.weekday)];
  };
}

/**
 * Whether a schedule is due in the minute of `t`. When the clocks go back an hour, a schedule at set
 * hours runs the first time only (`0 1 * * *`); one for every hour (`0 * * * *`) goes on.
 */
export function matcher(schedule: string, timezone: string): (t: number) => boolean {
  const fields = schedule.split(" ").map((f, i) => field(f, RANGES[i]));
  const at = clock(timezone);
  const everyHour = fields[1].size === 24;
  return (t) => {
    const now = at(t);
    if (!fields.every((f, i) => f.has(now[i]))) return false;
    return everyHour || timezone === "UTC" || at(t - 3_600_000).join() !== now.join();
  };
}

const MINUTE = 60_000;
export const minuteOf = (t: number) => Math.floor(t / MINUTE) * MINUTE;

/** Runs the commands of one trigger; fails (for the platform's log) when one of them does. */
async function runAll(commands: Commands, names: string[], scheduledAt: Date): Promise<void> {
  const results = await Promise.allSettled(names.map((n) => invoke(commands, n, {}, { scheduledAt })));
  const failed = names.filter((_, i) => results[i].status === "rejected");
  for (const r of results) if (r.status === "rejected") console.error(r.reason);
  if (failed.length) throw new Error(`failed: ${failed.join(", ")}`);
}

/**
 * Cloudflare Workers: the `scheduled` handler. `crons`: the expression in the Wrangler configuration (UTC,
 * made by the build) → the commands. With daylight saving time a UTC expression covers both offsets,
 * so the command's own schedule decides whether this one is it.
 */
export function workersScheduled(commands: Commands, crons: Record<string, string[]>, timezone: string) {
  return async (controller: { cron: string; scheduledTime: number }): Promise<void> => {
    const names = Object.hasOwn(crons, controller.cron) ? crons[controller.cron] : undefined;
    if (!names) throw new Error(`no command has the cron trigger "${controller.cron}": the triggers in the Wrangler configuration must be ${JSON.stringify(Object.keys(crons))}`);
    const t = minuteOf(controller.scheduledTime);
    const due = names.filter((n) => matcher(commands[n].schedule!, timezone)(t));
    if (due.length) await runAll(commands, due, new Date(t));
  };
}

/** Netlify: one function per command, started by `cron` (UTC, made by the build). */
export function netlifyScheduled(commands: Commands, name: string, cron: string, timezone: string) {
  const isStart = matcher(cron, "UTC");
  const isDue = matcher(commands[name].schedule!, timezone);
  return async (): Promise<void> => {
    // Netlify does not say which time this run is for: the last one of `cron` (runs start a little late).
    let t = minuteOf(Date.now());
    const oldest = t - 60 * MINUTE;
    // ("Run now" in Netlify's UI, at any time: that is no scheduled time, so it runs.)
    while (!isStart(t) && t > oldest) t -= MINUTE;
    if (!isStart(t)) return runAll(commands, [name], new Date(minuteOf(Date.now())));
    if (isDue(t)) await runAll(commands, [name], new Date(t));
  };
}

/** Vercel Schedules (a private function that only Vercel's scheduler calls), for its Node.js launcher. */
export function vercelScheduled(commands: Commands, names: Record<string, string>) {
  return async (req: { headers: Record<string, string | string[] | undefined> }, res: { statusCode: number; end(text?: string): void }): Promise<void> => {
    const answer = (status: number, text?: string) => {
      res.statusCode = status;
      res.end(text);
    };
    // Vercel runs schedules on preview deployments too; those must not touch what production works on.
    const env = (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env.VERCEL_ENV;
    if (env === undefined) {
      console.error("VERCEL_ENV is not set, so this may be a preview deployment: nothing was run. Turn on \"Automatically expose System Environment Variables\" in the project's settings.");
      return answer(500);
    }
    if (env !== "production") return answer(204);
    const id = String(req.headers["ce-vssschedulename"] ?? "");
    const name = Object.hasOwn(names, id) ? names[id] : undefined;
    if (!name) return answer(400, `no command for the schedule ${JSON.stringify(id)}`);
    const at = Date.parse(String(req.headers["ce-vssscheduledat"] ?? ""));
    try {
      await runAll(commands, [name], new Date(Number.isNaN(at) ? Date.now() : at));
      answer(200);
    } catch {
      answer(500);
    }
  };
}
