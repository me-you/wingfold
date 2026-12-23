//! Values app/hooks.rs leaves for the rest of a request (`ctx.set_local` / `ctx.local`).

/// Who is visiting.
pub struct Visitor(pub String);

/// The hooks a request went through (each middleware adds its name).
pub struct Trail(pub Vec<&'static str>);
