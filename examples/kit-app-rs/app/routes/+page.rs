use wingfold_server::prelude::*;

#[derive(Serialize)]
pub struct Data {
    pub users: Vec<Person>,
    pub total: i32,
}

#[derive(Serialize)]
pub struct Person {
    pub id: i32,
    pub name: String,
}

pub async fn load() -> Data {
    let users: Vec<Person> = crate::db::users().await.iter().map(|u| Person { id: u.id, name: u.name.into() }).collect();
    Data { total: users.len() as i32, users }
}
