mod auth;
mod db;
mod locals;
#[cfg(test)]
mod tests;

wingfold_server::include_app!();

#[tokio::main]
async fn main() -> std::io::Result<()> {
    wingfold_server::serve(app()).await
}
