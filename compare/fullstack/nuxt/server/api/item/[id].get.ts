import { story } from "../../stories";
export default defineEventHandler((event) => {
  const s = story(Number(getRouterParam(event, "id")));
  if (!s) throw createError({ statusCode: 404, statusMessage: "Not found" });
  return s;
});
