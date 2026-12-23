//! Scopes a component's CSS by adding its class to the last compound of
//! every selector. `:global(...)` opts a selector out.
//!
//! ```text
//! p, .a > b:hover { … }   →   p.wf-1a2b3c, .a > b.wf-1a2b3c:hover { … }
//! :global(body) { … }      →   body { … }
//! ```

pub fn scope_css(css: &str, class: &str) -> String {
    let mut out = String::with_capacity(css.len() + 64);
    scope_block(css, class, &mut out);
    out
}

fn scope_block(css: &str, class: &str, out: &mut String) {
    let b = css.as_bytes();
    let mut i = 0;
    while i < b.len() {
        // Copy whitespace and comments.
        if b[i].is_ascii_whitespace() {
            out.push(b[i] as char);
            i += 1;
            continue;
        }
        if css[i..].starts_with("/*") {
            let end = css[i + 2..].find("*/").map_or(css.len(), |e| i + 2 + e + 2);
            out.push_str(&css[i..end]);
            i = end;
            continue;
        }
        if b[i] == b'}' {
            // Stray closing brace: keep as is.
            out.push('}');
            i += 1;
            continue;
        }
        // Prelude up to `{` or `;`.
        let start = i;
        while i < b.len() && b[i] != b'{' && b[i] != b';' {
            i += 1;
        }
        let prelude = css[start..i].trim();
        if i >= b.len() {
            out.push_str(&css[start..]);
            return;
        }
        if b[i] == b';' {
            out.push_str(&css[start..=i]);
            i += 1;
            continue;
        }
        let body_start = i + 1;
        let body_end = matching_brace(b, i);
        let body = &css[body_start..body_end.min(css.len())];
        i = (body_end + 1).min(css.len());

        if let Some(at) = prelude.strip_prefix('@') {
            let name = at
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .next()
                .unwrap_or("");
            out.push_str(prelude);
            out.push_str(" {");
            if matches!(
                name,
                "media" | "supports" | "container" | "layer" | "scope" | "document"
            ) {
                scope_block(body, class, out);
            } else {
                out.push_str(body);
            }
            out.push('}');
        } else {
            let selectors: Vec<String> = split_top_level(prelude, ',')
                .iter()
                .map(|s| scope_selector(s.trim(), class))
                .collect();
            out.push_str(&selectors.join(", "));
            out.push_str(" {");
            out.push_str(body);
            out.push('}');
        }
    }
}

fn matching_brace(b: &[u8], open: usize) -> usize {
    let mut depth = 0;
    let mut i = open;
    while i < b.len() {
        match b[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            b'"' | b'\'' => {
                let q = b[i];
                i += 1;
                while i < b.len() && b[i] != q {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    b.len()
}

fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            c if c == sep && depth == 0 => {
                parts.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn scope_selector(sel: &str, class: &str) -> String {
    if sel.contains(":global(") {
        // Unwrap every :global(...) and leave the selector unscoped.
        let mut out = String::new();
        let mut rest = sel;
        while let Some(pos) = rest.find(":global(") {
            out.push_str(&rest[..pos]);
            let inner_start = pos + ":global(".len();
            let mut depth = 1;
            let mut end = inner_start;
            for (i, c) in rest[inner_start..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = inner_start + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            out.push_str(&rest[inner_start..end]);
            rest = &rest[(end + 1).min(rest.len())..];
        }
        out.push_str(rest);
        return out;
    }

    // Find the start of the last compound selector.
    let b = sel.as_bytes();
    let mut depth = 0;
    let mut last_start = 0;
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b' ' | b'>' | b'+' | b'~' if depth == 0 => last_start = i + 1,
            _ => {}
        }
    }
    // Insert before the first pseudo-class/element of that compound.
    let compound = &sel[last_start..];
    let mut depth = 0;
    let mut insert_at = sel.len();
    for (i, c) in compound.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ':' if depth == 0 => {
                insert_at = last_start + i;
                break;
            }
            _ => {}
        }
    }
    format!("{}.{class}{}", &sel[..insert_at], &sel[insert_at..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoping() {
        assert_eq!(scope_css("p { color: red }", "s"), "p.s { color: red }");
        assert_eq!(
            scope_css(".a > b:hover, i::before {x:1}", "s"),
            ".a > b.s:hover, i.s::before {x:1}"
        );
        assert_eq!(scope_css(":global(body) { m: 0 }", "s"), "body { m: 0 }");
        assert_eq!(
            scope_css("@media (max-width: 1px) { p { a: b } }", "s"),
            "@media (max-width: 1px) { p.s { a: b } }"
        );
        assert_eq!(
            scope_css("@keyframes k { from { o: 0 } }", "s"),
            "@keyframes k { from { o: 0 } }"
        );
        assert_eq!(
            scope_css("a[href=\"x y\"] { }", "s"),
            "a[href=\"x y\"].s { }"
        );
    }
}
