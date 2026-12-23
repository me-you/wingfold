//! Hand-written parser for `.wf` files.
//!
//! Script and style bodies are kept as raw text. Template expressions are
//! cut out by brace matching (aware of strings, template literals and
//! comments) and kept as raw TypeScript source for `wingfold_ir` to analyse.

use crate::ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

type PResult<T> = Result<T, ParseError>;

/// Elements that never have children or a closing tag.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

pub fn parse(source: &str) -> PResult<Document> {
    let mut p = Parser {
        src: source,
        b: source.as_bytes(),
        pos: 0,
        script: None,
        host_script: None,
        style: None,
    };
    let fragment = p.parse_fragment(true)?;
    if p.pos < p.b.len() {
        // parse_fragment only stops early on a closing tag or block continuation.
        return Err(p.unexpected_close());
    }
    Ok(Document {
        script: p.script,
        host_script: p.host_script,
        style: p.style,
        fragment,
    })
}

struct Parser<'s> {
    src: &'s str,
    b: &'s [u8],
    pos: usize,
    script: Option<Script>,
    host_script: Option<Script>,
    style: Option<Style>,
}

impl<'s> Parser<'s> {
    // ---------------------------------------------------------------- helpers

    fn eof(&self) -> bool {
        self.pos >= self.b.len()
    }

    fn rest(&self) -> &'s str {
        &self.src[self.pos..]
    }

    fn starts_with(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    fn err<T>(&self, message: impl Into<String>, start: usize, end: usize) -> PResult<T> {
        Err(ParseError {
            message: message.into(),
            span: Span::new(start, end.max(start)),
        })
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect(&mut self, s: &str) -> PResult<()> {
        if self.starts_with(s) {
            self.pos += s.len();
            Ok(())
        } else {
            let found: String = self.rest().chars().take(12).collect();
            self.err(
                format!("expected `{s}`, found `{found}`"),
                self.pos,
                self.pos + 1,
            )
        }
    }

    fn read_name(&mut self) -> &'s str {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':' | b'$') {
                self.pos += 1;
            } else {
                break;
            }
        }
        &self.src[start..self.pos]
    }

    fn unexpected_close(&self) -> ParseError {
        let found: String = self.rest().chars().take(16).collect();
        ParseError {
            message: format!("`{found}` has no matching opening"),
            span: Span::new(self.pos, self.pos + 1),
        }
    }

    // ------------------------------------------------------- expression scan

    /// Returns the index of the `}` that closes an expression starting at `from`.
    fn find_expr_end(&self, from: usize) -> PResult<usize> {
        let b = self.b;
        let mut depth: i32 = 0;
        let mut i = from;
        while i < b.len() {
            match b[i] {
                q @ (b'\'' | b'"') => i = self.skip_string(i, q)?,
                b'`' => i = self.skip_template(i)?,
                b'/' if b.get(i + 1) == Some(&b'/') => {
                    while i < b.len() && b[i] != b'\n' {
                        i += 1;
                    }
                }
                b'/' if b.get(i + 1) == Some(&b'*') => match self.src[i + 2..].find("*/") {
                    Some(off) => i = i + 2 + off + 1,
                    None => return self.err("unclosed comment", i, b.len()),
                },
                b'{' | b'(' | b'[' => depth += 1,
                b'}' if depth == 0 => return Ok(i),
                b'}' | b')' | b']' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        self.err(
            "`{` is not closed with `}`",
            from.saturating_sub(1),
            b.len(),
        )
    }

    /// `i` points at the opening quote; returns the index of the closing quote.
    fn skip_string(&self, i: usize, quote: u8) -> PResult<usize> {
        let mut j = i + 1;
        while j < self.b.len() {
            match self.b[j] {
                b'\\' => j += 2,
                c if c == quote => return Ok(j),
                b'\n' => break,
                _ => j += 1,
            }
        }
        self.err("unclosed string", i, j)
    }

    /// `i` points at the opening backtick; returns the index of the closing one.
    fn skip_template(&self, i: usize) -> PResult<usize> {
        let mut j = i + 1;
        while j < self.b.len() {
            match self.b[j] {
                b'\\' => j += 2,
                b'`' => return Ok(j),
                b'$' if self.b.get(j + 1) == Some(&b'{') => {
                    j = self.find_expr_end(j + 2)? + 1;
                }
                _ => j += 1,
            }
        }
        self.err("unclosed template string", i, j)
    }

    /// Reads an expression up to (and consuming) its closing `}`.
    fn read_expr_until_brace(&mut self) -> PResult<Expr> {
        let start = self.pos;
        let end = self.find_expr_end(start)?;
        let raw = &self.src[start..end];
        let lead = raw.len() - raw.trim_start().len();
        let code = raw.trim();
        self.pos = end + 1;
        if code.is_empty() {
            return self.err("no expression inside `{}`", start - 1, end + 1);
        }
        Ok(Expr {
            code: code.to_string(),
            span: Span::new(start + lead, start + lead + code.len()),
        })
    }

    // -------------------------------------------------------------- fragment

    fn parse_fragment(&mut self, top_level: bool) -> PResult<Fragment> {
        let mut nodes = Vec::new();
        while !self.eof() {
            if self.starts_with("<!--") {
                let start = self.pos;
                match self.rest().find("-->") {
                    Some(off) => self.pos += off + 3,
                    None => return self.err("unclosed comment", start, self.b.len()),
                }
            } else if self.starts_with("</") || self.starts_with("{:") || self.starts_with("{/") {
                break;
            } else if self.starts_with("<") {
                if self.at_tag("script") || self.at_tag("style") {
                    if !top_level {
                        return self.err(
                            "<script> and <style> can only be at the top level of a file",
                            self.pos,
                            self.pos + 7,
                        );
                    }
                    self.parse_raw_block()?;
                } else {
                    nodes.push(Node::Element(self.parse_element()?));
                }
            } else if self.starts_with("{") {
                nodes.push(self.parse_mustache()?);
            } else {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c == b'<' || c == b'{' {
                        break;
                    }
                    self.pos += 1;
                }
                nodes.push(Node::Text {
                    data: self.src[start..self.pos].to_string(),
                    span: Span::new(start, self.pos),
                });
            }
        }
        Ok(Fragment { nodes })
    }

    fn at_tag(&self, name: &str) -> bool {
        let r = &self.rest()[1..];
        r.starts_with(name)
            && r[name.len()..]
                .bytes()
                .next()
                .is_none_or(|c| c.is_ascii_whitespace() || c == b'>' || c == b'/')
    }

    // ----------------------------------------------------- script and style

    fn parse_raw_block(&mut self) -> PResult<()> {
        let start = self.pos;
        self.pos += 1;
        let tag = self.read_name().to_string();
        let mut attrs = Vec::new();
        loop {
            self.skip_ws();
            if self.starts_with(">") {
                self.pos += 1;
                break;
            }
            if self.eof() {
                return self.err(
                    format!("the start tag of <{tag}> is not closed"),
                    start,
                    self.pos,
                );
            }
            attrs.push(self.parse_attr()?);
        }
        let close = format!("</{tag}>");
        let content_start = self.pos;
        let off = match self.rest().find(&close) {
            Some(off) => off,
            None => {
                return self.err(
                    format!("<{tag}> is not closed with {close}"),
                    start,
                    content_start,
                )
            }
        };
        let content_end = content_start + off;
        self.pos = content_end + close.len();
        let content = self.src[content_start..content_end].to_string();
        let content_span = Span::new(content_start, content_end);
        let span = Span::new(start, self.pos);

        let has = |n: &str| {
            attrs
                .iter()
                .any(|a| matches!(a, Attr::Static { name, .. } if name == n))
        };
        if tag == "style" {
            if self.style.is_some() {
                return self.err("a file can have only one <style>", start, self.pos);
            }
            self.style = Some(Style {
                content,
                content_span,
                span,
            });
            return Ok(());
        }

        let lang = attrs
            .iter()
            .find_map(|a| match a {
                Attr::Static {
                    name,
                    value: Some(v),
                    ..
                } if name == "lang" => Some(v.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "ts".to_string());
        let kind = if has("host") {
            ScriptKind::Host
        } else {
            ScriptKind::Main
        };
        // `<script lang="ts" engine="wasm">` (or "js"): where the default build puts this component.
        let engine = attrs.iter().find_map(|a| match a {
            Attr::Static {
                name,
                value: Some(v),
                span,
            } if name == "engine" => Some((v.clone(), *span)),
            _ => None,
        });
        if let Some((v, sp)) = &engine {
            if v != "wasm" && v != "js" {
                return Err(ParseError {
                    message: format!("engine is \"wasm\" or \"js\" (got: {v:?})"),
                    span: *sp,
                });
            }
        }
        let engine = engine.map(|(v, _)| v);
        // `<script lang="ts" ssr="client">`: drawn in the browser only (the server leaves it empty).
        let ssr = attrs.iter().find_map(|a| match a {
            Attr::Static {
                name,
                value: Some(v),
                span,
            } if name == "ssr" => Some((v.clone(), *span)),
            _ => None,
        });
        if let Some((v, sp)) = &ssr {
            if v != "client" {
                return Err(ParseError {
                    message: format!("ssr can only be \"client\" (got: {v:?})"),
                    span: *sp,
                });
            }
        }
        let ssr = ssr.map(|(v, _)| v);
        // `<script lang="ts" worker>`: the WASM part runs in a Worker (main <script> only).
        let worker = kind == ScriptKind::Main && has("worker");
        let slot = match kind {
            ScriptKind::Main => &mut self.script,
            ScriptKind::Host => &mut self.host_script,
        };
        if slot.is_some() {
            let which = if kind == ScriptKind::Host {
                "<script host>"
            } else {
                "<script>"
            };
            return Err(ParseError {
                message: format!("a file can have only one {which}"),
                span,
            });
        }
        *slot = Some(Script {
            kind,
            lang,
            engine,
            ssr,
            worker,
            content,
            content_span,
            span,
        });
        Ok(())
    }

    // --------------------------------------------------------------- element

    fn parse_element(&mut self) -> PResult<Element> {
        let start = self.pos;
        self.pos += 1;
        let name = self.read_name().to_string();
        if name.is_empty() {
            return self.err("missing tag name", start, start + 1);
        }
        let kind = if name.contains('.') || name.as_bytes()[0].is_ascii_uppercase() {
            ElementKind::Component
        } else {
            ElementKind::Html
        };

        let mut attrs = Vec::new();
        let self_closing;
        loop {
            self.skip_ws();
            if self.starts_with("/>") {
                self.pos += 2;
                self_closing = true;
                break;
            }
            if self.starts_with(">") {
                self.pos += 1;
                self_closing = false;
                break;
            }
            if self.eof() {
                return self.err(
                    format!("the start tag of <{name}> is not closed"),
                    start,
                    self.pos,
                );
            }
            attrs.push(self.parse_attr()?);
        }

        let is_void = kind == ElementKind::Html && VOID_ELEMENTS.contains(&name.as_str());
        let children = if self_closing || is_void {
            Fragment::default()
        } else {
            let children = self.parse_fragment(false)?;
            let close = format!("</{name}");
            if !self.starts_with(&close) {
                return self.err(
                    format!("<{name}> is not closed with </{name}>"),
                    start,
                    self.pos,
                );
            }
            self.pos += close.len();
            self.skip_ws();
            self.expect(">")?;
            children
        };

        Ok(Element {
            name,
            kind,
            attrs,
            children,
            self_closing,
            span: Span::new(start, self.pos),
        })
    }

    fn parse_attr(&mut self) -> PResult<Attr> {
        let start = self.pos;

        if self.starts_with("{") {
            self.pos += 1;
            self.skip_ws();
            if self.starts_with("...") {
                self.pos += 3;
                let expr = self.read_expr_until_brace()?;
                return Ok(Attr::Spread {
                    expr,
                    span: Span::new(start, self.pos),
                });
            }
            let expr = self.read_expr_until_brace()?;
            let is_ident = expr
                .code
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$');
            if !is_ident {
                return self.err(
                    "the shorthand attribute `{name}` takes only a variable name",
                    start,
                    self.pos,
                );
            }
            return Ok(Attr::Dynamic {
                name: expr.code.clone(),
                expr,
                span: Span::new(start, self.pos),
            });
        }

        if self.starts_with("@") {
            let name = {
                self.pos += 1;
                self.read_name().to_string()
            };
            return self.err(
                format!("write events as `on{name}={{…}}` (`@{name}` is not supported)"),
                start,
                self.pos,
            );
        }

        let name = self.read_name().to_string();
        if name.is_empty() {
            let found: String = self.rest().chars().take(1).collect();
            return self.err(
                format!("expected an attribute name, found `{found}`"),
                start,
                start + 1,
            );
        }
        self.skip_ws();

        let attr = if self.starts_with("=") {
            self.pos += 1;
            self.skip_ws();
            match self.peek() {
                Some(b'{') => {
                    self.pos += 1;
                    let expr = self.read_expr_until_brace()?;
                    Attr::Dynamic {
                        name: name.clone(),
                        expr,
                        span: Span::new(start, self.pos),
                    }
                }
                Some(q @ (b'"' | b'\'')) => {
                    let parts = self.parse_quoted_value(q)?;
                    let span = Span::new(start, self.pos);
                    match parts.as_slice() {
                        [] => Attr::Static {
                            name: name.clone(),
                            value: Some(String::new()),
                            span,
                        },
                        [ValuePart::Text { data }] => Attr::Static {
                            name: name.clone(),
                            value: Some(data.clone()),
                            span,
                        },
                        [ValuePart::Expr { expr }] => Attr::Dynamic {
                            name: name.clone(),
                            expr: expr.clone(),
                            span,
                        },
                        _ => Attr::Interpolated {
                            name: name.clone(),
                            parts,
                            span,
                        },
                    }
                }
                _ => {
                    let vstart = self.pos;
                    while let Some(c) = self.peek() {
                        if c.is_ascii_whitespace() || c == b'>' || self.starts_with("/>") {
                            break;
                        }
                        self.pos += 1;
                    }
                    Attr::Static {
                        name: name.clone(),
                        value: Some(self.src[vstart..self.pos].to_string()),
                        span: Span::new(start, self.pos),
                    }
                }
            }
        } else {
            Attr::Static {
                name: name.clone(),
                value: None,
                span: Span::new(start, self.pos),
            }
        };

        if let Some(prop) = name.strip_prefix("bind:") {
            let span = Span::new(start, self.pos);
            return match attr {
                Attr::Dynamic { expr, .. } => Ok(Attr::Bind {
                    prop: prop.to_string(),
                    expr,
                    span,
                }),
                // `bind:value` alone binds to a variable of the same name.
                Attr::Static { value: None, .. } => Ok(Attr::Bind {
                    prop: prop.to_string(),
                    expr: Expr {
                        code: prop.to_string(),
                        span,
                    },
                    span,
                }),
                _ => self.err(
                    format!("`bind:{prop}` takes `{{variable}}`"),
                    start,
                    self.pos,
                ),
            };
        }
        Ok(attr)
    }

    fn parse_quoted_value(&mut self, quote: u8) -> PResult<Vec<ValuePart>> {
        let open = self.pos;
        self.pos += 1;
        let mut parts = Vec::new();
        let mut text_start = self.pos;
        loop {
            match self.peek() {
                None => return self.err("unclosed quote in an attribute value", open, self.pos),
                Some(c) if c == quote => {
                    if self.pos > text_start {
                        parts.push(ValuePart::Text {
                            data: self.src[text_start..self.pos].to_string(),
                        });
                    }
                    self.pos += 1;
                    return Ok(parts);
                }
                Some(b'{') => {
                    if self.pos > text_start {
                        parts.push(ValuePart::Text {
                            data: self.src[text_start..self.pos].to_string(),
                        });
                    }
                    self.pos += 1;
                    let expr = self.read_expr_until_brace()?;
                    parts.push(ValuePart::Expr { expr });
                    text_start = self.pos;
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    // -------------------------------------------------------------- mustache

    fn parse_mustache(&mut self) -> PResult<Node> {
        let start = self.pos;
        if self.starts_with("{#if") && self.boundary_after(4) {
            return self.parse_if();
        }
        if self.starts_with("{#each") && self.boundary_after(6) {
            return self.parse_each();
        }
        if self.starts_with("{#await") && self.boundary_after(7) {
            return self.parse_await();
        }
        if self.starts_with("{#snippet") && self.boundary_after(9) {
            return self.parse_snippet();
        }
        if self.starts_with("{@render") && self.boundary_after(8) {
            self.pos += 8;
            let expr = self.read_expr_until_brace()?;
            return Ok(Node::Render {
                expr,
                span: Span::new(start, self.pos),
            });
        }
        if self.starts_with("{#") || self.starts_with("{@") {
            let mut tmp = Parser {
                src: self.src,
                b: self.b,
                pos: self.pos + 2,
                script: None,
                host_script: None,
                style: None,
            };
            let word = tmp.read_name();
            let sigil = &self.src[start + 1..start + 2];
            // Svelte's blocks Wingfold lacks: what to write instead.
            let hint = match (sigil, word) {
                ("@", "html") => " (HTML strings cannot be inserted; build it with elements)",
                ("@", "const") => " (make the value with $derived or a function in <script>)",
                ("@", "debug") => " (use $effect(() => console.log(value)))",
                ("#", "key") => " (recreate with {#if} or the key of {#each})",
                _ => "",
            };
            return self.err(
                format!("there is no `{{{sigil}{word}}}` syntax{hint}"),
                start,
                tmp.pos,
            );
        }
        self.pos += 1;
        let expr = self.read_expr_until_brace()?;
        Ok(Node::Expr {
            expr,
            span: Span::new(start, self.pos),
        })
    }

    fn boundary_after(&self, len: usize) -> bool {
        self.b
            .get(self.pos + len)
            .is_none_or(|c| c.is_ascii_whitespace() || *c == b'}')
    }

    fn parse_if(&mut self) -> PResult<Node> {
        let start = self.pos;
        self.pos += 4;
        let mut test = self.read_expr_until_brace()?;
        let mut branches = Vec::new();
        let mut alternate = None;
        loop {
            let body = self.parse_fragment(false)?;
            branches.push(IfBranch { test, body });
            if self.starts_with("{:else") {
                self.pos += 6;
                self.skip_ws();
                if self.starts_with("if") && self.boundary_after(2) {
                    self.pos += 2;
                    test = self.read_expr_until_brace()?;
                    continue;
                }
                self.expect("}")?;
                alternate = Some(self.parse_fragment(false)?);
            }
            self.close_block("if", start)?;
            break;
        }
        Ok(Node::If(IfBlock {
            branches,
            alternate,
            span: Span::new(start, self.pos),
        }))
    }

    fn close_block(&mut self, name: &str, start: usize) -> PResult<()> {
        let close = format!("{{/{name}");
        if !self.starts_with(&close) {
            return self.err(
                format!("{{#{name}}} is not closed with {{/{name}}}"),
                start,
                self.pos,
            );
        }
        self.pos += close.len();
        self.skip_ws();
        self.expect("}")
    }

    fn parse_each(&mut self) -> PResult<Node> {
        let start = self.pos;
        self.pos += 6;
        let header_start = self.pos;
        let header_end = self.find_expr_end(header_start)?;
        let header = &self.src[header_start..header_end];
        self.pos = header_end + 1;

        let as_at = find_top_level(header, " as ").ok_or(ParseError {
            message: "write it as `{#each list as item}`".into(),
            span: Span::new(start, self.pos),
        })?;
        let list = sub_expr(header, header_start, 0, as_at);
        let rest_start = as_at + 4;
        let mut rest_end = header.len();

        // Optional `(key)` at the end.
        let mut key = None;
        let trimmed_end = header[..rest_end].trim_end().len();
        if header[..trimmed_end].ends_with(')') {
            if let Some(open) = matching_open_paren(header, trimmed_end - 1) {
                if open > rest_start {
                    key = Some(sub_expr(header, header_start, open + 1, trimmed_end - 1));
                    rest_end = open;
                }
            }
        }

        // `item` or `item, index`
        let rest = &header[rest_start..rest_end];
        let (item, index) = match find_top_level(rest, ",") {
            Some(c) => (
                rest[..c].trim().to_string(),
                Some(rest[c + 1..].trim().to_string()),
            ),
            None => (rest.trim().to_string(), None),
        };
        if item.is_empty() || list.code.is_empty() {
            return self.err("write it as `{#each list as item}`", start, self.pos);
        }

        let body = self.parse_fragment(false)?;
        let mut fallback = None;
        if self.starts_with("{:else") {
            self.pos += 6;
            self.skip_ws();
            self.expect("}")?;
            fallback = Some(self.parse_fragment(false)?);
        }
        self.close_block("each", start)?;
        Ok(Node::Each(EachBlock {
            list,
            item,
            index: index.filter(|s| !s.is_empty()),
            key,
            body,
            fallback,
            span: Span::new(start, self.pos),
        }))
    }

    fn parse_await(&mut self) -> PResult<Node> {
        let start = self.pos;
        self.pos += 7;
        let header_start = self.pos;
        let header_end = self.find_expr_end(header_start)?;
        let header = &self.src[header_start..header_end];
        self.pos = header_end + 1;
        // `{#await p}`, `{#await p then v}`, `{#await p catch e}`
        let (promise, first) = match (
            find_top_level(header, " then "),
            find_top_level(header, " catch "),
        ) {
            (Some(t), _) => (
                sub_expr(header, header_start, 0, t),
                Some(("then", header[t + 6..].trim().to_string())),
            ),
            (None, Some(c)) => (
                sub_expr(header, header_start, 0, c),
                Some(("catch", header[c + 7..].trim().to_string())),
            ),
            (None, None) => (sub_expr(header, header_start, 0, header.len()), None),
        };
        if promise.code.trim().is_empty() {
            return self.err("write it as `{#await value}`", start, self.pos);
        }
        let (mut pending, mut then, mut catch) = (None, None, None);
        let mut section = first;
        if section.is_none() {
            pending = Some(self.parse_fragment(false)?);
        }
        loop {
            match section.take() {
                Some(("then", pattern)) => {
                    then = Some(AwaitBranch {
                        pattern,
                        body: self.parse_fragment(false)?,
                    })
                }
                Some((_, pattern)) => {
                    catch = Some(AwaitBranch {
                        pattern,
                        body: self.parse_fragment(false)?,
                    })
                }
                None => {}
            }
            // `{:then v}` / `{:catch e}`
            let kw = if self.starts_with("{:then") && self.boundary_after(6) {
                "then"
            } else if self.starts_with("{:catch") && self.boundary_after(7) {
                "catch"
            } else {
                break;
            };
            let at = self.pos;
            if (kw == "then" && then.is_some()) || (kw == "catch" && catch.is_some()) {
                return self.err(format!("two {{:{kw}}} blocks"), at, at + kw.len() + 2);
            }
            self.pos += kw.len() + 2;
            let end = self.find_expr_end(self.pos)?;
            let pattern = self.src[self.pos..end].trim().to_string();
            self.pos = end + 1;
            section = Some((kw, pattern));
        }
        self.close_block("await", start)?;
        Ok(Node::Await(AwaitBlock {
            promise,
            pending,
            then,
            catch,
            span: Span::new(start, self.pos),
        }))
    }

    fn parse_snippet(&mut self) -> PResult<Node> {
        let start = self.pos;
        self.pos += 9;
        self.skip_ws();
        let name = self.read_name().to_string();
        if name.is_empty() {
            return self.err("missing snippet name", start, self.pos);
        }
        self.skip_ws();
        self.expect("(")?;
        let pstart = self.pos;
        let close = match matching_close_paren(self.src, pstart - 1) {
            Some(c) => c,
            None => {
                return self.err(
                    "the `(` of the snippet's parameters is not closed",
                    pstart - 1,
                    self.b.len(),
                )
            }
        };
        let params = self.src[pstart..close].trim().to_string();
        self.pos = close + 1;
        self.skip_ws();
        self.expect("}")?;
        let body = self.parse_fragment(false)?;
        self.close_block("snippet", start)?;
        Ok(Node::Snippet(SnippetBlock {
            name,
            params,
            body,
            span: Span::new(start, self.pos),
        }))
    }
}

// ------------------------------------------------------------ string helpers

/// Finds `needle` in `s` outside of brackets and string literals (last match).
fn find_top_level(s: &str, needle: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut found = None;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == b'\\' {
                i += 1;
            } else if c == q {
                quote = None;
            }
        } else {
            match c {
                b'\'' | b'"' | b'`' => quote = Some(c),
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                _ if depth == 0 && s[i..].starts_with(needle) => found = Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    found
}

fn matching_open_paren(s: &str, close: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0i32;
    let mut i = close as isize;
    while i >= 0 {
        match b[i as usize] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i as usize);
                }
            }
            _ => {}
        }
        i -= 1;
    }
    None
}

fn matching_close_paren(s: &str, open: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0i32;
    for (i, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Builds an `Expr` from `s[from..to]`, trimmed, with an absolute span.
fn sub_expr(s: &str, base: usize, from: usize, to: usize) -> Expr {
    let raw = &s[from..to];
    let lead = raw.len() - raw.trim_start().len();
    let code = raw.trim();
    let start = base + from + lead;
    Expr {
        code: code.to_string(),
        span: Span::new(start, start + code.len()),
    }
}
