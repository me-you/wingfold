# Wingfold for VS Code

[English](README.md) | 日本語

[Wingfold](https://github.com/me-you/wingfold) のコンポーネント（`.wf`）の編集を支援する拡張です。

## 入れ方

- VS Code：拡張機能のビューで「Wingfold」を検索するか、[Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=wingfold.wingfold-vscode) から入れる
- Cursor・VSCodium など Open VSX を使うエディタ：[Open VSX](https://open-vsx.org/extension/wingfold/wingfold-vscode) から入れる

- 色分け：マークアップは HTML、`<script>` と `{…}` は TypeScript、`<style>` は CSS
- Wingfold の Language Server（拡張の中に同梱）による次の機能
  - エラー表示：Wingfold の警告と TypeScript のエラーを `.wf` の該当箇所に
  - ホバー・補完・定義へ移動（テンプレートの式の中でも）
  - 参照の検索・名前の変更（`.wf` と `.ts` をまたいで、開いていないファイルも）
  - `<style>` の CSS の補完・ホバー・チェック、`.` のあとにテンプレートのクラス名、`class="…"` の中に `<style>` のクラス名
  - 整形（Format Document）：マークアップの字下げ（`wingfold fmt`）、`<script>` は TypeScript、`<style>` は CSS の整形。タブ・スペースはエディタの設定どおり
  - `.wf` のファイル名の変更・移動（フォルダーごとも）で、それを読み込む import を書き換える（移動したコンポーネント自身の相対 import も）

## 画面

![テンプレートの式の中で、props の型に沿った補完](https://raw.githubusercontent.com/me-you/wingfold/main/docs/store/vscode/1-completion.png)

![テンプレートの該当箇所と「問題」に出る TypeScript のエラー](https://raw.githubusercontent.com/me-you/wingfold/main/docs/store/vscode/2-type-errors.png)

![.wf と .ts をまたいだ共有の状態の参照](https://raw.githubusercontent.com/me-you/wingfold/main/docs/store/vscode/3-references.png)

## 必要なもの

`wingfold` コマンド（各コンポーネントを TypeScript に変換するのに使います）：`npm install -g @wingfold/cli` か `cargo install wingfold_cli` で入ります。PATH にないときは、設定の `wingfold.path` に場所を書いてください。

## 設定

| 設定 | 既定 | 内容 |
|---|---|---|
| `wingfold.path` | `wingfold` | wingfold コマンド |
| `wingfold.nodePath` | （空） | Language Server を動かす Node.js。空なら VS Code のもの |
| `wingfold.serverPath` | （空） | Language Server。空なら拡張の中のもの |
