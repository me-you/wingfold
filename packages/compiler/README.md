# @wingfold/compiler

English | [日本語](https://github.com/me-you/wingfold/blob/main/packages/compiler/README.ja.md)

The [Wingfold](https://github.com/me-you/wingfold) compiler for JavaScript tools: `.wf` components and `.wf.ts`
modules to ES modules, with source maps. The compiler is WebAssembly, so one package runs on every platform
(Node.js, Bun, Deno). [`@wingfold/vite`](https://www.npmjs.com/package/@wingfold/vite) is built on it; to use
Wingfold in an app, you want that or [`@wingfold/cli`](https://www.npmjs.com/package/@wingfold/cli).

```js
import { compileComponent, compileModule } from "@wingfold/compiler";

const { code, map, diagnostics } = compileComponent(source, { filename: "Card.wf", sourceMap: true });
```

`code` is null when `diagnostics` has an error. Each diagnostic has its code (`WF…`), message, help and place.
The options and the result are described in the package's types.

## License

MIT OR Apache-2.0
