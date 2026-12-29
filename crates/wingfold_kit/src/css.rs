//! The app's CSS in `wingfold kit build`: `app/app.css` (your own, Tailwind's or
//! Bootstrap's output) and every component's scoped `<style>`, split by page
//! and minified by `wingfold_css`. Settings in `app/wf.json`:
//!
//! ```json
//! { "css": { "mode": "safe" | "aggressive", "safelist": ["show", "bg-*"], "keep": ["js-hook"],
//!            "presets": ["bootstrap"], "inline": 14336,
//!            "targets": { "chrome": 90, "firefox": 88, "safari": "14" } } }
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use wingfold_css::source::{rename, scan, Classes};
use wingfold_css::Options;

pub struct Config {
    pub opts: Options,
}

/// `app/wf.json` → the CSS options (defaults when there is no file).
pub fn config(app: &Path) -> Result<Config, String> {
    let mut opts = Options::default();
    let path = app.join("wf.json");
    if let Ok(text) = std::fs::read_to_string(&path) {
        let v: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let css = &v["css"];
        let list = |k: &str| -> Vec<String> {
            css[k]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        match css["mode"].as_str() {
            None | Some("safe") => {}
            Some("aggressive") => opts.aggressive = true,
            Some(m) => {
                return Err(format!(
                    "{}: css.mode is \"safe\" or \"aggressive\" ({m})",
                    path.display()
                ))
            }
        }
        opts.safelist = list("safelist");
        opts.keep = list("keep");
        for p in list("presets") {
            let Some(classes) = wingfold_css::preset(&p) else {
                return Err(format!(
                    "{}: css.presets has no {p} (bootstrap)",
                    path.display()
                ));
            };
            opts.safelist.extend(classes.iter().map(|c| c.to_string()));
        }
        if let Some(t) = css["targets"].as_object() {
            let mut b = wingfold_css::Browsers::FIVE_YEARS;
            for (k, v) in t {
                let text = v
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| v.as_f64().map(|f| f.to_string()));
                let Some(ver) = text.as_deref().and_then(wingfold_css::Browsers::version) else {
                    return Err(format!(
                        "{}: css.targets.{k} is a version number (e.g. \"16.4\")",
                        path.display()
                    ));
                };
                match k.as_str() {
                    "chrome" => b.chrome = ver,
                    "firefox" => b.firefox = ver,
                    "safari" => b.safari = ver,
                    _ => {
                        return Err(format!(
                            "{}: css.targets has no {k} (chrome / firefox / safari)",
                            path.display()
                        ))
                    }
                }
            }
            opts.browsers = Some(b);
        }
        if let Some(n) = css["inline"].as_u64() {
            opts.inline_budget = n as usize;
        }
    }
    Ok(Config { opts })
}

/// What the build knows about the CSS before compiling: every component's
/// classes, the renames (aggressive mode) and each component's scoped CSS.
#[derive(Default)]
pub struct Prep {
    pub scans: BTreeMap<PathBuf, Classes>,
    /// User class → short name (applied to the sources before compiling).
    pub renames: BTreeMap<String, String>,
    /// Component scope class (`wf-1a2b3c`) → short name (applied to the compiled code).
    pub scopes: BTreeMap<String, String>,
    /// Per component: its scope class (as in the compiled code) and its scoped CSS.
    pub styles: BTreeMap<PathBuf, (String, String)>,
    pub app_css: String,
}

fn matches(list: &[String], class: &str) -> bool {
    list.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => class.starts_with(prefix),
        None => p == class,
    })
}

/// `read`: a `.wf` file's source as the build compiles it (with optimized `<img>`s).
pub fn prepare(
    app: &Path,
    files: &[PathBuf],
    cfg: &Config,
    read: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<Prep, String> {
    let mut prep = Prep {
        app_css: std::fs::read_to_string(app.join("app.css")).unwrap_or_default(),
        ..Prep::default()
    };
    let mut sources = BTreeMap::new();
    let mut raw_css = prep.app_css.clone();
    for rel in files
        .iter()
        .filter(|r| r.extension().is_some_and(|e| e == "wf"))
    {
        let src = read(rel)?;
        if let Some(c) = scan(&src) {
            prep.scans.insert(rel.clone(), c);
        }
        if let Ok(doc) = wingfold_syntax::parse(&src) {
            if let Some(s) = doc.style {
                raw_css.push('\n');
                raw_css.push_str(&s.content);
            }
        }
        sources.insert(rel.clone(), src);
    }
    let opts = &cfg.opts;
    let css_names = if raw_css.trim().is_empty() {
        BTreeSet::new()
    } else {
        wingfold_css::class_names(&raw_css).map_err(|e| format!("cannot read the CSS: {e}"))?
    };

    let mut taken: BTreeSet<String> = css_names.clone();
    if opts.aggressive {
        // Renamed: classes the CSS styles and the markup uses, that no code names in a string, not kept or safelisted.
        let in_js: BTreeSet<&String> = prep.scans.values().flat_map(|c| c.in_js.iter()).collect();
        let mut counts: BTreeMap<&String, usize> = BTreeMap::new();
        for c in prep.scans.values() {
            for u in &c.used {
                *counts.entry(u).or_default() += 1;
                taken.insert(u.clone());
            }
        }
        let candidates: Vec<(String, usize)> = counts
            .into_iter()
            .filter(|(c, _)| {
                css_names.contains(*c)
                    && !in_js.contains(c)
                    && !matches(&opts.keep, c)
                    && !matches(&opts.safelist, c)
            })
            .map(|(c, n)| (c.clone(), n))
            .collect();
        for (c, _) in &candidates {
            taken.remove(c);
        }
        prep.renames = wingfold_css::short_names(&candidates, &taken);
        taken.extend(prep.renames.values().cloned());
    }

    for (rel, src) in &sources {
        let renamed = rename(src, &prep.renames);
        let built = wingfold_ir::build(&renamed, "C");
        if let Some(style) = built.ir.and_then(|ir| ir.style) {
            let scoped = wingfold_js::scope_css(&style.css, &style.scope_class);
            prep.styles.insert(rel.clone(), (style.scope_class, scoped));
        }
    }
    if opts.aggressive {
        // Scope classes go on every element of their component: shortened too.
        let scopes: Vec<(String, usize)> =
            prep.styles.values().map(|(s, _)| (s.clone(), 1)).collect();
        prep.scopes = wingfold_css::short_names(&scopes, &taken);
    }
    Ok(prep)
}

impl Prep {
    /// The source to compile (classes renamed in aggressive mode).
    pub fn source(&self, rel: &Path, source: String) -> String {
        if self.renames.is_empty() || !rel.extension().is_some_and(|e| e == "wf") {
            source
        } else {
            rename(&source, &self.renames)
        }
    }

    /// Compiled code with this component's scope class shortened.
    pub fn code(&self, rel: &Path, code: String) -> String {
        match self
            .styles
            .get(rel)
            .and_then(|(s, _)| self.scopes.get(s).map(|to| (s, to)))
        {
            Some((from, to)) => code.replace(from.as_str(), to),
            None => code,
        }
    }

    /// All the CSS: app.css, then each component's scoped `<style>` (scope classes as compiled).
    pub fn all_css(&self) -> String {
        let mut css = self.app_css.clone();
        for (_, scoped) in self.styles.values() {
            css.push('\n');
            css.push_str(scoped);
        }
        css
    }

    /// The renames for the CSS: user classes and scope classes.
    pub fn css_renames(&self) -> BTreeMap<String, String> {
        let mut m = self.renames.clone();
        m.extend(self.scopes.clone());
        m
    }

    /// The components `roots` show, following their `.wf` imports and what `imports` says a file's
    /// built module imports: other modules, which may import components (`export { Card } from`,
    /// `import("./Late.wf")`).
    pub fn reach(
        &self,
        roots: &[PathBuf],
        imports: &dyn Fn(&Path) -> Vec<PathBuf>,
    ) -> BTreeSet<PathBuf> {
        let mut seen = BTreeSet::new();
        let mut todo: Vec<PathBuf> = roots.to_vec();
        while let Some(r) = todo.pop() {
            if !seen.insert(r.clone()) {
                continue;
            }
            todo.extend(imports(&r));
            if let Some(c) = self.scans.get(&r) {
                for spec in &c.imports {
                    let p = normalize(&r.parent().unwrap_or(Path::new("")).join(spec));
                    todo.push(p);
                }
            }
        }
        seen
    }

    /// Classes (renamed) and ids the components can put on the page, with their scope classes,
    /// and every word in their code's strings (a class may be set from code).
    pub fn usage(&self, comps: &BTreeSet<PathBuf>) -> (BTreeSet<String>, BTreeSet<String>) {
        let (mut classes, mut ids) = (BTreeSet::new(), BTreeSet::new());
        for c in comps {
            if let Some(s) = self.scans.get(c) {
                for u in &s.used {
                    classes.insert(self.renames.get(u).cloned().unwrap_or_else(|| u.clone()));
                }
                ids.extend(s.ids.iter().cloned());
                // A class may come from code (`const c = ok ? "bg-emerald-500" : "bg-sky-500"`): its rules stay.
                classes.extend(s.in_js.iter().cloned());
            }
            if let Some((scope, _)) = self.styles.get(c) {
                classes.insert(
                    self.scopes
                        .get(scope)
                        .cloned()
                        .unwrap_or_else(|| scope.clone()),
                );
            }
        }
        (classes, ids)
    }
}

/// `routes/a/../lib/X.wf` → `lib/X.wf`.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}
