// Rendered once at build time: dist/client/about.html (and about/__data.json).
export const prerender = true;

export function load() {
  return {
    what: "a page made at build time",
    // Awaited before rendering: the file has the value, not a pending block.
    note: new Promise<string>((resolve) => setTimeout(() => resolve("a value written after waiting"), 10)),
  };
}

export function title() {
  return "About this app | Wingfold demo";
}
