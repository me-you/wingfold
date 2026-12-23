// Copies llms-full.txt into the wingfold-kit skill (its reference) and packs the
// skill as docs/ai/wingfold-kit.skill (a zip with the folder at the top), so the
// skill can be added to Claude as it is. e2e/ai-docs.test.mjs checks the copy.
//
//   node scripts/sync-ai-docs.mjs
import { copyFileSync, mkdirSync, rmSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const skill = join(root, "docs/ai/skills/wingfold-kit");
mkdirSync(join(skill, "references"), { recursive: true });
copyFileSync(join(root, "llms-full.txt"), join(skill, "references/llms-full.txt"));
const out = join(root, "docs/ai/wingfold-kit.skill");
rmSync(out, { force: true });
execFileSync("zip", ["-q", "-r", out, "wingfold-kit"], { cwd: dirname(skill) });
console.log("updated docs/ai/skills/wingfold-kit/references/llms-full.txt and docs/ai/wingfold-kit.skill");
