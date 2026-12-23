# @wingfold/compiler

[English](https://github.com/me-you/wingfold/blob/main/packages/compiler/README.md) | 日本語

JavaScript のツールから使う [Wingfold](https://github.com/me-you/wingfold) のコンパイラ。`.wf` のコンポーネントと
`.wf.ts` のモジュールを、ソースマップ付きの ES モジュールにします。コンパイラ本体は WebAssembly なので、1 つの
パッケージがどの環境（Node.js・Bun・Deno）でも動きます。[`@wingfold/vite`](https://www.npmjs.com/package/@wingfold/vite)
はこれを使っています。アプリで Wingfold を使うなら、そちらか [`@wingfold/cli`](https://www.npmjs.com/package/@wingfold/cli) を選んでください。

```js
import { compileComponent, compileModule } from "@wingfold/compiler";

const { code, map, diagnostics } = compileComponent(source, { filename: "Card.wf", sourceMap: true });
```

エラーがあると `code` は null になり、`diagnostics` に番号（`WF…`）・メッセージ・直し方・位置が入ります。
オプションと結果の内容は、パッケージの型定義に書いてあります。

## ライセンス

MIT OR Apache-2.0
