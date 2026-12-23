import { type Infer, v } from "@wingfold/kit";

export const NewTodo = v.object({
  title: v.string({ min: 1, max: 50 }),
  priority: v.enum(["low", "normal", "high"]).default("normal"),
  tags: v.array(v.string({ max: 10 }), { max: 3 }).optional(),
});
export type NewTodo = Infer<typeof NewTodo>;

// What the endpoints return (for the OpenAPI document: `response`).
export const TodoOut = v.object({
  ...NewTodo.shape,
  id: v.int(),
  done: v.boolean(),
  owner: v.string(),
  created: v.custom((x): x is string => typeof x === "string", "Not a date and time", { type: "string", format: "date-time" }),
});

export interface Todo extends NewTodo {
  id: number;
  done: boolean;
  owner: string;
  created: Date;
}

// Kept in memory: a demo, not a database.
export const todos: Todo[] = [{ id: 1, title: "Buy milk", priority: "normal", done: false, owner: "Ada", created: new Date(0) }];
let next = 2;
export const nextId = () => next++;
