use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Data {
    pub items: Vec<String>,
}

pub fn load() -> Data {
    Data {
        items: vec![
            "Page: app/routes/+page.wf".into(),
            "Data: app/routes/+page.rs".into(),
            "API: app/routes/api/hello/+server.rs".into(),
        ],
    }
}
