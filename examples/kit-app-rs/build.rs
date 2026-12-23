fn main() {
    // app/ → the client files and the Rust code of the routes and components ($OUT_DIR/wf_app.rs).
    wingfold_build::app("app")
        .title("Wingfold Rust demo")
        .build();
}
