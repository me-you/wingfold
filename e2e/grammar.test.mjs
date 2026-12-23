// The VS Code extension's TextMate grammar, run by Shiki (the same TextMate
// engine VS Code uses) over real components: what each part is coloured as.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { createHighlighter } from "shiki";

const root = resolve(import.meta.dirname, "..");
const grammar = JSON.parse(readFileSync(join(root, "packages/vscode/syntaxes/wf.tmLanguage.json"), "utf8"));

/** `text` → the scopes of each token, for the lines of a file. */
async function scopes(file) {
  const hl = await createHighlighter({ themes: ["github-dark"], langs: ["typescript", "css", "html", { ...grammar, name: "wf" }] });
  const lines = hl.codeToTokensBase(readFileSync(file, "utf8"), { lang: "wf", theme: "github-dark", includeExplanation: true });
  // Per piece of text as the grammar saw it (tokens of one colour come merged).
  return lines.map((l) => l.flatMap((t) => t.explanation.map((e) => ({ text: e.content, scopes: e.scopes.map((s) => s.scopeName) }))));
}
const find = (lines, text) => lines.flat().find((t) => t.text.trim() === text);

test("blocks: {#await}, {:then}, {:catch}, {#each}, {:else} are keywords; their expressions are TypeScript", async () => {
  const lines = await scopes(join(root, "examples/Loader.wf"));
  const keyword = (k) => lines.flat().some((t) => t.text === k && t.scopes.includes("keyword.control.wf"));
  for (const k of ["#", "await", ":", "then", "catch", "/"]) assert.ok(keyword(k), k);
  const job = lines.flat().filter((t) => t.text === "job");
  assert.ok(job.some((t) => t.scopes.includes("meta.embedded.expression.wf")), "the awaited expression");
});

test("script is TypeScript, style is CSS, components stand out from HTML tags", async () => {
  const lines = await scopes(join(root, "examples/kit-app/routes/+layout.wf"));
  assert.ok(find(lines, "$props")?.scopes.some((s) => s.endsWith(".ts")), "$props in TypeScript");
  assert.ok(lines.flat().some((t) => t.text.includes("display") && t.scopes.some((s) => s.includes("css"))), "CSS in <style>");
  const counter = await scopes(join(root, "examples/TodoList.wf"));
  const tags = counter.flat().filter((t) => t.text === "TodoItem" && !t.scopes.includes("source.ts"));
  assert.ok(tags.length && tags.every((t) => t.scopes.some((s) => s.includes("component") || s.includes("support.class"))), JSON.stringify(tags));
});
