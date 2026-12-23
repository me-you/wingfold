use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Message {
    pub message: &'static str,
}

pub fn get() -> Json<Message> {
    Json(Message { message: "Hello, World!" })
}
