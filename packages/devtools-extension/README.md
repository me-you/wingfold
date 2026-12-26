# Wingfold DevTools (browser extension)

English | [日本語](README.ja.md)

Adds a "Wingfold" panel to the browser's developer tools, to see the components, state, updates and page data of a page opened with `wingfold kit dev`, or of components built with `wingfold build --dev` (Vite, a plain page, your own server). It shows the same things as the debug panel at the bottom right of the page.

## Installing (Chrome and Edge)

1. Search for "Wingfold DevTools" in the [Chrome Web Store](https://chromewebstore.google.com/) and choose "Add to Chrome". Edge installs it from the same store (allow extensions from other stores when Edge asks)
2. Open the developer tools on such a page: a "Wingfold" tab appears

With `wingfold build --dev`, the Components and Updates tabs work as with Kit, and the Page tab appears when the page uses the SPA router (`@wingfold/runtime/spa`). The Server tab is for Kit apps.

To work on the extension itself, load this folder with "Load unpacked" in `chrome://extensions` (Developer mode); there is no build step. Publishing to the store is in `CONTRIBUTING.md` under "Releasing".

## What it does

- **Components**: the tree of components (which file each comes from, the engine it runs on, how often it updated). Pick one to see its props, `$state` and `$derived`
  - Enter JSON and press Enter to change a `$state`
  - Hovering a row outlines the component on the page
  - Press "Pick on page", then click an element on the page to pick its component
  - "Show in Elements" selects the component's first element in the Elements panel
- **Working with the Elements panel**
  - Selecting an element in the Elements panel picks its component in the Wingfold panel too
  - A "Wingfold" pane in the Elements panel's sidebar shows the selected element's component (props, state, derived)
- **Updates**: a log of `$state` changes. With "Flash updates" on, updated components flash on the page
- **Page**: what the server gave the page (`params`, `data`, `layoutData`, `form`, `error`, …) and a log of the pages shown (with how long they took)
- **Server**: the requests the server received and where the time went (hooks, middleware, each `load`, actions, endpoints, rendering, cache, streamed values). Click a row for a bar chart. Works with both the TypeScript and the Rust server

## How it works

The extension injects nothing into the page. The runtime of development builds (`runtime/devtools.js`) provides `window.__wf_devtools`, which the extension reads with `chrome.devtools.inspectedWindow.eval` (it checks `version()` every 300 ms and reads `snapshot()` when it goes up). Changes go the same way (`setState`, `highlight`, `pick`, `flash`, …).

Production builds have no `window.__wf_devtools`, so the panel says the page has no Wingfold debugging information.
