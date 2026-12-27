# Wingfold

[English](README.md) | 日本語

**小さく始め、自由に広げる。**

Wingfold は、コンパイラ主導の適応型 Web フレームワークです。コンポーネント 1 つだけでも、フロントエンド全体でも、TypeScript か Rust のサーバーを持つフルスタックのアプリでも使えます。

- **仮想 DOM を使いません。** 状態が変わると、必要な DOM ノードだけを直接更新します。画面全体の仮想 DOM を作って比べることはありません。
- **実行方式をコンポーネントごとに選びます。** 値がいくつかあるだけのコンポーネントは、依存関係を実行時に追跡する JavaScript（出力がいちばん小さい）になります。レコードの一覧を持つコンポーネントは、更新の順番をコンパイル時に決めた静的 JavaScript、並べ替え・大きな配列をたどる派生値・長い派生値の連なりは WebAssembly です。選ぶのはコンパイラで、指定して変えることもできます。
- **最初から小さく。** UI のベンチマークのコンポーネントで、配る JavaScript は 4.5 KB（brotli）です。
- **サーバーは必要になってから。** Wingfold Kit を使うと、ルーティング・サーバーレンダリング・API・フォーム・セッション・多言語対応などが加わります。Node.js・Bun・Deno・Cloudflare Workers で動き、同じコンポーネントを描く Rust のサーバーも選べます。

> Wingfold は開発の初期段階（0.x）です。1.0 までに API が変わることがあります。

## はじめかた

```sh
npx @wingfold/cli create my-app
cd my-app && npm install
npm run dev          # http://localhost:3000（保存すると HMR）
npm run check        # Wingfold の診断と TypeScript の型エラー
npm run build && npm start
```

npm・yarn・pnpm・Bun のどれでも使えます。コマンドは `wingfold` で、短い別名の `wf` でも同じものが動きます。

## コンポーネント

コンポーネントは `.wf` ファイルに書きます。書き方は Svelte 5 に近いものです。

```html
<script lang="ts">
  let { title }: { title: string } = $props()
  let count = $state<i32>(0)
  let query = $state("")
  let items = $state([{ id: 1, name: "Wingfold" }])
  let visible = $derived(items.filter((i) => i.name.includes(query)))
</script>

<h2>{title}</h2>
<input bind:value={query} />
<button onclick={() => count++}>{count} 回押しました</button>

{#each visible as item (item.id)}
  <p>{item.name}</p>
{:else}
  <p>見つかりません</p>
{/each}

<style>
  p { color: gray }
</style>
```

Svelte の記憶で書いたコード（`on:click`・`export let`・`$:` など）は、`wingfold check` が直し方つきのエラーにします。動かないままコンパイルが通ってしまうことはありません。

## できること

**コンパイラ**
- 細かい単位のリアクティビティ：`$state`・`$derived`・`$derived.heavy`（ワーカーで計算）・`$effect`・`$context`・`$props`
- 出力の自動選択：静的 JavaScript・WebAssembly・実行時に依存を追う JavaScript をコンポーネントごとに選ぶ（既定の `--auto`）か、指定する（`--static-js`・`--wasm`・`--dynamic-js`）
- プロジェクトの `tsc`（TypeScript 7 と 5.9）による型チェック。エラーは `.wf` の位置に出る
- スコープ付き CSS。ページごとの分割・未使用ルールの削除・クラス名の短縮
- `wingfold check --json`：エディタ・CI・AI のエージェント向け

**Wingfold Kit**（使うときだけ）
- ファイルによるルーティング、入れ子のレイアウト、クライアント側の移動とハイドレーション
- `load`・フォームのアクション・入力の検証（組み込みのスキーマか、Standard Schema のライブラリ）・型付きの API クライアント
- ページが動き始める前のクリック・入力・送信を覚えておき、動き始めたら実行する
- ストリーミング・事前レンダリング・ページのキャッシュ・Early Hints・ハッシュ付きのファイル名・brotli と gzip
- セッション・CSRF 対策・WebSocket・OpenAPI の生成・型付きの環境変数・多言語対応
- 型付きの引数を取るコマンドと、その定期実行（`schedule = "0 3 * * *"`）。自分のサーバーと Cloudflare Workers で動く（Vercel・Netlify は実験的）
- アダプター：Node.js・Bun・Deno・Cloudflare Workers。Vercel・Netlify・Leapcell 向けの出力
- 同じコンポーネントを描く Rust（axum）のサーバー。対応している書き方では、TypeScript のサーバーと同じ HTML を出す（テストで 1 バイトずつ比べている）

**開発の道具**
- Language Server と VS Code 拡張：エラー表示・ホバー・補完・定義へ移動・名前の変更・整形
- `wingfold kit dev`：HMR・ページの中のデバッグパネル・サーバーのタイムライン
- ブラウザの拡張機能 Wingfold DevTools
- `wingfold convert`：Vue の SFC と React の関数のコンポーネントを `.wf` に変換
- React・Vue のコンポーネントを置く「島」と、ブラウザでの npm パッケージ
- テストの道具：`@wingfold/kit/test`
- `wingfold create --db sqlite|postgres|mysql [--orm prisma]`：データベース付きのアプリ（Drizzle か Prisma。Rust 版は SQLx）
- AI に扱いやすい設計：`llms.txt`・`llms-full.txt` と、新しいアプリに入るエージェント用のスキル

## 性能

[`compare/`](compare) のアプリで計測しました（2 コアの VM、Chrome 158、Node 22.23、Bun 1.4）。

| | Wingfold | ほか |
|---|---|---|
| サーバーレンダリング（記事 30 件のページ、req/s） | **7,508** | SvelteKit 1,084・Nuxt 345・Next.js 162 |
| トップページで読み込む JavaScript（brotli） | **9.4 KB** | SvelteKit 32.8・Nuxt 68.7・Next.js 116.7 KB |
| 操作できるまで（CPU 4 倍遅） | **279 ms** | SvelteKit 415・Nuxt 442・Next.js 852 ms |
| UI の JavaScript（brotli） | **4.5 KB** | Svelte 14.6・Solid 21.3・Vue 23.2・React 57.8 KB |
| UI の更新にかかる時間（Vanilla JS = 1.00、9 操作の幾何平均。小さいほど速い） | **1.20** | Solid 1.26・Svelte 1.40・Vue 2.07・React 2.20 |

数値はマシンによって変わります。再現の手順は `compare/` の各フォルダにあります。

## パッケージ

| パッケージ | 中身 |
|---|---|
| [`@wingfold/cli`](https://www.npmjs.com/package/@wingfold/cli) | `wingfold` コマンド（と `wf`）。その環境用のビルド済みバイナリが入るので、Rust は要りません |
| [`@wingfold/runtime`](https://www.npmjs.com/package/@wingfold/runtime) | コンポーネントのランタイム：リアクティブな値・DOM の更新・ハイドレーション・ルーター・サーバーレンダリング |
| [`@wingfold/kit`](https://www.npmjs.com/package/@wingfold/kit) | Kit のアプリのサーバー側、アダプター、テストの道具 |
| [`@wingfold/vite`](https://www.npmjs.com/package/@wingfold/vite) | Vite プラグイン。Vite の開発サーバーとビルドで `.wf` を使う |
| [`@wingfold/compiler`](https://www.npmjs.com/package/@wingfold/compiler) | JavaScript のツールから使うコンパイラ |
| [`@wingfold/lsp`](https://www.npmjs.com/package/@wingfold/lsp) | VS Code 以外のエディタ向けの Language Server |
| [`wingfold_cli`](https://crates.io/crates/wingfold_cli) | 同じコマンドを crates.io から：`cargo install wingfold_cli` |
| [`wingfold_server`](https://crates.io/crates/wingfold_server)・[`wingfold_build`](https://crates.io/crates/wingfold_build) | Rust のサーバーとそのビルド（`wingfold create my-app --rust`） |
| そのほかの `wingfold_*` の crate | コンパイラの部品（[crates](crates)） |

**エディタとブラウザの道具**

- [VS Code 拡張](https://marketplace.visualstudio.com/items?itemName=wingfold.wingfold-vscode)（Cursor・VSCodium などには [Open VSX](https://open-vsx.org/extension/wingfold/wingfold-vscode) にも）
- Chrome・Edge 用の Wingfold DevTools：[Chrome ウェブストア](https://chromewebstore.google.com/)で「Wingfold DevTools」を検索

WebAssembly のコンポーネントは、DOM の変更を [ByteMod](https://github.com/me-you/bytemod) の命令形式で書き出し、`{#if}` やキー付きの `{#each}` のブロックを ByteMod のテンプレートから作ります（適用は ByteMod の軽量版の適用処理で、そうしたコンポーネントだけが読み込みます）。

## ドキュメント

- [ガイド](docs/guide.ja.md)（[English](docs/guide.md)）：書き方・Kit・出力先・Rust のサーバー・開発の道具まで、すべての説明
- [`llms-full.txt`](llms-full.txt)：AI のアシスタント向けの簡潔なリファレンス（英語）
- [開発への参加](CONTRIBUTING.md)（英語）：ビルド・テスト・リポジトリの構成
- [変更履歴](CHANGELOG.md)

## ビルドとテスト

Rust 1.97 以降と Node.js 22 以降が必要です（ブラウザのテストには Chrome も）。

```sh
cargo build                     # target/debug/wingfold（と wf）
cargo test
cd e2e && npm install && node --test
```

## ライセンス

[Apache License, Version 2.0](LICENSE-APACHE) と [MIT license](LICENSE-MIT) のどちらかを選んで使えます。

特に断りのない限り、このプロジェクトに含めるために意図して提出された貢献（Apache-2.0 ライセンスの定義による）は、追加の条件なしに上記のデュアルライセンスとします。
