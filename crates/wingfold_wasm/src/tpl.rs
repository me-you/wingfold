//! A block's HTML skeleton as a ByteMod template (SPEC.md 4.1): structured
//! data that `CLONE_TEMPLATE` copies, instead of a string for `innerHTML`.
//!
//! The HTML comes from the compiler (`wingfold_ir`), so it has a small, known
//! shape: elements with double-quoted attributes, text, and `<!>` anchors.
//! The browser's HTML parser adjusts some markup on its own (`<tbody>` in
//! tables, `<p>` closed by a `<div>`, foreign content in `<svg>`, …). A block
//! whose HTML could be adjusted, or that uses a character reference not known
//! here, gets no template (`None`) and keeps the JS path, so both paths always
//! build the same DOM.

use crate::tree::Strings;

/// A node of the HTML as the browser's parser would build it.
#[derive(Debug, Clone, PartialEq)]
enum H {
    El {
        tag: String,
        attrs: Vec<(String, String)>,
        kids: Vec<H>,
    },
    Text(String),
    /// `<!>`: an anchor for dynamic content.
    Anchor,
}

/// Where a marked node is in the HTML template (for hydration, which takes
/// over the server's nodes through the HTML template).
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// 0: the node at `path`. 1: the text node of the text slot whose `<!>`
    /// anchor is at `path` (it sits right before the anchor).
    pub kind: u8,
    pub path: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct Template {
    /// The template in the format of SPEC.md 4.1.
    pub words: Vec<u32>,
    /// One per marked place (mark `k` gets the ID `node + 1 + k`).
    pub marks: Vec<Mark>,
    /// The mark of each top-level node, in order.
    pub roots: Vec<u32>,
    /// The mark of each binding target, in the order of the bindings given.
    pub targets: Vec<u32>,
}

/// What a binding needs from the template: its node's path in the HTML, and
/// whether it is a text slot (a `<!>` whose text node goes right before it).
pub struct Target<'a> {
    pub path: &'a [u32],
    pub text_slot: bool,
}

/// Elements the HTML parser may restructure, or whose content is not parsed
/// as markup: their blocks keep the HTML path.
const UNSAFE: &[&str] = &[
    "table",
    "caption",
    "colgroup",
    "col",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "select",
    "option",
    "optgroup",
    "datalist",
    "textarea",
    "title",
    "script",
    "style",
    "template",
    "pre",
    "listing",
    "xmp",
    "iframe",
    "noscript",
    "noembed",
    "noframes",
    "plaintext",
    "html",
    "head",
    "body",
    "frameset",
    "frame",
    "image",
    "svg",
    "math",
    "nobr",
    "ruby",
    "rb",
    "rp",
    "rt",
    "rtc",
    "frameset",
    "keygen",
    "menuitem",
    "search",
];

/// Elements that close an open `<p>` (it ends before them).
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "dialog",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "section",
    "ul",
    "center",
    "dir",
];

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Character references the parser decodes.
fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        "divide" => '÷',
        "laquo" => '«',
        "raquo" => '»',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "euro" => '€',
        "yen" => '¥',
        "pound" => '£',
        "cent" => '¢',
        "deg" => '°',
        "plusmn" => '±',
        "sect" => '§',
        "para" => '¶',
        "check" => '✓',
        _ => return None,
    })
}

/// Text or an attribute value with its character references decoded.
/// `None` for a reference not known here (the HTML path stays in charge).
fn decode(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '#'))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        if name.is_empty() {
            // A lone `&` stays as it is.
            out.push('&');
            continue;
        }
        // Without `;` the parser may still decode some names: leave those to it.
        if !rest[end..].starts_with(';') {
            return None;
        }
        let c = if let Some(n) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(n, 16).ok().and_then(char::from_u32)?
        } else if let Some(n) = name.strip_prefix('#') {
            n.parse::<u32>().ok().and_then(char::from_u32)?
        } else {
            entity(name)?
        };
        // The parser replaces these; leave them to it.
        if c == '\0' || ('\u{80}'..='\u{9f}').contains(&c) {
            return None;
        }
        out.push(c);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    /// Children until `</close>` (or the end, for the top level).
    fn nodes(&mut self, close: Option<&str>, parents: &[String]) -> Option<Vec<H>> {
        let mut out: Vec<H> = Vec::new();
        loop {
            if self.i >= self.s.len() {
                return close.is_none().then_some(out);
            }
            if let Some(r) = self.rest().strip_prefix("</") {
                let name_end = r.find('>')?;
                let name = &r[..name_end];
                if Some(name) != close {
                    return None;
                }
                self.i += 2 + name_end + 1;
                return Some(out);
            }
            if self.rest().starts_with("<!>") {
                self.i += 3;
                out.push(H::Anchor);
                continue;
            }
            if self.rest().starts_with("<!") || self.rest().starts_with("<?") {
                return None;
            }
            if self.rest().starts_with('<') {
                out.push(self.element(parents)?);
                continue;
            }
            let end = self.rest().find('<').unwrap_or(self.rest().len());
            let text = decode(&self.rest()[..end])?;
            self.i += end;
            // The parser merges adjacent text.
            match out.last_mut() {
                Some(H::Text(t)) => t.push_str(&text),
                _ if !text.is_empty() => out.push(H::Text(text)),
                _ => {}
            }
        }
    }

    fn element(&mut self, parents: &[String]) -> Option<H> {
        self.i += 1;
        let r = self.rest();
        let name_end = r.find([' ', '>'])?;
        let tag = r[..name_end].to_string();
        self.i += name_end;
        if tag.is_empty()
            || !tag
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || !tag.as_bytes()[0].is_ascii_lowercase()
            || UNSAFE.contains(&tag.as_str())
        {
            return None;
        }
        let parent = parents.last().map(String::as_str);
        // Nesting the parser does not keep.
        let reopen = |t: &str| parents.iter().any(|p| p == t);
        if (parent == Some("p") && CLOSES_P.contains(&tag.as_str()))
            || (tag == "a" && reopen("a"))
            || (tag == "button" && reopen("button"))
            || (tag == "form" && reopen("form"))
            || (tag == "li" && parent == Some("li"))
            || (matches!(tag.as_str(), "dd" | "dt") && matches!(parent, Some("dd" | "dt")))
            || (tag.len() == 2
                && tag.starts_with('h')
                && parent.is_some_and(|p| p.len() == 2 && p.starts_with('h') && p != "hr"))
        {
            return None;
        }
        let mut attrs: Vec<(String, String)> = Vec::new();
        loop {
            let r = self.rest();
            if r.starts_with('>') {
                self.i += 1;
                break;
            }
            let r2 = r.strip_prefix(' ')?;
            self.i += 1;
            let end = r2.find(['=', ' ', '>'])?;
            let name = r2[..end].to_string();
            if name.is_empty() || name.contains(['"', '\'', '<', '/']) {
                return None;
            }
            self.i += end;
            let mut value = String::new();
            if let Some(r3) = self.rest().strip_prefix("=\"") {
                let close = r3.find('"')?;
                value = decode(&r3[..close].replace("&quot;", "\""))?;
                self.i += 2 + close + 1;
            }
            // The parser keeps the first of duplicate attributes, and lowercases names.
            let lower = name.to_ascii_lowercase();
            if attrs.iter().any(|(n, _)| *n == lower) {
                return None;
            }
            attrs.push((lower, value));
        }
        if VOID.contains(&tag.as_str()) {
            return Some(H::El {
                tag,
                attrs,
                kids: Vec::new(),
            });
        }
        let mut inner = parents.to_vec();
        inner.push(tag.clone());
        let kids = self.nodes(Some(&tag), &inner)?;
        Some(H::El { tag, attrs, kids })
    }
}

fn parse(html: &str) -> Option<Vec<H>> {
    Parser { s: html, i: 0 }.nodes(None, &[])
}

/// A node of the template as `CLONE_TEMPLATE` builds it: the HTML's nodes,
/// plus an empty text node before each text slot's anchor.
struct S {
    kind: SKind,
    kids: Vec<S>,
    /// Where it comes from in the HTML template.
    origin: Mark,
}

enum SKind {
    El { tag: u32, attrs: Vec<(u32, u32)> },
    Text(u32),
    Comment,
}

fn structure(nodes: &[H], at: &[u32], slots: &[Vec<u32>], strings: &mut Strings) -> Vec<S> {
    let mut out = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        let mut path = at.to_vec();
        path.push(i as u32);
        match n {
            H::El { tag, attrs, kids } => out.push(S {
                kind: SKind::El {
                    tag: strings.intern(tag),
                    attrs: attrs
                        .iter()
                        .map(|(k, v)| (strings.intern(k), strings.intern(v)))
                        .collect(),
                },
                kids: structure(kids, &path, slots, strings),
                origin: Mark { kind: 0, path },
            }),
            H::Text(t) => out.push(S {
                kind: SKind::Text(strings.intern(t)),
                kids: Vec::new(),
                origin: Mark { kind: 0, path },
            }),
            H::Anchor => {
                if slots.contains(&path) {
                    out.push(S {
                        kind: SKind::Text(0),
                        kids: Vec::new(),
                        origin: Mark {
                            kind: 1,
                            path: path.clone(),
                        },
                    });
                }
                out.push(S {
                    kind: SKind::Comment,
                    kids: Vec::new(),
                    origin: Mark { kind: 0, path },
                });
            }
        }
    }
    out
}

fn emit(nodes: &[S], words: &mut Vec<u32>) {
    for n in nodes {
        match &n.kind {
            SKind::El { tag, attrs } => {
                words.extend([1, 0, *tag, attrs.len() as u32]);
                for (k, v) in attrs {
                    words.extend([*k, *v]);
                }
                words.push(n.kids.len() as u32);
                emit(&n.kids, words);
            }
            SKind::Text(t) => words.extend([2, *t]),
            SKind::Comment => words.extend([3, 0]),
        }
    }
}

/// The path (in the template) of the node that came from `origin`.
fn find(nodes: &[S], origin: &Mark, at: &mut Vec<u32>) -> bool {
    for (i, n) in nodes.iter().enumerate() {
        at.push(i as u32);
        if n.origin == *origin || find(&n.kids, origin, at) {
            return true;
        }
        at.pop();
    }
    false
}

/// The template of a block, or `None` if its HTML could be built differently by
/// the browser's parser (the block then keeps the HTML path).
pub fn build(html: &str, targets: &[Target], strings: &mut Strings) -> Option<Template> {
    let h = parse(html)?;
    // Every target must be a node of the HTML (and a text slot an anchor).
    for t in targets {
        let mut list = &h;
        let mut node = None;
        for &i in t.path {
            let n = list.get(i as usize)?;
            node = Some(n);
            list = match n {
                H::El { kids, .. } => kids,
                _ => &EMPTY,
            };
        }
        match (node?, t.text_slot) {
            (H::Anchor, true) | (H::El { .. }, false) => {}
            _ => return None,
        }
    }
    let slots: Vec<Vec<u32>> = targets
        .iter()
        .filter(|t| t.text_slot)
        .map(|t| t.path.to_vec())
        .collect();
    let tree = structure(&h, &[], &slots, strings);
    let mut marks: Vec<Mark> = Vec::new();
    let mut mark = |m: Mark| -> u32 {
        if let Some(i) = marks.iter().position(|x| *x == m) {
            return i as u32;
        }
        marks.push(m);
        marks.len() as u32 - 1
    };
    let roots: Vec<u32> = tree.iter().map(|n| mark(n.origin.clone())).collect();
    let targets: Vec<u32> = targets
        .iter()
        .map(|t| {
            mark(Mark {
                kind: t.text_slot as u8,
                path: t.path.to_vec(),
            })
        })
        .collect();
    let mut words = vec![tree.len() as u32];
    emit(&tree, &mut words);
    words.push(marks.len() as u32);
    for m in &marks {
        let mut at = Vec::new();
        if !find(&tree, m, &mut at) {
            return None;
        }
        words.push(at.len() as u32);
        words.extend(at);
    }
    Some(Template {
        words,
        marks,
        roots,
        targets,
    })
}

static EMPTY: Vec<H> = Vec::new();

#[cfg(test)]
mod tests {
    use super::*;

    fn tpl(html: &str, targets: &[Target]) -> Option<(Template, Strings)> {
        let mut s = Strings::new();
        build(html, targets, &mut s).map(|t| (t, s))
    }

    #[test]
    fn elements_text_and_slots() {
        // `<p><!> more</p>`: the text slot gets an empty text node before its anchor.
        let (t, s) = tpl(
            "<p class=\"a &amp; b\"><!> more</p>",
            &[Target {
                path: &[0, 0],
                text_slot: true,
            }],
        )
        .unwrap();
        let id = |v: &str| s.list.iter().position(|x| x == v).unwrap() as u32;
        assert_eq!(
            t.words,
            vec![
                1, // one root
                1,
                0,
                id("p"),
                1,
                id("class"),
                id("a & b"),
                3, // <p class="a & b"> with 3 children
                2,
                0, // the slot's text node
                3,
                0, // the anchor
                2,
                id(" more"),
                2, // two marks: the root, then the slot
                1,
                0,
                2,
                0,
                0,
            ]
        );
        assert_eq!(t.roots, vec![0]);
        assert_eq!(t.targets, vec![1]);
        assert_eq!(
            t.marks[1],
            Mark {
                kind: 1,
                path: vec![0, 0]
            }
        );
    }

    #[test]
    fn a_root_that_is_also_a_target_has_one_mark() {
        let (t, _) = tpl(
            "<b></b><i></i>",
            &[Target {
                path: &[1],
                text_slot: false,
            }],
        )
        .unwrap();
        assert_eq!(t.roots, vec![0, 1]);
        assert_eq!(t.targets, vec![1]);
        let (t, _) = tpl(
            "<!>",
            &[Target {
                path: &[0],
                text_slot: true,
            }],
        )
        .unwrap();
        // The slot's text node and the anchor are both top-level.
        assert_eq!(t.roots, vec![0, 1]);
        assert_eq!(t.targets, vec![0]);
    }

    #[test]
    fn markup_the_parser_would_change_keeps_the_html_path() {
        for html in [
            "<table><tr><td></td></tr></table>",
            "<p><div></div></p>",
            "<a><a></a></a>",
            "<ul><li><li></li></li></ul>",
            "<svg><circle></circle></svg>",
            "<pre>\nx</pre>",
            "<p>&unknownentity;</p>",
            "<p>&copy 2026</p>",
            "<div a=\"1\" a=\"2\"></div>",
        ] {
            assert!(tpl(html, &[]).is_none(), "{html}");
        }
        assert!(tpl("<p>Tom &amp; Jerry & co &#169; &#x2122;</p>", &[]).is_some());
        assert!(tpl("<input disabled><br>", &[]).is_some());
    }
}
