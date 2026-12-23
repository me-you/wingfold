// The routes, the components and the client files, as wingfold_build wrote them: app() (and env()).
wingfold_server::include_app!();

#[tokio::main]
async fn main() -> std::io::Result<()> {
    // Listens on PORT (3000 by default). For axum of your own: wingfold_server::router(app()).
    wingfold_server::serve(app()).await
}

#[cfg(test)]
mod tests;
