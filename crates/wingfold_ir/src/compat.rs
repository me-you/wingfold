//! Svelte's ways that Wingfold does not have (WF501–WF503).
//!
//! Wingfold reads like Svelte 5, so code written from memory of Svelte — by a
//! person or an AI — often uses something Wingfold lacks. Most of it would compile
//! and do nothing (`on:click` an event nobody fires, `style:color` a plain
//! attribute, `<slot>` an unknown element) or fail only when it runs
//! (`$bindable` is not defined). Each is an error here, with what to write
//! in Wingfold instead.

use wingfold_syntax::{Attr, Document, Fragment, Node, Span};

use crate::ir::Diagnostic;
use crate::names::check_pattern;

fn walk(f: &Fragment, out: &mut Vec<Diagnostic>) {
    for n in &f.nodes {
        match n {
            Node::Element(el) => {
                element(&el.name, el.span, out);
                // A component (capitalised tag) has no element to hand out.
                let component = el.name.starts_with(|c: char| c.is_ascii_uppercase());
                for a in &el.attrs {
                    if let (true, Attr::Bind { prop, span, .. }) = (component, a) {
                        if prop == "this" {
                            let mut d = Diagnostic::error(
                                "WF502",
                                format!(
                                    "bind:this can only be used on elements (<{}> is a component)",
                                    el.name
                                ),
                                *span,
                            );
                            d.help = Some("if you need an element inside a component, use bind:this inside it and pass functions or values out with a callback prop".into());
                            out.push(d);
                            continue;
                        }
                    }
                    attr(a, out);
                }
                walk(&el.children, out);
            }
            Node::If(b) => {
                for br in &b.branches {
                    walk(&br.body, out);
                }
                if let Some(a) = &b.alternate {
                    walk(a, out);
                }
            }
            Node::Each(b) => {
                for p in [Some(&b.item), b.index.as_ref()].into_iter().flatten() {
                    check_pattern(p, b.span, out);
                }
                walk(&b.body, out);
                if let Some(f) = &b.fallback {
                    walk(f, out);
                }
            }
            Node::Await(b) => {
                for p in [&b.then, &b.catch].into_iter().flatten() {
                    check_pattern(&p.pattern, b.span, out);
                }
                for f in [
                    b.pending.as_ref(),
                    b.then.as_ref().map(|t| &t.body),
                    b.catch.as_ref().map(|c| &c.body),
                ]
                .into_iter()
                .flatten()
                {
                    walk(f, out);
                }
            }
            Node::Snippet(s) => {
                check_pattern(&s.name, s.span, out);
                check_pattern(&s.params, s.span, out);
                walk(&s.body, out)
            }
            _ => {}
        }
    }
}

fn element(name: &str, span: Span, out: &mut Vec<Diagnostic>) {
    let help = match name {
        "slot" => "take the children as the children prop (a Snippet) and render them with {@render children()}",
        "svelte:head" => "add <title>, <meta> and <link> with title(), meta() and links() in +page.ts / +layout.ts",
        "svelte:window" | "svelte:document" | "svelte:body" => "call addEventListener inside $effect, and removeEventListener in the function it returns",
        "svelte:component" | "svelte:element" | "svelte:self" | "svelte:fragment" | "svelte:options" | "svelte:boundary" => "Wingfold does not have it",
        _ => return,
    };
    let mut d = Diagnostic::error(
        "WF501",
        format!("<{name}> is Svelte syntax; Wingfold does not have it"),
        span,
    );
    d.help = Some(help.into());
    out.push(d);
}

fn attr(a: &Attr, out: &mut Vec<Diagnostic>) {
    let (name, span) = match a {
        Attr::Static { name, span, .. }
        | Attr::Dynamic { name, span, .. }
        | Attr::Interpolated { name, span, .. } => (name.as_str(), *span),
        Attr::Bind { prop, span, .. } => {
            if !matches!(prop.as_str(), "value" | "checked" | "this") {
                let mut d = Diagnostic::error(
                    "WF502",
                    format!("Wingfold has no bind:{prop} (bind: is only value, checked and this)"),
                    *span,
                );
                d.help = Some(
                    "put the value into a $state from an event such as onchange / oninput".into(),
                );
                out.push(d);
            }
            return;
        }
        Attr::Spread { .. } => return,
    };
    let Some((prefix, rest)) = name.split_once(':') else {
        return;
    };
    let help = match prefix {
        "on" => format!("write the event name right after on: on{rest}={{…}}"),
        "transition" | "in" | "out" | "animate" => {
            "Wingfold has no transitions or animations; use CSS transition, @keyframes and class:"
                .into()
        }
        "use" => {
            "Wingfold has no actions; find the element inside $effect and work on it there".into()
        }
        "style" => format!("write style=\"{rest}: {{value}}\""),
        "let" => "Wingfold has no slot values; pass arguments to a {#snippet}".into(),
        _ => return,
    };
    let mut d = Diagnostic::error(
        "WF502",
        format!("{name} is Svelte syntax; Wingfold does not have it"),
        span,
    );
    d.help = Some(help);
    out.push(d);
}

/// Svelte's runes and imports Wingfold lacks, in a script's text.
fn script(text: &str, base: u32, out: &mut Vec<Diagnostic>) {
    const RUNES: [(&str, &str); 11] = [
        (
            "$bindable(",
            "a parent's value cannot be changed; pass a function that changes it as a prop",
        ),
        ("$inspect(", "use $effect(() => console.log(value))"),
        (
            "$derived.by(",
            "use $derived(expression); if you need statements, write a function and use $derived(calc())",
        ),
        ("$effect.pre(", "use $effect"),
        ("$effect.root(", "use $effect (inside a component)"),
        ("$effect.tracking(", "Wingfold does not have it"),
        ("$state.raw(", "use $state"),
        ("$state.snapshot(", "use the value as it is, or structuredClone"),
        ("$host(", "Wingfold does not have it"),
        ("$props.id(", "Wingfold does not have it"),
        (
            "createEventDispatcher(",
            "for events, pass a function as a prop and call it",
        ),
    ];
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let at = |i: usize| {
            Span::new(
                base as usize + line_start + i,
                base as usize + line_start + i + 1,
            )
        };
        let indent = line.len() - t.len();
        if !t.starts_with("//") && !t.starts_with('*') {
            for (rune, help) in RUNES {
                if let Some(i) = line.find(rune) {
                    let name = rune.trim_end_matches('(');
                    let mut d = Diagnostic::error(
                        "WF503",
                        format!("{name} is Svelte syntax; Wingfold does not have it"),
                        Span::new(at(i).start as usize, at(i).start as usize + name.len()),
                    );
                    d.help = Some(help.into());
                    out.push(d);
                }
            }
            let mut push = |msg: &str, help: &str, len: usize| {
                let mut d = Diagnostic::error(
                    "WF503",
                    msg.to_string(),
                    Span::new(at(indent).start as usize, at(indent).start as usize + len),
                );
                d.help = Some(help.into());
                out.push(d);
            };
            if t.starts_with("export let ") {
                push(
                    "export let is the Svelte 4 way to declare props; Wingfold does not have it",
                    "write let { name = \"\" }: { name?: string } = $props()",
                    10,
                );
            } else if t.starts_with("$:") {
                push(
                    "$: is Svelte 4 syntax; Wingfold does not have it",
                    "use $derived(expression) for values and $effect(() => { … }) for side effects",
                    2,
                );
            } else if t.starts_with("import ")
                && (t.contains("from \"svelte") || t.contains("from 'svelte"))
            {
                push(
                    "Wingfold does not have svelte's modules",
                    "use $effect for onMount and onDestroy (the returned function cleans up), $state for stores (in a .wf.ts to share between components), and $context.set for setContext",
                    6,
                );
            }
        }
        line_start += line.len();
    }
}

/// Every Svelte-only thing in the file.
pub fn check(doc: &Document) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for s in [doc.script.as_ref(), doc.host_script.as_ref()]
        .into_iter()
        .flatten()
    {
        script(&s.content, s.content_span.start, &mut out);
    }
    walk(&doc.fragment, &mut out);
    out
}

#[cfg(test)]
mod tests {
    fn codes(src: &str) -> Vec<(String, String)> {
        let doc = wingfold_syntax::parse(src).unwrap();
        super::check(&doc)
            .into_iter()
            .map(|d| {
                (
                    d.code.to_string(),
                    src[d.span.start as usize..d.span.end as usize].to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn svelte_only_syntax_is_an_error_with_help() {
        let c = codes("<script lang=\"ts\">\n  export let name = \"\"\n  let v = $bindable(0)\n  $: d = v * 2\n  import { onMount } from \"svelte\"\n  // $inspect(v) in a comment is fine\n</script>\n<button on:click={() => {}}>x</button>\n<p style:color={c} transition:fade use:tip>x</p>\n<svelte:head><title>x</title></svelte:head>\n<div><slot /></div>\n<input bind:this={el} bind:value={v} />");
        let names: Vec<&str> = c.iter().map(|(_, s)| s.as_str()).collect();
        assert!(c.iter().all(|(k, _)| k.starts_with("WF50")), "{c:?}");
        for want in [
            "export let",
            "$bindable",
            "$:",
            "import",
            "on:click={() => {}}",
            "<svelte:head>",
            "<slot />",
        ] {
            assert!(
                names.iter().any(|n| n.starts_with(want)),
                "{want} in {names:?}"
            );
        }
        assert_eq!(c.len(), 10, "{c:?}");
    }

    #[test]
    fn wf_syntax_is_fine() {
        assert!(codes("<script lang=\"ts\">\n  let { start = 0 }: { start?: number } = $props()\n  let n = $state(start)\n  let d = $derived(n * 2)\n  $effect(() => { console.log(d) })\n</script>\n<button onclick={() => n++} class:big={n > 3} style=\"color: {n > 3 ? 'red' : 'black'}\">{d}</button>\n<input bind:value={n} /><div bind:this={box}></div>").is_empty());
    }
}
