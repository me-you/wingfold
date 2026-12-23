// @wingfold/runtime/spa/testing: the route components see, without a router.
//
//   import { mount, flush } from "@wingfold/runtime";
//   import { setRoute, peekRoute } from "@wingfold/runtime/spa/testing";
//
//   setRoute({ path: "/users/7", params: { id: "7" }, pattern: "/users/:id" });
//   mount(NavLink, target, { href: "/users/7", label: "User 7" });
//
// For tests and tools that show a component on its own (a UI catalog). Apps
// have no use for it: `createRouter` sets the route.

import { flush, get, set, untrack } from "./index.ts";
import { _route, type RouteInfo } from "./spa.ts";

/**
 * Sets what `route()` and `isActive()` return while no router is mounted;
 * components showing the route update at once. Left out: no parameters, no
 * query, no hash, no pattern. Throws when a router is mounted: use `navigate`.
 */
export function setRoute(info: Partial<RouteInfo> & { path: string }): void {
  if (_route.mounted()) throw new Error("setRoute: a router is mounted; use navigate()");
  set(_route.current, { params: {}, query: {}, hash: "", pattern: null, ...info });
  flush();
}

/** The route shown now, without making the caller depend on it. */
export function peekRoute(): RouteInfo {
  return untrack(() => get(_route.current));
}
