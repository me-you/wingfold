# @wingfold/runtime

[English](https://github.com/me-you/wingfold/blob/main/packages/runtime/README.md) | 日本語

[Wingfold](https://github.com/me-you/wingfold) のコンポーネントのランタイムです。リアクティブな値、DOM の更新
（WebAssembly のコンポーネントが [ByteMod](https://github.com/me-you/bytemod) の命令形式で書く変更も含む）、
ハイドレーション、ブラウザで動くルーター、サーバーレンダリングを受け持ちます。

`wingfold build` でコンパイルしたコンポーネントと、Wingfold Kit で作ったアプリが読み込みます。
自分で呼ぶのは、主にコンポーネントをページに置くときだけです。

## コンポーネントをページに置く

```sh
npm install @wingfold/runtime
npx @wingfold/cli build src --out dist     # .wf → .js（WebAssembly を使うコンポーネントは .wasm も）
```

```js
import { mount } from "@wingfold/runtime";
import Counter from "./dist/Counter.js";

mount(Counter, document.getElementById("app"), { start: 1 });
```

Vite では、[`@wingfold/vite`](https://www.npmjs.com/package/@wingfold/vite) が `.wf` を import するだけで使えるようにします。
`wingfold build` の出力は、バンドラー（Vite・esbuild・Rollup・Bun など）でも、import map を使ってブラウザで直接でも動きます。

## 読み込み先

| import | 内容 |
|---|---|
| `@wingfold/runtime` | `mount`・`hydrate`・`flush` と、コンパイルしたコンポーネントが使うもの |
| `@wingfold/runtime/engine`・`/engine-worker`・`/heavy` | コンパイル結果が必要なときだけ読み込む部分：静的 JS と WebAssembly、`<script worker>`、`$derived.heavy` |
| `@wingfold/runtime/spa` | ブラウザだけで動くルーター：`createRouter`・`lazy` |
| `@wingfold/runtime/testing` | テストでのコンポーネントの描画：`render`（`wingfold test`・Vitest など） |
| `@wingfold/runtime/spa/testing` | ルーターなしで表示中のルートを決める・読む（テストやツール用）：`setRoute`・`peekRoute` |
| `@wingfold/runtime/server` | `wingfold build --ssr` でビルドしたコンポーネントのサーバーレンダリング：`context` |
| `@wingfold/runtime/react`・`@wingfold/runtime/vue` | Wingfold の中で React・Vue のコンポーネントを使う（アイランド） |
| `@wingfold/runtime/table` | Wingfold 用の TanStack Table |
| `@wingfold/runtime/dev` | デバッグパネルと DevTools 拡張のための開発用フック（`wingfold build --dev` が使う） |
| `@wingfold/runtime/hot` | コンポーネントのその場での差し替え（`@wingfold/vite` が使う） |
| `@wingfold/runtime/env` | `.wf` ファイルの型 |

型を取り除いた JavaScript（`dist/`）と、型のための TypeScript のソース（`src/`）を同梱しているので、
Node.js・Deno・Bun・ブラウザで、TypeScript の変換なしに動きます。

## ドキュメント

- [ガイド](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md)（[English](https://github.com/me-you/wingfold/blob/main/docs/guide.md)）
- [GitHub の Wingfold](https://github.com/me-you/wingfold)

## ライセンス

MIT OR Apache-2.0
