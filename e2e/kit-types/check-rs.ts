// Types of the typed client of a Rust server (examples/kit-app-rs/$api.ts, written by
// wingfold_build from +server.rs): the arguments from Query / Json, the output from the return type.
import { api } from "../../examples/kit-app-rs/app/$api.ts";

type Eq<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false;
const is = <T extends true>() => {};

export async function rustCalls() {
  // GET: Query<Who> (name has #[serde(default)], so it may be left out) → Json<Hello>.
  const h = await api("/api/hello").GET({ query: { name: "Wingfold" } });
  is<Eq<typeof h.hello, string>>();
  await api("/api/hello").GET();
  // @ts-expect-error name is a string
  await api("/api/hello").GET({ query: { name: 1 } });
  // POST: Json<Who> → Result<Json<Hello>>.
  const p = await api("/api/hello").POST({ body: { name: "Grace" } });
  is<Eq<typeof p, { hello: string }>>();
  // @ts-expect-error the body is required
  await api("/api/hello").POST();
  // @ts-expect-error no such endpoint
  api("/api/nope");
}
