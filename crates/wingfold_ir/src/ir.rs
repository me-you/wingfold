//! Intermediate representation shared by every backend.
//!
//! One `ComponentIr` is produced per `.wf` file. The WASM, JS and SSR
//! backends all read the same structure, so placement mistakes change only
//! speed, never behaviour.

use crate::namespace::Namespace;
use serde::Serialize;
use wingfold_syntax::Span;

/// Index into `ComponentIr::signals`. Also the node id used by the WASM
/// dependency graph.
pub type SignalId = u32;
/// Index into `TemplateIr::blocks`.
pub type BlockId = u32;

#[derive(Debug, Clone, Serialize)]
pub struct ComponentIr {
    pub name: String,
    /// Props, `$state` and `$derived` values, in declaration order.
    pub signals: Vec<SignalIr>,
    pub functions: Vec<FunctionIr>,
    /// Top-level `$effect`s: what each reads and writes (they run in JS).
    pub effects: Vec<EffectIr>,
    /// Names exported from `<script host>`.
    pub host_exports: Vec<String>,
    pub template: TemplateIr,
    pub style: Option<StyleIr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SignalKind {
    /// From `$props()`: written by the parent component.
    Prop,
    /// `$state(init)`
    State,
    /// `$derived(expr)`: synchronous derived value.
    Derived,
    /// `$derived.heavy(expr)`: asynchronous, may run on a worker thread.
    DerivedHeavy,
    /// Imported from a `.wf.ts` module; `expr` holds the module path.
    Imported,
}

/// Value types the WASM backend understands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
pub enum ValType {
    I32,
    F64,
    Bool,
    /// Strings go through the string table, see the runtime design notes.
    Str,
    Array {
        elem: Box<ValType>,
    },
    /// A named interface or type alias, laid out as a struct in linear memory.
    Struct {
        name: String,
    },
    /// Not representable in WASM; `ts` is the type as written (or "?" if absent).
    Unknown {
        ts: String,
    },
}

impl ValType {
    pub fn wasm_representable(&self) -> bool {
        match self {
            ValType::Unknown { .. } => false,
            ValType::Array { elem } => elem.wasm_representable(),
            _ => true,
        }
    }
}

/// Where a computation runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "target")]
pub enum Placement {
    Wasm,
    /// Runs as JS. `reasons` says why it could not go to WASM.
    Js {
        reasons: Vec<String>,
    },
}

impl Placement {
    pub fn from_reasons(reasons: Vec<String>) -> Self {
        if reasons.is_empty() {
            Placement::Wasm
        } else {
            Placement::Js { reasons }
        }
    }
    pub fn is_wasm(&self) -> bool {
        matches!(self, Placement::Wasm)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SignalIr {
    pub id: SignalId,
    pub name: String,
    pub kind: SignalKind,
    pub ty: ValType,
    /// Initial value (`State`), derivation (`Derived*`) or empty (`Prop`).
    pub expr: String,
    /// Signals this one reads. Fixed at compile time.
    pub deps: Vec<SignalId>,
    pub placement: Placement,
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
pub struct EffectIr {
    pub reads: Vec<SignalId>,
    pub writes: Vec<SignalId>,
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
pub struct FunctionIr {
    pub name: String,
    pub reads: Vec<SignalId>,
    /// Signals assigned or mutated (`x = …`, `x++`, `list.push(…)`).
    pub writes: Vec<SignalId>,
    pub is_async: bool,
    pub placement: Placement,
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateIr {
    pub root: BlockId,
    pub blocks: Vec<BlockIr>,
    pub snippets: Vec<SnippetIr>,
}

/// A static HTML skeleton cloned once per instance, plus the places where
/// it changes. `<!>` comments in `html` are anchors for dynamic content.
#[derive(Debug, Clone, Serialize)]
pub struct BlockIr {
    pub id: BlockId,
    pub html: String,
    /// Of the elements at the top of `html`.
    pub namespace: Namespace,
    /// Names introduced by the enclosing `{#each}` or snippet parameters.
    pub locals: Vec<String>,
    pub bindings: Vec<BindingIr>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BindingIr {
    /// Child indices from the block's top-level nodes down to the target node.
    pub path: Vec<u32>,
    pub kind: BindingKind,
    pub span: Span,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExprIr {
    pub code: String,
    pub deps: Vec<SignalId>,
    pub placement: Placement,
}

#[derive(Debug, Clone, Serialize)]
pub struct IfBranchIr {
    pub test: ExprIr,
    pub block: BlockId,
}

#[derive(Debug, Clone, Serialize)]
pub struct PropBindingIr {
    pub name: String,
    pub value: ExprIr,
}

/// What says which `<option>`s are chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SelectFrom {
    /// `value={…}`
    Value,
    /// `bind:value={state}`: also written when the user chooses.
    Bind,
    /// `{...obj}`: `obj.value`, if there is one.
    Spread,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum BindingKind {
    /// Replace the `<!>` anchor with a text node kept in sync with `value`.
    Text {
        value: ExprIr,
    },
    /// The element's only child is `{value}`: set `textContent` directly.
    ElementText {
        value: ExprIr,
    },
    Attr {
        name: String,
        value: ExprIr,
    },
    /// `onclick={handler}` on a DOM element (delegated to the root).
    Event {
        event: String,
        handler: ExprIr,
    },
    /// `bind:value={state}`
    Bind {
        prop: String,
        target: ExprIr,
    },
    Spread {
        value: ExprIr,
    },
    /// The chosen `<option>`s of a `<select>`. Comes after the bindings of its content:
    /// choosing needs the options.
    Select {
        value: ExprIr,
        from: SelectFrom,
    },
    If {
        branches: Vec<IfBranchIr>,
        alternate: Option<BlockId>,
    },
    Each {
        list: ExprIr,
        item: String,
        index: Option<String>,
        key: Option<ExprIr>,
        block: BlockId,
        fallback: Option<BlockId>,
    },
    /// `{#await}`: `then` / `catch` are (pattern, block); their blocks see
    /// the pattern's names as locals.
    Await {
        promise: ExprIr,
        pending: Option<BlockId>,
        then: Option<(String, BlockId)>,
        catch: Option<(String, BlockId)>,
    },
    Component {
        name: String,
        props: Vec<PropBindingIr>,
        /// Child markup, passed as the implicit `children` snippet.
        children: Option<BlockId>,
    },
    Render {
        call: ExprIr,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct SnippetIr {
    pub name: String,
    pub params: String,
    pub block: BlockId,
}

#[derive(Debug, Clone, Serialize)]
pub struct StyleIr {
    /// Class added to every element of this component to scope its CSS.
    pub scope_class: String,
    /// CSS as written. Selector rewriting is done by the CSS backend.
    pub css: String,
}

// ------------------------------------------------------------- diagnostics

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub help: Option<String>,
    pub span: Span,
}

impl Diagnostic {
    pub fn error(code: &'static str, message: impl Into<String>, span: Span) -> Self {
        Self {
            severity: Severity::Error,
            code,
            message: message.into(),
            help: None,
            span,
        }
    }
    pub fn warning(code: &'static str, message: impl Into<String>, span: Span) -> Self {
        Self {
            severity: Severity::Warning,
            code,
            message: message.into(),
            help: None,
            span,
        }
    }
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }
}
