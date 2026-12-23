// A plain module of the app: HeavyImport.wf's $derived.heavy calls this in the worker.
export function slowFib(k: number): number {
  return k < 2 ? k : slowFib(k - 1) + slowFib(k - 2)
}
export const ONE = 1
