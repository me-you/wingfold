// Running the app's commands (dist/server/commands.js lists them): reading `--name value`,
// checking it against the command's schema, `--help`. Nothing here depends on the runtime:
// run.ts is the command line, schedule.ts the platforms' schedulers.

import type { Command } from "./command.ts";
import { type Issue, type StandardSchemaV1, check, jsonSchemaOf } from "./validate.ts";

export interface CommandEntry {
  description?: string;
  schedule?: string;
  load: () => Promise<{ run?: unknown }>;
}
export type Commands = Record<string, CommandEntry>;

/** The arguments are wrong (or there is no such command): a message, no stack trace. */
export class UsageError extends Error {}

type Json = Record<string, unknown>;

/** `dryRun` → `dry-run`: how an argument is written on the command line. */
export const kebab = (name: string) => name.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());

/** The types a JSON Schema allows (`["string", "null"]`), through anyOf / oneOf. */
function typesOf(s: Json): string[] {
  const own = Array.isArray(s.type) ? (s.type as string[]) : typeof s.type === "string" ? [s.type] : [];
  const more = [...((s.anyOf as Json[]) ?? []), ...((s.oneOf as Json[]) ?? [])].flatMap(typesOf);
  return [...own, ...more].filter((t) => t !== "null");
}

const isBoolean = (s: Json) => {
  const t = typesOf(s);
  return t.length > 0 && t.every((x) => x === "boolean");
};

/** `["--days", "30", "--dry-run"]` → `{ days: "30", dryRun: true }`, by the properties of the schema. */
export function parseArgs(argv: string[], schema: StandardSchemaV1 | undefined): Json {
  const json = schema ? jsonSchemaOf(schema) : { properties: {} };
  // A schema that cannot describe itself (valibot without toStandardJsonSchema): names are taken as they come.
  const props = json.properties as Record<string, Json> | undefined;
  const names = new Map(Object.keys(props ?? {}).flatMap((k) => [[k, k], [kebab(k), k]] as [string, string][]));
  const out: Json = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith("--") || a === "--") throw new UsageError(`unexpected argument: ${a} (arguments are written --name value)`);
    const eq = a.indexOf("=");
    const flag = eq < 0 ? a : a.slice(0, eq);
    let text = eq < 0 ? undefined : a.slice(eq + 1);
    const name = props ? names.get(flag.slice(2)) : flag.slice(2).replace(/-([a-z])/g, (_, c: string) => c.toUpperCase());
    if (name === undefined) throw new UsageError(`unknown argument: ${flag}`);
    const spec = props?.[name] ?? {};
    let value: unknown;
    if (isBoolean(spec)) {
      // Never takes the next word: `--dry-run x` is a mistake, not a value.
      if (text !== undefined && text !== "true" && text !== "false") throw new UsageError(`${flag} is true or false (${flag} alone is true)`);
      value = text !== "false";
    } else {
      if (text === undefined) {
        const next = argv[i + 1];
        if (next !== undefined && !next.startsWith("--")) text = argv[++i];
        else if (props) throw new UsageError(`${flag} needs a value`);
      }
      const types = typesOf(spec);
      const number = types.length > 0 && types.every((t) => t === "number" || t === "integer");
      // (Not Wingfold's `v` only: other schemas do not read strings as numbers.)
      value = text === undefined ? true : number && text.trim() !== "" && !Number.isNaN(Number(text)) ? Number(text) : text;
    }
    if (typesOf(spec).includes("array")) (out[name] ??= [] as unknown[]) && (out[name] as unknown[]).push(value);
    else if (name in out) throw new UsageError(`${flag} is given twice`);
    else out[name] = value;
  }
  return out;
}

const describe = (i: Issue) => (i.path ? `--${kebab(i.path)}: ${i.message}` : i.message);

/** The checked arguments of a command. */
export async function checkArgs(run: Command, input: Json): Promise<unknown> {
  const schema = run["~args"];
  if (!schema) {
    const [name] = Object.keys(input);
    if (name !== undefined) throw new UsageError(`unknown argument: --${kebab(name)} (the command takes none)`);
    return {};
  }
  const r = await check(schema, input, true);
  if (!r.ok) throw new UsageError(r.issues.map(describe).join("\n"));
  return r.value;
}

/** The `run` of a command. */
export async function loadCommand(commands: Commands, name: string): Promise<Command> {
  const entry = Object.hasOwn(commands, name) ? commands[name] : undefined;
  if (!entry) throw new UsageError(`there is no command ${name}`);
  const { run } = await entry.load();
  if (typeof run !== "function") throw new Error(`the command ${name} does not export a function run`);
  return run as Command;
}

/** Runs a command with arguments as an object (`app.run` of @wingfold/kit/test, the schedulers). */
export async function invoke(commands: Commands, name: string, input: Json = {}, info: { signal?: AbortSignal; scheduledAt?: Date } = {}): Promise<unknown> {
  const run = await loadCommand(commands, name);
  const args = await checkArgs(run, input);
  return run({ args, signal: info.signal ?? new AbortController().signal, scheduledAt: info.scheduledAt });
}

function table(rows: [string, string][]): string {
  const width = Math.max(...rows.map(([a]) => a.length));
  return rows.map(([a, b]) => `  ${a.padEnd(width)}  ${b}`.trimEnd()).join("\n");
}

/** Every command, with its description and schedule. */
export function listText(commands: Commands, timezone: string): string {
  const rows = Object.entries(commands).map(([name, c]): [string, string] => [name, [c.description, c.schedule && `(${c.schedule} ${timezone})`].filter(Boolean).join("  ")]);
  return rows.length ? `Commands:\n${table(rows)}` : "There are no commands (app/commands/<name>.ts).";
}

/** What `<name> --help` shows. */
export function helpText(name: string, entry: CommandEntry, run: Command, timezone: string): string {
  const json = run["~args"] ? jsonSchemaOf(run["~args"]) : {};
  const required = new Set((json.required as string[] | undefined) ?? []);
  const rows = Object.entries((json.properties as Record<string, Json> | undefined) ?? {}).map(([k, s]): [string, string] => {
    const values = s.enum as unknown[] | undefined;
    const kind = isBoolean(s) ? "" : ` <${values ? values.join("|") : typesOf(s).join("|") || "value"}>`;
    const notes = [s.description, required.has(k) && !isBoolean(s) ? "required" : undefined, s.default !== undefined ? `default ${JSON.stringify(s.default)}` : undefined];
    return [`--${kebab(k)}${kind}`, notes.filter(Boolean).join(", ")];
  });
  return [
    entry.description,
    `Usage: ${name}${rows.length ? " [arguments]" : ""}`,
    rows.length ? table(rows) : undefined,
    entry.schedule ? `Schedule: ${entry.schedule} (${timezone})` : undefined,
  ]
    .filter(Boolean)
    .join("\n\n");
}
