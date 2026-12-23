# @wingfold/vite

English | [日本語](https://github.com/me-you/wingfold/blob/main/packages/vite/README.ja.md)

The [Vite](https://vite.dev) plugin of [Wingfold](https://github.com/me-you/wingfold): `.wf` components and
`.wf.ts` modules in the dev server and in production builds. For Vite 8.

## Setup

```sh
npm install @wingfold/runtime
npm install -D vite @wingfold/vite
```

```js
// vite.config.js
import { defineConfig } from "vite";
import wingfold from "@wingfold/vite";

export default defineConfig({ plugins: [wingfold()] });
```

```js
// src/main.js
import { mount } from "@wingfold/runtime";
import App from "./App.wf";

mount(App, document.getElementById("app"));
```

For TypeScript, put `"types": ["@wingfold/runtime/env", "@wingfold/vite/client"]` in `tsconfig.json`: `.wf` imports then
have a type. `wingfold check --emit-dts` (`@wingfold/cli`) adds the types of each component's props.

## What it does

- **Dev**: an edited component is swapped in place and keeps its `$state` (when the names and the order of its
  `$state`s stay the same); the rest of the page stays as it was. Compile errors show in Vite's overlay with the
  place in the `.wf` file. Source maps point into `.wf` files.
- **Build**: the same output as `wingfold build`, bundled by Vite. CSS goes to the page's CSS file, a component's
  WebAssembly and the workers of `$derived.heavy` to files of their own. Nothing of dev is in the output.
- **One runtime**: compiled code and your own imports of `@wingfold/runtime` (and `/spa`) share one copy.
- **Other plugins**: files are compiled first, so plugins after it receive JavaScript with
  `export default function Name($$props)`.

## Options

| Option | Default | |
|---|---|---|
| `devtools` | `false` | Show the debug panel in dev (the button at the bottom right, Alt+Shift+D). The Wingfold DevTools extension uses it too |

## Documentation

- [Guide](https://github.com/me-you/wingfold/blob/main/docs/guide.md) ([日本語](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md))

## License

MIT OR Apache-2.0
