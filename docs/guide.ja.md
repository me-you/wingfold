# Wingfold ガイド

[English](guide.md) | 日本語 · [README](../README.ja.md)

仮想 DOM を使わない、WASM コアの UI フレームワーク。
状態・依存グラフ・派生計算は WASM、DOM 操作とブラウザ API は JS が担当し、境界越えは更新 1 回につき往復 1 回にする。

狙い：**大規模データを扱うリアクティブ UI で最速・最軽量**（一般的な画面は Svelte／Solid と同等）。

> コマンドは `wingfold`（短い別名 `wf` でも同じ）。コンポーネントのファイルの拡張子は `.wf`。

## インストールと新しいアプリ

```sh
npx @wingfold/cli create my-app     # 雛形を作る（ページ・コンポーネント・API・設定・AI 向けの AGENTS.md と wingfold-kit スキル）
cd my-app && npm install
npm run dev                   # http://localhost:3000（保存で HMR）
npm run check                 # Wingfold のエラーと型エラー
npm run build && npm start    # 本番ビルドと起動
```

- npm のパッケージ：`@wingfold/cli`（`wingfold` コマンドと別名の `wf`。その環境用のビルド済みバイナリを動かすだけの小さな起動役）、`@wingfold/cli-<OS>-<CPU>`（バイナリ本体。`optionalDependencies` なので、その環境のものだけが入る。linux-x64・linux-arm64・darwin-x64・darwin-arm64・win32-x64）、`@wingfold/kit`・`@wingfold/runtime`（アプリのコードが読み込むもの：エディタと tsc 用の型、テストの道具）。esbuild・Biome と同じ配り方で、Rust がなくても使える
- `WF_BINARY` で別の `wingfold` を使える（自分でビルドしたものなど）
- 作り方：`node scripts/npm-pack.mjs --bin linux-x64=target/release/wingfold …` がパッケージと tarball を作る。`.github/workflows/release.yml` が `v*` のタグで 5 つの環境のバイナリをビルドし、npm に公開し、GitHub のリリースにバイナリと `wingfold.vsix` を付ける（npm の `NPM_TOKEN` が要る）
- `wingfold create <dir>`：`app/routes`（レイアウト・ページ・エラーページ・API）・`app/lib/Counter.wf`・`app/wf.json`（公開の環境変数）・`package.json`（`dev`・`build`・`start`・`check`）・`tsconfig.json`・`.gitignore`（生成ファイルも）、AI 向けに `AGENTS.md`・`CLAUDE.md`・`.claude/skills/wingfold-kit/`。作ったアプリは警告 0・エラー 0

### データベース付きで作る（`wingfold create --db`）

```sh
npx @wingfold/cli create my-app --db sqlite                  # Drizzle ＋ libSQL（SQLite のファイル、または Turso）
npx @wingfold/cli create my-app --db postgres                # Drizzle ＋ postgres.js
npx @wingfold/cli create my-app --db mysql --orm prisma      # Prisma ＋ MySQL
cd my-app && npm install
npm run dev          # 先にマイグレーションを当ててから起動（predev）
```

| | `--orm drizzle`（既定） | `--orm prisma` |
|---|---|---|
| `--db sqlite` | Drizzle ＋ libSQL（Turso も） | Prisma ＋ `@prisma/adapter-libsql` |
| `--db postgres` | Drizzle ＋ postgres.js | Prisma ＋ `@prisma/adapter-pg` |
| `--db mysql` | Drizzle ＋ mysql2 | Prisma ＋ `@prisma/adapter-mariadb`（MySQL でも動く） |

| 足されるもの | 中身 |
|---|---|
| `app/lib/db.server.ts` | `db`（Drizzle か Prisma Client）。`.server.ts` なのでブラウザ側からは読み込めない |
| 表の定義 | Drizzle：`app/lib/db/schema.ts`（型 `Todo` も）。Prisma：`prisma/schema.prisma`（クライアントは `npm install` のときに `app/lib/generated/prisma` に作られる） |
| マイグレーション | Drizzle：`db/migrations`（drizzle-kit が書く）。Prisma：`prisma/migrations` と `prisma.config.ts` |
| `app/routes/todos` | DB を使うページの例（`load` で読み、アクションで足す・済みにする・消す） |
| `tests/db.test.ts` | SQLite：テストごとに新しい DB ファイルを作り、マイグレーションを当ててから使う。PostgreSQL・MySQL：`TEST_DATABASE_URL`（テスト専用の DB。表は空にされる）を使い、ないときは飛ばす |
| `package.json` | Drizzle：`db:generate`・`db:migrate`・`db:studio`・`predev`。Prisma：`db:migrate`（`prisma migrate dev`）・`db:deploy`・`db:studio`・`predev`・`postinstall`（`prisma generate`） |
| `app/wf.json` | `DATABASE_URL`（既定は SQLite が `file:local.db`、PostgreSQL が `postgres://postgres:postgres@localhost:5432/app`、MySQL が `mysql://root:root@localhost:3306/app?allowPublicKeyRetrieval=true`）。`allowPublicKeyRetrieval=true` は、TLS なしで MySQL 8 以降にログインするための設定で、手元のデータベース専用。本番では外して TLS で接続する。Rust のサーバーには要らない |

- PostgreSQL・MySQL は、先にデータベースを起動しておく。Docker での起動とテスト用の DB はサイトの「データベース」のページ
- Rust のサーバーなら `wingfold create my-app --rust --db sqlite|postgres|mysql`：SQLx。`crate::db::pool()` を `load`・アクションで使う。マイグレーション（`db/migrations/*.sql`）はバイナリに入り、起動時に当たっていないものだけ当てる。`cargo test` は、SQLite ならメモリ上の DB、PostgreSQL・MySQL なら `TEST_DATABASE_URL` で動く（`--orm` と `--shuttle` は一緒に使えない）
- 環境変数の `"type": "url"` は `URL.canParse` と同じ判定にした（スキームと `:` のあとに中身。`file:local.db`・`sqlite:local.db` も通る。Rust のビルドとサーバーの判定も TypeScript に合わせた）

## 使い方

```sh
cargo build
./target/debug/wingfold parse examples/TodoList.wf      # 構文木（JSON）
./target/debug/wingfold ir examples/TodoList.wf         # IR（JSON）
./target/debug/wingfold check examples/TodoList.wf --explain  # 警告と、各処理が WASM / JS のどちらで動くか（性能の情報 WF201〜204 は --perf か --explain のときだけ出す）
./target/debug/wingfold check examples --types          # TypeScript の型チェック（エラーは .wf の位置で表示）
./target/debug/wingfold check examples --emit-dts       # 型チェック＋各コンポーネントの <名前>.d.wf.ts を出力
./target/debug/wingfold shadow examples/TodoList.wf     # 型チェックに使う TS を表示（--json で位置の対応表も）
./target/debug/wingfold fmt examples                    # マークアップの字下げを整える（--check で確認だけ）
./target/debug/wingfold kit dev examples/kit-app       # 開発サーバー（保存するとビルドし直してページを読み込み直す。--port・--runtime bun|deno）
./target/debug/wingfold kit build examples/kit-app --out dist # Kit のアプリをビルド（事前レンダリング・minify・brotli / gzip 込み。--no-minify / --no-compress）
node dist/server/node.js                                # Node.js で起動（bun dist/server/bun.js なら Bun で）
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist          # 既定：コンポーネントごとに自動（並べ替えなどは WASM、レコードの一覧は静的 JS、ほかは動的 JS）
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist --static-js  # すべて静的 JS
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist --wasm --wat  # すべて数値の部分を WASM に（<名前>.wasm を別ファイルで出す）
./target/debug/wingfold build examples/*.wf --out dist --wasm --wasm-load import  # Cloudflare Workers・バンドラー向け
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist --dynamic-js  # 実行時に依存を追跡する JS（基準・切り分け用）
./target/debug/wingfold build src --out dist --dev                                # 開発用：デバッグパネルと DevTools 拡張が使える
./target/debug/wingfold build src --out dist                                      # フォルダを渡す：中の .wf・.wf.ts・.ts をすべて、サブフォルダの構成のまま（import はそのまま有効）
cargo test                                              # Rust のテスト
cd e2e && npm install && npm test                       # JS 版・静的 JS・WASM（別ファイル／埋め込み）・自動選択を jsdom で動かすテストと、型チェック・Kit・Language Server・VS Code 拡張のテスト
cd e2e && npm run test:workers                          # workerd で --wasm-load import の出力と Kit のアプリを動かすテスト
cd e2e/bench-server && npm install && npm run bench     # Kit と Elysia・Hono・素のサーバーの比較（oha が必要）
cd e2e && npm run bench                                 # 3 つの比較
```

同じフォルダに、書き出し先が同じになるファイルは置けない：`Card.wf` と `Card.ts` や `Card.wf.ts`（どれも `Card.js` になる）、大文字・小文字だけが違う名前（macOS と Windows では同じファイル）。`wingfold build` と Kit は両方の名前を示してエラーで止まるので、どちらかの名前を変える。

ランタイムは「型を消すだけで動く TS」（erasable syntax only）で書いているので、Node・Deno・Bun はそのまま読み込める。

## .wf の書き方（決定事項）

```html
<script lang="ts">
  import { todos } from "./todos.wf.ts"     // .wf.ts で作った状態も読める
  let { header }: { header: Snippet } = $props()
  let count = $state<i32>(0)                // number は省略時 f64、i32 は型注釈で
  let query = $state("")
  let visible = $derived(todos.filter(t => t.title.includes(query)))
  let stats = $derived.heavy(summarize(todos))  // ワーカーで計算（それまでは undefined）
</script>

<script lang="ts" host>
  // 常に JS で動くコード（fetch・DOM 読み取り・外部ライブラリ）
  export async function load() { return (await fetch("/api/todos")).json() }
</script>

{@render header()}
<input bind:value={query} />
<button onclick={() => count++}>{count}</button>
{#each visible as t (t.id)}
  <TodoItem todo={t} />
{:else}
  <p>なし</p>
{/each}

{#await user}
  <p>読み込み中…</p>
{:then u}
  <p>{u.name}</p>
{:catch e}
  <p>{e.message}</p>
{/await}

<style> p { color: gray } </style>   <!-- 既定ではこのコンポーネント内だけに効く（全体には :global()） -->
```

**クラスの付け外し**：`<li class="item" class:done={t.done} class:active>`（`class:active` は変数 `active` の省略形）。元のクラスと合わせて 1 つの `class` にまとめるので、サーバーレンダリング・ハイドレーション・どの出力先でも同じクラスになる（`examples/ClassToggle.wf`）

**`<select>` の選択**：`<select>` に `bind:value={role}` か `value={role}` を書くと、その値の選択肢が選ばれる。選択肢が `{#each}`・`{#if}`・`<optgroup>`・部品のどれから来ても、あとから届いたり変わったりしても同じ。その値の選択肢がなければ何も選ばれず（空欄になる）、変数の値はそのまま残る。`multiple` を付けると値は配列になる：`<select multiple bind:value={tags}>` には `$state<string[]>([])` を渡す。ユーザーが選んだ値は必ず文字列で入る。サーバーレンダリングでは選ばれている選択肢に `selected` を書くので、JavaScript が動く前から正しく表示される

**要素の参照（`bind:this`）**：`<input bind:this={input} />` で要素そのものを `$state` に入れる。描画したときに入り、`{#if}` などで要素が消えると `null` に戻る。`$effect` は描画のあとに動くので、そこで使う（フォーカス・大きさを測る・canvas に描く・外部ライブラリに渡す）。型チェックではタグの型（`<input>` なら `HTMLInputElement`）が変数の型に合うかを確かめる。コンポーネント（`<Card bind:this>`）には使えない（WF502）。サーバーレンダリングでは何もしない（`examples/Focus.wf`）

```ts
let input = $state<HTMLInputElement | null>(null)
$effect(() => { input?.focus() })
```

**`$effect` と `$context`**（ブラウザで動く JS。どの出力先でも使える）

```ts
// コンポーネントが画面に入ったあとに動き、読んだ値が変わるたびにもう一度動く。返した関数は次の実行の前と、コンポーネントが消えるときに動く
$effect(() => {
  document.title = `${count} 件`
  const t = setInterval(tick, 1000)
  return () => clearInterval(t)
})

// 下にあるコンポーネントすべてに値を渡す（props で順に渡さなくてよい）
$context.set("theme", { get name() { return dark ? "dark" : "light" } })
const theme = $context.get<{ name: string }>("theme")   // 子・孫のコンポーネントで
```

- `$effect` はサーバーレンダリングでは動かない（ブラウザがハイドレーションのあとに動かす）。`$context` はサーバーレンダリングでも同じように届く
- WASM・静的 JS のコンポーネントでも、`$effect` の中で読み書きする値は JS から触れるように出力する

**SVG**：`<svg>`（と `<math>`）の中でも、ブロック・スニペット・コンポーネントを使える。コンポーネントとスニペットは使われる場所が分からないので、いちばん外側のタグで決まる。`<path>`・`<g>`・`<circle>` などなら SVG の要素になる。外側が文字、別のコンポーネント、HTML にもあるタグ（`<a>`・`<title>`・`<style>`）だけのときは、`<g>` で囲む。

`{#await 値}…{:then v}…{:catch e}…{/await}`：Promise が決まるまでは最初の部分、決まったら `{:then}`（値）か `{:catch}`（エラー）を出す。Promise でない値は、すぐに `{:then}` になる。`{#await 値 then v}…{/await}` と書くと、待っている間は何も出さない。

- 値が別の Promise に替わったら、前の Promise の結果は使わない（遅れて決まっても表示しない）
- `{:then}` の値は、`{#each}` の要素と同じく変わる値として渡るので、`{:then { name, age }}` のような分割代入もできる
- サーバーレンダリングでは、Promise なら待っている間の部分を出す。ブラウザでも、決まった Promise でも一度は待っている間の部分を出すので、サーバーの HTML をそのままハイドレーションできる
- 型チェック：`{:then u}` の `u` は Promise を解いた型（`Awaited<T>`）、`{:catch e}` の `e` は `any`

## コンパイラの仕組みと診断コード

- **パーサー**：`<script>`・`<script host>`・`<style>`・マークアップの分割。要素、属性（静的 / `{式}` / `"a {b}"` / `bind:` / `{...spread}` / 省略形 `{x}`）、`{#if}{:else if}{:else}`、`{#each 一覧 as 要素, i (キー)}{:else}`、`{#snippet}`、`{@render}`、コメント。エラーは位置付き。
- **スクリプト解析**（oxc で TypeScript を解析）：`$props` / `$state` / `$derived` / `$derived.heavy`、型注釈から WASM の型（i32 / f64 / bool / string / 構造体 / 配列）、関数の読み書き、`.wf.ts` からの import。
- **IR**：
  - 値ごとの依存関係をコンパイル時に確定
  - テンプレートは「静的 HTML の骨格 + 変化する箇所（ノードパス付き）」に分解。`<!>` は動的な中身の差し込み位置
  - 要素の唯一の子が `{式}` なら `textContent` を直接更新（差し込み位置を作らない）
  - スコープ付き CSS 用のクラスを各要素に付与
- **WASM / JS の振り分けと診断**

| コード | 重さ | 内容 |
|---|---|---|
| WF001 | エラー | マークアップの構文エラー |
| WF002 | エラー | スクリプトの構文エラー |
| WF003 | エラー | テンプレート内の式の構文エラー |
| WF101 | エラー | `<script host>` で `$state` などを使った |
| WF102 | エラー | `bind:` に `$state` 以外を指定した |
| WF103 / WF104 | エラー | `$props` / `$state` / `$derived` の受け取り方が違う（`$state` と `$derived` は変数の値として書く） |
| WF105 | エラー | コンパイラが使う名前（`$`・`$engine`・`$t0` など）を付けた。別の名前にする（`import jQuery from "jquery"`）。`$store` のような名前は使える |
| WF106 | エラー | `<script>` の中で値を `export` した。ほかのファイルで使うものは `.ts`（`$state` などは `.wf.ts`）か `<script host>` に書く |
| WF201 | 性能の注記 | 派生値が JS に回った（理由付き） |
| WF202 | 性能の注記 | `<script>` の関数が JS に回った（理由付き） |
| WF203 | 性能の注記 | `<script host>` の関数が WASM で実行できる |
| WF204 | 性能の注記 | 型が WASM で表現できず、値が JS に回った |
| WF301 | 警告 | `{#each}` にキーがない |
| WF401〜405 | エラー | JS 出力先での変換エラー・未対応の書き方 |
| WF501 | エラー | Svelte の要素（`<slot>`・`<svelte:head>`・`<svelte:window>` など） |
| WF502 | エラー | Svelte のディレクティブ（`on:`・`style:`・`transition:`・`use:`・`let:`・`bind:group` など。`bind:this` はコンポーネントに付けたとき） |
| WF503 | エラー | Svelte のルーン・書き方（`export let`・`$:`・`$bindable`・`$derived.by`・`$inspect`・`svelte` の import など） |

WF501〜503 は、Svelte の記憶で書いたコード（人でも AI でも）が、エラーなしでコンパイルされて動かない（`on:click` は誰も起こさないイベントに、`style:color` はただの属性に、`$bindable` は実行時に未定義）のを防ぐ。どれも `help` に Wingfold での書き方を出す。`{@html}`・`{@const}`・`{#key}` は構文エラー（WF001）に直し方を添える。

**`wingfold check --json`**：診断を JSON 1 つで標準出力に出す（AI のエージェントやツール向け。`file`・`line`・`column`・`endLine`・`endColumn`・`severity`・`code`・`message`・`help`・`source`（`wf` / `ts`）。`--types` と一緒に使える。エラーがあれば終了コード 1）。

## 型チェック（`wingfold check --types`）

`.wf` を型チェック用の TypeScript（影のファイル）に変換し、**プロジェクトにある tsc** で検査して、エラーを `.wf` の行・列に戻して表示する。TypeScript 7（ネイティブ版）と 5.9 の両方で、同じ誤りが同じ位置に出ることをテストしている（エラーのコードは違うことがある）。Kit のアプリでは、先に生成ファイル（`app/$api.ts`・`$env.ts`・`$env.server.ts`・`$i18n.ts`）を書くので、作成直後や clone 直後でもビルドせずに検査できる。環境変数の値は要らず、`app/wf.json` の誤りはエラー（`KIT`）として表示する。Rust のサーバーでは、`$api.ts` と `$types.ts` は `cargo build` が書く。

```text
types-fixtures/Bad.wf:11:7: error[TS2322]: Type 'number' is not assignable to type 'string'.
    11 | <Card title={count} />
       |       ^
```

- 影のファイルの中身：`<script host>` と `<script>` をそのまま並べ、その後にテンプレートを 1 つの関数として書く。テンプレートの式は、テンプレートでのスコープのまま TS の文になる（`{#each}` の要素は `for…of` の変数、スニペットの引数は関数の引数）
- 型が付くもの：
    - テンプレートの式すべて（存在しない名前、型の合わない呼び出し）
    - イベント：`onclick={(e) => …}` の `e` は `PointerEvent`、`onkeydown` なら `KeyboardEvent`（TypeScript 5.9 以降の DOM の型定義どおり）
    - コンポーネントの props：`<Card title={count} />` の型違い、必須の props の書き忘れ、存在しない props
    - `bind:value={x}`：代入できる値か（`const` や計算式は誤り）
    - `bind:this={el}`：その要素の型（`HTMLElementTagNameMap` から。SVG は `SVGElementTagNameMap`）が `el` に入るか
- 位置の対応：コピーした式は 1 文字単位で、まわりの補助コードはそれを書いた要素に対応させる。tsc の列は UTF-16 単位なので、日本語を含む行でも正しい位置になる
- tsc の場所：`--tsc` で指定するか、`node_modules/.bin/tsc` をルートから上にたどって探し、なければ PATH の `tsc`。TypeScript 7 は JS から呼ぶ API を持たないので、tsc をコマンドとして実行し、出力を読み取る方式にした
- 影のファイルは `<ルート>/.wf/types/` に、元と同じ相対パスで `X.wf.ts` として書く。`import X from "./X.wf"` は TypeScript の通常の探し方でこれを見つける。`rootDirs` で元のディレクトリと重ねるので、ほかの `.ts` や `.wf.ts` への相対 import は元のファイルを指す
- プロジェクトに `tsconfig.json` があれば、それを継承する（必要な設定だけ上書き）
- ルーンなどの型は `packages/runtime/src/wf-env.d.ts`（`$state`・`$derived`・`$props`・`i32`・`Snippet`・`Component`）。`wf` コマンドに組み込んであり、エディタ用には `@wingfold/runtime/env` として読み込める

**`.ts` から使うとき（`--emit-dts`）**：各コンポーネントの横に `<名前>.d.wf.ts`（props の型付きの既定エクスポート）を書く。TypeScript は `allowArbitraryExtensions` を有効にすると、`import Card from "./Card.wf"` の型をこのファイルから読むので、`.ts` からコンポーネントを使うときに props の補完と型チェックが効く。

```ts
// Card.d.wf.ts（生成）
/// <reference types="@wingfold/runtime/env" />
declare const _default: Component<{ title: string; size?: i32; }>;
export default _default;
```

## エディタ支援（Language Server と VS Code 拡張）

`packages/lsp` の Language Server が、`.wf` を開いたエディタに次の機能を出す（LSP なので VS Code 以外のエディタでも使える）。

- **エラー表示**：Wingfold 自身の警告（WF…）と TypeScript のエラーを、`.wf` の該当箇所に。保存していない編集中の内容にも追従する
- **ホバー**：テンプレートの式・スクリプトの変数や関数の型（`onclick={(e) => …}` の `e` は `PointerEvent` などの DOM の型）
- **補完**：テンプレートの式の中でも、打っている途中（`{title.` の時点で `toUpperCase` など）
- **定義へ移動**：別の `.wf`（`<Card>` から Card.wf へ）、`.ts` のファイル（`data.title` から `+page.ts` の interface のフィールドへ）
- **参照の検索**：ワークスペースのすべての `.wf` と `.ts` から（開いていないファイルも）
- **名前の変更**：変数・関数・props・interface のフィールドなどを、`.wf` と `.ts` をまたいで変更する
  - props の名前を変えると、そのコンポーネントを使っている側の属性（`<Greeting name=…>` の `name`）も変わる。分割代入の省略形は、ローカル変数の名前を残して `{ who: name }` の形にする（TypeScript と同じ）
  - マークアップの上では名前の変更はできない（`prepareRename` が何も返さない）
- **CSS**（`<style>` の中）：プロパティと値の補完、ホバー、未知のプロパティなどのチェック。セレクターで `.` を打つと、テンプレートで使っているクラス名（`class="…"` の固定の部分と `class:名前`）を候補に出す
- **クラス名の補完**（マークアップの `class="…"` の中）：`<style>` で定義しているクラス名を候補に出す
- **使う側の属性から**：`<Greeting name={…}>` の `name` の上でも、ホバー（props の型）・定義へ移動（コンポーネントの props の型へ）・参照の検索・名前の変更ができる。名前の変更は、コンポーネントの中から変えたときと同じ結果になる
- **`<style>` のクラスと使っている場所**：セレクターのクラスから参照の検索で、マークアップの `class="…"` と `class:名前` の場所へ。マークアップのクラスから定義へ移動で、そのクラスのセレクターへ。クラス名の変更もできる（CSS はコンポーネントごとなので、同じファイルの中だけで完結する）。`class:loud` のように変数名を兼ねた省略形は、`class:strong={loud}` に書き換えて同じ変数を読み続けるようにする
- **整形**：マークアップは `wingfold fmt`（下）で字下げを整え、`<script>` は TypeScript の整形機能で、`<style>` は CSS の言語サービスの整形機能で整える。`<script>`・`<style>` は書かれていた字下げに合わせる（エディタがタブを指定したときは 1 段 = タブ 1 つ）。構文エラーがあるときはマークアップに触れない
- **ファイル名の変更・移動**：`.wf` の名前を変えたり別のフォルダーへ動かしたりすると（フォルダーごとでも）、それを読み込んでいる `import`（`.wf` の `<script>` と `.ts`）を書き換える。動かしたコンポーネント自身の相対 import も、新しい場所から見た道筋に直す。引用符・`.ts` を省いた書き方・`/index` の省略は元のまま。`.ts` の名前を変えたときは、それを読み込む `.wf` だけを直す（`.ts` どうしは VS Code の TypeScript が直すので、同じ所を二重に書き換えない）。LSP の `workspace/willRenameFiles` で、名前が変わる前に書き換えを返す

### マークアップの整形（`wingfold fmt`）

```sh
wingfold fmt src           # src 以下の .wf を整形して上書き
wingfold fmt --check src   # 整形が要るファイルを表示（あれば終了コード 1。CI 向け）
wingfold fmt --indent 4 src  # 字下げを 4 つの空白で（既定は 2）。--tabs ならタブ
wingfold fmt --stdin < A.wf  # 標準入力を整形して標準出力へ（エディタ用）
```

構文木から各行の深さを決めて、**行頭の字下げだけ**を直す（行をつなげたり分けたりはしない）。なので、整形の前後で意味は変わらない。

- 要素の子と、`{#if}`・`{#each}`・`{#await}`・`{#snippet}` の中身は 1 段深く。`{:else}`・`{:then}`・`{/if}` などは開いた行にそろえる
- 1 行に 1 つずつ書いた属性は 1 段深く、`>`・`/>` だけの行はタグにそろえる
- 複数行の式（`onclick={() => { … }}`）は、1 行目が動いた分だけ全体を動かす（中の相対的な字下げはそのまま）
- 触らないもの：`<script>`・`<style>`（エディタが TypeScript・CSS として整形する）、`<pre>`・`<textarea>`（空白が内容）、複数行にわたる引用符の属性値
- 行末の空白を消し、2 行以上続く空行は 1 行に、ファイルの最後は改行 1 つに
- リポジトリの `.wf` 33 個で、マークアップの字下げをすべて消してから整形すると元と 1 文字も違わずに戻ることを確かめた

しくみ：

- 型チェックと同じ「影のファイル」を使う。編集のたびに `wingfold shadow --json --stdin` で、影のファイル・位置の対応表・Wingfold の警告をまとめて受け取る（位置はエディタと TypeScript が使う UTF-16 単位）
- TypeScript の言語サービスを、影のファイルをメモリ上で `X.wf.ts` として見せて動かす。`import X from "./X.wf"` は TypeScript の通常の探し方でそれを見つけるので、コンポーネントと普通の `.ts` が 1 つのプロジェクトになる。開いていない `.wf` も、import されたときにディスクから影を作る
- エディタ上の位置を影のファイルの位置に写して問い合わせ、答えを `.wf` の位置に戻す。テンプレートの補完のために、式の末尾ちょうどの位置も対応させている
- 言語サービスには TypeScript 5.9 の API を使う（TypeScript 7 には JS から呼ぶ API がまだないため）。`wingfold check --types` は 7 でも 5.9 でも動く
- 参照の検索・名前の変更では、ルート以下の `.wf`（`node_modules`・`dist`・`target` と `.` で始まるフォルダは除く）の影をディスクから作り、`.ts` と合わせて 1 つのプロジェクトにする
- 使う側の属性は影のファイルに写されないが、props のオブジェクトのキー `"name"` として、その属性に対応付けた位置に書かれている。属性の上での問い合わせは、そのキーに送る
- 名前の変更は、**`.wf` 上でその位置の文字が元の名前と一致する場所だけ**を書き換える。Wingfold が生成した部分（使う側の props のオブジェクト、export 用にもう 1 度書いた props の型）を位置だけで書き換えることはない。使う側の属性は、生成した `"name"` がその属性の位置に対応していて、そこの文字が `name` なので書き換わる
- props の型は影のファイルに 2 回出る（変数用と export 用）ので、TypeScript には別々の型に見える。同じ元の位置から写した場所を「双子」として、そこからも検索をやり直し、結果をまとめる（同じ位置の重複は除く）
- CSS は vscode-css-languageservice を使う。`<style>` の外を空白に置き換えた文書を作るので、位置はそのまま `.wf` の位置になる

VS Code 拡張：

- **入れ方**：VS Code の拡張機能ビュー（macOS は ⇧⌘X、Windows・Linux は Ctrl+Shift+X）で「Wingfold」を検索してインストールする。コマンドなら `code --install-extension wingfold.wingfold-vscode`
- 別に要るのは `wingfold` コマンドだけ（PATH にないときは設定の `wingfold.path`）。Language Server は拡張の中に入っていて、VS Code に組み込みの Node.js で動く（Node.js を入れる必要はない）

できること：

- `.wf` を言語として登録し、色分けする（マークアップは HTML、`<script>` と `{…}`・`{#if …}` などの中は TypeScript、`<style>` は CSS、`{#if}`・`{:else}`・`{/each}` などはキーワード、大文字で始まるタグはコンポーネント）
- Language Server を起動する。既定では **VS Code に組み込みの Node.js** で動かす（設定：`wingfold.path`・`wingfold.nodePath`・`wingfold.serverPath`）
- 開発するとき：リポジトリの中では、`cd packages/lsp && npm run build` でビルドした `packages/lsp/dist/server.js` を使う（拡張の `dist` がまだないとき）。配布用の `.vsix`（`cd packages/vscode && npm run package`。拡張と Language Server を esbuild でそれぞれ 1 つのファイルにまとめる）と Marketplace への公開は `CONTRIBUTING.md` の「Releasing」

ほかのエディタ（Neovim・Helix など）：`npm install -g @wingfold/lsp` で `wingfold-lsp` コマンドが入る（Node.js 20 以降と `wingfold` コマンドが要る）。VS Code 拡張の中のものと同じサーバーで、通信は標準入出力。設定の例は [@wingfold/lsp の README](https://github.com/me-you/wingfold/tree/main/packages/lsp)

確認：

- `e2e/lsp.test.mjs` が、エディタと同じように LSP で Language Server と通信して確かめる：わざと誤りを入れた `.wf` の 6 つの TypeScript エラーと 2 つの Wingfold の警告が正しい位置（名前全体に下線）に出る、編集に追従して出たり消えたりする、ホバー（変数の型、イベントの型、マークアップの上では出ない）、テンプレートの式の途中での補完（内部の補助関数は候補に出さない）、別の `.wf` と `.ts` への定義へ移動、Kit のサンプルにエラーがないこと
- 同じテストで、使う側の属性からのホバー・定義へ移動・名前の変更、`<style>` のクラスの参照の検索・定義へ移動・名前の変更（省略形の `class:` も）、整形（マークアップ・`<script>`・`<style>`、整形済みなら何もしない、タブ、構文エラーのときはマークアップを触らない）を確かめる
- 同じテストで、ファイル名の変更（`.wf` と `.ts` の読み込み側が変わる、マークアップの中の文字は変わらない）、別のフォルダーへの移動（自分の相対 import も直る、引用符と `.ts` の省略はそのまま）、`.ts` の名前の変更（`.wf` だけ直す）、フォルダーごとの移動を確かめる
- 同じテストで、参照の検索（開いていない `.wf` と `.ts` を含めて 5 か所）、名前の変更（状態の変数、props（使う側の属性まで、型の重複なし）、`.ts` の関数（3 ファイル）、マークアップの上では不可）、CSS（プロパティ・値・テンプレートのクラス名の補完、ホバー、未知のプロパティの位置）、`class="…"` の中のクラス名の補完を確かめる
- このテストは、ソースのまま・`tsc` でビルドした `dist`・`.vsix` に入れる 1 つにまとめたサーバーの 3 通りで通る
- `e2e/vscode.test.mjs`：`.vsix` の中身をビルドし、まとめたサーバーがリポジトリなしで LSP に答えること（TypeScript の lib ファイルと CSS の言語サービスも込みで）、まとめた拡張が読み込めて、拡張の中のサーバーを VS Code の Node.js で起動する設定になることを確かめる
- `e2e/grammar.test.mjs`：色分けの文法を、VS Code と同じ TextMate の仕組みで動く Shiki で実際の `.wf` に当てて確かめる（`{#await}`・`{:then}`・`{:catch}` などがキーワード、式が TypeScript、`<script>` が TypeScript、`<style>` が CSS、コンポーネントのタグが HTML のタグと区別される）
- `crates/wingfold_syntax/src/fmt.rs` の単体テストで、`wingfold fmt` の要素・ブロック・属性・複数行の式・触らない部分・タブ・2 回かけても変わらないことを確かめる

## Vite（`@wingfold/vite`）

`.wf` のコンポーネントと `.wf.ts` のモジュールを、import されたときにコンパイルする Vite プラグイン（Vite 8）。開発サーバーと `vite build` の両方で動く。`wingfold build` と Kit に並ぶもう 1 つの入口で、出力は同じ（エンジンは `--auto` と同じくコンポーネントごとに選ぶ）。

```js
// vite.config.js
import { defineConfig } from "vite";
import wingfold from "@wingfold/vite";

export default defineConfig({ plugins: [wingfold()] });
```

- **その場での差し替え（HMR）**：編集したコンポーネントを新しいコードでその場にマウントし直す。`$state` の名前と順番が同じなら値も残り、ページのほかの部分は変わらない。`.wf.ts` のモジュールを変えたときはページを読み込み直す
- **エラー**は、`WF…` の番号と `.wf` の位置付きで Vite のオーバーレイとターミナルに出る。**ソースマップ**は `.wf` を指す（スクリプトは正確な位置、テンプレートの式は式の単位）
- **CSS**：スコープ付きの CSS は Vite の CSS モジュール（`Card.wf?wingfold&lang.css`）になる。開発中はその場で差し替わり、ビルドではページの CSS ファイルに入る
- **WebAssembly**：開発中は JavaScript の中に埋め込み、ビルドではハッシュ付きの `.wasm` ファイルにする。`$derived.heavy` のワーカーもファイルになる
- **ランタイムは 1 つ**：`@wingfold/runtime` とその入口を Vite の事前バンドルの対象から外し、重複もまとめるので、コンパイル結果とアプリ自身の import が同じものを使う
- **ほかのプラグイン**：このプラグインが先に動く（`enforce: "pre"`）。後ろのプラグインは、コンポーネントが `export default function Name($$props)` になった JavaScript を受け取る。props は `$$props` の中の関数（`$$props.title()`）。この関数を包んでも差し替えは働く
- `wingfold({ devtools: true })` で、開発中にデバッグパネルを出す

コンパイラは [`@wingfold/compiler`](https://github.com/me-you/wingfold/tree/main/packages/compiler)。WebAssembly のモジュール（3.9 MB、圧縮して 1.1 MB）なので、環境ごとに入れ分けるものはない。
`keepImports: true` を指定すると、`server: true` のときも `./Card.wf` や `./store.wf.ts` などのパスはそのまま残り、バンドラーが解決する。Vite プラグインは `keepImports` を自動で有効にする。

## テスト（`wingfold test`）

テストは Node に付いている `node:test` で書く。テストのファイルからコンポーネントをそのまま import し、`render` でページ（jsdom：`npm i -D jsdom`）に描画する。

```ts
// tests/counter.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { render } from "@wingfold/runtime/testing";
import Counter from "../src/Counter.wf";

test("クリックで 1 増える", async () => {
  const c = await render(Counter, { start: 1 });
  await c.click("button");            // type・fire・find・findAll・text・html・tick・destroy
  assert.equal(c.text, "Clicks: 2");
});
```

- コンポーネント・`.wf.ts`・TypeScript は、前もってビルドしなくてよい。スタイルのファイルは空、アセット（`logo.svg`）はそのアドレスになり、import の拡張子は省ける。Vite の設定の別名やプラグインは効かないので、それを使うプロジェクトは Vitest と `@wingfold/vite` でテストする（`render` は同じように使える）。Vitest の設定には `test: { environment: "jsdom" }` を書く。ないと、コンポーネントがサーバー用にコンパイルされ、`render` が失敗する
- コンポーネントの `fetch` に答えるには、テストの中で `globalThis.fetch` を差し替える。ファイルが終わると元に戻る
- Kit のアプリのリクエスト・ページ・アクションは `testApp()` で試す（Kit の章の「テスト」）。`app.render` が、そのビルドのコンポーネントを描画する

```sh
wingfold test                       # プロジェクトの *.test.ts / .mts / .js / .mjs すべて
wingfold test tests/users.test.ts   # ファイルかフォルダ
wingfold test --frontend            # 部品を描画するテストだけ
wingfold test --backend             # それ以外だけ：リクエスト、ページ、load、アクション、コマンド
wingfold test --watch               # 変更のたびに動かす（テストのファイルだけの変更なら、そのファイルだけ）
wingfold test --name "sign in"      # テスト名で絞る。--name "/^sign/i" も可
```

コンポーネントのコンパイル（Kit のアプリではビルド）は 1 回だけで、ファイルごとにプロセスを作る代わりに、少ないプロセスで 1 ファイルずつ順に動かす。それでも、どのファイルもまっさらな状態から始まる。

| ファイルごとに元に戻すもの | 方法 |
|---|---|
| プロジェクトとアプリのモジュール（ストア、変数、DB の接続） | ファイルごとに読み直す |
| `document`・`window`・`localStorage` | 描画するファイルごとに新しいページ |
| ファイルの一番上の `before`・`beforeEach` など | そのファイルのテストだけに効く |
| `process.env`・現在のフォルダ・`node:test` のモック | ファイルの前の状態に戻す |

自分で `globalThis` に置いたものと、npm パッケージの中の状態は残る。困るファイルは、先頭のコメント `// @wingfold-test isolate` で別のプロセスにできる。

- `--frontend` は `render(…)` を呼ぶテスト、`--backend` はそれ以外のテストを動かす。1 つのファイルに両方があっても、テストごとに分かれる。2 つを合わせると全テストがちょうど 1 回ずつ動くので、CI で 2 つのジョブに分けられる。補助の関数を通して描画するテストは、テストの中に `render(…)` がないのでバックエンドになる。その場合はファイルの先頭に `// @wingfold-test frontend`（または `backend`）と書くと、ファイル全体の扱いが決まる
- `--isolate`：全ファイルを別々のプロセスで。`--workers <n>`：同時に動かす数（既定はファイル数とコア数から。`TEST_DATABASE_URL` があるときは、同じ DB を使うので 1。並べて動かす方法は下に）。`--app <dir>`：アプリのフォルダ（`app`）。`--reporter <名前>`：`node:test` のレポーター（`spec`・`dot`・`tap`・`junit`）かパッケージ
- 終了コード：0 = 全部成功、1 = 失敗したテストがある、2 = 動かせなかった（ビルドのエラー、テストのファイルがない、`--name` に合うテストがない）
- Node.js 22.18 以上が要る。Bun では `bun test` を使う
- GitHub Actions では、失敗したテストがプルリクエストの該当の行に表示される。`wingfold create my-app --ci github` で、確認とテストを行うワークフローができる（`--db` のデータベース付き）。ほかの CI では `npm ci` と `npm test` だけでよい

**Rust サーバー**では、`wingfold test` がテストのファイルのあとに `cargo test` も動かす（`--frontend`：描画するテストだけ。`--backend`：`cargo test` とそれ以外のテスト。ファイルを指定したとき：そのファイルだけ）。新しいアプリには、コンポーネントの `tests/counter.test.ts`（最初に `npm install`）と `src/tests.rs` が入っている。テストのファイルの `testApp()` は、サーバーのプログラムをファイルごとに起動する。コンポーネントの `fetch("/api/…")`・`app.get`・`app.page` は Rust のコードに届く。`load`・アクション・コマンドは Rust でテストする。

**データベースのテストを並べて動かす**：`WF_TEST_WORKER` は、1 から `--workers` までの、同時に動くほかのプロセスと重ならない番号。番号ごとにデータベースを分け、`--workers` で数を指定する。

```ts
// tests/database.ts：このプロセスの DATABASE_URL。テストの before() で使う
import postgres from "postgres";

export async function testDatabase(): Promise<string> {
  const url = new URL(process.env.TEST_DATABASE_URL!);
  url.pathname += `_${process.env.WF_TEST_WORKER ?? 1}`;
  const admin = postgres(process.env.TEST_DATABASE_URL!);
  await admin.unsafe(`CREATE DATABASE "${url.pathname.slice(1)}"`).catch((e) => {
    if (e.code !== "42P04") throw e; // （もうある）
  });
  await admin.end();
  return url.href;
}
```

## Kit（サーバーレンダリング・ルーター・API）

`wingfold kit build app --out dist` で、ルートのフォルダからサーバーとクライアントの両方を作る。SvelteKit と同じファイルの置き方：

```text
app/routes/+page.wf              → ページ /
app/routes/+page.ts              → そのページのデータ読み込み export function load(ctx)。ページは data として受け取る
app/routes/users/[id]/+page.wf   → /users/:id（ページは params を受け取る）
app/routes/api/hello/+server.ts  → API。export function GET / POST / … (ctx)
app/routes/+layout.wf            → その下のすべてのページを囲むレイアウト（{@render children()} の位置にページが入る）
app/routes/+layout.ts            → レイアウトのデータ読み込み export function load(ctx)。レイアウトは data として受け取る
app/routes/+error.wf             → エラーページ（下）。一番上のものは、どのルートにも合わない URL にも使う
app/routes/(group)/…             → ( ) のフォルダは URL に入らない
```

`+page.ts`・`+layout.ts` で `export function title({ data, params })` を書くと、ページの `<title>` になる（ページのものを優先し、なければ内側のレイアウトから順に、それもなければ `--title` の値）。

`export function links({ data, params })` で `<link>` も指定できる：`[{ rel: "canonical", href: "…" }, { rel: "icon", href: "/favicon.svg" }]` のように返す（属性はそのまま）。外側のレイアウトから順に並べ、同じものは 1 つにする。ページ間の移動でも差し替わる。

同じく `export function meta({ data, params })` で `<meta>` を指定できる。`{ description: "…", "og:title": "…" }` のように返すと、`<meta name="description" content="…">`、`<meta property="og:title" content="…">` になる（`og:` などの Open Graph は `property`、それ以外は `name`）。外側のレイアウトから順に重ね、同じキーは内側・ページのものが勝つ。ページ間の移動でも差し替わる。

API は Elysia のように値をそのまま返せる：文字列ならテキスト、オブジェクトなら JSON、`Response` ならそのまま、何も返さなければ 204。

```ts
export function GET(ctx: Ctx) {
  return { hello: ctx.query.get("name") ?? "world" };
}
```

`ctx` は `method`・`path`・`params`・`query`（初めて使うときに解析）・`header(name)`・`text()`・`json()`・`form()`・`request`（その環境の Request）・`cookies`・`setHeaders()` を持つ。

### Cookie とレスポンスヘッダー

`load`・API・フォームのアクションのどこからでも使える：

```ts
export function load(ctx: Ctx) {
  ctx.setHeaders({ "cache-control": "no-store" });
  return { name: ctx.cookies.get("name") ?? "" };
}
// アクションの中で
ctx.cookies.set("name", name, { maxAge: 60 * 60 * 24 * 30 });
ctx.cookies.delete("name");
```

- `cookies.get(name)`・`getAll()`：リクエストの `cookie` ヘッダーを、初めて使ったときに解析する（値は URL デコード）
- `cookies.set(name, value, opts)`：既定は `Path=/`・`HttpOnly`・`SameSite=Lax`、`Secure` は localhost 以外で付く（開発中の http でも使えるように）。`maxAge`・`expires`・`domain`・`path`・`httpOnly`・`secure`・`sameSite` を指定できる。set した値は、同じリクエストのあとの `load` から `get` で読める
- `setHeaders({...})`：応答にヘッダーを足す。`set-cookie` は `cookies` で指定する（`setHeaders` に渡すとエラー）
- 指定したヘッダーと Cookie は、応答が何になっても（ページ・JSON・リダイレクト・エラーページ・API が返した `Response`）付く。`Set-Cookie` は 1 つずつ別のヘッダーとして送る（Node は配列で、Bun・Workers は `Headers.append`）
- 使わなければ何もしない：Cookie の解析も、ヘッダーの追加もない

### フォームの送信（アクション）

`+page.ts` で `actions` を書くと、そのページへの `<form method="post">` を受け取る（SvelteKit と同じ形）：

```ts
import { type Ctx, fail, redirect } from "@wingfold/kit";

export const actions = {
  async default(ctx: Ctx) {
    const f = await ctx.form();
    const name = String(f.get("name") ?? "").trim();
    if (!name) return fail(400, { missing: "name" });
    save(name);
    return { added: true };
  },
  clear() {                       // <button formaction="?/clear">
    removeAll();
    redirect(303, "/");
  },
};
```

- 名前のないフォームは `default`、`action="?/clear"` や `formaction="?/clear"` は `clear` に届く。ない名前は 404
- アクションが返した値は、ページが `form` として受け取る。そのあと、ページとレイアウトの `load` を実行し直して、ページをもう 1 度描く（成功なら 200、`fail(status, data)` ならその状態コード）
- `redirect()` は 303 で返す（POST のあとは GET で移るように）。`error()` はエラーページ
- `ctx.form()` は urlencoded と multipart の両方を読む
- アクションのあるページは GET・HEAD・POST、ないページは GET・HEAD だけを受け付け、それ以外は 405（`allow` ヘッダー付き）
- **JavaScript なしでも動く**（普通のフォーム送信）。クライアントのルーターがあれば、アクションのあるページへの POST の送信を止めて、代わりに fetch で送り、ページを読み込み直さずに `form` と新しいデータを反映する。成功したらフォームを空に戻し、失敗（`fail`）なら入力をそのまま残す。リダイレクトはアプリ内で移る。レイアウトはそのまま残る
- ルーターに任せたくないフォームには `data-wf-reload` を付ける。アクションが `error()` を投げたときは、エラーページをその場に出す（下の「クライアントでのエラーページ」）。通信そのものに失敗したときだけ、普通のフォーム送信をやり直す

### ファイルのアップロード

ファイル付きのフォームも、アクション（または `+server.ts` の API）で `ctx.form()` から受け取る。

```html
<!-- +page.wf -->
<form method="post" enctype="multipart/form-data">
  <input type="file" name="avatar" accept="image/*" />
  <input name="note" />
  <button>送る</button>
</form>
```

```ts
// +page.ts
import { type Ctx, fail } from "@wingfold/kit";

export const actions = {
  async default(ctx: Ctx) {
    const f = await ctx.form();
    const file = f.get("avatar");
    if (!(file instanceof File) || file.size === 0) return fail(400, { missing: "avatar" });
    if (!file.type.startsWith("image/")) return fail(415, { type: file.type });
    const bytes = new Uint8Array(await file.arrayBuffer());
    await saveAvatar(file.name, bytes); // ディスク・オブジェクトストレージ（S3・R2 など）へ
    return { uploaded: file.name, size: file.size };
  },
};
```

```ts
// +middleware.ts（このフォルダの下だけ、5 MB を超える送信を 413 で断る）
import { bodyLimit } from "@wingfold/kit";

export const handle = bodyLimit({ max: 5 * 1024 * 1024 });
```

- `<form>` に `enctype="multipart/form-data"` が要る（ないと、ブラウザはファイル名だけを文字列で送る）
- `f.get(名前)` は `File`：`name`・`type`・`size`・`arrayBuffer()`・`stream()`。ファイルを選ばずに送ると、`size` が 0 の `File` が届く。`<input type="file" multiple>` は `f.getAll(名前)` で配列になる
- JavaScript なしでも動く。クライアントのルーターが代わりに送るときも、`enctype`（ボタンの `formenctype`）を見て、ファイルごと送る
- `ctx.form()` は本文をまとめてメモリに読む。大きさは `bodyLimit`（`app/hooks.ts` で全体に、`+middleware.ts` でフォルダごとに）で抑える。動画のような大きなファイルは、ストレージの署名付き URL を発行して、ブラウザから直接送らせるほうがよい
- Cloudflare Workers などの実行環境には、リクエストの大きさの上限がある（プランによる）
- 別のサイトからの送信は、ほかのフォームと同じく 403 で断る
- Rust のサーバーでは `ctx.multipart().await?`（「Rust のサーバー」の「ファイルのアップロード」）

### リクエストのフック（`app/hooks.ts`）

`app/hooks.ts` から `handle` を出すと、ページ・データだけの要求・API のすべての要求の前後に入る（静的ファイルには入らない）。

```ts
import { type Ctx, type Result, error } from "@wingfold/kit";

export async function handle(ctx: Ctx, next: () => Promise<Result>): Promise<Result> {
  ctx.locals.user = await session(ctx.cookies.get("sid"));   // load・アクション・API で ctx.locals.user
  if (ctx.path.startsWith("/admin") && !ctx.locals.user) error(403, "ログインしてください");
  const r = await next();
  r.headers = { ...r.headers, "x-request-id": crypto.randomUUID() };
  return r;
}
```

- `redirect()`・`error()` は `load` の中と同じように答える（エラーページはレイアウトの中に出る）
- `hooks.ts` がないアプリでは何も足されない（速さは変わらない）
- 4 つの実行環境すべてで動く。Node の 103 Early Hints は、ページの GET で `load` がまだ終わっていないときだけ送る（フックがあっても同じ。その待ちがなければ送らない）

### ミドルウェア（フォルダごとの `+middleware.ts`）

ルートのフォルダに `+middleware.ts` を置くと、その `handle` がそのフォルダ以下のページ・データだけの要求・アクション・API に入る。書き方は `hooks.ts` と同じ。

```ts
// app/routes/api/+middleware.ts：/api 以下の API に CORS
import { type Handle, error, sequence } from "@wingfold/kit";

const cors: Handle = async (ctx, next) => {
  if (ctx.method === "OPTIONS") return new Response(null, { status: 204, headers: { "access-control-allow-origin": "*" } });
  const r = await next();
  r.headers = { ...r.headers, "access-control-allow-origin": "*" };
  return r;
};
const auth: Handle = (ctx, next) => (ctx.locals.user ? next() : error(401, "ログインしてください"));

export const handle = sequence(cors, auth);
```

- 順番：`app/hooks.ts` → `routes/+middleware.ts` → `routes/api/+middleware.ts` → … → ルート。外側が先に要求を見て、最後に結果を見る
- `handle` は `Result` のほかに `Response` も返せる（その場で答える。プリフライト・レート制限など）。`redirect()`・`error()` も使える
- `sequence(a, b, c)` で `handle` を重ねられる（`hooks.ts` でも使える）
- 定義していないメソッドの要求（`OPTIONS` など）もミドルウェアを通ってから 405 になる。Bun でも同じ
- 事前レンダリングのページはファイルから返すので、要求のときには入らない（ビルドのときに 1 回通る）。見つからないパス（404）には `hooks.ts` だけが入る
- `+middleware.ts` はサーバーだけで動き、クライアントには配らない

### 入力の検証（`v` と Standard Schema）

`@wingfold/kit` の `v` で入力の形を書ける（依存なし）。zod・valibot・ArkType など [Standard Schema](https://standardschema.dev) に従うライブラリのスキーマもそのまま使える（`v` も Standard Schema）。

```ts
import { type Infer, v } from "@wingfold/kit";

export const NewTodo = v.object({
  title: v.string({ min: 1, max: 50 }),           // 前後の空白は落とす
  priority: v.enum(["low", "normal", "high"]).default("normal"),
  due: v.string({ pattern: /\d{4}-\d{2}-\d{2}/ }).optional(),
  tags: v.array(v.string(), { max: 3 }).optional(),
});
export type NewTodo = Infer<typeof NewTodo>;      // 出力の型。InferInput は送る側の型
```

- `v.string({ min, max, email, url, pattern })`・`v.number({ min, max, int })`・`v.int()`・`v.boolean()`・`v.enum([...])`・`v.literal(x)`・`v.array(item, { min, max })`・`v.object(shape, { strict })`・`v.file({ maxBytes, types })`・`v.custom(test)`。`.optional()`・`.nullable()`・`.default(x)`・`.refine(ok, message)`
- フォーム・クエリ・パスの値は文字列なので、`v` は `"42"` を数、`"on"`（チェックボックス）を真偽値、同じ名前の項目を配列として読む（`a.b`・`items.0.q` は入れ子）。zod では `z.coerce` を
- 問題は `{ path: "items.0.title", message: "Required" }` の形で返る（メッセージは英語）

### エンドポイント単位のミドルウェアと検証（`endpoint()`・`action()`）

```ts
// app/routes/api/todos/+server.ts
import { endpoint, rateLimit, v } from "@wingfold/kit";
import { auth } from "../../../lib/auth.server.ts";

export const GET = endpoint({ query: v.object({ done: v.boolean().optional(), limit: v.int({ max: 100 }).default(20) }) }, (ctx, { query }) =>
  todos.filter((t) => query.done === undefined || t.done === query.done).slice(0, query.limit),
);

export const POST = endpoint({ use: [auth, rateLimit({ max: 5 })], body: NewTodo }, (ctx, { body }) =>
  save({ ...body, owner: ctx.locals.user.name }),    // ctx.locals.user に型が付く
);
```

- `use`：そのメソッドだけに入るミドルウェア（順に外側から）。`params`・`query`・`body`：検証してから handler に渡す。合わないときは 400 `{ error: "invalid", where: "body", issues: [...] }`
- `body` は JSON でもフォーム（urlencoded・multipart）でもよい
- `derive((ctx) => ({ user }))`：`ctx.locals` に値を足すミドルウェア。`use` に入れると handler の `ctx.locals.user` に型が付く。`error(401)` で止められる。`Handle` でもあるので `hooks.ts`・`+middleware.ts` でも使える
- `hooks.ts`・`+middleware.ts` が入れる値の型は `declare global { namespace WF { interface Locals { user?: User } } }` で書く
- フォームのアクション：`action({ use, form: Schema }, (ctx, data) => …)`。合わないときはページの `form` に `{ invalid: true, issues, errors: { name: "…" }, values }`（400）。`errors` は項目ごとの最初のメッセージ、`values` は送られた値（フォームに入れ直す用）

### 型付きクライアント（`app/$api.ts`）

`wingfold kit build`（と `wingfold kit dev`）は `routes/**/+server.ts` から `app/$api.ts` を書く。ページから型の付いた呼び出しでエンドポイントを使える。`wingfold check --types` も同じファイルを書く。

```ts
import { api, ApiError } from "../../$api.ts";

const todos = await api("/api/todos").GET({ query: { limit: 10 } });   // 型：GET が返す値（Date は文字列に）
await api("/api/todos").POST({ body: { title: "牛乳" } });             // body の型：NewTodo の入力（priority は省ける）
await api("/api/todos/:id").PATCH({ params: { id: 3 }, body: { done: true } });
```

- パスはサーバーが照合する形（`[id]` は `:id`）。存在しないパス・メソッド、足りない `params`・`body`、型の合わない値は型エラー
- `endpoint()` の handler：引数は `params`・`query`・`body` のスキーマの入力の型、戻り値は handler の値を JSON にした型。ふつうの `export function GET(ctx)`：戻り値の型だけ
- 2xx 以外は `ApiError`（`status` と、JSON ならその中身の `body`）を投げる。`body` に `FormData` も渡せる
- ブラウザ用（相対 URL で `fetch`）。サーバーの `load` からは関数を直接呼ぶ
- 型は `import type` だけなので、サーバーのコードはクライアントに入らない。中身が変わったときだけ書き直す（`wingfold kit dev` の監視が回り続けない）

### OpenAPI の生成

`endpoint()` に渡したスキーマから、エンドポイントの OpenAPI 3.1 の文書を作る。`app/wf.json` で有効にする：

```json
{ "openapi": { "title": "Wingfold demo API", "version": "1.0.0", "docs": "/api-docs" } }
```

- `/openapi.json`（`path` で変えられる）で文書を返す。最初のリクエストで一度だけ作って保持する
- `docs`：そのパスで Swagger UI（jsDelivr から読む）を出す。省くと `wingfold kit dev` のときだけ `/api-docs` に出し、本番のビルドでは出さない（`false` で開発時も出さない）
- `"openapi": true` だけでもよい（タイトルはアプリの名前、バージョンは 1.0.0）。`description`・`servers` も書ける
- 既存のルートと同じパスはビルドが止まる

文書に入るもの：

| | |
|---|---|
| パス | `+server.ts` のルート（`[id]` は `{id}`）とメソッド。ページは入らない |
| `params`・`query` | パラメーターと、その型・範囲・既定値・必須か。`endpoint()` を使わない関数は、パスのパラメーターを文字列として |
| `body` | JSON とフォーム（ファイルがあれば multipart）の本文 |
| `response` | 返す値のスキーマ（文書のためだけで、検証はしない） |
| `doc` | `summary`・`description`・`tags`・`deprecated`、ほかの応答（`{ 404: "ありません" }`） |
| 400 | 入力のスキーマがあるときは、検証エラーの形も |

```ts
export const GET = endpoint(
  { params: v.object({ id: v.int({ min: 1 }) }), response: TodoOut, doc: { summary: "Todo を 1 件", tags: ["todos"], responses: { 404: "ありません" } } },
  (_ctx, { params }) => todos.find((t) => t.id === params.id) ?? error(404, "ありません"),
);
```

- スキーマは Standard JSON Schema（`~standard.jsonSchema`）で JSON Schema にする。`v` も対応した（`S["~standard"].jsonSchema.input({ target: "draft-2020-12" })`、draft-07 も）。zod 4・ArkType はそのまま、valibot は `toStandardJsonSchema()` を通す。対応しないスキーマは「何でもよい」になる
- `v.custom(test, message, schema)` の 3 つ目で、その JSON Schema を書ける（`{ type: "string", format: "date-time" }` など）
- `securityHeaders({ csp })` で CSP を付けているときは、Swagger UI のページに jsDelivr を許可する

### WebSocket（`+socket.ts`）

ルートのフォルダに `+socket.ts` を置くと、そのパスで WebSocket を受ける。Node・Bun・Deno・Workers で同じに動く。

```ts
// routes/chat/[room]/+socket.ts
import { publish, socket, v } from "@wingfold/kit";

export default socket(
  {
    use: [auth],                                       // 接続の前のミドルウェア（locals も型付き）
    params: v.object({ room: v.string({ max: 20 }) }),
    query: v.object({ name: v.string().default("guest") }),
    input: v.object({ text: v.string({ min: 1, max: 200 }) }),   // クライアントが送るもの：検証する
    output: v.object({ kind: v.enum(["joined", "said", "left"]), name: v.string(), text: v.string().optional() }), // 送るもの：型だけ
  },
  {
    open(ws) { ws.subscribe(ws.params.room); },
    message(ws, m) { publish(ws.params.room, { kind: "said", name: ws.query.name, text: m.text }); },
    close(ws, code, reason) { … },
  },
);
```

ブラウザからは型付きクライアント（`app/$api.ts` の `socket`）で：

```ts
import { socket } from "../../$api.ts";

const chat = socket("/chat/:room").connect({ params: { room: "lobby" }, query: { name: "ada" } });
chat.on((e) => console.log(e.kind, e.name, e.text));   // e の型：output
chat.send({ text: "こんにちは" });                        // 引数の型：input（開く前に送ったものは開いてから送る）
await chat.opened;
chat.close();
```

- **接続を受け入れる前**に、HTTP のリクエストと同じ順で確かめる：`Origin`（ほかのサイトのページがユーザーのクッキーで開けないように。`"csrf"` の設定に従う）→ `params`・`query` → `hooks.ts` → `+middleware.ts` → `use`。どれかが答えを返したら（401 など）、その答えで断る
- メッセージはどちらの向きも JSON（`Uint8Array` はバイナリのまま）。`input` に合わないものはハンドラーに渡さず、送った側に `{ error: "invalid", issues }` を返す
- `ws`：`send`・`close`・`subscribe`・`unsubscribe`・`publish`（自分以外に）、`params`・`query`・`ctx`（クッキー・`locals`・`ip`）。どこからでも `publish(topic, value)`（エンドポイントやアクションから送れる）
- ハンドラーの例外はサーバーのログに出し、その接続を 1011 で閉じる
- Node は WebSocket のサーバーを持たないので、プロトコル（RFC 6455：ハンドシェイク・フレーム・分割・ping/pong・閉じる手順）を Kit が実装した（圧縮の拡張はなし、1 メッセージ 16 MB まで）
- トピックはサーバーのプロセスのメモリにある。プロセスが複数あるときは、プロセスをまたぐ仕組み（Redis など）が要る
- **Workers の制限**：接続はそれを開いたリクエストの中からしか書けない。自分の接続への `send` は動くが、ほかの接続への `publish` は届かない（Durable Objects が要る）
- 同じフォルダに `+page.wf` や `+server.ts` があってもよい（WebSocket を求めるリクエストだけが `+socket.ts` に行く）。OpenAPI の文書には入らない

### セッションと認証（`session()`）

ログインした人の情報を Cookie に入れて持つ。Web Crypto だけを使うので、4 つの実行環境で同じに動く。

```ts
// lib/session.server.ts
import { type Session, session, v } from "@wingfold/kit";

export interface User { id: number; name: string }
declare global { namespace WF { interface Locals { session?: Session<User>; user?: User } } }

export const login = session<User>({
  secret: env.SESSION_SECRET,          // $env.server.ts から。32 文字以上。配列なら先頭で暗号化し、全部で開く（鍵の入れ替え）
  maxAge: 60 * 60 * 24,                // 秒（既定 7 日）
  schema: v.object({ id: v.int(), name: v.string() }),   // 読んだときに確かめる（合わなければセッションなし）
});
```

```ts
// hooks.ts や +middleware.ts：ctx.locals.session を置く
export const handle = login;

// ログイン・ログアウト（アクション）
ctx.locals.session!.set({ id: 1, name: "ada" });   // Cookie を書く
ctx.locals.session!.destroy();                     // Cookie を消す
ctx.locals.session?.data                           // ログインしている人、または null

// ログインしている人だけ：ctx.locals.user（型付き）、いなければ 401
export const GET = endpoint({ use: [login.required()] }, (ctx) => ctx.locals.user.name);
// ページなら、いなければログインのページへ
export const handle = login.required({ redirect: "/login" });
```

- Cookie の中身はデータそのものを **AES-256-GCM で暗号化**したもの（鍵は秘密の値から HKDF で作る）。ブラウザからは読めず、書き換えると開けなくなる（セッションなしになる）。期限は Cookie の中にも入っていて、古い Cookie を使い回しても期限切れになる
- 既定は `HttpOnly`・`SameSite=Lax`・`Path=/`（localhost 以外では `Secure`）。`rolling: true` で、リクエストのたびに期限を延ばす
- Cookie に入るのは約 4 KB まで（超えると例外）。入れるのは id などだけにする
- 秘密の値が短い（32 文字未満）と、`session()` を作った時点で例外（関数で渡したときは最初に読んだとき）
- Cookie を読むので、そのリクエストのページはキャッシュされない（「ページのキャッシュ」）。フォームの送信は CSRF の確認（最初から有効）が守る
- パスワード：`hashPassword(password)`（PBKDF2-SHA-256・60 万回・ランダムな salt。`pbkdf2$回数$salt$hash` の文字列）と `verifyPassword(password, stored)`（一定時間で比べる）。Workers の無料プランは 1 リクエストの CPU 時間が短いので、回数を減らすか有料プランで

サンプル：`/account`（ログイン・ログアウト。名前 ada、パスワード lovelace）、`/api/me`（ログインしている人だけ）。

### 型付きの環境変数（`app/wf.json` の `"env"`）

使う環境変数を `app/wf.json` に書くと、ビルドが型付きのモジュールを 2 つ作る。

```json
{ "env": {
    "SESSION_SECRET": { "min": 32 },
    "DATABASE_URL": { "type": "url", "optional": true },
    "TODO_LIMIT": { "type": "int", "default": 20, "min": 1, "max": 100 },
    "MODE": { "type": "enum", "values": ["dev", "prod"], "default": "dev" },
    "PUBLIC_SITE_NAME": { "public": true, "default": "Wingfold demo" }
} }
```

```ts
import { env } from "../$env.server.ts";   // サーバーのコードだけ：env.SESSION_SECRET（string）、env.TODO_LIMIT（number）
import { env } from "../$env.ts";          // どこでも：env.PUBLIC_SITE_NAME（ビルドの時点の値）
```

| | `app/$env.server.ts` | `app/$env.ts` |
|---|---|---|
| 中身 | `public` でない変数 | `"public": true` の変数 |
| 値を読むとき | サーバーの起動時（Node・Bun・Deno は `process.env` など、Workers は Worker の vars・secrets） | ビルドの時点（ビルドの環境 → `app/.env` → `default`） |
| 間違い・不足 | 起動を止め、すべての問題を並べる（`SESSION_SECRET: the length must be at least 32` など） | ビルドを止める |
| ブラウザ | 読み込めない（下） | 使える |

- 型：`string`（既定）・`int`・`number`・`boolean`（true/1/yes/on と false/0/no/off）・`url`・`enum`（`values`）。`min`・`max` は文字列なら長さ、数なら値。`optional`（なければ `undefined`）・`default`（`default` もビルドの時点で確かめる）
- 空の値はないものとして扱う
- `wingfold kit dev` は `app/.env` をサーバーに渡す（すでに環境にあるものが優先。`.env` を変えたら `wingfold kit dev` を起動し直す）。本番は実行環境の環境変数で
- 秘密の値に `default` を書かない（サンプルの `SESSION_SECRET` の既定値はデモのためだけ）

**サーバー専用のファイルをブラウザ側から読み込めない**：ブラウザで動くコード（`.wf` のコンポーネント、ブラウザ向けの `.ts`）が、`*.server.ts`（`$env.server.ts` も）・`hooks.ts`・`+page.ts` などのルートのサーバー側のファイルを読み込むと、ビルドが止まる（秘密の値やデータベースのコードがブラウザに渡らないように）。`import type` や、型だけの `import { type User }` は消えるので使える。

### 多言語対応（`app/wf.json` の `"i18n"`）

```json
{ "i18n": { "locales": ["ja", "en"], "default": "ja" } }
```

言語ごとに `app/i18n/<言語>.json` を置く：

```json
{
  "greeting": "こんにちは、{name} さん",
  "cart": {
    "items": { "=0": "カートは空です", "other": "カートに {count} 個" },
    "add": "1 個追加"
  }
}
```

```html
<script lang="ts">
  import { href, locale, n, t } from "../../$i18n.ts"
  let count = $state(0)
</script>

<p>{t("cart.items", { count })}</p>                      <!-- 状態に合わせて変わる -->
<p>{n(1234.5, { style: "currency", currency: "JPY" })}</p>  <!-- ￥1,235 / $1,234.50 -->
<a href={href("/about", "en")}>English</a>               <!-- /en/about -->
```

- **URL**：`/en/about` は英語の `/about`（すべてのルートが各言語の接頭辞の下でも動く）。既定の言語は接頭辞なし（`/ja/about` は 404）。`ctx.locale` でリクエストの言語。`<html lang>` も言語に合わせる
- **型**：ビルドが `app/$i18n.ts` を作る。キーと引数が型になる（`t("greeting")` は `{ name }` がないので型エラー、`t("nope")` も）。複数形のメッセージは `count: number` が要る
- メッセージ：`{名前}` に値を入れる（数は言語に合わせて書式化）。入れ子のオブジェクトは `cart.add` のようなキー。複数形は `zero`・`one`・`two`・`few`・`many`・`other`（`other` は必須）と `=0` のような数そのもの（`Intl.PluralRules` で選ぶ）
- `n()`・`d()`：数と日付をページの言語で（`Intl.NumberFormat`・`Intl.DateTimeFormat`）
- サーバーのコード（`load`・アクション・エンドポイント）は `translator(ctx.locale)` の `t`・`n`・`d` を使う（コンポーネントの描画以外は並行して動くので）
- ビルドが既定の言語と比べて、訳のないキー・余分なキー・`{…}` の違いをターミナルに出す。訳のないものは既定の言語の文になる
- **ブラウザに送るのは、そのページの言語のメッセージだけ**（最初のページの HTML に入る。ページ間の移動では送り直さない）。別の言語へのリンクは、ルーターが取らずに普通に読み込む
- 事前レンダリングのページはすべての言語で作る（`/about` も `/en/about` もファイルになる）

リポジトリのサンプルアプリ（`examples/kit-app`。既定の言語は `ja`）：`/i18n` と `/en/i18n`。

### 定番のミドルウェア

どれも `Handle` なので `hooks.ts`・`+middleware.ts`・`sequence()`・`endpoint({ use })` で使える。

```ts
export const handle = sequence(logger(), securityHeaders({ hsts: true }));
```

| | |
|---|---|
| `cors({ origin, methods, headers, expose, credentials, maxAge })` | プリフライト（`OPTIONS`）に答え、`Access-Control-*` を付ける。`origin` は `"*"`・一覧・関数 |
| `rateLimit({ max, window, key })` | クライアントごと（既定は `ctx.ip`）に `window` ミリ秒で `max` 回まで。超えると 429 と `Retry-After`、`RateLimit-*` ヘッダー。数えるのはそのプロセスのメモリ（プロセスや Workers のインスタンスごと） |
| `csrf({ allow })` | 下の「CSRF」と同じ確認をそこだけで（`"csrf": false` にして一部のルートだけ守るとき） |
| `securityHeaders({ hsts, frame, csp, referrer, permissions })` | `X-Content-Type-Options`・`Referrer-Policy`・`X-Frame-Options`・`Cross-Origin-Opener-Policy`・`Permissions-Policy`（と指定した HSTS・CSP）。ハンドラが付けたものは上書きしない |
| `logger(log)` | `GET /users/1 200 3.2ms` を 1 行ずつ |
| `bodyLimit({ max, chunked })` | `Content-Length` が `max` バイトを超えると 413。長さのない（chunked の）本文は 411（`chunked: true` で通す） |

- `ctx.ip`：クライアントのアドレス（Node・Bun・Deno は接続のもの、Workers は `cf-connecting-ip`）。プロキシの後ろではプロキシのアドレスなので、`rateLimit({ key: (ctx) => … })` で `X-Forwarded-For` などを（プロキシが付けるときだけ）
- `app/hooks.ts` と `*.server.ts` はサーバーだけのファイル（クライアントには配らない）

### CSRF（最初から有効）

ほかのサイトのページが CORS なしで送れるリクエスト（`POST`・`PUT`・`PATCH`・`DELETE` で、本文がフォーム（urlencoded・multipart）か `text/plain`、または本文なし）は、`Origin` がこのサーバー自身（`Host` と同じ）でなければ 403 にする。`Sec-Fetch-Site: same-origin` なら通す。`hooks.ts`・`+middleware.ts`・アクション・エンドポイントより先に確かめるので、拒んだリクエストはアプリのコードに一切届かない。

- JSON などそれ以外の本文は、ほかのサイトからはプリフライト（CORS）が要るので、ここでは拒まない（`cors()` の設定が守る）
- `Origin` のない送信も拒む（いまのブラウザはフォームの送信に必ず付ける）。curl やサーバー間の呼び出しは `Origin` を付けるか、`"csrf"` の設定で

`app/wf.json` で変えられる：

```json
{ "csrf": { "allow": ["https://partner.example"] } }
```

`allow` のオリジンからも送れる。`"csrf": false` で止める（その場合も `csrf()` をミドルウェアとして一部のルートにだけ付けられる）。形の違う設定はビルドが止まり、何が要るかを示す。

### 開発サーバー（`wingfold kit dev`）

```sh
wingfold kit dev app --port 3000      # Node で起動（--runtime bun / deno も）
```

- アプリのフォルダを見張り、ファイルを保存すると、ビルドし直し（サンプルで約 0.15 秒）、サーバーを起動し直し、開いているページを**その場で更新する（HMR）**
- ビルドが失敗したときは、ターミナルとページの上にエラーを出し、**前の正しいビルドを動かしたまま**にする（直して保存するとエラーが消え、切り替わる）
- 開発用のビルドは minify・事前圧縮・ファイル名のハッシュ・CSS の埋め込みをしない。更新は CLI が出すイベントストリーム（`EventSource`）で伝え、`runtime/hmr.js` が受け取る
- 開発用のビルドはプロジェクトの `.wf/dev-0`・`.wf/dev-1` に交互に書く（サーバーが `import` する npm のパッケージを、プロジェクトの `node_modules` から見つけられるように）
- `wf` を止めると、起動したアプリのサーバーも止まる：Ctrl+C・`kill`（SIGTERM）・端末を閉じたとき（SIGHUP）。Linux では `kill -9` のときも（サーバーを `PR_SET_PDEATHSIG` 付きで起動する）。Rust のサーバーでも同じ

何を変えたかで、更新のしかたが決まる：

| 変えたもの | ページで起きること |
|---|---|
| コンポーネント（`.wf`） | そのコンポーネントだけ、置かれている場所すべてで新しいコードに差し替える。**ほかのコンポーネント・その状態・フォームに入力中の値はそのまま** |
| コンポーネントの `$state` | 差し替えたコンポーネントも、`$state` の値を引き継ぐ（名前と順番が同じとき。変えたときはそのコンポーネントの状態だけ最初から）。中のコンポーネントも同じように引き継ぐ |
| CSS | スタイルシートだけ読み込み直す |
| サーバー（`load`・エンドポイント・`hooks.ts`・`*.server.ts`） | ページのデータだけ取り直し、その場で表示を更新する（コンポーネントは作り直さない） |
| それ以外（ブラウザで動く `.ts`、ルートの追加・削除、`app/static`） | ページを読み込み直す（ターミナルに理由のファイルを出す） |

- WebAssembly にコンパイルされたコンポーネントは、差し替えると状態が最初からになる
- 本番のビルドには何も足さない（ランタイムに差し替えとデバッグパネル用の口だけがあり、brotli 後で約 260 バイト。口は使わないときは `null` で、何も動かない）

#### サーバーのタイムライン（`Server-Timing`）

`wingfold kit dev` のサーバーは、リクエストごとに処理の内訳を記録し、標準の `Server-Timing` ヘッダーでも返す（ブラウザの Network パネルの「Timing」に出る）。

```
server-timing: hooks;dur=0.49, middleware-1;dur=0.41, load-layout-1;dur=0.01, load-page;dur=0.04, render;dur=0.2, total;dur=0.52
```

- 記録は直近の 200 件までサーバーの中に残る。デバッグパネルと拡張機能の「サーバー」タブは、`GET /__wf_dev/timeline?since=<id>` で読む（タブを開いている間だけ、1 秒ごと）
- 本番のビルドは何も記録しない（ヘッダーも `/__wf_dev/timeline` もない。TypeScript 版は `app.dev`、Rust 版は `App::dev` で分かれる）

#### デバッグパネル

`wingfold kit dev` で開いたページの右下に Wingfold のロゴのボタンが出る（Alt+Shift+D でも開閉）。ブラウザの拡張機能は要らない。パネルは Shadow DOM の中にあり、アプリの CSS とは混ざらない。本番のビルドには入らない（`runtime/devtools.js` は開発用のビルドにだけある）。

- **コンポーネント**：ページにあるコンポーネントを木で出す（`<+layout>` → `<+page>` → `<Counter>` のように、どのファイルのコンポーネントかも）。選ぶと、そのコンポーネントの props、`$state`、`$derived` が出る
  - `$state` はその場で書き換えられる。値を JSON で入れて Enter を押す（文字列は `"…"` で囲む）と、ページがすぐ変わる
  - 静的 JS・WebAssembly で動くコンポーネントは値をエンジンの中に持つ。その `$state`・`$derived` も同じように表示・書き換えでき、変化は「更新」に出る
  - 木にはコンポーネントが描く要素とテキストも並ぶ（`<main>` → `<+page>` → `<h1>Users</h1>`）。コンポーネントを含む要素は最初から開き、ほかは ▸ で開く。「DOM」を切るとコンポーネントだけになる
  - 行にマウスを乗せると、そのコンポーネント・要素がページのどこかを枠で示す。「ページで選ぶ」を押してから何かをクリックすると、その要素そのものを選び、木をそこまで開き、属性・大きさ・テキストと、その要素が属するコンポーネントの props・state を出す
  - パネルの大きさは左端・上端・左上の角をドラッグで変えられ（ダブルクリックで元の大きさ）、覚えておく。横に広いときは木と詳細が左右に並ぶ
  - コンポーネントの横の `×N` は、そのコンポーネントの表示が更新された回数
  - コンポーネントの横のラベルは、動いているエンジン：`JS`（実行時に依存を追跡）・`static JS`（静的 JS）・`Wasm`。詳細には、`auto → Wasm (sorts an array)` のように理由も出る
- **更新**：`$state` が変わるたびに、どのコンポーネントのどの名前が何になったかを並べる。「更新を光らせる」をオンにすると、更新されたコンポーネントがページの上で光る（描き直しが多すぎる場所を探すのに）
- **ページ**：いまのページにサーバーが渡したもの（`params`・`data`・`layoutData`・`form`・`error`・`title`・`locale`）を出す。表示したページの記録（最初の読み込み、リンクでの移動、戻る・進む、フォーム送信、サーバーの変更での読み直し）と、それぞれにかかった時間も出す

- **サーバー**：サーバーが受けたリクエスト（ページ・データ・アクション・API）を並べる。行をクリックすると、何に何 ms かかったかを横棒で出す
  - 出るもの：`app/hooks.ts`、各 `+middleware.ts`、各 `load`（どのファイルか）、アクション、エンドポイントの処理、描画（HTML）かデータ（JSON）作り、ページのキャッシュ（`miss`・`hit`・`stale`）、後から送った値（ストリーミング。いつ送ったか）
  - TypeScript のサーバーでも Rust のサーバーでも同じように出る（Rust では `app/hooks.rs`・`+middleware.rs`・`+page.rs` の名前）

コンソールからも同じものを読める：`__wf_devtools.instances()`、`__wf_devtools.at(要素)`（その要素のコンポーネント）、`__wf_devtools.select(id)`、`__wf_devtools.page()`、`__wf_devtools.updates()`、`__wf_devtools.visits()`。Rust のサーバーのアプリでも同じように使える（ブラウザ側は共通）。

#### ブラウザの拡張機能（Wingfold DevTools）

同じパネルを、ブラウザの開発者ツールの中にも出せる（Chrome・Edge）。

入れ方：[Chrome ウェブストア](https://chromewebstore.google.com/)で「Wingfold DevTools」を検索し、「Chrome に追加」を押す。Edge も同じストアから入れられる（Edge が聞いてきたら、ほかのストアからの拡張機能を許可する）。`wingfold kit dev` か `wingfold build --dev` のページで開発者ツールを開くと、「Wingfold」のタブが出る。

ページの中のパネルと同じこと（コンポーネント・更新・ページのタブ、`$state` の書き換え、枠、「ページで選ぶ」、「更新を光らせる」）に加えて、Elements パネルと連携する：

- Elements パネルで要素を選ぶと、そのコンポーネントが Wingfold パネルでも選ばれる
- 「Elements で見る」を押すと、コンポーネントの要素を Elements パネルで選ぶ
- Elements パネルのサイドバーに「Wingfold」の欄が出て、選んだ要素のコンポーネントを出す

拡張機能はページに何も入れない。`window.__wf_devtools` を `chrome.devtools.inspectedWindow.eval` で読む。

まだないもの：

- `{#each}` の行ごとの表示
- サーバー側の記録は、サーバーを起動し直すと消える（`wingfold kit dev` はファイルを変えるとサーバーを起動し直す）

### テスト（`@wingfold/kit/test`）

アプリを**本番と同じビルドのまま、テストのプロセスの中で**呼ぶ。サーバーもポートも使わないので速く、並べて走らせても衝突しない。テストは `node:test` で書き、**`wingfold test`** で動かす（`wingfold create` の雛形は `npm test` = `wingfold test` と `tests/app.test.ts` 入り）。`node --test`・Vitest・Bun のテストでも使える。

```ts
import { testApp } from "@wingfold/kit/test";

const app = await testApp();                       // wingfold kit build app --no-hash を .wf の中へ（プロセスで 1 回。テストファイルは並列に動かせる）
await app.get("/api/hello?name=a");                // Response
await app.post("/api/todos", { title: "x" });      // オブジェクトは JSON
await app.form("/account?/login", { name: "ada", password: "pw" });  // アクション。Set-Cookie は覚えて次に付ける
const page = await app.page("/");                  // { status, html（ハイドレーションの印を除く）, title }
const mod = await app.module("app/routes/+page.ts");   // ビルドしたモジュール：load・actions・GET …
await mod.load(app.ctx({ path: "/users/1", params: { id: "1" }, cookies: { name: "a" } }));
await app.run("cleanup", { days: 1 });            // app/commands のコマンド：引数はコマンドラインと同じように確かめる
const c = await app.render("app/lib/Counter.wf", { start: 1 });  // jsdom の中に描画
await c.click("button");                           // type・fire・find・findAll・text・html・tick・destroy
```

- しくみ：`wingfold kit build` に `--no-hash` を足し（コンポーネントを元のパスで見つけるため）、そのビルドの `fetch` の入口（`packages/kit/src/fetch.ts`。Workers のアダプターと共通にした）を直接呼ぶ。ブラウザ用のモジュールが読む `/_wf/…` は Node のモジュールのフック（`module.registerHooks`、古い Node では `module.register`）でビルドのフォルダに向ける
- 描画したコンポーネントの `fetch("/api/…")` は、それを描画した `testApp()` に届く（Cookie も共通）ので、1 つのテストで複数のアプリやセッションを使える。イベントは `click`・`type`・`fire` で送る（要素に直接送ったイベントから始まる `fetch` は、最後に作った `testApp()` に届く）。WebAssembly のコンポーネントの `.wasm` はビルドから読む。DOM は、テストが用意したもの（happy-dom など）がなければ jsdom を使う
- Bun で jsdom 31 を使うには Bun 1.5 以上が要る。Bun 1.4 では `render()` が `undiciInterceptors.decompress is not a function` で失敗する（Bun 内蔵の `undici` にまだないため）。Bun を上げるか、jsdom 30 を使う
- `testApp({ env })` は環境変数を `process.env` に入れてからアプリを読み込む。`build: false` で既存のビルドを使う。`app`・`out`・`cwd` も指定できる
- 中身はVanilla JS（`packages/kit/test/index.js`、型は `index.d.ts`）：Node は `node_modules` の中の `.ts` の型を外さないため

### コマンドと定期実行（`app/commands`）

サーバーを通さずに動かす処理（DB の掃除、データの取り込み、夜間の集計など）。同じファイルを、手動でも決まった時刻でも動かせる。

```ts
// app/commands/cleanup.ts
import { command, v } from "@wingfold/kit";
import { deleteOldSessions } from "../lib/sessions.server.ts";

export const description = "Delete old sessions";
export const schedule = "0 3 * * *";   // 自動で動かすときだけ書く

export const run = command(
  { days: v.int({ min: 1 }).default(30), dryRun: v.boolean() },
  async ({ args, signal }) => {
    const n = await deleteOldSessions(args.days, { dryRun: args.dryRun, signal });
    console.log(`${n} sessions`);
  },
);
```

```sh
wingfold kit run app                              # 一覧
wingfold kit run app cleanup --days 7 --dry-run   # ソースから実行（app/.env も渡す）
node dist/server/run.js cleanup --days 7          # ビルドしたものを実行（bun、deno run -A でも）
```

- 名前はパスで決まる：`app/commands/db/seed.ts` は `db:seed`。ファイル名とフォルダ名は英小文字・数字・`-`。`_` で始まるものはコマンドにならない（共通の処理の置き場所）
- `run` が受け取るもの：`args`、`signal`（Ctrl+C と SIGTERM で中断になる。遅くとも 10 秒後にプロセスが終わる）、`scheduledAt`（予定の時刻。手動なら `undefined`）。リクエストではないので、`ctx`・`hooks.ts`・`+middleware.ts` はない
- 引数がなければ、普通の `export async function run() { … }` でよい
- 引数は `--days 7` か `--days=7`。`dryRun` は `--dry-run`、配列は同じ引数を繰り返す。スキーマ（`v` か、オブジェクトの Standard Schema）で確かめる。`cleanup --help` で一覧が出る
- 終了コード：0 は成功、1 は失敗（例外）、2 は引数の誤りか知らないコマンド、130 と 143 は Ctrl+C と SIGTERM。DB の接続が残っていても、`run` が終わればプロセスも終わる
- `app/commands` はサーバー専用：中身はブラウザに届かず、ブラウザのコードから import するとビルドが止まる。Web サーバーも読み込まない

**時刻**：`schedule` は cron の書き方の文字列をそのまま書く。5 項目（分・時・日・月・曜日。曜日は 0 が日曜）で、使えるのは数字と `*`・`,`・`-`・`/`。`MON` のような名前、`@daily`、日と曜日の両方の指定は、配置先によって読み方が違うので使えない。

時刻は UTC。`app/wf.json` でタイムゾーンを変えられる：

```json
{ "timezone": "Asia/Tokyo" }
```

| 動かす場所 | 定期実行のしくみ |
|---|---|
| 自分のサーバー | `node dist/server/cron.js`（`bun`、`deno run -A` でも）を Web サーバーとは別に起動する。**起動するのは 1 つだけ**。コマンドごとに別のプロセスで動かし、前の回が終わっていなければその回を飛ばす。止まっていた間の分は動かさない。OS の cron から `run.js` を呼んでもよい |
| Cloudflare Workers | `workers.js` に `scheduled` が付く。ビルドが表示する cron トリガーを Wrangler の設定に書く（足りなければ警告が出る）。UTC で、曜日は名前になる。最後の 1 つをやめるときは `crons = []` と書く（項目ごと消すと、前のトリガーが残る） |
| Vercel（実験的） | ビルドが [Vercel Schedules](https://vercel.com/docs/schedules)（ベータ）の設定と、URL のない関数を書く。動くのは本番のデプロイだけ。開始は数分遅れることがある。Hobby プランは 15 分に 1 回まで |
| Netlify（実験的） | ビルドがコマンドごとに Scheduled Function を書く。実行は 30 秒まで。動くのは公開中のデプロイだけ |

- **実験的**：Vercel と Netlify の定期実行は、実際のデプロイではまだ試していない。使う前に、それぞれの管理画面で実行されたことを確かめる。動かないときは [Issue](https://github.com/me-you/wingfold/issues) へ
- Cloudflare と Netlify は UTC しか扱えないので、ビルドが UTC に直す。夏時間のある地域では両方の時刻を書いておき、正しいほうでだけコマンドを動かす
- 時計が戻る日は、時刻を決めたコマンドは 1 回だけ動く。時計が進んで飛ばされた時刻のコマンドは、その日は動かない
- どの方法も「必ず 1 回だけ」は約束できない。2 回動いても困らないように書くか、先に `scheduledAt` を一意キーで記録する
- **Workers の制限**：コマンドラインがないので、`schedule` のないコマンドは動かせない。本番で手動で動かしたいときは、自分の API から呼ぶ
- **`wingfold kit run` でのバインディング（KV・D1・R2 など）**：`cloudflare:workers` を import するコマンドは、プロジェクトに入っている Wrangler（`npm install -D wrangler` と、`app` の隣の Wrangler の設定）から受け取る。データは `wrangler dev` と同じ手元のもの。設定で `"remote": true` を付けたバインディングは、`wrangler dev` と同じく本物につながる。起動が 1〜2 秒延びるのは、そうしたコマンドだけ。Wingfold は Wrangler に依存しない。`$env.server.ts` は今までどおり `app/.env` を読む

### エラーとリダイレクト

`load` や API の中で、SvelteKit と同じように書く：

```ts
import { error, redirect } from "@wingfold/kit";

export function load(ctx: Ctx) {
  if (ctx.params.id === "0") redirect(303, "/users/1");
  if (!/^\d+$/.test(ctx.params.id)) error(404, `ユーザー「${ctx.params.id}」はいません`);
  return { id: Number(ctx.params.id) };
}
```

- `redirect(status, location)`：その状態コードと `location` ヘッダーで返す
- `error(status, message)`：ページなら、そのページから見て一番近い `+error.wf` を、そのフォルダまでのレイアウトの中に、その状態コードで表示する。エラーページは `error`（`status`・`message`）を受け取る。API なら `{ "message": … }` を JSON で返す
- 想定外の例外は 500 として同じエラーページを出す（例外の中身は画面に出さず、サーバーのログにだけ出す）
- どのルートにも合わない URL は、`routes/+error.wf` を 404 で表示する
- エラーページもハイドレーションされる。レイアウトの `load` 自体が失敗したときは、レイアウトなしでエラーページだけを出す
- ページ間の移動中：リダイレクトはブラウザの中でその先へ移る（リダイレクトする URL は履歴に残らない）。タイトルも移動に合わせて変わる

**クライアントでのエラーページ**：ページ間の移動中に `load` が `error()` を投げたとき、フォームのアクションが `error()` を投げたときは、ページを読み込み直さずに、一番近い `+error.wf` をそのレイアウトの中にその場で出す。

- データだけの要求へのエラー応答は、エラーページの表示に要るもの（`error`・そのレイアウトの `layoutData`・タイトル・`<meta>`・`<link>`）を JSON で返す。ルーターは、各ページの近くのエラーページのコンポーネントを `/_wf/routes.js` で知っている
- 共通のレイアウトはそのまま残る（DOM も状態も）。アクションは 1 回しか実行されない
- エラーページのレイアウト自体の `load` が失敗したとき、または通信に失敗したときだけ、その URL を普通に読み込む

### ファイル名のハッシュと長期キャッシュ

クライアント用のファイルはすべて、内容のハッシュを付けた名前で出す（`+page.js` → `+page.3f9c0a1b2d.js`、`page.wasm` → `page.ce8eec6035.wasm`）。

- 内容が同じなら同じ名前、変わったら別の名前になるので、ブラウザや CDN に **1 年間・`immutable`** でキャッシュさせられる。Node・Bun・Deno のアダプターは `/_wf/` のハッシュ付きファイルに `Cache-Control: public, max-age=31536000, immutable` を付け、Workers 用には同じ指定の `client/_headers` を出す
- ハッシュは、そのファイルが参照するファイルの**新しい名前を書き込んだ後の**内容から作る。下のコンポーネントやランタイムが変われば、それを読み込むファイルの名前も順に変わる（古い名前のまま新しい中身を読むことがない）
- 参照は、ほかのクライアント用ファイルを指す文字列（`"/_wf/…"`、`"./…"`、`"../…"`）を書き換える。import、`new URL("./x.wasm", import.meta.url)`、ルート表のモジュールの一覧、サーバー側の `app.js` のモジュールの一覧・先読み・開始用スクリプトが対象。互いに読み込み合うモジュール（循環）は、自分の内容だけで名前を付ける
- 同じソースからは同じ名前になる（ビルドを 2 回して確かめている）。元の名前と新しい名前の対応は `dist/manifest.json` に出す
- ハッシュは FNV-1a（64 ビットのうち 40 ビット）。キャッシュの区別のためで、改ざんの検出には使わない

### ストリーミング（`load` が返す Promise を後から送る）

`load` が返すデータの中の **Promise は待たずに**ページを送る（入れ子の中の Promise も。`{ author: { followers: promise } }` など）。ページの `{#await}` は待っている間の部分で描かれ、値はそれぞれ決まった順に、同じ応答の続きとして送られる。

```ts
export function load(ctx: Ctx) {
  return {
    now: "すぐに出る部分",
    posts: db.posts(),        // Promise: 待たずに送る
  };
}
```

```html
{#await data.posts}
  <p>読み込み中…</p>
{:then posts}
  {#each posts as p (p.id)}<li>{p.title}</li>{/each}
{:catch e}
  <p>{e.message}</p>
{/await}
```

- **最初のページ**：ページの HTML（待っている間の表示）をまず送り、各値は決まった順に `<script>__wf.s(番号, 成否, 値)</script>` として同じ応答の続きに書く。ページのデータの中では Promise は `{"__wf_p": 番号}` の目印になる
- **クライアントは途中から動く**：ページ全体の受信を待たずにハイドレーションを始めるので、遅いデータを待っている間も、表示済みのボタンや入力欄を操作できる。届いた値から `{#await}` が切り替わる。仕組み：開始用のスクリプトは、モジュールスクリプトではなく、動的 import を使う普通のスクリプトにしてある（モジュールスクリプトは文書を読み終えるまで動かないため）。Chrome で確かめた結果：待機中の表示が 159 ms で出て、レイアウトのボタンも押せる状態のまま、1.5 秒後に値が入る
- **動き始める前の操作を失わない**：クリック・入力・チェック・選択・Enter・送信を、`<head>` の小さなスクリプトが覚えておき、ページが動き始めたら順にコンポーネントへ渡す。書くことは何もない
    - 入力した文字はそのまま残り、`bind:value`・`bind:checked` にも入る
    - ブラウザ自身の動き（チェックが付く、リンクで移る）はすぐに行われ、あとで動くのは自分で書いたハンドラーだけ。渡されるのは元の値（`key`・`clientX` など）を持つ `Event` で、`preventDefault()` をしても、ブラウザが済ませた動きは変わらない
    - `action` か `method` を書いたフォームは、JavaScript がないときと同じく、すぐサーバーへ送る。それ以外のフォームは、動き始めてから送信する（`onsubmit` が受け取る）。JavaScript を読み込めなかったときは、ブラウザが送信する
    - 覚えるもの：`click`・`input`・`change`・`submit` と、Enter の `keydown`。ホバー・スクロール・ドラッグ・ほかのキーは覚えない
- **ページ間の移動**：データだけの要求には、NDJSON（1 行目がページのデータ、2 行目以降が `{"p": 番号, "ok": 成否, "v": 値}`）で返す。ルーターは 1 行目でページを出し、残りは届いたときに反映する
- 失敗（reject）した Promise は、そのメッセージを持つ `Error` として `{:catch}` に届く
- `redirect()`・`error()` も使える：状態コードは `load` が返した時点で決まり、後から送るのは Promise の値だけなので
- Promise を返さないページは 1 回で送る
- 入れ子の Promise は、データを JSON にするときに見つける（その間だけ `Promise.prototype.toJSON` を置いて、出会った Promise に番号を振る）。データを別に走査しないので、Promise のないページの描画にかかる時間の増え方は **約 1 µs**（20 件のデータの JSON 化が 1.8 → 3.0 µs）
- 4 つの実行環境すべてで動く（Node は `res.write`、Bun・Deno・Workers は `ReadableStream`）

### `<head>` の `<script>` と JSON-LD

`+page.ts`・`+layout.ts` から `scripts()` と `jsonld()` を出すと、`<head>` に入る。

```ts
// 検索エンジン向けの構造化データ → <script type="application/ld+json">
export function jsonld({ data }) {
  return { "@context": "https://schema.org", "@type": "Person", identifier: data.id, name: data.name };
}

// 外部のスクリプト → <script src="…" async>
export function scripts() {
  return [{ src: "https://cdn.example.com/profile-card.js", async: true }];
}
```

- 順序はレイアウト（外側から）→ ページ。`jsonld()` は 1 つのオブジェクトでも配列でもよく、全部を並べる
- `scripts()` の属性は `true` なら名前だけ（`async`）、`false` なら出さない。同じ `src` は 1 回だけ（レイアウトとページの両方にあっても）
- JSON-LD の中の `</script>` などは、ページデータと同じくエスケープする
- **ページ間の移動**：ルーターは JSON-LD を新しいページのものに入れ替え、外部スクリプトは**まだ読み込んでいないものだけ足す**（一度動いたスクリプトはタグを消しても元に戻らないので、消さない）

### 事前レンダリング（ビルド時に HTML を作る）

`+page.ts` に `export const prerender = true` と書くと、`wingfold kit build` がそのページを 1 回描いてファイルにする（`+layout.ts` に書けばその下のすべてのページ。ページ側の `false` が優先）。

```ts
// routes/docs/[slug]/+page.ts
export const prerender = true;

// パラメーターのあるルートは、作るものを並べる
export function entries() {
  return [{ slug: "intro" }, { slug: "routing" }];
}

export function load(ctx: Ctx) { … }
```

```text
/             → dist/client/index.html     と dist/client/__data.json
/about        → dist/client/about.html     と dist/client/about/__data.json
/docs/intro   → dist/client/docs/intro.html と dist/client/docs/intro/__data.json
```

- **多言語**：`app/wf.json` に `"i18n"` があると、各ページをすべての言語で作る。`/en/about` → `dist/client/en/about.html` と `dist/client/en/about/__data.json`（既定の言語には接頭辞がない）
- `load` が返す Promise は（入れ子のものも）**すべて待ってから**描く。ファイルには値が入っていて、`{#await}` は最初から `{:then}` の部分になる
- **Node・Bun・Deno**：そのページへの GET（クエリなし）はファイルをそのまま返す（`load` も描画も走らない）。クエリ付き（`/about?x=1`）や、`entries()` にないパス（`/docs/zzz`）は、いつもどおりその場で描く
- **Cloudflare Workers**：`dist/client` が Static Assets なので、ファイルは Worker を通らずに配信される。**サーバーなしの静的ホスティングにもそのまま置ける**
- **ページ間の移動**：ルーターは事前レンダリングのルートでは `/<パス>/__data.json` を取りに行く（静的ホスティングでも動く）。なければ（`entries()` にないパス）サーバーにいつもどおり聞く
- 事前レンダリングは、ビルドしたサーバー（`dist/server/_wf/kit/prerender.js`）を **Node.js**（なければ Bun、`WF_JS` で指定も）で動かして行う。事前レンダリングのページがないアプリでは何も動かさない
- できないもの（ビルドが失敗する）：フォームのアクションがあるページ、Cookie を設定するページ、200 以外になるページ（`redirect()`・`error()`）、`entries()` のないパラメーター付きのルート
- 事前レンダリングのときの `ctx` は、Cookie もヘッダーもない GET。レイアウトの `load` が Cookie を読んでいても、ファイルには「Cookie なし」の結果が入る

### ページのキャッシュ（`export const cache`）

事前レンダリングできない（データが変わる）ページを、一度描いたらしばらくメモリから返す。

```ts
// +page.ts（+layout.ts に書けば、その下のすべてのページ）
export const cache: PageCache = 60;                     // 60 秒
export const cache: PageCache = { maxAge: 60, staleWhileRevalidate: 600, vary: ["accept-language"] };
```

| ページの古さ | 返し方 |
|---|---|
| `maxAge` 秒まで | 覚えたものをそのまま返す（`load` も描画も走らない。`x-wf-cache: hit`） |
| その後 `staleWhileRevalidate` 秒まで | 覚えたものをすぐ返し、裏で描き直して入れ替える（`x-wf-cache: stale`） |
| それより古い | 描き直す |

- GET だけ。HTML とページ移動用のデータは別々に、パスとクエリ（と `vary` のヘッダー）ごとに覚える。覚えるのは 200 の応答だけ
- **その人のためのページは覚えない**：Cookie を設定した応答、Cookie を送ってきたリクエストで Cookie を読んだ応答（`load`・`hooks.ts`・ミドルウェアのどこで読んでも）。Cookie のないリクエストで読んだ（何もなかった）応答は、**Cookie のないリクエストにだけ**返す。初めての訪問者やログインしていない人には覚えたページ、ログインしている人には毎回その人のページ
- Cookie を読まないページには `Cache-Control: public, max-age=0, s-maxage=…, stale-while-revalidate=…` を付ける（前に置いた CDN も覚える。ブラウザは毎回確かめる）。Cookie を読むページには付けない（CDN は訪問者を見分けられないので）
- そのページのフォームのアクションが成功したら、そのページを忘れる。ほかの場所でデータを変えたときは `invalidate("/todos")`（`invalidate((path) => path.startsWith("/docs/"))`・`invalidate()` で全部）
- 覚えるのはサーバーのプロセスのメモリで、1,000 ページまで（あふれたら一番使われていないものから）。プロセスや Workers のインスタンスごとに別
- ストリーミングのページは、送り終えたものをまとめて覚え、次からは 1 回で返す

### 静的ファイル（`app/static`）

`app/static/` に置いたファイルは、そのままのパスで配信される（`app/static/favicon.svg` → `/favicon.svg`）。

- `dist/client/` にコピーされる。Node・Bun・Deno は、どのルートにも合わないパスでまずファイルを探し（`/x` → `x`・`x.html`・`x/index.html`）、なければ 404 のページ
- `.` で始まる名前、`_wf`・`_headers`・`_redirects`、ディレクトリの外に出るパスは配信しない

### 圧縮（minify と brotli / gzip）

`wingfold kit build` は、クライアントのファイルを小さくして出す（`--no-minify`・`--no-compress` で止められる）。

- **minify**：クライアントの `.js` をすべて oxc で圧縮する（不要な空白・名前の短縮・定数の畳み込み。export の名前とプロパティ名はそのまま）。ハッシュの前に行うので、名前は圧縮後の内容から付く
- **アプリが使うランタイムだけ**：共通の `runtime/index.js` に入るのは、アプリのどれかのモジュールが import する関数だけ。それまで使っていなかった機能（`bind:value` の `<select>` など）を初めて使うとこのファイルが変わるので、ブラウザはデプロイのあとに取り直す。`--no-hash`・`--no-minify` では全部が入る
- **brotli と gzip の事前圧縮**：`dist/client` の `.js`・`.wasm`・`.html`・`.json`・`.css`・`.svg` などの横に、`.br`（brotli 最高圧縮）と `.gz`（gzip 最高圧縮）を書く。小さすぎて得にならないファイルは書かない
- Node・Bun・Deno は、`Accept-Encoding` に `br`（なければ `gzip`）があれば圧縮済みのファイルを `Content-Encoding` 付きで返す（`Vary: Accept-Encoding`）。リクエストのたびに圧縮しないので CPU を使わない
- Workers では Cloudflare が自分で圧縮するので、`.br`・`.gz` は `.assetsignore` でアップロードから外す
- サンプルのアプリで、トップページを開くのに要る JS（ルーターを含むランタイム・ルート表・レイアウト・ページ・コンポーネントの 5 つ）は **61.1 KB → minify で 31.5 KB → brotli で 10.0 KB**（gzip なら 11.1 KB）。クライアントの JS 全体は 72.7 KB が brotli で 27.5 KB
- ビルドの時間：サンプルのアプリ全体（事前レンダリング 6 ページ（2 言語 × 3 ページ）・圧縮込み）で 0.22 秒（リリースビルド）。圧縮を止めると 0.15 秒

### CSS（ページ別の分割・未使用ルールの削除・クラス名の短縮）

`wingfold kit build` は、アプリの CSS をまとめて最適化する。対象は `app/app.css`（自分で書いた CSS、Tailwind が出力した CSS、Bootstrap など）と、各コンポーネントの `<style>`（スコープ付き）。処理は Rust の `wingfold_css`（[Lightning CSS](https://lightningcss.dev/) を使う）。

- **3 段に分ける**：
  - そのページで使うルールを `<head>` に `<style data-wf-css>` で埋め込む（brotli で 14 KB 以内なら。最初の往復で届くので、CSS を待たずに描ける）
  - 2 ページ以上で使うルールは共通ファイル `/_wf/css/app.<hash>.css`
  - そのページだけのルールはページ別ファイル `/_wf/css/p<n>.<hash>.css`
  - ページ別ファイルは共通ファイルのあとに読まれる。そのため、同じページのあとのルールが上書きしうるページ専用のルール（`text-brand-700` のあとに同じプロパティを指定する `dark:text-white` があるなど）は、共通ファイルの元の位置に残す。こうして、同じページの中での上書きの順番は保つ（ページをまたぐ順番が変わりうる場合は、下の「注意」）
  - 埋め込んだページでは、この 2 つを `<link rel="prefetch">` で先に取っておく。埋め込みに収まらないページは `<link rel="stylesheet">` で読む
- **ページの移動**：ルーターが移動先の CSS ファイルを足し、読み込み終わってから画面を切り替える（CSS のない一瞬が出ない）。最初の移動で、埋め込んだ `<style>` は外す（同じルールがファイルにあるので、残すと順番が変わる）
- **未使用ルールの削除**：そのアプリのどのページも出せないクラスを要るセレクターは、セレクター単位で消す。「出せる」とみなすもの：
  - マークアップの `class="…"`・`class="a {b}"`・`class:x`・`class={…}` の中の文字列
  - スクリプトや式の中の文字列にある単語（`const c = ok ? "btn-success" : "btn-primary"` も残る）
  - ページのコンポーネントはレイアウト・エラーページ・`import` した `.wf` までたどる
- **minify**：Lightning CSS の構造の最適化（ルールの結合・短い書き方・不要な接頭辞の削除）。`/*! … */` のライセンス表記は共通ファイルに 1 回だけ残す
- **対象ブラウザ**：既定はここ 5 年ほど（Chrome 90・Firefox 88・Safari 14）。CSS が Tailwind v4 のものなら、Tailwind v4 自体が要る Chrome 111・Firefox 128・Safari 16.4 にする（古いブラウザ向けに書き換えても意味がなく、大きくなるだけなので）
- **事前圧縮**：CSS ファイルも `.br`・`.gz` を横に書き、ハッシュ付きの名前で長期キャッシュする

設定は `app/wf.json`（なくてもよい）：

```json
{
  "css": {
    "mode": "safe",
    "safelist": ["show", "bg-*"],
    "keep": ["js-hook"],
    "presets": ["bootstrap"],
    "inline": 14336,
    "targets": { "chrome": 111, "firefox": 128, "safari": "16.4" }
  }
}
```

- `mode`：`"safe"`（既定。クラス名は変えない）か `"aggressive"`
  - aggressive ではクラス名を短くする（よく使うものから `a`・`b`…）。CSS とマークアップ（サーバー・クライアントの両方の出力）を同じように書き換えるので、ハイドレーションは崩れない
  - コンポーネントのスコープ用のクラス（`wf-1a2b3c`）も短くする
  - コードの文字列に出てくる名前（`classList.add("open")` など）、`keep`・`safelist` にある名前は変えない
- `safelist`：実行時に付くクラス。末尾の `*` は前方一致（`bg-${color}` のように組み立てるクラスはここに書く）。どのページでも消さない
- `keep`：名前を変えないクラス（使っていなければ消す）
- `presets`：`"bootstrap"` で、Bootstrap の JS が付け外しするクラス（`show`・`fade`・`collapsing`・`modal-open` など）を safelist に入れる
- `inline`：埋め込みの上限（brotli 後のバイト数）
- CSS-in-JS は対象外

Tailwind で使うとき：Tailwind CLI などで `app/app.css` に出力してから `wingfold kit build` する（`@source "./routes/**/*.wf";` などで `.wf` を読ませる）。

サイズ（ページで使う CSS。brotli は最高圧縮）：

| | 元 | Wingfold（safe） | Wingfold（aggressive） |
|---|---|---|---|
| Bootstrap 5.3（3 ページの小さなアプリ） | bootstrap.min.css 232 KB（brotli 22.8 KB） | 28.1 KB（**5.4 KB**、埋め込み） | 27.9 KB（5.3 KB） |
| Tailwind v4.3（同じアプリ） | `--minify` 6.0 KB（brotli 1.75 KB） | 5.5 KB（1.63 KB、埋め込み） | 5.4 KB（1.60 KB） |

Tailwind は使うクラスだけを出力するので、削減の幅は小さい。それでも 1 ページ目は CSS のリクエストなしで描ける。

注意：ルールをファイルに分けると、同じ詳細度のルールどうしの順番が元と変わることがある（共通ファイルのあとにページ別ファイルが来る）。順番に頼った上書きがあるときは、`safelist` で共通側に寄せるか、詳細度で書き分ける。

### 画像の最適化

`.wf` の `<img src="/photo.jpg">` で、`src` が `app/static` の JPEG・PNG・WebP を指すものは、`wingfold kit build` が次のようにする（要素は `<img>` のまま。CSS や DOM の形は変わらない）。

```html
<img src="/_wf/img/photo-960.<hash>.webp"
     srcset="/_wf/img/photo-640.<hash>.webp 640w, … /_wf/img/photo-1920.<hash>.webp 1920w"
     sizes="100vw" width="2400" height="1600" loading="lazy" decoding="async" alt="…">
```

- 幅：640・960・1280・1920 px のうち元の幅より小さいものと、元の幅（1920 まで）。`width="320"` を書いた画像は 320 と 640（2 倍の画面用）で、`sizes="320px"`
- `width`・`height` を書いていなければ元の大きさを入れる（読み込み中に配置がずれない）。CSS では `max-width: 100%; height: auto` を
- `loading="lazy" decoding="async"` を足す（`loading` か `fetchpriority` を書いた画像は lazy にしない。最初に見える大きな画像は `fetchpriority="high"` を）
- AVIF：同じ幅の AVIF も作り、Node・Bun・Deno はブラウザが受け取れるとき（`Accept: image/avif`）に WebP の URL で AVIF を返す（`Vary: Accept`）。Workers は WebP だけ
- ファイル名は中身から付くので長期キャッシュ（`immutable`）
- 変換した画像は `app/` の隣の `.wf-cache/img` に残し、次のビルドではそこから使う（`.gitignore` に `.wf-cache/` を）。変換の時間は 1,600 px の写真 1 枚・5 幅で数秒。`wingfold kit dev` では変換しない
- Intel・AMD の CPU で Cargo から入れるとき：`cargo install wingfold_cli` は追加のツールなしで入る。AVIF への変換は npm のバイナリの 1.1〜1.6 倍の時間がかかる（できるファイルは同じ）。[nasm](https://nasm.us) を入れて `cargo install wingfold_cli --features avif-asm` とすれば同じ速さになる。Rust サーバーでは `Cargo.toml` で同じ機能を有効にする：`wingfold_build = { version = "0.1", features = ["avif-asm"] }`。ARM（Apple シリコンなど）は何もしなくても速い。長くなるのはビルドだけで、ページの表示速度は変わらない
- 対象外：`src` が式のもの（`src={url}`）、外部の URL、`srcset` を自分で書いたもの、SVG・GIF

設定は `app/wf.json`：

```json
{ "images": { "widths": [640, 960, 1280, 1920], "quality": 78, "avif": true } }
```

`"images": false` で止められる。サンプルの写真（1,600×1,000 の JPEG 97 KB）は、1,600 px の WebP で 22 KB、AVIF で 11 KB、スマートフォン向けの 640 px の WebP で 8 KB。

### 読み込みを先に始める（Early Hints と先読み）

`load` を待っている間に、ページが使う JS と `.wasm` のダウンロードを始めさせる。

- **HTTP/2**（Node）：環境変数 `TLS_KEY`・`TLS_CERT`（PEM のファイル）を渡すと、`node:http2` の TLS サーバーで動く（HTTP/2 を使えないクライアントには HTTP/1.1）。ブラウザが Early Hints を使うのは HTTP/2 以上だけなので、Early Hints を効かせるにはこちら
- **103 Early Hints**（Node）：`load` が非同期（Promise を返した）のページでは、待っている間に `103 Early Hints` で、ページが使うモジュール（ランタイム・ルート表・レイアウト・ページと、それらが import するコンポーネント）と `.wasm` を `Link` で知らせる。同期の `load` のページ、データだけの要求、GET 以外では送らない
- **`Link` ヘッダー**：同じ内容を HTML の応答にも付ける。Cloudflare はこれを覚えて Early Hints を送る（Workers の場合）。Bun・Deno の専用アダプター（`Bun.serve`・`Deno.serve`）は 103 を送れないので、この `Link` ヘッダーと下の `<link>` だけ
- **Bun・Deno でも 103 と HTTP/2 を使うには**：Node 用の入口 `server/node.js` をそのまま Bun・Deno で動かす（`bun server/node.js`、`deno run --allow-net --allow-read --allow-env server/node.js`）。どちらも `node:http`・`node:http2` で 103 を送れる（Bun 1.4・Deno 2.9 で確かめた）。Bun の `node:http2` はすべてのアドレス（`::`）で待ち受けられないので、TLS のときは `0.0.0.0` で待ち受ける。普段の速さが要るなら専用アダプター、Early Hints が要るなら Node 用の入口、と使い分ける
- **`<head>` の先読み**：`<link rel="modulepreload">`（同じモジュール一式。ページのコンポーネントが使うランタイムの部分 `engine.js`・`heavy.js` も含む）と `.wasm` の `<link rel="preload">`。ファイルの中から次のファイルを見つけるのを待たず、すべて同時に取りに行く。`Link` ヘッダーと 103 に載せるのは先頭の 24 個まで（長いヘッダーを断るプロキシがあるため）で、HTML にはすべて載せる
- **Chrome で Early Hints が効くことを確かめた**（HTTP/2、`load` が 400 ms かかるページ）：サーバーの記録で、ページの要求から **6〜16 ms 後**に、ページが使うモジュールと `.wasm` がすべて要求された（`load` を待っている間）。HTML が届いたあとに同じファイルを取り直すことはなかった（ハッシュ付きの名前と `immutable` のおかげで、先に取ったものがそのまま使われる）。HTTP/1.1 では、HTML が届いてから（約 320 ms 後）要求される
- 確かめるときの注意：Chrome は証明書のエラーを無視している接続では Early Hints を使わないので、自己署名の証明書は `--ignore-certificate-errors-spki-list` で信頼させた。また、DevTools の記録では「ページが使った時刻」が出るので、取りに行った時刻はサーバー側で見る
- `.wasm` の `<link rel="preload">` は HTTP/1.1 でも効く（1 往復 40 ms を再現して、届くのが 253 ms → 103 ms）

### 実行環境ごとにネイティブ

| 実行環境 | 起動 | 方式 |
|---|---|---|
| Bun | `bun dist/server/bun.js` | `Bun.serve` の `routes` にルートをそのまま登録。URL の照合は Bun 自身（Zig）が行い、ハンドラは Response を直接作る。API はメソッドごとに登録するので、未対応のメソッドは Bun が振り分けたうえで 405 になる |
| Node.js | `node dist/server/node.js` | `node:http` を直接使う。リクエストごとに Request / Response オブジェクトを作らない（Node でフレームワークが遅くなる主な原因）。`req.url` からパスを切り出し、生成した照合関数で探して、`writeHead` / `end` で Content-Length 付きで返す。`ctx.request` を使ったときだけ Request を組み立てる |
| Cloudflare Workers | `dist/server/workers.js`（静的ファイルは `dist/client` を Workers Static Assets で配信） | fetch ハンドラ。照合は生成した関数 |
| Deno | `deno run --allow-net --allow-read --allow-env dist/server/deno.js` | `Deno.serve` に fetch ハンドラを渡す。照合は生成した関数。`/_wf/` の静的ファイルは `Deno.readFile` で読み、一度読んだらメモリに置く |

- **ルートの照合関数はビルド時に生成**する：固定のパスは Map で 1 回で引き、パラメータ付きのパスは「区切りの数」で分けてから固定部分を比べる（`/users/new` は `/users/:id` より先）。実行時にルート表を組み立てたり正規表現を回したりしない
- サーバーの処理は、ルートが async でない限り同期のまま進む（Promise を作らない）
- ビルド結果だけで動く：ランタイムとアダプターは `wf` コマンドに組み込まれていて、`dist` に JS として書き出される
- **使うランタイムだけを出力する**：`app/wf.json` に `"runtimes"` を書くと、その入口（`dist/server/<名前>.js`）とアダプターだけを書き出す。書かなければ 4 つすべて。名前は `node`・`bun`・`deno`・`workers`。一度だけ変えたいときは `wingfold kit build … --runtime bun,workers`（`wf.json` より優先）。`--adapter vercel` のときは Node のアダプターを自動で足す。`wingfold kit dev` はこの設定に関係なく動く

```json
{ "runtimes": ["workers", "bun"] }
```

### 配置先（Vercel・Netlify・Leapcell など）

| 配置先 | すること | しくみ |
|---|---|---|
| Vercel | ビルドコマンドは `npm run build` のまま（Vercel のビルドでは `VERCEL=1` なので自動）。手元では `wingfold kit build app --out dist --adapter vercel` | `.vercel/output`（Build Output API v3）を書く。`static/` は `dist/client`（`.br`・`.gz`・`_headers` を除く。圧縮は Vercel がする）、`functions/index.func` は `dist/server` と `node:http` の `(req, res)` のハンドラ（Node.js 22、レスポンスのストリーミング付き）。関数のフォルダは自分の中身しか持てないので、サーバーのコードが読む npm のパッケージ（とその依存）を `node_modules` からコピーする。`config.json` は `_headers` をヘッダーに、事前レンダリングしたページをそのパスに、次に静的ファイル、残りを関数へ |
| Netlify | 同じく自動（`NETLIFY=true`）。初回に手元で `--adapter netlify` を付けてビルドし、できた `netlify.toml` をリポジトリに入れる | `.netlify/v1/functions/wf-server.mjs`（Frameworks API）：`dist/server` の fetch の入口（Workers と同じ `fetch.ts`）を呼ぶ関数。`path: "/*"`・`preferStatic: true` で静的ファイルが先。公開するフォルダは `dist/client`（`_headers` はそのまま効く）。依存のまとめは Netlify がする |
| Leapcell・Render・Railway・Fly.io など（Node のサーバーを動かすところ） | ビルドコマンド `npm install && npm run build`、起動コマンド `npm start`（`node dist/server/node.js`）。ポートは `PORT` の値で待ち受ける（Leapcell は 8080 をすすめているので、ポートの欄と `PORT` を 8080 にそろえる） | 追加のファイルは要らない |
| Cloudflare Workers・Deno Deploy | `dist/server/workers.js`・`dist/server/deno.js` | 上の表 |

- `--adapter` は `vercel` と `netlify`。指定がなければ、ビルドの環境変数（`VERCEL=1`・`NETLIFY=true`）から決める
- `schedule` のあるコマンドの設定も書く（「コマンドと定期実行」）
- Vercel の Node.js の版は `WF_VERCEL_RUNTIME`（例：`nodejs24.x`）で変えられる

### レイアウト

- `+layout.wf` は、そのフォルダ以下のすべてのページを包む。フォルダごとに置けて、外側から順に入れ子になる（`routes/+layout.wf` の中に `routes/users/+layout.wf`、その中に `/users/:id` のページ）
- 各レイアウトは自分の `+layout.ts` の `load` の結果を `data` として受け取る。ページとすべてのレイアウトの `load` はまとめて実行し、どれも同期なら Promise を作らない
- **ページを移動しても、共通のレイアウトはそのまま残る**（DOM も状態も）。`/` から `/users/2` へ移ると、外側のレイアウトは同じ要素のまま `data` だけが更新され、`users` のレイアウトとページが内側に入る。`/users/2` から `/users/1` のように同じページコンポーネントなら、ページも残して `params` と `data` だけを更新する
- しくみ：ページは「レイアウト（外側から順）＋ページ」の並び。サーバー（kit の core）とクライアント（ルーター）が同じ形で実行時に組み立てる：各段は `data`・`params`・`children` を受け取り、レイアウトの `{@render children()}` が次の段を出す
    - クライアントでは各段の `data`・`params`・`children` がシグナルなので、移動では「共通の段は値を更新、最初に違う段の親の `children` を差し替え」るだけで済む
    - サーバーは同じ組み立てを、コンポーネントの差し込み位置の目印付きで出すので、最初のページはそのままハイドレーションできる

### ページ間の移動（クライアント側のルーター）

- アプリ内のページへのリンクは、ページ全体を読み込み直さずに移動する。戻る・進むも同じ
- ルートの照合は、サーバーと同じ生成関数をクライアントにも配って行う（`/_wf/routes.js`）。ルーターは `@wingfold/runtime` にあり、どのページでも使うので、ビルドでは 1 つのファイル（`/_wf/runtime/index.js`）にまとめて書き出す
- 移動先のページのモジュールの読み込みと、データの取得を同時に行う。ページにもレイアウトにも `load` がなければ、サーバーへの問い合わせはしない
- データは同じ URL に `x-wf-data: 1` を付けて取得し、サーバーは HTML の代わりに JSON（`data`・`params`・`layoutData`）を返す
- API やアプリ外へのリンク、新しいタブ・修飾キー付きのクリック、`download` や `rel="external"` のリンクはブラウザに任せる。取得に失敗したときは、その URL を普通に読み込む
- 速い移動が遅い移動に追い越されても、最後にクリックしたページが表示される
- コードから移動するときは `import { navigate } from "@wingfold/runtime/router"` の `navigate(url)`（Kit がブラウザではルーターに、サーバーでは呼ぶと例外の代わりのものにつなぐ。それまでアプリのコードからは読み込めなかったのを直した）

### サーバーレンダリング

- `.wf` をサーバー用にもう 1 度コンパイルし、**HTML を文字列でつなぐだけの関数**にする。DOM の模倣はしない。変わらない部分はコンパイル時に 1 つの文字列リテラルにまとめ、式だけを実行時にエスケープする
- スクリプトは 1 回だけ実行する（`$state`・`$derived` はただの箱）。イベントは書き出さない
- スコープ付き CSS のクラス名・空白の扱いはクライアント用のビルドと同じなので、同じ HTML になる。使われたコンポーネントの CSS だけを `<style>` に入れる
- ページのデータは `<script type="application/json">` に埋め込み（`<` はエスケープ）、クライアントはそれを読んでページをハイドレーションする（下）

### ハイドレーション

最初の表示では、クライアントは**サーバーの HTML をそのまま使い**、イベントと状態だけをつなぐ（要素を作り直さない）。

- サーバーの出力は、クライアントのテンプレートとまったく同じノードに、クライアントが `<!>` の前に差し込む部分の目印だけを足したもの：
    - テキストの差し込み：`<!--t-->値<!---->`（目印があるので、前後の固定テキストとくっつかない）
    - `{#if}`・コンポーネント・`{@render}`：`<!--[-->…<!--]--><!---->`
    - `{#each}`：全体を `<!--[-->…<!--]-->` で囲み、1 行ごとにも `<!--[-->行<!--]-->`
    - 要素の唯一の子が `{式}` のとき（クライアントは textContent を直接書く）は目印なし
- クライアントは、テンプレートを複製する代わりに、テンプレートと既存の DOM を並べてたどり、テンプレートの各ノードに既存のノードを対応させる。テンプレート上の位置で書いたノードの道筋（`$.at`）は、この対応表を通して既存のノードを指す。各ブロックは自分の `[ … ]` の範囲を引き継ぎ、その目印をブロックの両端として使う
- 3 つのエンジン（実行時追跡の JS・静的 JS・WASM）すべてで動く（エンジン側のテキストと一覧も同じ仕組み）
- **一致しなかったときは、サーバーの HTML を捨ててクライアントで描き直す**（警告を 1 回出す）ので、ずれがあっても表示が壊れない
- 目印のぶん HTML は少し増える（20 行の一覧ページで 2,794 → 3,191 バイト。同じ文字列の繰り返しなので圧縮でほぼ消える）。サーバーの速さは変わらない（再計測でも素のサーバーと同じ範囲）
- jsdom での 2,000 行の一覧：ハイドレーション 31 ms、消して描き直す方式 762 ms（jsdom は DOM を作るのが特に遅いので、ブラウザでの差はこれより小さい）

確認：`e2e/hydrate.test.mjs` が、サンプルの 14 コンポーネント（`{#await}` の Loader を含む）× 3 つの実行方式で、サーバー用ビルドの HTML をクライアント用ビルドでハイドレーションし、(1) 一致しない警告が出ない、(2) すべての要素がサーバーのものそのまま（作り直しなし）、(3) 新しく描いたものと同じテキスト、(4) ボタンを 1 つずつ押した結果が新しく描いたものと同じ（状態を `.wf.ts` で共有する TodoItem・TodoList は押さない）、を確かめる。Kit のテストでも、レイアウト付きのページで同じことを確かめている。`wingfold build --ssr` で、コンポーネントをサーバーレンダリング用に単体でビルドできる。自分のサーバーで描くなら `wingfold build src --out server --ssr --runtime @wingfold/runtime/server` で HTML を返す関数 `App(props, r)` ができる。`@wingfold/runtime/server` の `r = context()` が CSS を集める（`r.styles()`）。HTML を `<!--[-->…<!--]-->` で囲み、ブラウザでは同じコンポーネントのクライアント用ビルドで `@wingfold/runtime` の `hydrate(App, el, props)` を呼ぶ。

npm の `@wingfold/runtime` には `src/*.ts` のほかに型を取り除いた `dist/*.js` が入っているので、Node.js からも `node_modules` 経由で読み込める（Node は `node_modules` の中の型を取り除かない）。型は引き続き `src` から読まれる。

`@wingfold/runtime/spa` は、ブラウザだけで動くシングルページアプリ用のルーター。ルートはコードで書き（`/users/:id`・`:slug?`・`*rest`・入れ子の `children`）、`load` はブラウザで動き、レイアウトはページ間で残り（Kit のルーターと同じ）、遅延読み込み・`base`・history と hash の 2 つのモード・スクロール位置の復元・`route()`・`isActive()`・`navigate()` がある。`wingfold build` のコンポーネントと使う。サーバーで描くページは Kit のルーター。

ランタイムは部分に分かれていて、アプリはコンポーネントが使う分だけを読み込む：`@wingfold/runtime`（追跡・DOM の更新・ブロック・ハイドレーション）、`/engine`（静的 JS と WebAssembly のコンポーネント）、`/engine-worker`（`<script worker>`）、`/heavy`（`$derived.heavy`）。import はコンパイラが書く。バンドラーでは設定は要らない。import map を使うときは 4 つとも書くか、`--runtime /wingfold/index.js` でビルドする（ほかの 3 つも同じフォルダから読み込む）。

`@wingfold/runtime/spa/testing` は、ルーターなしで表示中のルートを決めるためのもの（テストや、コンポーネントを単体で表示するツール用）。`setRoute({ path, params?, query?, hash?, pattern? })` が `route()` と `isActive()` の返す値を決め（ルーターがマウントされているときはエラー）、`peekRoute()` は追跡せずに今のルートを読む。

`wingfold build --dev` は各コンポーネントを包み、デバッグパネルに登録する（`@wingfold/runtime/dev`）。パネルと DevTools 拡張がどのページでも使える（コンポーネント・更新、SPA ルーターを使うときはページ）。Kit ではサーバーのデータを出すページとサーバーのタブが増える。

### 計測（Elysia・Hono・素のサーバーとの比較）

同じ 4 つのルートを、oha で 64 接続から 4 秒ずつ、5 回測った（毎秒のリクエスト数、5 回の中央値）。比較相手のページは、テンプレートリテラルで手書きした HTML（2,892 バイト）。Wingfold のページは、モジュールの先読み・ハイドレーション用の目印・`Link` ヘッダーが加わって 3,722 バイト。

| 実行環境 | サーバー | `/`（テキスト） | `/json` | `/users/42`（パラメータ） | `/page/7`（20 件の一覧ページ） |
|---|---|---:|---:|---:|---:|
| Bun | **wingfold kit** | 304,100 | 297,000 | 292,300 | 99,000 |
| Bun | Elysia 1.4 | 348,300 | 320,100 | 322,700 | 102,700 |
| Bun | Hono 4.13 | 315,500 | 278,400 | 262,200 | 100,700 |
| Bun | 素の Bun.serve | 324,600 | 314,900 | 311,200 | 107,900 |
| Node | **wingfold kit** | 111,800 | 107,500 | 98,200 | 60,000 |
| Node | Elysia 1.4（Node アダプター） | 104,700 | 95,400 | 92,500 | 55,500 |
| Node | Hono 4.13（node-server） | 100,300 | 89,100 | 90,600 | 56,100 |
| Node | 素の node:http | 112,400 | 106,300 | 103,400 | 61,100 |

- Bun 1.4.5・Node 22.24、4 コアの Linux（aarch64）の VM で、サーバーと負荷をかける側が CPU を分け合って測った（2026-12-20）。1 回ごとの値は中央値より 10〜20% 低いことがある。すべての回の値は `e2e/bench-server/results/server-2026-12-20.json`
- **Node** では、wingfold kit はどのルートでも Elysia・Hono より速く、素の node:http との差は 5% 程度以内
- **Bun** では、wingfold kit は素の Bun.serve より 6〜8% 程度遅い。API は Elysia が 8〜15% 程度速く、Hono は `/json` とパラメータ付きで遅い。ページは Elysia・Hono と同じ範囲
- Wingfold のページは上のとおり大きく、ルーティング・`load`・ハイドレーション用のデータの JSON 化まで Kit 全体を通る
- 1 リクエストあたりのページ描画（ルートの実行から HTML の文字列まで）は 8〜10 µs（以前の 2 コアのマシンで測定）
- 計測用の一式は `e2e/bench-server`（`npm run bench`）。各サーバーの応答がすべて 200 であることも確かめている

### Kit の今の制限

- `<head>` の `<script>` は外部ファイル（`src`）と JSON-LD だけ。インラインのスクリプトは書けない（CSP を考えて。必要なら静的ファイルにして `src` で）
- ページ間を移動しても、一度読み込んだ外部スクリプトは残る（上の理由）
- `$state` と `$derived` は関数の中（コンポーネントでも `.wf.ts` のモジュールでも）でも使え、呼び出すたびに別々のものができる。外へはゲッターで渡す（`return { get n() { return n }, add() { n++ } }`）
- `.wf.ts` のモジュールの先頭に書いた `$state` は、サーバーではリクエストをまたいで共有される（リクエストごとの状態は `load` から渡す）
- Bun と Node のアダプター自体の型チェックには、それぞれの型定義（bun-types・@types/node）が要る
- 事前レンダリングのページの `load` で reject された Promise は、ビルドの失敗になる（`{:catch}` をファイルに描く形にはしていない）
- Workers の Static Assets はクエリを見ないので、事前レンダリングのページはクエリ付きでもファイルが返る（Node・Bun・Deno ではその場で描く）

## JS 出力先

このページは、依存関係を**実行時に追跡する JS**（動的 JS）の話です。`--dynamic-js` で出力され、自動選択では、レコードの一覧を持たないコンポーネントと、JS の関数が配列を書き換えるコンポーネントで使われます。WASM 版との比較の基準にもなります。

レコードの一覧に自動で選ばれる**静的 JS** は、どの値がどの値に依存し、どの順で更新するかをビルド時に決めておき、実行時には依存関係を追いません。テンプレートの扱い（下の `<template>` の複製、イベントの委譲、`{#each}` のキー）は 2 つで同じです。

```js
// Counter.wf をコンパイルした結果（抜粋）
const $t0 = $.template("<button><!>: <!></button>…");
export default function Counter($$props) {
  let count = $.state(0);
  let double = $.derived(() => $.get(count) * 2);
  return $b0();
  function $b0() {
    const $f = $t0(), $n = $.nodes($f);
    const $e0 = $.at($n, [0]);
    $.event($e0, "click", () => (() => $.update(count, 1)));
    $.text($.at($n, [0, 2]), () => $.get(count));
    …
  }
}
```

- 読み書きの書き換え：`count` → `$.get(count)`、`count = v` → `$.set(…)`、`count++` → `$.update(…)`、`list.push(x)` → `$.mutate(list, …)`
- 静的な HTML は `<template>` から一括複製。変化する箇所だけに effect を張る（仮想 DOM なし）
- 要素の `{...obj}` は属性になり、`on…` という名前の関数はハンドラになる（オブジェクトが変わればハンドラも変わる）。要素の後ろに書いたものが優先（`<button {...props} onclick={…}>`）
- バブルするよく使うイベント（`click`・`input`・`keydown`・`pointerdown` など）は、種類ごとに document へ1つだけ登録（委譲）する。それ以外（`focus`・`load`・`close`・`scroll`・独自イベントなど）は要素に直接登録する。どちらも `event.currentTarget` はハンドラを書いた要素で、変更はハンドラの直後に同期で反映する
    - 直接登録したハンドラは、委譲したハンドラより先に動くことがある（内側の要素に書いたものより先のこともある）。委譲したハンドラは、イベントが document に届いたときに動くため
    - サーバーで描画した画像の `load`・`error` は、ハイドレーションの前に起きていると届かない。`bind:this` で受けた要素の `img.complete` を `$effect` で確かめる
    - 画面の更新そのものが起こしたイベント（フォーカス中の入力欄を動かしたときの Chrome の `blur` など）は、更新の直後に処理する。更新で要素が消えたときは、ハンドラを呼ばない
- `{#each}` はキーで行を再利用し、位置がずれた行だけを移動
- `<style>` はセレクタを書き換えてコンポーネント内に限定（`:global()` で除外）

### 重い計算をワーカーで（`$derived.heavy`）

`$derived.heavy(式)` は、式をワーカー（別スレッド）で計算する。書き方は `$derived` と同じで、結果が届くまでは `undefined`、新しい結果に追い越された古い結果は捨てる。計算の間もメインスレッドは止まらないので、入力やアニメーションが固まらない。

```ts
let stats = $derived.heavy(summarize(todos))

function summarize(list: Todo[]) {   // 同じファイルの関数はワーカーへ一緒に送られる
  return …
}
```

- 式が読む値（`todos`）はメインスレッドで読み、コピーしてワーカーへ送る。依存関係はこの読み取りで決まる
- ワーカーへ行けるのは、同じファイルの最上位の関数（`<script>` と `<script host>`、`.wf.ts` ではそのモジュール）、アプリの `.ts`・`.js` ファイルから import した関数、組み込み（`Math`・`JSON`・`Array` など）だけを使う式。同じファイルの関数が使う関数も、同じ条件でたどって一緒に送る。import した関数は、ワーカーがそのファイルを自分で読み込む（モジュールのワーカーになる）
- import した関数は引数だけで結果が決まるものにする。ワーカーはそのファイルを別に読み込むので、メインスレッドで書き換えたモジュールの変数は見えない。`.wf` と `.wf.ts`、npm のパッケージから import した関数はワーカーへ行かない
- WASM の配列（`$state<T[]>` が WASM にあるとき）は、オブジェクトにせず数値の並びのままワーカーへ送り、ワーカーの中でオブジェクトにする。メインスレッドの手間が減る（20000 行・文字列の列ありで約 1/3）
- それ以外（ほかの import、DOM、async、値を書き換える式）は、メインスレッドで計算して次のタスクで反映する。`wingfold build` が理由を表示する（`$derived.heavy on the main thread (stats: `load` is not a function declared in this file)`）
- 実行時にワーカーが使えないとき（Worker のない環境、ワーカーを許さない Content-Security-Policy、コピーできない値、ワーカー内のエラー）も、その回はメインスレッドで計算する。結果は同じ
- ワーカーは、Kit ではコンポーネントの隣に書き出したファイル（`<名前>.heavy.js`）から作る。Content-Security-Policy が `worker-src 'self'` だけでも動く。`wingfold build` では Blob から作る（`worker-src blob:` が要る）。`--worker-files` を付けると Kit と同じくファイルにする
- 1 つの値につき、ワーカーで動く計算は同時に 1 つまで。計算中に値が何度変わっても、終わった後に最新の値で 1 回だけ計算する
- ワーカーはコンポーネント（モジュール）ごとに 1 つで、最初の計算のときに作る。`$derived.heavy` を使わないアプリのランタイムの大きさは変わらない（使うと gzip で約 0.4 KB 増える）
- 値のコピーにも時間がかかるので、入力が大きく計算が軽い式は `$derived` のほうが速い

### 今の制限

- あとから表示するコンポーネントは、`$state` ではなくふつうのオブジェクトに入れる：`lazy.Card = (await import("./Card.wf")).default; ready = true` として、`{#if ready}<lazy.Card />{/if}`
- `.wf.ts` の `$state` を `.ts` から再エクスポートすると、そこから import したコンポーネントでは状態として扱われない。再エクスポートも `.wf.ts` で行う
- 動的 JS は依存関係を実行時に追跡する。IR にある静的な依存関係は、静的 JS と WASM 出力が使う
- `.wf.ts` から import した名前は、シグナルか普通の関数かをファイル単位では区別できないため、実行時に判定している
- 一覧の書き換えは形で見分ける：`todos[i].done = …`・`todos[i] = x`（`i` は数値か変数）はその行だけ、`todos.splice(…)`・`push`・`sort` などは並びだけを `{#each}` に伝え、中身が変わった行だけを描き直す。それ以外の形のその場の書き換えは、一覧の全部の行を描き直す
- 行のテキストと属性は個別の effect を持たず、行が変わったときに一覧がまとめて書き込む。行の外の値（ほかの `$state`、関数の中で読む状態）が変わったときは全部の行を書き込み直す。行の値との比較（`selected === row.id`）は、関係する 2 行だけを更新する
- 要素を指す名前を通した書き換えも一覧の変更として扱う：`todos.forEach(t => { t.done = true })`（`map`・`filter`・`find`・`some`・`every`・`reduce` などのコールバックも）、`for (const t of todos) t.done = true`、`const t = todos.find(…); t.done = true`（`todos[i]`・`filter`・`slice` などで取った名前も）。どの行かはわからないので、一覧の全部の行を描き直す
- 要素を関数に渡してその中で書き換える形（`toggle(t)` の中の `t.done = …`）は検出できない。その関数の中で `todos[i]…` の形で書くか、新しい配列を代入する
- `{#snippet}` はファイルの最上位にだけ書ける。`bind:` は変数名だけ指定できる

## WASM 出力先（v0）

`wingfold build --wasm` で、コンポーネントのうち**数値の部分**を WebAssembly に移す。残りは JS 版のまま動き、WASM の値を「代理のシグナル」経由で読むので、全体で1つの依存グラフになる。

WASM に移るもの：
- `i32` / `f64` / `boolean` / `string` の `$state` と、それだけから計算する `$derived`
- それらを更新するだけの関数と、インラインのイベントハンドラ（`onclick={() => count++}`）
- ルートブロックの数値・真偽値・文字列の表示（テキストと属性）

### 配列・構造体

要素の型を `interface` で宣言した配列（`$state<Task[]>(...)`）は、WASM／静的 JS の中で扱う。宣言がない配列は JS のまま。

```ts
interface Task { id: i32; title: string; done: boolean; points: i32 }   // フィールドは数値・真偽値・文字列
let tasks = $state<Task[]>([])
let visible   = $derived(tasks.filter(t => showDone || !t.done))      // 新しい配列
let doneCount = $derived(tasks.filter(t => t.done).length)           // 途中の配列を作らず 1 回のループで数える
let total     = $derived(tasks.reduce((s, t) => s + t.points, 0))
function toggle(id: i32) {                                           // 型付きの引数を受け取れる
  const i = tasks.findIndex(t => t.id === id)                        // const のローカル変数
  if (i >= 0) tasks[i].done = !tasks[i].done                         // 要素のフィールドを書き換え
}
function clearDone() { tasks = tasks.filter(t => !t.done) }          // その場で詰め直す
```

- 置き方：要素 1 つを固定長のレコード（1 フィールド 8 バイト）として連続して並べる。WASM では線形メモリに、静的 JS では 1 本の Float64Array に置く
- 計算：`filter`（何段でも）・`length`・`some`・`every`・`findIndex`・`reduce`
- 並べ替え：派生値では `arr.toSorted(cmp)`・`[...arr].sort(cmp)`・`arr.slice().sort(cmp)`、ハンドラでは `arr.sort(cmp)`。JS と同じ**安定ソート**（同点は元の順を保つ）なので、3 つの出力先で結果が一致する。比較関数では数値・真偽値のフィールドに加え、文字列の `<` `<=` `>` `>=` と `a.localeCompare(b)`（引数 1 つの形）が使える
  - キーで並べる比較関数は、並べ替えの前に**キーを 1 行 1 回だけ取り出して**から並べる。対象は `a.x - b.x`（`b.x - a.x` は降順）、`-(…)`、`a.s.localeCompare(b.s)`、`a.x < b.x ? -1 : a.x > b.x ? 1 : 0`（向きと順番は自由）と、これらを `||` でつないだもの。それ以外の比較関数は書いたとおりに比べる
  - キーがすべて整数で、範囲を掛け合わせて 32 ビットに収まるとき（文字列のランク、整数のフィールド）は、キーを 1 つの整数に詰めて基数ソート（8 ビットずつ。全行で同じ桁は飛ばす）。比較を一度もしないので、件数に比例する手間で終わる
  - それ以外のキー（小数など）は、WASM ではキーのビット列で基数ソートする（符号を調整すると、ビット列の大小が数の大小と一致する）。静的 JS では、行から直接読む数値なら比較関数での並べ替えのほうが速かったので、そちらを使う
  - 並べ替える前にすでに順番どおりか確かめ、そうなら何もしない。キーに NaN があると比較関数の結果がキーの順と食い違うので、そのときは比較関数で並べる（どちらでも結果が同じになることを、NaN・±Infinity・-0 を混ぜた 600 回の無作為な操作で 3 つの出力先についてテストしている）
- 文字列の大小：文字列表の各文字列に「並び順の番号（ランク）」を持たせ、エンジンはその番号を比べる
  - 順序は 2 種類。`<` などは JS と同じ UTF-16 の符号単位の順、`localeCompare` は既定の `Intl.Collator` の順（`é` と `e`＋結合文字のように照合上等しい文字列は同じ番号）
  - 並び順の表は、新しい文字列が加わるたびに二分探索で 1 件ずつ挿入する（33 件以上まとめて加わったときと、使われなくなった文字列を片付けたあとは並べ直す）。エンジンを呼ぶ直前に、変わったときだけ番号を書き込む
  - 2 つの文字列の大小は番号を振り直しても変わらないので、`people.filter(p => p.name < "m").length` のような件数も差分更新の対象になる
- 変換：`$derived<Row[]>(xs.map(x => ({ ... })))` のように、結果を interface の配列として宣言した `map`
- 入れ子：コールバックの中で別の配列（同じ配列でも可）を回せる。例：`players.filter(p => !players.some(q => q.team === p.team && q.score > p.score))`
- ハンドラ：`push({...})`・`arr[i].f = …`（`++` や `+=` も可）・`splice(i, n)`・`arr = []`・`arr = arr.filter(...)`・`arr.sort(cmp)`
- 集計の差分更新：状態の配列に対する次の集計で、条件と値が**その行のフィールドだけ**で決まるものは、全体を数え直さない
  - 件数・合計：`arr.length`・`arr.filter(p).length`・`arr.reduce((s, x) => s + 式, 初期値)`（整数の合計）。書き換える直前の行の寄与（数えるなら 1 / 0、合計なら加える値）と、書き換えた後の寄与の差を足す
  - 最大値・最小値：`arr.reduce((m, x) => Math.max(m, 式), 定数)`（`min` も、引数の順は自由）。新しい値が今の最大値以上ならそれに置き換え、**今の最大値だった行が小さくなったときだけ**全体を計算し直す。小数でも誤差は出ないので対象
  - `some`・`every`、式の中の件数：`items.some(p)`・`items.length > 0 && items.every(p)`・`a.filter(p).length * 10 + …` のように式の一部になっているものは、「条件を満たす行の数」を持つ隠れた値を用意して差分で保ち、式はその数を読む（`some` は 1 以上か、`every` は条件を満たさない行が 0 か）
  - `push` は新しい行の寄与を足し、並べ替えでは何もしない。`splice`・詰め直し・`arr = []`・配列の差し替えのときだけ全体を計算し直す
  - 小数の合計は足し引きを重ねると誤差がたまるため対象外（毎回計算し直す）
  - 1,000 回の無作為な操作で、差分で保った値と毎回数え直した値（条件に行の外の値を混ぜて差分更新を外したもの）が常に一致することを、3 つの出力先でテストしている
- メモリ：大きさ別の空きリストで再利用する。インスタンスを破棄すると、その配列も解放する（550 回作って壊してもメモリが増えないことをテストで確認）
- JS とのやり取り：JS から代入された配列（fetch の結果など）はまとめて変換して書き込む。JS のコードが配列全体を読むときは、**実際に読まれたときだけ** JS のオブジェクトに変換する
- `{#each 配列 as t (t.フィールド)}`：配列を JS のオブジェクトに変換しない。各行は「行ビュー」（`t.title` などをエンジンのメモリから直接読む）で値を読み、**変わった行だけ**を描き直す。行のテキストと属性は一覧がまとめて書き込むので、個別の effect を持たない
  - 各レコードは「版番号」を持ち、追加・書き換えのたびに更新される（`filter` で作った配列にも引き継がれる）
  - エンジンは「どの行を書き換えたか」（行の変更）と「追加・削除・詰め直し・差し替え」（形の変更）を DOM 命令と同じバッファで知らせる
  - 行の変更だけなら、`{#each}` は**その行だけ**を確認する（処理量は変わった行の数に比例）。形の変更があったときは、キーと版番号で全体を照合し、版番号が変わった行だけを描き直す
  - 同じ配列を表示する `{#each}` が複数あっても、それぞれが自分の変更記録を持つ。キーのフィールドを書き換えた場合は、その行を新しいキーで作り直す

文字列は**文字列表**の番号で扱う。同じ文字列には必ず同じ番号を振るので、比較は番号の比較で済む。

- 使える操作：`===` / `!==`、三項演算子、`&&` / `||`、`!`、定数どうしの連結とテンプレート文字列
- 定数どうしの連結はコンパイル時に計算する：`(big ? "big" : "") + " wf-1a2b"` → `big ? "big wf-1a2b" : " wf-1a2b"`（スコープ付き CSS のクラス名もこれで WASM に入る）
- JS から書き込まれた文字列（入力欄など）は表に追加し、どのインスタンスも持っていない文字列は定期的に掃除する（2,000 回入力しても表は 400 件未満に収まることをテストで確認）

```text
線形メモリ
  [0, 64KiB)    命令レーン（u32）：ヘッダー（マジック・バージョン）と、ByteMod の
                命令形式 v1 の DOM 命令
  [64KiB, 96KiB) 数値レーン（f64）：命令が参照する数値
  [96KiB, …)    インスタンスごとのフレーム（値 8 バイト × N ＋ 変更フラグ）。破棄したフレームは再利用

1 回の更新（ハンドラ呼び出し、または JS からの書き込み）
  文を実行 → 値が変わったときだけ書き込み
  → 派生値をコンパイル時に決めた順に再計算（依存が変わったものだけ、結果が同じなら止める）
  → 変わった表示の DOM 命令と、JS 側への変更通知を書き出す
JS は命令をまとめて 1 回で適用する（境界越えは往復 1 回）
```

`wingfold build --wasm` は、何が WASM に移り、何が JS に残ったかを理由付きで表示する。JS 側から一切読まれない値には JS の代理オブジェクトを作らない。

#### モジュールが作るブロック

ルートブロックの一部のブロックは、モジュール自身が ByteMod の命令で作る。テンプレートから複製し（`CLONE_TEMPLATE`）、所定の位置に置き、値を書き込み、不要になれば取り外す。JS はブロックの目印を登録するだけ。

- 条件をモジュールが計算できる `{#if}` / `{:else if}` / `{:else}`
- モジュールの状態・派生の配列に対する、キー付きの `{#each 配列 as t (t.フィールド)}`（キーなしなら位置で対応付け）。モジュールがキーを照合し、すでに並んでいる最長の行の並びはそのままにして残りだけを動かし、行の作成・削除と、レコードが変わった行の値の書き込みを行う。ハンドラがフィールドを書き換えるだけ（`arr[i].f = …`）なら、その行だけを確認する
- 対象になるのは、中身がマークアップ、モジュールの値（行では行のフィールドも）から計算するテキストと属性、モジュールが実行するハンドラのイベント（`onclick={() => …}`、引数のない関数、行ではキーだけを使うハンドラ（`onclick={() => remove(t.id)}` など））だけのブロック。それ以外のブロック（コンポーネント・入れ子のブロック・`bind:` を含むもの、インデックスを使う行、`{#each}` の `{:else}`、引数を取るハンドラ、表などブラウザのパーサーが組み替えるマークアップ）は、ブロックごとに JS が描画する
- ランタイムのブロックを作る部分と ByteMod の軽量版の適用処理（`@bytemod/applier/core`、ランタイム内の複製）は、合わせて圧縮前 8.2 KB / brotli 3.1 KB で、ブロックを作るモジュールだけが 1 回読み込む。モジュールは最初の一覧で brotli 約 1 KB、以降は一覧 1 つにつき約 0.1 KB 増える
- 長い一覧は何回かに分けて DOM に渡す（レーンがいっぱいになると、そこまでの命令をモジュールが渡す）
- ハイドレーションでは、サーバーが描いた行や分岐をそのまま引き継ぐ
- `<script lang="ts" worker>` のコンポーネントは対象外（モジュールが Worker で動くため）

### Worker で動かす（`<script lang="ts" worker>`）

`<script lang="ts" worker>` と書いたコンポーネントは、WASM の部分（状態・`$derived`・WASM になったハンドラー）を Worker（別スレッド）で動かす。書き方はほかに何も変わらない。重い計算をしてもメインスレッドが止まりにくくなる。

```html
<script lang="ts" worker>
  let ps = $state<P[]>([])
  function flip() { ps.sort((a, b) => a.score - b.score) }
</script>
```

- テンプレート、`{#if}`・`{#each}`、JS の `$effect`、`<script host>`、JS のまま動く関数とハンドラーはメインスレッドに残る。`preventDefault` なども普段どおり使える
- メインスレッドは WASM の値の写しを持ち、JS からの読み取りは写しを返す。Worker で計算した値は、答えが届いたとき（1 往復、数十マイクロ秒）に反映される。JS から書いた値そのものはすぐに写しに入る
- JS のまま動く関数が、WASM の値を書いてから WASM の `$derived` を読むと、古い値を読むことになる。この形はビルドエラー（WF406）にする。その処理を `<script>` の WASM になる関数に移すか、`$effect` で読む
- 最初の表示はメインスレッドで計算する（Worker を待たない）。その後の最初の更新のときに、それまでの呼び出しを Worker で再現して Worker に移る
- Worker はページに 1 つで、`worker` のコンポーネントすべてが使う。WASM のモジュールはメインスレッドで 1 回だけコンパイルして Worker に渡す。通信は postMessage で、COOP・COEP ヘッダーは要らない
- 配列は、変わった行だけを送る（8 分の 1 を超える行が変わったときは、全体をそのまま渡す）。JS 側で読まない配列（文字列の列がないもの）は送らない（20000 行の並べ替えで、1 回に送る量が約 625 KB から約 0.1 KB に）
- Worker が使えないとき（Worker のない環境、ワーカーを許さない Content-Security-Policy、読み込みの失敗）は、`worker` を書かなかったときと同じくメインスレッドで動く
- Worker は、Kit ではランタイムの隣に書き出した `worker.js` から作る（`worker-src 'self'` で動く）。`wingfold build` では Blob から作る。`--worker-files` を付けると `worker.js` を使うので、ランタイムの隣に `worker.js` と `worker-main.js` を置く
- 重い計算があるのに `worker` を付けていないコンポーネントには、`wingfold build` がヒントを出す
- 開発ビルド（デバッグパネルあり）では、JS 側で読まない配列も送り返す。パネルに今の値を出すため
- WASM にできるものがないコンポーネントに書くとビルドエラー（WF406）
- テストでは `worker_settled()` で、Worker に送った変更がすべて反映されるまで待てる

1 回の操作でメインスレッドが使う時間（Chrome、20000 行。手元のマシンで計測）：

| コンポーネント | `worker` なし | `worker` あり |
| --- | --- | --- |
| Sort（並べ替え） | 0.85〜0.92 ms | 0.08〜0.14 ms |
| List（1 行の書き換え） | 0.23〜0.26 ms | 0.13〜0.14 ms |
| Cell（小さいコンポーネント） | 0.07〜0.09 ms | 0.03〜0.17 ms（差は測定の揺れの範囲） |

小さいコンポーネントでは得にならない（往復のぶん反映が遅れる）。1 回の更新に時間がかかるコンポーネントにだけ付ける。

### WASM の読み込み方（`--wasm-load`）

| 指定 | 出力 | 読み込み方 | 向いている環境 |
|---|---|---|---|
| `fetch`（既定） | `<名前>.js` ＋ `<名前>.wasm` | `new URL("./<名前>.wasm", import.meta.url)` を取得。サーバーが `application/wasm` で返せば、ダウンロードしながらコンパイルする | ブラウザ。`.wasm` はブラウザが別にキャッシュする |
| `import` | `<名前>.js` ＋ `<名前>.wasm` | `import $wasm from "./<名前>.wasm"`。実行環境やバンドラーが事前にコンパイルした `WebAssembly.Module` を受け取る | **Cloudflare Workers**（実行時にバイト列から WASM をコンパイルできないので、これが必須）、`.wasm` の import に対応したバンドラー |
| `embed` | `<名前>.js` だけ | base64 にして JS に埋め込む（約 1.33 倍の大きさ） | 1 ファイルで配りたいとき。Workers では動かない |

- `fetch` で `file:` の URL になったとき（Node・Deno・Bun で出力をそのまま動かす場合）は、ファイルから直接読む。この部分はバンドラーが取り込まないように書いてある
- Workers での確認：`e2e/workers` が Ledger を `--wasm-load import` で作り、wrangler 経由の workerd で 500 回ハンドラを呼んで、全部の値が Node で同じ `.wasm` を動かした結果と一致することを確かめる。`embed` の出力は workerd では「最上位の await が終わらない」というエラーで起動しない

### 計測（jsdom 上、3 回実行）

同じ計算計画から JS エンジンも生成できる（`--static-js`。既定はコンポーネントごとの自動選択で、下の「出力先の選び方」を参照）。受け渡しの仕組みも同じなので、**計算方式の効果**と **WASM そのものの効果**を分けて測れる。

| | JS 版（実行時に依存を追跡） | 静的 JS（コンパイル時の順で計算） | WASM |
|---|---|---|---|
| 派生値 300 段・表示 1 か所：更新 1 回のフレームワーク側の時間 | 96〜137 µs | 21〜33 µs | 16〜19 µs |
| 小さなコンポーネント 5,000 個：1 個あたりのフレームワーク側メモリ | 約 4.21 KB | 約 3.24 KB | 約 2.77 KB |
| 同上：クリック処理の速さ | 50〜54 回/ms | 63〜65 回/ms | 57〜68 回/ms |

（メモリとクリックの行は文字列対応後の値。クラス名の文字列も WASM／静的 JS 側に入り、JS の代理オブジェクトが不要になったぶん、静的 JS でも減った）

- 「フレームワーク側」は、jsdom がイベントを配る時間と DOM ノード自体のメモリを差し引いた値
- **速さの大部分は計算方式から来ている**：実行時の追跡をやめ、コンパイル時に決めた順で計算するだけで 3〜5 倍速くなる。WASM はその上にさらに約 1.1〜1.8 倍
- 計算が少ない小さな更新では、静的 JS と WASM はほぼ同じ（境界越えの分が計算の速さと相殺される）
- **メモリは WASM が最も少ない**：値を線形メモリのフレームに詰めるので、JS 版より約 1.4 KB（約 34%）少ない。静的 JS も、JS 側の代理オブジェクトが要らなくなるぶん減る
- まとめ：計算方式はどちらの出力先でも使えるので、JS 版にも取り入れる価値がある。WASM は「計算が重い」「インスタンスが多い」場面で上乗せが効く

**大規模データ**（2 万件の配列。1 件を書き換えるたびに、件数・合計・条件判定の 3 つの派生値を再計算）

| | JS 版 | 静的 JS | WASM |
|---|---|---|---|
| 更新 1 回 | 751〜986 µs | 68〜82 µs | 42〜71 µs |
| データのメモリ | JS ヒープ 約 1.4 MB | ヒープ 約 0.3 MB ＋ 配列本体 約 0.47 MB | ヒープ 約 0.3 MB ＋ 線形メモリ 1 MB（使用は約 0.47 MB） |

- 配列を扱える場面では、静的 JS で約 11 倍、WASM で約 16 倍速い。件数と条件判定 `some` は差分更新で、残っているのは小数の合計（毎回計算し直す）だけ
- データ本体は 20,000 件 × 3 項目 × 8 バイト ≒ 470 KB。JS のオブジェクトで持つ場合の約 3 分の 1
- WASM の線形メモリは 1 MB 単位で増え、縮まない（空きは再利用される）

**一覧表示**（`{#each}` で全件表示し、1 行ずつ書き換え。各更新で件数の派生値も再計算）

| | JS 版 | 静的 JS | WASM |
|---|---|---|---|
| 2,000 行：更新 1 回 | 3.1〜4.1 ms | 46〜75 µs | 58〜82 µs |
| 20,000 行：更新 1 回 | 67〜79 ms | 51〜82 µs | 55〜116 µs |
| DOM への書き込み回数 | 3 回 | 3 回 | 3 回 |

- 変わらない属性値は書き込まないので、どの出力先でも DOM への書き込みは「書き換えた行と件数表示」の 3 回だけ
- 静的 JS と WASM は、変わった行だけを確認・再描画し、件数（`items.filter(t => t.done).length`）も差分で更新するので、行数に比例する処理がない。20,000 行でも 2,000 行とほぼ同じ時間で、JS 版の約 1,000 倍速い

**Chrome での一覧表示**（1 行にクラスと値 2 つを持つ 10,000 行。ルートブロックの `{#each items as t (t.id)}`。ヘッドレス Chrome、7 回の中央値）

| | 静的 JS | WASM（行をモジュールが作る） |
|---|---|---|
| 10,000 行を表示 | 46〜53 ms | 30〜38 ms |
| 1 行を書き換え | 10 µs | 6.5〜7.5 µs |
| 10 行おきに書き換え（1,000 行） | 16〜17 ms | 4.9〜5.6 ms |
| 2 行を入れ替え | 14〜15 ms | 4.2〜5.1 ms |
| 一覧を逆順に | 22〜24 ms | 9〜11 ms |
| 全行を削除 | 11〜12 ms | 2.6〜3.2 ms |

**並べ替え**（2 万件をハンドラで `sort` し直す。5 回計った中央値）

| | JS 版 | 静的 JS | WASM |
|---|---|---|---|
| 整数のキー 2 段と 1 段を交互に | 2.3 ms | 2.0 ms | 0.67 ms |
| 小数のキー（関係のない 2 つの順を交互に） | 4.6 ms | 2.8 ms | 1.0 ms |
| 文字列：`<` の順と `localeCompare` の順を交互に | 5.0 ms | 1.5 ms | 0.98 ms |
| 文字列：1 件を新しい名前に変えてから並べ替え | 1.6 ms | 0.46 ms | 0.62 ms |

- 静的 JS と WASM は、比較のたびにフィールドやランク表を読むのではなく、並べ替えの前に各行のキーを 1 回だけ取り出す
- 文字列の並べ替えは、比較のたびにランク表を引かない。ランクは整数なので基数ソートになる。WASM では JS 版より約 5 倍速い
- 静的 JS は、並べ替えの場所ごとに比較関数を埋め込んだ専用のコードを生成する（共通の関数に比較関数を渡すと、呼び出しの最適化が効かない）。キーでの基数ソートは全場所で共通の関数
- 4 段目は、ほぼ並んでいる配列の例。基数ソートは並び具合に関係なく件数に比例する手間で終わる。新しい名前のランク付けは、並び順の表への 1 件の挿入で済む

### 今の制限

- props・`.wf.ts` の値・`$derived.heavy`・async 関数は JS のまま（理由は `wingfold build --wasm` が表示）
- 配列：`interface` の宣言がない配列、配列や構造体を含む構造体、型を宣言していない `map`、ロケールやオプションを指定した `localeCompare`、コールバックの中での並べ替え、`reduce` の中から外側の累積値を参照する書き方は JS のまま
- 行ビューを使うのは、エンジンの配列をそのまま `{#each}` に渡し、キーが `t.フィールド` の形の場合。それ以外（`{#each tasks.filter(...) as t}` など）は JS のオブジェクトに変換してから描画する
- 変わる文字列どうしの連結（`name + "さん"` など）や `.length` などの文字列メソッドは JS のまま
- WASM が直接描画するのは、ルートブロックの表示と、中身が対象になるルートブロックの `{#if}` と `{#each}`（「モジュールが作るブロック」を参照）。それ以外のブロックの中は JS が WASM の値を読んで描画する
- モジュールが作る一覧は何回かに分けて渡す。それ以外の更新で書ける DOM 命令は 4,096 件まで

### 出力先の選び方

| 指定 | 数値の部分の動き方 | 使いどころ |
|---|---|---|
| なし（既定）・`--auto` | **コンポーネントごとに自動**：重い計算があるコンポーネントは WebAssembly、レコード（`interface`）の一覧を持つコンポーネントは静的 JS（コンパイル時に決めた順の JS）、ほかは実行時に依存を追跡する JS | ほとんどの場合 |
| `--static-js` | すべて JS（コンパイル時に決めた順） | `.wasm` を一切出したくないとき |
| `--wasm` | すべて WebAssembly | 計算が重い画面、インスタンスが多い画面 |
| `--dynamic-js` | 実行時に依存を追跡 | 比較の基準、不具合の切り分け |

**自動で「実行時に依存を追跡する JS」にする条件**：エンジン側に置くレコードの配列がないコンポーネント（値がいくつかあるだけなら、専用のエンジンを付けても 1 回の更新で約 1 マイクロ秒しか縮まらず、コードは約 10 倍になる）と、WASM にできなかった `<script>` の関数が、配列の値を書き換えるコンポーネント（例：`rows[i].label = …` や `rows = rows.concat(…)` を JS で行う一覧）。WASM・静的 JS では配列の中身がエンジン側にあるので、JS から書き換えると配列全体を取り出して書き戻すことになる。`wingfold build` は「auto → JS with run-time dependency tracking (update(), which runs in JS, changes the array rows; …)」のように理由を表示する。

- 同じハンドラの中で JS から何度書き換えても、取り出しと書き戻しは 1 回にまとめる（`--static-js`・`--wasm` を指定したとき）。書き戻しの前にエンジンの別の値を読んだり、WASM の関数を呼んだりすると、先に書き戻す

**自動で WASM にする条件**（WASM がはっきり速い場面だけ）：

- 配列の並べ替え（`toSorted`・`[...arr].sort`・ハンドラの `arr.sort`）：2〜3 倍速い
- 配列を毎回たどる派生値（`filter` した配列・小数の合計など、差分で保てないもの）：データに比例する処理が毎回走る
- 32 段以上の派生値の連鎖

**コンポーネント自身が決めることもできる**：`<script lang="ts" engine="wasm">` なら自動選択に関係なく WASM、`engine="js"` なら静的 JS。データの大きさはコンパイル時には分からない（props で渡される配列も、`fetch` で入る配列も、何件になるかは実行してみるまで分からない）ので、「この一覧は数万件になる」「この並べ替えは 10 件しかない」と分かっているときは、コンポーネントに書く。`wingfold build` の `--wasm`・`--static-js` は、この指定よりも優先する（全部をどちらかにそろえる）。

差分で保てる集計（`length`・件数・整数の合計・最大値など）や小さな更新は、静的 JS と WASM で速さが同じなので JS のままにする（`.wasm` を取りに行く 1 往復が要らない）。`wingfold build` はコンポーネントごとに「auto → WASM (sorts an array)」のように理由を表示する。サンプルでは 11 個のうち 5 個（Board・Ledger・Roster・Sorter・Tasks）が WASM になる。

**開発中の知らせ**：デバッグパネルのあるページ（`wingfold kit dev`、`wingfold build --dev`、`devtools: true` の `@wingfold/vite`）では、並べ替えや配列をたどる処理のために WASM が選ばれたのに、何回か更新したあとも一番大きい配列が 100 件未満のとき、コンソール（コンポーネントごとに 1 回）と、パネルのそのコンポーネントの横（「few items」、詳細に説明）で知らせる。この件数では、WASM で縮むのは 1 回の更新で約 0.02 ms まで。`engine="js"` を指定すると `.wasm` が要らなくなり、`engine="wasm"` を指定すると WASM のまま知らせが出なくなる。

**決めた理由**（計測。jsdom の値は 3〜6 回、Chrome の値は 7 回の中央値）：

| | 静的 JS | WASM |
|---|---|---|
| 小さな更新（一覧 2,000 行・2 万行の 1 行書き換え） | 47〜78 µs | 43〜68 µs（同じ） |
| 2 万件の配列を毎回たどる派生値 | 約 72 µs | 約 57 µs（約 1.25 倍） |
| 派生値 300 段の更新 | 56 µs | 36〜47 µs（約 1.2〜1.5 倍） |
| 2 万件の並べ替え | 1.5〜2.8 ms | 0.67〜1.0 ms（2〜3 倍） |
| 1 インスタンスのフレームワーク側メモリ | 3.48 KB | 2.75 KB（21% 少ない） |
| 出力の大きさ（`examples/` の 17 コンポーネントの合計、brotli。2026-12-22 の本体で `node e2e/bench/cost.mjs`） | 48.1 KB | 34.9 KB（JS 10.5 KB ＋ .wasm 24.3 KB） |
| 初回の表示（Chrome、1 往復 40 ms を再現、コンポーネント 9 個） | 286 ms | 351 ms（先読みあり 326 ms、埋め込み 280 ms） |

- WASM の弱点は初回の読み込みだけ：コンポーネントの JS が動き出してから `.wasm` を取りに行くので、1 往復ぶん遅れる。コンパイル自体は速い（Chrome・Node とも 1 個 1 ms 未満）
- 出力はむしろ WASM のほうが小さい（静的 JS は計算のコードを JS で書き出すぶん大きい）。埋め込み（`--wasm-load embed`）は往復がない代わりに 36.6 KB と大きい
- そこで「速くなるコンポーネントだけ WASM、ほかは往復のない JS」を既定にし、**Kit では `.wasm` を先読み**して往復をなくした（下）
- 計測用：`e2e/bench/run.mjs`（更新の速さ・メモリ）、`e2e/bench/cost.mjs`（出力の大きさ・コンパイル時間）

**Kit での `.wasm` の先読み**：Kit のクライアント用ビルドもコンポーネントごとの自動選択になり、WASM のコンポーネントの `.wasm` を JS の横に出す。ページの HTML の `<head>` に、そのページ（レイアウトを含む）が使う `.wasm` を `<link rel="preload" as="fetch" type="application/wasm" crossorigin>` で書くので、JS と同時にダウンロードが始まる。ページ間の移動でも、ルーターがモジュールの読み込みと同時に先読みを入れる（同じものは 1 回だけ）。Chrome で 1 往復 40 ms を再現して確かめたところ、先読みありでは `.wasm` が 103 ms でページの JS（123 ms）より先に届き、なしでは 253 ms だった。

## AI 向けの資料

| ファイル | 読み手 | 中身 |
|---|---|---|
| `llms.txt` | 入口 | [llmstxt.org](https://llmstxt.org) の形式の目次 |
| `llms-full.txt` | Wingfold でアプリを書く AI | 守ること・コンポーネント・ルーン・テンプレート・**Svelte との違い**・Kit の全機能・間違えやすいところ・エラーのコード |
| `docs/ai/skills/wingfold-kit/`（と `docs/ai/wingfold-kit.skill`） | Claude | スキル：手順（書く → `wingfold check --json` → 直す → `wingfold kit build`）・決まり・よくある直し。参照として `llms-full.txt` の写し |
| `CONTRIBUTING.md` | Wingfold 自体を開発する人と AI | 構成・コマンド・守ること・実際に起きたはまりどころ |

- 資料が古くならないように `e2e/ai-docs.test.mjs` が確かめる：`llms-full.txt` の `check:` の例（15 ファイル）を 1 つのアプリとして組み立てて `wingfold kit build` と `wingfold check --types --json` がエラー 0、`wrong:` の例はそのコードのエラーが出る、「Svelte との違い」の表の左の書き方はすべてエラーになり直し方が付く、`llms.txt` のリンク先がある、スキルの写しが同じ
- `llms-full.txt` を直したら `node scripts/sync-ai-docs.mjs`（スキルへのコピーと `.skill` の作り直し）

## Vue・React のコンポーネントからの変換（`wingfold convert`）

Vue の SFC（`.vue`）と React の関数のコンポーネント（`.jsx`・`.tsx`）を、Wingfold のコンポーネント（`.wf`）に書き換える。**1 回きりの変換**で、出てきたものはそのアプリのコードとして持つ（元のライブラリのその後の版は追わない。shadcn/ui と同じ考え方）。`wf` コマンドに入っている（Rust 製。Node.js も追加のパッケージも要らない）。

```sh
wingfold convert src/components --out app/lib/converted  # フォルダごと（--out を省くと元の隣に書く）
wingfold convert Button.vue Card.tsx --json          # 結果を wingfold check --json と同じ形で
```

- 書いたあと `wingfold fmt` で整え、`wingfold check` で確かめる（同じプロセスの中で）。変換の報告と `wingfold check` の結果をまとめて出す（エラーがあれば終了コード 1）
- 速さ：1 ファイルで約 0.01 秒、700 ファイルで約 0.3 秒（整形と確かめを含む）
- 変換できなかった所は、場所と直し方を付けて報告する：
  - **WF701（警告）**：近い形にしたが同じではない。確かめてほしい（例：`watch` → `$effect`）
  - **WF702（エラー）**：写せない。TODO のコメントで残す（例：render 関数、自作のディレクティブ、`v-html`、クラスのコンポーネント、自作のフック）
  - **WF703（警告）**：CSS（scss、CSS モジュール、`:deep()`、CSS ファイルの import）
  - **WF704（警告）**：Wingfold に相当がない import（vue-router・pinia・react-query など）
- `--json` の出力を AI のエージェント（Claude Code など）に渡せば、残りを直させる流れが作れる

**Vue**（`<script setup>` と、Options API の基本：`props`・`emits`・`data`・`computed`・`methods`・`watch`・`mounted`・`unmounted`）

| Vue | Wingfold |
|---|---|
| `defineProps` / `withDefaults` / 分割代入の既定値 | `let { a, b = 1 }: { … } = $props()` |
| `defineEmits` と `emit("change", v)` | コールバックの props `onchange` と `onchange?.(v)` |
| `defineModel()` | `modelValue` の props と `onupdatemodelvalue` |
| `ref` / `reactive`（`.value` は外す） | `$state` |
| `computed` | `$derived` |
| `watchEffect` | `$effect` |
| `watch(src, cb)` | 最初の 1 回を飛ばす `$effect`（WF701） |
| `onMounted` / `onUnmounted` | `$effect`（WF701） / 片付けを返す `$effect` |
| `provide` / `inject` | `$context.set` / `$context.get` |
| `{{ x }}`・`v-if` / `v-else-if` / `v-else`・`v-for` | `{x}`・`{#if}`・`{#each … (key)}` |
| `:attr`・`v-bind="obj"`・`@click`（`.prevent` などの修飾子はコードに） | `attr={…}`・`{...obj}`・`onclick={…}` |
| `v-model`（要素） / コンポーネントへの `v-model` | `bind:value`・`bind:checked` / props とコールバック |
| `:class="{ a: x }"`・`:style="{ … }"`・`v-show` | `class:a={x}`・`style="…"`・`display` の切り替え |
| `<slot name="x" :item="i">`・`<template #x="{ item }">` | `{@render x?.({ item: i })}`・最上位の `{#snippet}` を props で渡す |
| `ref="el"` | `bind:this={el}` |
| `<style scoped>`（`:deep()` は `:global()` に） | `<style>` |

**React**（関数のコンポーネント。書き方を絞った範囲）

| React | Wingfold |
|---|---|
| コンポーネントの引数（分割代入・`props.x`） | `$props()` |
| `useState` と `setX(v)` / `setX(p => …)` | `$state` と `x = v` / `x = …` |
| `useReducer` | `$state` と dispatch の関数 |
| `useMemo` / `useCallback` | `$derived` / ただの関数 |
| state や props から計算した値（`const total = …`） | `$derived` |
| `useRef` を要素に付けたもの / それ以外 | `$state` と `bind:this` / `{ current }` の箱 |
| `useEffect` / `useLayoutEffect` | `$effect`（依存の付け方が違うときは WF701） |
| `useContext` / `<Ctx.Provider value>` | `$context.get` / `$context.set` |
| 早い `return` | `{#if}{:else}` |
| `cond && <X/>`・`c ? <A/> : <B/>`・`list.map(x => <li key>)` | `{#if}`・`{#each … (key)}` |
| `className`・`htmlFor`・`onClick`・`style={{ fontSize: 12 }}` | `class`・`for`・`onclick`・`style="font-size: 12px"` |
| `value` と `onChange={e => setX(e.target.value)}` | `bind:value={x}` |
| `{children}`・型が `ReactNode` の props | `{@render children?.()}` |
| JSX を渡す props（`icon={<I/>}`）・render props | 最上位の `{#snippet}` を props で渡す |
| `React.ReactNode`・`React.FormEvent` などの型 | `Snippet`・`Event` などの型 |

写せないもの：クラスのコンポーネント、自作のフック（`.wf.ts` の関数に直す）、HOC、`forwardRef` の ref、`cloneElement`・`Children`、ポータル、`dangerouslySetInnerHTML`、JSX を入れた変数、CSS-in-JS。

テスト：`e2e/convert.test.mjs` が `e2e/convert-fixtures` の Vue と React のコンポーネントを変換し、報告（場所と番号）、出力の書き方を確かめる。さらに `wingfold build` でビルドして jsdom で動かし、元のコンポーネントと同じように動くことを確かめる（クリック、入力、一覧、条件、emit、スロット、JSX の props）。

## ほかのフレームワークのライブラリを使う（npm・島・ヘッドレス）

`wingfold convert` で書き換えられないコンポーネントやライブラリは、そのまま使える。

**npm のパッケージをブラウザで読む**：ブラウザで動くコード（コンポーネント・`.wf.ts`・`.ts`）が `import … from "パッケージ名"` で読むものを、`wingfold kit build` が `node_modules` から `/_wf/npm/…` にコピーし、import をその URL に書き換える（`crates/wingfold_kit/src/npm.rs`）。

- 束ねず（バンドルせず）にファイルのまま置く。ほかのファイルと同じく minify・圧縮・ハッシュ付きの名前（1 年キャッシュ）になる
- 探し方は Node と同じ：`exports`（条件は `browser`・`import`・`module`・`default` と `production` / `development`。書かれた順に最初に合うもの）、なければ `browser`・`module`・`main`
- ES モジュールはそのまま。CommonJS（React など）は ES モジュールに包み直す：`exports.x = …` などで出している名前を読み取って名前付きの export にし、`export default` は `module.exports`
- `process.env.NODE_ENV` は `"production"`（`wingfold kit dev` では `"development"`）に置き換え、`if` で使われない側の `require` は読み込まない（React は本番用だけが入る）
- サーバーのコードは、Node などがそのまま `node_modules` から読む

**島（React・Vue のコンポーネントを Wingfold のコンポーネントの中に置く）**：`@wingfold/runtime/react` と `@wingfold/runtime/vue`。`$effect` の中で呼ぶと、そこで読んだ値が変わるたびに新しい props で描き直す（React・Vue の中の状態は残る）。Wingfold のコンポーネントが消えると片付ける。ブラウザでだけ描く（サーバーは空の要素を送る）。

```svelte
<script lang="ts">
  import { react } from "@wingfold/runtime/react";
  import Chart from "./Chart.tsx";            // アプリの .tsx / .jsx も、npm のコンポーネントも

  let { points } = $props();
  let picked = $state(0);
  let el = $state<HTMLElement | null>(null);
  $effect(() => react(el, Chart, { points, onPick: (n: number) => (picked = n) }));
</script>

<div bind:this={el}></div>
```

- アプリの `.tsx`・`.jsx` は `wingfold kit build` が JSX を変換する（React の自動のランタイム `react/jsx-runtime`）。`.vue` のファイルは島にせず `wingfold convert` で書き換える（`@wingfold/runtime/vue` はビルド済みの Vue のコンポーネントのため）
- 島を使うページは React（brotli で約 60 KB）や Vue（約 40 KB）も読み込む。全体を書き換えるまでのつなぎに

**ヘッドレスなライブラリ**：見た目を持たず、状態と計算だけを持つライブラリ（TanStack Table の `@tanstack/table-core` など）は、Wingfold の `$state` から使える。`@wingfold/runtime/table` は TanStack Table をつなぐもの。オプションを getter のまま読むので、表を読むマークアップは `rows` や `state` が変わると描き直される。サーバーでも描ける（最初の HTML に表が入る）。

```svelte
<script lang="ts">
  import { createTable, getCoreRowModel, getSortedRowModel, flexRender } from "@wingfold/runtime/table";

  let { rows } = $props();
  let state = $state({});
  const table = createTable({
    get data() { return rows },
    columns,
    get state() { return state },
    onStateChange: (u: any) => (state = typeof u === "function" ? u(table.getState()) : u),
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
  });
</script>

{#each table.getRowModel().rows as row (row.id)}
  <tr>{#each row.getVisibleCells() as cell (cell.id)}<td>{flexRender(cell.column.columnDef.cell, cell.getContext())}</td>{/each}</tr>
{/each}
```

- `npm i react react-dom`・`npm i vue`・`npm i @tanstack/table-core` が要る（使うものだけ）。型は `@types/react` などを入れると効く
- Rust のサーバーでも、表のコンポーネントを最初の HTML まで描ける（見出し・行・セル・最初の並べ替え・ページ分け・列の表示/非表示。列のグループと、最初から絞り込みが入った状態は WF601）。今の制限：`wingfold kit dev` は保存のたびに npm のファイルも置き直す（島と表の例で、ビルド全体が 60〜80 ms）

## 競合との比較

`compare/` の一式で、同じ仕様のアプリを各フレームワークで書いて計測した（2 コアの VM、Chrome 158、Node 22.23、Bun 1.4。計測の一式と結果は `compare/`）。

| 観点 | Wingfold | 主な比較相手 |
|---|---|---|
| サーバーレンダリングの処理量（記事 30 件のページ、req/s） | **7,508** | SvelteKit 1,084・Nuxt 345・Next.js 162 |
| トップページで読み込む JS（brotli） | **9.4 KB** | SvelteKit 32.8・Nuxt 68.7・Next.js 116.7 KB |
| ページが操作できるまで（CPU 4 倍遅） | **279 ms** | SvelteKit 415・Nuxt 442・Next.js 852 ms |
| API（Node、GET /json・POST /echo、req/s） | 109,264・**87,125** | Hono 108,414・75,942、Elysia 106,594・59,542、Express 25,248・21,378 |
| UI の JS（brotli） | **4.5 KB** | Svelte 14.6・Solid 21.3・Vue 23.2・React 57.8 KB |
| UI の更新の速さ（Vanilla JS 比、9 操作の幾何平均） | **1.20×** | Solid 1.26・Svelte 1.40・Vue 2.07・React 2.20 |

- 幾何平均は「行を選ぶ」（Vanilla JS で 0.1 ms）の比が効きやすい。それを除いた 8 操作では Wingfold 1.12×・Solid 1.13×・Svelte 1.13×
- このコンポーネントでは自動選択が実行時追跡の JS を選ぶ。静的 JS・WASM を強制しても同程度（1.25×・1.30×）
- 残る差：機能では実行時の画像変換（外部の画像や式の `src`）がない
- API の行：4 コアの Linux（aarch64）の VM、Node 22.24、サーバーと oha を別々のコアに固定、3 回の中央値（2026-12-20。`compare/server/results/server-2026-12-20.json`）。ほかの行は上の 2 コアの VM での値
- 再現：`compare/ui`（`npm install && npm run build && npm run bench`）、`compare/fullstack`（各ディレクトリで `npm install` のあと `node run.mjs`）、`compare/server`（`npm install && node run.mjs`）。負荷には [oha](https://github.com/hatoo/oha) を使う（PATH に置くか、`OHA` で場所を指定。Chrome は自動で探す。`CHROME_BIN` でも指定できる）

## Rust のサーバー

Wingfold Kit のサーバー側（`load`・API・サーバーレンダリング）は Rust でも書ける。ブラウザで動く部分（コンポーネントの JS・WebAssembly、ルーター、ハイドレーション）は TypeScript 版と同じものを使う。TypeScript 版（Node・Bun・Deno・Workers・Vercel・Netlify）はこれまでどおり使えて、Rust 版はもう 1 つの選び方。1 つのアプリの中では混ぜない（`+page.ts` と `+page.rs` を両方置くとビルドで止まる）。

アプリは普通の Cargo のプロジェクトで、`build.rs` が Wingfold のコンパイラ（`wingfold_build`）を呼ぶ。`wf` コマンドも npm も要らず、`cargo build` で 1 つのバイナリになる（クライアントのファイルも中に入る）。例は `examples/kit-app-rs`。

```sh
wingfold create my-app --rust       # Cargo.toml・build.rs・src/main.rs・Dockerfile・例のページと API・AGENTS.md
wingfold create my-app --shuttle    # Shuttle 用（#[shuttle_runtime::main]。shuttle deploy で載る）
cd my-app && cargo run              # http://localhost:3000
wingfold kit dev app                # 変更を見て cargo でビルドし直し、サーバーを入れ替えてページを読み直す（約 1 秒）
```

crate は crates.io から、`wingfold` コマンドと同じバージョンを使う。ほかから取るときは `--wingfold-version <版>`、`--wingfold-git <url>`（環境変数 `WF_GIT` でも可）、手元のチェックアウトなら `--wingfold-path <dir>`。データベース付きは `--db sqlite`・`--db postgres`・`--db mysql`（上の「データベース付きで作る」）。

```rust
// build.rs
fn main() {
    wingfold_build::app("app").title("My app").build();
}

// src/main.rs
wingfold_server::include_app!(); // build.rs が作ったコード（app() とルートのモジュール）

#[tokio::main]
async fn main() -> std::io::Result<()> {
    wingfold_server::serve(app()).await // PORT（既定 3000）で待ち受ける。axum の Router が欲しければ wingfold_server::router(app())
}
```

ページは `+page.wf` と `+page.rs`。決まった名前の関数（`load`・`title`・`meta`）を書くだけで、マクロは使わない。

```rust
// app/routes/users/[id]/+page.rs
use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Data { pub id: i32, pub name: String }

pub async fn load(ctx: &mut Ctx) -> Result<Data> {
    let id: i32 = ctx.param("id")?; // 数でなければ 404
    let u = crate::db::user(id).await.ok_or_else(|| error(404, "ユーザーがいません"))?;
    Ok(Data { id: u.id, name: u.name.clone() })
}

pub fn title(data: &Data) -> String { format!("{} さん", data.name) }
```

```svelte
<!-- app/routes/users/[id]/+page.wf -->
<script lang="ts">
  import type { Data } from "./$types"   // build.rs が Rust の構造体から作る
  let { data }: { data: Data } = $props()
</script>

<h1>{data.name}</h1>
```

- **型**：`build.rs` が `+page.rs`・`+layout.rs` の構造体を syn で読み、そのフォルダの `$types.ts` を書く（`+layout.rs` の `Data` は `LayoutData`）。`#[serde(rename_all・rename・skip)]` を反映する。`$types` の型を使うコンポーネントは、Rust の構造体をそのまま受け取る（JSON を通さない）。コンポーネントに `{ … }` で書いた型でもよい（そのときは JSON を通してコンポーネントの構造体に入れる）
- **API**：`+server.rs` に `get`・`post`・`put`・`patch`・`delete`。引数は `&mut Ctx`・`Query<T>`・`Json<T>`・`Form<T>`・`Path<T>` を好きな順で。戻り値は文字列・`Json(…)`・`()`（204）・`Reply`、またはそれらの `Result`。合わない入力は 400（TypeScript 版と同じ `{ "error": "invalid", "where", "issues": [{ "path", "message" }] }`）
- **型付きクライアント**：`app/$api.ts` も `+server.rs` の引数と戻り値の型から作る。使い方は TypeScript 版と同じ（`api("/api/hello").GET({ query: { name: "Wingfold" } })`、型が合わなければ tsc が止める）
- **フォームのアクション**：`+page.rs` の `pub mod actions { pub fn default(ctx: &mut Ctx, Form(f): Form<Signup>) -> Result<Welcome> … }`。`?/login` で名前付きのアクション。戻り値はページの `form` に入り、`fail(409, v)` はその状態で、`redirect` は 303 で返す。ページを読み直さずに送るのも TypeScript 版と同じ
- **入力の検証**：型（serde）に合わない項目は、最初の 1 つだけでなく全部にメッセージ（英語）を付けて 400（`form.errors`・`form.values` でページに出す。enum は選べる値を、`#[serde(default)]` は省略を、`wingfold_server::checkbox` はチェックボックスを表す）。型で書けない決まりは `Issues` で足す（`v.check(ok, "name", "2〜20 文字で") … v.done()?`）
- **フックとミドルウェア**：`app/hooks.rs` と `+middleware.rs` の `pub async fn handle(ctx: &mut Ctx, next: Next) -> Result<Reply>`。`next.run(ctx).await` の前後に書く。そのリクエストだけの値は `ctx.set_local(v)` / `ctx.local::<T>()`。定番のヘッダーは `wingfold_server::security_headers(ctx, next)`
- **型付きの環境変数**：`app/wf.json` の `"env"`（TypeScript 版と同じ書き方）から `Env` 構造体を作り、起動時に確かめる（`crate::env().NAME`。合わない値があると理由を出して止まる）。`public` の値はビルド時に決まり、ブラウザの `app/$env.ts` と同じ
- **エラーとリダイレクト**：`Err(error(404, "…"))`・`Err(redirect(303, "/"))`。`?` で返せる。ほかのエラーは 500（中身はサーバーのログにだけ出る）。エラーページ（`+error.wf`）はレイアウトの中に出る
- **Cookie・ヘッダー**：`ctx.cookies().get / set / delete`（HttpOnly・SameSite=Lax・localhost 以外は Secure が既定）、`ctx.set_header`
- **そのほか**：レイアウト（`+layout.rs` の `load`・`title`・`meta`）、`<head>` の `meta()`・`links()`・`scripts()`・`jsonld()`（`json!({ … })` を返す）、ページ移動のデータ要求（`x-wf-data`）、ハッシュ付きのクライアントのファイル（1 年キャッシュ、brotli・gzip）、`app/static`、別サイトからのフォーム送信の拒否（CSRF）

コンポーネントの描画：コンポーネントの `<script>` は TypeScript のまま、サーバーで要る部分（props・`$state` の最初の値・`$derived`・テンプレートとそこから呼ぶ関数）だけをコンパイル時に Rust にする（`crates/wingfold_rs`）。対応している書き方では TypeScript のサーバーと同じ HTML を出す（`e2e/rs-ssr.test.mjs` が 31 例で 1 バイトずつ比べて確かめている）。数の書き方も JS と同じ（`1e21`・`-0`・`toFixed` など）。`$context`、`{#each}`・`{:then}` の分割代入、要素やコンポーネントへの `{...obj}`、`Date`（`toLocaleDateString("ja-JP")` などの書式化を含む。書式が JS と同じになるのは ja・en-US・en-GB・de・fr・es・it・pt-BR・ko・zh-CN・zh-TW）、`localeCompare`、表のコンポーネント（`@wingfold/runtime/table`）も写せる。Rust にできない書き方（`Promise`・配列の `[...a]`・`toLocaleDateString` の書式オプション・`.wf.ts` から import した型など）はビルドで止まり（WF601）、理由と書き換え方を出す。`wingfold rs <file.wf>` で、コンポーネントがどんな Rust になるかを見られる。`Record<string, T>`（`HashMap`）と、条件の中の `a && b` も写せる。

ブラウザだけで描くコンポーネント：`<script lang="ts" ssr="client">` と書くと、サーバーはそのコンポーネントの場所を空けておき、ブラウザがハイドレーションの途中でそこに描く（`window` など、サーバーにないものを使うコンポーネントに。中身は検索エンジンに届かない）。TypeScript のサーバーでも同じ。

速さ（`e2e/bench-server/run-rs.mjs`、同じ 4 つのルート、oha の 64 接続、4 コアの Linux（aarch64）の VM で負荷をかける側と同居、2026-12-20 に計測）：

| 実行環境 | サーバー | / | /json | /users/42 | /page/7 | /page/7 の p99 | 最大メモリ |
|---|---|---:|---:|---:|---:|---:|---:|
| Node | wingfold kit（TypeScript） | 109,067 | 105,701 | 101,788 | 60,881 | 2.02 ms | 97 MB |
| Bun | wingfold kit（TypeScript） | 316,251 | 303,888 | 300,305 | 100,564 | 1.22 ms | 71 MB |
| Rust | wingfold kit（Rust） | 440,856 | 452,756 | 452,100 | 330,159 | 0.77 ms | 8 MB |

（毎秒の処理数。2 回測った良いほう。`/page/7` は 20 行の一覧を描くページで、Rust は Node の 5.4 倍・Bun の 3.3 倍。メモリは Node の約 1/12。3 つを同じ回で測った値で、[パフォーマンス](/docs/performance)の表とは測った回が違うため、TypeScript 版の値は一致しない）

ほかの Rust のサーバーとの比較（同じルート・同じ内容。`e2e/bench-server/rs-others` を `cargo build --release` してあれば `run-rs.mjs` が一緒に測る）：

| サーバー | / | /json | /users/42 | /page/7 | /page/7 の p99 |
|---|---:|---:|---:|---:|---:|
| wingfold kit（Rust） | 440,856 | 452,756 | 452,100 | 330,159 | 0.77 ms |
| axum（手書きの HTML） | 459,572 | 443,186 | 453,460 | 325,814 | 0.58 ms |
| actix-web（手書きの HTML） | 590,973 | 604,914 | 576,925 | 369,475 | 1.90 ms |
| axum ＋ Leptos 0.8 の SSR | 492,094 | 468,010 | 457,331 | 165,708 | 0.74 ms |
| axum ＋ Dioxus 0.7 の SSR | 463,509 | 465,499 | 465,756 | 105,835 | 1.19 ms |

（上の表と同じ回。ページは Wingfold が手書きの axum と並び、Leptos の約 2.0 倍・Dioxus の約 3.1 倍。手書きの actix-web は約 1.1 倍速い。Wingfold のページはハイドレーション用の目印と `Link` ヘッダーの分だけ大きく（3,722 バイト、ほかは約 2.9 KB）、ルーティング・`load`・データの JSON 化まで Kit 全体を通る。Leptos・Dioxus はコンポーネントの描画だけを axum の中で呼んだもので、実際のアプリはルーターやハイドレーションの分だけ遅くなる見込み。以前の 2 コアのマシン（このページが約 70,000）では、`WF_RUNTIME=per-core` と `mimalloc` 機能（下記）で約 78,000、ページのキャッシュ（`pub const CACHE`）から返すと約 110,000）

配置：Docker（雛形の `Dockerfile`。Rust のイメージでビルドし、バイナリ 1 つを小さなイメージに）、Leapcell（ビルドのコマンド `cargo build --release`、起動 `./target/release/<名前>`、`PORT` で待ち受け）、Shuttle（`--shuttle` の雛形。`build.rs` の中で Wingfold のビルドが走るので `cargo build` だけの Shuttle でも動く）、VPS（バイナリを置いて起動）。Shuttle の雛形はコンパイルまで確かめた（実際の配置はまだ）。

実行環境：既定では tokio のマルチスレッドの実行環境で動く。`WF_RUNTIME=per-core` を設定すると、コアごとに単一スレッドの実行環境を立て（数は `WF_THREADS`、既定はコア数）、それぞれが接続を受ける（Unix は SO_REUSEPORT、それ以外は 1 つのソケットを共有）。ほかは何も変わらない（コード、`cargo run`、`wingfold kit dev` とも同じ）。毎秒のリクエスト数は上がりうるが、混んだスレッドをほかのスレッドが手伝わないため、遅い側の応答は遅くなる（以前の 2 コアのマシンで、`/` は約 +8%、`/page/7` は約 +2%、`/page/7` の p99 は 2.6 → 3.8 ms）。スレッドを止める処理（`std::thread::sleep` や長い計算）は、既定の実行環境のワーカーと同様に、そのスレッドの接続をすべて待たせる。`tokio::task::spawn_blocking` に移すこと（`block_in_place` は単一スレッドの実行環境ではパニックになる）。

メモリの割り当て器：アプリの Cargo.toml で `wingfold_server = { …, features = ["mimalloc"] }` とすると、mimalloc がプログラムの割り当て器になる（雛形の Cargo.toml にコメントで書いてある）。ページの毎秒のリクエスト数が数 %〜1 割ほど上がる（以前の 2 コアのマシンで、`/page/7` は 64 接続で +3%、1 コアで +10%、`WF_RUNTIME=per-core` と合わせて約 +18%）。ほかのルートはほぼ同じ。メモリも変わらない（Linux の Transparent Huge Pages を使わずにビルドする。使うと速さは変わらずメモリが約 2 倍になる）。ビルドに C コンパイラが要る。自分で `#[global_allocator]` を置くアプリでは使わない。

### TypeScript の Kit と組み合わせる（画面は TypeScript、API は Rust）

画面とサーバーレンダリングは TypeScript の Kit に、API は Rust のサーバーに分けられる。サーバーを 2 つ動かし、Kit が `/api` への要求を Rust のサーバーに回す。コンポーネントを Rust に変換しないので、Rust のサーバーレンダリングの制限（WF601）も関係ない。

```json
// web/app/wf.json（TypeScript の Kit）
{
  "env": { "API_URL": { "type": "url", "default": "http://localhost:4000" } },
  "proxy": { "/api": "API_URL" }
}
```

```rust
// api/build.rs（Rust のサーバー。PORT=4000 で起動する）
fn main() {
    wingfold_build::app("app").api_client("../web/app/$backend.ts").build();
}
```

```ts
// web/app/routes/+page.ts
import { api } from "../$backend.ts";

export async function load() {
  return await api("/api/hello").GET({ query: { name: "Wingfold" } });
}
```

- `"proxy"`：前置きのパスの下で、Kit のアプリにルートがない要求を、そのまま指定のサーバーに送る。パス・クエリ・本文・ヘッダーはそのままで、`x-forwarded-host`・`x-forwarded-proto`・`x-forwarded-for` を足す。Kit 自身のルート（`+server.ts` など）が先。値は `"env"` の環境変数の名前（公開しないもの）か、`http://…` の URL
- 別のサイトからのフォーム送信は、Kit が送る前に 403 で断る。通したものは `sec-fetch-site: same-origin` を付けて送るので、Rust 側の CSRF の確認も通る
- 送り先が答えないときは 502
- `api_client`：Rust の `+server.rs` から作る型付きクライアント（`app/$api.ts` と同じもの）を、TypeScript のアプリにも書き出す。`cargo build` のたびに書き直す（そのファイルは手で直さない）。ブラウザでは Kit の proxy を通り、サーバー（`load`）では `API_URL` に直接つなぐ
- サーバー（`load`）から呼ぶときは、ブラウザの Cookie は付かない。ログインが要る API は、`fetch` で必要なヘッダーを付けて呼ぶ
- 開発中：Rust のサーバー（`PORT=4000 cargo run`）と、Kit の `wingfold kit dev app` をそれぞれ起動する
- 本番：2 つのサーバーを動かし、`API_URL` で Rust のサーバーの場所を渡す。Rust のサーバーは外に公開せず、Kit からだけ届くようにしてもよい

### TypeScript 版にある残りの機能

TypeScript 版の Kit にある機能は、これで Rust 版にもひととおりそろった。書き方は Rust に合わせてあるが、決まりごと（Cookie の形式、ストリーミングの送り方、`wf.json` の書き方）は TypeScript 版と同じ。

- **セッション**：`Sessions<T>` が、暗号化した Cookie にセッションを入れる。形式は `@wingfold/kit` の `session()` と同じ（AES-256-GCM と HKDF-SHA256）。だから TypeScript のサーバーが作った Cookie を Rust で読めるし、その逆もできる。両方向とも e2e で確かめた。使える操作は次のとおり。
  - `read`
  - `require`（いなければ 401）
  - `require_or_redirect`
  - `set`
  - `touch`
  - `destroy`

  合言葉は複数並べられる（`with_secrets`）ので、入れ替えるときも古い Cookie をそのまま読める。パスワード用に `hash_password` と `verify_password` もある（PBKDF2。形式は TypeScript 版の `hashPassword` と同じ）。
  ```rust
  pub static AUTH: LazyLock<Sessions<User>> = LazyLock::new(|| Sessions::new(&crate::env().SESSION_SECRET));
  // ログイン：AUTH.set(ctx, &user)?;   いまの人：AUTH.require(ctx)?;   ログアウト：AUTH.destroy(ctx);
  ```
- **ストリーミング**：`Data` の項目を `Defer<T>` にすると、ページを先に送り、その値はできたときに後から送る。`Defer::new(async move { … })` で作る。
  - コンポーネントの側は TypeScript 版と同じ `{#await data.posts}`。待っている間の部分をサーバーが描く。
  - 値は、ページの後ろに `<script>` として流れてくる。
  - ページ移動のデータ要求には、NDJSON で 1 行ずつ届く。
  - `Err(error(503, "…"))` を返すと、失敗の側（`{:catch}`）に出る。
  - `$types.ts` の型は `Promise<T>` になる。
- **ページのキャッシュ**：`+page.rs` か、いちばん近い `+layout.rs` に `pub const CACHE: Cache = Cache { max_age: 60, stale_while_revalidate: 600, vary: &[] };` と書く。
  - 期限の内側にあるページは、メモリから返す（`x-wf-cache: hit`）。
  - 期限を過ぎても、`stale_while_revalidate` の間は古いページをすぐに返し、裏で描き直す。
  - 決まりは TypeScript 版と同じ。Cookie を読んだページは、Cookie を持たない人にだけ使い回す。アクションが成功すると、そのページを捨てる。
  - 手で捨てるときは `wingfold_server::cache::invalidate(Some("/path"))`。
- **事前レンダリング**：`pub const PRERENDER: bool = true;` と書いたページは、起動時に 1 度だけ描き、あとはずっとメモリから返す。
  - `[id]` のようなパラメーターがあるページは、`pub fn entries() -> Vec<Vec<(String, String)>>` で、描くページを並べる。
  - `<バイナリ> --prerender <dir>` は、そのページとクライアントのファイルをフォルダに書き出す。書き出すのは `about.html` と `about/__data.json`。静的なホストにそのまま置ける。
- **多言語**：`app/wf.json` の `"i18n": { "locales": ["ja", "en"], "default": "ja" }` と、`app/i18n/<言語>.json` で設定する（書き方は TypeScript 版と同じ）。
  - 言語はパスの先頭で決まる（`/en/users/1`）。
  - コンポーネントでは `import { t, href, n } from "../$i18n.ts"` を使う。複数形、数の書き方、言語付きのリンクを Rust の描画でもそのまま出す。
  - サーバーのコードでは `ctx.t("users.posts", &[("count", 2.into())])` と `ctx.locale()` を使う。
  - `<html lang>` も言語に合わせる。
- **WebSocket**：`+socket.rs` に `open(ws)`・`message(ws, m: T)`・`close(ws)` を書く。
  - 部屋は `ws.subscribe(topic)` と `publish(topic, &v)` で作る。
  - 型 `T` に合わないメッセージには、自動で `{ "error": "invalid", "issues": [...] }` を返す。
  - つながる前に、別のサイトからの接続を断る。フックとミドルウェアもその前に通る。
  - `pub type Out` と `pub type Query` を書くと、`app/$api.ts` の `socket("/chat/:room")` に型が付く（TypeScript 版と同じ使い方）。
- **OpenAPI**：`app/wf.json` に `"openapi": { "title", "version", "docs": "/api-docs" }` と書く。すると、`+server.rs` の引数と戻り値の型から、ビルド時に OpenAPI 3.1 の文書を作る。
  - `///` のコメントは説明になる。
  - `src/` の構造体（`crate::auth::User` など）も、`use` をたどって型にする。
  - `/openapi.json` で文書を、`docs` で指定したパスで Swagger UI を出す。
- **ファイルのアップロード**：`ctx.multipart().await?` で受け取る（`m.file("file")` と `m.field("note")`）。ファイルには `file_name`・`content_type`・`data` がある。
  - `Form<T>` は multipart の送信も受け付ける。
  - 別のサイトからの送信は、ほかのフォームと同じく 403 で断る。
- **コマンドと定期実行**：`app/commands/cleanup.rs` に `pub async fn run(cmd: Command, args: Args) -> Result<()>`（引数はどちらも省ける）と、`pub const DESCRIPTION`・`pub const SCHEDULE` を書く
  ```rust
  use wingfold_server::prelude::*;

  pub const DESCRIPTION: &str = "Delete old sessions";
  pub const SCHEDULE: &str = "0 3 * * *";

  #[derive(Deserialize)]
  pub struct Args {
      /// Older than this many days
      #[serde(default = "month")]
      days: u32,
      dry_run: bool, // --dry-run。なければ false
  }
  fn month() -> u32 { 30 }

  pub async fn run(cmd: Command, args: Args) -> Result<()> { … }
  ```
  - アプリのバイナリに入る：`my-app run`（一覧）、`my-app run cleanup --days 7`、`my-app cron`（定期実行。起動するのは 1 つだけ）。開発中は `cargo run -- run cleanup` か `wingfold kit run app cleanup`
  - 名前・引数・終了コード・時刻の書き方・`"timezone"` は TypeScript 版と同じ。`Option<T>` と `Vec<T>` は省ける。`///` のコメントは `--help` に出る。自分の決まりは `Issues` で足す
  - `cmd.stopped().await` と `cmd.is_stopped()` で Ctrl+C と SIGTERM が分かる。`cmd.scheduled_at` は予定の時刻
  - `wingfold_server::serve(app())` がこれらの引数を見る。自分でルーターを配信する `main` では、その前に `wingfold_server::command(&app).await` を呼ぶ
  - UTC 以外のタイムゾーンには、OS のタイムゾーンのデータが要る（小さいコンテナのイメージでは `tzdata` パッケージ）
- **テストの道具**：`wingfold_server::test::TestApp::new(app())` を使うと、サーバーを起動せずに本物のルートを通せる。
  - `get` と `data`（データ要求）
  - `post_json` と `post_form`
  - `delete` と `request`
  - `run`（コマンド。`t.run("cleanup", json!({ "days": 1 })).await`）
  - Cookie は覚えていて、次のリクエストで送る。
  - 返事は `.status`・`.text()`・`.json()`・`.header()`・`.props()`（ページに渡した props）で調べる。
  - 雛形にも `src/tests.rs` があるので、`cargo test` ですぐ試せる。

型付きの環境変数と組み合わせた例が、`examples/kit-app-rs` にある。中身は、ログイン（`/api/login`・`/api/me`）、`/users/[id]` の投稿のストリーミング、`/stats` のキャッシュ、`/about` の事前レンダリング、`/en` の英語、`/chat/[room]` のチャット、`/api/upload`、`/api-docs`、そして `src/tests.rs` のテスト。

まだないもの：実際の Shuttle と Leapcell への配置（雛形はある）。コンポーネントの中の `Promise` は、`Defer` の値を受け取る `{#await}` だけが写せる。

テスト：`e2e/kit-rs.test.mjs`（`examples/kit-app-rs` をビルドして起動し、ページ・データ要求・エラー・リダイレクト・API・Cookie・ファイル・CSRF・アクションと検証・フックとミドルウェア・環境変数を HTTP で確かめ、jsdom でハイドレーション・ページ移動・その場でのフォーム送信・ブラウザだけで描くコンポーネントを確かめる。そのほか、セッション（TypeScript 版との往復）・ストリーミング・キャッシュ・事前レンダリングと書き出し・多言語・WebSocket・OpenAPI・アップロード・`cargo test` も確かめる。`wingfold create --rust` の雛形をビルドして動かし、雛形のテストも通す）、`e2e/rs-ssr.test.mjs`、`e2e/kit-types`（Rust から作った `$api.ts` の型）。
