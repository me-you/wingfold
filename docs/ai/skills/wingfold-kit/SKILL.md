---
name: wingfold-kit
description: Write, fix or review apps made with Wingfold (.wf components) and Wingfold Kit (routes/+page.wf, +page.ts, +server.ts, +socket.ts, app/wf.json). Use whenever the project has .wf files or imports @wingfold/kit, even if the user calls it Svelte.
---

# Writing Wingfold / Wingfold Kit apps

Wingfold looks like Svelte 5 but is not Svelte. Written from memory of Svelte, code picks up syntax Wingfold does not have (`on:click`, `<slot>`, `export let`, `$bindable`, …). Wingfold reports those as errors (WF501–WF503) with the fix, so always check what you wrote.

The full reference with examples: `references/llms-full.txt` (next to this skill; every example is built by the tests). When in doubt, read its "0. Rules first", "3. Differences from Svelte" and "9. Common mistakes" first.

## Steps

1. **Decide where it goes**: a page is `app/routes/<path>/+page.wf`, its data `+page.ts` in the same folder (`load`, `actions`), an API `+server.ts`, a WebSocket `+socket.ts`, a command or scheduled job `app/commands/<name>.ts`, server-only code `*.server.ts`. The shared frame is `+layout.wf`
2. **Write it** (following the rules below)
3. **Check it**:
   ```sh
   wingfold check app --types --json  # also writes the generated files ($api.ts, …); fix until "errors": 0; each diagnostic's help is the fix
   wingfold kit build app --out dist
   ```
4. **Run it**: `wingfold kit dev app` (HMR on save). When trying a POST, add an `Origin` header (form posts from other sites get 403)

## Rules

- State is `$state`, computation `$derived(expression)`, side effects `$effect`, props `let { … }: Type = $props()`. Changing a plain `let` does not update the page
- Events are `onclick={…}`. `bind:` is only `value`, `checked` and `this`
- Children are `children: Snippet` with `{@render children()}`. There is no `<slot>`
- `<title>` and `<meta>` come from `title()` and `meta()` in `+page.ts`
- Give `{#each list as x (x.id)}` a key
- Code that runs in the browser (`.wf`, browser `.ts`) does not import `*.server.ts`, `hooks.ts`, `commands/` or `+page.ts` (`import type` is fine)
- `load` does not fetch your own API. Call the function directly
- Validate input with `endpoint({ query, body })` and `action({ form })` and a schema (`v`, or a Standard Schema library such as zod)
- From the browser, call APIs through the typed client: `import { api } from "<relative path>/$api.ts"`
- `$api.ts`, `$env.ts`, `$env.server.ts` and `$i18n.ts` are generated. Do not edit them (if stale, run `wingfold check app --types`; with a Rust server, `$api.ts` and `$types.ts` come from `cargo build`)
- Declare secrets in `"env"` of `app/wf.json` and read them from `$env.server.ts`. Do not give them a `default`
- Warnings WF2xx (computed in JS) are performance notes. No need to fix them

## Common fixes

| Written by mistake | Fix |
|---|---|
| `on:click={f}` | `onclick={f}` |
| `export let name` | `let { name }: { name: string } = $props()` |
| `$: y = x * 2` | `let y = $derived(x * 2)` |
| `<slot />` | a `children: Snippet` prop and `{@render children()}` |
| `<svelte:head><title>…` | `export function title() { return "…" }` in `+page.ts` |
| `import { onMount } from "svelte"` | `$effect(() => { …; return () => cleanup })` |
| `style:color={c}` | `style="color: {c}"` |
| `{@html s}` | build it with elements |
