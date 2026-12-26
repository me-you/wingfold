# AGENTS.md

This app is written with Wingfold Kit. Wingfold components (`.wf`) look like Svelte 5 but are not Svelte.

- Before writing, read `.claude/skills/wingfold-kit/SKILL.md` (the reference and examples are in `references/llms-full.txt` in the same folder)
- After writing, check: `npx wingfold check app --types --json` (until `"errors": 0`; each error's `help` is the fix), `npx wingfold kit build app --out dist`, and `npm test` (`tests/*.test.ts` with `testApp()` from `@wingfold/kit/test`: `app.get`, `app.post`, `app.form`, `app.page` for requests, `app.render("app/lib/X.wf", props)` for a component in jsdom, `app.module` and `app.ctx` to call `load` and actions directly, `app.run("name", args)` for a command. A component's `fetch("/api/…")` reaches the same app)
- `app/$api.ts`, `app/$env.ts`, `app/$env.server.ts` and `app/$i18n.ts` are written by `wingfold check app --types`, `wingfold kit build` and `wingfold kit dev`. Do not edit them by hand
- Code that runs in the browser (`.wf`) does not import `*.server.ts`, `hooks.ts`, `app/commands` or `+page.ts` (`import type` is fine)
- Work without a request (maintenance, scheduled jobs): `app/commands/<name>.ts` with `export const run = command({ … }, async ({ args }) => { … })` and, to run by itself, `export const schedule = "0 3 * * *"`. Try it with `npx wingfold kit run app <name>`
- Declare secrets in `"env"` of `app/wf.json` and read them from `app/$env.server.ts`. Put the values in `.env` or the environment
