// What the routers tell the debug panel (devtools.js): the page shown now and each
// page shown after it. Kept apart from the routers so the panel does not pull a
// router into apps that use neither (or the other one).

/** How a page came: the first load, a link or history, a form, a refresh after a server edit. */
export type How = "load" | "navigate" | "back" | "submit" | "refresh";

/** The page shown now, as the router knows it (the Kit router fills more fields). */
export interface DevPage {
  params?: Record<string, string>;
  data?: unknown;
  layoutData?: unknown[];
  form?: unknown;
  error?: unknown;
  title?: string;
  locale?: string;
  /** The SPA router: the pattern that matched and the query string. */
  route?: string;
  query?: Record<string, string>;
}

export const dev: {
  /** Which router shows the pages (null: none, components mounted by hand). */
  router: "kit" | "spa" | null;
  page: DevPage | null;
  hook: ((p: DevPage, how: How, url: string, ms: number) => void) | null;
} = { router: null, page: null, hook: null };
