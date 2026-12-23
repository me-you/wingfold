use wingfold_server::prelude::*;

// Same data as ../app/data.ts.
#[derive(Serialize)]
pub struct Data {
    pub id: String,
    pub items: Vec<Item>,
}

#[derive(Serialize)]
pub struct Item {
    pub id: i32,
    pub name: String,
    pub price: i32,
}

pub fn load(ctx: &mut Ctx) -> Data {
    let items = (0..20).map(|i| Item { id: i, name: format!("Item {i} <&>"), price: i * 100 }).collect();
    Data { id: ctx.param_str("id").unwrap_or("").to_string(), items }
}
