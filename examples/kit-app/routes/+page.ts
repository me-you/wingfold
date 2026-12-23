import type { Ctx } from "@wingfold/kit";

export interface Home {
  title: string;
  users: { id: number; name: string }[];
}

export function load(_ctx: Ctx): Home {
  return { title: "Users <list>", users: [{ id: 1, name: "Ada" }, { id: 2, name: "Linus & Grace" }] };
}

export function title({ data }: { data: Home }) {
  return `${data.users.length} people | Wingfold demo`;
}
