use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Uploaded {
    pub name: String,
    pub size: usize,
    pub content_type: String,
    pub note: String,
}

/// POST /api/upload (multipart/form-data: `file` and `note`)
/// Answers what arrived (the file itself is not kept).
pub async fn post(ctx: &mut Ctx) -> Result<Json<Uploaded>> {
    let m = ctx.multipart().await?;
    let f = m.file("file").ok_or_else(|| error(400, "file is missing"))?;
    if f.data.len() > 1024 * 1024 {
        return Err(error(413, "At most 1 MB"));
    }
    Ok(Json(Uploaded { name: f.file_name.clone(), size: f.data.len(), content_type: f.content_type.clone(), note: m.field("note").unwrap_or("").to_string() }))
}
