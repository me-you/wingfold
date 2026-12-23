// The same four routes as ../app (the TypeScript server), with a Rust server.
wingfold_server::include_app!();

#[tokio::main]
async fn main() -> std::io::Result<()> {
    wingfold_server::serve(app()).await
}
