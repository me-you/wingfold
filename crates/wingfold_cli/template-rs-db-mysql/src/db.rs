//! The database (SQLx over MySQL): `crate::db::pool()` in load, actions and +server.rs.
//! DATABASE_URL (app/wf.json "env"): mysql://user:password@host:3306/database.

use std::sync::OnceLock;

use sqlx::mysql::{MySqlPool, MySqlPoolOptions};

static POOL: OnceLock<MySqlPool> = OnceLock::new();

/// The connections (after [`init`]).
pub fn pool() -> &'static MySqlPool {
    POOL.get().expect("db::init has not run yet (call it in main)")
}

/// Connects and applies db/migrations (embedded in the binary).
pub async fn init(url: &str) -> Result<(), sqlx::Error> {
    let pool = MySqlPoolOptions::new().max_connections(5).connect(url).await?;
    sqlx::migrate!("db/migrations").run(&pool).await?;
    let _ = POOL.set(pool);
    Ok(())
}

/// A database error as a 500 (the details go to the log, not to the page).
pub fn error(e: sqlx::Error) -> wingfold_server::Error {
    eprintln!("database: {e}");
    wingfold_server::error(500, "A database error occurred")
}
