use wingfold_server::prelude::*;

/// Around the endpoints under /api: adds itself to the trail.
pub async fn handle(ctx: &mut Ctx, next: Next) -> Result<Reply> {
    if let Some(t) = ctx.local_mut::<crate::locals::Trail>() {
        t.0.push("api");
    }
    let mut r = next.run(ctx).await;
    r.set_header("access-control-allow-origin", "*");
    Ok(r)
}
