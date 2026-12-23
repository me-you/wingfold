// @wingfold/runtime/table: TanStack Table (@tanstack/table-core, the headless core
// every framework adapter shares) with Wingfold's $state.
//
//   import { createTable, getCoreRowModel, getSortedRowModel, flexRender } from "@wingfold/runtime/table";
//   let { rows } = $props();
//   let state = $state({});
//   const table = createTable({
//     get data() { return rows },
//     columns,
//     get state() { return state },
//     onStateChange: (u) => (state = typeof u === "function" ? u(table.getState()) : u),
//     getCoreRowModel: getCoreRowModel(),
//     getSortedRowModel: getSortedRowModel(),
//   });
//   …
//   {#each table.getRowModel().rows as row (row.id)} … {/each}
//
// The options are read through their getters every time the table reads them
// (they are never copied), so the markup that reads the table follows `rows`
// and `state` like any other $state. Works on the server too (the first HTML).

// @ts-ignore: types come from @tanstack/table-core when it is installed
import { createTable as coreCreateTable } from "@tanstack/table-core";
// @ts-ignore
export * from "@tanstack/table-core";

type Options = Record<string, unknown> & { state?: Record<string, unknown> };
interface Table {
  initialState: Record<string, unknown>;
  setOptions(updater: (old: unknown) => unknown): void;
  getState(): Record<string, unknown>;
}

/** Copies properties with their getters (never evaluating them). */
function assign(to: object, from: object): void {
  for (const k of Object.keys(from)) {
    const d = Object.getOwnPropertyDescriptor(from, k)!;
    Object.defineProperty(to, k, { ...d, enumerable: true, configurable: true });
  }
}

export function createTable(options: Options): any {
  let table: Table | undefined;
  const base: Options = {};
  assign(base, { onStateChange: () => {}, renderFallbackValue: null });
  assign(base, options);
  // TanStack merges its defaults (onSortingChange, …) with ours here: keep the getters.
  base.mergeOptions = (defaults: object, opts: Options) => {
    const out: Options = {};
    assign(out, defaults);
    assign(out, opts);
    // What the app does not hold itself comes from the initial state.
    Object.defineProperty(out, "state", {
      enumerable: true,
      configurable: true,
      get: () => ({ ...table?.initialState, ...opts.state }),
    });
    return out;
  };
  table = coreCreateTable(base) as Table;
  table.setOptions(() => base);
  return table;
}

/** A column's `header` / `cell` / `footer`: a value or a function of the context. */
export function flexRender<C>(value: unknown, context: C): unknown {
  return typeof value === "function" ? value(context) : value;
}
