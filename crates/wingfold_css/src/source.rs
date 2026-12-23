//! What a `.wf` file says about class names, and the same file with class
//! names shortened.
//!
//! - **used**: class tokens of `class="…"`, `class="a {b}"` (the static
//!   parts), `class:x={…}`, and of the string literals inside `class={…}`
//!   (`class={done ? "done" : ""}`). These are the classes the markup can
//!   produce; a rename rewrites exactly these places.
//! - **in_js**: words inside any other string literal of the file (scripts,
//!   other attributes). A class whose name is also there may be referenced
//!   from code (`el.classList.add("open")`), so it keeps its name.
//! - **imports**: the `.wf` files it imports (to follow a page to its components).

use std::collections::{BTreeMap, BTreeSet};

use wingfold_syntax::ast::*;

#[derive(Debug, Default, Clone)]
pub struct Classes {
    pub used: BTreeSet<String>,
    pub ids: BTreeSet<String>,
    pub in_js: BTreeSet<String>,
    pub imports: Vec<String>,
}

/// A string literal in code: where its text starts and ends, and the text.
fn literals(code: &str) -> Vec<(usize, usize)> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            // Comments: skip.
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = code[i + 2..].find("*/").map_or(b.len(), |e| i + 2 + e + 2);
            }
            q @ (b'"' | b'\'' | b'`') => {
                let start = i + 1;
                let mut j = start;
                let mut dynamic = false;
                while j < b.len() && b[j] != q {
                    if b[j] == b'\\' {
                        j += 1;
                    } else if q == b'`' && b[j] == b'$' && b.get(j + 1) == Some(&b'{') {
                        dynamic = true;
                    }
                    j += 1;
                }
                // A template with `${…}` builds its value at run time: not a fixed class list.
                if !dynamic {
                    out.push((start, j.min(b.len())));
                }
                i = j + 1;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split_ascii_whitespace()
}

fn attr_name(a: &Attr) -> Option<&str> {
    match a {
        Attr::Static { name, .. }
        | Attr::Dynamic { name, .. }
        | Attr::Interpolated { name, .. } => Some(name),
        _ => None,
    }
}

struct Scan<'s> {
    src: &'s str,
    out: Classes,
    /// Byte ranges already counted as class places (not "in JS").
    class_ranges: Vec<(usize, usize)>,
    /// Code in the markup (`{…}` expressions other than class ones): its strings may name classes.
    code_ranges: Vec<(usize, usize)>,
}

impl Scan<'_> {
    fn fragment(&mut self, f: &Fragment) {
        for n in &f.nodes {
            match n {
                Node::Element(e) => {
                    for a in &e.attrs {
                        self.attr(a);
                    }
                    self.fragment(&e.children);
                }
                Node::Expr { expr, .. } | Node::Render { expr, .. } => self.code(expr),
                Node::If(b) => {
                    for br in &b.branches {
                        self.code(&br.test);
                        self.fragment(&br.body);
                    }
                    if let Some(a) = &b.alternate {
                        self.fragment(a);
                    }
                }
                Node::Each(b) => {
                    self.code(&b.list);
                    if let Some(k) = &b.key {
                        self.code(k);
                    }
                    self.fragment(&b.body);
                    if let Some(f) = &b.fallback {
                        self.fragment(f);
                    }
                }
                Node::Await(b) => {
                    self.code(&b.promise);
                    for f in [
                        b.pending.as_ref(),
                        b.then.as_ref().map(|t| &t.body),
                        b.catch.as_ref().map(|c| &c.body),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        self.fragment(f);
                    }
                }
                Node::Snippet(b) => self.fragment(&b.body),
                _ => {}
            }
        }
    }

    fn code(&mut self, e: &Expr) {
        self.code_ranges
            .push((e.span.start as usize, e.span.end as usize));
    }

    fn attr(&mut self, a: &Attr) {
        let Some(name) = attr_name(a) else {
            if let Attr::Bind { expr, .. } | Attr::Spread { expr, .. } = a {
                self.code(expr);
            }
            return;
        };
        if let Some(c) = name.strip_prefix("class:") {
            self.out.used.insert(c.to_string());
            if let Attr::Dynamic { expr, .. } = a {
                self.code(expr);
            }
            return;
        }
        let id = name == "id";
        if name != "class" && !id {
            // Other attributes: their values may name classes (`data-target=".modal"`, handlers).
            let mut add = |w: &str| {
                self.out
                    .in_js
                    .insert(w.trim_start_matches(['.', '#']).to_string());
            };
            match a {
                Attr::Static { value: Some(v), .. } => words(v).for_each(&mut add),
                Attr::Dynamic { expr, .. } => self.code(expr),
                Attr::Interpolated { parts, .. } => {
                    for p in parts {
                        match p {
                            ValuePart::Text { data } => words(data).for_each(|w| {
                                self.out
                                    .in_js
                                    .insert(w.trim_start_matches(['.', '#']).to_string());
                            }),
                            ValuePart::Expr { expr } => self.code(expr),
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        let set = |s: &mut Self, w: &str| {
            if id {
                s.out.ids.insert(w.to_string());
            } else {
                s.out.used.insert(w.to_string());
            }
        };
        match a {
            Attr::Static { value: Some(v), .. } => words(v).for_each(|w| set(self, w)),
            Attr::Interpolated { parts, .. } => {
                for p in parts {
                    match p {
                        ValuePart::Text { data } => words(data).for_each(|w| set(self, w)),
                        ValuePart::Expr { expr } => self.class_expr(expr, id),
                    }
                }
            }
            Attr::Dynamic { expr, .. } => self.class_expr(expr, id),
            _ => {}
        }
    }

    fn class_expr(&mut self, e: &Expr, id: bool) {
        let base = e.span.start as usize;
        let code = &self.src[base..e.span.end as usize];
        for (s, t) in literals(code) {
            self.class_ranges.push((base + s, base + t));
            for w in words(&code[s..t]) {
                if id {
                    self.out.ids.insert(w.to_string());
                } else {
                    self.out.used.insert(w.to_string());
                }
            }
        }
    }
}

/// Classes, ids and imports of a `.wf` file (None if it does not parse).
pub fn scan(source: &str) -> Option<Classes> {
    let doc = wingfold_syntax::parse(source).ok()?;
    let mut s = Scan {
        src: source,
        out: Classes::default(),
        class_ranges: Vec::new(),
        code_ranges: Vec::new(),
    };
    s.fragment(&doc.fragment);
    // Every string literal in code: the scripts and the markup's expressions (not class places).
    let mut code = std::mem::take(&mut s.code_ranges);
    for script in [doc.script.as_ref(), doc.host_script.as_ref()]
        .into_iter()
        .flatten()
    {
        code.push((
            script.content_span.start as usize,
            script.content_span.end as usize,
        ));
    }
    for (start, end) in code {
        for (a, b) in literals(&source[start..end]) {
            let (a, b) = (start + a, start + b);
            if s.class_ranges.iter().any(|&(x, y)| x <= a && b <= y) {
                continue;
            }
            for w in words(&source[a..b]) {
                let w = w.trim_start_matches(['.', '#']);
                if w.len() < 64
                    && w.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                {
                    s.out.in_js.insert(w.to_string());
                }
            }
        }
    }
    for script in [doc.script.as_ref(), doc.host_script.as_ref()]
        .into_iter()
        .flatten()
    {
        for line in script.content.lines() {
            let t = line.trim();
            if t.starts_with("import ") {
                if let Some(spec) = t.split(['"', '\'']).nth(1) {
                    if spec.ends_with(".wf") {
                        s.out.imports.push(spec.to_string());
                    }
                }
            }
        }
    }
    Some(s.out)
}

/// The same source with class names replaced as `map` says, in the places
/// `scan` reads them from (static values, `class:x`, literals in `class={…}`).
pub fn rename(source: &str, map: &BTreeMap<String, String>) -> String {
    if map.is_empty() {
        return source.to_string();
    }
    let Ok(doc) = wingfold_syntax::parse(source) else {
        return source.to_string();
    };
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let swap = |text: &str| -> String {
        // Keep the spacing; replace whole words only.
        let mut out = String::with_capacity(text.len());
        let mut word = String::new();
        let flush = |w: &mut String, out: &mut String| {
            if !w.is_empty() {
                out.push_str(map.get(w.as_str()).map_or(w.as_str(), |s| s.as_str()));
                w.clear();
            }
        };
        for c in text.chars() {
            if c.is_ascii_whitespace() {
                flush(&mut word, &mut out);
                out.push(c);
            } else {
                word.push(c);
            }
        }
        flush(&mut word, &mut out);
        out
    };
    fn walk(
        f: &Fragment,
        src: &str,
        edits: &mut Vec<(usize, usize, String)>,
        swap: &dyn Fn(&str) -> String,
        map: &BTreeMap<String, String>,
    ) {
        for n in &f.nodes {
            match n {
                Node::Element(e) => {
                    for a in &e.attrs {
                        let span = match a {
                            Attr::Static { span, .. }
                            | Attr::Dynamic { span, .. }
                            | Attr::Interpolated { span, .. } => *span,
                            _ => continue,
                        };
                        let name = attr_name(a).unwrap_or("");
                        if let Some(c) = name.strip_prefix("class:") {
                            if let Some(to) = map.get(c) {
                                // `class:open={…}` → `class:a={…}`; the shorthand `class:open` keeps its value: `class:a={open}`.
                                let s = span.start as usize + "class:".len();
                                let shorthand = matches!(a, Attr::Static { value: None, .. })
                                    || matches!(a, Attr::Dynamic { expr, .. } if expr.span.start < span.start + name.len() as u32 + 1);
                                if shorthand {
                                    edits.push((
                                        span.start as usize,
                                        span.end as usize,
                                        format!("class:{to}={{{c}}}"),
                                    ));
                                } else {
                                    edits.push((s, s + c.len(), to.clone()));
                                }
                            }
                            continue;
                        }
                        if name != "class" {
                            continue;
                        }
                        match a {
                            Attr::Static { value: Some(_), .. } => {
                                let text = &src[span.start as usize..span.end as usize];
                                if let Some(q) = text.find(['"', '\'']) {
                                    let quote = text.as_bytes()[q] as char;
                                    if let Some(end) = text[q + 1..].find(quote) {
                                        let (s, t) = (
                                            span.start as usize + q + 1,
                                            span.start as usize + q + 1 + end,
                                        );
                                        edits.push((s, t, swap(&src[s..t])));
                                    }
                                }
                            }
                            Attr::Interpolated { parts, .. } => {
                                // The quoted value: text between the `{…}` expressions, and the literals inside them.
                                let text = &src[span.start as usize..span.end as usize];
                                let Some(q) = text.find(['"', '\'']) else {
                                    continue;
                                };
                                let mut cur = span.start as usize + q + 1;
                                let end = span.end as usize - 1;
                                for p in parts {
                                    if let ValuePart::Expr { expr } = p {
                                        let open = src[cur..expr.span.start as usize]
                                            .rfind('{')
                                            .map_or(expr.span.start as usize, |o| cur + o);
                                        edits.push((cur, open, swap(&src[cur..open])));
                                        lits(expr, src, edits, swap);
                                        cur = src[expr.span.end as usize..]
                                            .find('}')
                                            .map_or(expr.span.end as usize, |c| {
                                                expr.span.end as usize + c + 1
                                            });
                                    }
                                }
                                if cur < end {
                                    edits.push((cur, end, swap(&src[cur..end])));
                                }
                            }
                            Attr::Dynamic { expr, .. } => lits(expr, src, edits, swap),
                            _ => {}
                        }
                    }
                    walk(&e.children, src, edits, swap, map);
                }
                Node::If(b) => {
                    for br in &b.branches {
                        walk(&br.body, src, edits, swap, map);
                    }
                    if let Some(a) = &b.alternate {
                        walk(a, src, edits, swap, map);
                    }
                }
                Node::Each(b) => {
                    walk(&b.body, src, edits, swap, map);
                    if let Some(f) = &b.fallback {
                        walk(f, src, edits, swap, map);
                    }
                }
                Node::Await(b) => {
                    for f in [
                        b.pending.as_ref(),
                        b.then.as_ref().map(|t| &t.body),
                        b.catch.as_ref().map(|c| &c.body),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        walk(f, src, edits, swap, map);
                    }
                }
                Node::Snippet(b) => walk(&b.body, src, edits, swap, map),
                _ => {}
            }
        }
    }
    fn lits(
        e: &Expr,
        src: &str,
        edits: &mut Vec<(usize, usize, String)>,
        swap: &dyn Fn(&str) -> String,
    ) {
        let base = e.span.start as usize;
        for (s, t) in literals(&src[base..e.span.end as usize]) {
            edits.push((base + s, base + t, swap(&src[base + s..base + t])));
        }
    }
    walk(&doc.fragment, source, &mut edits, &swap, map);
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    for (s, t, text) in edits {
        if s < at {
            continue;
        }
        out.push_str(&source[at..s]);
        out.push_str(&text);
        at = t;
    }
    out.push_str(&source[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"<script lang="ts">
  import Card from "./Card.wf"
  let open = $state(false)
  function shut(el: HTMLElement) { el.classList.remove("is-open") }
</script>

<div class="panel  wide" id="main">
  <p class="note {open ? 'is-open' : 'closed'}" class:active={open} class:open>hi</p>
  <span class={open ? "badge on" : "badge"}>x</span>
  <i class={`icon-${open}`}></i>
  <a title="panel">t</a>
</div>
"#;

    #[test]
    fn scans_classes_ids_js_words_and_imports() {
        let c = scan(SRC).unwrap();
        let used: Vec<&str> = c.used.iter().map(String::as_str).collect();
        assert_eq!(
            used,
            ["active", "badge", "closed", "is-open", "note", "on", "open", "panel", "wide"]
        );
        assert_eq!(c.ids.iter().collect::<Vec<_>>(), ["main"]);
        assert!(
            c.in_js.contains("is-open"),
            "classList.remove(\"is-open\") in the script"
        );
        assert!(
            c.in_js.contains("panel"),
            "title=\"panel\" is not a class place"
        );
        assert!(
            !c.used.iter().any(|u| u.starts_with("icon")),
            "a template with ${{…}} is not a fixed class"
        );
        assert_eq!(c.imports, ["./Card.wf"]);
    }

    #[test]
    fn markup_text_is_not_code() {
        let c = scan("<script>let n = 'tab'</script>\n<p class=\"card\">it's a \"card\" {n ? 'pill' : ''}</p><a data-toggle=\".drawer\">x</a>").unwrap();
        assert!(
            !c.in_js.contains("card"),
            "class values and text are not code: {:?}",
            c.in_js
        );
        for w in ["tab", "pill", "drawer"] {
            assert!(c.in_js.contains(w), "{w}: {:?}", c.in_js);
        }
    }

    #[test]
    fn renames_only_class_places() {
        let map: BTreeMap<String, String> = [
            ("panel", "a"),
            ("note", "b"),
            ("closed", "c"),
            ("badge", "d"),
            ("active", "e"),
            ("open", "f"),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let out = rename(SRC, &map);
        assert!(out.contains(r#"<div class="a  wide" id="main">"#), "{out}");
        assert!(
            out.contains(r#"<p class="b {open ? 'is-open' : 'c'}" class:e={open} class:f={open}>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<span class={open ? "d on" : "d"}>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<a title="panel">"#) && out.contains("let open = $state(false)"),
            "other places stay: {out}"
        );
        assert!(out.contains("`icon-${open}`"), "{out}");
    }
}
