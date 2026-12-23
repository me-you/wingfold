//! Vue single-file components (.vue) → Wingfold components (.wf).
//!
//! `<script setup>` (and the simple Options API: props, emits, data, computed,
//! methods, watch, mounted / unmounted):
//!   defineProps / withDefaults     → let { … }: … = $props()
//!   defineEmits + emit("x", v)     → an `onx` callback prop, onx?.(v)
//!   defineModel()                  → a `modelValue` prop and `onupdatemodelvalue`
//!   ref / shallowRef / reactive    → $state (and `.value` dropped)
//!   computed                       → $derived
//!   watchEffect                    → $effect
//!   watch(src, cb)                 → $effect that skips its first run (WF701)
//!   onMounted / onUnmounted        → $effect (WF701)
//!   provide / inject               → $context.set / $context.get
//! The template:
//!   {{ x }} → {x}, v-if / v-else-if / v-else → {#if}, v-for → {#each … (key)},
//!   :attr → attr={…}, @event → onevent={…} (modifiers as code), v-model →
//!   bind:value / bind:checked (a component's: its prop and callback),
//!   :class → class:name / class="…", :style → style="…", v-show → display,
//!   <slot> → {@render …}, <template #name="{ item }"> → a top-level {#snippet}
//!   passed as a prop, ref="el" → bind:this={el}, kebab-case components → PascalCase.
//! What has no counterpart (render functions, custom directives, v-html,
//! <component :is>, Teleport, …) is reported (WF702).

use std::collections::{BTreeMap, HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use regex::Regex;

use crate::js::{
    self, attr_value, camel, dedent, escape_text, event_prop, indent, kebab, pascal, rewrite_code,
    rewrite_expr, sp, text, Model, Rewrite, Rewriter,
};
use crate::sfc::{self, Dir, El, Kind, TNode};
use crate::{issue, Code, Converted, Issue};

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];
const VUE_OK: &[&str] = &[
    "ref",
    "shallowRef",
    "reactive",
    "shallowReactive",
    "computed",
    "watch",
    "watchEffect",
    "onMounted",
    "onUnmounted",
    "onBeforeUnmount",
    "provide",
    "inject",
    "defineComponent",
    "defineProps",
    "defineEmits",
    "defineModel",
    "withDefaults",
    "PropType",
    "Ref",
    "ComputedRef",
];

struct Prop {
    name: String,
    /// Its type (TS); "any" when unknown.
    ty: String,
    optional: bool,
    default: Option<String>,
}

struct ModelInfo {
    name: String,
    prop: String,
    event: String,
    ty: String,
}

/// What the script declared, for the props line and the template.
#[derive(Default)]
struct Script {
    props: Vec<Prop>,
    /// `defineProps<Props>()`: the type as written (its members are not known here).
    props_type: Option<String>,
    props_object: Option<String>,
    /// Event → its callback's type, in order.
    events: Vec<(String, String)>,
    emit_name: Option<String>,
    model: Option<ModelInfo>,
    /// Names of `$state` (refs).
    states: HashSet<String>,
    code: String,
}

impl Script {
    fn set_event(&mut self, name: String, sig: String) {
        if let Some(e) = self.events.iter_mut().find(|(n, _)| *n == name) {
            e.1 = sig;
        } else {
            self.events.push((name, sig));
        }
    }
}

pub fn convert(src: &str, file: &str) -> Converted {
    let mut issues: Vec<Issue> = Vec::new();
    let blocks = sfc::blocks(src);
    let name = file
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file)
        .trim_end_matches(".vue")
        .to_string();
    let setup_block = blocks.iter().find(|b| b.tag == "script" && b.has("setup"));
    let plain_script = blocks.iter().find(|b| b.tag == "script" && !b.has("setup"));
    let template = blocks.iter().find(|b| b.tag == "template");

    // The script.
    let mut script = Script::default();
    let lang = setup_block
        .or(plain_script)
        .and_then(|b| b.lang())
        .unwrap_or("ts")
        .to_string();
    if let Some(b) = setup_block {
        script = setup(b.content(src), b.content_start, &mut issues);
        if let Some(p) = plain_script {
            issues.push(issue(Code::WF701, "a plain <script> next to <script setup> is not converted", Some("settings such as name and inheritAttrs are not needed; move any other code into <script>"), p.start, p.start));
        }
    } else if let Some(b) = plain_script {
        script = options(b.content(src), b.content_start, &mut issues);
    }

    // The template (slots seen there become snippet props).
    let mut slots: Vec<(String, bool)> = Vec::new();
    let mut refs: Vec<String> = Vec::new();
    let mut markup = String::new();
    if let Some(t) = template {
        if let Some(l) = t.lang().filter(|l| *l != "html") {
            issues.push(issue(
                Code::WF702,
                format!("<template lang=\"{l}\"> cannot be converted"),
                Some("turn it into an HTML template, then convert"),
                t.start,
                t.start,
            ));
        }
        let content = t.content(src);
        let nodes = sfc::parse_template(content);
        let mut tp = Template {
            s: &script,
            issues: &mut issues,
            slots: &mut slots,
            refs: &mut refs,
            base: t.content_start,
            src: content,
            hoisted: Vec::new(),
            snippet_names: HashSet::new(),
            scope: Vec::new(),
        };
        let body = tp.children(&nodes);
        let hoisted = std::mem::take(&mut tp.hoisted);
        markup = dedent(&body).trim().to_string();
        // Snippets passed to components: at the top of the markup (Wingfold takes them only there).
        if !hoisted.is_empty() {
            markup = format!("{}\n\n{}", hoisted.join("\n\n"), markup);
        }
    }
    // ref="x" on an element whose variable the script does not declare (Options API's $refs).
    let missing_refs: Vec<&String> = refs
        .iter()
        .filter(|r| {
            !script.states.contains(*r)
                && !crate::re(&format!(r"\b(let|const|var)\s+{}\b", regex::escape(r)))
                    .is_match(&script.code)
        })
        .collect();

    // The props line: declared props, then events, the model, slots.
    let mut members: Vec<String> = Vec::new();
    let mut pattern: Vec<String> = Vec::new();
    for p in &script.props {
        pattern.push(match &p.default {
            Some(d) => format!("{} = {d}", p.name),
            None => p.name.clone(),
        });
        if script.props_type.is_none() {
            members.push(format!(
                "{}{}: {}",
                p.name,
                if p.optional || p.default.is_some() {
                    "?"
                } else {
                    ""
                },
                p.ty
            ));
        }
    }
    if let Some(m) = &script.model {
        pattern.push(m.prop.clone());
        pattern.push(m.event.clone());
        members.push(format!("{}?: {}", m.prop, m.ty));
        members.push(format!("{}?: (value: {}) => void", m.event, m.ty));
    }
    for (ev, sig) in &script.events {
        pattern.push(event_prop(ev));
        members.push(format!("{}?: {sig}", event_prop(ev)));
    }
    for (slot, with_props) in &slots {
        let p = if slot == "default" {
            "children".to_string()
        } else {
            camel(slot)
        };
        if pattern.contains(&p) {
            continue;
        }
        pattern.push(p.clone());
        members.push(format!(
            "{p}?: Snippet{}",
            if *with_props { "<[any]>" } else { "" }
        ));
    }
    let mut props_line = String::new();
    if !pattern.is_empty() {
        let lit = if members.is_empty() {
            String::new()
        } else {
            format!("{{ {} }}", members.join("; "))
        };
        let ty = match &script.props_type {
            Some(t) if !lit.is_empty() => format!("{t} & {lit}"),
            Some(t) => t.clone(),
            None => lit,
        };
        props_line = format!(
            "let {{ {} }}{} = $props()",
            pattern.join(", "),
            if ty.is_empty() {
                String::new()
            } else {
                format!(": {ty}")
            }
        );
    }
    let mut code = script.code.replacen("/*__WF_PROPS__*/", &props_line, 1);
    if !props_line.is_empty() && !script.code.contains("/*__WF_PROPS__*/") {
        code = insert_after_imports(&code, &props_line);
    }
    if !missing_refs.is_empty() {
        let lines: Vec<String> = missing_refs
            .iter()
            .map(|r| format!("let {r} = $state<HTMLElement | null>(null)"))
            .collect();
        code = insert_after_imports(&code, &lines.join("\n"));
    }

    // Styles.
    let mut styles: Vec<String> = Vec::new();
    for s in blocks.iter().filter(|b| b.tag == "style") {
        let at = s.start;
        if s.has("module") {
            issues.push(issue(
                Code::WF703,
                "CSS modules (<style module>) cannot be converted",
                Some("use a plain <style> with the class names as they are, and change $style.x to \"x\""),
                at,
                at,
            ));
        }
        if let Some(l) = s.lang().filter(|l| *l != "css") {
            issues.push(issue(
                Code::WF703,
                format!("<style lang=\"{l}\"> cannot be used in Wingfold"),
                Some("turn it into CSS (the content is kept as it is)"),
                at,
                at,
            ));
        }
        if !s.has("scoped") {
            issues.push(issue(
                Code::WF703,
                "a <style> without scoped applies only inside this component in Wingfold",
                Some(
                    "move rules meant for the whole page to app/app.css, or wrap them in :global(…)",
                ),
                at,
                at,
            ));
        }
        let mut css = s.content(src).to_string();
        if css.contains(":deep(") || css.contains("::v-deep") || css.contains(">>>") {
            css = crate::re(r":deep\(([^)]*)\)")
                .replace_all(&css, ":global($1)")
                .into_owned();
            issues.push(issue(Code::WF703, "rewrote :deep() as :global()", Some(":global in Wingfold also applies outside this component; add a parent selector to narrow it"), at, at));
        }
        if css.contains("v-bind(") {
            issues.push(issue(
                Code::WF703,
                "v-bind() in CSS cannot be converted",
                Some("use style={…} or a CSS variable (style=\"--x: {x}\")"),
                at,
                at,
            ));
        }
        styles.push(css.trim().to_string());
    }

    let lang = if lang == "js" { "ts".to_string() } else { lang };
    let mut parts = vec![format!(
        "<script lang=\"{lang}\">\n{}\n</script>",
        indent(code.trim())
    )];
    if !markup.is_empty() {
        parts.push(markup);
    }
    if !styles.is_empty() {
        parts.push(format!(
            "<style>\n{}\n</style>",
            indent(&styles.join("\n\n"))
        ));
    }
    Converted {
        name,
        code: parts.join("\n\n") + "\n",
        issues,
    }
}

fn insert_after_imports(code: &str, line: &str) -> String {
    let mut lines: Vec<String> = code.split('\n').map(String::from).collect();
    let mut last: isize = -1;
    let cont = crate::re(r"^\s*(from|\}|[\w,{ ]+\}?\s*from)");
    for (i, l) in lines.iter().enumerate() {
        if l.trim_start().starts_with("import")
            && (l.trim_start()[6..].starts_with(char::is_whitespace)
                || l.trim_start()[6..].starts_with('{'))
        {
            last = i as isize;
        } else if !l.trim().is_empty() && last >= 0 && !cont.is_match(l) {
            break;
        }
    }
    lines.insert((last + 1) as usize, line.to_string());
    lines.join("\n")
}

// ------------------------------------------------------------ <script setup>

/// A top-level call: `defineProps()`, `const x = ref(0)`, `watch(…)`.
struct TopCall<'b, 'a> {
    callee: String,
    call: &'b CallExpression<'a>,
    id: Option<&'b BindingPattern<'a>>,
    whole: bool,
}

fn top_calls<'b, 'a>(st: &'b Statement<'a>) -> Vec<TopCall<'b, 'a>> {
    let mut out = Vec::new();
    let name = |e: &'b Expression<'a>| -> Option<(String, &'b CallExpression<'a>)> {
        let e = match e {
            Expression::TSAsExpression(a) => &a.expression,
            e => e,
        };
        match e {
            Expression::CallExpression(c) => match &c.callee {
                Expression::Identifier(id) => Some((id.name.to_string(), c)),
                _ => None,
            },
            _ => None,
        }
    };
    match st {
        Statement::ExpressionStatement(s) => {
            if let Some((callee, call)) = name(&s.expression) {
                out.push(TopCall {
                    callee,
                    call,
                    id: None,
                    whole: true,
                });
            }
        }
        Statement::VariableDeclaration(d) => {
            for decl in &d.declarations {
                if let Some(init) = &decl.init {
                    if let Some((callee, call)) = name(init) {
                        out.push(TopCall {
                            callee,
                            call,
                            id: Some(&decl.id),
                            whole: d.declarations.len() == 1,
                        });
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn ident_name(p: &BindingPattern) -> Option<String> {
    match p {
        BindingPattern::BindingIdentifier(b) => Some(b.name.to_string()),
        _ => None,
    }
}

fn key_name(k: &PropertyKey) -> Option<String> {
    match k {
        PropertyKey::StaticIdentifier(i) => Some(i.name.to_string()),
        PropertyKey::StringLiteral(s) => s.value.as_str().map(String::from),
        _ => None,
    }
}

fn str_lit(e: Option<&Expression>) -> Option<String> {
    match e {
        Some(Expression::StringLiteral(s)) => s.value.as_str().map(String::from),
        _ => None,
    }
}

fn setup(content: &str, base: usize, issues: &mut Vec<Issue>) -> Script {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, content, SourceType::tsx()).parse();
    let prog = &ret.program;
    let mut s = Script::default();
    let mut unwrap = HashMap::new();
    let at = |sp: Span| base + sp.start as usize;
    let end = |sp: Span| base + sp.end as usize;

    // Pass 1: what is declared.
    for st in &prog.body {
        for c in top_calls(st) {
            match c.callee.as_str() {
                "defineProps" | "withDefaults" => {
                    read_props(c.call, c.id, &mut s, content, issues, base)
                }
                "defineEmits" => {
                    s.emit_name = Some(c.id.and_then(ident_name).unwrap_or_else(|| "emit".into()));
                    read_emits(
                        c.call.arguments.first().and_then(|a| a.as_expression()),
                        c.call
                            .type_arguments
                            .as_ref()
                            .and_then(|t| t.params.first()),
                        &mut s,
                        content,
                    );
                }
                "defineModel" => {
                    let prop = str_lit(c.call.arguments.first().and_then(|a| a.as_expression()))
                        .unwrap_or_else(|| "modelValue".into());
                    let ty = c
                        .call
                        .type_arguments
                        .as_ref()
                        .and_then(|t| t.params.first())
                        .map(|t| text(content, t.span()).to_string())
                        .unwrap_or_else(|| "any".into());
                    s.model = Some(ModelInfo {
                        name: c.id.and_then(ident_name).unwrap_or_else(|| "model".into()),
                        event: event_prop(&format!("update:{prop}")),
                        prop,
                        ty,
                    });
                }
                "ref" | "shallowRef" | "computed" => {
                    if let Some(n) = c.id.and_then(ident_name) {
                        unwrap.insert(n.clone(), "value".to_string());
                        s.states.insert(n);
                    }
                }
                "reactive" | "shallowReactive" => {
                    if let Some(n) = c.id.and_then(ident_name) {
                        s.states.insert(n);
                    }
                }
                _ => {}
            }
        }
    }
    let r = Rewrite {
        unwrap,
        props_object: s.props_object.clone(),
        emit: s.emit_name.clone(),
        model: s.model.as_ref().map(|m| Model {
            name: m.name.clone(),
            read: m.prop.clone(),
            write: m.event.clone(),
        }),
        ..Default::default()
    };
    let x = |e: &Expression| -> String {
        let mut v = Rewriter::new(&r, content);
        v.visit_expression(e);
        let (a, b) = sp(e.span());
        v.edits.render(content, a, b)
    };
    let body_code = |b: &FunctionBody| -> String {
        let mut v = Rewriter::new(&r, content);
        v.visit_function_body(b);
        let (a, e) = sp(b.span);
        v.edits.render(content, a, e)
    };

    // Pass 2: each statement, rewritten.
    let mut main = Rewriter::new(&r, content);
    let mut lazy = 0;
    let mut mounted = 0;
    for st in &prog.body {
        let (ss, se) = sp(st.span());
        if let Statement::ImportDeclaration(imp) = st {
            let from = imp.source.value.as_str().unwrap_or("").to_string();
            if from == "vue" {
                for spec in imp.specifiers.iter().flatten() {
                    let n = match spec {
                        ImportDeclarationSpecifier::ImportSpecifier(i) => {
                            i.imported.name().to_string()
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(d) => {
                            d.local.name.to_string()
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(d) => {
                            d.local.name.to_string()
                        }
                    };
                    if !VUE_OK.contains(&n.as_str()) {
                        issues.push(issue(Code::WF702, format!("{n} from vue cannot be converted"), Some("rewrite it the Wingfold way (nextTick inside $effect, toRefs by destructuring $props)"), at(spec.span()), end(spec.span())));
                    }
                }
                main.edits.replace(ss, se, "");
            } else if from.ends_with(".vue") {
                let (a, b) = sp(imp.source.span);
                main.edits.replace(
                    a,
                    b,
                    format!("\"{}\"", from.trim_end_matches(".vue").to_string() + ".wf"),
                );
            } else if crate::re(r"^(vue-router|pinia|@vueuse/|vuex|nuxt)").is_match(&from) {
                issues.push(issue(Code::WF704, format!("{from} is a library for Vue"), Some("replace it the Wingfold way (<a href> to move between pages, $state in a .wf.ts for shared state)"), at(st.span()), end(st.span())));
            }
            continue;
        }
        let calls = top_calls(st);
        let call = if calls.len() == 1 && calls[0].whole {
            Some(&calls[0])
        } else {
            None
        };
        let Some(c) = call else {
            main.visit_statement(st);
            continue;
        };
        let args: Vec<&Expression> = c
            .call
            .arguments
            .iter()
            .filter_map(|a| a.as_expression())
            .collect();
        let id_src =
            c.id.map(|i| text(content, i.span()).to_string())
                .unwrap_or_default();
        let mut replace = |t: String| main.edits.replace(ss, se, t);
        match c.callee.as_str() {
            "defineProps" | "withDefaults" => replace("/*__WF_PROPS__*/".into()),
            "defineEmits" | "defineModel" => replace(String::new()),
            "ref" | "shallowRef" | "reactive" | "shallowReactive" => {
                let ta = c
                    .call
                    .type_arguments
                    .as_ref()
                    .map(|t| text(content, t.span).to_string())
                    .unwrap_or_default();
                replace(format!(
                    "let {id_src} = $state{ta}({})",
                    args.first().map(|a| x(a)).unwrap_or_else(|| "null".into())
                ));
            }
            "computed" => match args.first() {
                Some(Expression::ArrowFunctionExpression(f)) => {
                    let body = match js::arrow_expr(f) {
                        Some(e) => x(e),
                        None => format!("(() => {})()", body_code(js::arrow_block(f).unwrap())),
                    };
                    replace(format!("let {id_src} = $derived({body})"));
                }
                Some(Expression::FunctionExpression(f)) if f.body.is_some() => {
                    replace(format!(
                        "let {id_src} = $derived((() => {})())",
                        body_code(f.body.as_ref().unwrap())
                    ));
                }
                _ => {
                    issues.push(issue(
                        Code::WF702,
                        "a computed with get and set cannot be converted",
                        Some("split it into a $derived for reading and a function for writing"),
                        at(st.span()),
                        end(st.span()),
                    ));
                    main.visit_statement(st);
                }
            },
            "watchEffect" => replace(format!(
                "$effect({})",
                args.first()
                    .map(|a| x(a))
                    .unwrap_or_else(|| "() => {}".into())
            )),
            "watch" => {
                let source = args.first();
                let cb = args.get(1);
                let opts = args.get(2);
                let immediate = opts.is_some_and(|o| {
                    crate::re(r"immediate\s*:\s*true").is_match(text(content, o.span()))
                });
                let read = match source {
                    Some(Expression::ArrowFunctionExpression(f)) => match js::arrow_expr(f) {
                        Some(e) => x(e),
                        None => format!("({})()", x(source.unwrap())),
                    },
                    Some(Expression::ArrayExpression(arr)) => {
                        let items: Vec<String> = arr
                            .elements
                            .iter()
                            .filter_map(|e| e.as_expression())
                            .map(|e| match e {
                                Expression::ArrowFunctionExpression(f) => {
                                    js::arrow_expr(f).map_or_else(|| x(e), x)
                                }
                                e => x(e),
                            })
                            .collect();
                        format!("[{}]", items.join(", "))
                    }
                    Some(e) => x(e),
                    None => "undefined".into(),
                };
                let (params, body) = match cb {
                    Some(Expression::ArrowFunctionExpression(f)) => (
                        &f.params,
                        match js::arrow_expr(f) {
                            Some(e) => x(e),
                            None => {
                                let b = body_code(js::arrow_block(f).unwrap());
                                b[1..b.len() - 1].to_string()
                            }
                        },
                    ),
                    Some(Expression::FunctionExpression(f)) if f.body.is_some() => (&f.params, {
                        let b = body_code(f.body.as_ref().unwrap());
                        b[1..b.len() - 1].to_string()
                    }),
                    _ => {
                        main.visit_statement(st);
                        continue;
                    }
                };
                let p = params
                    .items
                    .first()
                    .map(|p| text(content, p.span).to_string())
                    .unwrap_or_else(|| "__v".into());
                if let Some(p2) = params.items.get(1) {
                    issues.push(issue(
                        Code::WF701,
                        "the previous value of watch (its second parameter) is not available",
                        Some("if you need the previous value, keep it in a variable outside the $effect"),
                        at(p2.span),
                        end(p2.span),
                    ));
                }
                let guard = if immediate {
                    String::new()
                } else {
                    format!("if (!__watched{lazy}) {{\n    __watched{lazy} = true\n    return\n  }}\n  ")
                };
                let pre = if immediate {
                    String::new()
                } else {
                    format!("let __watched{lazy} = false\n")
                };
                replace(format!(
                    "{pre}$effect(() => {{\n  const {p} = {read}\n  {guard}{}\n}})",
                    body.trim()
                ));
                issues.push(issue(
                    Code::WF701,
                    "converted watch to $effect",
                    Some(&format!(
                        "{}it also runs when other $state read inside it changes",
                        if immediate {
                            ""
                        } else {
                            "the first run is skipped; "
                        }
                    )),
                    at(st.span()),
                    end(st.span()),
                ));
                lazy += 1;
            }
            "onMounted" => {
                let body = match args.first() {
                    Some(Expression::ArrowFunctionExpression(f)) => match js::arrow_expr(f) {
                        Some(e) => x(e),
                        None => {
                            let b = body_code(js::arrow_block(f).unwrap());
                            b[1..b.len() - 1].trim().to_string()
                        }
                    },
                    Some(Expression::FunctionExpression(f)) if f.body.is_some() => {
                        let b = body_code(f.body.as_ref().unwrap());
                        b[1..b.len() - 1].trim().to_string()
                    }
                    Some(e) => format!("({})()", x(e)),
                    None => String::new(),
                };
                replace(format!("let __mounted{mounted} = false\n$effect(() => {{\n  if (__mounted{mounted}) return\n  __mounted{mounted} = true\n  {body}\n}})"));
                issues.push(issue(Code::WF701, "converted onMounted to $effect (marked to run only once)", Some("$effect in Wingfold runs after rendering. For cleanup, return a function from the $effect, as with onUnmounted"), at(st.span()), end(st.span())));
                mounted += 1;
            }
            "onUnmounted" | "onBeforeUnmount" => replace(format!(
                "$effect(() => () => ({})())",
                args.first().map(|a| x(a)).unwrap_or_default()
            )),
            "provide" => replace(format!(
                "$context.set({})",
                args.iter().map(|a| x(a)).collect::<Vec<_>>().join(", ")
            )),
            "inject" => {
                let get = format!(
                    "$context.get({})",
                    args.first().map(|a| x(a)).unwrap_or_default()
                );
                replace(format!(
                    "const {id_src} = {}",
                    match args.get(1) {
                        Some(d) => format!("{get} ?? {}", x(d)),
                        None => get,
                    }
                ));
            }
            "defineExpose" => {
                issues.push(issue(Code::WF702, "defineExpose cannot be converted", Some("components cannot take bind:this in Wingfold; pass things to the parent with a callback prop or $context"), at(st.span()), end(st.span())));
                replace(format!(
                    "// TODO(wingfold convert): {}",
                    text(content, st.span()).replace('\n', " ")
                ));
            }
            _ => main.visit_statement(st),
        }
    }
    s.code = crate::re(r"\n{3,}")
        .replace_all(&main.edits.render(content, 0, content.len()), "\n\n")
        .into_owned();
    if crate::re(r"\bnextTick\b").is_match(&s.code) {
        issues.push(issue(
            Code::WF702,
            "nextTick cannot be converted",
            Some("put the code that runs after the DOM changes inside $effect"),
            base,
            base,
        ));
    }
    s
}

const RUNTIME_TYPES: &[(&str, &str)] = &[
    ("String", "string"),
    ("Number", "number"),
    ("Boolean", "boolean"),
    ("Array", "any[]"),
    ("Object", "Record<string, any>"),
    ("Function", "(...args: any[]) => any"),
    ("Date", "Date"),
];

fn runtime_type(name: &str) -> String {
    RUNTIME_TYPES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, t)| t.to_string())
        .unwrap_or_else(|| "any".into())
}

/// defineProps<T>() / defineProps({ … }) / withDefaults(defineProps<T>(), { … }) / const { a = 1 } = defineProps(…).
fn read_props(
    call: &CallExpression,
    id: Option<&BindingPattern>,
    s: &mut Script,
    content: &str,
    issues: &mut Vec<Issue>,
    base: usize,
) {
    let is_with = matches!(&call.callee, Expression::Identifier(i) if i.name == "withDefaults");
    let (def, defaults) = if is_with {
        match call.arguments.first().and_then(|a| a.as_expression()) {
            Some(Expression::CallExpression(d)) => (
                Some(&**d),
                call.arguments.get(1).and_then(|a| a.as_expression()),
            ),
            _ => (None, None),
        }
    } else {
        (Some(call), None)
    };
    if let Some(n) = id.and_then(ident_name) {
        s.props_object = Some(n);
    }
    let Some(def) = def else { return };
    let mut props: Vec<Prop> = Vec::new();
    let tp = def.type_arguments.as_ref().and_then(|t| t.params.first());
    match tp {
        Some(TSType::TSTypeLiteral(lit)) => {
            for m in &lit.members {
                if let TSSignature::TSPropertySignature(p) = m {
                    if let PropertyKey::StaticIdentifier(k) = &p.key {
                        props.push(Prop {
                            name: k.name.to_string(),
                            ty: p
                                .type_annotation
                                .as_ref()
                                .map(|t| text(content, t.type_annotation.span()).to_string())
                                .unwrap_or_else(|| "any".into()),
                            optional: p.optional,
                            default: None,
                        });
                    }
                }
            }
        }
        Some(t) => s.props_type = Some(text(content, t.span()).to_string()),
        None => {}
    }
    read_runtime_props(
        def.arguments.first().and_then(|a| a.as_expression()),
        &mut props,
        content,
        issues,
        base,
    );
    if let Some(Expression::ObjectExpression(o)) = defaults {
        for p in o.properties.iter() {
            if let ObjectPropertyKind::ObjectProperty(p) = p {
                if let Some(k) = key_name(&p.key) {
                    if let Some(prop) = props.iter_mut().find(|x| x.name == k) {
                        prop.default = Some(default_of(&p.value, content));
                    }
                }
            }
        }
    }
    // const { title, count = 0 } = defineProps<…>()
    if let Some(BindingPattern::ObjectPattern(op)) = id {
        for p in &op.properties {
            let Some(k) = key_name(&p.key) else { continue };
            let i = match props.iter().position(|x| x.name == k) {
                Some(i) => i,
                None => {
                    props.push(Prop {
                        name: k.clone(),
                        ty: "any".into(),
                        optional: true,
                        default: None,
                    });
                    props.len() - 1
                }
            };
            if let BindingPattern::AssignmentPattern(a) = &p.value {
                props[i].default = Some(text(content, a.right.span()).to_string());
            }
        }
    }
    let destructured = matches!(id, Some(BindingPattern::ObjectPattern(_)));
    s.props = props;
    if let Some(ty) = s
        .props_type
        .as_ref()
        .filter(|_| s.props.is_empty() && !destructured)
    {
        issues.push(issue(
            Code::WF701,
            format!(
                "the contents of the props type {ty} are unknown; list the names you use by hand"
            ),
            Some("add the props the template uses to the { } of let { a, b } : Props = $props()"),
            base + def.span.start as usize,
            base + def.span.end as usize,
        ));
    }
}

fn read_runtime_props(
    obj: Option<&Expression>,
    props: &mut Vec<Prop>,
    content: &str,
    issues: &mut Vec<Issue>,
    base: usize,
) {
    match obj {
        Some(Expression::ArrayExpression(a)) => {
            for e in a.elements.iter().filter_map(|e| e.as_expression()) {
                if let Some(n) = str_lit(Some(e)) {
                    props.push(Prop {
                        name: n,
                        ty: "any".into(),
                        optional: true,
                        default: None,
                    });
                }
            }
        }
        Some(Expression::ObjectExpression(o)) => {
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    continue;
                };
                let Some(key) = key_name(&p.key) else {
                    continue;
                };
                match &p.value {
                    Expression::Identifier(t) => props.push(Prop {
                        name: key,
                        ty: runtime_type(&t.name),
                        optional: true,
                        default: None,
                    }),
                    Expression::ObjectExpression(v) => {
                        let get = |k: &str| {
                            v.properties.iter().find_map(|q| match q {
                                ObjectPropertyKind::ObjectProperty(q)
                                    if key_name(&q.key).as_deref() == Some(k) =>
                                {
                                    Some(&q.value)
                                }
                                _ => None,
                            })
                        };
                        let ty = match get("type") {
                            Some(Expression::TSAsExpression(a)) => match &a.type_annotation {
                                TSType::TSTypeReference(r) => r
                                    .type_arguments
                                    .as_ref()
                                    .and_then(|t| t.params.first())
                                    .map(|t| text(content, t.span()).to_string())
                                    .unwrap_or_else(|| "any".into()),
                                _ => "any".into(),
                            },
                            Some(Expression::Identifier(t)) => runtime_type(&t.name),
                            _ => "any".into(),
                        };
                        let required = matches!(get("required"), Some(Expression::BooleanLiteral(b)) if b.value);
                        props.push(Prop {
                            name: key.clone(),
                            ty,
                            optional: !required,
                            default: get("default").map(|d| default_of(d, content)),
                        });
                        if get("validator").is_some() {
                            issues.push(issue(
                                Code::WF701,
                                format!("the validator of the prop \"{key}\" is not converted"),
                                Some("if values need checking, do it in $effect or where the component is used"),
                                base + p.span.start as usize,
                                base + p.span.end as usize,
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// A prop's default: `() => []` (Vue's factory for objects) → `[]`.
fn default_of(d: &Expression, content: &str) -> String {
    if let Expression::ArrowFunctionExpression(f) = d {
        if f.params.items.is_empty() {
            if let Some(e) = js::arrow_expr(f) {
                let t = text(content, e.span());
                // `() => ({ … })`: the object, without the parentheses.
                if let Expression::ParenthesizedExpression(pe) = e {
                    return text(content, pe.expression.span()).to_string();
                }
                return t.to_string();
            }
        }
    }
    text(content, d.span()).to_string()
}

/// defineEmits(['a', 'b']) / defineEmits<{ (e: 'a', v: T): void }>() / defineEmits<{ a: [v: T] }>().
fn read_emits(arg: Option<&Expression>, ty: Option<&TSType>, s: &mut Script, content: &str) {
    match arg {
        Some(Expression::ArrayExpression(a)) => {
            for e in a.elements.iter().filter_map(|e| e.as_expression()) {
                if let Some(n) = str_lit(Some(e)) {
                    s.set_event(n, "(...args: any[]) => void".into());
                }
            }
        }
        Some(Expression::ObjectExpression(o)) => {
            for p in &o.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = p {
                    if let Some(k) = key_name(&p.key) {
                        s.set_event(k, "(...args: any[]) => void".into());
                    }
                }
            }
        }
        _ => {}
    }
    if let Some(TSType::TSTypeLiteral(lit)) = ty {
        for m in &lit.members {
            match m {
                TSSignature::TSCallSignatureDeclaration(c) => {
                    let mut items = c.params.items.iter();
                    let first = items.next();
                    let name =
                        first
                            .and_then(|f| f.type_annotation.as_ref())
                            .and_then(|t| match &t.type_annotation {
                                TSType::TSLiteralType(l) => match &l.literal {
                                    TSLiteral::StringLiteral(s) => {
                                        s.value.as_str().map(String::from)
                                    }
                                    _ => None,
                                },
                                _ => None,
                            });
                    if let Some(n) = name {
                        let rest: Vec<&str> = items.map(|p| text(content, p.span)).collect();
                        s.set_event(n, format!("({}) => void", rest.join(", ")));
                    }
                }
                TSSignature::TSPropertySignature(p) => {
                    if let Some(k) = key_name(&p.key) {
                        let params = match p.type_annotation.as_ref().map(|t| &t.type_annotation) {
                            Some(TSType::TSTupleType(t)) => t
                                .element_types
                                .iter()
                                .map(|e| text(content, e.span()))
                                .collect::<Vec<_>>()
                                .join(", "),
                            _ => "...args: any[]".into(),
                        };
                        s.set_event(k, format!("({params}) => void"));
                    }
                }
                _ => {}
            }
        }
    }
}

// --------------------------------------------------------------- Options API

fn options(content: &str, base: usize, issues: &mut Vec<Issue>) -> Script {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, content, SourceType::tsx()).parse();
    let prog = &ret.program;
    let mut s = Script {
        emit_name: Some("$emit".into()),
        ..Default::default()
    };
    let exp = prog.body.iter().find_map(|st| match st {
        Statement::ExportDefaultDeclaration(e) => Some(e),
        _ => None,
    });
    let obj = exp.and_then(|e| match &e.declaration {
        ExportDefaultDeclarationKind::ObjectExpression(o) => Some(&**o),
        ExportDefaultDeclarationKind::CallExpression(c) => {
            match c.arguments.first().and_then(|a| a.as_expression()) {
                Some(Expression::ObjectExpression(o)) => Some(&**o),
                _ => None,
            }
        }
        _ => None,
    });
    let Some(obj) = obj else {
        issues.push(issue(
            Code::WF702,
            "no component found in export default { … }",
            Some("use <script setup> or the Options API form, then convert"),
            base,
            base,
        ));
        s.code = content.to_string();
        return s;
    };
    let src = |sp: Span| text(content, sp).to_string();
    let r = Rewrite {
        drop_this: true,
        emit: Some("$emit".into()),
        ..Default::default()
    };
    let pre = |code: &str| -> String {
        let c = code.replace("this.$emit(", "$emit(");
        crate::re(r"this\.\$refs\.(\w+)")
            .replace_all(&c, "$1")
            .into_owned()
    };
    let fix = |code: &str| rewrite_code(&pre(code), &r);
    let fix_expr = |code: &str| rewrite_expr(&pre(code), &r);
    let mut out: Vec<String> = Vec::new();
    // The imports and anything else of the module stay.
    let vue_import = crate::re(r#"from\s+(["'])(.+?)\.vue["']"#);
    for st in &prog.body {
        if matches!(st, Statement::ExportDefaultDeclaration(_)) {
            continue;
        }
        out.push(
            vue_import
                .replace(&src(st.span()), "from \"$2.wf\"")
                .into_owned(),
        );
    }
    out.push("/*__WF_PROPS__*/".into());
    let known = [
        "name",
        "props",
        "emits",
        "data",
        "computed",
        "methods",
        "watch",
        "mounted",
        "unmounted",
        "beforeUnmount",
        "components",
        "inheritAttrs",
    ];
    let prop_of = |k: &str| {
        obj.properties.iter().find_map(|p| match p {
            ObjectPropertyKind::ObjectProperty(p) if key_name(&p.key).as_deref() == Some(k) => {
                Some(&**p)
            }
            _ => None,
        })
    };
    for p in &obj.properties {
        if let ObjectPropertyKind::ObjectProperty(p) = p {
            if let Some(k) = key_name(&p.key) {
                if !known.contains(&k.as_str()) {
                    issues.push(issue(
                        Code::WF702,
                        format!("\"{k}\" of the Options API cannot be converted"),
                        Some("rewrite it as <script setup>, or add it the Wingfold way"),
                        base + p.span.start as usize,
                        base + p.span.end as usize,
                    ));
                }
            }
        }
    }
    if let Some(p) = prop_of("props") {
        let mut props = Vec::new();
        read_runtime_props(Some(&p.value), &mut props, content, issues, base);
        s.props = props;
    }
    if let Some(p) = prop_of("emits") {
        read_emits(Some(&p.value), None, &mut s, content);
    }
    // A method's body: `data() { … }` (an ObjectProperty whose value is a function).
    let fn_body = |e: &Expression| -> Option<(Span, bool, Vec<Span>)> {
        match e {
            Expression::FunctionExpression(f) => f.body.as_ref().map(|b| {
                (
                    b.span,
                    f.r#async,
                    f.params.items.iter().map(|p| p.span).collect(),
                )
            }),
            Expression::ArrowFunctionExpression(f) => Some((
                f.body.span(),
                f.r#async,
                f.params.items.iter().map(|p| p.span).collect(),
            )),
            _ => None,
        }
    };
    let returns = |e: &Expression| -> Option<Span> {
        let body = match e {
            Expression::FunctionExpression(f) => f.body.as_ref()?,
            Expression::ArrowFunctionExpression(f) => {
                return js::arrow_expr(f)
                    .map(|x| x.span())
                    .or_else(|| js::arrow_block(f).and_then(ret_of))
            }
            _ => return None,
        };
        ret_of(body)
    };
    if let Some(d) = prop_of("data") {
        let ret = match &d.value {
            Expression::FunctionExpression(f) => f.body.as_ref().and_then(|b| {
                b.statements.iter().find_map(|st| match st {
                    Statement::ReturnStatement(r) => r.argument.as_ref(),
                    _ => None,
                })
            }),
            _ => None,
        };
        match ret {
            Some(Expression::ObjectExpression(o)) => {
                for p in &o.properties {
                    if let ObjectPropertyKind::ObjectProperty(p) = p {
                        if let Some(k) = key_name(&p.key) {
                            out.push(format!(
                                "let {k} = $state({})",
                                fix_expr(&src(p.value.span()))
                            ));
                            s.states.insert(k);
                        }
                    }
                }
            }
            _ => issues.push(issue(
                Code::WF702,
                "cannot read the contents of data()",
                Some("write it as return { … }"),
                base + d.span.start as usize,
                base + d.span.start as usize,
            )),
        }
    }
    if let Some(c) = prop_of("computed") {
        if let Expression::ObjectExpression(o) = &c.value {
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    continue;
                };
                let Some(k) = key_name(&p.key) else { continue };
                let Some((body, _, _)) = fn_body(&p.value) else {
                    issues.push(issue(
                        Code::WF702,
                        format!("the computed \"{k}\" (get and set) cannot be converted"),
                        Some("split it into a $derived for reading and a function for writing"),
                        base + p.span.start as usize,
                        base + p.span.start as usize,
                    ));
                    continue;
                };
                let only = match &p.value {
                    Expression::FunctionExpression(f) => f
                        .body
                        .as_ref()
                        .filter(|b| b.statements.len() == 1)
                        .and_then(|b| match &b.statements[0] {
                            Statement::ReturnStatement(r) => r.argument.as_ref().map(|a| a.span()),
                            _ => None,
                        }),
                    _ => returns(&p.value),
                };
                let v = match only {
                    Some(o) => fix_expr(&src(o)),
                    None => format!("(() => {})()", fix(&src(body))),
                };
                out.push(format!("let {k} = $derived({v})"));
            }
        }
    }
    if let Some(m) = prop_of("methods") {
        if let Expression::ObjectExpression(o) = &m.value {
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    continue;
                };
                let Some(k) = key_name(&p.key) else { continue };
                if p.method {
                    if let Some((body, is_async, params)) = fn_body(&p.value) {
                        let ps: Vec<String> = params.iter().map(|x| src(*x)).collect();
                        out.push(dedent(&format!(
                            "{}function {k}({}) {}",
                            if is_async { "async " } else { "" },
                            ps.join(", "),
                            fix(&src(body))
                        )));
                    }
                } else {
                    out.push(format!("const {k} = {}", fix_expr(&src(p.value.span()))));
                }
            }
        }
    }
    let mut n = 0;
    if let Some(w) = prop_of("watch") {
        if let Expression::ObjectExpression(o) = &w.value {
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = p else {
                    continue;
                };
                let Some(k) = key_name(&p.key) else { continue };
                let Some((body, _, params)) = fn_body(&p.value) else {
                    issues.push(issue(
                        Code::WF702,
                        format!("this form of the watch \"{k}\" cannot be converted"),
                        Some("write it with $effect"),
                        base + p.span.start as usize,
                        base + p.span.start as usize,
                    ));
                    continue;
                };
                let param = params
                    .first()
                    .map(|x| src(*x))
                    .unwrap_or_else(|| "__v".into());
                let b = src(body);
                let inner = fix(&b[1..b.len() - 1]);
                out.push(format!("let __watched{n} = false\n$effect(() => {{\n  const {param} = {}\n  if (!__watched{n}) {{\n    __watched{n} = true\n    return\n  }}\n  {}\n}})", k.trim_start_matches("this."), inner.trim()));
                issues.push(issue(Code::WF701, format!("converted the watch \"{k}\" to $effect"), Some("the first run is skipped; it also runs when other $state read inside it changes"), base + p.span.start as usize, base + p.span.start as usize));
                n += 1;
            }
        }
    }
    if let Some(m) = prop_of("mounted") {
        if let Some((body, _, _)) = fn_body(&m.value) {
            let b = src(body);
            out.push(format!("let __mounted = false\n$effect(() => {{\n  if (__mounted) return\n  __mounted = true\n  {}\n}})", fix(&b[1..b.len() - 1]).trim()));
            issues.push(issue(
                Code::WF701,
                "converted mounted to $effect (marked to run only once)",
                None,
                base + m.span.start as usize,
                base + m.span.start as usize,
            ));
        }
    }
    if let Some(u) = prop_of("unmounted").or_else(|| prop_of("beforeUnmount")) {
        if let Some((body, _, _)) = fn_body(&u.value) {
            let b = src(body);
            out.push(format!(
                "$effect(() => () => {{\n  {}\n}})",
                fix(&b[1..b.len() - 1]).trim()
            ));
        }
    }
    s.code = out.join("\n");
    s
}

fn ret_of(b: &FunctionBody) -> Option<Span> {
    b.statements.iter().find_map(|st| match st {
        Statement::ReturnStatement(r) => r.argument.as_ref().map(|a| a.span()),
        _ => None,
    })
}

// -------------------------------------------------------------------- template

const KEYS: &[(&str, &str)] = &[
    ("enter", "Enter"),
    ("esc", "Escape"),
    ("space", " "),
    ("tab", "Tab"),
    ("up", "ArrowUp"),
    ("down", "ArrowDown"),
    ("left", "ArrowLeft"),
    ("right", "ArrowRight"),
    ("delete", "Delete"),
];

struct Template<'t> {
    s: &'t Script,
    issues: &'t mut Vec<Issue>,
    slots: &'t mut Vec<(String, bool)>,
    refs: &'t mut Vec<String>,
    /// Where the template starts in the file (node offsets are into the template).
    base: usize,
    src: &'t str,
    /// {#snippet}s for components' slots, written at the top level.
    hoisted: Vec<String>,
    snippet_names: HashSet<String>,
    /// Names a v-for or a slot brings into the markup below it.
    scope: Vec<String>,
}

fn word(s: &str) -> Regex {
    crate::re(&format!(r"\b{}\b", regex::escape(s)))
}

fn idents(s: &str) -> Vec<String> {
    crate::re(r"[A-Za-z_$][\w$]*")
        .find_iter(s)
        .map(|m| m.as_str().to_string())
        .collect()
}

impl Template<'_> {
    fn warn(
        &mut self,
        code: Code,
        message: impl Into<String>,
        help: Option<&str>,
        start: usize,
        end: usize,
    ) {
        self.issues.push(issue(
            code,
            message,
            help,
            self.base + start,
            self.base + end,
        ));
    }

    fn r(&self) -> Rewrite {
        let mut rename = HashMap::new();
        if let Some(m) = &self.s.model {
            rename.insert(m.name.clone(), m.prop.clone());
        }
        Rewrite {
            props_object: self.s.props_object.clone(),
            emit: Some("$emit".into()),
            rename,
            ..Default::default()
        }
    }

    fn expr(&mut self, code: &str) -> String {
        let c = crate::re(r"\$slots\.(\w+)")
            .replace_all(code, |m: &regex::Captures| {
                if &m[1] == "default" {
                    "children".to_string()
                } else {
                    m[1].to_string()
                }
            })
            .into_owned();
        if let Some(m) = crate::re(r"\$(attrs|refs|parent|root)").find(&c) {
            self.issues.push(issue(
                Code::WF702,
                format!("{} does not exist in Wingfold", m.as_str()),
                Some("rewrite it with props, bind:this or $context"),
                0,
                0,
            ));
        }
        rewrite_expr(c.trim(), &self.r())
    }

    fn children(&mut self, nodes: &[TNode]) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < nodes.len() {
            let n = &nodes[i];
            let if_dir = match n {
                TNode::Element(e) => e.dir("if"),
                _ => None,
            };
            let Some(if_dir) = if_dir else {
                out += &self.node(n, None);
                i += 1;
                continue;
            };
            let nl = |n: &TNode, src: &str| {
                if src[n.start()..n.end()].contains('\n') {
                    "\n"
                } else {
                    ""
                }
            };
            let cond = self.expr(if_dir.exp.as_deref().unwrap_or("true"));
            out += &format!(
                "{{#if {cond}}}{}{}{}",
                nl(n, self.src),
                self.node(n, Some("if")),
                nl(n, self.src)
            );
            let mut j = i + 1;
            loop {
                let mut k = j;
                while k < nodes.len()
                    && (matches!(nodes[k], TNode::Comment { .. })
                        || matches!(&nodes[k], TNode::Text { start, end } if self.src[*start..*end].trim().is_empty()))
                {
                    k += 1;
                }
                let Some(TNode::Element(m)) = nodes.get(k) else {
                    break;
                };
                let elif = m.dir("else-if");
                let els = m.dir("else");
                let node = &nodes[k];
                if let Some(d) = elif {
                    let c = self.expr(d.exp.as_deref().unwrap_or("true"));
                    out += &format!(
                        "{{:else if {c}}}{}{}{}",
                        nl(node, self.src),
                        self.node(node, Some("else-if")),
                        nl(node, self.src)
                    );
                } else if els.is_some() {
                    out += &format!(
                        "{{:else}}{}{}{}",
                        nl(node, self.src),
                        self.node(node, Some("else")),
                        nl(node, self.src)
                    );
                } else {
                    break;
                }
                j = k + 1;
                if els.is_some() {
                    break;
                }
            }
            out += "{/if}";
            i = j;
        }
        out
    }

    fn node(&mut self, n: &TNode, skip: Option<&str>) -> String {
        match n {
            TNode::Text { start, end } => escape_text(&self.src[*start..*end]),
            TNode::Comment { content, .. } => format!("<!--{content}-->"),
            TNode::Interp { expr, .. } => format!("{{{}}}", self.expr(expr)),
            TNode::Element(e) => self.element(e, skip),
        }
    }

    fn element(&mut self, n: &El, skip: Option<&str>) -> String {
        if skip != Some("for") {
            if let Some(vfor) = n.dir("for") {
                let Some(f) = parse_for(vfor.exp.as_deref().unwrap_or("")) else {
                    self.warn(
                        Code::WF702,
                        format!(
                            "cannot read v-for=\"{}\"",
                            vfor.exp.as_deref().unwrap_or("")
                        ),
                        None,
                        vfor.start,
                        vfor.end,
                    );
                    return String::new();
                };
                let key = n
                    .dirs()
                    .find(|d| d.name == "bind" && d.arg.as_deref() == Some("key"))
                    .and_then(|d| d.exp);
                let mut list = self.expr(&f.list);
                if f.list.trim().chars().all(|c| c.is_ascii_digit()) && !f.list.trim().is_empty() {
                    list = format!(
                        "Array.from({{ length: {} }}, (_, i) => i + 1)",
                        f.list.trim()
                    );
                }
                if f.key.is_some() {
                    self.warn(
                        Code::WF701,
                        "the third name of v-for (an object's key) cannot be converted",
                        Some("use an array from Object.entries(…)"),
                        vfor.start,
                        vfor.end,
                    );
                }
                let nl = if n.source(self.src).contains('\n') {
                    "\n"
                } else {
                    ""
                };
                let names = idents(&format!(
                    "{} {}",
                    f.item,
                    f.index.clone().unwrap_or_default()
                ));
                let count = names.len();
                self.scope.extend(names);
                let inner = self.element(n, Some("for"));
                self.scope.truncate(self.scope.len() - count);
                let key = key
                    .map(|k| format!(" ({})", self.expr(&k)))
                    .unwrap_or_default();
                return format!(
                    "{{#each {list} as {}{}{key}}}{nl}{inner}{nl}{{/each}}",
                    f.item,
                    f.index.map(|i| format!(", {i}")).unwrap_or_default()
                );
            }
        }
        if n.kind == Kind::Slot {
            return self.slot(n);
        }
        if n.kind == Kind::Template {
            if n.dir("slot").is_some() {
                return String::new(); // handled by the component
            }
            return self.children(&n.children);
        }
        let tag = n.tag.as_str();
        if matches!(
            tag,
            "Transition"
                | "transition"
                | "TransitionGroup"
                | "transition-group"
                | "KeepAlive"
                | "keep-alive"
        ) {
            self.warn(
                Code::WF701,
                format!("<{tag}> does not exist in Wingfold; only its content is kept"),
                Some("add motion with CSS transition / animation"),
                n.start,
                n.end,
            );
            return self.children(&n.children);
        }
        if tag == "Teleport" || tag == "teleport" {
            self.warn(
                Code::WF702,
                "<Teleport> cannot be converted (its content is rendered in place)",
                Some("put what should sit directly under body in the page's layout"),
                n.start,
                n.end,
            );
            return self.children(&n.children);
        }
        if tag == "component" {
            self.warn(
                Code::WF702,
                "<component :is> cannot be converted",
                Some("choose between components with {#if}"),
                n.start,
                n.end,
            );
            let s: String = n
                .source(self.src)
                .replace("--", "- -")
                .chars()
                .take(200)
                .collect();
            return format!("<!-- TODO(wingfold convert): {s} -->");
        }
        if tag == "RouterView" || tag == "router-view" {
            self.warn(
                Code::WF702,
                "<RouterView> cannot be converted",
                Some("in Wingfold Kit, {@render children()} in the layout is where the page goes"),
                n.start,
                n.end,
            );
            return "{@render children?.()}".into();
        }
        let is_comp = n.kind == Kind::Component;
        let mut name = if is_comp {
            pascal(tag)
        } else {
            tag.to_string()
        };
        let slotted = if is_comp {
            Some(self.component_slots(n))
        } else {
            None
        };
        let mut attrs: Vec<String> = Vec::new();
        let mut classes: Vec<String> = Vec::new();
        let mut styles: Vec<String> = Vec::new();
        let mut text_child: Option<String> = None;
        if tag == "RouterLink" || tag == "router-link" {
            name = "a".into();
            self.warn(
                Code::WF701,
                "turned <RouterLink> into <a href>",
                Some("moving between pages in Wingfold Kit works with plain links"),
                n.start,
                n.end,
            );
        }
        for a in &n.attrs {
            let Some(d) = sfc::directive(a) else {
                let v = a.value.as_deref();
                if a.name == "ref" {
                    if let Some(v) = v {
                        attrs.push(format!("bind:this={{{v}}}"));
                        self.refs.push(v.to_string());
                    }
                } else if a.name == "class" && v.is_some() {
                    classes.push(v.unwrap().to_string());
                } else if let ("style", Some(v)) = (a.name.as_str(), v) {
                    styles.push(v.trim().trim_end_matches(';').to_string());
                } else if name == "a" && a.name == "to" {
                    attrs.push(format!("href={}", attr_value(v.unwrap_or(""))));
                } else {
                    let an = if is_comp {
                        camel(&a.name)
                    } else {
                        a.name.clone()
                    };
                    attrs.push(match v {
                        None => an,
                        Some(v) => format!("{an}={}", attr_value(v)),
                    });
                }
                continue;
            };
            if d.dynamic {
                self.warn(
                    Code::WF702,
                    format!("a dynamic name ({}) cannot be converted", d.raw),
                    None,
                    d.start,
                    d.end,
                );
                continue;
            }
            let exp = d.exp.clone();
            let arg = d.arg.clone();
            match d.name.as_str() {
                "if" | "else-if" | "else" | "for" | "slot" | "cloak" => {}
                "bind" => match arg.as_deref() {
                    None => {
                        let e = self.expr(exp.as_deref().unwrap_or("{}"));
                        attrs.push(format!("{{...{e}}}"));
                    }
                    Some("key") => {
                        if n.dir("for").is_none() {
                            let e = self.expr(exp.as_deref().unwrap_or(""));
                            attrs.push(format!("data-key={{{e}}}"));
                        }
                    }
                    Some("class") => self.class_binding(exp.as_deref().unwrap_or(""), &mut classes, &mut attrs, &d),
                    Some("style") => self.style_binding(exp.as_deref().unwrap_or(""), &mut styles, &d),
                    Some("to") if name == "a" => {
                        let e = self.expr(exp.as_deref().unwrap_or(""));
                        attrs.push(format!("href={{{e}}}"));
                    }
                    Some(arg) => {
                        let e = self.expr(exp.as_deref().unwrap_or(arg));
                        attrs.push(format!("{}={{{e}}}", if is_comp { camel(arg) } else { arg.to_string() }));
                    }
                },
                "on" => {
                    let Some(arg) = arg else {
                        self.warn(Code::WF702, "v-on=\"{ … }\" (several at once) cannot be converted", Some("write each event as on<event>={…}"), d.start, d.end);
                        continue;
                    };
                    let h = self.handler(exp.as_deref(), &d.mods, &d);
                    let ev = if is_comp { event_prop(&arg) } else { format!("on{}", arg.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()) };
                    attrs.push(format!("{ev}={{{h}}}"));
                }
                "model" => {
                    let m = self.model(n, is_comp, arg.as_deref(), exp.as_deref().unwrap_or(""), &d.mods, &d);
                    attrs.extend(m);
                }
                "show" => {
                    let e = self.expr(exp.as_deref().unwrap_or("true"));
                    styles.push(format!("display: {{{e} ? \"\" : \"none\"}}"));
                }
                "text" => text_child = Some(format!("{{{}}}", self.expr(exp.as_deref().unwrap_or("")))),
                "html" => self.warn(Code::WF702, "v-html cannot be converted (Wingfold has no way to insert raw HTML)", Some("take the element with bind:this and set innerHTML inside $effect (trusted content only)"), d.start, d.end),
                "once" | "memo" => self.warn(Code::WF701, format!("v-{} is not converted (renders every time)", d.name), None, d.start, d.end),
                other => self.warn(Code::WF702, format!("the directive v-{other} cannot be converted"), Some("do the same inside the component with $effect and bind:this"), d.start, d.end),
            }
        }
        if let Some((a, _)) = &slotted {
            attrs.extend(a.iter().cloned());
        }
        if !classes.is_empty() {
            attrs.insert(0, format!("class=\"{}\"", classes.join(" ").trim()));
        }
        if !styles.is_empty() {
            attrs.push(format!("style=\"{}\"", styles.join("; ")));
        }
        let open = format!(
            "<{name}{}",
            if attrs.is_empty() {
                String::new()
            } else {
                format!(" {}", attrs.join(" "))
            }
        );
        if !is_comp && VOID.contains(&name.as_str()) {
            return format!("{open} />");
        }
        let inner = match (text_child, slotted) {
            (Some(t), _) => t,
            (None, Some((_, inner))) => inner,
            (None, None) => self.children(&n.children),
        };
        if is_comp && inner.trim().is_empty() {
            return format!("{open} />");
        }
        format!("{open}>{inner}</{name}>")
    }

    /// A component's slots: `<template #name="{ x }">` → a top-level {#snippet}
    /// passed as the `name` prop; the rest of its content → its children.
    fn component_slots(&mut self, n: &El) -> (Vec<String>, String) {
        let mut attrs = Vec::new();
        if let Some(own) = n.dir("slot") {
            // <Comp v-slot="{ item }">…</Comp>: the default slot, with props.
            let a = self.hoist(
                "children",
                own.exp.as_deref().unwrap_or(""),
                &n.children,
                n.start,
                n.end,
            );
            attrs.push(a);
            return (attrs, String::new());
        }
        let mut rest: Vec<&TNode> = Vec::new();
        for c in &n.children {
            let s = match c {
                TNode::Element(e) if e.kind == Kind::Template => e.dir("slot"),
                _ => None,
            };
            let Some(s) = s else {
                rest.push(c);
                continue;
            };
            let TNode::Element(e) = c else { unreachable!() };
            let name = s.arg.clone().unwrap_or_else(|| "default".into());
            let p = s.exp.clone().unwrap_or_default();
            if name == "default" && p.is_empty() {
                rest.extend(e.children.iter());
                continue;
            }
            let prop = if name == "default" {
                "children".to_string()
            } else {
                camel(&name)
            };
            let a = self.hoist(&prop, &p, &e.children, e.start, e.end);
            attrs.push(a);
        }
        // The rest, as written (gaps included).
        let inner = self.children_refs(&rest);
        (attrs, inner)
    }

    fn children_refs(&mut self, nodes: &[&TNode]) -> String {
        // Owned copies are not needed: render one by one, keeping v-if chains together.
        let mut out = String::new();
        let mut i = 0;
        while i < nodes.len() {
            let n = nodes[i];
            if matches!(n, TNode::Element(e) if e.dir("if").is_some()) {
                // A chain: collect its siblings and render them as a group.
                let mut j = i + 1;
                while j < nodes.len() {
                    let m = nodes[j];
                    let blank = matches!(m, TNode::Comment { .. })
                        || matches!(m, TNode::Text { start, end } if self.src[*start..*end].trim().is_empty());
                    let branch = matches!(m, TNode::Element(e) if e.dir("else-if").is_some() || e.dir("else").is_some());
                    if !(blank || branch) {
                        break;
                    }
                    j += 1;
                }
                let group: Vec<TNode> = nodes[i..j].iter().map(|n| clone_node(n)).collect();
                out += &self.children(&group);
                i = j;
                continue;
            }
            out += &self.node(n, None);
            i += 1;
        }
        out
    }

    /// A slot's content as a top-level snippet; the prop that passes it.
    fn hoist(
        &mut self,
        prop: &str,
        params: &str,
        kids: &[TNode],
        start: usize,
        end: usize,
    ) -> String {
        let stem = if prop == "children" { "content" } else { prop };
        let mut name = stem.to_string();
        let mut i = 2;
        while self.snippet_names.contains(&name)
            || self.s.states.contains(&name)
            || self.s.props.iter().any(|p| p.name == name)
        {
            name = format!("{stem}{i}");
            i += 1;
        }
        self.snippet_names.insert(name.clone());
        let own = idents(params);
        let outer = std::mem::replace(&mut self.scope, own.clone());
        let body = self.children(kids);
        self.scope = outer.clone();
        let used: Vec<&String> = outer
            .iter()
            .filter(|v| !own.contains(v) && word(v).is_match(&body))
            .collect();
        if !used.is_empty() {
            let list = used
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            self.warn(Code::WF702, format!("the slot content uses values of v-for ({list})"), Some("a {#snippet} in Wingfold can only be at the top level of the file; pass those values as arguments of the slot"), start, end);
        }
        self.hoisted
            .push(format!("{{#snippet {name}({params})}}{body}{{/snippet}}"));
        format!("{prop}={{{name}}}")
    }

    /// <slot name="x" :item="i">fallback</slot> → {@render x?.({ item: i })}.
    fn slot(&mut self, n: &El) -> String {
        let mut name = "default".to_string();
        let mut args: Vec<String> = Vec::new();
        for a in &n.attrs {
            match sfc::directive(a) {
                None if a.name == "name" => {
                    name = a.value.clone().unwrap_or_else(|| "default".into())
                }
                None => args.push(format!(
                    "{}: {:?}",
                    camel(&a.name),
                    a.value.clone().unwrap_or_default()
                )),
                Some(d) if d.name == "bind" => match &d.arg {
                    Some(arg) => {
                        let e = self.expr(d.exp.as_deref().unwrap_or(arg));
                        args.push(format!("{}: {e}", camel(arg)));
                    }
                    None => {
                        let e = self.expr(d.exp.as_deref().unwrap_or("{}"));
                        args.push(format!("...{e}"));
                    }
                },
                _ => {}
            }
        }
        let prop = if name == "default" {
            "children".to_string()
        } else {
            camel(&name)
        };
        let with = !args.is_empty() || self.slots.iter().any(|(n, w)| *n == name && *w);
        match self.slots.iter_mut().find(|(n, _)| *n == name) {
            Some(s) => s.1 = with,
            None => self.slots.push((name.clone(), with)),
        }
        let a = if args.is_empty() {
            String::new()
        } else {
            format!("{{ {} }}", args.join(", "))
        };
        let fallback = self.children(&n.children);
        if !fallback.trim().is_empty() {
            return format!("{{#if {prop}}}{{@render {prop}({a})}}{{:else}}{fallback}{{/if}}");
        }
        format!("{{@render {prop}?.({a})}}")
    }

    fn handler(&mut self, exp: Option<&str>, mods: &[String], d: &Dir) -> String {
        let code = exp.unwrap_or("").trim().to_string();
        let is_path =
            crate::re(r"^[A-Za-z_$][\w$]*(\??\.[A-Za-z_$][\w$]*|\[[^\]]+\])*$").is_match(&code);
        let is_fn = crate::re(r"^(async\s+)?(\([^)]*\)|[A-Za-z_$][\w$]*)\s*=>").is_match(&code)
            || crate::re(r"^(async\s+)?function\b").is_match(&code);
        let mut r = self.r();
        r.rename.insert("$event".into(), "e".into());
        let call = if code.is_empty() {
            String::new()
        } else if is_path {
            format!("{}(e)", self.expr(&code))
        } else if is_fn {
            format!("({})(e)", self.expr(&code))
        } else if code.contains(';') || code.contains('\n') {
            rewrite_code(&code, &r).trim().to_string()
        } else {
            rewrite_expr(&code, &r)
        };
        let mut guards: Vec<String> = Vec::new();
        for m in mods {
            match m.as_str() {
                "prevent" => guards.push("e.preventDefault()".into()),
                "stop" => guards.push("e.stopPropagation()".into()),
                "self" => guards.push("if (e.target !== e.currentTarget) return".into()),
                "ctrl" | "shift" | "alt" | "meta" => guards.push(format!("if (!e.{m}Key) return")),
                k => match KEYS.iter().find(|(n, _)| *n == k) {
                    Some((_, key)) => guards.push(format!("if (e.key !== {key:?}) return")),
                    None => self.warn(
                        Code::WF701,
                        format!("the event modifier .{k} is not converted"),
                        None,
                        d.start,
                        d.end,
                    ),
                },
            }
        }
        if guards.is_empty() {
            if is_path || is_fn {
                return self.expr(&code);
            }
            let param = if word("e").is_match(&call) { "e" } else { "" };
            return if call.contains('\n') || call.contains(';') {
                format!("({param}) => {{ {call} }}")
            } else {
                format!("({param}) => {call}")
            };
        }
        format!(
            "(e) => {{ {}{} }}",
            guards.join("; "),
            if call.is_empty() {
                String::new()
            } else {
                format!("; {call}")
            }
        )
    }

    fn model(
        &mut self,
        n: &El,
        is_comp: bool,
        arg: Option<&str>,
        exp: &str,
        mods: &[String],
        d: &Dir,
    ) -> Vec<String> {
        let target = self.expr(exp);
        if is_comp {
            let prop = arg.unwrap_or("modelValue");
            return vec![
                format!("{}={{{target}}}", camel(prop)),
                format!(
                    "{}={{(v) => ({target} = v)}}",
                    event_prop(&format!("update:{prop}"))
                ),
            ];
        }
        if mods
            .iter()
            .any(|m| m == "number" || m == "trim" || m == "lazy")
        {
            self.warn(
                Code::WF701,
                format!("v-model .{} is not converted", mods.join(".")),
                Some("transform the value in a $derived or inside oninput"),
                d.start,
                d.end,
            );
        }
        let ty = n
            .attrs
            .iter()
            .find(|a| a.name == "type")
            .and_then(|a| a.value.clone());
        // defineModel: the prop is read, the callback writes.
        if let Some(m) = &self.s.model {
            if exp.trim() == m.name {
                let prop = if ty.as_deref() == Some("checkbox") {
                    "checked"
                } else {
                    "value"
                };
                return vec![
                    format!("{prop}={{{}}}", m.prop),
                    format!("oninput={{(e) => {}?.(e.currentTarget.{prop})}}", m.event),
                ];
            }
        }
        match ty.as_deref() {
            Some("checkbox") => vec![format!("bind:checked={{{target}}}")],
            Some("radio") => {
                self.warn(
                    Code::WF702,
                    "v-model on radio buttons cannot be converted",
                    Some("write checked={x === value} and onchange={() => (x = value)}"),
                    d.start,
                    d.end,
                );
                vec![]
            }
            _ => vec![format!("bind:value={{{target}}}")],
        }
    }

    /// :class="{ a: x }" → class:a={x}; :class="[a, b]" / "expr" → class="… {…}".
    fn class_binding(
        &mut self,
        exp: &str,
        classes: &mut Vec<String>,
        attrs: &mut Vec<String>,
        d: &Dir,
    ) {
        let alloc = Allocator::default();
        let Ok(ast) = Parser::new(&alloc, exp, SourceType::tsx()).parse_expression() else {
            classes.push(format!("{{{}}}", self.expr(exp)));
            return;
        };
        let ast = match &ast {
            Expression::ParenthesizedExpression(p) => &p.expression,
            e => e,
        };
        match ast {
            Expression::ObjectExpression(o)
                if o.properties
                    .iter()
                    .all(|p| matches!(p, ObjectPropertyKind::ObjectProperty(q) if !q.computed)) =>
            {
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(q) = p else {
                        continue;
                    };
                    let key = key_name(&q.key).unwrap_or_default();
                    let val = self.expr(text(exp, q.value.span()));
                    for c in key.split_whitespace() {
                        if crate::re(r"^[A-Za-z_][\w-]*$").is_match(c) {
                            attrs.push(if q.shorthand && c == val {
                                format!("class:{c}")
                            } else {
                                format!("class:{c}={{{val}}}")
                            });
                        } else {
                            classes.push(format!("{{{val} ? {c:?} : \"\"}}"));
                        }
                    }
                }
            }
            Expression::ArrayExpression(a) => {
                let items: Vec<String> = a
                    .elements
                    .iter()
                    .map(|e| self.expr(text(exp, e.span())))
                    .collect();
                classes.push(format!(
                    "{{[{}].filter(Boolean).join(\" \")}}",
                    items.join(", ")
                ));
                if a.elements
                    .iter()
                    .any(|e| matches!(e.as_expression(), Some(Expression::ObjectExpression(_))))
                {
                    self.warn(
                        Code::WF701,
                        "an object inside a :class array cannot be converted",
                        Some("split it into class:name={condition}"),
                        d.start,
                        d.end,
                    );
                }
            }
            _ => classes.push(format!("{{{}}}", self.expr(exp))),
        }
    }

    /// :style="{ color: c, fontSize: s + 'px' }" → style="color: {c}; font-size: {s + 'px'}".
    fn style_binding(&mut self, exp: &str, styles: &mut Vec<String>, d: &Dir) {
        let alloc = Allocator::default();
        if let Ok(Expression::ObjectExpression(o)) =
            &Parser::new(&alloc, exp, SourceType::tsx()).parse_expression()
        {
            if o.properties
                .iter()
                .all(|p| matches!(p, ObjectPropertyKind::ObjectProperty(q) if !q.computed))
            {
                for p in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(q) = p else {
                        continue;
                    };
                    let key = kebab(&key_name(&q.key).unwrap_or_default());
                    let v = self.expr(text(exp, q.value.span()));
                    styles.push(format!("{key}: {{{v}}}"));
                }
                return;
            }
        }
        self.warn(
            Code::WF701,
            ":style is not a literal object, so it is passed as a string",
            Some("the form style=\"color: {c}\" is safer"),
            d.start,
            d.end,
        );
        let e = self.expr(exp);
        styles.push(format!("{{{e}}}"));
    }
}

/// A node again (v-if chains among a component's children are rendered from a slice of owned nodes).
fn clone_node(n: &TNode) -> TNode {
    match n {
        TNode::Text { start, end } => TNode::Text {
            start: *start,
            end: *end,
        },
        TNode::Comment {
            start,
            end,
            content,
        } => TNode::Comment {
            start: *start,
            end: *end,
            content: content.clone(),
        },
        TNode::Interp { start, end, expr } => TNode::Interp {
            start: *start,
            end: *end,
            expr: expr.clone(),
        },
        TNode::Element(e) => TNode::Element(El {
            tag: e.tag.clone(),
            kind: e.kind,
            attrs: e.attrs.clone(),
            children: e.children.iter().map(clone_node).collect(),
            start: e.start,
            end: e.end,
        }),
    }
}

struct For {
    item: String,
    index: Option<String>,
    key: Option<String>,
    list: String,
}

/// "(item, i) in items" → { item, index, list }.
fn parse_for(s: &str) -> Option<For> {
    let re = crate::re(r"^\s*(?:\(([^)]*)\)|([^\s]+))\s+(?:in|of)\s+([\s\S]+)$");
    let m = re.captures(s)?;
    let list = m[3].trim().to_string();
    if let Some(inner) = m.get(1).map(|x| x.as_str()) {
        // Destructured item: `({ id, name }, i)`.
        if inner.trim_start().starts_with('{') {
            let close = inner.find('}')?;
            let item = inner[..=close].trim().to_string();
            let rest: Vec<String> = inner[close + 1..]
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect();
            return Some(For {
                item,
                index: rest.first().cloned(),
                key: rest.get(1).cloned(),
                list,
            });
        }
        let names: Vec<String> = inner.split(',').map(|x| x.trim().to_string()).collect();
        return Some(For {
            item: names[0].clone(),
            index: names.get(1).cloned(),
            key: names.get(2).cloned(),
            list,
        });
    }
    Some(For {
        item: m[2].to_string(),
        index: None,
        key: None,
        list,
    })
}

#[allow(dead_code)]
fn _unused(_: BTreeMap<(), ()>) {}
