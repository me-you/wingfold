//! The database (SQLx over SQLite): `crate::db::pool()` in load, actions and +server.rs.
//! DATABASE_URL (app/wf.json "env"): sqlite:local.db by default.

use std::str::FromStr;
use std::sync::OnceLock;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

static POOL: OnceLock<SqlitePool> = OnceLock::new();

/// The connections (after [`init`]).
pub fn pool() -> &'static SqlitePool {
    POOL.get().expect("db::init has not run yet (call it in main)")
}

/// Opens the database (made when missing) and applies db/migrations (embedded in the binary).
pub async fn init(url: &str) -> Result<(), sqlx::Error> {
    let options = SqliteConnectOptions::from_str(url)?.create_if_missing(true);
    // An in-memory database lives in one connection.
    let max = if url.contains(":memory:") { 1 } else { 5 };
    let pool = SqlitePoolOptions::new().max_connections(max).connect_with(options).await?;
    sqlx::migrate!("db/migrations").run(&pool).await?;
    let _ = POOL.set(pool);
    Ok(())
}

/// A database error as a 500 (the details go to the log, not to the page).
pub fn error(e: sqlx::Error) -> wingfold_server::Error {
    eprintln!("database: {e}");
    wingfold_server::error(500, "A database error occurred")
}
