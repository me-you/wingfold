//! Syntax tree for a `.wf` component file.
//!
//! The tree keeps TypeScript expressions as raw source text plus their span.
//! Type-aware analysis of those expressions happens later, in `wingfold_ir`.

use serde::Serialize;

/// Byte range in the original `.wf` source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self {
            start: start as u32,
            end: end as u32,
        }
    }
}

/// A whole `.wf` file.
#[derive(Debug, Clone, Serialize)]
pub struct Document {
    /// `<script lang="ts">`: compiled to WASM where possible.
    pub script: Option<Script>,
    /// `<script lang="ts" host>`: always runs as JS.
    pub host_script: Option<Script>,
    /// `<style>`: scoped to the component by default.
    pub style: Option<Style>,
    /// Markup written at the top level of the file.
    pub fragment: Fragment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ScriptKind {
    Main,
    Host,
}

#[derive(Debug, Clone, Serialize)]
pub struct Script {
    pub kind: ScriptKind,
    pub lang: String,
    /// `engine="wasm"` / `engine="js"`: overrides the automatic choice of the default build.
    pub engine: Option<String>,
    /// `ssr="client"`: the server leaves this component's region empty and the browser draws it.
    pub ssr: Option<String>,
    /// `worker`: the component's WASM part (state, deriveds, handlers) runs in a Worker.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub worker: bool,
    /// Source text between the opening and closing tags.
    pub content: String,
    /// Span of `content` in the file, used to map script diagnostics back.
    pub content_span: Span,
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
pub struct Style {
    pub content: String,
    pub content_span: Span,
    pub span: Span,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Fragment {
    pub nodes: Vec<Node>,
}

/// A TypeScript expression kept as source text.
#[derive(Debug, Clone, Serialize)]
pub struct Expr {
    pub code: String,
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum Node {
    Text {
        data: String,
        span: Span,
    },
    /// `{expr}`
    Expr {
        expr: Expr,
        span: Span,
    },
    Element(Element),
    If(IfBlock),
    Each(EachBlock),
    Await(AwaitBlock),
    Snippet(SnippetBlock),
    /// `{@render expr}`
    Render {
        expr: Expr,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ElementKind {
    /// Lower-case tag: a real DOM element.
    Html,
    /// Upper-case first letter or dotted name: another component.
    Component,
}

#[derive(Debug, Clone, Serialize)]
pub struct Element {
    pub name: String,
    pub kind: ElementKind,
    pub attrs: Vec<Attr>,
    pub children: Fragment,
    pub self_closing: bool,
    pub span: Span,
}

/// One part of a quoted attribute value such as `class="a {b} c"`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum ValuePart {
    Text { data: String },
    Expr { expr: Expr },
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum Attr {
    /// `disabled` or `class="box"`
    Static {
        name: String,
        value: Option<String>,
        span: Span,
    },
    /// `value={x}`, `onclick={f}` or the shorthand `{x}`
    Dynamic {
        name: String,
        expr: Expr,
        span: Span,
    },
    /// `class="a {b}"`
    Interpolated {
        name: String,
        parts: Vec<ValuePart>,
        span: Span,
    },
    /// `bind:value={x}`
    Bind {
        prop: String,
        expr: Expr,
        span: Span,
    },
    /// `{...props}`
    Spread { expr: Expr, span: Span },
}

#[derive(Debug, Clone, Serialize)]
pub struct IfBranch {
    pub test: Expr,
    pub body: Fragment,
}

/// `{#if a}…{:else if b}…{:else}…{/if}`
#[derive(Debug, Clone, Serialize)]
pub struct IfBlock {
    pub branches: Vec<IfBranch>,
    pub alternate: Option<Fragment>,
    pub span: Span,
}

/// `{#each list as item, index (key)}…{:else}…{/each}`
#[derive(Debug, Clone, Serialize)]
pub struct EachBlock {
    pub list: Expr,
    /// The item pattern as written, e.g. `t` or `{ id, title }`.
    pub item: String,
    pub index: Option<String>,
    pub key: Option<Expr>,
    pub body: Fragment,
    pub fallback: Option<Fragment>,
    pub span: Span,
}

/// `{:then value}…` or `{:catch error}…` of an `{#await}` block.
#[derive(Debug, Clone, Serialize)]
pub struct AwaitBranch {
    /// The name (or destructuring pattern) as written; empty if none.
    pub pattern: String,
    pub body: Fragment,
}

/// `{#await promise}pending{:then value}…{:catch error}…{/await}`,
/// also `{#await promise then value}…{/await}` (nothing while pending).
#[derive(Debug, Clone, Serialize)]
pub struct AwaitBlock {
    pub promise: Expr,
    pub pending: Option<Fragment>,
    pub then: Option<AwaitBranch>,
    pub catch: Option<AwaitBranch>,
    pub span: Span,
}

/// `{#snippet name(params)}…{/snippet}`
#[derive(Debug, Clone, Serialize)]
pub struct SnippetBlock {
    pub name: String,
    /// Parameter list as written, without the parentheses.
    pub params: String,
    pub body: Fragment,
    pub span: Span,
}
