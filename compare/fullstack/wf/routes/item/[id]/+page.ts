import { type Ctx, error } from "@wingfold/kit";
import { story } from "../../../lib/stories.ts";

export function load(ctx: Ctx) {
  const s = story(Number(ctx.params.id));
  if (!s) error(404, "Not found");
  return s;
}

export function title({ data }: { data: { story: { title: string } } }) {
  return data.story.title;
}
