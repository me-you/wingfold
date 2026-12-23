use crate::auth::{User, AUTH};
use wingfold_server::prelude::*;

#[derive(Deserialize)]
pub struct Login {
    pub name: String,
    pub password: String,
}

/// POST /api/login { name, password }: a session for Ada (password "pw").
pub fn post(ctx: &mut Ctx, Json(l): Json<Login>) -> Result<Json<User>> {
    if l.name != "Ada" || !wingfold_server::verify_password(&l.password, crate::db::ADA_PASSWORD_HASH) {
        return Err(error(401, "Wrong name or password"));
    }
    let user = User { id: 1, name: l.name };
    AUTH.set(ctx, &user)?;
    Ok(Json(user))
}

/// DELETE /api/login: signed out.
pub fn delete(ctx: &mut Ctx) {
    AUTH.destroy(ctx);
}
