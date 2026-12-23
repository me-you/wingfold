// Types for .wf components and .wf.ts modules: runes, number widths and the
// helpers the type-check TS (`wingfold check --types`) is written against.
// Add this file to your tsconfig ("include" or "files") for editor support.

/** 32-bit integer: a `number` that the engine keeps as i32. */
type i32 = number;
/** 64-bit float: the default for `number`. */
type f64 = number;

declare function $state<T>(initial: T): T;
declare function $state<T = undefined>(): T | undefined;

declare const $derived: {
  <T>(value: T): T;
  /** Computed off the main thread when threads are available. */
  heavy<T>(value: T | PromiseLike<T>): T;
};

declare function $props<T = Record<string, any>>(): T;

/**
 * Runs after the component is in the document, and again when what it read
 * changes. The function it returns (if any) runs before each re-run and when
 * the component goes away. Not run on the server.
 */
declare function $effect(fn: () => void | (() => void)): void;

/** Values passed down to every component below, without props. */
declare const $context: {
  set<T>(key: unknown, value: T): T;
  get<T = unknown>(key: unknown): T | undefined;
  has(key: unknown): boolean;
};

/** A piece of markup passed around like a function: `{@render s(args)}`. */
type Snippet<Args extends unknown[] = []> = (...args: Args) => unknown;

/** A compiled component; `P` is its props. */
interface Component<P = {}> {
  (props: P): void;
  readonly __wf_props?: P;
}

declare function __wf_component<P>(): Component<P>;
declare function __wf_props<P>(component: Component<P>, props: NoInfer<P>): void;
/** `bind:this={box}` on `<tag>`: the element's type (`HTMLInputElement` for "input"). */
declare function __wf_this<K extends string>(
  tag: K,
): K extends keyof HTMLElementTagNameMap
  ? HTMLElementTagNameMap[K]
  : K extends keyof SVGElementTagNameMap
    ? SVGElementTagNameMap[K]
    : Element;
declare function __wf_event<K extends string>(
  type: K,
  handler: ((event: K extends keyof HTMLElementEventMap ? HTMLElementEventMap[K] : Event) => unknown) | null | undefined,
): void;
declare function __wf_each<T>(list: Iterable<T> | ArrayLike<T> | null | undefined): Iterable<T>;
/** `{:then value}` of `{#await p}`: what `p` resolves to (or `p` itself if it is not a promise). */
declare function __wf_value<T>(p: T): Awaited<T>;
