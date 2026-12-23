//! A Vue single-file component's blocks (`<template>`, `<script>`, `<style>`)
//! and its template's tree. Text is kept as written (entities, whitespace): the
//! converter copies it, it does not interpret it.

/// A top-level block: its tag's attributes and where its content is.
pub struct Block {
    pub tag: String,
    pub attrs: Vec<(String, Option<String>)>,
    /// Where the block's `<` is.
    pub start: usize,
    pub content_start: usize,
    pub content_end: usize,
}

impl Block {
    pub fn attr(&self, name: &str) -> Option<Option<&str>> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_deref())
    }
    pub fn has(&self, name: &str) -> bool {
        self.attr(name).is_some()
    }
    pub fn lang(&self) -> Option<&str> {
        self.attr("lang").flatten()
    }
    pub fn content<'s>(&self, src: &'s str) -> &'s str {
        &src[self.content_start..self.content_end]
    }
}

/// The top-level blocks, in order.
pub fn blocks(src: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if src[i..].starts_with("<!--") {
            i = src[i..].find("-->").map(|e| i + e + 3).unwrap_or(b.len());
            continue;
        }
        if b[i] != b'<' || !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        let (tag, attrs, open_end, self_closing) = open_tag(src, i);
        if self_closing {
            i = open_end;
            continue;
        }
        let close = format!("</{tag}");
        let content_end = if tag == "template" {
            // Nested <template>s: the one that closes this.
            let mut depth = 1;
            let mut j = open_end;
            loop {
                let Some(next) = src[j..].find("template") else {
                    break src.len();
                };
                let at = j + next;
                if at >= 2 && &src[at - 2..at] == "</" {
                    depth -= 1;
                    if depth == 0 {
                        break at - 2;
                    }
                } else if at >= 1 && &src[at - 1..at] == "<" {
                    let (_, _, e, sc) = open_tag(src, at - 1);
                    if !sc {
                        depth += 1;
                    }
                    j = e;
                    continue;
                }
                j = at + 8;
            }
        } else {
            src[open_end..]
                .find(&close)
                .map(|e| open_end + e)
                .unwrap_or(src.len())
        };
        out.push(Block {
            tag: tag.clone(),
            attrs,
            start: i,
            content_start: open_end,
            content_end,
        });
        i = src[content_end..]
            .find('>')
            .map(|e| content_end + e + 1)
            .unwrap_or(src.len());
    }
    out
}

/// `<tag a="1" b>` at `at`: its name, attributes, where it ends, whether it is `/>`.
fn open_tag(src: &str, at: usize) -> (String, Vec<(String, Option<String>)>, usize, bool) {
    let mut p = Reader { src, i: at + 1 };
    let tag = p.take_while(|c| !c.is_whitespace() && c != '>' && c != '/');
    let mut attrs = Vec::new();
    loop {
        p.skip_ws();
        if p.eat("/>") {
            return (tag, attrs, p.i, true);
        }
        if p.eat(">") || p.done() {
            return (tag, attrs, p.i, false);
        }
        let (a, _) = p.attr();
        attrs.push((a.name, a.value));
    }
}

struct Reader<'s> {
    src: &'s str,
    i: usize,
}

impl Reader<'_> {
    fn done(&self) -> bool {
        self.i >= self.src.len()
    }
    fn rest(&self) -> &str {
        &self.src[self.i..]
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.rest().starts_with(s) {
            self.i += s.len();
            true
        } else {
            false
        }
    }
    fn skip_ws(&mut self) {
        while let Some(c) = self.rest().chars().next() {
            if !c.is_whitespace() {
                break;
            }
            self.i += c.len_utf8();
        }
    }
    fn take_while(&mut self, f: impl Fn(char) -> bool) -> String {
        let start = self.i;
        while let Some(c) = self.rest().chars().next() {
            if !f(c) {
                break;
            }
            self.i += c.len_utf8();
        }
        self.src[start..self.i].to_string()
    }
    /// An attribute: `name`, `name="v"`, `name='v'`, `name=v`.
    fn attr(&mut self) -> (Attr, ()) {
        let start = self.i;
        let mut name = self.take_while(|c| !c.is_whitespace() && c != '=' && c != '>' && c != '/');
        if name.is_empty() {
            // a stray `/`
            let c = self.rest().chars().next().unwrap_or(' ');
            self.i += c.len_utf8();
            name = c.to_string();
        }
        let mut value = None;
        self.skip_ws_if_eq();
        if self.eat("=") {
            self.skip_ws();
            let q = self.rest().chars().next();
            if q == Some('"') || q == Some('\'') {
                let q = q.unwrap();
                self.i += 1;
                let v = self.take_while(|c| c != q);
                self.i = (self.i + 1).min(self.src.len());
                value = Some(v);
            } else {
                value = Some(self.take_while(|c| !c.is_whitespace() && c != '>'));
            }
        }
        (
            Attr {
                name,
                value,
                start,
                end: self.i,
            },
            (),
        )
    }
    /// Spaces before an `=` (`a = "1"`).
    fn skip_ws_if_eq(&mut self) {
        let save = self.i;
        self.skip_ws();
        if !self.rest().starts_with('=') {
            self.i = save;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Attr {
    pub name: String,
    pub value: Option<String>,
    pub start: usize,
    pub end: usize,
}

/// What an element is to Vue.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Element,
    Component,
    Slot,
    Template,
}

#[derive(Debug)]
pub enum TNode {
    Element(El),
    /// As written (entities and whitespace kept).
    Text {
        start: usize,
        end: usize,
    },
    Comment {
        start: usize,
        end: usize,
        content: String,
    },
    /// `{{ expr }}`
    Interp {
        start: usize,
        end: usize,
        expr: String,
    },
}

#[derive(Debug)]
pub struct El {
    pub tag: String,
    pub kind: Kind,
    pub attrs: Vec<Attr>,
    pub children: Vec<TNode>,
    pub start: usize,
    pub end: usize,
}

impl TNode {
    pub fn start(&self) -> usize {
        match self {
            TNode::Element(e) => e.start,
            TNode::Text { start, .. }
            | TNode::Comment { start, .. }
            | TNode::Interp { start, .. } => *start,
        }
    }
    pub fn end(&self) -> usize {
        match self {
            TNode::Element(e) => e.end,
            TNode::Text { end, .. } | TNode::Comment { end, .. } | TNode::Interp { end, .. } => {
                *end
            }
        }
    }
}

/// A directive of an element: `v-name:arg.mod="exp"`, `:arg`, `@arg`, `#arg`.
#[derive(Debug, Clone)]
pub struct Dir {
    pub name: String,
    pub arg: Option<String>,
    /// `:[key]`: a dynamic argument.
    pub dynamic: bool,
    pub mods: Vec<String>,
    pub exp: Option<String>,
    pub raw: String,
    pub start: usize,
    pub end: usize,
}

pub fn directive(a: &Attr) -> Option<Dir> {
    let n = a.name.as_str();
    let (name, rest) = if let Some(r) = n.strip_prefix("v-") {
        match r.find(':') {
            Some(c) => (r[..c].to_string(), Some(&r[c + 1..])),
            None => match r.find('.') {
                Some(d) => (r[..d].to_string(), Some(&r[d..])),
                None => (r.to_string(), None),
            },
        }
    } else if let Some(r) = n.strip_prefix(':') {
        ("bind".to_string(), Some(r))
    } else if let Some(r) = n.strip_prefix('@') {
        ("on".to_string(), Some(r))
    } else if let Some(r) = n.strip_prefix('#') {
        ("slot".to_string(), Some(r))
    } else {
        let r = n.strip_prefix('.')?;
        ("bind".to_string(), Some(r))
    };
    let mut arg = None;
    let mut mods = Vec::new();
    let mut dynamic = false;
    if let Some(rest) = rest {
        let (a_part, m_part) = if let Some(r) = rest.strip_prefix('[') {
            dynamic = true;
            match r.find(']') {
                Some(e) => (&rest[..e + 2], &rest[e + 2..]),
                None => (rest, ""),
            }
        } else if rest.starts_with('.') {
            ("", rest)
        } else {
            match rest.find('.') {
                Some(d) => (&rest[..d], &rest[d..]),
                None => (rest, ""),
            }
        };
        if !a_part.is_empty() {
            arg = Some(a_part.to_string());
        }
        mods = m_part
            .split('.')
            .filter(|m| !m.is_empty())
            .map(String::from)
            .collect();
    }
    Some(Dir {
        name,
        arg,
        dynamic,
        mods,
        exp: a.value.clone(),
        raw: a.name.clone(),
        start: a.start,
        end: a.end,
    })
}

impl El {
    pub fn dirs(&self) -> impl Iterator<Item = Dir> + '_ {
        self.attrs.iter().filter_map(directive)
    }
    pub fn dir(&self, name: &str) -> Option<Dir> {
        self.dirs().find(|d| d.name == name)
    }
    /// The element's own source (one line or several).
    pub fn source<'s>(&self, src: &'s str) -> &'s str {
        &src[self.start..self.end]
    }
}

const HTML_TAGS: &str = "html,body,base,head,link,meta,style,title,address,article,aside,footer,header,hgroup,h1,h2,h3,h4,h5,h6,nav,section,div,dd,dl,dt,figcaption,figure,picture,hr,img,li,main,ol,p,pre,ul,a,b,abbr,bdi,bdo,br,cite,code,data,dfn,em,i,kbd,mark,q,rp,rt,ruby,s,samp,small,span,strong,sub,sup,time,u,var,wbr,area,audio,map,track,video,embed,object,param,source,canvas,script,noscript,del,ins,caption,col,colgroup,table,thead,tbody,td,th,tr,button,datalist,fieldset,form,input,label,legend,meter,optgroup,option,output,progress,select,textarea,details,dialog,menu,summary,template,blockquote,iframe,tfoot,search";
const SVG_TAGS: &str = "svg,animate,animateMotion,animateTransform,circle,clipPath,color-profile,defs,desc,discard,ellipse,feBlend,feColorMatrix,feComponentTransfer,feComposite,feConvolveMatrix,feDiffuseLighting,feDisplacementMap,feDistantLight,feDropShadow,feFlood,feFuncA,feFuncB,feFuncG,feFuncR,feGaussianBlur,feImage,feMerge,feMergeNode,feMorphology,feOffset,fePointLight,feSpecularLighting,feSpotLight,feTile,feTurbulence,filter,foreignObject,g,hatch,hatchpath,image,line,linearGradient,marker,mask,mesh,meshgradient,meshpatch,meshrow,metadata,mpath,path,pattern,polygon,polyline,radialGradient,rect,set,solidcolor,stop,switch,symbol,text,textPath,tspan,unknown,use,view";
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

fn native(tag: &str) -> bool {
    HTML_TAGS.split(',').any(|t| t == tag) || SVG_TAGS.split(',').any(|t| t == tag) || tag == "math"
}

/// The template's nodes (offsets into `src`, the template's content).
pub fn parse_template(src: &str) -> Vec<TNode> {
    let mut p = Reader { src, i: 0 };
    children(&mut p, None)
}

fn children(p: &mut Reader, parent: Option<&str>) -> Vec<TNode> {
    let mut out = Vec::new();
    while !p.done() {
        let rest = p.rest();
        if rest.starts_with("</") {
            // The parent's end tag (or a stray one: it ends the parent too).
            if parent.is_some() {
                return out;
            }
            let start = p.i;
            p.i = p
                .rest()
                .find('>')
                .map(|e| p.i + e + 1)
                .unwrap_or(p.src.len());
            out.push(TNode::Text { start, end: start });
            continue;
        }
        if rest.starts_with("<!--") {
            let start = p.i;
            let end = rest.find("-->").map(|e| p.i + e + 3).unwrap_or(p.src.len());
            let content = p.src[start + 4..end.saturating_sub(3).max(start + 4)].to_string();
            p.i = end;
            out.push(TNode::Comment {
                start,
                end,
                content,
            });
            continue;
        }
        if rest.starts_with('<')
            && rest[1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            out.push(TNode::Element(element(p)));
            continue;
        }
        if let Some(inner) = rest.strip_prefix("{{") {
            let start = p.i;
            let close = inner.find("}}").map(|e| p.i + 2 + e).unwrap_or(p.src.len());
            let expr = p.src[start + 2..close].to_string();
            p.i = (close + 2).min(p.src.len());
            out.push(TNode::Interp {
                start,
                end: p.i,
                expr,
            });
            continue;
        }
        // Text up to the next tag or interpolation.
        let start = p.i;
        let mut j = rest.chars().next().map(char::len_utf8).unwrap_or(1);
        while start + j < p.src.len() {
            let r = &p.src[start + j..];
            if r.starts_with('<') || r.starts_with("{{") {
                break;
            }
            j += r.chars().next().unwrap().len_utf8();
        }
        p.i = start + j;
        out.push(TNode::Text { start, end: p.i });
    }
    out
}

fn element(p: &mut Reader) -> El {
    let start = p.i;
    p.i += 1;
    let tag = p.take_while(|c| !c.is_whitespace() && c != '>' && c != '/');
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        p.skip_ws();
        if p.eat("/>") {
            self_closing = true;
            break;
        }
        if p.eat(">") || p.done() {
            break;
        }
        attrs.push(p.attr().0);
    }
    let dirs: Vec<Dir> = attrs.iter().filter_map(directive).collect();
    let kind = if tag == "slot" {
        Kind::Slot
    } else if tag == "template"
        && dirs
            .iter()
            .any(|d| matches!(d.name.as_str(), "if" | "else-if" | "else" | "for" | "slot"))
    {
        Kind::Template
    } else if tag == "component" || !native(&tag) {
        Kind::Component
    } else {
        Kind::Element
    };
    let mut kids = Vec::new();
    if !self_closing && !VOID.contains(&tag.as_str()) {
        if matches!(tag.as_str(), "script" | "style") {
            let close = format!("</{tag}");
            let s = p.i;
            let e = p
                .rest()
                .find(&close)
                .map(|e| p.i + e)
                .unwrap_or(p.src.len());
            kids.push(TNode::Text { start: s, end: e });
            p.i = e;
        } else {
            kids = children(p, Some(&tag));
        }
        // The end tag.
        if p.rest().starts_with("</") {
            p.i = p
                .rest()
                .find('>')
                .map(|e| p.i + e + 1)
                .unwrap_or(p.src.len());
        }
    }
    El {
        tag,
        kind,
        attrs,
        children: kids,
        start,
        end: p.i,
    }
}
