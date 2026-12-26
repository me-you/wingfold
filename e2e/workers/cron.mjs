// app/commands with a `schedule` in workerd: a cron trigger runs the command, with the app's environment.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";
import { unstable_startWorker } from "wrangler";

const root = resolve(import.meta.dirname, "../..");
const dir = mkdtempSync(join(tmpdir(), "wf-workers-cron-"));
const write = (path, text) => {
  mkdirSync(join(dir, path, ".."), { recursive: true });
  writeFileSync(join(dir, path), text);
};
write("app/wf.json", '{ "timezone": "Asia/Tokyo", "runtimes": "workers", "env": { "NAME": {} } }');
write("app/lib/ran.server.ts", "export const ran: string[] = [];\n");
write("app/routes/ran/+server.ts", 'import { ran } from "../../lib/ran.server.ts";\nexport const GET = () => ran;\n');
write(
  "app/commands/daily.ts",
  `import { command, v } from "@wingfold/kit";
import { env } from "../$env.server.ts";
import { ran } from "../lib/ran.server.ts";
export const schedule = "0 3 * * 1";
export const run = command({ n: v.int().default(1) }, ({ args, scheduledAt }) => void ran.push(env.NAME + args.n + " " + scheduledAt!.toISOString()));
`,
);
// Monday 03:00 in Tokyo: Sunday 18:00 UTC.
write("wrangler.toml", 'name = "cron"\nmain = "dist/server/workers.js"\ncompatibility_date = "2025-09-01"\n[triggers]\ncrons = ["0 18 * * SUN"]\n[vars]\nNAME = "ada"\n[assets]\ndirectory = "dist/client"\n');
execFileSync(join(root, "target/debug/wingfold"), ["kit", "build", "app", "--out", "dist"], { cwd: dir, stdio: "pipe" });

const worker = await unstable_startWorker({ config: join(dir, "wrangler.toml"), dev: { server: { port: 0 }, inspector: false } });
try {
  await worker.ready;
  const url = await worker.url;
  // What the dev server has for cron triggers.
  const fire = (cron) => fetch(new URL(`/cdn-cgi/local/scheduled?format=json&cron=${encodeURIComponent(cron)}&time=${Date.parse("2027-01-03T18:00:00Z")}`, url)).then((r) => r.text());
  assert.match(await fire("0 18 * * SUN"), /"outcome":\s*"ok"/);
  assert.deepEqual(await (await worker.fetch("http://example.com/ran")).json(), ["ada1 2027-01-03T18:00:00.000Z"]);
  assert.match(await fire("0 3 * * *"), /exception/, "a trigger of no command");
  console.log("a cron trigger runs the command on Workers");
} finally {
  await worker.dispose();
}
