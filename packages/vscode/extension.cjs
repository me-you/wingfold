// Starts the Wingfold language server for .wf files (and .ts files next to them).
//
// The server runs in VS Code's own Node.js: in the .vsix it is dist/server.cjs
// next to this file; in the repository, packages/lsp/dist/server.js.
const fs = require("node:fs");
const path = require("node:path");
const vscode = require("vscode");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");

let client;

function serverPath(context, config) {
  const set = config.get("serverPath");
  if (set) return set;
  const bundled = path.join(context.extensionPath, "dist", "server.cjs");
  return fs.existsSync(bundled) ? bundled : path.join(context.extensionPath, "..", "lsp", "dist", "server.js");
}

/** How the server is started: with a Node.js of your own if set, else VS Code's. */
function serverOptions(context, config) {
  const server = serverPath(context, config);
  const nodePath = config.get("nodePath");
  return nodePath ? { command: nodePath, args: [server], transport: TransportKind.stdio } : { module: server, transport: TransportKind.stdio };
}

function activate(context) {
  const config = vscode.workspace.getConfiguration("wingfold");
  const run = serverOptions(context, config);
  client = new LanguageClient(
    "wingfold",
    "Wingfold",
    { run, debug: run },
    {
      documentSelector: [{ scheme: "file", language: "wf" }, { scheme: "file", language: "typescript" }],
      initializationOptions: { wfPath: config.get("path") || "wingfold" },
    },
  );
  context.subscriptions.push({ dispose: () => client && client.stop() });
  return client.start();
}

function deactivate() {
  return client && client.stop();
}

module.exports = { activate, deactivate, serverOptions };
