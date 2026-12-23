import type { Ctx, PageCache } from "@wingfold/kit";

// Rendered at most once a second; for 10 seconds more the kept page is
// served while it is rendered again (stale-while-revalidate).
export const cache: PageCache = { maxAge: 1, staleWhileRevalidate: 10 };

let renders = 0;

export function load(_ctx: Ctx) {
  return { renders: ++renders };
}

// A form action that went through drops this page from the cache.
export const actions = {
  default() {
    return { ok: true };
  },
};
