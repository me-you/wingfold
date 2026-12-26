use wingfold_server::prelude::*;

pub const DESCRIPTION: &str = "Counts the users";
pub const SCHEDULE: &str = "0 3 * * 1-5";

#[derive(Deserialize)]
pub struct Args {
    /// Only names that start with this
    prefix: Option<String>,
    #[serde(default = "hundred")]
    max: u32,
    dry_run: bool,
    tag: Vec<String>,
}

fn hundred() -> u32 {
    100
}

pub async fn run(cmd: Command, args: Args) -> Result<()> {
    let mut v = Issues::new();
    v.check(args.max > 0, "max", "at least 1");
    v.done()?;
    println!(
        "{}",
        json!({
            "prefix": args.prefix,
            "max": args.max,
            "dryRun": args.dry_run,
            "tag": args.tag,
            "scheduled": cmd.scheduled_at.is_some(),
        })
    );
    Ok(())
}
