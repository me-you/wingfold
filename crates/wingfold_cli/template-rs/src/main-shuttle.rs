// The routes, the components and the client files, as wingfold_build wrote them: app() (and env()).
wingfold_server::include_app!();

// Shuttle runs `cargo build` (build.rs builds the app) and serves this router.
#[shuttle_runtime::main]
async fn main() -> shuttle_axum::ShuttleAxum {
    Ok(wingfold_server::router(app()).into())
}

#[cfg(test)]
mod tests;
