//! `wf`: the short alias of the `wingfold` command (the same program).

#[path = "../main.rs"]
mod wingfold;

fn main() -> std::process::ExitCode {
    wingfold::main()
}
