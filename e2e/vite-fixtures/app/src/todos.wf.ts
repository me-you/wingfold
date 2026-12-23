export let todos = $state<string[]>([]);

export function add(title: string): void {
  todos.push(title);
}
