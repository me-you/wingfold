//! Which namespace a block's elements belong to. A block (`{#if}`, `{#each}`, a snippet, …)
//! becomes a template of its own, and the browser reads `<path>` as an unknown HTML element
//! unless it is told that the template goes into an `<svg>`.

use wingfold_syntax::{Element, ElementKind, Fragment, Node};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub enum Namespace {
    #[default]
    Html,
    Svg,
    MathMl,
}

/// SVG's elements, without those HTML has too (`a`, `script`, `style`, `title`) and `svg`
/// itself, which the parser knows anywhere.
const SVG: &[&str] = &[
    "animate",
    "animateMotion",
    "animateTransform",
    "circle",
    "clipPath",
    "defs",
    "desc",
    "ellipse",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feImage",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
    "filter",
    "foreignObject",
    "g",
    "image",
    "line",
    "linearGradient",
    "marker",
    "mask",
    "metadata",
    "mpath",
    "path",
    "pattern",
    "polygon",
    "polyline",
    "radialGradient",
    "rect",
    "set",
    "stop",
    "switch",
    "symbol",
    "text",
    "textPath",
    "tspan",
    "use",
    "view",
];

/// MathML's elements, without `math` itself.
const MATHML: &[&str] = &[
    "annotation",
    "annotation-xml",
    "maction",
    "merror",
    "mfrac",
    "mi",
    "mmultiscripts",
    "mn",
    "mo",
    "mover",
    "mpadded",
    "mphantom",
    "mprescripts",
    "mroot",
    "mrow",
    "ms",
    "mspace",
    "msqrt",
    "mstyle",
    "msub",
    "msubsup",
    "msup",
    "mtable",
    "mtd",
    "mtext",
    "mtr",
    "munder",
    "munderover",
    "semantics",
];

fn is(name: &str, list: &[&str]) -> bool {
    list.iter().any(|t| t.eq_ignore_ascii_case(name))
}

/// What the tags at the top of a fragment say, for one whose place is not known here (a
/// component's own markup, a snippet, what a component is given). None: nothing does (text,
/// components, elements that HTML and SVG share).
pub(crate) fn of_tags(frag: &Fragment) -> Option<Namespace> {
    let mut found = None;
    let mut see = |ns: Option<Namespace>| match ns {
        // One HTML element decides: it cannot be anywhere in an <svg>.
        Some(Namespace::Html) => found = ns,
        Some(_) if found.is_none() => found = ns,
        _ => {}
    };
    for node in &frag.nodes {
        match node {
            Node::Element(el) if el.kind == ElementKind::Html => see(of_tag(el)),
            Node::If(b) => {
                b.branches.iter().for_each(|br| see(of_tags(&br.body)));
                b.alternate.iter().for_each(|f| see(of_tags(f)));
            }
            Node::Each(b) => {
                see(of_tags(&b.body));
                b.fallback.iter().for_each(|f| see(of_tags(f)));
            }
            Node::Await(b) => {
                b.pending.iter().for_each(|f| see(of_tags(f)));
                b.then.iter().for_each(|br| see(of_tags(&br.body)));
                b.catch.iter().for_each(|br| see(of_tags(&br.body)));
            }
            _ => {}
        }
    }
    found
}

fn of_tag(el: &Element) -> Option<Namespace> {
    if is(&el.name, SVG) {
        Some(Namespace::Svg)
    } else if is(&el.name, MATHML) {
        Some(Namespace::MathMl)
    } else if is(&el.name, &["a"]) {
        of_tags(&el.children)
    } else if is(&el.name, &["script", "style", "title"]) {
        None
    } else {
        Some(Namespace::Html)
    }
}

/// The namespace of what is inside `el`, which is in `own` (None: not known).
pub(crate) fn inside(el: &Element, own: Option<Namespace>) -> Namespace {
    if is(&el.name, &["svg"]) {
        return Namespace::Svg;
    }
    if is(&el.name, &["math"]) {
        return Namespace::MathMl;
    }
    let own = own.or_else(|| of_tag(el)).unwrap_or_default();
    // Where the HTML parser goes back to HTML.
    let html = match own {
        Namespace::Html => true,
        Namespace::Svg => is(&el.name, &["foreignObject", "desc", "title"]),
        Namespace::MathMl => is(&el.name, &["mi", "mo", "mn", "ms", "mtext"]),
    };
    if html {
        Namespace::Html
    } else {
        own
    }
}

#[cfg(test)]
mod tests {
    use crate::build;
    use Namespace::*;

    use super::*;

    /// The namespaces of a component's blocks, in the order of the file.
    fn of(src: &str) -> Vec<(String, Namespace)> {
        let blocks = build(src, "T").ir.unwrap().template.blocks;
        blocks.into_iter().map(|b| (b.html, b.namespace)).collect()
    }

    #[track_caller]
    fn check(src: &str, expected: &[Namespace]) {
        let got = of(src);
        let namespaces: Vec<_> = got.iter().map(|b| b.1).collect();
        assert_eq!(namespaces, expected, "{src}\n{got:?}");
    }

    #[test]
    fn from_the_elements_around() {
        check(
            "<svg>{#if a}<path/>{:else}text{/if}</svg>",
            &[Html, Svg, Svg],
        );
        check(
            "<svg><g>{#if a}<a>{#if b}x{/if}</a>{/if}</g></svg>",
            &[Html, Svg, Svg],
        );
        check("{#if a}<svg><path/></svg>{/if}", &[Html, Html]);
        check("<div>{#if a}<p>x</p>{/if}</div>", &[Html, Html]);
        check(
            "<svg><foreignObject>{#if a}<div>{#if b}x{/if}</div>{/if}</foreignObject>{#if c}<g/>{/if}</svg>",
            &[Html, Html, Html, Svg],
        );
        check(
            "<svg><foreignObject><svg>{#if a}<g/>{/if}</svg></foreignObject></svg>",
            &[Html, Svg],
        );
        check(
            "<math>{#if a}<mi>{#if b}x{/if}</mi>{/if}</math>",
            &[Html, MathMl, Html],
        );
    }

    #[test]
    fn from_the_tags_where_the_place_is_not_known() {
        check("<path/>", &[Svg]);
        check("<g>{#if a}x{/if}</g>", &[Svg, Svg]);
        check("{#if a}{#if b}<circle/>{/if}{/if}", &[Svg, Svg, Svg]);
        check("<a><path/></a>", &[Svg]);
        check("<mrow/>", &[MathMl]);
        check("<image/>", &[Svg]);
        // Not known, or HTML.
        check("<a>x</a>", &[Html]);
        check("text", &[Html]);
        check("<x-item/>", &[Html]);
        check("<svg/>", &[Html]);
        check("{#snippet s()}<circle/>{/snippet}<div/>", &[Html, Svg]);
        check("{#snippet s()}<b>x</b>{/snippet}<path/>", &[Svg, Html]);
    }

    #[test]
    fn what_a_component_is_given() {
        // Drawn wherever the component puts it.
        check("<Icon><path/></Icon>", &[Html, Svg]);
        check("<svg><Html><p>x</p></Html></svg>", &[Html, Html]);
        check("<svg><Group>{x}</Group></svg>", &[Html, Svg]);
    }
}
