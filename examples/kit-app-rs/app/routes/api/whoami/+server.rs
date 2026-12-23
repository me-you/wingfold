use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Who {
    pub visitor: String,
    pub trail: Vec<String>,
}

/// What app/hooks.rs and routes/api/+middleware.rs left for this request.
pub fn get(ctx: &mut Ctx) -> Json<Who> {
    let visitor = ctx.local::<crate::locals::Visitor>().map(|v| v.0.clone()).unwrap_or_default();
    let trail = ctx.local::<crate::locals::Trail>().map(|t| t.0.iter().map(|s| s.to_string()).collect()).unwrap_or_default();
    Json(Who { visitor, trail })
}
