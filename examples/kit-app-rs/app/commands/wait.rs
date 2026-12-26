use wingfold_server::prelude::*;

/// Until Ctrl+C.
pub async fn run(cmd: Command) -> Result<()> {
    println!("waiting");
    cmd.stopped().await;
    println!("cleaned up");
    Err(error(500, "stopped"))
}
