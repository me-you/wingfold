use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct User {
    pub id: String,
}

pub fn get(ctx: &mut Ctx) -> Json<User> {
    Json(User { id: ctx.param_str("id").unwrap_or("").to_string() })
}
