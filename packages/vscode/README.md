# Wingfold for VS Code

English | [日本語](README.ja.md)

An extension for editing [Wingfold](https://github.com/me-you/wingfold) components (`.wf`).

## Installing

- VS Code: search for "Wingfold" in the Extensions view, or install from the [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=wingfold.wingfold-vscode)
- Cursor, VSCodium and other editors that use Open VSX: install from [Open VSX](https://open-vsx.org/extension/wingfold/wingfold-vscode)

- Highlighting: markup as HTML, `<script>` and `{…}` as TypeScript, `<style>` as CSS
- With the Wingfold language server (bundled in the extension):
  - Diagnostics: Wingfold warnings and TypeScript errors at their place in the `.wf`
  - Hover, completion and go to definition (inside template expressions too)
  - Find references and rename (across `.wf` and `.ts`, including files that are not open)
  - CSS completion, hover and checks in `<style>`; template class names after `.`; `<style>` class names inside `class="…"`
  - Format Document: indenting the markup (`wingfold fmt`), TypeScript formatting for `<script>`, CSS formatting for `<style>`. Tabs and spaces follow the editor settings
  - Renaming or moving `.wf` files (whole folders too) rewrites the imports that refer to them (and the moved component's own relative imports)

## Screenshots

![Completion with the props' types inside a template expression](https://raw.githubusercontent.com/me-you/wingfold/main/docs/store/vscode/1-completion.png)

![A TypeScript error at its place in the template, and in the Problems view](https://raw.githubusercontent.com/me-you/wingfold/main/docs/store/vscode/2-type-errors.png)

![References to shared state across .wf and .ts files](https://raw.githubusercontent.com/me-you/wingfold/main/docs/store/vscode/3-references.png)

## Requirements

The `wingfold` command (used to turn each component into TypeScript): `npm install -g @wingfold/cli` or `cargo install wingfold_cli`. If it is not on the PATH, set its location in `wingfold.path`.

## Settings

| Setting | Default | Description |
|---|---|---|
| `wingfold.path` | `wingfold` | The wingfold command |
| `wingfold.nodePath` | (empty) | Node.js to run the language server with. Empty: VS Code's own |
| `wingfold.serverPath` | (empty) | The language server. Empty: the one inside this extension |
