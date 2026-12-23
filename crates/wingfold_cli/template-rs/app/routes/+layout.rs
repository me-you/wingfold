use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Data {
    pub site: String,
}

pub fn load() -> Data {
    Data { site: crate::env().PUBLIC_SITE_NAME.clone() }
}

pub fn title(data: &Data) -> String {
    data.site.clone()
}
