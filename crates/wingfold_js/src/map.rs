//! Source maps: generated JavaScript → the `.wf` (or `.wf.ts`) source.
//!
//! The module text is put together from many pieces (rewritten scripts and
//! template expressions between generated code). With `JsOptions::source_map`,
//! each piece starts with a mark saying where in the source it comes from.
//! `settle` takes the marks out again and keeps their positions; `compose`
//! follows the printer's own map (JavaScript → module text) through them.
//!
//! ```text
//! \u{1}L120\u{1}  text copied from the source from byte 120 on
//! \u{1}F120\u{1}  written by the compiler for the source at byte 120
//! \u{1}N\u{1}     generated: no source
//! ```

use oxc_sourcemap::{SourceMap, SourceMapBuilder};

const D: char = '\u{1}';

pub fn copied(at: u32) -> String {
    format!("{D}L{at}{D}")
}

pub fn written(at: u32) -> String {
    format!("{D}F{at}{D}")
}

pub fn none() -> String {
    format!("{D}N{D}")
}

/// A mark can only be told apart from the source's text if that has no U+0001.
pub fn usable(source: &str) -> bool {
    !source.contains(D)
}

pub struct Mark {
    /// Where the piece starts in the settled text.
    at: usize,
    /// Where it comes from; `true`: copied, so what follows moves along.
    from: Option<(u32, bool)>,
}

/// The text without its marks, and the marks.
pub fn settle(text: &str) -> (String, Vec<Mark>) {
    let mut out = String::with_capacity(text.len());
    let mut marks = Vec::new();
    // Text and marks alternate.
    for (i, part) in text.split(D).enumerate() {
        if i % 2 == 0 {
            out.push_str(part);
            continue;
        }
        let from = part
            .get(1..)
            .and_then(|n| n.parse().ok())
            .map(|n| (n, part.starts_with('L')));
        marks.push(Mark {
            at: out.len(),
            from,
        });
    }
    (out, marks)
}

/// Byte offset ↔ (line, UTF-16 column), as source maps count.
struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self { text, starts }
    }
    fn offset(&self, line: u32, col: u32) -> Option<usize> {
        let start = *self.starts.get(line as usize)?;
        let mut left = col as usize;
        for (i, c) in self.text[start..].char_indices() {
            if left == 0 {
                return Some(start + i);
            }
            left = left.checked_sub(c.len_utf16())?;
        }
        (left == 0).then_some(self.text.len())
    }
    fn position(&self, offset: usize) -> (u32, u32) {
        let line = self.starts.partition_point(|&s| s <= offset) - 1;
        let col = self.text[self.starts[line]..offset].encode_utf16().count();
        (line as u32, col as u32)
    }
}

/// `printed`: JavaScript → `module` (the settled text). Returns JavaScript →
/// `source` as JSON, the source named `file`.
pub fn compose(
    printed: &SourceMap,
    module: &str,
    marks: &[Mark],
    source: &str,
    file: &str,
) -> String {
    let (m, s) = (Lines::new(module), Lines::new(source));
    let mut b = SourceMapBuilder::default();
    let id = b.add_source_and_content(file, source);
    let mut mapped = false;
    for t in printed.get_tokens() {
        let from = m.offset(t.get_src_line(), t.get_src_col()).and_then(|off| {
            let k = marks.partition_point(|x| x.at <= off).checked_sub(1)?;
            let (at, copied) = marks[k].from?;
            let to = at as usize + if copied { off - marks[k].at } else { 0 };
            source.is_char_boundary(to).then(|| s.position(to))
        });
        match from {
            Some((line, col)) => {
                b.add_token(t.get_dst_line(), t.get_dst_col(), line, col, Some(id), None)
            }
            // Generated code ends what was mapped before it.
            None if mapped => b.add_token(t.get_dst_line(), t.get_dst_col(), 0, 0, None, None),
            None => {}
        }
        mapped = from.is_some();
    }
    b.into_sourcemap().to_json_string()
}
