use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Data {
    pub site: String,
    pub visitor: Option<String>,
}

pub fn load(ctx: &mut Ctx) -> Data {
    let visitor = ctx.cookies().get("name").map(str::to_string);
    Data { site: crate::env().PUBLIC_SITE_NAME.clone(), visitor }
}

pub fn title(data: &Data) -> String {
    data.site.clone()
}

pub fn links(_data: &Data) -> Vec<serde_json::Value> {
    vec![json!({ "rel": "icon", "href": "/favicon.svg", "type": "image/svg+xml" })]
}
