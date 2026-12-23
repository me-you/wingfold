// app/ → the client files and the Rust code of the routes and components
// ($OUT_DIR/wf_app.rs, included by src/main.rs). Runs on every `cargo build`
// that changed something under app/.
fn main() {
    wingfold_build::app("app").title("{{name}}").build();
}
