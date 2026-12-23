use wingfold_server::prelude::*;

/// `/go?to=/users/1` → there (only paths of this site).
pub fn load(ctx: &mut Ctx) -> Result<()> {
    let to = ctx.query::<std::collections::HashMap<String, String>>()?.remove("to").unwrap_or_else(|| "/".into());
    if !to.starts_with('/') || to.starts_with("//") {
        return Err(error(400, "Give a path inside the site"));
    }
    Err(redirect(307, to))
}
