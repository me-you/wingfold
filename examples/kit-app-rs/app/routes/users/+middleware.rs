use wingfold_server::prelude::*;

/// Around every request under /users (after app/hooks.rs).
pub async fn handle(ctx: &mut Ctx, next: Next) -> Result<Reply> {
    if ctx.param_str("id") == Some("999") {
        return Err(error(404, "No such user"));
    }
    let mut r = next.run(ctx).await;
    r.set_header("x-area", "users");
    Ok(r)
}
