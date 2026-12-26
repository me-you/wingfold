# {{name}}

English | [日本語](README.ja.md)

A Wingfold Kit app.

```sh
npm install
npm run dev      # http://localhost:3000 (HMR on save)
npm run check    # Wingfold errors and type errors
npm test         # tests/*.test.ts (Node 22.18 or later; @wingfold/kit/test calls the app without a server)
npm run build    # production build in dist/
npm start        # runs it on Node (or bun dist/server/bun.js, deno run --allow-net --allow-read --allow-env dist/server/deno.js)
```

- Pages: `app/routes/**/+page.wf`; their data: `+page.ts`; APIs: `+server.ts`
- Commands and scheduled jobs: `app/commands/<name>.ts`, run with `npm run cmd -- <name>`
- Settings: `app/wf.json` (environment variables, OpenAPI, i18n, …)
- Rules for developing with an AI assistant: `AGENTS.md`
