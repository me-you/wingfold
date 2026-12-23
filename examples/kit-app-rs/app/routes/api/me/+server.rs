use crate::auth::{User, AUTH};
use wingfold_server::prelude::*;

/// GET /api/me: who is signed in (401 if nobody).
pub fn get(ctx: &mut Ctx) -> Result<Json<User>> {
    Ok(Json(AUTH.require(ctx)?))
}
