# {{name}}

[English](README.md) | 日本語

Wingfold Kit のアプリ。

```sh
npm install
npm run dev      # http://localhost:3000（保存すると HMR）
npm run check    # Wingfold のエラーと型エラー
npm test         # tests/*.test.ts（Node 22.18 以降。@wingfold/kit/test でアプリをサーバーなしで呼ぶ）
npm run build    # dist/ に本番ビルド
npm start        # Node で起動（bun dist/server/bun.js・deno run --allow-net --allow-read --allow-env dist/server/deno.js でも）
```

- ページ：`app/routes/**/+page.wf`、そのデータ：`+page.ts`、API：`+server.ts`
- 設定：`app/wf.json`（環境変数・OpenAPI・多言語など）
- AI のアシスタントで開発するときの決まりは `AGENTS.md`
