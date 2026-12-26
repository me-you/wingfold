# Wingfold DevTools（ブラウザの拡張機能）

[English](README.md) | 日本語

ブラウザの開発者ツールに「Wingfold」のパネルを足します。`wingfold kit dev` で開いたページ、または `wingfold build --dev` でビルドしたコンポーネントを使うページ（Vite・素のページ・自分のサーバー）の部品・状態・更新・ページのデータを、開発者ツールの中で見られます。中身は、ページの右下に出るデバッグパネルと同じです。

## 入れ方（Chrome・Edge）

1. [Chrome ウェブストア](https://chromewebstore.google.com/)で「Wingfold DevTools」を検索し、「Chrome に追加」を押す。Edge も同じストアから入れられる（Edge が聞いてきたら、ほかのストアからの拡張機能を許可する）
2. そのページで開発者ツールを開くと、「Wingfold」のタブが出る

`wingfold build --dev` では、部品・更新のタブは Kit と同じように使え、ページのタブは SPA ルーター（`@wingfold/runtime/spa`）を使うページで出る。サーバーのタブは Kit のアプリ向け。

拡張機能そのものを開発するときは、`chrome://extensions` の「デベロッパー モード」で「パッケージ化されていない拡張機能を読み込む」からこのフォルダを読み込みます（ビルドの手順はありません）。ストアへの公開は `CONTRIBUTING.md` の「Releasing」にあります。

## できること

- **部品（Components）**：部品の木（どのファイルの部品か、動いているエンジン、更新された回数）。選ぶと props・`$state`・`$derived` が出る
  - `$state` は、JSON を入れて Enter を押すと書き換わる
  - 行にマウスを乗せると、ページの上でその部品を枠で示す
  - 「Pick on page」を押してから、ページの要素をクリックすると、その部品を選ぶ
  - 「Show in Elements」を押すと、その部品の最初の要素を Elements パネルで選ぶ
- **Elements パネルとの連携**
  - Elements パネルで要素を選ぶと、その要素の部品が Wingfold パネルでも選ばれる
  - Elements パネルのサイドバーに「Wingfold」の欄が出て、選んだ要素の部品（props・state・derived）を出す
- **更新（Updates）**：`$state` の変更の記録。「Flash updates」をオンにすると、更新された部品がページの上で光る
- **ページ（Page）**：サーバーが渡したもの（`params`・`data`・`layoutData`・`form`・`error` など）と、表示したページの記録（かかった時間つき）
- **サーバー（Server）**：サーバーが受けたリクエストと、その内訳の時間（hooks・middleware・各 `load`・アクション・エンドポイント・描画・キャッシュ・後から送った値）。行をクリックすると横棒で出る。TypeScript と Rust のどちらのサーバーでも出る

## しくみ

拡張機能はページに何も入れません。開発用のビルドのランタイム（`runtime/devtools.js`）が `window.__wf_devtools` を用意し、拡張機能はそれを `chrome.devtools.inspectedWindow.eval` で読みます（`version()` を 300 ms ごとに確かめ、上がったら `snapshot()` を読む）。書き換えも同じ道を通ります（`setState`・`highlight`・`pick`・`flash` など）。

本番のビルドには `window.__wf_devtools` がないので、パネルには「このページには Wingfold のデバッグ用の情報がない」という旨が（英語で）出ます。
