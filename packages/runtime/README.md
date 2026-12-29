# @wingfold/runtime

English | [日本語](https://github.com/me-you/wingfold/blob/main/packages/runtime/README.ja.md)

The runtime of [Wingfold](https://github.com/me-you/wingfold) components: reactivity, DOM updates
(including the changes WebAssembly components write in the [ByteMod](https://github.com/me-you/bytemod)
command format), hydration, a client-side router and server rendering.

Components compiled by `wingfold build` and apps built by Wingfold Kit import it. You rarely call it
yourself, except to put a component on a page.

## Using a component on a page

```sh
npm install @wingfold/runtime
npx @wingfold/cli build src --out dist     # .wf → .js (and .wasm when a component uses WebAssembly)
```

```js
import { mount } from "@wingfold/runtime";
import Counter from "./dist/Counter.js";

mount(Counter, document.getElementById("app"), { start: 1 });
```

In Vite, [`@wingfold/vite`](https://www.npmjs.com/package/@wingfold/vite) compiles `.wf` files as they are imported.
The output of `wingfold build` works with any bundler (Vite, esbuild, Rollup, Bun …) or directly in the browser with an import map.

## Entry points

| Import | Contents |
|---|---|
| `@wingfold/runtime` | `mount`, `hydrate`, `flush` and what compiled components use |
| `@wingfold/runtime/engine`, `/engine-worker`, `/heavy` | Parts that compiled components import when they need them: static JS and WebAssembly, `<script worker>`, `$derived.heavy` |
| `@wingfold/runtime/spa` | A router that runs in the browser alone: `createRouter`, `lazy` |
| `@wingfold/runtime/testing` | Components in tests: `render` (for `wingfold test`, Vitest and others) |
| `@wingfold/runtime/spa/testing` | The route without a router, for tests and tools: `setRoute`, `peekRoute` |
| `@wingfold/runtime/server` | Server rendering for components built with `wingfold build --ssr`: `context` |
| `@wingfold/runtime/react`, `@wingfold/runtime/vue` | React and Vue components inside Wingfold (islands) |
| `@wingfold/runtime/table` | TanStack Table for Wingfold |
| `@wingfold/runtime/dev` | Development hooks for the debug panel and the DevTools extension (`wingfold build --dev` uses it) |
| `@wingfold/runtime/hot` | Hot updates of components (`@wingfold/vite` uses it) |
| `@wingfold/runtime/env` | Types for `.wf` files |

The package ships plain JavaScript (`dist/`) with the TypeScript sources (`src/`) for types, so it runs
on Node.js, Deno, Bun and in browsers without a TypeScript step.

## Documentation

- [Guide](https://github.com/me-you/wingfold/blob/main/docs/guide.md) ([日本語](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md))
- [Wingfold on GitHub](https://github.com/me-you/wingfold)

## License

MIT OR Apache-2.0
