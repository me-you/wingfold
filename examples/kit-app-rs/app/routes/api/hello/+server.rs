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
pub fn get(Query(q): Query<Who>) -> Json<Hello> {
    Json(Hello { hello: q.name })
}

/// POST /api/hello { "name": "…" }: remembered in a cookie (the layout greets the visitor).
pub async fn post(ctx: &mut Ctx, Json(body): Json<Who>) -> Result<Json<Hello>> {
    let limit = crate::env().NAME_LIMIT as usize;
    if body.name.chars().count() > limit {
        return Err(error(400, format!("A name is at most {limit} characters")));
    }
    ctx.cookies().set("name", &body.name, CookieOptions::default());
    Ok(Json(Hello { hello: body.name }))
}
