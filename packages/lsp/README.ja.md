# @wingfold/lsp

[English](README.md) | 日本語

Wingfold の部品（`.wf`）のための Language Server です。VS Code 以外のエディタで使います（[VS Code 拡張](https://marketplace.visualstudio.com/items?itemName=wingfold.wingfold-vscode)にはこのサーバーが入っているので、入れる必要はありません）。

- エラー表示：Wingfold の警告と TypeScript のエラーを `.wf` の該当箇所に
- ホバー・補完・定義へ移動（テンプレートの式の中でも）
- 参照の検索・名前の変更（`.wf` と `.ts` をまたいで）
- `<style>` の CSS の補完・ホバー・チェック
- 整形、`.wf` の名前の変更・移動に合わせた import の書き換え

## 入れ方

```sh
npm install -g @wingfold/lsp   # wingfold-lsp コマンド
```

Node.js 20 以降と、`wingfold` コマンド（`npm install -g @wingfold/cli`）が要ります。LSP の通信は標準入出力です。

| 設定（`initializationOptions`） | 既定 | |
|---|---|---|
| `wfPath` | `$WF_BIN`、なければ PATH の `wingfold` | wingfold コマンド |
| `envPath` | サーバーの横にあるもの | `wf-env.d.ts`（ルーンの型） |

## Neovim（0.11 以降）

```lua
vim.filetype.add({ extension = { wf = "wingfold" } })
vim.lsp.config("wingfold", {
  cmd = { "wingfold-lsp" },
  filetypes = { "wingfold" },
  root_markers = { "package.json", ".git" },
})
vim.lsp.enable("wingfold")
```

## Helix（`languages.toml`）

```toml
[language-server.wingfold]
command = "wingfold-lsp"

[[language]]
name = "wingfold"
scope = "source.wf"
file-types = ["wf"]
roots = ["package.json"]
language-servers = ["wingfold"]
```

## ライセンス

MIT OR Apache-2.0
