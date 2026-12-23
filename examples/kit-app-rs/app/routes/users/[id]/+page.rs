use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Data {
    pub id: i32,
    pub name: String,
    pub bio: String,
    /// From the server's own translation (`ctx.t`).
    pub posts_label: String,
    /// Sent after the page, when ready (`{#await data.posts}` shows the pending part first).
    pub posts: Defer<Vec<String>>,
}

pub async fn load(ctx: &mut Ctx) -> Result<Data> {
    let id: i32 = ctx.param("id")?; // 404 if not a number
    let u = crate::db::user(id).await.ok_or_else(|| error(404, "No such user"))?;
    let posts = Defer::new(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        if id == 2 {
            return Err(error(503, "Could not load the posts"));
        }
        Ok(vec![format!("{}'s first post", u.name), "The second".to_string()])
    });
    let posts_label = ctx.t("users.posts", &[("count", 2.into())]);
    Ok(Data { id: u.id, name: u.name.into(), bio: u.bio.into(), posts_label, posts })
}

pub fn title(data: &Data) -> String {
    format!("{}", data.name)
}

pub fn meta(data: &Data) -> Vec<(&'static str, String)> {
    vec![("description", data.bio.clone()), ("og:title", data.name.clone())]
}

pub fn jsonld(data: &Data) -> serde_json::Value {
    json!({ "@context": "https://schema.org", "@type": "Person", "identifier": data.id, "name": data.name })
}
