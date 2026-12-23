# @wingfold/vite

[English](https://github.com/me-you/wingfold/blob/main/packages/vite/README.md) | 日本語

[Wingfold](https://github.com/me-you/wingfold) の [Vite](https://ja.vite.dev) プラグイン。`.wf` のコンポーネントと
`.wf.ts` のモジュールを、開発サーバーと本番ビルドの両方で使えるようにします。Vite 8 に対応しています。

## セットアップ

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

TypeScript では、`tsconfig.json` に `"types": ["@wingfold/runtime/env", "@wingfold/vite/client"]` を書くと、`.wf` の
import に型が付きます。`wingfold check --emit-dts`（`@wingfold/cli`）を使うと、部品ごとの props の型も付きます。

## できること

- **開発**：編集したコンポーネントをその場で差し替えます。`$state` の名前と順番が同じなら値も残り、ページのほかの部分は
  そのままです。コンパイルエラーは `.wf` の位置付きで Vite のオーバーレイに出ます。ソースマップは `.wf` を指します。
- **ビルド**：`wingfold build` と同じ出力を Vite がまとめます。CSS はページの CSS ファイルに、コンポーネントの
  WebAssembly と `$derived.heavy` のワーカーは別ファイルになります。開発用のコードは出力に入りません。
- **ランタイムは 1 つ**：コンパイル結果と、自分で書いた `@wingfold/runtime`（`/spa` も）の import は同じものを使います。
- **ほかのプラグイン**：先にコンパイルするので、後ろのプラグインは `export default function Name($$props)` の形の
  JavaScript を受け取ります。

## オプション

| オプション | 既定 | |
|---|---|---|
| `devtools` | `false` | 開発時にデバッグパネルを出す（右下のボタン、Alt+Shift+D）。拡張機能 Wingfold DevTools もこれを使う |

## ドキュメント

- [ガイド](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md)

## ライセンス

MIT OR Apache-2.0
