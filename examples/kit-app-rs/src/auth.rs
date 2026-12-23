//! Who is signed in: a session in a cookie (the same format as @wingfold/kit's session()).

use std::sync::LazyLock;
use wingfold_server::prelude::*;
use wingfold_server::Sessions;

#[derive(Serialize, Deserialize, Clone)]
pub struct User {
    pub id: i32,
    pub name: String,
}

pub static AUTH: LazyLock<Sessions<User>> =
    LazyLock::new(|| Sessions::new(&crate::env().SESSION_SECRET));
