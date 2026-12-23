// Cloudflare's module for the Worker's bindings (only there: the Workers adapter imports it).
declare module "cloudflare:workers" {
  export const env: Record<string, unknown>;
}
