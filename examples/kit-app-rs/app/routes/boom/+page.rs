use wingfold_server::prelude::*;

/// A load that fails: the error page with 500 (the message stays on the server).
pub fn load() -> Result<()> {
    let n: i32 = "x".parse()?;
    let _ = n;
    Ok(())
}
