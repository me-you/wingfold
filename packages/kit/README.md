# @wingfold/kit

English | [日本語](https://github.com/me-you/wingfold/blob/main/packages/kit/README.ja.md)

The server side of [Wingfold Kit](https://github.com/me-you/wingfold) apps: routes, server rendering,
form actions, validation, API endpoints, sessions, WebSocket, caching and testing helpers, with native
adapters for Node.js, Bun, Deno and Cloudflare Workers.

Kit is optional: Wingfold components work on their own. Add Kit when you want routing and a server.

## Getting started

```sh
npx @wingfold/cli create my-app     # an app with @wingfold/kit already set up
cd my-app && npm install
npm run dev
```

```ts
// app/routes/users/[id]/+page.ts
import { type Ctx, error } from "@wingfold/kit";

export async function load({ params }: Ctx) {
  const user = await findUser(params.id);
  if (!user) error(404, "No such user");
  return { user };
}
```

## Entry points

| Import | Contents |
|---|---|
| `@wingfold/kit` | What app code uses: `error`, `redirect`, `fail`, `v` (validation), `endpoint`, `session`, `socket`, `command` and their types |
| `@wingfold/kit/test` | Testing helpers: `testApp` |
| `@wingfold/kit/node`, `/bun`, `/deno`, `/workers` | The adapters (the entry files `wingfold kit build` writes import them) |

## Documentation

- [Guide](https://github.com/me-you/wingfold/blob/main/docs/guide.md) ([日本語](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md))
- [Wingfold on GitHub](https://github.com/me-you/wingfold)

## License

MIT OR Apache-2.0
