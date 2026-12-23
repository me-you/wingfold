# @wingfold/lsp

English | [日本語](README.ja.md)

The language server for Wingfold components (`.wf`), for editors other than VS Code. (The [VS Code extension](https://marketplace.visualstudio.com/items?itemName=wingfold.wingfold-vscode) already contains this server.)

- Errors: Wingfold's warnings and TypeScript errors at their place in the `.wf`
- Hover, completion and go to definition (inside template expressions too)
- Find references and rename across `.wf` and `.ts`
- CSS in `<style>`: completion, hover and checks
- Formatting, and fixing imports when a `.wf` is renamed or moved

## Installing

```sh
npm install -g @wingfold/lsp   # the wingfold-lsp command
```

It needs Node.js 20 or later and the `wingfold` command (`npm install -g @wingfold/cli`). The server speaks LSP over stdin and stdout.

| Setting (`initializationOptions`) | Default | |
|---|---|---|
| `wfPath` | `$WF_BIN`, else `wingfold` on the PATH | the wingfold command |
| `envPath` | the one next to the server | `wf-env.d.ts` (the types of runes) |

## Neovim (0.11 or later)

```lua
vim.filetype.add({ extension = { wf = "wingfold" } })
vim.lsp.config("wingfold", {
  cmd = { "wingfold-lsp" },
  filetypes = { "wingfold" },
  root_markers = { "package.json", ".git" },
})
vim.lsp.enable("wingfold")
```

## Helix (`languages.toml`)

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

## License

MIT OR Apache-2.0
