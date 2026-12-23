//! A page backed by the database: load reads it, the actions write it.
use wingfold_server::prelude::*;

use crate::db;

#[derive(Serialize, sqlx::FromRow)]
pub struct Todo {
    pub id: i64,
    pub title: String,
    pub done: bool,
}

#[derive(Serialize)]
pub struct Data {
    pub todos: Vec<Todo>,
}

pub async fn load(ctx: &mut Ctx) -> Result<Data> {
    ctx.set_header("cache-control", "no-store");
    let todos = sqlx::query_as("SELECT id, title, done FROM todos ORDER BY id DESC")
        .fetch_all(db::pool())
        .await
        .map_err(db::error)?;
    Ok(Data { todos })
}

pub fn title() -> String {
    "To do".into()
}

#[derive(Deserialize)]
pub struct NewTodo {
    pub title: String,
}

#[derive(Deserialize)]
pub struct Id {
    pub id: i64,
}

#[derive(Serialize)]
pub struct Added {
    pub added: i64,
}

#[derive(Serialize)]
pub struct Problem {
    pub missing: bool,
}

pub mod actions {
    use super::*;

    /// <form method="post">: one todo.
    pub async fn default(Form(f): Form<NewTodo>) -> Result<Added> {
        let title = f.title.trim();
        if title.is_empty() {
            return Err(fail(400, Problem { missing: true }));
        }
        // MySQL has no RETURNING: the new id comes with the result.
        let done = sqlx::query("INSERT INTO todos (title) VALUES (?)")
            .bind(title)
            .execute(db::pool())
            .await
            .map_err(db::error)?;
        Ok(Added { added: done.last_insert_id() as i64 })
    }

    /// <button formaction="?/toggle" name="id" value={id}>
    pub async fn toggle(Form(f): Form<Id>) -> Result<()> {
        sqlx::query("UPDATE todos SET done = NOT done WHERE id = ?").bind(f.id).execute(db::pool()).await.map_err(db::error)?;
        Ok(())
    }

    pub async fn remove(Form(f): Form<Id>) -> Result<()> {
        sqlx::query("DELETE FROM todos WHERE id = ?").bind(f.id).execute(db::pool()).await.map_err(db::error)?;
        Ok(())
    }
}
