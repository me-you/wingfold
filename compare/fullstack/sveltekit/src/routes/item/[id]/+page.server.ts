import { error } from "@sveltejs/kit";
import { story } from "#lib/stories.ts";
export const load = ({ params }) => {
  const s = story(Number(params.id));
  if (!s) error(404, "Not found");
  return s;
};
