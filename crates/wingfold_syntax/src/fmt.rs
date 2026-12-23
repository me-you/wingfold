//! Markup formatting: re-indents the template of a `.wf` file from its syntax tree.
//!
//! Only the indentation at the start of lines changes, plus trailing spaces and
//! runs of blank lines; nothing is moved between lines. So the result means
//! what the source meant:
//!
//! - an element's children are one level deeper than the element, as are the
//!   bodies of `{#if}`, `{#each}`, `{#await}` and `{#snippet}`; `{:else}`,
//!   `{:then}`, `{/if}`… line up with the block that opens them
//! - attributes on lines of their own are one level deeper than the tag; a line
//!   that starts with `>` or `/>` lines up with the tag
//! - an expression written over several lines (`onclick={() => {…}}`) moves as
//!   a whole: its later lines keep their indentation relative to its first line
//! - left exactly as written: `<script>` and `<style>` (formatted by the editor
//!   as TypeScript and CSS), `<pre>` and `<textarea>` (whitespace is content),
//!   and quoted attribute values that span lines

use crate::ast::*;
use crate::parser::{parse, ParseError};

/// How to indent: `"  "`, `"    "` or `"\t"`.
#[derive(Debug, Clone)]
pub struct FormatOptions {
    pub indent: String,
    /// Columns a tab takes (to measure indentation written with tabs).
    pub tab_width: usize,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            indent: "  ".into(),
            tab_width: 2,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    /// Lines starting here are indented this many levels.
    Depth(usize),
    /// Inside a block: `{:…}` and `{/…}` lines go one level out.
    Block(usize),
    /// Inside an opening tag: `>` / `/>` lines go one level out.
    Tag(usize),
    /// Later lines of a multi-line expression: moved as its first line moved.
    Shift(u32),
    /// Left as written.
    Frozen,
}

struct Region {
    start: u32,
    end: u32,
    kind: Kind,
}

struct Collect<'a> {
    src: &'a str,
    regions: Vec<Region>,
}

/// Elements whose content keeps its whitespace exactly.
const VERBATIM: &[&str] = &["pre", "textarea", "script", "style"];

impl Collect<'_> {
    fn add(&mut self, start: u32, end: u32, kind: Kind) {
        if start < end {
            self.regions.push(Region { start, end, kind });
        }
    }

    fn expr(&mut self, e: &Expr) {
        self.add(e.span.start + 1, e.span.end, Kind::Shift(e.span.start));
    }

    fn fragment(&mut self, f: &Fragment, depth: usize) {
        for n in &f.nodes {
            self.node(n, depth);
        }
    }

    fn node(&mut self, n: &Node, depth: usize) {
        match n {
            Node::Text { .. } => {}
            Node::Expr { expr, .. } | Node::Render { expr, .. } => self.expr(expr),
            Node::Element(e) => self.element(e, depth),
            Node::If(b) => {
                self.add(b.span.start + 1, b.span.end, Kind::Block(depth + 1));
                for br in &b.branches {
                    self.expr(&br.test);
                    self.fragment(&br.body, depth + 1);
                }
                if let Some(a) = &b.alternate {
                    self.fragment(a, depth + 1);
                }
            }
            Node::Each(b) => {
                self.add(b.span.start + 1, b.span.end, Kind::Block(depth + 1));
                self.expr(&b.list);
                if let Some(k) = &b.key {
                    self.expr(k);
                }
                self.fragment(&b.body, depth + 1);
                if let Some(f) = &b.fallback {
                    self.fragment(f, depth + 1);
                }
            }
            Node::Await(b) => {
                self.add(b.span.start + 1, b.span.end, Kind::Block(depth + 1));
                self.expr(&b.promise);
                for f in [
                    b.pending.as_ref(),
                    b.then.as_ref().map(|t| &t.body),
                    b.catch.as_ref().map(|c| &c.body),
                ]
                .into_iter()
                .flatten()
                {
                    self.fragment(f, depth + 1);
                }
            }
            Node::Snippet(b) => {
                self.add(b.span.start + 1, b.span.end, Kind::Block(depth + 1));
                self.fragment(&b.body, depth + 1);
            }
        }
    }

    fn element(&mut self, e: &Element, depth: usize) {
        let src = self.src.as_bytes();
        // The end of the opening tag: the `>` after the name and attributes.
        let mut at = e
            .attrs
            .iter()
            .map(attr_span)
            .map(|s| s.end as usize)
            .max()
            .unwrap_or(e.span.start as usize + 1 + e.name.len());
        while at < e.span.end as usize && src[at] != b'>' {
            at += 1;
        }
        let open_end = (at + 1).min(e.span.end as usize) as u32;
        self.add(e.span.start + 1, open_end, Kind::Tag(depth + 1));
        for a in &e.attrs {
            match a {
                Attr::Dynamic { expr, .. }
                | Attr::Bind { expr, .. }
                | Attr::Spread { expr, .. } => self.expr(expr),
                Attr::Static { span, .. } | Attr::Interpolated { span, .. } => {
                    if self.src[span.start as usize..span.end as usize].contains('\n') {
                        self.add(span.start + 1, span.end, Kind::Frozen);
                    }
                    if let Attr::Interpolated { parts, .. } = a {
                        for p in parts {
                            if let ValuePart::Expr { expr } = p {
                                self.expr(expr);
                            }
                        }
                    }
                }
            }
        }
        if open_end >= e.span.end {
            return; // self-closing or void
        }
        if VERBATIM.contains(&e.name.as_str()) {
            self.add(open_end, e.span.end, Kind::Frozen);
            return;
        }
        let close = self.src[..e.span.end as usize]
            .rfind("</")
            .map_or(e.span.end, |i| i as u32)
            .max(open_end);
        self.add(open_end, close, Kind::Depth(depth + 1));
        self.fragment(&e.children, depth + 1);
    }
}

fn attr_span(a: &Attr) -> Span {
    match a {
        Attr::Static { span, .. }
        | Attr::Dynamic { span, .. }
        | Attr::Interpolated { span, .. }
        | Attr::Bind { span, .. }
        | Attr::Spread { span, .. } => *span,
    }
}

/// The innermost region holding `at` (the last added among those that start latest).
fn region_at(regions: &[Region], at: u32) -> Option<&Region> {
    regions
        .iter()
        .filter(|r| r.start <= at && at < r.end)
        .max_by_key(|r| r.start)
}

fn width(indent: &str, tab: usize) -> usize {
    indent
        .chars()
        .map(|c| if c == '\t' { tab } else { 1 })
        .sum()
}

fn render(cols: usize, opts: &FormatOptions) -> String {
    if opts.indent.starts_with('\t') {
        "\t".repeat(cols / opts.tab_width) + &" ".repeat(cols % opts.tab_width)
    } else {
        " ".repeat(cols)
    }
}

/// Formats the markup of a `.wf` file (`<script>` and `<style>` are left as written).
pub fn format_markup(src: &str, opts: &FormatOptions) -> Result<String, ParseError> {
    let doc = parse(src)?;
    let mut c = Collect {
        src,
        regions: Vec::new(),
    };
    c.add(0, src.len() as u32 + 1, Kind::Depth(0));
    for s in [doc.script.as_ref(), doc.host_script.as_ref()]
        .into_iter()
        .flatten()
    {
        c.add(s.span.start + 1, s.span.end, Kind::Frozen);
    }
    if let Some(s) = &doc.style {
        c.add(s.span.start + 1, s.span.end, Kind::Frozen);
    }
    c.fragment(&doc.fragment, 0);
    let regions = c.regions;
    let unit = width(&opts.indent, opts.tab_width);

    let mut out = String::with_capacity(src.len());
    // (line start, how far it moved in columns) for each line, for multi-line expressions.
    let mut moved: Vec<(u32, isize)> = Vec::new();
    let mut blank_run = 0;
    let mut pos = 0usize;
    for line in src.split_inclusive('\n') {
        let start = pos;
        pos += line.len();
        let body = line.strip_suffix('\n').unwrap_or(line);
        let body = body.strip_suffix('\r').unwrap_or(body);
        let indent_len = body.len() - body.trim_start_matches([' ', '\t']).len();
        let (indent, rest) = body.split_at(indent_len);
        let first = (start + indent_len) as u32;
        let end_at = (start + body.len()) as u32;
        // Where the line ends decides whether trailing spaces may go.
        let keep_tail = matches!(
            region_at(&regions, end_at.saturating_sub(1)).map(|r| r.kind),
            Some(Kind::Frozen | Kind::Shift(_))
        );
        let tail = |s: &str| {
            if keep_tail {
                s.to_string()
            } else {
                s.trim_end().to_string()
            }
        };
        let region = region_at(&regions, if rest.is_empty() { start as u32 } else { first });
        if let Some(Region {
            kind: Kind::Frozen, ..
        }) = region
        {
            out.push_str(line);
            moved.push((start as u32, 0));
            blank_run = 0;
            continue;
        }
        if rest.trim().is_empty() && !matches!(region.map(|r| r.kind), Some(Kind::Shift(_))) {
            blank_run += 1;
            moved.push((start as u32, 0));
            if blank_run <= 1 {
                out.push('\n');
            }
            continue;
        }
        blank_run = 0;
        let old = width(indent, opts.tab_width);
        let new = match region.map(|r| r.kind) {
            Some(Kind::Depth(d)) => d * unit,
            Some(Kind::Block(d)) => {
                (if rest.starts_with("{:") || rest.starts_with("{/") {
                    d - 1
                } else {
                    d
                }) * unit
            }
            Some(Kind::Tag(d)) => {
                (if rest.starts_with('>') || rest.starts_with("/>") {
                    d - 1
                } else {
                    d
                }) * unit
            }
            Some(Kind::Shift(anchor)) => {
                let i = moved
                    .partition_point(|(s, _)| *s <= anchor)
                    .saturating_sub(1);
                let delta = moved.get(i).map_or(0, |m| m.1);
                (old as isize + delta).max(0) as usize
            }
            Some(Kind::Frozen) | None => old,
        };
        moved.push((start as u32, new as isize - old as isize));
        if new == old {
            out.push_str(indent);
        } else {
            out.push_str(&render(new, opts));
        }
        out.push_str(&tail(rest));
        if line.ends_with('\n') {
            out.push('\n');
        }
    }
    // One newline at the end.
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(src: &str) -> String {
        format_markup(src, &FormatOptions::default()).unwrap()
    }

    #[test]
    fn indents_elements_and_blocks() {
        let src = "<script lang=\"ts\">\n    let a = $state([1])\n</script>\n\n<div>\n<ul>\n        {#each a as x (x)}\n<li>{x}</li>\n      {:else}\n   <li>none</li>\n{/each}\n</ul>\n    {#if a.length}\n<p>some</p>\n{:else if b}\n<p>b</p>\n        {/if}\n</div>\n";
        assert_eq!(
            f(src),
            "<script lang=\"ts\">\n    let a = $state([1])\n</script>\n\n<div>\n  <ul>\n    {#each a as x (x)}\n      <li>{x}</li>\n    {:else}\n      <li>none</li>\n    {/each}\n  </ul>\n  {#if a.length}\n    <p>some</p>\n  {:else if b}\n    <p>b</p>\n  {/if}\n</div>\n"
        );
    }

    #[test]
    fn attributes_on_their_own_lines_and_multi_line_expressions() {
        let src = "<button\nclass=\"x\"\n      onclick={() => {\n        n++\n        go()\n      }}\n>\n+1\n</button>\n";
        assert_eq!(f(src), "<button\n  class=\"x\"\n  onclick={() => {\n    n++\n    go()\n  }}\n>\n  +1\n</button>\n");
    }

    #[test]
    fn keeps_pre_textarea_style_and_multi_line_attribute_values() {
        let src = "<div>\n<pre>\n  a\n    b  \n</pre>\n<p title=\"one\n   two\">x</p>\n</div>\n<style>\n  p {  color: red  }  \n</style>\n";
        assert_eq!(f(src), "<div>\n  <pre>\n  a\n    b  \n</pre>\n  <p title=\"one\n   two\">x</p>\n</div>\n<style>\n  p {  color: red  }  \n</style>\n");
    }

    #[test]
    fn await_and_snippet_trailing_spaces_and_blank_lines() {
        let src = "{#await p}   \n<p>…</p>\n{:then v}\n\n\n\n<p>{v}</p>\n{:catch e}\n<p>{e.message}</p>\n{/await}\n{#snippet row(x)}\n<b>{x}</b>\n{/snippet}\n\n\n";
        assert_eq!(f(src), "{#await p}\n  <p>…</p>\n{:then v}\n\n  <p>{v}</p>\n{:catch e}\n  <p>{e.message}</p>\n{/await}\n{#snippet row(x)}\n  <b>{x}</b>\n{/snippet}\n");
    }

    #[test]
    fn tabs_and_idempotence() {
        let opts = FormatOptions {
            indent: "\t".into(),
            tab_width: 4,
        };
        let src = "<div>\n<p>\n{a}\n</p>\n</div>\n";
        let once = format_markup(src, &opts).unwrap();
        assert_eq!(once, "<div>\n\t<p>\n\t\t{a}\n\t</p>\n</div>\n");
        assert_eq!(format_markup(&once, &opts).unwrap(), once);
        let two =
            f("<div>\n<ul>\n{#each a as x}\n<li\nclass=\"y\">{x}</li>\n{/each}\n</ul>\n</div>\n");
        assert_eq!(f(&two), two);
    }

    #[test]
    fn components_and_inline_elements_on_one_line_stay() {
        let src = "<Layout title=\"x\">\n<p>a <b>b</b> c</p>\n<Card {...rest} />\n</Layout>\n";
        assert_eq!(
            f(src),
            "<Layout title=\"x\">\n  <p>a <b>b</b> c</p>\n  <Card {...rest} />\n</Layout>\n"
        );
    }
}
