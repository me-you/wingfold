use wingfold_server::prelude::*;

#[derive(Deserialize)]
pub struct Who {
    #[serde(default = "world")]
    pub name: String,
}

fn world() -> String {
    "world".into()
}

#[derive(Serialize)]
pub struct Hello {
    pub hello: String,
}

/// GET /api/hello?name=Wingfold → { "hello": "Wingfold" }
pub fn get(Query(q): Query<Who>) -> Result<Json<Hello>> {
    if q.name.chars().count() > 50 {
        return Err(error(400, "name is at most 50 characters"));
    }
    Ok(Json(Hello { hello: q.name }))
}
