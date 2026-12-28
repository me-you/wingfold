//! Intermediate representation and the analysis that builds it.
//!
//! ```text
//! .wf source ──wingfold_syntax::parse──▶ Document ──build──▶ ComponentIr ──▶ WASM / JS / SSR backends
//! ```

mod build;
mod compat;
pub use build::fold_class_directives;
pub mod expr;
pub mod ir;
pub mod names;
mod namespace;
pub mod outputs;
pub mod script;

pub use build::{build, collapse_ws, pattern_names, significant, BuildOutput};
pub use ir::*;
pub use namespace::Namespace;
