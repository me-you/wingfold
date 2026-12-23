// Types of `.wf` imports in TypeScript: `"types": ["@wingfold/runtime/env", "@wingfold/vite/client"]`.
// A component with a `Name.d.wf.ts` next to it (`wingfold check --emit-dts`) has its own props' types instead.
declare module "*.wf" {
  const component: import("@wingfold/runtime").Component;
  export default component;
}
