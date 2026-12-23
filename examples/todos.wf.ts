// Shared state: any component that imports these reads the same signals.
export interface Todo {
  id: i32
  title: string
  done: boolean
}

export const todos = $state<Todo[]>([])
export const remaining = $derived(todos.filter(t => !t.done).length)

export function toggle(id: i32) {
  const i = todos.findIndex(t => t.id === id)
  if (i >= 0) todos[i].done = !todos[i].done
}
