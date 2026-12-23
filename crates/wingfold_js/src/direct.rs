//! Which bindings of an `{#each}` row are written to the DOM by the list itself when the
//! row changes, instead of by an effect of their own.
//!
//! The runtime sees what else they read as it writes them (`RowWriter` in the runtime), so
//! an expression may call anything. `sel === row.id`, where `row.id` is the rows' key, does
//! not read `sel` there: the list gets `sel` on its own and writes the two rows concerned.
//! Left out: such a comparison with something else of the row, which has a selector.

use std::collections::HashMap;

use wingfold_ir::expr::analyze_expr_code;
use wingfold_ir::{BindingKind, BlockIr, ExprIr};

/// How the rows of one `{#each}` are drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rows {
    /// The bindings of the row's block the list writes, by index.
    pub direct: Vec<usize>,
    /// `LIGHT`, `WRITE_INDEX`, `INDEX`.
    pub flags: u8,
    /// Signals compared with the rows' key.
    pub selectors: Vec<String>,
    /// The code of the bindings that do, with `$now_sel$` for `sel`.
    pub by_key: HashMap<usize, String>,
}

/// The other bindings are events: the row needs no owner.
pub const LIGHT: u8 = 1;
/// A binding in `direct` shows the row's position.
pub const WRITE_INDEX: u8 = 2;
/// An event handler reads the row's position.
pub const INDEX: u8 = 4;

/// How to draw the rows of `block`; `None`: nothing for the list to write.
pub fn rows(
    block: &BlockIr,
    index: Option<&str>,
    has_selector: impl Fn(usize, &ExprIr) -> bool,
) -> Option<Rows> {
    let mut out = Rows {
        direct: vec![],
        flags: LIGHT,
        selectors: vec![],
        by_key: HashMap::new(),
    };
    let reads_index = |e: &ExprIr| {
        index.is_some_and(|i| analyze_expr_code(&e.code).map_or(true, |r| r.reads.contains(i)))
    };
    for (i, b) in block.bindings.iter().enumerate() {
        match &b.kind {
            BindingKind::Text { value }
            | BindingKind::ElementText { value }
            | BindingKind::Attr { value, .. }
                if !has_selector(i, value)
                    && analyze_expr_code(&value.code)
                        .is_ok_and(|r| r.writes.is_empty() && !r.has_await) =>
            {
                out.direct.push(i);
                if reads_index(value) {
                    out.flags |= WRITE_INDEX;
                }
            }
            BindingKind::Event { handler, .. } => {
                if reads_index(handler) {
                    out.flags |= INDEX;
                }
            }
            _ => out.flags &= !LIGHT,
        }
    }
    (!out.direct.is_empty()).then_some(out)
}
