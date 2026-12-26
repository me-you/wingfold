# @wingfold/kit

[English](https://github.com/me-you/wingfold/blob/main/packages/kit/README.md) | 日本語

[Wingfold Kit](https://github.com/me-you/wingfold) のアプリのサーバー側です。ルート、サーバーレンダリング、
フォームのアクション、入力の検証、API、セッション、WebSocket、キャッシュ、テスト用の関数を持ち、
Node.js・Bun・Deno・Cloudflare Workers のそれぞれに合わせたアダプターで動きます。

Kit は必須ではありません。Wingfold のコンポーネントは単体で使えます。ルーティングやサーバーが欲しくなったら Kit を加えます。

## はじめかた

```sh
npx @wingfold/cli create my-app     # @wingfold/kit を設定済みのアプリ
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

## 読み込み先

| import | 内容 |
|---|---|
| `@wingfold/kit` | アプリのコードで使うもの：`error`・`redirect`・`fail`・`v`（検証）・`endpoint`・`session`・`socket`・`command` と、その型 |
| `@wingfold/kit/test` | テスト用の関数：`testApp` |
| `@wingfold/kit/node`・`/bun`・`/deno`・`/workers` | アダプター（`wingfold kit build` が書き出す入口のファイルが読み込む） |

## ドキュメント

- [ガイド](https://github.com/me-you/wingfold/blob/main/docs/guide.ja.md)（[English](https://github.com/me-you/wingfold/blob/main/docs/guide.md)）
- [GitHub の Wingfold](https://github.com/me-you/wingfold)

## ライセンス

MIT OR Apache-2.0
