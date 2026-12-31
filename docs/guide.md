# Wingfold guide

English | [日本語](guide.ja.md) · [README](../README.md)

Wingfold is an adaptive, compiler-first web framework without a virtual DOM.
State, the dependency graph and derived computation can run in WebAssembly; DOM operations and browser APIs run in JavaScript, and an update crosses the boundary once each way.

The aim: **the fastest and lightest reactive UI for large data** (on ordinary screens, on par with Svelte and Solid).

> The command is `wingfold` (`wf` is a short alias for the same command). Component files use the `.wf` extension.

## Installing and creating an app

```sh
npx @wingfold/cli create my-app     # scaffolds an app (pages, a component, an API, settings, AGENTS.md and the wingfold-kit skill for AI)
cd my-app && npm install
npm run dev                         # http://localhost:3000 (HMR on save)
npm run check                       # Wingfold errors and type errors
npm run build && npm start          # production build, then start it
```

- npm packages: `@wingfold/cli` (the `wingfold` command and its `wf` alias: a small launcher that runs the prebuilt binary for your platform), `@wingfold/cli-<os>-<cpu>` (the binary itself; an `optionalDependency`, so only your platform's is installed: linux-x64, linux-arm64, darwin-x64, darwin-arm64, win32-x64), and `@wingfold/kit` and `@wingfold/runtime` (what app code imports: types for the editor and tsc, and the testing helpers). They ship the way esbuild and Biome do, so Rust is not needed
- `WF_BINARY` points to another `wingfold` binary (one you built yourself, for example)
- `wingfold create <dir>` writes `app/routes` (a layout, a page, an error page, an API), `app/lib/Counter.wf`, `app/wf.json` (public environment variables), `package.json` (`dev`, `build`, `start`, `check`), `tsconfig.json`, `.gitignore` (generated files included), and for AI assistants `AGENTS.md`, `CLAUDE.md` and `.claude/skills/wingfold-kit/`. The new app has zero warnings and zero errors

### With a database (`wingfold create --db`)

```sh
npx @wingfold/cli create my-app --db sqlite                  # Drizzle + libSQL (an SQLite file, or Turso)
npx @wingfold/cli create my-app --db postgres                # Drizzle + postgres.js
npx @wingfold/cli create my-app --db mysql --orm prisma      # Prisma + MySQL
cd my-app && npm install
npm run dev          # applies the migrations first (predev), then starts
```

| | `--orm drizzle` (default) | `--orm prisma` |
|---|---|---|
| `--db sqlite` | Drizzle + libSQL (Turso too) | Prisma + `@prisma/adapter-libsql` |
| `--db postgres` | Drizzle + postgres.js | Prisma + `@prisma/adapter-pg` |
| `--db mysql` | Drizzle + mysql2 | Prisma + `@prisma/adapter-mariadb` (works with MySQL too) |

| Added | Contents |
|---|---|
| `app/lib/db.server.ts` | `db` (Drizzle or Prisma Client). A `.server.ts`, so the browser side cannot import it |
| The tables | Drizzle: `app/lib/db/schema.ts` (the `Todo` type too). Prisma: `prisma/schema.prisma` (the client is generated into `app/lib/generated/prisma` by `npm install`) |
| Migrations | Drizzle: `db/migrations` (written by drizzle-kit). Prisma: `prisma/migrations` and `prisma.config.ts` |
| `app/routes/todos` | a page that uses the database (reads in `load`; adds, completes and removes with actions) |
| `tests/db.test.ts` | SQLite: each test creates a fresh database file and applies the migrations. PostgreSQL, MySQL: uses `TEST_DATABASE_URL` (a database only for tests; its tables are emptied), skipped without it |
| `package.json` | Drizzle: `db:generate`, `db:migrate`, `db:studio`, `predev`. Prisma: `db:migrate` (`prisma migrate dev`), `db:deploy`, `db:studio`, `predev`, `postinstall` (`prisma generate`) |
| `app/wf.json` | `DATABASE_URL` (defaults: `file:local.db` for SQLite, `postgres://postgres:postgres@localhost:5432/app` for PostgreSQL, `mysql://root:root@localhost:3306/app?allowPublicKeyRetrieval=true` for MySQL). `allowPublicKeyRetrieval=true` lets the drivers log in to MySQL 8 or later without TLS: only for a database on your computer. Leave it out in production and connect over TLS. The Rust server does not need it |

- Start PostgreSQL or MySQL first. Docker setups and test databases: the "Databases" page of the site
- With a Rust server, `wingfold create my-app --rust --db sqlite|postgres|mysql` sets up SQLx. Use `crate::db::pool()` in `load` and actions. Migrations (`db/migrations/*.sql`) are embedded in the binary, and the ones not yet applied run at start. `cargo test` runs on an in-memory database for SQLite, and on `TEST_DATABASE_URL` for PostgreSQL and MySQL (`--orm` and `--shuttle` do not combine with it)
- `"type": "url"` for environment variables follows `URL.canParse` (a scheme, then something after the `:`; `file:local.db` and `sqlite:local.db` pass). The Rust build and server check it the same way

## Commands

```sh
cargo build
./target/debug/wingfold parse examples/TodoList.wf            # the syntax tree (JSON)
./target/debug/wingfold ir examples/TodoList.wf               # the IR (JSON)
./target/debug/wingfold check examples/TodoList.wf --explain  # warnings, and whether each part runs in WASM or JS (performance notes WF201–204 only with --perf or --explain)
./target/debug/wingfold check examples --types                # TypeScript type checking (errors at .wf positions)
./target/debug/wingfold check examples --emit-dts             # type checking, plus <Name>.d.wf.ts for each component
./target/debug/wingfold shadow examples/TodoList.wf           # the TypeScript used for type checking (--json adds the position map)
./target/debug/wingfold fmt examples                          # re-indents the markup (--check only checks)
./target/debug/wingfold kit dev examples/kit-app              # development server (rebuilds and reloads on save; --port, --runtime bun|deno)
./target/debug/wingfold kit build examples/kit-app --out dist # builds a Kit app (prerendering, minifying, brotli / gzip; --no-minify / --no-compress)
node dist/server/node.js                                      # runs it on Node.js (bun dist/server/bun.js for Bun)
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist                # default: chosen per component (WASM for sorting and the like, static JS for lists of records, dynamic JS elsewhere)
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist --static-js    # all static JS
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist --wasm --wat   # the numeric part of all in WASM (<Name>.wasm as separate files)
./target/debug/wingfold build examples/*.wf --out dist --wasm --wasm-load import       # for Cloudflare Workers and bundlers
./target/debug/wingfold build examples/*.wf examples/*.wf.ts --out dist --dynamic-js   # JS that tracks dependencies at run time (a baseline, for comparison)
./target/debug/wingfold build src --out dist --dev                                      # for development: the debug panel and the DevTools extension work
./target/debug/wingfold build src --out dist                                            # a folder: every .wf, .wf.ts and .ts inside, keeping the subfolders (imports stay valid)
cargo test                                                    # Rust tests
cd e2e && npm install && npm test                             # the end-to-end tests
cd e2e && npm run test:workers                                # --wasm-load import output and a Kit app inside workerd
cd e2e/bench-server && npm install && npm run bench           # Kit against Elysia, Hono and plain servers (needs oha)
cd e2e && npm run bench                                       # the three outputs compared
```

Two source files of one folder may not be written to the same file: `Card.wf` next to `Card.ts` or `Card.wf.ts` (all `Card.js`), or names that differ only in case (one file on macOS and Windows). `wingfold build` and Kit stop with an error that names both; rename one of them.

The runtime is written as TypeScript that runs once types are erased (erasable syntax only), so Node, Deno and Bun load it directly.

## Writing `.wf` components

```html
<script lang="ts">
  import { todos } from "./todos.wf.ts"     // state made in a .wf.ts works too
  let { header }: { header: Snippet } = $props()
  let count = $state<i32>(0)                // numbers are f64 unless annotated; i32 with a type annotation
  let query = $state("")
  let visible = $derived(todos.filter(t => t.title.includes(query)))
  let stats = $derived.heavy(summarize(todos))  // computed in a worker (undefined until then)
</script>

<script lang="ts" host>
  // code that always runs in JS (fetch, reading the DOM, external libraries)
  export async function load() { return (await fetch("/api/todos")).json() }
</script>

{@render header()}
<input bind:value={query} />
<button onclick={() => count++}>{count}</button>
{#each visible as t (t.id)}
  <TodoItem todo={t} />
{:else}
  <p>None</p>
{/each}

{#await user}
  <p>Loading…</p>
{:then u}
  <p>{u.name}</p>
{:catch e}
  <p>{e.message}</p>
{/await}

<style> p { color: gray } </style>   <!-- by default only inside this component (:global() for the whole page) -->
```

**Toggling classes**: `<li class="item" class:done={t.done} class:active>` (`class:active` is shorthand for the variable `active`). They are merged with the static classes into one `class`, so server rendering, hydration and every output get the same classes (`examples/ClassToggle.wf`)

**Choosing in a `<select>`**: `bind:value={role}` or `value={role}` on the `<select>` chooses the option with that value, wherever the options come from (`{#each}`, `{#if}`, `<optgroup>`, components) and also when they arrive or change later. When no option has the value, none is chosen (the field is blank), and the variable keeps it. With `multiple` the value is an array: `<select multiple bind:value={tags}>` takes a `$state<string[]>([])`. What the user chooses is always a string. Server rendering writes `selected` on the chosen options, so the right one shows before the JavaScript runs

**Element references (`bind:this`)**: `<input bind:this={input} />` puts the element itself in a `$state`. It is set when rendered and goes back to `null` when the element goes away (`{#if}` and the like). `$effect` runs after rendering, so use it there (focus, measuring, drawing on a canvas, handing it to a library). Type checking makes sure the tag's type (`HTMLInputElement` for `<input>`) fits the variable. It cannot be used on components (`<Card bind:this>`, WF502). It does nothing in server rendering (`examples/Focus.wf`)

```ts
let input = $state<HTMLInputElement | null>(null)
$effect(() => { input?.focus() })
```

**`$effect` and `$context`** (JS that runs in the browser; available with every output)

```ts
// Runs after the component appears, and again whenever a value it read changes. The returned function runs before the next run and when the component goes away
$effect(() => {
  document.title = `${count} items`
  const t = setInterval(tick, 1000)
  return () => clearInterval(t)
})

// Passes a value to every component below (no need to pass it through props)
$context.set("theme", { get name() { return dark ? "dark" : "light" } })
const theme = $context.get<{ name: string }>("theme")   // in a child or grandchild
```

- `$effect` does not run in server rendering (the browser runs it after hydration). `$context` reaches components the same way in server rendering
- In WASM and static JS components too, values read or written inside `$effect` are emitted so that JS can reach them

**SVG**: blocks, snippets and components work inside `<svg>` (and `<math>`) too. A component or snippet does not know where it is used, so its outermost tags decide: `<path>`, `<g>`, `<circle>` and so on make SVG elements. If they are only text, other components or tags HTML has too (`<a>`, `<title>`, `<style>`), put them in a `<g>`.

`{#await value}…{:then v}…{:catch e}…{/await}`: until the Promise settles, the first part is shown; then `{:then}` (the value) or `{:catch}` (the error). A value that is not a Promise goes to `{:then}` at once. With `{#await value then v}…{/await}`, nothing is shown while waiting.

- When the value changes to another Promise, the earlier Promise's result is ignored (even if it settles late)
- The value of `{:then}` is passed as a changing value, like an `{#each}` item, so destructuring such as `{:then { name, age }}` works
- In server rendering, a Promise renders the pending part. The browser also renders the pending part once, even for a settled Promise, so the server's HTML hydrates as it is
- Type checking: `u` in `{:then u}` has the resolved type (`Awaited<T>`), `e` in `{:catch e}` is `any`

## How the compiler works, and diagnostic codes

- **Parser**: splits `<script>`, `<script host>`, `<style>` and the markup. Elements, attributes (static / `{expression}` / `"a {b}"` / `bind:` / `{...spread}` / shorthand `{x}`), `{#if}{:else if}{:else}`, `{#each list as item, i (key)}{:else}`, `{#snippet}`, `{@render}`, comments. Errors carry positions
- **Script analysis** (TypeScript parsed with oxc): `$props` / `$state` / `$derived` / `$derived.heavy`, WASM types from type annotations (i32 / f64 / bool / string / structs / arrays), what each function reads and writes, imports from `.wf.ts`
- **IR**:
  - the dependencies of every value are fixed at compile time
  - the template is split into "a static HTML skeleton + the places that change (with node paths)"; `<!>` marks where dynamic content goes
  - when an element's only child is `{expression}`, its `textContent` is updated directly (no insertion point)
  - each element gets the class used for scoped CSS
- **Choosing WASM or JS, and diagnostics**

| Code | Severity | Meaning |
|---|---|---|
| WF001 | error | syntax error in the markup |
| WF002 | error | syntax error in the script |
| WF003 | error | syntax error in a template expression |
| WF101 | error | `$state` or the like used in `<script host>` |
| WF102 | error | `bind:` given something other than a `$state` |
| WF103 / WF104 | error | `$props` / `$state` / `$derived` taken the wrong way (`$state` and `$derived` have to be the value of a variable) |
| WF105 | error | a name the compiler uses itself (`$`, `$engine`, `$t0`, …). Give it another name (`import jQuery from "jquery"`). Names like `$store` are fine |
| WF106 | error | a value exported from `<script>`. Put what other files need in a `.ts` file (`.wf.ts` for `$state` and the like) or in `<script host>` |
| WF201 | performance note | a derived value runs in JS (with the reason) |
| WF202 | performance note | a `<script>` function runs in JS (with the reason) |
| WF203 | performance note | a `<script host>` function could run in WASM |
| WF204 | performance note | a type WASM cannot represent, so the value runs in JS |
| WF301 | warning | `{#each}` without a key |
| WF401–405 | error | conversion errors and unsupported syntax in the JS output |
| WF501 | error | Svelte elements (`<slot>`, `<svelte:head>`, `<svelte:window>`, …) |
| WF502 | error | Svelte directives (`on:`, `style:`, `transition:`, `use:`, `let:`, `bind:group`, …; `bind:this` on a component) |
| WF503 | error | Svelte runes and syntax (`export let`, `$:`, `$bindable`, `$derived.by`, `$inspect`, imports from `svelte`, …) |

WF501–503 keep code written from memory of Svelte (by people or AI) from compiling without errors into something that does not work (`on:click` would become an event nobody fires, `style:color` a plain attribute, `$bindable` undefined at run time). Each gives the Wingfold way in `help`. `{@html}`, `{@const}` and `{#key}` are syntax errors (WF001) with a fix attached.

**`wingfold check --json`** prints the diagnostics as one JSON object on stdout (for AI agents and tools: `file`, `line`, `column`, `endLine`, `endColumn`, `severity`, `code`, `message`, `help`, `source` (`wf` / `ts`)). Works together with `--types`. Exit code 1 when there are errors.

## Type checking (`wingfold check --types`)

Each `.wf` is turned into TypeScript for type checking (a shadow file) and checked with **the project's own tsc**; errors are mapped back to `.wf` lines and columns. TypeScript 7 (native) and 5.9 are both tested: they report the same mistakes at the same positions (the code of an error can differ). In a Kit app it first writes the generated files (`app/$api.ts`, `$env.ts`, `$env.server.ts`, `$i18n.ts`), so a new or cloned app is checked without a build; environment variables need no values for it, and a mistake in `app/wf.json` is reported as an error (`KIT`). With a Rust server, `$api.ts` and `$types.ts` come from `cargo build`.

```text
types-fixtures/Bad.wf:11:7: error[TS2322]: Type 'number' is not assignable to type 'string'.
    11 | <Card title={count} />
       |       ^
```

- The shadow file: `<script host>` and `<script>` as they are, then the template as one function. Template expressions become TypeScript statements in the template's scope (an `{#each}` item is a `for…of` variable, a snippet's parameters are function parameters)
- What is typed:
    - every template expression (unknown names, calls with the wrong types)
    - events: `e` in `onclick={(e) => …}` is a `PointerEvent`, in `onkeydown` a `KeyboardEvent` (as the DOM types of TypeScript 5.9 and later say)
    - component props: `<Card title={count} />` with the wrong type, a required prop left out, a prop that does not exist
    - `bind:value={x}`: whether it can be assigned (a `const` or an expression is an error)
    - `bind:this={el}`: whether the element's type (from `HTMLElementTagNameMap`; `SVGElementTagNameMap` for SVG) fits `el`
- Positions: copied expressions map character by character; the helper code around them maps to the element that produced it. tsc columns are in UTF-16 units, so lines with non-ASCII text still get the right position
- Where tsc comes from: `--tsc`, or `node_modules/.bin/tsc` searched upward from the root, or `tsc` on the PATH. TypeScript 7 has no API callable from JS, so tsc runs as a command and its output is read
- Shadow files go to `<root>/.wf/types/` at the same relative path, as `X.wf.ts`. `import X from "./X.wf"` finds them through TypeScript's normal resolution. `rootDirs` overlays them on the source directories, so relative imports of other `.ts` and `.wf.ts` files point to the originals
- A `tsconfig.json` in the project is extended (only the settings needed are overridden)
- The types of the runes and the like are in `packages/runtime/src/wf-env.d.ts` (`$state`, `$derived`, `$props`, `i32`, `Snippet`, `Component`). They are built into the `wingfold` command, and editors can load them as `@wingfold/runtime/env`

**Using components from `.ts` (`--emit-dts`)**: writes `<Name>.d.wf.ts` (a default export typed with the props) next to each component. With `allowArbitraryExtensions`, TypeScript reads the type of `import Card from "./Card.wf"` from this file, so props get completion and type checking when components are used from `.ts`.

```ts
// Card.d.wf.ts (generated)
/// <reference types="@wingfold/runtime/env" />
declare const _default: Component<{ title: string; size?: i32; }>;
export default _default;
```

## Editor support (language server and VS Code extension)

The language server in `packages/lsp` gives editors these features for `.wf` files (it speaks LSP, so editors other than VS Code can use it too).

- **Diagnostics**: Wingfold's own warnings (WF…) and TypeScript errors at their place in the `.wf`, following unsaved edits
- **Hover**: types of template expressions and of script variables and functions (`e` in `onclick={(e) => …}` has a DOM type such as `PointerEvent`)
- **Completion**: inside template expressions too, while typing (`toUpperCase` and so on right after `{title.`)
- **Go to definition**: another `.wf` (from `<Card>` to Card.wf) or a `.ts` file (from `data.title` to the field of the interface in `+page.ts`)
- **Find references**: across every `.wf` and `.ts` in the workspace (files that are not open included)
- **Rename**: variables, functions, props, interface fields and more, across `.wf` and `.ts`
  - Renaming a prop also renames the attribute where the component is used (`name` in `<Greeting name=…>`). A destructuring shorthand keeps the local name and becomes `{ who: name }` (as TypeScript does)
  - Renaming is not offered on markup text (`prepareRename` returns nothing)
- **CSS** (inside `<style>`): completion of properties and values, hover, checks such as unknown properties. Typing `.` in a selector offers the class names the template uses (the static part of `class="…"` and `class:name`)
- **Class name completion** (inside `class="…"` in the markup): offers the classes defined in `<style>`
- **From attributes where a component is used**: on `name` of `<Greeting name={…}>`, hover (the prop's type), go to definition (the prop's type in the component), find references and rename work. Renaming gives the same result as renaming from inside the component
- **`<style>` classes and where they are used**: find references on a selector's class leads to `class="…"` and `class:name` in the markup; go to definition on a markup class leads to its selector. Classes can be renamed too (CSS is per component, so it stays inside the file). A shorthand such as `class:loud` that doubles as a variable name becomes `class:strong={loud}` so it keeps reading the same variable
- **Formatting**: the markup is re-indented with `wingfold fmt` (below), `<script>` with TypeScript's formatter, `<style>` with the CSS language service's formatter. `<script>` and `<style>` keep the indentation they were written with (when the editor asks for tabs, one level is one tab). The markup is left alone when there is a syntax error
- **Renaming and moving files**: renaming a `.wf` or moving it to another folder (whole folders too) rewrites the `import`s that load it (in `.wf` `<script>`s and in `.ts`). The moved component's own relative imports are fixed for the new location. Quotes, an omitted `.ts` and an omitted `/index` stay as they were. Renaming a `.ts` fixes only the `.wf` files that load it (VS Code's TypeScript fixes `.ts` files, so nothing is rewritten twice). The edits are returned before the rename through LSP's `workspace/willRenameFiles`

### Formatting markup (`wingfold fmt`)

```sh
wingfold fmt src             # formats the .wf files under src in place
wingfold fmt --check src     # lists files that need formatting (exit code 1 if any; for CI)
wingfold fmt --indent 4 src  # indents with 4 spaces (default 2); --tabs for tabs
wingfold fmt --stdin < A.wf  # formats stdin to stdout (for editors)
```

The depth of each line comes from the syntax tree, and **only the indentation at the start of lines** changes (lines are never joined or split), so formatting never changes the meaning.

- Children of elements and the bodies of `{#if}`, `{#each}`, `{#await}` and `{#snippet}` go one level deeper. `{:else}`, `{:then}`, `{/if}` and the like align with the line that opened the block
- Attributes written one per line go one level deeper; a line holding only `>` or `/>` aligns with the tag
- A multi-line expression (`onclick={() => { … }}`) moves as a whole by as much as its first line moved (its inner relative indentation stays)
- Left alone: `<script>` and `<style>` (the editor formats them as TypeScript and CSS), `<pre>` and `<textarea>` (whitespace is content), quoted attribute values spanning lines
- Trailing whitespace is removed, runs of blank lines become one, and the file ends with one newline

How it works:

- It uses the same shadow files as type checking. On every edit, `wingfold shadow --json --stdin` returns the shadow file, the position map and Wingfold's warnings together (positions in UTF-16 units, as editors and TypeScript use)
- TypeScript's language service runs with the shadow files shown in memory as `X.wf.ts`. `import X from "./X.wf"` finds them through TypeScript's normal resolution, so components and plain `.ts` files form one project. A `.wf` that is not open gets its shadow from disk when imported
- Positions in the editor are mapped into the shadow file for each query, and the answers are mapped back to the `.wf`. The position right at the end of an expression is mapped too, for completion in templates
- The language service uses the TypeScript 5.9 API (TypeScript 7 has no API callable from JS yet). `wingfold check --types` works with both 7 and 5.9
- For find references and rename, shadows of every `.wf` under the root (except `node_modules`, `dist`, `target` and folders starting with `.`) are made from disk and joined with the `.ts` files into one project
- Attributes where a component is used are not copied into the shadow file; they appear as the key `"name"` of the props object, mapped to the attribute's position. Queries on the attribute are sent to that key
- Rename rewrites **only the places in the `.wf` whose text at that position equals the old name**. Code Wingfold generates (the props object where a component is used, the props type written a second time for the export) is never rewritten by position alone. Attributes where a component is used are rewritten because the generated `"name"` maps to the attribute, whose text is `name`
- A props type appears twice in the shadow file (for the variable and for the export), which TypeScript sees as different types. Places mapped from the same source position are treated as "twins": the search is run again from them and the results merged (duplicates at the same position removed)
- CSS uses vscode-css-languageservice. Everything outside `<style>` is blanked out, so positions are `.wf` positions as they are

The VS Code extension:

- **Installing**: search for "Wingfold" in the Extensions view (⇧⌘X on macOS, Ctrl+Shift+X on Windows and Linux) and install it, or run `code --install-extension wingfold.wingfold-vscode`
- The only other thing it needs is the `wingfold` command (set `wingfold.path` if it is not on the PATH). The language server is inside the extension and runs on the Node.js built into VS Code (no Node.js to install)

What it does:

- registers `.wf` as a language and highlights it (markup as HTML, `<script>` and the inside of `{…}` and `{#if …}` as TypeScript, `<style>` as CSS, `{#if}`, `{:else}`, `{/each}` and the like as keywords, tags starting with a capital letter as components)
- starts the language server, by default with **the Node.js built into VS Code** (settings: `wingfold.path`, `wingfold.nodePath`, `wingfold.serverPath`)
- Developing: inside the repository it uses `packages/lsp/dist/server.js` built with `cd packages/lsp && npm run build` (when the extension has no `dist` yet). Packing the `.vsix` (`cd packages/vscode && npm run package`; esbuild bundles the extension and the language server into one file each) and publishing to the Marketplace are in `CONTRIBUTING.md` under "Releasing"

Other editors (Neovim, Helix and others): `npm install -g @wingfold/lsp` installs the `wingfold-lsp` command (it needs Node.js 20 or later and the `wingfold` command). It is the same server as the one inside the VS Code extension and speaks LSP over stdin and stdout. Setup examples are in [the README of @wingfold/lsp](https://github.com/me-you/wingfold/tree/main/packages/lsp)

## Vite (`@wingfold/vite`)

A Vite plugin (Vite 8) that compiles `.wf` components and `.wf.ts` modules as they are imported, in the dev server and in `vite build`. It is a way in besides `wingfold build` and Kit, with the same output (the engine is chosen per component, as with `--auto`).

```js
// vite.config.js
import { defineConfig } from "vite";
import wingfold from "@wingfold/vite";

export default defineConfig({ plugins: [wingfold()] });
```

- **Hot updates**: an edited component is mounted again in place with its new code. The values of its `$state`s stay as long as their names and order do; the rest of the page is untouched. A change to a `.wf.ts` module reloads the page
- **Errors** show in Vite's overlay and terminal with the `WF…` code and the place in the `.wf` file. **Source maps** point into `.wf` files: scripts exactly, template expressions by expression
- **CSS**: a component's scoped CSS is a CSS module of Vite's own (`Card.wf?wingfold&lang.css`), so it is swapped in place in dev and goes to the page's CSS file in a build
- **WebAssembly**: inside the JavaScript in dev, a `.wasm` file with a hashed name in a build. Workers of `$derived.heavy` are files too
- **One runtime**: `@wingfold/runtime` and its entry points are left out of Vite's dependency pre-bundling and deduplicated, so compiled code and the app's own imports share one copy
- **Other plugins**: the plugin runs first (`enforce: "pre"`). Plugins after it receive JavaScript in which a component is `export default function Name($$props)`, with each prop a function in `$$props` (`$$props.title()`); wrapping that function keeps hot updates working
- `wingfold({ devtools: true })` shows the debug panel in dev

The compiler is [`@wingfold/compiler`](https://github.com/me-you/wingfold/tree/main/packages/compiler): the compiler as a WebAssembly module (3.9 MB, 1.1 MB compressed), so there is nothing to install per platform.
With `keepImports: true`, the compiler leaves paths such as `./Card.wf` and `./store.wf.ts` for the bundler to resolve, including when `server: true`. The Vite plugin sets `keepImports` for you.

## Testing (`wingfold test`)

Tests are written with Node's own `node:test`. A test file imports components as they are, and `render` mounts one in a page (jsdom: `npm i -D jsdom`):

```ts
// tests/counter.test.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { render } from "@wingfold/runtime/testing";
import Counter from "../src/Counter.wf";

test("a click adds one", async () => {
  const c = await render(Counter, { start: 1 });
  await c.click("button");            // type, fire, find, findAll, text, html, tick, destroy
  assert.equal(c.text, "Clicks: 2");
});
```

- Components, `.wf.ts` modules and TypeScript need no build step before. Style files are empty and assets (`logo.svg`) are their address, and an import may leave its extension out. Aliases and plugins of a Vite configuration do not apply: test such a project with Vitest and `@wingfold/vite`, where `render` works the same. Set `test: { environment: "jsdom" }` in the Vitest configuration: without it, components are compiled for the server and `render` fails
- To answer a component's `fetch`, set `globalThis.fetch` in the test: it is put back after the file
- A Kit app's requests, pages and actions are tested with `testApp()` (see "Tests" in the Kit chapter), whose `app.render` mounts the components of its build

```sh
wingfold test                       # every *.test.ts / .mts / .js / .mjs of the project
wingfold test tests/users.test.ts   # files or folders
wingfold test --frontend            # only the tests that render components
wingfold test --backend             # only the others: requests, pages, load, actions, commands
wingfold test --watch               # again after each change (only the test files, when nothing else changed)
wingfold test --name "sign in"      # tests by name, or --name "/^sign/i"
```

It compiles the components (a Kit app: builds it) once and runs the files in a few processes, one file after another, instead of a process for each file. A file still starts from nothing:

| Put back after each file | How |
|---|---|
| The project's and the app's modules (a store, a variable, a database connection) | Each file gets its own copies |
| `document`, `window`, `localStorage` | A new page for each file that renders |
| `before`, `beforeEach` and so on at the top of a file | Only for that file's tests |
| `process.env`, the current folder, mocks of `node:test` | As they were before the file |

What you put on `globalThis` yourself and the state inside npm packages stay. Give a file that needs it a process of its own with a comment at its top: `// @wingfold-test isolate`.

- `--frontend` runs the tests that call `render(…)`, `--backend` all others, also when a file has both: together they run every test once, as two jobs of a CI for example. A test that renders through a helper function counts as backend, as `render(…)` is not in the test itself: say it for the whole file with `// @wingfold-test frontend` (or `backend`) at its top
- `--isolate`: a process for every file. `--workers <n>`: how many run at the same time (by default from the number of files and cores; one when `TEST_DATABASE_URL` is set, as the tests share that database: see below). `--app <dir>`: the app's folder (`app`). `--reporter <name>`: a reporter of `node:test` (`spec`, `dot`, `tap`, `junit`) or a package
- Exit code: 0 all passed, 1 a test failed, 2 nothing could run (a build error, no test files, no test with that `--name`)
- Needs Node.js 22.18 or later. With Bun, use `bun test`
- In GitHub Actions, a failed test is shown at its line of the pull request. `wingfold create my-app --ci github` writes a workflow that checks and tests the app, with the database of `--db`; for another CI, `npm ci` and `npm test` are enough

**With a Rust server**, `wingfold test` runs the test files and then `cargo test` (`--frontend`: only the tests that render, `--backend`: `cargo test` and the other test files; files given by name: only those). A new app has `tests/counter.test.ts` for a component (`npm install` once) and `src/tests.rs`. In the test files, `testApp()` starts the server's own program for each file, so that a component's `fetch("/api/…")`, `app.get` and `app.page` reach the Rust code; `load`, actions and commands are tested in Rust.

**Database servers in parallel**: `WF_TEST_WORKER` is a number from 1 to `--workers` that no other process has at the same time. Give each number a database, and say how many with `--workers`:

```ts
// tests/database.ts: DATABASE_URL of this process, for before() in the tests
import postgres from "postgres";

export async function testDatabase(): Promise<string> {
  const url = new URL(process.env.TEST_DATABASE_URL!);
  url.pathname += `_${process.env.WF_TEST_WORKER ?? 1}`;
  const admin = postgres(process.env.TEST_DATABASE_URL!);
  await admin.unsafe(`CREATE DATABASE "${url.pathname.slice(1)}"`).catch((e) => {
    if (e.code !== "42P04") throw e; // (it is there)
  });
  await admin.end();
  return url.href;
}
```

## Kit (server rendering, router, APIs)

`wingfold kit build app --out dist` builds both the server and the client from the routes folder, with the same file layout as SvelteKit:

```text
app/routes/+page.wf              → the page /
app/routes/+page.ts              → the page's data: export function load(ctx); the page receives it as data
app/routes/users/[id]/+page.wf   → /users/:id (the page receives params)
app/routes/api/hello/+server.ts  → an API: export function GET / POST / … (ctx)
app/routes/+layout.wf            → the frame of every page below (the page goes where {@render children()} is)
app/routes/+layout.ts            → the frame's data: export function load(ctx); the frame receives it as data
app/routes/+error.wf             → the error page (below); the top one is also used for URLs no route matches
app/routes/(group)/…             → folders in ( ) are not part of the URL
```

`export function title({ data, params })` in `+page.ts` or `+layout.ts` becomes the page's `<title>` (the page's wins; otherwise the innermost layout's, then outward; otherwise the `--title` value).

`export function links({ data, params })` sets `<link>` elements: return something like `[{ rel: "canonical", href: "…" }, { rel: "icon", href: "/favicon.svg" }]` (attributes as they are). They are listed from the outermost layout inward, duplicates merged, and replaced when moving between pages.

Likewise, `export function meta({ data, params })` sets `<meta>`. Returning `{ description: "…", "og:title": "…" }` gives `<meta name="description" content="…">` and `<meta property="og:title" content="…">` (Open Graph keys such as `og:` use `property`, others `name`). They are merged from the outermost layout inward; for the same key, the inner one (and the page) wins. Replaced when moving between pages.

An API can return values as they are, as in Elysia: a string is text, an object is JSON, a `Response` is sent as it is, and returning nothing gives 204.

```ts
export function GET(ctx: Ctx) {
  return { hello: ctx.query.get("name") ?? "world" };
}
```

`ctx` has `method`, `path`, `params`, `query` (parsed on first use), `header(name)`, `text()`, `json()`, `form()`, `request` (the platform's Request), `cookies` and `setHeaders()`.

### Cookies and response headers

Available from `load`, APIs and form actions alike:

```ts
export function load(ctx: Ctx) {
  ctx.setHeaders({ "cache-control": "no-store" });
  return { name: ctx.cookies.get("name") ?? "" };
}
// inside an action
ctx.cookies.set("name", name, { maxAge: 60 * 60 * 24 * 30 });
ctx.cookies.delete("name");
```

- `cookies.get(name)`, `getAll()`: parse the request's `cookie` header on first use (values are URL-decoded)
- `cookies.set(name, value, opts)`: defaults to `Path=/`, `HttpOnly`, `SameSite=Lax`, with `Secure` everywhere except localhost (so it works over http in development). `maxAge`, `expires`, `domain`, `path`, `httpOnly`, `secure` and `sameSite` can be set. A value set is visible to `get` in later `load`s of the same request
- `setHeaders({...})`: adds headers to the response. Use `cookies` for `set-cookie` (passing it to `setHeaders` is an error)
- The headers and cookies are added whatever the response turns out to be (a page, JSON, a redirect, an error page, a `Response` from an API). Each `Set-Cookie` is sent as its own header (an array on Node, `Headers.append` on Bun and Workers)
- Unused, they cost nothing: no cookie parsing and no headers added

### Form submissions (actions)

`actions` in `+page.ts` receive `<form method="post">` submissions to that page (the same shape as SvelteKit):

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

- A form without a name goes to `default`; `action="?/clear"` or `formaction="?/clear"` to `clear`. Unknown names get 404
- The value an action returns reaches the page as `form`. Then the page's and layouts' `load`s run again and the page is rendered again (200 on success, or the status of `fail(status, data)`)
- `redirect()` answers with 303 (so the browser follows with GET after a POST). `error()` shows the error page
- `ctx.form()` reads both urlencoded and multipart bodies
- Pages with actions accept GET, HEAD and POST; pages without accept GET and HEAD only. Anything else gets 405 (with an `allow` header)
- **Works without JavaScript** (plain form submission). With the client router, POSTs to pages with actions are intercepted and sent with fetch; `form` and the new data are applied without a reload. On success the form is cleared; on failure (`fail`) the input stays. Redirects move inside the app. Layouts stay
- Add `data-wf-reload` to forms that should not be intercepted. When an action throws `error()`, the error page appears in place (see "Error pages on the client" below). Only when the request itself fails is the form submitted again the plain way

### File uploads

Forms with files are read the same way, with `ctx.form()` in an action (or in an API in `+server.ts`).

```html
<!-- +page.wf -->
<form method="post" enctype="multipart/form-data">
  <input type="file" name="avatar" accept="image/*" />
  <input name="note" />
  <button>Send</button>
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
    await saveAvatar(file.name, bytes); // to disk, or object storage (S3, R2, …)
    return { uploaded: file.name, size: file.size };
  },
};
```

```ts
// +middleware.ts (under this folder only: bodies over 5 MB get 413)
import { bodyLimit } from "@wingfold/kit";

export const handle = bodyLimit({ max: 5 * 1024 * 1024 });
```

- The `<form>` needs `enctype="multipart/form-data"` (without it, browsers send only the file name as a string)
- `f.get(name)` is a `File`: `name`, `type`, `size`, `arrayBuffer()`, `stream()`. Submitting without choosing a file gives a `File` whose `size` is 0. `<input type="file" multiple>` gives an array with `f.getAll(name)`
- It works without JavaScript. When the client router intercepts the form, it looks at `enctype` (or the button's `formenctype`) and sends the files too
- `ctx.form()` reads the whole body into memory. Limit the size with `bodyLimit` (for everything in `app/hooks.ts`, per folder in `+middleware.ts`). For large files such as videos, issue a signed URL from your storage and let the browser upload there directly
- Platforms such as Cloudflare Workers have a limit on the request size (depending on the plan)
- Submissions from other sites are refused with 403, as for any form
- With the Rust server: `ctx.multipart().await?` ("File uploads" in "The Rust server")

### Request hooks (`app/hooks.ts`)

`handle` exported from `app/hooks.ts` wraps every request for pages, data and APIs (not static files).

```ts
import { type Ctx, type Result, error } from "@wingfold/kit";

export async function handle(ctx: Ctx, next: () => Promise<Result>): Promise<Result> {
  ctx.locals.user = await session(ctx.cookies.get("sid"));   // ctx.locals.user in load, actions and APIs
  if (ctx.path.startsWith("/admin") && !ctx.locals.user) error(403, "Login required");
  const r = await next();
  r.headers = { ...r.headers, "x-request-id": crypto.randomUUID() };
  return r;
}
```

- `redirect()` and `error()` answer as they do inside `load` (the error page appears inside the layout)
- An app without `hooks.ts` gets nothing extra (no slowdown)
- Works on all four runtimes. On Node, 103 Early Hints for a page GET are sent only while `load` has not finished yet; hooks do not change this (without such a wait, none is sent)

### Middleware (`+middleware.ts` per folder)

`handle` in a `+middleware.ts` in a routes folder wraps page, data, action and API requests under that folder. It is written like `hooks.ts`.

```ts
// app/routes/api/+middleware.ts: CORS for the APIs under /api
import { type Handle, error, sequence } from "@wingfold/kit";

const cors: Handle = async (ctx, next) => {
  if (ctx.method === "OPTIONS") return new Response(null, { status: 204, headers: { "access-control-allow-origin": "*" } });
  const r = await next();
  r.headers = { ...r.headers, "access-control-allow-origin": "*" };
  return r;
};
const auth: Handle = (ctx, next) => (ctx.locals.user ? next() : error(401, "Login required"));

export const handle = sequence(cors, auth);
```

- Order: `app/hooks.ts` → `routes/+middleware.ts` → `routes/api/+middleware.ts` → … → the route. The outer ones see the request first and the result last
- `handle` can return a `Response` besides a `Result` (answering right there: preflights, rate limits and so on). `redirect()` and `error()` work too
- `sequence(a, b, c)` stacks handles (in `hooks.ts` too)
- Requests for methods a route does not define (`OPTIONS` and the like) pass through the middleware before getting 405. The same on Bun
- Prerendered pages are served from files, so middleware does not run per request (it runs once at build time). Paths that are not found (404) go through `hooks.ts` only
- `+middleware.ts` runs only on the server and is never sent to the client

### Validating input (`v` and Standard Schema)

`v` from `@wingfold/kit` describes the shape of input (no dependencies). Schemas from any library that follows [Standard Schema](https://standardschema.dev) — zod, valibot, ArkType and others — work as they are (`v` is a Standard Schema too).

```ts
import { type Infer, v } from "@wingfold/kit";

export const NewTodo = v.object({
  title: v.string({ min: 1, max: 50 }),           // surrounding whitespace is trimmed
  priority: v.enum(["low", "normal", "high"]).default("normal"),
  due: v.string({ pattern: /\d{4}-\d{2}-\d{2}/ }).optional(),
  tags: v.array(v.string(), { max: 3 }).optional(),
});
export type NewTodo = Infer<typeof NewTodo>;      // the output type; InferInput is the sender's type
```

- `v.string({ min, max, email, url, pattern })`, `v.number({ min, max, int })`, `v.int()`, `v.boolean()`, `v.enum([...])`, `v.literal(x)`, `v.array(item, { min, max })`, `v.object(shape, { strict })`, `v.file({ maxBytes, types })`, `v.custom(test)`. `.optional()`, `.nullable()`, `.default(x)`, `.refine(ok, message)`
- Form, query and path values are strings, so `v` reads `"42"` as a number, `"on"` (a checkbox) as a boolean, and repeated fields as an array (`a.b` and `items.0.q` nest). With zod, use `z.coerce`
- Problems come back as `{ path: "items.0.title", message: "Required" }`

### Middleware and validation per endpoint (`endpoint()`, `action()`)

```ts
// app/routes/api/todos/+server.ts
import { endpoint, rateLimit, v } from "@wingfold/kit";
import { auth } from "../../../lib/auth.server.ts";

export const GET = endpoint({ query: v.object({ done: v.boolean().optional(), limit: v.int({ max: 100 }).default(20) }) }, (ctx, { query }) =>
  todos.filter((t) => query.done === undefined || t.done === query.done).slice(0, query.limit),
);

export const POST = endpoint({ use: [auth, rateLimit({ max: 5 })], body: NewTodo }, (ctx, { body }) =>
  save({ ...body, owner: ctx.locals.user.name }),    // ctx.locals.user is typed
);
```

- `use`: middleware for that method only (outermost first). `params`, `query`, `body`: validated before the handler gets them. Invalid input gets 400 `{ error: "invalid", where: "body", issues: [...] }`
- `body` may be JSON or a form (urlencoded or multipart)
- `derive((ctx) => ({ user }))`: middleware that adds values to `ctx.locals`. In `use`, the handler's `ctx.locals.user` is typed. `error(401)` stops the request. It is also a `Handle`, so it works in `hooks.ts` and `+middleware.ts`
- Declare the types of values that `hooks.ts` and `+middleware.ts` add with `declare global { namespace WF { interface Locals { user?: User } } }`
- Form actions: `action({ use, form: Schema }, (ctx, data) => …)`. Invalid input gives the page's `form` `{ invalid: true, issues, errors: { name: "…" }, values }` (400). `errors` holds the first message per field; `values` holds what was sent (to fill the form again)

### The typed client (`app/$api.ts`)

`wingfold kit build` (and `wingfold kit dev`) writes `app/$api.ts` from `routes/**/+server.ts`, so pages can call endpoints with typed calls. `wingfold check --types` writes it too.

```ts
import { api, ApiError } from "../../$api.ts";

const todos = await api("/api/todos").GET({ query: { limit: 10 } });   // type: what GET returns (Dates become strings)
await api("/api/todos").POST({ body: { title: "Milk" } });             // body type: the input of NewTodo (priority can be left out)
await api("/api/todos/:id").PATCH({ params: { id: 3 }, body: { done: true } });
```

- Paths have the shape the server matches (`[id]` is `:id`). Unknown paths and methods, missing `params` or `body`, and values of the wrong type are type errors
- For an `endpoint()` handler, the arguments are the input types of the `params`, `query` and `body` schemas, and the result is the handler's value as JSON. For a plain `export function GET(ctx)`, only the result is typed
- Anything other than 2xx throws an `ApiError` (`status`, and `body` with the JSON content if any). `body` can also be a `FormData`
- For the browser (`fetch` with relative URLs). Server `load`s call the functions directly
- The types use `import type` only, so server code never reaches the client. The file is rewritten only when its content changes (so `wingfold kit dev` does not loop)

### Generating OpenAPI

An OpenAPI 3.1 document of the endpoints is made from the schemas given to `endpoint()`. Turn it on in `app/wf.json`:

```json
{ "openapi": { "title": "Wingfold demo API", "version": "1.0.0", "docs": "/api-docs" } }
```

- Served at `/openapi.json` (change it with `path`). Built once on the first request and kept
- `docs`: serves the Swagger UI (loaded from jsDelivr) at that path. Without it, `/api-docs` exists only under `wingfold kit dev`, not in production builds (`false` turns it off in development too)
- `"openapi": true` alone works (the title is the app's name, the version 1.0.0). `description` and `servers` can be given too
- A path that is already a route stops the build

What goes into the document:

| | |
|---|---|
| Paths | the routes of `+server.ts` (`[id]` becomes `{id}`) and their methods; pages are not included |
| `params`, `query` | parameters with their types, ranges, defaults and whether they are required. Functions without `endpoint()` get their path parameters as strings |
| `body` | JSON and form bodies (multipart when there are files) |
| `response` | the schema of what is returned (for the document only; not validated) |
| `doc` | `summary`, `description`, `tags`, `deprecated`, other responses (`{ 404: "Not found" }`) |
| 400 | the shape of validation errors, when there are input schemas |

```ts
export const GET = endpoint(
  { params: v.object({ id: v.int({ min: 1 }) }), response: TodoOut, doc: { summary: "One todo", tags: ["todos"], responses: { 404: "Not found" } } },
  (_ctx, { params }) => todos.find((t) => t.id === params.id) ?? error(404, "Not found"),
);
```

- Schemas become JSON Schema through Standard JSON Schema (`~standard.jsonSchema`). `v` supports it (`S["~standard"].jsonSchema.input({ target: "draft-2020-12" })`, draft-07 too). zod 4 and ArkType work as they are; pass valibot through `toStandardJsonSchema()`. Unsupported schemas become "anything"
- The third argument of `v.custom(test, message, schema)` gives its JSON Schema (`{ type: "string", format: "date-time" }` and the like)
- With a CSP from `securityHeaders({ csp })`, allow jsDelivr for the Swagger UI page

### WebSocket (`+socket.ts`)

A `+socket.ts` in a routes folder accepts WebSockets at that path. It works the same on Node, Bun, Deno and Workers.

```ts
// routes/chat/[room]/+socket.ts
import { publish, socket, v } from "@wingfold/kit";

export default socket(
  {
    use: [auth],                                       // middleware before connecting (locals typed too)
    params: v.object({ room: v.string({ max: 20 }) }),
    query: v.object({ name: v.string().default("guest") }),
    input: v.object({ text: v.string({ min: 1, max: 200 }) }),   // what the client sends: validated
    output: v.object({ kind: v.enum(["joined", "said", "left"]), name: v.string(), text: v.string().optional() }), // what is sent: types only
  },
  {
    open(ws) { ws.subscribe(ws.params.room); },
    message(ws, m) { publish(ws.params.room, { kind: "said", name: ws.query.name, text: m.text }); },
    close(ws, code, reason) { … },
  },
);
```

From the browser, use the typed client (`socket` in `app/$api.ts`):

```ts
import { socket } from "../../$api.ts";

const chat = socket("/chat/:room").connect({ params: { room: "lobby" }, query: { name: "ada" } });
chat.on((e) => console.log(e.kind, e.name, e.text));   // type of e: output
chat.send({ text: "Hello" });                          // argument type: input (sent once open if called before)
await chat.opened;
chat.close();
```

- **Before the connection is accepted**, it is checked in the same order as HTTP requests: `Origin` (so other sites' pages cannot open it with the user's cookies; follows the `"csrf"` setting) → `params` and `query` → `hooks.ts` → `+middleware.ts` → `use`. If any of them answers (401 and the like), the connection is refused with that answer
- Messages are JSON both ways (`Uint8Array` stays binary). Input that does not match `input` never reaches the handler; the sender gets `{ error: "invalid", issues }`
- `ws`: `send`, `close`, `subscribe`, `unsubscribe`, `publish` (to others), `params`, `query`, `ctx` (cookies, `locals`, `ip`). `publish(topic, value)` works from anywhere (endpoints and actions too)
- Exceptions in handlers are logged on the server and the connection is closed with 1011
- Node has no WebSocket server, so Kit implements the protocol (RFC 6455: handshake, frames, fragmentation, ping/pong, closing; no compression extension; up to 16 MB per message)
- Topics live in the server process's memory. With several processes, something that spans processes (Redis and the like) is needed
- **Workers limitation**: a connection can be written to only from inside the request that opened it. `send` to your own connection works, but `publish` to other connections does not arrive (Durable Objects would be needed)
- A `+page.wf` or `+server.ts` may sit in the same folder (only requests asking for a WebSocket go to `+socket.ts`). Sockets are not in the OpenAPI document

### Sessions and authentication (`session()`)

Keeps the signed-in user's data in a cookie. It uses only Web Crypto, so it works the same on all four runtimes.

```ts
// lib/session.server.ts
import { type Session, session, v } from "@wingfold/kit";

export interface User { id: number; name: string }
declare global { namespace WF { interface Locals { session?: Session<User>; user?: User } } }

export const login = session<User>({
  secret: env.SESSION_SECRET,          // from $env.server.ts; at least 32 characters. An array encrypts with the first and opens with any (key rotation)
  maxAge: 60 * 60 * 24,                // seconds (default 7 days)
  schema: v.object({ id: v.int(), name: v.string() }),   // checked when read (no session if it does not match)
});
```

```ts
// hooks.ts or +middleware.ts: puts ctx.locals.session in place
export const handle = login;

// logging in and out (actions)
ctx.locals.session!.set({ id: 1, name: "ada" });   // writes the cookie
ctx.locals.session!.destroy();                     // removes the cookie
ctx.locals.session?.data                           // the signed-in user, or null

// signed-in users only: ctx.locals.user (typed); 401 otherwise
export const GET = endpoint({ use: [login.required()] }, (ctx) => ctx.locals.user.name);
// for pages, send others to the login page
export const handle = login.required({ redirect: "/login" });
```

- The cookie holds the data itself, **encrypted with AES-256-GCM** (the key is derived from the secret with HKDF). Browsers cannot read it, and a tampered cookie does not open (no session). The expiry is inside the cookie too, so reusing an old cookie still expires
- Defaults: `HttpOnly`, `SameSite=Lax`, `Path=/` (`Secure` except on localhost). `rolling: true` extends the expiry on every request
- A cookie holds about 4 KB (more throws). Store only an id or similar
- A short secret (under 32 characters) throws when `session()` is created (when passed as a function, when first read)
- Reading the cookie means the page for that request is not cached (see "Page caching"). Form submissions are protected by the CSRF check (on by default)
- Passwords: `hashPassword(password)` (PBKDF2-SHA-256, 600,000 iterations, a random salt; a `pbkdf2$iterations$salt$hash` string) and `verifyPassword(password, stored)` (constant-time comparison). The Workers free plan allows little CPU time per request, so lower the iterations or use a paid plan

The sample has `/account` (log in and out; name ada, password lovelace) and `/api/me` (signed-in users only).

### Typed environment variables (`"env"` in `app/wf.json`)

Listing the environment variables an app uses in `app/wf.json` makes the build write two typed modules.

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
import { env } from "../$env.server.ts";   // server code only: env.SESSION_SECRET (string), env.TODO_LIMIT (number)
import { env } from "../$env.ts";          // anywhere: env.PUBLIC_SITE_NAME (the value at build time)
```

| | `app/$env.server.ts` | `app/$env.ts` |
|---|---|---|
| Contents | variables that are not `public` | variables with `"public": true` |
| When values are read | when the server starts (`process.env` and the like on Node, Bun and Deno; the Worker's vars and secrets on Workers) | at build time (the build's environment → `app/.env` → `default`) |
| Wrong or missing | stops the server, listing every problem (`SESSION_SECRET: the length must be at least 32`, …) | stops the build |
| In the browser | cannot be imported (below) | usable |

- Types: `string` (default), `int`, `number`, `boolean` (true/1/yes/on and false/0/no/off), `url`, `enum` (`values`). `min` and `max` are the length for strings and the value for numbers. `optional` (`undefined` when absent), `default` (also checked at build time)
- An empty value counts as absent
- `wingfold kit dev` passes `app/.env` to the server (what is already in the environment wins; restart `wingfold kit dev` after changing `.env`). In production, use the environment's variables
- Never give secrets a `default` (the default `SESSION_SECRET` of the sample is for the demo only)

**Server-only files cannot be imported from the browser side**: when code that runs in the browser (`.wf` components, browser `.ts`) imports `*.server.ts` (including `$env.server.ts`), `hooks.ts`, `+page.ts` or other server files of the routes, the build stops (so secrets and database code never reach the browser). `import type` and type-only `import { type User }` are erased, so they are fine.

### i18n (`"i18n"` in `app/wf.json`)

```json
{ "i18n": { "locales": ["en", "ja"], "default": "en" } }
```

Put `app/i18n/<language>.json` for each language:

```json
{
  "greeting": "Hello, {name}",
  "cart": {
    "items": { "=0": "Your cart is empty", "one": "{count} item in your cart", "other": "{count} items in your cart" },
    "add": "Add one"
  }
}
```

```html
<script lang="ts">
  import { href, locale, n, t } from "../../$i18n.ts"
  let count = $state(0)
</script>

<p>{t("cart.items", { count })}</p>                      <!-- follows the state -->
<p>{n(1234.5, { style: "currency", currency: "USD" })}</p>  <!-- $1,234.50 / ￥1,235 -->
<a href={href("/about", "ja")}>日本語</a>                 <!-- /ja/about -->
```

- **URLs**: `/ja/about` is `/about` in Japanese (every route also works under each language's prefix). The default language has no prefix (`/en/about` is 404 when `en` is the default). `ctx.locale` is the request's language. `<html lang>` follows it
- **Types**: the build writes `app/$i18n.ts`, which types keys and arguments (`t("greeting")` without `{ name }` is a type error, so is `t("nope")`). Plural messages need `count: number`
- Messages: `{name}` is replaced by a value (numbers are formatted for the language). Nested objects give keys like `cart.add`. Plurals use `zero`, `one`, `two`, `few`, `many`, `other` (`other` is required) and exact numbers such as `=0` (chosen with `Intl.PluralRules`)
- `n()`, `d()`: numbers and dates in the page's language (`Intl.NumberFormat`, `Intl.DateTimeFormat`)
- Server code (`load`, actions, endpoints) uses `t`, `n` and `d` from `translator(ctx.locale)` (everything except component rendering runs concurrently)
- The build compares each language with the default and reports missing keys, extra keys and differing `{…}` in the terminal. Missing messages use the default language's text
- **Only the page's language is sent to the browser** (inside the first page's HTML; not sent again when moving between pages). Links to another language are not taken by the router; they load normally
- Prerendered pages are made in every language (`/about` and `/en/about` both become files)

The sample app in the repository (`examples/kit-app`, where `ja` is the default) has `/i18n` and `/en/i18n`.

### Built-in middleware

Each is a `Handle`, so it works in `hooks.ts`, `+middleware.ts`, `sequence()` and `endpoint({ use })`.

```ts
export const handle = sequence(logger(), securityHeaders({ hsts: true }));
```

| | |
|---|---|
| `cors({ origin, methods, headers, expose, credentials, maxAge })` | answers preflights (`OPTIONS`) and adds `Access-Control-*`. `origin` is `"*"`, a list or a function |
| `rateLimit({ max, window, key })` | at most `max` requests per `window` milliseconds per client (`ctx.ip` by default). Beyond that, 429 with `Retry-After` and `RateLimit-*` headers. Counted in the process's memory (per process or Workers instance) |
| `csrf({ allow })` | the same check as "CSRF" below, only there (for `"csrf": false` with some routes protected) |
| `securityHeaders({ hsts, frame, csp, referrer, permissions })` | `X-Content-Type-Options`, `Referrer-Policy`, `X-Frame-Options`, `Cross-Origin-Opener-Policy`, `Permissions-Policy` (and HSTS and CSP when given). Headers set by handlers are not overwritten |
| `logger(log)` | one line per request: `GET /users/1 200 3.2ms` |
| `bodyLimit({ max, chunked })` | 413 when `Content-Length` exceeds `max` bytes. Bodies without a length (chunked) get 411 (`chunked: true` lets them through) |

- `ctx.ip`: the client's address (the connection's on Node, Bun and Deno; `cf-connecting-ip` on Workers). Behind a proxy it is the proxy's address, so use `rateLimit({ key: (ctx) => … })` with `X-Forwarded-For` or the like (only when the proxy sets it)
- `app/hooks.ts` and `*.server.ts` are server-only files (never sent to the client)

### CSRF (on by default)

Requests that other sites' pages can send without CORS (`POST`, `PUT`, `PATCH`, `DELETE` with a form body (urlencoded or multipart), `text/plain`, or no body) get 403 unless `Origin` is this server itself (the same as `Host`). `Sec-Fetch-Site: same-origin` passes. The check runs before `hooks.ts`, `+middleware.ts`, actions and endpoints, so refused requests never reach app code.

- Other bodies such as JSON need a preflight (CORS) from other sites, so they are not refused here (the `cors()` settings protect them)
- Submissions without `Origin` are refused too (current browsers always send it with forms). curl and server-to-server calls add `Origin`, or use the `"csrf"` setting

Change it in `app/wf.json`:

```json
{ "csrf": { "allow": ["https://partner.example"] } }
```

The `allow` origins can submit too. `"csrf": false` turns it off (`csrf()` can still be added as middleware to some routes). Settings of the wrong shape stop the build with what is needed.

### The development server (`wingfold kit dev`)

```sh
wingfold kit dev app --port 3000      # runs on Node (--runtime bun / deno too)
```

- Watches the app folder; on save it rebuilds (about 0.15 s for the sample), restarts the server, and **updates open pages in place (HMR)**
- When the build fails, the error appears in the terminal and over the page, and **the last good build keeps running** (fix and save: the error goes away and it switches over)
- Development builds are not minified, precompressed or hashed, and CSS is not inlined. Updates travel through an event stream (`EventSource`) from the CLI to `runtime/hmr.js`
- Development builds are written alternately to `.wf/dev-0` and `.wf/dev-1` in the project (so the npm packages the server imports are found in the project's `node_modules`)
- Stopping `wingfold` stops the app server it started: Ctrl+C, `kill` (SIGTERM), closing the terminal (SIGHUP), and on Linux even `kill -9` (the server is started with `PR_SET_PDEATHSIG`). The same with the Rust server

What changed decides how the page updates:

| Changed | On the page |
|---|---|
| a component (`.wf`) | only that component is swapped for the new code, everywhere it is placed. **Other components, their state and values being typed into forms stay** |
| a component's `$state` | the swapped component keeps its `$state` values (when the names and order are the same; otherwise only that component's state starts over). Components inside keep theirs too |
| CSS | only the stylesheets are reloaded |
| the server (`load`, endpoints, `hooks.ts`, `*.server.ts`) | only the page's data is fetched again and the view updated in place (components are not recreated) |
| anything else (browser `.ts`, adding or removing routes, `app/static`) | the page reloads (the terminal names the file that caused it) |

- Components compiled to WebAssembly start their state over when swapped
- Production builds get nothing extra (the runtime has only the hooks for swapping and the debug panel, about 260 bytes after brotli; they stay `null` and do nothing when unused)

#### The server timeline (`Server-Timing`)

The `wingfold kit dev` server records where each request's time went and also returns it in the standard `Server-Timing` header (shown under "Timing" in the browser's Network panel).

```
server-timing: hooks;dur=0.49, middleware-1;dur=0.41, load-layout-1;dur=0.01, load-page;dur=0.04, render;dur=0.2, total;dur=0.52
```

- The last 200 records stay in the server. The "Server" tab of the debug panel and of the extension reads them from `GET /__wf_dev/timeline?since=<id>` (once a second, only while the tab is open)
- Production builds record nothing (no header and no `/__wf_dev/timeline`; `app.dev` on TypeScript and `App::dev` on Rust decide it)

#### The debug panel

Pages opened with `wingfold kit dev` get a button with the Wingfold logo at the bottom right (Alt+Shift+D toggles it too). No browser extension is needed. The panel lives in a Shadow DOM, so it does not mix with the app's CSS. Production builds do not include it (`runtime/devtools.js` exists only in development builds).

- **Components**: the components on the page as a tree (`<+layout>` → `<+page>` → `<Counter>`, with which file each comes from). Pick one to see its props, `$state` and `$derived`
  - `$state` can be changed in place: enter a JSON value and press Enter (strings in `"…"`), and the page changes at once
  - Components running on static JS or WebAssembly keep their values in the engine: those `$state`s and `$derived`s are shown, can be changed the same way, and their changes appear in Updates
  - The tree shows the elements and text each component renders too (`<main>` → `<+page>` → `<h1>Users</h1>`). Elements that hold components start open; the others open with ▸. "DOM" off shows the components alone
  - Hovering a row outlines that component or element on the page. Press "Pick on page", then click anything: the element itself is picked, the tree opens down to it, and the detail shows its attributes, size and text above its component's props and state
  - The panel resizes by dragging its left edge, top edge or top-left corner (double-click: back to the default size); the size is kept. When it is wide, the tree and the detail sit side by side
  - `×N` next to a component is how many times its view updated
  - The label next to a component is the engine it runs on: `JS` (dependencies tracked at run time), `static JS` or `Wasm`. The detail says why, like `auto → Wasm (sorts an array)`
- **Updates**: every change of a `$state`: which component, which name, which value. With "Flash updates" on, updated components flash on the page (to find places that redraw too often)
- **Page**: what the server gave the current page (`params`, `data`, `layoutData`, `form`, `error`, `title`, `locale`), and a log of the pages shown (first load, link navigation, back / forward, form submission, reload after a server change) with the time each took
- **Server**: the requests the server received (pages, data, actions, APIs). Click a row for a bar chart of where the milliseconds went
  - Shown: `app/hooks.ts`, each `+middleware.ts`, each `load` (with its file), actions, endpoint handlers, rendering (HTML) or making data (JSON), page caching (`miss`, `hit`, `stale`), streamed values (when each was sent)
  - The same with the TypeScript and the Rust server (with Rust, the names are `app/hooks.rs`, `+middleware.rs`, `+page.rs`)

The same is available from the console: `__wf_devtools.instances()`, `__wf_devtools.at(element)` (the element's component), `__wf_devtools.select(id)`, `__wf_devtools.page()`, `__wf_devtools.updates()`, `__wf_devtools.visits()`. It works the same for apps with a Rust server (the browser side is shared).

#### The browser extension (Wingfold DevTools)

The same panel can appear inside the browser's developer tools (Chrome and Edge).

To install: search for "Wingfold DevTools" in the [Chrome Web Store](https://chromewebstore.google.com/) and choose "Add to Chrome". Edge installs it from the same store (allow extensions from other stores when Edge asks). Then open the developer tools on a page from `wingfold kit dev` or `wingfold build --dev`: a "Wingfold" tab appears.

Besides what the in-page panel does (the Components, Updates and Page tabs, changing `$state`, outlines, "Pick on page", "Flash updates"), it works with the Elements panel:

- Selecting an element in the Elements panel picks its component in the Wingfold panel too
- "Show in Elements" selects the component's element in the Elements panel
- A "Wingfold" pane in the Elements panel's sidebar shows the selected element's component

The extension injects nothing into the page; it reads `window.__wf_devtools` with `chrome.devtools.inspectedWindow.eval`.

Not there yet:

- A view per `{#each}` row
- Server records are lost when the server restarts (`wingfold kit dev` restarts it when files change)

### Tests (`@wingfold/kit/test`)

Calls the app **as the same build as production, inside the test process**. No server and no port, so it is fast and parallel runs never collide. Write the tests with `node:test` and run them with **`wingfold test`** (the `wingfold create` template comes with `npm test` = `wingfold test` and `tests/app.test.ts`). `node --test`, Vitest and Bun's test runner work too.

```ts
import { testApp } from "@wingfold/kit/test";

const app = await testApp();                       // wingfold kit build app --no-hash into .wf (once per process: test files can run in parallel)
await app.get("/api/hello?name=a");                // a Response
await app.post("/api/todos", { title: "x" });      // objects are sent as JSON
await app.form("/account?/login", { name: "ada", password: "pw" });  // an action; Set-Cookie is kept for the next requests
const page = await app.page("/");                  // { status, html (without hydration markers), title }
const mod = await app.module("app/routes/+page.ts");   // the built module: load, actions, GET, …
await mod.load(app.ctx({ path: "/users/1", params: { id: "1" }, cookies: { name: "a" } }));
await app.run("cleanup", { days: 1 });            // a command of app/commands: the arguments are checked as on the command line
const c = await app.render("app/lib/Counter.wf", { start: 1 });  // rendered inside jsdom
await c.click("button");                           // type, fire, find, findAll, text, html, tick, destroy
```

- How it works: `wingfold kit build` runs with `--no-hash` (to find components by their original paths), and the build's `fetch` entry (`packages/kit/src/fetch.ts`, shared with the Workers adapter) is called directly. The `/_wf/…` imports of browser modules are pointed at the build folder with Node's module hooks (`module.registerHooks`, or `module.register` on older Node)
- A rendered component's `fetch("/api/…")` reaches the `testApp()` that rendered it (sharing its cookies), so several apps or sessions can be used in one test. Send events with `click`, `type` and `fire`: a `fetch` started by an event sent to the element directly goes to the latest `testApp()`. The `.wasm` files of WebAssembly components are read from the build. The DOM is jsdom unless the test set one up (happy-dom and the like)
- With Bun, jsdom 31 needs Bun 1.5 or later: on Bun 1.4 `render()` fails with `undiciInterceptors.decompress is not a function` (Bun's own `undici` lacks it there). Update Bun, or use jsdom 30
- `testApp({ env })` puts environment variables into `process.env` before loading the app. `build: false` uses an existing build. `app`, `out` and `cwd` can be given too
- It is plain JS (`packages/kit/test/index.js`, with types in `index.d.ts`), because Node does not strip types from `.ts` inside `node_modules`

### Commands and schedules (`app/commands`)

Work that runs without the server: cleaning up a database, importing data, a nightly report. The same file can run by hand and on a schedule.

```ts
// app/commands/cleanup.ts
import { command, v } from "@wingfold/kit";
import { deleteOldSessions } from "../lib/sessions.server.ts";

export const description = "Delete old sessions";
export const schedule = "0 3 * * *";   // only for commands that run by themselves

export const run = command(
  { days: v.int({ min: 1 }).default(30), dryRun: v.boolean() },
  async ({ args, signal }) => {
    const n = await deleteOldSessions(args.days, { dryRun: args.dryRun, signal });
    console.log(`${n} sessions`);
  },
);
```

```sh
wingfold kit run app                              # the list
wingfold kit run app cleanup --days 7 --dry-run   # from the source, with app/.env
node dist/server/run.js cleanup --days 7          # from a build (also bun, or deno run -A)
```

- The name is the path: `app/commands/db/seed.ts` is `db:seed`. Files and folders use lowercase letters, digits and `-`; those that start with `_` are not commands (shared code)
- `run` gets `args`, `signal` (aborted on Ctrl+C and SIGTERM; the process ends 10 seconds later at the latest) and `scheduledAt` (the time it was due, or `undefined` when started by hand). There is no request, so no `ctx`, `hooks.ts` or `+middleware.ts`
- Without arguments, a plain `export async function run() { … }` does
- Arguments are written `--days 7` or `--days=7`, `dryRun` as `--dry-run`, arrays by repeating the argument. They are checked by the schema (`v`, or any Standard Schema of an object), and `cleanup --help` shows them
- Exit codes: 0 done, 1 failed (an exception), 2 wrong arguments or no such command, 130 and 143 stopped by Ctrl+C and SIGTERM. The process ends when `run` does, even with a database pool still open
- `app/commands` is server-only: nothing of it reaches the browser, and browser code that imports it stops the build. The web server does not load it either

**Schedules.** `schedule` is a cron expression, written as a plain string. It has five fields (minute, hour, day of the month, month, day of the week from 0 = Sunday) of numbers, `*`, `,`, `-` and `/`. Names (`MON`), `@daily`, and a day of the month together with a day of the week are refused, because schedulers read them differently.

Times are in UTC, or in the timezone of `app/wf.json`:

```json
{ "timezone": "Asia/Tokyo" }
```

| Where | How the scheduled commands run |
|---|---|
| Your own server | Start `node dist/server/cron.js` (or with `bun`, `deno run -A`) next to the web server, **only one of them**. It runs each command in a process of its own, skips a run while the one before is not finished, and does not make up for the time it was not running. Or call `run.js` from the system's cron |
| Cloudflare Workers | `workers.js` has a `scheduled` handler. Put the cron triggers that the build shows into the Wrangler configuration (it warns when they are missing). They are in UTC, with the days of the week by name. To remove the last one, write `crons = []`: without the key the old triggers stay |
| Vercel (experimental) | The build writes [Vercel Schedules](https://vercel.com/docs/schedules) (in beta) and a function that has no URL. They run on production deployments only, and may start some minutes late. On the Hobby plan, at most every 15 minutes |
| Netlify (experimental) | The build writes a scheduled function for each command. It has 30 seconds, and runs on published deploys only |

- **Experimental**: schedules on Vercel and Netlify have not been tried on real deployments yet. Check in their dashboards that a run arrives before you rely on it, and [report](https://github.com/me-you/wingfold/issues) what does not work
- Cloudflare and Netlify know only UTC. The build turns the schedule into UTC; with daylight saving time it names both hours, and the server runs the command at the right one
- When the clocks go back, a command at a set hour runs once. A time that is skipped when they go forward does not run that day
- No scheduler promises exactly one run. Write commands so that a second run does no harm, or record `scheduledAt` under a unique key first
- **Workers limitation**: there is no command line, so commands without a `schedule` do not run there. In production, run one by hand through an API route of your own
- **Bindings (KV, D1, R2, …) with `wingfold kit run`**: a command that imports `cloudflare:workers` gets them from the project's own Wrangler (`npm install -D wrangler`, and a Wrangler configuration next to `app`), with the local data that `wrangler dev` uses. A binding marked `"remote": true` there reaches the real one, as with `wrangler dev`. Wrangler adds a second or two, and only to such commands; Wingfold does not depend on it. `$env.server.ts` still reads `app/.env`

### Errors and redirects

Written as in SvelteKit, inside `load` or an API:

```ts
import { error, redirect } from "@wingfold/kit";

export function load(ctx: Ctx) {
  if (ctx.params.id === "0") redirect(303, "/users/1");
  if (!/^\d+$/.test(ctx.params.id)) error(404, `No user "${ctx.params.id}"`);
  return { id: Number(ctx.params.id) };
}
```

- `redirect(status, location)`: answers with that status and a `location` header
- `error(status, message)`: for a page, shows the nearest `+error.wf` (seen from that page) inside the layouts down to its folder, with that status. The error page receives `error` (`status`, `message`). For an API, answers `{ "message": … }` as JSON
- Unexpected exceptions show the same error page as 500 (the exception is not shown on screen, only logged on the server)
- URLs no route matches show `routes/+error.wf` with 404
- Error pages hydrate too. When a layout's own `load` fails, the error page is shown without layouts
- While moving between pages, redirects are followed inside the browser (the redirecting URL is not kept in history). The title follows the navigation too

**Error pages on the client**: when `load` throws `error()` during navigation, or a form action throws `error()`, the nearest `+error.wf` appears in place inside its layouts, without a reload.

- Error responses to data-only requests carry what showing the error page needs (`error`, its layouts' `layoutData`, the title, `<meta>`, `<link>`) as JSON. The router knows each page's nearest error page component from `/_wf/routes.js`
- Shared layouts stay (DOM and state). An action runs only once
- Only when the error page's own layout `load` fails, or the request itself fails, is the URL loaded normally

### Hashed file names and long-term caching

Every client file gets a name with a hash of its content (`+page.js` → `+page.3f9c0a1b2d.js`, `page.wasm` → `page.ce8eec6035.wasm`).

- The same content gets the same name and changed content a new one, so browsers and CDNs can cache them **for a year, `immutable`**. The Node, Bun and Deno adapters send `Cache-Control: public, max-age=31536000, immutable` for hashed files under `/_wf/`, and Workers get a `client/_headers` with the same
- A file's hash is computed **after the new names of the files it refers to are written into it**. When a component or the runtime below changes, the names of the files that load it change in turn (an old name never serves new content)
- References are strings that point to other client files (`"/_wf/…"`, `"./…"`, `"../…"`): imports, `new URL("./x.wasm", import.meta.url)`, the module list of the route table, and the module list, preloads and start script in the server's `app.js`. Modules that import each other (cycles) are named from their own content only
- The same source gives the same names (checked by building twice). The map from original to new names is in `dist/manifest.json`
- The hash is FNV-1a (40 of 64 bits), for telling cache entries apart, not for detecting tampering

### Streaming (sending the Promises `load` returns later)

**Promises in the data `load` returns are not awaited** before the page is sent (nested ones too, such as `{ author: { followers: promise } }`). `{#await}` in the page renders its pending part, and each value is sent as it settles, as the continuation of the same response.

```ts
export function load(ctx: Ctx) {
  return {
    now: "the part that comes first",
    posts: db.posts(),        // a Promise: sent without waiting
  };
}
```

```html
{#await data.posts}
  <p>Loading…</p>
{:then posts}
  {#each posts as p (p.id)}<li>{p.title}</li>{/each}
{:catch e}
  <p>{e.message}</p>
{/await}
```

- **The first page**: the page's HTML (with the pending parts) is sent first, and each value is written as `<script>__wf.s(id, ok, value)</script>` in the continuation of the same response as it settles. In the page data, a Promise becomes the marker `{"__wf_p": id}`
- **The client starts before the response ends**: hydration begins without waiting for the whole page, so buttons and inputs already on screen work while slow data is still coming, and `{#await}` switches as values arrive. How: the start script is a plain script that uses dynamic import, not a module script (module scripts wait until the document has been read)
- **What the user does before the client has started is not lost**: clicks, typing, ticked boxes, chosen options, Enter and submits are kept by a small script in the page's `<head>` and given to the components, in order, once the page has started. Nothing to write for it
    - What was typed stays in the field, and `bind:value` / `bind:checked` take it
    - The browser does its own part right away (a box is ticked, a link is followed); only your handlers run later. They get an `Event` with the original's fields (`key`, `clientX`, …), and its `preventDefault()` no longer changes what the browser did
    - A form with `action` or `method` goes to the server at once, as it does without JavaScript. Other forms wait for the page to start and are then submitted (to `onsubmit`); if the JavaScript cannot load, the browser submits them
    - Kept: `click`, `input`, `change`, `submit` and `keydown` of Enter. Not kept: hovering, scrolling, dragging and other keys
- **Navigation**: data-only requests get NDJSON (the first line is the page data, then `{"p": id, "ok": ok, "v": value}` lines). The router shows the page from the first line and applies the rest as it arrives
- A rejected Promise reaches `{:catch}` as an `Error` with its message
- `redirect()` and `error()` still work: the status is fixed when `load` returns, and only Promise values are sent later
- Pages that return no Promise are sent in one go
- Nested Promises are found while the data is turned into JSON (`Promise.prototype.toJSON` is set only meanwhile and numbers each Promise it meets). The data is not walked separately, so pages without Promises pay **about 1 µs** more (turning 20 items into JSON: 1.8 → 3.0 µs)
- Works on all four runtimes (`res.write` on Node, `ReadableStream` on Bun, Deno and Workers)

### `<script>` and JSON-LD in `<head>`

`scripts()` and `jsonld()` exported from `+page.ts` or `+layout.ts` go into `<head>`.

```ts
// structured data for search engines → <script type="application/ld+json">
export function jsonld({ data }) {
  return { "@context": "https://schema.org", "@type": "Person", identifier: data.id, name: data.name };
}

// external scripts → <script src="…" async>
export function scripts() {
  return [{ src: "https://cdn.example.com/profile-card.js", async: true }];
}
```

- Order: layouts (outermost first), then the page. `jsonld()` may return one object or an array; all are listed
- In `scripts()`, an attribute set to `true` is written as its name only (`async`), `false` is left out. The same `src` appears once (even if both a layout and the page have it)
- `</script>` and the like inside JSON-LD are escaped, as page data is
- **Navigation**: the router replaces the JSON-LD with the new page's and **adds only external scripts not loaded yet** (a script that ran cannot be undone by removing its tag, so tags are not removed)

### Prerendering (HTML made at build time)

`export const prerender = true` in `+page.ts` makes `wingfold kit build` render the page once into a file (in `+layout.ts`, every page below; `false` on a page wins).

```ts
// routes/docs/[slug]/+page.ts
export const prerender = true;

// routes with parameters list what to make
export function entries() {
  return [{ slug: "intro" }, { slug: "routing" }];
}

export function load(ctx: Ctx) { … }
```

```text
/             → dist/client/index.html      and dist/client/__data.json
/about        → dist/client/about.html      and dist/client/about/__data.json
/docs/intro   → dist/client/docs/intro.html and dist/client/docs/intro/__data.json
```

- **Languages**: with `"i18n"` in `app/wf.json`, each page is made in every language: `/en/about` → `dist/client/en/about.html` and `dist/client/en/about/__data.json` (the default language has no prefix)
- **Every** Promise `load` returns (nested ones too) is awaited before rendering. The files hold the values, and `{#await}` shows its `{:then}` part from the start
- **Node, Bun, Deno**: a GET for the page (without a query) returns the file as it is (neither `load` nor rendering runs). With a query (`/about?x=1`), or a path not in `entries()` (`/docs/zzz`), the page is rendered on request as usual
- **Cloudflare Workers**: `dist/client` is Static Assets, so the files are served without going through the Worker. **They also work on static hosting with no server**
- **Navigation**: for prerendered routes the router fetches `/<path>/__data.json` (works on static hosting too). If it is missing (a path not in `entries()`), it asks the server as usual
- Prerendering runs the built server (`dist/server/_wf/kit/prerender.js`) with **Node.js** (or Bun; `WF_JS` can name one). Apps without prerendered pages run nothing
- Not possible (the build fails): pages with form actions, pages that set cookies, pages whose status is not 200 (`redirect()`, `error()`), routes with parameters but no `entries()`
- During prerendering, `ctx` is a GET with no cookies and no headers. If a layout's `load` reads cookies, the file holds the "no cookies" result

### Page caching (`export const cache`)

Pages that cannot be prerendered (their data changes) can be served from memory for a while after being rendered once.

```ts
// +page.ts (in +layout.ts, every page below)
export const cache: PageCache = 60;                     // 60 seconds
export const cache: PageCache = { maxAge: 60, staleWhileRevalidate: 600, vary: ["accept-language"] };
```

| Age of the page | Served |
|---|---|
| up to `maxAge` seconds | the kept page as it is (neither `load` nor rendering runs; `x-wf-cache: hit`) |
| then up to `staleWhileRevalidate` seconds | the kept page at once, rendered again in the background and replaced (`x-wf-cache: stale`) |
| older | rendered again |

- GET only. HTML and navigation data are kept separately, per path and query (and the `vary` headers). Only 200 responses are kept
- **Pages made for one person are not kept**: responses that set cookies, and responses that read cookies on a request that sent some (whether `load`, `hooks.ts` or middleware read them). A response that read cookies on a request without any (and found nothing) is served **only to requests without cookies**. First-time visitors and signed-out users get the kept page; signed-in users get their own page every time
- Pages that do not read cookies get `Cache-Control: public, max-age=0, s-maxage=…, stale-while-revalidate=…` (a CDN in front keeps them too; browsers check every time). Pages that read cookies do not (a CDN cannot tell visitors apart)
- A successful form action on a page forgets that page. When data changes elsewhere, call `invalidate("/todos")` (`invalidate((path) => path.startsWith("/docs/"))`, or `invalidate()` for everything)
- Pages are kept in the server process's memory, up to 1,000 (the least recently used go first). Each process or Workers instance has its own
- Streamed pages are kept as a whole once sent, and served in one go after that

### Static files (`app/static`)

Files in `app/static/` are served at the same path (`app/static/favicon.svg` → `/favicon.svg`).

- They are copied to `dist/client/`. On Node, Bun and Deno, a path no route matches is first looked up as a file (`/x` → `x`, `x.html`, `x/index.html`), then the 404 page
- Names starting with `.`, `_wf`, `_headers`, `_redirects`, and paths that leave the folder are never served

### Compression (minifying, brotli and gzip)

`wingfold kit build` makes client files small (`--no-minify` and `--no-compress` turn this off).

- **Minifying**: every client `.js` is minified with oxc (whitespace, shorter names, constant folding; export names and property names stay). It runs before hashing, so names come from the minified content
- **Only the parts of the runtime the app uses**: the shared `runtime/index.js` has the functions some module of the app imports. The first component with a feature no other had (a `<select>` with `bind:value`, say) changes that file, so browsers fetch it again after the deploy. With `--no-hash` or `--no-minify` it is whole
- **Precompressed brotli and gzip**: next to `.js`, `.wasm`, `.html`, `.json`, `.css`, `.svg` and similar files in `dist/client`, `.br` (brotli, maximum compression) and `.gz` (gzip, maximum compression) are written. Files too small to gain are skipped
- Node, Bun and Deno return the precompressed file with `Content-Encoding` when `Accept-Encoding` has `br` (or else `gzip`), with `Vary: Accept-Encoding`. Nothing is compressed per request, so no CPU is spent
- On Workers, Cloudflare compresses by itself, so `.br` and `.gz` are kept out of the upload with `.assetsignore`
- In the sample app, the JS needed to open the home page (runtime with the router, route table, layout, page and components: 5 files) is **61.1 KB → 31.5 KB minified → 10.0 KB with brotli** (11.1 KB with gzip). All client JS: 72.7 KB, 27.5 KB with brotli
- Build time: the whole sample app (6 prerendered pages: 3 in each of its 2 languages, compression included) takes 0.22 s (release build); 0.15 s without compression

### CSS (split per page, unused rules removed, class names shortened)

`wingfold kit build` optimizes the app's CSS as a whole: `app/app.css` (CSS you wrote, Tailwind's output, Bootstrap and the like) and each component's `<style>` (scoped). The work is done in Rust by `wingfold_css` (using [Lightning CSS](https://lightningcss.dev/)).

- **Three tiers**:
  - rules the page uses are inlined in `<head>` as `<style data-wf-css>` (if within 14 KB after brotli; they arrive in the first round trip, so rendering does not wait for CSS)
  - rules used by two or more pages go to a shared file `/_wf/css/app.<hash>.css`
  - rules for one page only go to a per-page file `/_wf/css/p<n>.<hash>.css`
  - the page file loads after the shared one, so a one-page rule that a later rule of the same page could override (`text-brand-700`, then `dark:text-white` setting the same property) stays in the shared file, in its original place. This keeps the order of overrides within a page (where order across pages can change, see the note below)
  - pages with inlined CSS prefetch these two files with `<link rel="prefetch">`. Pages too large to inline load them with `<link rel="stylesheet">`
- **Navigation**: the router adds the CSS files of the next page and switches the view once they have loaded (no flash of unstyled content). On the first navigation the inlined `<style>` is removed (the same rules are in the files, and keeping it would change their order)
- **Removing unused rules**: selectors that need a class no page of the app can produce are removed, selector by selector. Treated as producible:
  - strings in `class="…"`, `class="a {b}"`, `class:x` and `class={…}` in the markup
  - words in strings in scripts and expressions (`const c = ok ? "btn-success" : "btn-primary"` keeps both)
  - a page's components are followed through layouts, error pages and imported `.wf` files
- **Minifying**: Lightning CSS's structural optimizations (merging rules, shorter forms, removing needless prefixes). `/*! … */` license comments are kept once, in the shared file
- **Target browsers**: by default about the last five years (Chrome 90, Firefox 88, Safari 14). For Tailwind v4 CSS, Chrome 111, Firefox 128 and Safari 16.4, which Tailwind v4 itself needs (rewriting for older browsers would only make it larger)
- **Precompression**: CSS files get `.br` and `.gz` too, and hashed names for long-term caching

Settings in `app/wf.json` (optional):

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

- `mode`: `"safe"` (the default; class names stay) or `"aggressive"`
  - aggressive shortens class names (`a`, `b`, … starting with the most used). CSS and markup (both server and client output) are rewritten the same way, so hydration holds
  - components' scoping classes (`wf-1a2b3c`) are shortened too
  - names that appear in code strings (`classList.add("open")` and the like) and names in `keep` and `safelist` stay
- `safelist`: classes added at run time. A trailing `*` matches a prefix (put classes built like `bg-${color}` here). Never removed on any page
- `keep`: classes whose names stay (removed if unused)
- `presets`: `"bootstrap"` adds the classes Bootstrap's JS toggles (`show`, `fade`, `collapsing`, `modal-open`, …) to the safelist
- `inline`: the inlining limit (bytes after brotli)
- CSS-in-JS is not covered

With Tailwind: output to `app/app.css` with the Tailwind CLI or the like, then run `wingfold kit build` (let Tailwind read `.wf` files with `@source "./routes/**/*.wf";` or similar).

Sizes (the CSS a page uses; brotli at maximum compression):

| | Original | Wingfold (safe) | Wingfold (aggressive) |
|---|---|---|---|
| Bootstrap 5.3 (a small 3-page app) | bootstrap.min.css 232 KB (22.8 KB brotli) | 28.1 KB (**5.4 KB**, inlined) | 27.9 KB (5.3 KB) |
| Tailwind v4.3 (the same app) | `--minify` 6.0 KB (1.75 KB brotli) | 5.5 KB (1.63 KB, inlined) | 5.4 KB (1.60 KB) |

Tailwind outputs only the classes used, so the savings are small. Even so, the first page renders without a CSS request.

Note: splitting rules into files can change the order of rules with equal specificity (per-page files come after the shared file). If overrides rely on order, move them to the shared side with `safelist`, or distinguish them by specificity.

### Image optimization

For `<img src="/photo.jpg">` in a `.wf` whose `src` points to a JPEG, PNG or WebP in `app/static`, `wingfold kit build` does the following (the element stays an `<img>`; the CSS and the DOM keep their shape).

```html
<img src="/_wf/img/photo-960.<hash>.webp"
     srcset="/_wf/img/photo-640.<hash>.webp 640w, … /_wf/img/photo-1920.<hash>.webp 1920w"
     sizes="100vw" width="2400" height="1600" loading="lazy" decoding="async" alt="…">
```

- Widths: those of 640, 960, 1280 and 1920 px smaller than the original, plus the original width (up to 1920). An image with `width="320"` gets 320 and 640 (for 2× screens), with `sizes="320px"`
- Without `width` and `height`, the original size is filled in (no layout shift while loading). In CSS, use `max-width: 100%; height: auto`
- `loading="lazy" decoding="async"` are added (images with `loading` or `fetchpriority` are not made lazy; give the large image visible first `fetchpriority="high"`)
- AVIF: AVIF files of the same widths are made too. Node, Bun and Deno return AVIF at the WebP URL when the browser accepts it (`Accept: image/avif`, with `Vary: Accept`). Workers get WebP only
- File names come from the content, so they are cached long-term (`immutable`)
- Converted images are kept in `.wf-cache/img` next to `app/` and reused by the next build (add `.wf-cache/` to `.gitignore`). Converting a 1,600 px photo into 5 widths takes a few seconds. `wingfold kit dev` does not convert
- Installing with Cargo on an Intel or AMD CPU: `cargo install wingfold_cli` needs no extra tools, and writes AVIF files 1.1 to 1.6 times slower than the npm package's binary (the files are the same). With [nasm](https://nasm.us) installed, `cargo install wingfold_cli --features avif-asm` is as fast. For a Rust server, set the same feature in `Cargo.toml`: `wingfold_build = { version = "0.1", features = ["avif-asm"] }`. ARM (such as Apple silicon) is fast without it. Only the build takes longer, not the pages
- Not covered: `src` given as an expression (`src={url}`), external URLs, images with your own `srcset`, SVG and GIF

Settings in `app/wf.json`:

```json
{ "images": { "widths": [640, 960, 1280, 1920], "quality": 78, "avif": true } }
```

`"images": false` turns it off. The sample photo (a 1,600×1,000 JPEG of 97 KB) becomes 22 KB as a 1,600 px WebP, 11 KB as AVIF, and 8 KB as a 640 px WebP for phones.

### Starting downloads early (Early Hints and preloading)

While `load` runs, the browser is told to start downloading the JS and `.wasm` the page uses.

- **HTTP/2** (Node): with the environment variables `TLS_KEY` and `TLS_CERT` (PEM files), the server runs as a `node:http2` TLS server (HTTP/1.1 for clients without HTTP/2). Browsers use Early Hints only over HTTP/2 or later, so this is needed for them to take effect
- **103 Early Hints** (Node): for pages whose `load` is async (returns a Promise), a `103 Early Hints` with `Link`s to the page's modules (runtime, route table, layouts, page, the components they import) and `.wasm` is sent while waiting. Not sent for pages with a sync `load`, data-only requests, or methods other than GET
- **`Link` header**: the same is added to the HTML response. Cloudflare remembers it and sends Early Hints (on Workers). The dedicated Bun and Deno adapters (`Bun.serve`, `Deno.serve`) cannot send 103, so they get only this `Link` header and the `<link>`s below
- **103 and HTTP/2 on Bun and Deno**: run the Node entry `server/node.js` as it is with Bun or Deno (`bun server/node.js`, `deno run --allow-net --allow-read --allow-env server/node.js`). Both can send 103 through `node:http` and `node:http2` (checked with Bun 1.4 and Deno 2.9). Bun's `node:http2` cannot listen on every address (`::`), so with TLS it listens on `0.0.0.0`. Use the dedicated adapters for raw speed, and the Node entry when you need Early Hints
- **Preloading in `<head>`**: `<link rel="modulepreload">` (the same set of modules, with the parts of the runtime that the page's components use: `engine.js`, `heavy.js`). The browser asks for all of them at once instead of finding one inside the other. The `Link` header and the 103 carry the first 24 (some proxies refuse long headers); the HTML has them all. And `<link rel="preload">` for `.wasm`
- Checked in Chrome (HTTP/2, a page whose `load` takes 400 ms): the server saw all the modules and the `.wasm` requested **6–16 ms after** the page request (while `load` was running), and the files were not fetched again after the HTML arrived (thanks to hashed names and `immutable`). Over HTTP/1.1 they were requested only after the HTML arrived (about 320 ms later)
- `<link rel="preload">` for `.wasm` helps over HTTP/1.1 too (with a simulated 40 ms round trip, arrival went from 253 ms to 103 ms)

### Native on each runtime

| Runtime | Start | How |
|---|---|---|
| Bun | `bun dist/server/bun.js` | routes are registered as they are in `Bun.serve`'s `routes`. Bun itself (Zig) matches URLs, and handlers build Responses directly. APIs are registered per method, so Bun routes unsupported methods to a 405 |
| Node.js | `node dist/server/node.js` | uses `node:http` directly. No Request / Response objects per request (the main reason frameworks are slow on Node). The path is cut from `req.url`, looked up with a generated matcher, and answered with `writeHead` / `end` with a Content-Length. A Request is built only when `ctx.request` is used |
| Cloudflare Workers | `dist/server/workers.js` (static files are `dist/client`, served by Workers Static Assets) | a fetch handler; matching with the generated function |
| Deno | `deno run --allow-net --allow-read --allow-env dist/server/deno.js` | a fetch handler passed to `Deno.serve`; matching with the generated function. Static files under `/_wf/` are read with `Deno.readFile` and kept in memory once read |

- **The route matcher is generated at build time**: fixed paths are one Map lookup; paths with parameters are first split by their number of segments, then the fixed parts are compared (`/users/new` before `/users/:id`). No route table is built and no regular expression runs at run time
- Server work stays synchronous unless a route is async (no Promises are made)
- The build output runs on its own: the runtime and adapters are built into the `wingfold` command and written into `dist` as JS
- **Only the runtimes you use**: with `"runtimes"` in `app/wf.json`, the build writes only those entries (`dist/server/<name>.js`) and their adapters; without it, all four. The names are `node`, `bun`, `deno` and `workers`. For a single build, `wingfold kit build … --runtime bun,workers` (takes precedence over `wf.json`). With `--adapter vercel`, the Node adapter is added for you. `wingfold kit dev` runs whatever this says

```json
{ "runtimes": ["workers", "bun"] }
```

### Deployment (Vercel, Netlify, Leapcell and others)

| Target | What to do | How it works |
|---|---|---|
| Vercel | keep the build command `npm run build` (detected from `VERCEL=1` in Vercel's builds). Locally: `wingfold kit build app --out dist --adapter vercel` | writes `.vercel/output` (Build Output API v3). `static/` is `dist/client` (without `.br`, `.gz` and `_headers`; Vercel compresses), and `functions/index.func` is `dist/server` with a `node:http` `(req, res)` handler (Node.js 22, with response streaming). A function folder holds only its own contents, so the npm packages the server code imports (and their dependencies) are copied from `node_modules`. `config.json` applies `_headers` as headers, routes prerendered pages to their files, then static files, and the rest to the function |
| Netlify | detected the same way (`NETLIFY=true`). Build once locally with `--adapter netlify` and commit the `netlify.toml` it writes | `.netlify/v1/functions/wf-server.mjs` (Frameworks API): a function that calls the fetch entry of `dist/server` (the same `fetch.ts` as Workers). `path: "/*"` and `preferStatic: true` put static files first. The published folder is `dist/client` (`_headers` works as it is). Netlify bundles the dependencies |
| Leapcell, Render, Railway, Fly.io and other hosts that run a Node server | build command `npm install && npm run build`, start command `npm start` (`node dist/server/node.js`). The server listens on `PORT` (Leapcell recommends 8080, so set both the port field and `PORT` to 8080) | no extra files needed |
| Cloudflare Workers, Deno Deploy | `dist/server/workers.js`, `dist/server/deno.js` | see the table above |

- `--adapter` is `vercel` or `netlify`. Without it, the build's environment variables (`VERCEL=1`, `NETLIFY=true`) decide
- Commands with a `schedule` are set up too (see "Commands and schedules")
- The Node.js version on Vercel can be changed with `WF_VERCEL_RUNTIME` (e.g. `nodejs24.x`)

### Layouts

- A `+layout.wf` wraps every page under its folder. Each folder can have one, nesting from the outside in (`routes/users/+layout.wf` inside `routes/+layout.wf`, and the `/users/:id` page inside that)
- Each layout receives the result of its own `+layout.ts` `load` as `data`. The `load`s of the page and all layouts run together, and no Promise is made if all are sync
- **Shared layouts stay when moving between pages** (DOM and state). Moving from `/` to `/users/2`, the outer layout stays the same element and only its `data` updates, while the `users` layout and the page go inside. Between pages of the same component, such as `/users/2` to `/users/1`, the page stays too, and only `params` and `data` update
- How it works: a page is a stack of "layouts (outermost first) + the page". The server (Kit's core) and the client (the router) build it the same way at run time: each level receives `data`, `params` and `children`, and a layout's `{@render children()}` renders the next level
    - On the client, each level's `data`, `params` and `children` are signals, so navigation only "updates the values of shared levels, and replaces `children` of the parent of the first level that differs"
    - The server renders the same stack with markers for component insertion points, so the first page hydrates as it is

### Navigation (the client-side router)

- Links to pages inside the app move without reloading the whole page. Back and forward too
- Routes are matched with the same generated function as the server, sent to the client (`/_wf/routes.js`). The router is part of `@wingfold/runtime`; a build writes both as one file (`/_wf/runtime/index.js`), since every page needs them
- The next page's modules and its data are fetched at the same time. When neither the page nor its layouts have a `load`, the server is not asked
- Data is fetched from the same URL with `x-wf-data: 1`, and the server returns JSON (`data`, `params`, `layoutData`) instead of HTML
- Links to APIs and outside the app, clicks for a new tab or with modifier keys, and links with `download` or `rel="external"` are left to the browser. When fetching fails, the URL is loaded normally
- If a fast navigation is overtaken by a slow one, the page clicked last is shown
- To move from code, use `navigate(url)` from `import { navigate } from "@wingfold/runtime/router"` (Kit connects it to the router in the browser, and to a stand-in that throws on the server)

### Server rendering

- Each `.wf` is compiled once more for the server, into **a function that only concatenates HTML strings**. Nothing imitates the DOM. Parts that never change are merged into one string literal at compile time, and only expressions are escaped at run time
- The script runs once (`$state` and `$derived` are plain boxes). Events are not written out
- Scoped CSS class names and whitespace handling are the same as in the client build, so the HTML is the same. Only the CSS of the components used goes into `<style>`
- The page data is embedded in `<script type="application/json">` (`<` escaped), and the client reads it to hydrate the page (below)

### Hydration

On the first view, the client **uses the server's HTML as it is** and connects only events and state (elements are not recreated).

- The server's output is exactly the nodes of the client's template, plus markers only where the client inserts content before a `<!>`:
    - inserted text: `<!--t-->value<!---->` (the markers keep it from merging with the static text around it)
    - `{#if}`, components and `{@render}`: `<!--[-->…<!--]--><!---->`
    - `{#each}`: wrapped in `<!--[-->…<!--]-->` as a whole, and each row in `<!--[-->row<!--]-->` too
    - no markers when an element's only child is `{expression}` (the client writes its textContent directly)
- Instead of cloning the template, the client walks the template and the existing DOM side by side and pairs each template node with an existing node. Node paths written against template positions (`$.at`) point to existing nodes through this map. Each block takes over its own `[ … ]` range and uses those markers as its ends
- Works with all three engines (JS with run-time tracking, static JS, WASM); the engines' text and lists use the same mechanism
- **On a mismatch, the server's HTML is discarded and the client renders from scratch** (with one warning), so a mismatch never breaks the view
- The markers add a little HTML (a 20-row list page: 2,794 → 3,191 bytes; they repeat, so compression removes almost all of it). Server speed is unchanged
- A 2,000-row list in jsdom: hydration 31 ms, clearing and rendering again 762 ms (jsdom is especially slow at creating DOM, so the difference in browsers is smaller)

`wingfold build --ssr` builds components for server rendering on their own. For your own server: `wingfold build src --out server --ssr --runtime @wingfold/runtime/server` gives functions `App(props, r)` that return HTML; `r = context()` from `@wingfold/runtime/server` collects the CSS (`r.styles()`). Put the HTML inside `<!--[-->…<!--]-->` and call `hydrate(App, el, props)` from `@wingfold/runtime` in the browser with the client build of the same component.

`@wingfold/runtime` on npm ships `dist/*.js` (types stripped) next to `src/*.ts`, so Node.js can import it from `node_modules` (Node does not strip types inside `node_modules`); the types still come from `src`.

`@wingfold/runtime/spa` is a router for single-page apps that runs in the browser only: routes in code (`/users/:id`, `:slug?`, `*rest`, nested `children`), `load` in the browser, layouts that stay between pages (as with Kit's router), lazy pages, `base`, history or hash mode, scroll restoration, `route()`, `isActive()` and `navigate()`. Use it with components built by `wingfold build`; Kit's router is for pages rendered on the server.

The runtime is in parts, so an app loads what its components use: `@wingfold/runtime` (tracking, DOM updates, blocks, hydration), `/engine` (static JS and WebAssembly components), `/engine-worker` (`<script worker>`) and `/heavy` (`$derived.heavy`). The compiler writes the imports. Bundlers need no setup; with an import map, map all four, or build with `--runtime /wingfold/index.js`, which imports the others from the same folder.

`@wingfold/runtime/spa/testing` sets the route without a router, for tests and tools that show a component on its own: `setRoute({ path, params?, query?, hash?, pattern? })` decides what `route()` and `isActive()` return (it throws while a router is mounted), and `peekRoute()` reads the current route without tracking it.

`wingfold build --dev` wraps each component so it registers with the debug panel (`@wingfold/runtime/dev`): the panel and the DevTools extension work on any page (Components and Updates; Page with the SPA router). Kit adds Page for server data and the Server tab.

### Measurements (against Elysia, Hono and plain servers)

The same 4 routes, measured with oha from 64 connections for 4 seconds, 5 times (requests per second, the median of the 5). The other servers' pages are handwritten HTML in template literals (2,892 bytes). Wingfold's page is 3,722 bytes: it adds module preloads, hydration markers and a `Link` header.

| Runtime | Server | `/` (text) | `/json` | `/users/42` (parameter) | `/page/7` (a 20-item list page) |
|---|---|---:|---:|---:|---:|
| Bun | **wingfold kit** | 304,100 | 297,000 | 292,300 | 99,000 |
| Bun | Elysia 1.4 | 348,300 | 320,100 | 322,700 | 102,700 |
| Bun | Hono 4.13 | 315,500 | 278,400 | 262,200 | 100,700 |
| Bun | plain Bun.serve | 324,600 | 314,900 | 311,200 | 107,900 |
| Node | **wingfold kit** | 111,800 | 107,500 | 98,200 | 60,000 |
| Node | Elysia 1.4 (Node adapter) | 104,700 | 95,400 | 92,500 | 55,500 |
| Node | Hono 4.13 (node-server) | 100,300 | 89,100 | 90,600 | 56,100 |
| Node | plain node:http | 112,400 | 106,300 | 103,400 | 61,100 |

- Bun 1.4.5 and Node 22.24 on a 4-core Linux (aarch64) VM where the server and the load generator share the CPU (measured on 2026-12-20). Single runs can be 10–20% lower than the median; every run is in `e2e/bench-server/results/server-2026-12-20.json`
- **On Node**, wingfold kit is faster than Elysia and Hono on every route, and within about 5% of a plain node:http server
- **On Bun**, wingfold kit is about 6–8% below plain Bun.serve. For APIs Elysia is about 8–15% faster, and Hono is slower for `/json` and parameters; pages are in the same range as Elysia and Hono
- Wingfold's page is larger (above) and goes through all of Kit: routing, `load` and the page data as JSON for hydration
- Per request, page rendering (from running the route to the HTML string) took 8–10 µs (measured earlier on a 2-core machine)
- The benchmark set is `e2e/bench-server` (`npm run bench`); it also checks that every server answers 200

### Current limitations of Kit

- `<script>` in `<head>` is only external files (`src`) and JSON-LD. Inline scripts are not supported (with CSP in mind; if needed, make it a static file and use `src`)
- External scripts loaded once stay when moving between pages (for the reason above)
- `$state` and `$derived` also work inside functions (of components and `.wf.ts` modules): each call makes its own. Hand them out through getters (`return { get n() { return n }, add() { n++ } }`)
- `$state` written at the top of a `.wf.ts` module is shared across requests on the server (pass per-request state from `load`)
- Type-checking the Bun and Node adapters themselves needs their type definitions (bun-types, @types/node)
- A rejected Promise in the `load` of a prerendered page fails the build (`{:catch}` is not rendered into the file)
- Workers Static Assets ignore queries, so prerendered pages are served from files even with a query (Node, Bun and Deno render them on request)

## The JS output

This page is about the JS that **tracks dependencies at run time** (dynamic JS). `--dynamic-js` emits it, and the automatic choice uses it for components without lists of records and for components whose JS functions rewrite arrays. It is also the baseline for comparing with WASM.

**Static JS**, the automatic choice for lists of records, decides at build time which value depends on which and in what order they update, and does not track dependencies at run time. The template side (cloning `<template>`, event delegation, keyed `{#each}` below) is the same in both.

```js
// Counter.wf compiled (excerpt)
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

- Reads and writes are rewritten: `count` → `$.get(count)`, `count = v` → `$.set(…)`, `count++` → `$.update(…)`, `list.push(x)` → `$.mutate(list, …)`
- Static HTML is cloned at once from a `<template>`. Effects are set up only for the places that change (no virtual DOM)
- `{...obj}` on an element sets attributes, and its functions named `on…` are handlers that follow the object. What is written later on the element wins (`<button {...props} onclick={…}>`)
- Common events that bubble (`click`, `input`, `keydown`, `pointerdown` and so on) are registered once per type on the document (delegation). All others (`focus`, `load`, `close`, `scroll`, custom events and so on) are registered on the element itself. Either way `event.currentTarget` is the element the handler is written on, and changes are applied synchronously right after the handler
    - A handler registered on the element can run before a delegated one, even one on an element inside it: delegated handlers run when the event reaches the document
    - `load` and `error` of a server-rendered image do not arrive if they happened before hydration. Check `img.complete` in an `$effect` (with `bind:this`)
    - An event caused by the page's own update (`blur` when Chrome moves a focused field, say) is handled right after the update; if the update removed the element, its handler does not run
- `{#each}` reuses rows by key and moves only rows whose position changed
- `<style>` selectors are rewritten to stay inside the component (`:global()` opts out)

### Heavy computation in a worker (`$derived.heavy`)

`$derived.heavy(expr)` computes the expression in a worker (another thread). It is written like `$derived`; it is `undefined` until the first result, and a result overtaken by a newer one is dropped. The main thread keeps running meanwhile, so input and animations don't freeze.

```ts
let stats = $derived.heavy(summarize(todos))

function summarize(list: Todo[]) {   // functions of the same file go to the worker with it
  return …
}
```

- The values the expression reads (`todos`) are read on the main thread and copied to the worker. These reads are its dependencies
- An expression goes to the worker when it only uses top-level functions of the same file (`<script>` and `<script host>`; in a `.wf.ts`, that module), functions imported from the app's `.ts` / `.js` files, and built-ins (`Math`, `JSON`, `Array` and so on). The functions the file's functions use are followed by the same rule and sent along. For imported functions the worker loads those files itself (it becomes a module worker)
- An imported function should depend on its arguments only: the worker loads its file separately, so module variables the main thread changes are not seen there. Functions imported from `.wf` / `.wf.ts` files or npm packages don't go to the worker
- An engine array (a `$state<T[]>` held by WASM) goes to the worker as its numbers, not as objects; the worker builds the objects. The main thread does less (about a third, for 20,000 rows with a string column)
- Anything else (other imports, the DOM, async, an expression that changes a value) is computed on the main thread and applied on the next task. `wingfold build` says why (`$derived.heavy on the main thread (stats: `load` is not a function declared in this file)`)
- When the worker can't be used at run time (no Worker, a Content-Security-Policy that allows no workers, a value that can't be copied, an error in the worker), that run happens on the main thread too. The result is the same
- In Kit the worker comes from a file written next to the component (`<Name>.heavy.js`), so a Content-Security-Policy with `worker-src 'self'` alone is enough. `wingfold build` makes it from a blob (needs `worker-src blob:`); `--worker-files` writes the file as Kit does
- At most one run per value is in the worker at a time. However often the inputs change meanwhile, it runs once more afterwards, with the latest ones
- There is one worker per component (module), created on the first run. The runtime of an app that doesn't use `$derived.heavy` is the same size (using it adds about 0.4 KB gzip)
- Copying takes time too: for a light expression over large inputs, `$derived` is faster

### Current limitations

- A component to show later is kept in a plain object, not in `$state`: `lazy.Card = (await import("./Card.wf")).default; ready = true`, then `{#if ready}<lazy.Card />{/if}`
- `$state` of a `.wf.ts` module that a `.ts` module exports again is not seen as state by the components that import it from there: export it again from a `.wf.ts` module
- Dynamic JS tracks dependencies at run time. The static dependencies in the IR are used by static JS and the WASM output
- Names imported from a `.wf.ts` cannot be told apart per file as signals or plain functions, so this is decided at run time
- List changes are recognized by their shape: `todos[i].done = …` and `todos[i] = x` (`i` a number or a variable) affect only that row; `todos.splice(…)`, `push`, `sort` and the like tell `{#each}` only about the order, and only rows whose content changed are redrawn. Other in-place changes redraw every row of the list
- Text and attributes in a row have no effect of their own: the list writes them when the row changes. When something else they read changes (another `$state`, a function's state), every row is written again; a comparison with a row's value (`selected === row.id`) updates only the two rows involved
- Changes through names that point to elements are treated as list changes too: `todos.forEach(t => { t.done = true })` (and callbacks of `map`, `filter`, `find`, `some`, `every`, `reduce` and so on), `for (const t of todos) t.done = true`, `const t = todos.find(…); t.done = true` (and names taken with `todos[i]`, `filter`, `slice` and so on). Which row changed is unknown, so every row of the list is redrawn
- Passing an element to a function that changes it there (`t.done = …` inside `toggle(t)`) is not detected. Write it as `todos[i]…` in that function, or assign a new array
- `{#snippet}` can only be at the top level of a file. `bind:` takes only a variable name

## The WASM output (v0)

`wingfold build --wasm` moves **the numeric part** of components into WebAssembly. The rest runs as in the JS output and reads WASM values through "proxy signals", so the whole forms one dependency graph.

What moves to WASM:
- `$state` of type `i32` / `f64` / `boolean` / `string`, and `$derived` computed only from them
- functions that only update them, and inline event handlers (`onclick={() => count++}`)
- numeric, boolean and string bindings of the root block (text and attributes)

### Arrays and structs

Arrays whose element type is declared as an `interface` (`$state<Task[]>(...)`) are handled inside WASM or static JS. Arrays without a declaration stay in JS.

```ts
interface Task { id: i32; title: string; done: boolean; points: i32 }   // fields are numbers, booleans and strings
let tasks = $state<Task[]>([])
let visible   = $derived(tasks.filter(t => showDone || !t.done))      // a new array
let doneCount = $derived(tasks.filter(t => t.done).length)           // counted in one loop without an intermediate array
let total     = $derived(tasks.reduce((s, t) => s + t.points, 0))
function toggle(id: i32) {                                           // typed parameters are accepted
  const i = tasks.findIndex(t => t.id === id)                        // const local variables
  if (i >= 0) tasks[i].done = !tasks[i].done                         // changing an element's field
}
function clearDone() { tasks = tasks.filter(t => !t.done) }          // compacted in place
```

- Layout: each element is a fixed-size record (8 bytes per field), stored contiguously, in linear memory with WASM and in one Float64Array with static JS
- Computation: `filter` (any number of stages), `length`, `some`, `every`, `findIndex`, `reduce`
- Sorting: `arr.toSorted(cmp)`, `[...arr].sort(cmp)` and `arr.slice().sort(cmp)` in derived values, `arr.sort(cmp)` in handlers. A **stable sort** like JS (ties keep their order), so the three outputs agree. Comparison functions can use numeric and boolean fields, string `<` `<=` `>` `>=`, and `a.localeCompare(b)` (with one argument)
  - Comparison functions that sort by keys **extract each row's key once** before sorting: `a.x - b.x` (`b.x - a.x` for descending), `-(…)`, `a.s.localeCompare(b.s)`, `a.x < b.x ? -1 : a.x > b.x ? 1 : 0` (any direction and order), and these joined with `||`. Other comparison functions compare as written
  - When all keys are integers whose ranges multiplied fit in 32 bits (string ranks, integer fields), the keys are packed into one integer and radix-sorted (8 bits at a time, skipping digits that are the same for every row). No comparison happens at all, so the work is proportional to the number of rows
  - Other keys (decimals and the like) are radix-sorted on the keys' bits with WASM (with the sign adjusted, the order of the bits matches the order of the numbers). With static JS, sorting with the comparison function was faster for numbers read straight from the rows, so that is used
  - The array is checked for already being in order first; if so, nothing happens. With NaN among the keys the comparison function's result disagrees with the key order, so the comparison function sorts then (randomized tests of 600 operations mixing NaN, ±Infinity and -0 check that the results agree on all three outputs)
- Comparing strings: each string in the string table has a "rank" (its position in sort order), and the engine compares ranks
  - Two orders: `<` and the like use JS's UTF-16 code unit order; `localeCompare` uses the default `Intl.Collator` order (strings equal under collation, such as `é` and `e` + a combining mark, share a rank)
  - The rank table gets each new string inserted by binary search (re-sorted when 33 or more arrive at once, and after unused strings are cleaned up). Ranks are written just before the engine is called, only when they changed
  - Re-ranking never changes the order of two strings, so counts such as `people.filter(p => p.name < "m").length` are updated incrementally too
- Transformation: `map` whose result is declared as an array of an interface, like `$derived<Row[]>(xs.map(x => ({ ... })))`
- Nesting: a callback can loop over another array (or the same one). Example: `players.filter(p => !players.some(q => q.team === p.team && q.score > p.score))`
- Handlers: `push({...})`, `arr[i].f = …` (`++` and `+=` too), `splice(i, n)`, `arr = []`, `arr = arr.filter(...)`, `arr.sort(cmp)`
- Incremental aggregates: these aggregates over state arrays, whose condition and value depend **only on the row's own fields**, are not recomputed from scratch
  - Counts and sums: `arr.length`, `arr.filter(p).length`, `arr.reduce((s, x) => s + expression, initial)` (integer sums). The difference between a row's contribution just before and just after a change (1 / 0 for counts, the added value for sums) is applied
  - Maximum and minimum: `arr.reduce((m, x) => Math.max(m, expression), constant)` (`min` too, arguments in any order). A new value at or above the current maximum replaces it, and the whole is recomputed **only when the row that held the maximum got smaller**. Decimals cause no error here, so they are covered
  - `some`, `every`, and counts inside expressions: for ones that are part of an expression, like `items.some(p)`, `items.length > 0 && items.every(p)` and `a.filter(p).length * 10 + …`, a hidden value holding "the number of rows meeting the condition" is kept incrementally, and the expression reads it (`some` is whether it is at least 1, `every` whether the rows not meeting it are 0)
  - `push` adds the new row's contribution, and sorting does nothing. Only `splice`, compaction, `arr = []` and replacing the array recompute the whole
  - Decimal sums accumulate error under repeated additions and subtractions, so they are not covered (recomputed every time)
  - Randomized tests of 1,000 operations on all three outputs check that incrementally kept values always equal values counted from scratch
- Memory: reused through free lists by size. Destroying an instance frees its arrays too (550 create-and-destroy cycles leave memory flat)
- Exchange with JS: arrays assigned from JS (fetch results and the like) are converted and written at once. When JS code reads a whole array, it is converted to JS objects **only when actually read**
- `{#each array as t (t.field)}`: the array is not converted to JS objects. Each row reads its values through a "row view" (`t.title` and the like read straight from the engine's memory), and **only rows that changed** are redrawn. The list writes a row's text and attributes itself: they have no effect of their own
  - Each record has a version number, updated on every addition and change (carried over into arrays made with `filter`)
  - The engine reports "which rows were changed" (row changes) and "additions, removals, compaction and replacement" (shape changes) in the same buffer as DOM commands
  - With row changes only, `{#each}` checks **only those rows** (work proportional to the number of changed rows). After a shape change, the whole is matched by key and version, and only rows whose version changed are redrawn
  - Several `{#each}` blocks showing the same array each keep their own change log. When a key field is changed, the row is recreated under the new key

Strings are handled as numbers into **the string table**. The same string always gets the same number, so comparing is comparing numbers.

- Supported: `===` / `!==`, conditional expressions, `&&` / `||`, `!`, concatenation of constants, and template strings
- Concatenation of constants happens at compile time: `(big ? "big" : "") + " wf-1a2b"` → `big ? "big wf-1a2b" : " wf-1a2b"` (this is how scoped CSS class names get into WASM)
- Strings written from JS (input fields and the like) are added to the table, and strings no instance holds are cleaned up regularly (2,000 inputs keep the table under 400 entries)

```text
Linear memory
  [0, 64KiB)    command lane (u32): a header (magic, version), then DOM commands
                in the ByteMod command format v1
  [64KiB, 96KiB) number lane (f64): numbers the commands refer to
  [96KiB, …)    one frame per instance (8-byte values × N + change flags); frames of destroyed instances are reused

One update (a handler call, or a write from JS)
  run the statements → write only values that changed
  → recompute derived values in the order fixed at compile time (only those whose dependencies changed; stop when the result is the same)
  → write DOM commands for bindings that changed, and change notices for the JS side
JS applies the commands at once (one round trip across the boundary)
```

`wingfold build --wasm` reports what moved to WASM and what stayed in JS, with reasons. Values JS never reads get no JS proxy object.

#### Blocks the module builds

The module also builds some blocks of the root block itself, with ByteMod commands: it copies the block from a template (`CLONE_TEMPLATE`), puts it in place, writes its values, and takes it out again. JS only registers the block's anchor.

- `{#if}` / `{:else if}` / `{:else}` whose tests the module can compute
- Keyed `{#each array as t (t.field)}` (or without a key: by position) over a state or derived array of the module. The module compares the keys, keeps the longest run of rows already in order and moves only the others, creates and removes rows, and writes the values of rows whose record changed. When a handler only writes fields (`arr[i].f = …`), it checks only those rows
- A block's content qualifies when it is markup, text and attributes computed from the module's values (and, in a row, from the row's fields), and events whose handler the module runs (`onclick={() => …}`, a function without parameters, or in a row a handler that uses the row only through its key, such as `onclick={() => remove(t.id)}`). Any other block (one containing components, nested blocks or `bind:`, a row that uses its index, `{:else}` of `{#each}`, a handler taking arguments, markup the browser's parser would restructure such as tables) renders through JS, block by block
- The block-building part of the runtime and ByteMod's light applier (`@bytemod/applier/core`, a copy inside the runtime), 8.2 KB minified / 3.1 KB brotli together, are loaded once, only by modules that build blocks. A module grows by about 1 KB brotli for its first list and about 0.1 KB for each further one
- Long lists go to the DOM in several batches (the module hands over the commands so far when the lanes are full)
- Hydration takes over the server's rows and branches in place
- Not for `<script lang="ts" worker>` components (their module runs in a Worker)

### Running in a Worker (`<script lang="ts" worker>`)

A component written with `<script lang="ts" worker>` runs its WASM part (state, `$derived`, handlers compiled to WASM) in a Worker (another thread). Nothing else about how it is written changes. Heavy computation then hardly blocks the main thread.

```html
<script lang="ts" worker>
  let ps = $state<P[]>([])
  function flip() { ps.sort((a, b) => a.score - b.score) }
</script>
```

- The template, `{#if}` / `{#each}`, JS `$effect`s, `<script host>`, and functions and handlers that stay in JS remain on the main thread. `preventDefault` and the like work as before
- The main thread keeps a copy of the WASM values, and JS reads the copy. Values computed in the Worker show when its answer arrives (one round trip, tens of microseconds). A value written from JS goes into the copy at once
- A function that stays in JS, writes a WASM value and then reads a WASM `$derived` would read the old value. That shape is a build error (WF406): move the work into a function of `<script>` that becomes WASM, or read the value in a `$effect`
- The first render is computed on the main thread (no wait for the Worker). On the first update after it, the calls so far are replayed in the Worker and the instance moves there
- There is one Worker per page, used by every `worker` component. The WASM module is compiled once on the main thread and handed to the Worker. Messages go through postMessage: no COOP / COEP headers needed
- Arrays send only the rows that changed (the whole array, handed over as is, when more than an eighth of the rows changed). Arrays the JS side never reads (with no string column) aren't sent at all (sorting 20,000 rows: about 625 KB per operation down to about 0.1 KB)
- Where the Worker can't be used (no Worker, a Content-Security-Policy that allows no workers, a failed load), the component runs on the main thread, as without `worker`
- In Kit the Worker comes from `worker.js`, written next to the runtime (works with `worker-src 'self'`). `wingfold build` makes it from a blob; with `--worker-files` it uses `worker.js`, so put `worker.js` and `worker-main.js` next to the runtime
- For a component with heavy computation and no `worker`, `wingfold build` prints a hint
- Development builds (with the debug panel) send back the arrays JS doesn't read too, so the panel shows current values
- Written on a component with nothing that can run in WASM: a build error (WF406)
- In tests, `worker_settled()` waits until every change sent to the Worker has been applied

Main-thread time per operation (Chrome, 20,000 rows, measured on one machine):

| Component | without `worker` | with `worker` |
| --- | --- | --- |
| Sort (sorting) | 0.85–0.92 ms | 0.08–0.14 ms |
| List (one row changed) | 0.23–0.26 ms | 0.13–0.14 ms |
| Cell (a small component) | 0.07–0.09 ms | 0.03–0.17 ms (within the measurement noise) |

Small components gain nothing (updates show one round trip later). Use it only where one update takes long.

### Loading the WASM (`--wasm-load`)

| Option | Output | How it is loaded | Suited for |
|---|---|---|---|
| `fetch` (default) | `<Name>.js` + `<Name>.wasm` | fetches `new URL("./<Name>.wasm", import.meta.url)`. Served as `application/wasm`, it compiles while downloading | browsers; the browser caches `.wasm` separately |
| `import` | `<Name>.js` + `<Name>.wasm` | `import $wasm from "./<Name>.wasm"`: receives a `WebAssembly.Module` the runtime or bundler compiled beforehand | **Cloudflare Workers** (they cannot compile WASM from bytes at run time, so this is required), bundlers that support importing `.wasm` |
| `embed` | `<Name>.js` only | embedded in the JS as base64 (about 1.33× the size) | shipping a single file. Does not work on Workers |

- When `fetch` ends up with a `file:` URL (running the output directly on Node, Deno or Bun), the file is read directly. That part is written so bundlers leave it out
- On Workers, `e2e/workers` builds Ledger with `--wasm-load import`, calls its handlers 500 times in workerd through wrangler, and checks that every value equals the result of the same `.wasm` on Node. The `embed` output does not start in workerd ("top-level await never resolved")

### Measurements (jsdom, 3 runs)

The same computation plan can also generate a JS engine (`--static-js`; the default chooses per component, see "Choosing the output" below). The exchange mechanism is the same too, so **the effect of the computation strategy** and **the effect of WASM itself** can be measured apart.

| | JS (run-time tracking) | static JS (compile-time order) | WASM |
|---|---|---|---|
| 300 chained derived values, 1 binding: framework time per update | 96–137 µs | 21–33 µs | 16–19 µs |
| 5,000 small components: framework memory per component | about 4.21 KB | about 3.24 KB | about 2.77 KB |
| same: click handling speed | 50–54 per ms | 63–65 per ms | 57–68 per ms |

- "Framework" excludes the time jsdom spends dispatching events and the memory of the DOM nodes themselves
- **Most of the speed comes from the computation strategy**: dropping run-time tracking and computing in an order fixed at compile time is 3–5× faster on its own. WASM adds about 1.1–1.8× on top
- For small updates with little computation, static JS and WASM are about the same (crossing the boundary offsets the faster computation)
- **WASM uses the least memory**: values are packed into frames in linear memory, about 1.4 KB (about 34%) less than the JS output. Static JS also uses less, since it needs no JS proxy objects
- In short: the computation strategy works with both outputs, and WASM adds more where "computation is heavy" or "there are many instances"

**Large data** (an array of 20,000 items; each change of one item recomputes three derived values: a count, a sum and a condition)

| | JS | static JS | WASM |
|---|---|---|---|
| one update | 751–986 µs | 68–82 µs | 42–71 µs |
| memory for the data | JS heap about 1.4 MB | heap about 0.3 MB + the array about 0.47 MB | heap about 0.3 MB + linear memory 1 MB (about 0.47 MB used) |

- Where arrays are handled, static JS is about 11× and WASM about 16× faster. The count and `some` are incremental; only the decimal sum is recomputed every time
- The data itself is 20,000 items × 3 fields × 8 bytes ≈ 470 KB, about a third of holding it as JS objects
- WASM linear memory grows in 1 MB steps and never shrinks (free space is reused)

**Lists** (`{#each}` showing every item, changing one row at a time; each update also recomputes a count)

| | JS | static JS | WASM |
|---|---|---|---|
| 2,000 rows: one update | 3.1–4.1 ms | 46–75 µs | 58–82 µs |
| 20,000 rows: one update | 67–79 ms | 51–82 µs | 55–116 µs |
| DOM writes | 3 | 3 | 3 |

- Unchanged attribute values are not written, so every output writes to the DOM only 3 times: the changed row and the count
- Static JS and WASM check and redraw only changed rows, and update the count (`items.filter(t => t.done).length`) incrementally, so nothing is proportional to the number of rows. 20,000 rows take about as long as 2,000, about 1,000× faster than the JS output

**Lists in Chrome** (10,000 rows with a class and two values each; `{#each items as t (t.id)}` in the root block; headless Chrome, median of 7 runs)

| | static JS | WASM (the module builds the rows) |
|---|---|---|
| show 10,000 rows | 46–53 ms | 30–38 ms |
| change one row | 10 µs | 6.5–7.5 µs |
| change every 10th row (1,000 rows) | 16–17 ms | 4.9–5.6 ms |
| swap two rows | 14–15 ms | 4.2–5.1 ms |
| reverse the list | 22–24 ms | 9–11 ms |
| remove every row | 11–12 ms | 2.6–3.2 ms |

**Sorting** (20,000 items sorted again in a handler; median of 5 runs)

| | JS | static JS | WASM |
|---|---|---|---|
| alternating between two integer keys and one | 2.3 ms | 2.0 ms | 0.67 ms |
| decimal keys (alternating between two unrelated orders) | 4.6 ms | 2.8 ms | 1.0 ms |
| strings: alternating `<` order and `localeCompare` order | 5.0 ms | 1.5 ms | 0.98 ms |
| strings: renaming one item, then sorting | 1.6 ms | 0.46 ms | 0.62 ms |

- Static JS and WASM extract each row's key once before sorting, instead of reading fields or the rank table on every comparison
- Sorting strings needs no rank-table lookup per comparison: ranks are integers, so it becomes a radix sort. With WASM it is about 5× faster than the JS output
- Static JS generates dedicated code per sort site with the comparison function inlined (a shared function taking comparison functions defeats call optimization). Radix sorting by keys uses one shared function
- The fourth row is an example of a nearly sorted array. Radix sorting takes work proportional to the number of items regardless of order. Ranking the new name takes one insertion into the rank table

### Current limitations

- Props, values from `.wf.ts`, `$derived.heavy` and async functions stay in JS (`wingfold build --wasm` reports why)
- Arrays: arrays without an `interface` declaration, structs containing arrays or structs, `map` without a declared type, `localeCompare` with locales or options, sorting inside callbacks, and `reduce` that refers to an outer accumulator stay in JS
- Row views are used when the engine's array is passed to `{#each}` as it is and the key has the form `t.field`. Otherwise (`{#each tasks.filter(...) as t}` and the like), rows are converted to JS objects before rendering
- Concatenating changing strings (`name + "!"` and the like) and string methods such as `.length` stay in JS
- WASM renders the root block's bindings and builds the root block's `{#if}` and `{#each}` whose content qualifies (see "Blocks the module builds"). Inside other blocks, JS reads WASM values and renders
- Lists the module builds go in several batches; other updates hold up to 4,096 DOM commands

### Choosing the output

| Option | How the numeric part runs | When |
|---|---|---|
| none (default), `--auto` | **chosen per component**: components with heavy computation use WebAssembly, components with lists of records (`interface`) use static JS (an order fixed at compile time), the rest JS with run-time dependency tracking | almost always |
| `--static-js` | all JS (in an order fixed at compile time) | when no `.wasm` should be shipped |
| `--wasm` | all WebAssembly | screens with heavy computation or many instances |
| `--dynamic-js` | run-time dependency tracking | a baseline for comparison, isolating bugs |

**When "JS with run-time dependency tracking" is chosen automatically**: a component that keeps no array of records in an engine (a few values: a compiled engine would save about a microsecond per update for about ten times the code), and a component where a `<script>` function that could not move to WASM changes an array's values (for example, a list that does `rows[i].label = …` or `rows = rows.concat(…)` in JS). With WASM and static JS the array's contents live on the engine side, so changing them from JS means taking the whole array out and writing it back. `wingfold build` gives the reason, like "auto → JS with run-time dependency tracking (update(), which runs in JS, changes the array rows; …)".

- However many times JS changes the array in the same handler, taking out and writing back happen once (with `--static-js` or `--wasm`). Reading another engine value or calling a WASM function before the write-back writes it back first

**When WASM is chosen automatically** (only where WASM is clearly faster):

- sorting arrays (`toSorted`, `[...arr].sort`, `arr.sort` in handlers): 2–3× faster
- derived values that walk an array every time (filtered arrays, decimal sums and others that cannot be kept incrementally): work proportional to the data runs every time
- chains of 32 or more derived values

**Components can decide for themselves**: `<script lang="ts" engine="wasm">` is WASM regardless of the automatic choice; `engine="js"` is static JS. The size of the data is unknown at compile time (neither arrays passed as props nor arrays filled by `fetch` say how many items they will hold), so when you know "this list will have tens of thousands of items" or "this sort has only 10", say so in the component. `--wasm` and `--static-js` of `wingfold build` take precedence over this (making everything one or the other).

Aggregates that can be kept incrementally (`length`, counts, integer sums, maxima and the like) and small updates run equally fast with static JS and WASM, so they stay in JS (no round trip to fetch a `.wasm`). `wingfold build` gives the reason per component, like "auto → WASM (sorts an array)". In the samples, 5 of 11 components (Board, Ledger, Roster, Sorter, Tasks) become WASM.

**In development**, pages with the debug panel (`wingfold kit dev`, `wingfold build --dev`, `@wingfold/vite` with `devtools: true`) say so (in the console once per component, and next to the component in the panel as "few items") when WASM was picked for a sort or a pass over an array but its largest array has fewer than 100 items after a few updates. With so few items WASM saves at most about 0.02 ms per update. Set `engine="js"` to go without the `.wasm`, or `engine="wasm"` to keep it without the message.

**Why** (measured; medians of 3–6 runs in jsdom and 7 in Chrome):

| | static JS | WASM |
|---|---|---|
| small updates (changing one row of 2,000 or 20,000) | 47–78 µs | 43–68 µs (the same) |
| a derived value walking a 20,000-item array every time | about 72 µs | about 57 µs (about 1.25×) |
| updating 300 chained derived values | 56 µs | 36–47 µs (about 1.2–1.5×) |
| sorting 20,000 items | 1.5–2.8 ms | 0.67–1.0 ms (2–3×) |
| framework memory per instance | 3.48 KB | 2.75 KB (21% less) |
| output size (the 17 components of `examples/`, brotli; `node e2e/bench/cost.mjs` on the 2026-12-22 sources) | 48.1 KB | 34.9 KB (JS 10.5 KB + .wasm 24.3 KB) |
| first view (Chrome, a simulated 40 ms round trip, 9 components) | 286 ms | 351 ms (326 ms with preloading, 280 ms embedded) |

- WASM's only weakness is the first load: the `.wasm` is fetched after the component's JS starts, one round trip later. Compiling itself is fast (under 1 ms per module in Chrome and Node)
- The output is actually smaller with WASM (static JS writes the computation out as JS). Embedding (`--wasm-load embed`) saves the round trip but is larger, 36.6 KB
- Hence the default: "WASM only for components it speeds up, JS without a round trip for the rest", and **Kit preloads the `.wasm`** to remove the round trip (below)
- Benchmarks: `e2e/bench/run.mjs` (update speed, memory), `e2e/bench/cost.mjs` (output size, compile time)

**Preloading `.wasm` in Kit**: Kit's client build also chooses per component and writes each WASM component's `.wasm` next to its JS. The page's `<head>` lists the `.wasm` files the page (layouts included) uses as `<link rel="preload" as="fetch" type="application/wasm" crossorigin>`, so they download alongside the JS. On navigation the router adds the preloads together with loading the modules (each once). With a simulated 40 ms round trip in Chrome, the `.wasm` arrived at 103 ms with preloading, before the page's JS (123 ms), and at 253 ms without.

## Documentation for AI assistants

| File | Audience | Contents |
|---|---|---|
| `llms.txt` | entry point | a table of contents in the [llmstxt.org](https://llmstxt.org) format |
| `llms-full.txt` | AI writing apps with Wingfold | rules, components, runes, templates, **differences from Svelte**, all of Kit, common mistakes, error codes |
| `docs/ai/skills/wingfold-kit/` (and `docs/ai/wingfold-kit.skill`) | agents | a skill: the steps (write → `wingfold check --json` → fix → `wingfold kit build`), rules and common fixes, with a copy of `llms-full.txt` as its reference |
| `CONTRIBUTING.md` | people and AI developing Wingfold itself | layout, commands, conventions, pitfalls that actually happened |

- `e2e/ai-docs.test.mjs` keeps the documents honest: the `check:` examples of `llms-full.txt` (15 files) are assembled into one app and pass `wingfold kit build` and `wingfold check --types --json` with 0 errors; each `wrong:` example produces its error; everything in the left column of the "Differences from Svelte" table is an error with a fix; the links in `llms.txt` exist; the skill's copy is identical
- After editing `llms-full.txt`, run `node scripts/sync-ai-docs.mjs` (copies it into the skill and rebuilds the `.skill`)

## Converting Vue and React components (`wingfold convert`)

Rewrites Vue SFCs (`.vue`) and React function components (`.jsx`, `.tsx`) as Wingfold components (`.wf`). It is **a one-time conversion**: the result becomes your app's own code (later versions of the original library are not followed, as with shadcn/ui). It is part of the `wingfold` command (written in Rust; no Node.js or extra packages needed).

```sh
wingfold convert src/components --out app/lib/converted  # a whole folder (without --out, next to the originals)
wingfold convert Button.vue Card.tsx --json              # results in the shape of wingfold check --json
```

- After writing, it formats with `wingfold fmt` and checks with `wingfold check` (in the same process), and reports the conversion together with the check results (exit code 1 on errors)
- Speed: about 0.01 s per file, about 0.3 s for 700 files (formatting and checking included)
- What cannot be converted is reported with its place and a fix:
  - **WF701 (warning)**: converted to something close but not identical; check it (e.g. `watch` → `$effect`)
  - **WF702 (error)**: cannot convert; left as a TODO comment (e.g. render functions, custom directives, `v-html`, class components, custom hooks)
  - **WF703 (warning)**: CSS (scss, CSS modules, `:deep()`, imports of CSS files)
  - **WF704 (warning)**: imports with no Wingfold counterpart (vue-router, pinia, react-query, …)
- Pass the `--json` output to an AI agent to have it fix the rest

**Vue** (`<script setup>`, and the basics of the Options API: `props`, `emits`, `data`, `computed`, `methods`, `watch`, `mounted`, `unmounted`)

| Vue | Wingfold |
|---|---|
| `defineProps` / `withDefaults` / destructuring defaults | `let { a, b = 1 }: { … } = $props()` |
| `defineEmits` and `emit("change", v)` | a callback prop `onchange` and `onchange?.(v)` |
| `defineModel()` | a `modelValue` prop and `onupdatemodelvalue` |
| `ref` / `reactive` (`.value` removed) | `$state` |
| `computed` | `$derived` |
| `watchEffect` | `$effect` |
| `watch(src, cb)` | `$effect` that skips its first run (WF701) |
| `onMounted` / `onUnmounted` | `$effect` (WF701) / `$effect` returning a cleanup |
| `provide` / `inject` | `$context.set` / `$context.get` |
| `{{ x }}`, `v-if` / `v-else-if` / `v-else`, `v-for` | `{x}`, `{#if}`, `{#each … (key)}` |
| `:attr`, `v-bind="obj"`, `@click` (modifiers such as `.prevent` go into code) | `attr={…}`, `{...obj}`, `onclick={…}` |
| `v-model` (elements) / `v-model` on components | `bind:value`, `bind:checked` / a prop and a callback |
| `:class="{ a: x }"`, `:style="{ … }"`, `v-show` | `class:a={x}`, `style="…"`, toggling `display` |
| `<slot name="x" :item="i">`, `<template #x="{ item }">` | `{@render x?.({ item: i })}`, a top-level `{#snippet}` passed as a prop |
| `ref="el"` | `bind:this={el}` |
| `<style scoped>` (`:deep()` becomes `:global()`) | `<style>` |

**React** (function components, within a limited range)

| React | Wingfold |
|---|---|
| component parameters (destructuring, `props.x`) | `$props()` |
| `useState` with `setX(v)` / `setX(p => …)` | `$state` with `x = v` / `x = …` |
| `useReducer` | `$state` and a dispatch function |
| `useMemo` / `useCallback` | `$derived` / a plain function |
| values computed from state or props (`const total = …`) | `$derived` |
| `useRef` on an element / otherwise | `$state` and `bind:this` / a `{ current }` box |
| `useEffect` / `useLayoutEffect` | `$effect` (WF701 when the dependencies behave differently) |
| `useContext` / `<Ctx.Provider value>` | `$context.get` / `$context.set` |
| early `return` | `{#if}{:else}` |
| `cond && <X/>`, `c ? <A/> : <B/>`, `list.map(x => <li key>)` | `{#if}`, `{#each … (key)}` |
| `className`, `htmlFor`, `onClick`, `style={{ fontSize: 12 }}` | `class`, `for`, `onclick`, `style="font-size: 12px"` |
| `value` with `onChange={e => setX(e.target.value)}` | `bind:value={x}` |
| `{children}`, props typed `ReactNode` | `{@render children?.()}` |
| props that take JSX (`icon={<I/>}`), render props | a top-level `{#snippet}` passed as a prop |
| types such as `React.ReactNode` and `React.FormEvent` | types such as `Snippet` and `Event` |

Not converted: class components, custom hooks (turn them into functions in a `.wf.ts`), HOCs, `forwardRef` refs, `cloneElement` and `Children`, portals, `dangerouslySetInnerHTML`, variables holding JSX, CSS-in-JS.

## Using other frameworks' libraries (npm, islands, headless)

Components and libraries `wingfold convert` cannot rewrite can be used as they are.

**npm packages in the browser**: what browser code (components, `.wf.ts`, `.ts`) imports with `import … from "package"` is copied by `wingfold kit build` from `node_modules` to `/_wf/npm/…`, and the import is rewritten to that URL (`crates/wingfold_kit/src/npm.rs`).

- Files are placed as they are, not bundled. Like other files, they are minified, compressed and given hashed names (cached for a year)
- Resolution follows Node: `exports` (conditions `browser`, `import`, `module`, `default` and `production` / `development`; the first match in the order written), otherwise `browser`, `module`, `main`
- ES modules stay as they are. CommonJS (React and the like) is wrapped as an ES module: names exported with `exports.x = …` and the like become named exports, and `export default` is `module.exports`
- `process.env.NODE_ENV` is replaced with `"production"` (`"development"` under `wingfold kit dev`), and `require`s on the side of an `if` that is never taken are not loaded (only React's production build goes in)
- Server code keeps loading packages from `node_modules` directly through Node and the like

**Islands (React and Vue components inside Wingfold components)**: `@wingfold/runtime/react` and `@wingfold/runtime/vue`. Called inside `$effect`, they render again with new props whenever a value read there changes (state inside React or Vue is kept), and clean up when the Wingfold component goes away. Rendered only in the browser (the server sends an empty element).

```svelte
<script lang="ts">
  import { react } from "@wingfold/runtime/react";
  import Chart from "./Chart.tsx";            // the app's own .tsx / .jsx, or components from npm

  let { points } = $props();
  let picked = $state(0);
  let el = $state<HTMLElement | null>(null);
  $effect(() => react(el, Chart, { points, onPick: (n: number) => (picked = n) }));
</script>

<div bind:this={el}></div>
```

- `wingfold kit build` transforms the JSX of the app's `.tsx` and `.jsx` (React's automatic runtime, `react/jsx-runtime`). `.vue` files are not made into islands; rewrite them with `wingfold convert` (`@wingfold/runtime/vue` is for prebuilt Vue components)
- Pages with islands also load React (about 60 KB with brotli) or Vue (about 40 KB). A bridge until everything is rewritten

**Headless libraries**: libraries with state and logic but no rendering (such as `@tanstack/table-core` of TanStack Table) work from Wingfold's `$state`. `@wingfold/runtime/table` connects TanStack Table. Options are read through their getters, so markup that reads the table renders again when `rows` or `state` change. It renders on the server too (the table is in the first HTML).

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

- Needs `npm i react react-dom`, `npm i vue` or `npm i @tanstack/table-core` (only what you use). Types work with `@types/react` and the like installed
- A Rust server renders table components too, up to the first HTML (headers, rows, cells, the initial sorting, pages and hidden columns; column groups and a first state with filters are WF601). Current limitation: `wingfold kit dev` places npm files again on every save (60–80 ms for the whole build in the island and table examples)

## Comparison with other frameworks

The set in `compare/` builds apps with the same spec in each framework and measures them (2-core VM, Chrome 158, Node 22.23, Bun 1.4; the benchmark set and results are in `compare/`).

| | Wingfold | Main alternatives |
|---|---|---|
| server rendering throughput (a 30-item page, req/s) | **7,508** | SvelteKit 1,084 · Nuxt 345 · Next.js 162 |
| JS loaded on the home page (brotli) | **9.4 KB** | SvelteKit 32.8 · Nuxt 68.7 · Next.js 116.7 KB |
| time until the page is interactive (4× CPU slowdown) | **279 ms** | SvelteKit 415 · Nuxt 442 · Next.js 852 ms |
| API (Node, GET /json and POST /echo, req/s) | 109,264 · **87,125** | Hono 108,414 · 75,942, Elysia 106,594 · 59,542, Express 25,248 · 21,378 |
| UI JS (brotli) | **4.5 KB** | Svelte 14.6 · Solid 21.3 · Vue 23.2 · React 57.8 KB |
| UI update speed (vs. vanilla JS, geometric mean of 9 operations) | **1.20×** | Solid 1.26 · Svelte 1.40 · Vue 2.07 · React 2.20 |

- The geometric mean is sensitive to the ratio for "select a row" (0.1 ms with vanilla JS). Over the other 8 operations: Wingfold 1.12×, Solid 1.13×, Svelte 1.13×
- For this component the automatic choice picks JS with run-time tracking; forcing static JS or WASM gives about the same time (1.25× and 1.30×)
- Remaining gap: no run-time image conversion (external images or expression `src`)
- The API row: a 4-core Linux aarch64 VM, Node 22.24, the server on one core and oha on another, the median of 3 runs (2026-12-20; `compare/server/results/server-2026-12-20.json`). The other rows are from the 2-core VM above
- To reproduce: `compare/ui` (`npm install && npm run build && npm run bench`), `compare/fullstack` (`npm install` in each directory, then `node run.mjs`), `compare/server` (`npm install && node run.mjs`). Load is generated with [oha](https://github.com/hatoo/oha) (on the PATH, or point `OHA` to it; Chrome is found by itself, or set `CHROME_BIN`)

## The Rust server

The server side of Wingfold Kit (`load`, APIs, server rendering) can be written in Rust. What runs in the browser (components' JS and WebAssembly, the router, hydration) is the same as with TypeScript. The TypeScript server (Node, Bun, Deno, Workers, Vercel, Netlify) stays available; Rust is another choice. One app does not mix them (having both `+page.ts` and `+page.rs` stops the build).

An app is a normal Cargo project whose `build.rs` calls the Wingfold compiler (`wingfold_build`). Neither the `wingfold` command nor npm is needed: `cargo build` makes one binary (client files included). See `examples/kit-app-rs`.

```sh
wingfold create my-app --rust       # Cargo.toml, build.rs, src/main.rs, Dockerfile, sample pages and API, AGENTS.md
wingfold create my-app --shuttle    # for Shuttle (#[shuttle_runtime::main]; deploy with shuttle deploy)
cd my-app && cargo run              # http://localhost:3000
wingfold kit dev app                # rebuilds with cargo on change, swaps the server and reloads the page (about 1 s)
```

The crates come from crates.io, in the same version as the `wingfold` command. Another source: `--wingfold-version <version>`, `--wingfold-git <url>` (or the `WF_GIT` environment variable), or `--wingfold-path <dir>` for a local checkout. For a database, `--db sqlite`, `--db postgres` or `--db mysql` (see "With a database" above).

```rust
// build.rs
fn main() {
    wingfold_build::app("app").title("My app").build();
}

// src/main.rs
wingfold_server::include_app!(); // the code build.rs generated (app() and the route modules)

#[tokio::main]
async fn main() -> std::io::Result<()> {
    wingfold_server::serve(app()).await // listens on PORT (default 3000); for an axum Router, wingfold_server::router(app())
}
```

A page is `+page.wf` and `+page.rs`. Just write functions with fixed names (`load`, `title`, `meta`); no macros.

```rust
// app/routes/users/[id]/+page.rs
use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Data { pub id: i32, pub name: String }

pub async fn load(ctx: &mut Ctx) -> Result<Data> {
    let id: i32 = ctx.param("id")?; // 404 if not a number
    let u = crate::db::user(id).await.ok_or_else(|| error(404, "No such user"))?;
    Ok(Data { id: u.id, name: u.name.clone() })
}

pub fn title(data: &Data) -> String { data.name.clone() }
```

```svelte
<!-- app/routes/users/[id]/+page.wf -->
<script lang="ts">
  import type { Data } from "./$types"   // generated by build.rs from the Rust structs
  let { data }: { data: Data } = $props()
</script>

<h1>{data.name}</h1>
```

- **Types**: `build.rs` reads the structs of `+page.rs` and `+layout.rs` with syn and writes the folder's `$types.ts` (`Data` of `+layout.rs` is `LayoutData`). `#[serde(rename_all, rename, skip)]` are honored. Components that use the `$types` types receive the Rust structs as they are (no JSON in between). Types written as `{ … }` in the component work too (then the data goes through JSON into the component's structs)
- **APIs**: `get`, `post`, `put`, `patch`, `delete` in `+server.rs`. Arguments are `&mut Ctx`, `Query<T>`, `Json<T>`, `Form<T>`, `Path<T>` in any order. Return a string, `Json(…)`, `()` (204), a `Reply`, or a `Result` of them. Invalid input gets 400 (the same `{ "error": "invalid", "where", "issues": [{ "path", "message" }] }` as with TypeScript)
- **The typed client**: `app/$api.ts` is generated too, from the argument and return types of `+server.rs`. It is used the same way as with TypeScript (`api("/api/hello").GET({ query: { name: "Wingfold" } })`; tsc stops on mismatched types)
- **Form actions**: `pub mod actions { pub fn default(ctx: &mut Ctx, Form(f): Form<Signup>) -> Result<Welcome> … }` in `+page.rs`. `?/login` for named actions. The value returned goes into the page's `form`; `fail(409, v)` answers with that status, `redirect` with 303. Submitting without a reload works as with TypeScript
- **Validation**: fields that do not match the type (serde) all get a message, not just the first, with 400 (shown on the page through `form.errors` and `form.values`; an enum gives its choices, `#[serde(default)]` allows omission, `wingfold_server::checkbox` reads checkboxes). Rules types cannot express are added with `Issues` (`v.check(ok, "name", "Enter 2–20 characters") … v.done()?`)
- **Hooks and middleware**: `pub async fn handle(ctx: &mut Ctx, next: Next) -> Result<Reply>` in `app/hooks.rs` and `+middleware.rs`. Write before and after `next.run(ctx).await`. Per-request values with `ctx.set_local(v)` / `ctx.local::<T>()`. Common headers with `wingfold_server::security_headers(ctx, next)`
- **Typed environment variables**: an `Env` struct is made from `"env"` in `app/wf.json` (written as with TypeScript) and checked at start (`crate::env().NAME`; wrong values stop it with the reasons). `public` values are fixed at build time, the same as `app/$env.ts` in the browser
- **Errors and redirects**: `Err(error(404, "…"))`, `Err(redirect(303, "/"))`, usable with `?`. Other errors become 500 (details only in the server log). The error page (`+error.wf`) appears inside the layouts
- **Cookies and headers**: `ctx.cookies().get / set / delete` (HttpOnly, SameSite=Lax, and Secure except on localhost by default), `ctx.set_header`
- **Also**: layouts (`load`, `title`, `meta` in `+layout.rs`), `meta()`, `links()`, `scripts()` and `jsonld()` in `<head>` (returning `json!({ … })`), navigation data requests (`x-wf-data`), hashed client files (cached for a year, brotli and gzip), `app/static`, refusing form posts from other sites (CSRF)

Rendering components: a component's `<script>` stays TypeScript, and only what the server needs (props, the initial values of `$state`, `$derived`, the template and the functions it calls) is translated to Rust at compile time (`crates/wingfold_rs`). For the syntax it supports, the HTML is the same as the TypeScript server's (`e2e/rs-ssr.test.mjs` compares 31 cases byte by byte). Numbers are written as in JS too (`1e21`, `-0`, `toFixed` and so on). `$context`, destructuring in `{#each}` and `{:then}`, `{...obj}` on elements and components, `Date` (formatting such as `toLocaleDateString("ja-JP")` included; the text matches JS for ja, en-US, en-GB, de, fr, es, it, pt-BR, ko, zh-CN and zh-TW), `localeCompare` and table components (`@wingfold/runtime/table`) translate as well. Syntax that cannot become Rust (`Promise`, `[...a]` in arrays, the options of `toLocaleDateString`, types imported from `.wf.ts`, …) stops the build (WF601) with the reason and a rewrite. `wingfold rs <file.wf>` shows the Rust a component becomes. `Record<string, T>` (`HashMap`) and `a && b` in conditions translate too.

Components rendered only in the browser: with `<script lang="ts" ssr="client">`, the server leaves the component's place empty and the browser renders it during hydration (for components that use `window` and other things the server lacks; their content does not reach search engines). The same with the TypeScript server.

Speed (`e2e/bench-server/run-rs.mjs`, the same 4 routes, 64 oha connections, on a 4-core Linux (aarch64) VM shared with the load generator, measured on 2026-12-20):

| Runtime | Server | / | /json | /users/42 | /page/7 | p99 of /page/7 | Peak memory |
|---|---|---:|---:|---:|---:|---:|---:|
| Node | wingfold kit (TypeScript) | 109,067 | 105,701 | 101,788 | 60,881 | 2.02 ms | 97 MB |
| Bun | wingfold kit (TypeScript) | 316,251 | 303,888 | 300,305 | 100,564 | 1.22 ms | 71 MB |
| Rust | wingfold kit (Rust) | 440,856 | 452,756 | 452,100 | 330,159 | 0.77 ms | 8 MB |

(Requests per second, the best of two runs. `/page/7` renders a 20-row list: Rust is 5.4× Node and 3.3× Bun, with about 1/12 of Node's memory. The three were measured in the same runs; the table on [Performance](/docs/performance) comes from another run, so the TypeScript numbers differ.)

Compared with other Rust servers (the same routes and content; `run-rs.mjs` measures them too if `e2e/bench-server/rs-others` has been built with `cargo build --release`):

| Server | / | /json | /users/42 | /page/7 | p99 of /page/7 |
|---|---:|---:|---:|---:|---:|
| wingfold kit (Rust) | 440,856 | 452,756 | 452,100 | 330,159 | 0.77 ms |
| axum (handwritten HTML) | 459,572 | 443,186 | 453,460 | 325,814 | 0.58 ms |
| actix-web (handwritten HTML) | 590,973 | 604,914 | 576,925 | 369,475 | 1.90 ms |
| axum + Leptos 0.8 SSR | 492,094 | 468,010 | 457,331 | 165,708 | 0.74 ms |
| axum + Dioxus 0.7 SSR | 463,509 | 465,499 | 465,756 | 105,835 | 1.19 ms |

(The same runs as the table above. For pages, Wingfold matches handwritten axum and is about 2.0× Leptos and about 3.1× Dioxus; handwritten actix-web is about 1.1× faster. Wingfold's page is larger by its hydration markers and `Link` header (3,722 bytes; the others about 2.9 KB) and goes through all of Kit, from routing and `load` to turning data into JSON. Leptos and Dioxus here only call component rendering inside axum; real apps would be slower by their router and hydration. On the earlier 2-core machine, where this page was about 70,000, `WF_RUNTIME=per-core` with the `mimalloc` feature (below) gave about 78,000, and serving it from the page cache (`pub const CACHE`) about 110,000.)

Deployment: Docker (the template's `Dockerfile` builds in a Rust image and puts the one binary in a small image), Leapcell (build command `cargo build --release`, start `./target/release/<name>`, listening on `PORT`), Shuttle (the `--shuttle` template; the Wingfold build runs inside `build.rs`, so Shuttle's plain `cargo build` works), or a VPS (copy the binary and run it). The Shuttle template has been checked to compile (not deployed yet).

Runtime: the server uses tokio's multi-threaded runtime by default. `WF_RUNTIME=per-core` starts one single-threaded runtime per core instead (`WF_THREADS` sets how many; the number of cores by default), each accepting its own connections (SO_REUSEPORT on Unix, one shared socket elsewhere). Nothing else changes: the same code, `cargo run` and `wingfold kit dev`. It can raise the requests per second, but a busy thread is not helped by the others, so the slowest responses get slower (on the earlier 2-core machine: `/` about +8%, `/page/7` about +2%, p99 of `/page/7` 2.6 → 3.8 ms). Code that blocks a thread (`std::thread::sleep`, long computations) holds up every connection on that thread, as it does a worker with the default runtime: move it to `tokio::task::spawn_blocking` (`block_in_place` panics on a single-threaded runtime).

Memory allocator: `wingfold_server = { …, features = ["mimalloc"] }` in the app's Cargo.toml makes mimalloc the program's allocator (the template's Cargo.toml has the line as a comment). Pages get a few to about 10% more requests per second (on the earlier 2-core machine: `/page/7` +3% with 64 connections, +10% on one core, about +18% together with `WF_RUNTIME=per-core`); the other routes stay about the same. The memory stays the same too: it is built without transparent huge pages, which would about double it on Linux for no speed. It needs a C compiler at build time. An app that sets a `#[global_allocator]` of its own leaves the feature off.

### With TypeScript Kit (pages in TypeScript, the API in Rust)

Pages and server rendering can stay with TypeScript Kit while the API runs on a Rust server. Two servers run, and Kit sends requests for `/api` on to the Rust server. No component is translated to Rust, so the limits of Rust server rendering (WF601) do not apply.

```json
// web/app/wf.json (TypeScript Kit)
{
  "env": { "API_URL": { "type": "url", "default": "http://localhost:4000" } },
  "proxy": { "/api": "API_URL" }
}
```

```rust
// api/build.rs (the Rust server; start it with PORT=4000)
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

- `"proxy"`: under a prefix, requests the Kit app has no route for go on to the given server as they are: path, query, body and headers, plus `x-forwarded-host`, `x-forwarded-proto` and `x-forwarded-for`. Kit's own routes (`+server.ts`, …) come first. The value is the name of a variable in `"env"` (not public) or an `http://…` URL
- Form posts from other sites are refused (403) by Kit before they are sent. Those that pass go on with `sec-fetch-site: same-origin`, so the Rust server's CSRF check passes too
- When the target does not answer: 502
- `api_client`: the typed client made from the Rust `+server.rs` files (the same as `app/$api.ts`) is also written into the TypeScript app, again on every `cargo build` (do not edit that file). In the browser it goes through Kit's proxy; on the server (in a `load`) it calls `API_URL` directly
- Called from the server (a `load`), the browser's cookies are not sent. For APIs that need a login, call them with `fetch` and the headers they need
- While developing: start the Rust server (`PORT=4000 cargo run`) and Kit's `wingfold kit dev app`
- In production: run both servers and give Kit the Rust server's address in `API_URL`. The Rust server can stay private, reachable only from Kit

### Everything else the TypeScript server has

The features of Kit's TypeScript server are now all available with Rust too. The APIs follow Rust conventions, but the formats (cookies, how streaming is sent, how `wf.json` is written) are the same as with TypeScript.

- **Sessions**: `Sessions<T>` keeps the session in an encrypted cookie, in the same format as `session()` of `@wingfold/kit` (AES-256-GCM and HKDF-SHA256), so cookies made by the TypeScript server can be read by Rust and the other way round. Operations: `read`, `require` (401 if absent), `require_or_redirect`, `set`, `touch`, `destroy`

  Several secrets can be listed (`with_secrets`), so old cookies keep working while rotating. For passwords there are `hash_password` and `verify_password` (PBKDF2, in the same format as `hashPassword` of the TypeScript server).
  ```rust
  pub static AUTH: LazyLock<Sessions<User>> = LazyLock::new(|| Sessions::new(&crate::env().SESSION_SECRET));
  // log in: AUTH.set(ctx, &user)?;   the current user: AUTH.require(ctx)?;   log out: AUTH.destroy(ctx);
  ```
- **Streaming**: a field of `Data` made a `Defer<T>` lets the page go first and sends the value when ready. Create it with `Defer::new(async move { … })`
  - The component uses `{#await data.posts}` as with TypeScript; the server renders the pending part
  - Values flow after the page as `<script>`s
  - Navigation data requests get them line by line as NDJSON
  - Returning `Err(error(503, "…"))` shows up on the failure side (`{:catch}`)
  - In `$types.ts`, the type is `Promise<T>`
- **Page caching**: write `pub const CACHE: Cache = Cache { max_age: 60, stale_while_revalidate: 600, vary: &[] };` in `+page.rs` or the nearest `+layout.rs`
  - Pages within their age are served from memory (`x-wf-cache: hit`)
  - Past it, during `stale_while_revalidate`, the old page is served at once and rendered again in the background
  - The rules are the same as with TypeScript: pages that read cookies are reused only for visitors without cookies, and a successful action drops the page
  - To drop pages by hand: `wingfold_server::cache::invalidate(Some("/path"))`
- **Prerendering**: pages with `pub const PRERENDER: bool = true;` are rendered once at start and served from memory after that
  - Pages with parameters such as `[id]` list the pages to render with `pub fn entries() -> Vec<Vec<(String, String)>>`
  - `<binary> --prerender <dir>` writes those pages and the client files to a folder (`about.html` and `about/__data.json`), ready for static hosting
- **i18n**: set with `"i18n": { "locales": ["en", "ja"], "default": "en" }` in `app/wf.json` and `app/i18n/<language>.json` (written as with TypeScript)
  - The language comes from the start of the path (`/ja/users/1`)
  - Components use `import { t, href, n } from "../$i18n.ts"`; plurals, number formatting and localized links come out the same in Rust rendering
  - Server code uses `ctx.t("users.posts", &[("count", 2.into())])` and `ctx.locale()`
  - `<html lang>` follows the language
- **WebSocket**: write `open(ws)`, `message(ws, m: T)` and `close(ws)` in `+socket.rs`
  - Rooms with `ws.subscribe(topic)` and `publish(topic, &v)`
  - Messages that do not match `T` get `{ "error": "invalid", "issues": [...] }` automatically
  - Connections from other sites are refused before connecting; hooks and middleware run before that too
  - `pub type Out` and `pub type Query` type `socket("/chat/:room")` in `app/$api.ts` (used the same way as with TypeScript)
- **OpenAPI**: with `"openapi": { "title", "version", "docs": "/api-docs" }` in `app/wf.json`, an OpenAPI 3.1 document is made at build time from the argument and return types of `+server.rs`
  - `///` comments become descriptions
  - Structs in `src/` (such as `crate::auth::User`) are followed through `use` too
  - The document is served at `/openapi.json`, and the Swagger UI at the `docs` path
- **File uploads**: received with `ctx.multipart().await?` (`m.file("file")` and `m.field("note")`). A file has `file_name`, `content_type` and `data`
  - `Form<T>` accepts multipart submissions too
  - Submissions from other sites are refused with 403, like other forms
- **Commands and schedules**: `app/commands/cleanup.rs` with `pub async fn run(cmd: Command, args: Args) -> Result<()>` (both arguments optional), `pub const DESCRIPTION` and `pub const SCHEDULE`
  ```rust
  use wingfold_server::prelude::*;

  pub const DESCRIPTION: &str = "Delete old sessions";
  pub const SCHEDULE: &str = "0 3 * * *";

  #[derive(Deserialize)]
  pub struct Args {
      /// Older than this many days
      #[serde(default = "month")]
      days: u32,
      dry_run: bool, // --dry-run; false when left out
  }
  fn month() -> u32 { 30 }

  pub async fn run(cmd: Command, args: Args) -> Result<()> { … }
  ```
  - They are in the app's binary: `my-app run` (the list), `my-app run cleanup --days 7`, `my-app cron` (runs the scheduled ones; start only one). `cargo run -- run cleanup` or `wingfold kit run app cleanup` while developing
  - Names, arguments, exit codes, schedules and `"timezone"` are the same as with TypeScript. `Option<T>` and `Vec<T>` may be left out, and `///` comments show in `--help`. For checks of your own, use `Issues`
  - `cmd.stopped().await` and `cmd.is_stopped()` tell of Ctrl+C and SIGTERM; `cmd.scheduled_at` is the time it was due
  - `wingfold_server::serve(app())` handles these arguments. If your `main` serves the router itself, call `wingfold_server::command(&app).await` before it
  - A timezone other than UTC needs the system's timezone database (the `tzdata` package in small container images)
- **Testing helpers**: `wingfold_server::test::TestApp::new(app())` runs real routes without starting a server
  - `get` and `data` (data requests)
  - `post_json` and `post_form`
  - `delete` and `request`
  - `run` (a command: `t.run("cleanup", json!({ "days": 1 })).await`)
  - Cookies are kept and sent with the next requests
  - Replies are inspected with `.status`, `.text()`, `.json()`, `.header()` and `.props()` (the props passed to the page)
  - The template has `src/tests.rs`, so `cargo test` works right away

`examples/kit-app-rs` shows them together with typed environment variables: login (`/api/login`, `/api/me`), streaming posts on `/users/[id]`, caching on `/stats`, prerendering `/about`, English under `/en`, chat on `/chat/[room]`, `/api/upload`, `/api-docs`, and the tests in `src/tests.rs`.

Not there yet: actual deployment to Shuttle and Leapcell (the templates exist). `Promise` inside components translates only as `{#await}` receiving a `Defer` value.
