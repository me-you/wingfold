import type { Ctx } from "@wingfold/kit";

export interface Post {
  id: number;
  title: string;
}

// Promises at the top level of what load returns are not waited for: the page
// goes out with {#await} pending, and each value follows when it is ready.
export function load(ctx: Ctx) {
  const ms = Number(ctx.query.get("delay") ?? 150);
  return {
    now: "the part that comes first",
    posts: new Promise<Post[]>((resolve) =>
      setTimeout(() => resolve([{ id: 1, title: "Streaming is in" }, { id: 2, title: "{#await} works" }]), ms),
    ),
    stats: new Promise<string>((_, reject) => setTimeout(() => reject(new Error("Could not load the stats")), ms / 2)),
    // Promises deeper in the data are streamed too.
    author: { name: "Ada", followers: new Promise<number>((resolve) => setTimeout(() => resolve(1234), ms / 4)) },
  };
}

export function title() {
  return "Feed | Wingfold demo";
}
