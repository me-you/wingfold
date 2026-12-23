//! `wingfold convert`: Vue single-file components (.vue) and React function components
//! (.jsx / .tsx) → Wingfold components (.wf).
//!
//! A one-off conversion: what comes out is the app's own code from then on. What
//! could not be converted is reported with where it was and how to finish it
//! (WF701–WF704, in the shape `wingfold check --json` uses):
//!
//! - WF701 warning: converted to something close but not the same (`watch` → `$effect`, …)
//! - WF702 error: not converted (render functions, custom directives, class components, …)
//! - WF703 warning: CSS Wingfold does not take as is (scss, CSS modules, `:deep()`, …)
//! - WF704 warning: an import with no Wingfold counterpart (vue-router, react-query, …)
//!
//! Scripts and JSX are read with oxc; Vue templates and SFC blocks with a parser of
//! this crate. The output keeps the code as it was written wherever nothing changes.

/// A regular expression, compiled once per pattern (they are built from names in loops).
pub(crate) fn re(pattern: &str) -> regex::Regex {
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::HashMap<String, regex::Regex>> = Default::default();
    }
    CACHE.with(|c| {
        if let Some(r) = c.borrow().get(pattern) {
            return r.clone();
        }
        let r = regex::Regex::new(pattern).expect("a valid pattern");
        c.borrow_mut().insert(pattern.to_string(), r.clone());
        r
    })
}

mod edit;
mod js;
mod react;
mod sfc;
mod vue;

/// One component of the output.
pub struct Converted {
    /// The output's file name without `.wf`.
    pub name: String,
    pub code: String,
    pub issues: Vec<Issue>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code {
    WF701,
    WF702,
    WF703,
    WF704,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::WF701 => "WF701",
            Code::WF702 => "WF702",
            Code::WF703 => "WF703",
            Code::WF704 => "WF704",
        }
    }
    /// WF702 is an error; the rest are warnings.
    pub fn is_error(self) -> bool {
        self == Code::WF702
    }
}

/// Something the conversion says about the source, at a byte range of it.
#[derive(Clone, Debug)]
pub struct Issue {
    pub code: Code,
    pub message: String,
    pub help: Option<String>,
    pub start: usize,
    pub end: usize,
}

pub(crate) fn issue(
    code: Code,
    message: impl Into<String>,
    help: Option<&str>,
    start: usize,
    end: usize,
) -> Issue {
    Issue {
        code,
        message: message.into(),
        help: help.map(String::from),
        start,
        end: end.max(start),
    }
}

/// The components of one source file: a .vue file gives one, a .jsx / .tsx file one per component.
pub fn convert(src: &str, file: &str) -> Result<Vec<Converted>, String> {
    if file.ends_with(".vue") {
        Ok(vec![vue::convert(src, file)])
    } else if file.ends_with(".jsx") || file.ends_with(".tsx") {
        Ok(react::convert(src, file))
    } else {
        Err(format!(
            "{file}: only .vue, .jsx and .tsx files are converted"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vue_script_setup() {
        let src = "<script setup lang=\"ts\">\nimport { ref, computed } from 'vue'\nconst n = ref(1)\nconst twice = computed(() => n.value * 2)\n</script>\n\n<template>\n  <button @click=\"n++\">{{ twice }}</button>\n</template>\n";
        let out = convert(src, "Counter.vue").unwrap();
        assert_eq!(out[0].name, "Counter");
        let code = &out[0].code;
        assert!(code.contains("let n = $state(1)"), "{code}");
        assert!(code.contains("let twice = $derived(n * 2)"), "{code}");
        assert!(
            code.contains("onclick={() => n++}") || code.contains("onclick={() => { n++ }}"),
            "{code}"
        );
        assert!(code.contains("{twice}"), "{code}");
    }

    #[test]
    fn react_function_component() {
        let src = "import { useState } from \"react\";\nexport default function Counter({ start }: { start: number }) {\n  const [n, setN] = useState(start);\n  return <button className=\"b\" onClick={() => setN(n + 1)}>{n}</button>;\n}\n";
        let out = convert(src, "Counter.tsx").unwrap();
        let code = &out[0].code;
        assert!(
            code.contains("let { start }: { start: number } = $props()"),
            "{code}"
        );
        assert!(code.contains("let n = $state(start)"), "{code}");
        assert!(code.contains("class=\"b\""), "{code}");
        assert!(
            code.contains("onclick={() => n = n + 1}")
                || code.contains("onclick={() => (n = n + 1)}"),
            "{code}"
        );
        assert!(out[0].issues.is_empty());
    }

    #[test]
    fn reports_what_is_not_converted() {
        let src = "import { Component } from \"react\";\nexport class Old extends Component { render() { return <p/>; } }\n";
        let out = convert(src, "Old.tsx").unwrap();
        assert!(out[0]
            .issues
            .iter()
            .any(|i| i.code == Code::WF702 && i.code.is_error()));
    }
}
