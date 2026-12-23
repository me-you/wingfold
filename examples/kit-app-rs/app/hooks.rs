use crate::locals::{Trail, Visitor};
use wingfold_server::prelude::*;

/// Around every page, data and API request (not static files).
pub async fn handle(ctx: &mut Ctx, next: Next) -> Result<Reply> {
    let visitor = ctx.cookies().get("name").unwrap_or("Guest").to_string();
    ctx.set_local(Visitor(visitor));
    ctx.set_local(Trail(vec!["hooks"]));
    // Stop a request before any load runs.
    if ctx.path().starts_with("/admin") {
        return Err(error(403, "Admins only"));
    }
    // The standard security headers, then the rest; the response changed on the way out.
    let mut r = wingfold_server::security_headers(ctx, next).await?;
    r.set_header("x-handled-by", "hooks.rs");
    Ok(r)
}
