use wingfold_server::prelude::*;

/// Rendered once when the server starts (and by `--prerender <dir>` for a static host).
pub const PRERENDER: bool = true;

#[derive(Serialize)]
pub struct Data {
    pub at: u64,
}

pub fn load() -> Data {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    Data { at }
}

pub fn title(_: &Data) -> String {
    "About this site".into()
}
