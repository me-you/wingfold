//! CSS for Wingfold Kit: the app's stylesheet (`app/app.css`, e.g. Tailwind's or
//! Bootstrap's output) and every component's scoped `<style>`, turned into
//!
//! - **inline**: per page, exactly the rules its markup can match, put in
//!   `<head>` when they fit the budget (14 KB of brotli by default: the first
//!   round trip), so the page paints without waiting for a stylesheet;
//! - **shared**: the rules more than one page uses, one cached file;
//! - **per page**: the rules only that page uses, loaded with it.
//!
//! Classes no page can produce are removed (selector by selector), and the
//! result is minified by Lightning CSS. In aggressive mode class names are
//! also shortened (`.user-profile-card` → `.a`), here and in the markup
//! ([`source::rename`]).
//!
//! The compiler knows which classes each page's components can produce, so
//! this is exact for markup; what it cannot see is classes built at run time
//! (`` `bg-${c}-500` ``, `classList.add(x)`): those go in the safelist (kept
//! everywhere, never renamed). A class whose name appears in a string in the
//! code keeps its name.

pub mod source;

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lightningcss::rules::{CssRule, CssRuleList};
use lightningcss::selector::{Component, Selector};
use lightningcss::stylesheet::{MinifyOptions, ParserOptions, PrinterOptions, StyleSheet};
use lightningcss::targets::Targets;
use lightningcss::values::ident::Ident;
use lightningcss::visit_types;
use lightningcss::visitor::{Visit, VisitTypes, Visitor};

#[derive(Debug, Clone)]
pub struct Options {
    /// Shorten class names (needs the markup renamed the same way).
    pub aggressive: bool,
    /// Classes made at run time: `"show"`, `"btn-*"` (a prefix). Kept on every page, never renamed.
    pub safelist: Vec<String>,
    /// Classes never renamed (still removed if unused).
    pub keep: Vec<String>,
    /// Largest inline CSS per page, in bytes after brotli.
    pub inline_budget: usize,
    /// Oldest browsers the output must work in. None: Tailwind v4's own (Safari 16.4,
    /// Chrome 111, Firefox 128) if the CSS is Tailwind v4's, else [`Browsers::FIVE_YEARS`].
    pub browsers: Option<Browsers>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            aggressive: false,
            safelist: Vec::new(),
            keep: Vec::new(),
            inline_budget: 14 * 1024,
            browsers: None,
        }
    }
}

/// Oldest versions (major, minor) per engine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Browsers {
    pub chrome: (u32, u32),
    pub firefox: (u32, u32),
    pub safari: (u32, u32),
}

impl Browsers {
    /// About the last five years.
    pub const FIVE_YEARS: Browsers = Browsers {
        chrome: (90, 0),
        firefox: (88, 0),
        safari: (14, 0),
    };
    /// What Tailwind CSS v4 needs anyway: older browsers gain nothing from lowering its output.
    pub const TAILWIND_4: Browsers = Browsers {
        chrome: (111, 0),
        firefox: (128, 0),
        safari: (16, 4),
    };

    /// `"16.4"` → (16, 4).
    pub fn version(v: &str) -> Option<(u32, u32)> {
        let mut it = v.split('.');
        let major = it.next()?.trim().parse().ok()?;
        let minor = it.next().map_or(Some(0), |m| m.trim().parse().ok())?;
        Some((major, minor))
    }

    fn for_css(opts: &Options, css: &str) -> Browsers {
        opts.browsers.unwrap_or(if css.contains("tailwindcss v4") {
            Browsers::TAILWIND_4
        } else {
            Browsers::FIVE_YEARS
        })
    }

    fn targets(self) -> Targets {
        let v = |(major, minor): (u32, u32)| Some(major << 16 | minor << 8);
        let mut t = Targets::from(lightningcss::targets::Browsers {
            chrome: v(self.chrome),
            edge: v(self.chrome),
            opera: v((self.chrome.0.saturating_sub(14), 0)),
            samsung: v((if self.chrome.0 >= 111 { 23 } else { 15 }, 0)),
            firefox: v(self.firefox),
            safari: v(self.safari),
            ios_saf: v(self.safari),
            ..lightningcss::targets::Browsers::default()
        });
        // (No `android`: Chrome for Android follows `chrome`; the old Android browser's data makes `:host` look unsupported.)
        // All of them read `system-ui`: no long fallback font list.
        t.exclude = lightningcss::targets::Features::FontFamilySystemUi;
        t
    }
}

/// Classes that stay used whatever the markup says, from well-known frameworks.
pub fn preset(name: &str) -> Option<&'static [&'static str]> {
    match name {
        // Classes Bootstrap's JavaScript adds and removes (modal, dropdown, collapse, tooltip, carousel…).
        "bootstrap" => Some(&[
            "show",
            "showing",
            "hiding",
            "active",
            "fade",
            "collapse",
            "collapsing",
            "collapse-horizontal",
            "modal-open",
            "modal-static",
            "modal-backdrop",
            "offcanvas-backdrop",
            "dropdown-menu-end",
            "was-validated",
            "is-valid",
            "is-invalid",
            "tooltip",
            "tooltip-inner",
            "tooltip-arrow",
            "bs-tooltip-*",
            "popover",
            "popover-header",
            "popover-body",
            "popover-arrow",
            "bs-popover-*",
            "carousel-item-*",
            "disabled",
        ]),
        _ => None,
    }
}

#[derive(Debug, Default)]
pub struct PageCss {
    /// For `<style>` in the page's `<head>`: every rule the page uses (None: over the budget).
    pub inline: Option<String>,
    /// Rules no other page uses (may be empty).
    pub own: String,
}

#[derive(Debug, Default)]
pub struct Output {
    pub shared: String,
    pub pages: Vec<PageCss>,
    /// Class renames applied to the CSS (aggressive mode): give the same to [`source::rename`].
    pub renames: BTreeMap<String, String>,
    /// Bytes of CSS before (all sources) and after (shared + all page files), not compressed.
    pub before: usize,
    pub after: usize,
}

fn matches(list: &[String], class: &str) -> bool {
    list.iter().any(|p| match p.strip_suffix('*') {
        Some(prefix) => class.starts_with(prefix),
        None => p == class,
    })
}

/// The classes and ids a selector needs on the element and its ancestors
/// (inside `:not(…)`, `:is(…)`, `:where(…)`, `:has(…)` is not required).
fn needs(sel: &Selector) -> (Vec<String>, Vec<String>) {
    let (mut c, mut i) = (Vec::new(), Vec::new());
    for comp in sel.iter_raw_match_order() {
        match comp {
            Component::Class(n) => c.push(n.0.to_string()),
            Component::ID(n) => i.push(n.0.to_string()),
            _ => {}
        }
    }
    (c, i)
}

/// Every class a stylesheet names.
struct ClassNames(BTreeSet<String>);
impl<'i> Visitor<'i> for ClassNames {
    type Error = ();
    fn visit_types(&self) -> VisitTypes {
        visit_types!(SELECTORS)
    }
    fn visit_selector(&mut self, s: &mut Selector<'i>) -> Result<(), ()> {
        for comp in s.iter_raw_match_order() {
            if let Component::Class(n) = comp {
                self.0.insert(n.0.to_string());
            }
        }
        Ok(())
    }
}

struct Rename<'m>(&'m BTreeMap<String, String>);
impl<'i> Visitor<'i> for Rename<'_> {
    type Error = ();
    fn visit_types(&self) -> VisitTypes {
        visit_types!(SELECTORS)
    }
    fn visit_selector(&mut self, s: &mut Selector<'i>) -> Result<(), ()> {
        for comp in s.iter_mut_raw_match_order() {
            match comp {
                Component::Class(n) => {
                    if let Some(to) = self.0.get(n.0.as_ref()) {
                        *n = Ident(to.clone().into());
                    }
                }
                // Inside :not / :is / :where / :has.
                Component::Negation(list)
                | Component::Is(list)
                | Component::Where(list)
                | Component::Any(_, list) => {
                    for inner in list.iter_mut() {
                        self.visit_selector(inner)?;
                    }
                }
                Component::Has(list) => {
                    for inner in list.iter_mut() {
                        self.visit_selector(inner)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Every class named in `css` (to know which markup classes are worth renaming).
pub fn class_names(css: &str) -> Result<BTreeSet<String>, String> {
    let mut sheet = StyleSheet::parse(css, ParserOptions::default()).map_err(|e| e.to_string())?;
    let mut v = ClassNames(BTreeSet::new());
    let _ = sheet.visit(&mut v);
    Ok(v.0)
}

/// Short class names, most used first: `a` … `z`, `A` … `Z`, then two letters (`aa`, `ab`, …).
/// Names in `taken` (classes that keep their names) are skipped.
pub fn short_names(
    classes: &[(String, usize)],
    taken: &BTreeSet<String>,
) -> BTreeMap<String, String> {
    const FIRST: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const REST: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-";
    let mut order: Vec<&(String, usize)> = classes.iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut n = 0usize;
    let mut next = || loop {
        let mut k = n;
        n += 1;
        let mut s = String::new();
        s.push(FIRST[k % FIRST.len()] as char);
        k /= FIRST.len();
        while k > 0 {
            k -= 1;
            s.push(REST[k % REST.len()] as char);
            k /= REST.len();
        }
        if !taken.contains(&s) {
            return s;
        }
    };
    let mut out = BTreeMap::new();
    for (c, _) in order {
        let s = next();
        // Only when it is actually shorter.
        if s.len() < c.len() {
            out.insert(c.clone(), s);
        }
    }
    out
}

/// Drops the selectors that need a class in `unused`, and rules left with none (inside @media too).
fn prune(rules: &mut CssRuleList, unused: &HashSet<String>) {
    rules.0.retain_mut(|r| match r {
        CssRule::Style(s) => {
            s.selectors
                .0
                .retain(|sel| !needs(sel).0.iter().any(|c| unused.contains(c)));
            !s.selectors.0.is_empty()
        }
        CssRule::Media(m) => {
            prune(&mut m.rules, unused);
            !m.rules.0.is_empty()
        }
        CssRule::Supports(m) => {
            prune(&mut m.rules, unused);
            !m.rules.0.is_empty()
        }
        CssRule::LayerBlock(m) => {
            prune(&mut m.rules, unused);
            !m.rules.0.is_empty()
        }
        CssRule::Container(m) => {
            prune(&mut m.rules, unused);
            !m.rules.0.is_empty()
        }
        _ => true,
    });
}

fn brotli_len(s: &str) -> usize {
    use std::io::Write;
    let mut out = Vec::new();
    {
        let mut w = brotli::CompressorWriter::new(&mut out, 4096, 11, 22);
        let _ = w.write_all(s.as_bytes());
    }
    out.len()
}

/// Which pages a rule can apply to: a bit per page.
type Pages = Vec<bool>;

struct Usage<'a> {
    classes: &'a [BTreeSet<String>],
    ids: &'a [BTreeSet<String>],
    safelist: &'a [String],
}

impl Usage<'_> {
    fn all(&self) -> Pages {
        vec![true; self.classes.len()]
    }
    fn of(&self, rule: &CssRule) -> Pages {
        match rule {
            CssRule::Style(s) => {
                let mut out = vec![false; self.classes.len()];
                for sel in s.selectors.0.iter() {
                    let (cs, is) = needs(sel);
                    for (p, hit) in out.iter_mut().enumerate() {
                        if !*hit
                            && cs
                                .iter()
                                .all(|c| self.classes[p].contains(c) || matches(self.safelist, c))
                            && is.iter().all(|i| self.ids[p].contains(i))
                        {
                            *hit = true;
                        }
                    }
                }
                out
            }
            CssRule::Media(m) => self.union(&m.rules),
            CssRule::Supports(m) => self.union(&m.rules),
            CssRule::LayerBlock(m) => self.union(&m.rules),
            CssRule::Container(m) => self.union(&m.rules),
            // @font-face, @keyframes, @property, @import, @layer statements, …: everywhere.
            _ => self.all(),
        }
    }
    fn union(&self, rules: &CssRuleList) -> Pages {
        let mut out = vec![false; self.classes.len()];
        for r in &rules.0 {
            for (o, x) in out.iter_mut().zip(self.of(r)) {
                *o |= x;
            }
        }
        out
    }
}

/// A copy of `rules` with only the rules `keep` accepts (looking inside @media and the like).
fn filter<'i>(
    rules: &CssRuleList<'i>,
    u: &Usage,
    keep: &dyn Fn(&CssRule, &Pages) -> bool,
) -> CssRuleList<'i> {
    let mut out = Vec::new();
    for r in &rules.0 {
        let inner = |list: &CssRuleList<'i>| filter(list, u, keep);
        match r {
            CssRule::Media(m) => {
                let rules = inner(&m.rules);
                if !rules.0.is_empty() {
                    let mut m = m.clone();
                    m.rules = rules;
                    out.push(CssRule::Media(m));
                }
            }
            CssRule::Supports(m) => {
                let rules = inner(&m.rules);
                if !rules.0.is_empty() {
                    let mut m = m.clone();
                    m.rules = rules;
                    out.push(CssRule::Supports(m));
                }
            }
            CssRule::LayerBlock(m) => {
                let rules = inner(&m.rules);
                if !rules.0.is_empty() {
                    let mut m = m.clone();
                    m.rules = rules;
                    out.push(CssRule::LayerBlock(m));
                }
            }
            CssRule::Container(m) => {
                let rules = inner(&m.rules);
                if !rules.0.is_empty() {
                    let mut m = m.clone();
                    m.rules = rules;
                    out.push(CssRule::Container(m));
                }
            }
            other => {
                if keep(other, &u.of(other)) {
                    out.push(other.clone());
                }
            }
        }
    }
    CssRuleList(out)
}

/// The properties a style rule sets (`padding`, `--tw-shadow`, …).
fn props_of(rule: &CssRule) -> Vec<String> {
    match rule {
        CssRule::Style(s) => s
            .declarations
            .declarations
            .iter()
            .chain(s.declarations.important_declarations.iter())
            .map(|p| p.property_id().name().to_string())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether two properties can set the same thing (equal, or one a shorthand of the other).
fn overlaps(a: &str, b: &str) -> bool {
    a == b
        || (b.len() > a.len()
            && b.starts_with(a)
            && b.as_bytes()[a.len()] == b'-'
            && !a.starts_with("--"))
        || (a.len() > b.len()
            && a.starts_with(b)
            && a.as_bytes()[b.len()] == b'-'
            && !b.starts_with("--"))
}

/// The style rules in stylesheet order, looking inside @media and the like.
fn leaves<'a, 'i>(rules: &'a CssRuleList<'i>, out: &mut Vec<&'a CssRule<'i>>) {
    for r in &rules.0 {
        match r {
            CssRule::Media(m) => leaves(&m.rules, out),
            CssRule::Supports(m) => leaves(&m.rules, out),
            CssRule::LayerBlock(m) => leaves(&m.rules, out),
            CssRule::Container(m) => leaves(&m.rules, out),
            other => out.push(other),
        }
    }
}

/// Rules only one page uses that must still go in the shared file. A page file
/// loads after the shared one, so a page-only rule followed in the stylesheet by
/// a shared rule of the same page setting the same property (`text-brand-700`,
/// then `dark:text-white`) would win where the later one should. Such a rule
/// stays in the shared file, in its place. (Keyed by address in the sheet.)
fn kept_in_order(rules: &CssRuleList, u: &Usage) -> HashSet<usize> {
    let mut all = Vec::new();
    leaves(rules, &mut all);
    let n = u.classes.len();
    let mut later: Vec<Vec<String>> = vec![Vec::new(); n];
    let mut keep = HashSet::new();
    for r in all.into_iter().rev() {
        let p = u.of(r);
        let props = props_of(r);
        if props.is_empty() {
            continue;
        }
        let users: Vec<usize> = (0..n).filter(|&k| p[k]).collect();
        if let [only] = users[..] {
            if n > 1
                && props
                    .iter()
                    .any(|a| later[only].iter().any(|b| overlaps(a, b)))
            {
                keep.insert(r as *const CssRule as usize);
            } else {
                continue;
            }
        }
        for k in users {
            later[k].extend(props.iter().cloned());
        }
    }
    keep
}

/// `license`: with the `/*! … */` comments (in one file only, not in every page's).
fn print<'i>(
    sheet: &StyleSheet<'i>,
    rules: CssRuleList<'i>,
    license: bool,
    targets: Targets,
) -> Result<String, String> {
    if rules.0.is_empty() {
        return Ok(String::new());
    }
    let mut s = StyleSheet::new(sheet.sources.clone(), rules, ParserOptions::default());
    if license {
        s.license_comments = sheet.license_comments.clone();
    }
    s.to_css(PrinterOptions {
        minify: true,
        targets,
        ..PrinterOptions::default()
    })
    .map(|r| r.code)
    .map_err(|e| e.to_string())
}

/// Splits and minifies `css` for the pages whose classes and ids are given
/// (already renamed, if `renames` is not empty).
pub fn optimize(
    css: &str,
    classes: &[BTreeSet<String>],
    ids: &[BTreeSet<String>],
    renames: &BTreeMap<String, String>,
    opts: &Options,
) -> Result<Output, String> {
    let mut sheet = StyleSheet::parse(
        css,
        ParserOptions {
            filename: "app.css".into(),
            ..ParserOptions::default()
        },
    )
    .map_err(|e| e.to_string())?;
    if !renames.is_empty() {
        let _ = sheet.visit(&mut Rename(renames));
    }
    // Classes no page can produce go (selector by selector), unless safelisted.
    let mut named = ClassNames(BTreeSet::new());
    let _ = sheet.visit(&mut named);
    let used: HashSet<&String> = classes.iter().flatten().collect();
    let unused: HashSet<String> = named
        .0
        .into_iter()
        .filter(|c| !used.contains(c) && !matches(&opts.safelist, c))
        .collect();
    prune(&mut sheet.rules, &unused);
    let targets = Browsers::for_css(opts, css).targets();
    sheet
        .minify(MinifyOptions {
            targets,
            ..MinifyOptions::default()
        })
        .map_err(|e| e.to_string())?;

    let u = Usage {
        classes,
        ids,
        safelist: &opts.safelist,
    };
    let n = classes.len();
    let count = |p: &Pages| p.iter().filter(|x| **x).count();
    let kept = kept_in_order(&sheet.rules, &u);
    let is_kept = |r: &CssRule| kept.contains(&(r as *const CssRule as usize));
    let shared = print(
        &sheet,
        filter(&sheet.rules, &u, &|r, p| {
            count(p) >= 2 || (n == 1 && count(p) == 1) || is_kept(r)
        }),
        true,
        targets,
    )?;
    let license = shared.is_empty();
    let mut pages = Vec::new();
    let mut after = shared.len();
    for i in 0..n {
        let own = if n == 1 {
            String::new()
        } else {
            print(
                &sheet,
                filter(&sheet.rules, &u, &|r, p| {
                    count(p) == 1 && p[i] && !is_kept(r)
                }),
                license,
                targets,
            )?
        };
        after += own.len();
        let all = print(
            &sheet,
            filter(&sheet.rules, &u, &|_, p| p[i]),
            false,
            targets,
        )?;
        let inline = (brotli_len(&all) <= opts.inline_budget).then_some(all);
        pages.push(PageCss { inline, own });
    }
    Ok(Output {
        shared,
        pages,
        renames: renames.clone(),
        before: css.len(),
        after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(xs: &[&str]) -> BTreeSet<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    const CSS: &str = r#"
/*! keep this license */
:root { --gap: 8px }
body { margin: 0 }
.btn { padding: 4px 8px; padding-left: 8px }
.btn.primary { color: white; background: blue }
.card, .unused-a { border: 1px solid #ccc }
.home-hero { font-size: 48px }
.about-team .member { display: grid }
@media (min-width: 600px) { .home-hero { font-size: 64px } .never { color: red } }
.show { opacity: 1 }
.bg-red-500 { background: #ef4444 }
#main { width: 100% }
@keyframes spin { to { transform: rotate(360deg) } }
"#;

    #[test]
    fn splits_by_page_and_removes_unused() {
        let classes = [
            set(&["btn", "primary", "card", "home-hero"]),
            set(&["btn", "card", "about-team", "member"]),
        ];
        let ids = [set(&["main"]), set(&[])];
        let opts = Options {
            safelist: vec!["show".into(), "bg-*".into()],
            ..Options::default()
        };
        let out = optimize(CSS, &classes, &ids, &BTreeMap::new(), &opts).unwrap();
        // Shared: what both pages use, everything without classes, the safelist.
        for s in [
            "/*! keep this license */",
            ":root{--gap:8px}",
            "body{margin:0}",
            ".btn{padding:4px 8px}",
            ".card{",
            ".show{",
            ".bg-red-500{",
            "@keyframes spin",
        ] {
            assert!(out.shared.contains(s), "{s} in shared: {}", out.shared);
        }
        assert!(
            !out.shared.contains("unused-a") && !out.shared.contains(".never"),
            "unused selectors removed: {}",
            out.shared
        );
        assert!(
            !out.shared.contains("home-hero") && !out.shared.contains("about-team"),
            "{}",
            out.shared
        );
        // Page files: their own rules, @media kept around them.
        assert!(
            out.pages[0].own.contains(".home-hero{font-size:48px}")
                && out.pages[0]
                    .own
                    .contains("@media (min-width:600px){.home-hero{font-size:64px}}"),
            "the media query as written (older browsers): {}",
            out.pages[0].own
        );
        assert!(out.pages[0].own.contains("#main{"), "{}", out.pages[0].own);
        assert!(
            out.pages[1]
                .own
                .contains(".about-team .member{display:grid}")
                && !out.pages[1].own.contains("home-hero"),
            "{}",
            out.pages[1].own
        );
        // Inline: every rule of the page, in the source order.
        let inline = out.pages[0].inline.as_ref().unwrap();
        assert!(
            inline.find("body{").unwrap() < inline.find(".btn{").unwrap()
                && inline.find(".btn{").unwrap() < inline.find(".home-hero").unwrap(),
            "{inline}"
        );
        assert!(!inline.contains("about-team"), "{inline}");
        assert!(out.after < out.before);
    }

    #[test]
    fn page_files_keep_the_cascade() {
        // `.text-brand` is used by page 0 only, `.dark-white` by both: in one file the
        // later rule wins; split, page 0's file must still end with the later rule.
        let css = ".text-brand{color:purple}.pad{padding:4px}.dark .dark-white{color:white}.dark .dark-pad{padding-left:8px}.other{margin:0}";
        let out = optimize(
            css,
            &[
                set(&[
                    "dark",
                    "text-brand",
                    "dark-white",
                    "pad",
                    "dark-pad",
                    "other",
                ]),
                set(&["dark", "dark-white", "dark-pad", "other"]),
            ],
            &[set(&[]), set(&[])],
            &BTreeMap::new(),
            &Options::default(),
        )
        .unwrap();
        let own = &out.pages[0].own;
        let shared = &out.shared;
        // .text-brand stays in the shared file, before the rule that overrides it.
        let a = shared.find(".text-brand{").expect(shared);
        let b = shared.find(".dark .dark-white{").expect(shared);
        assert!(a < b, "{shared}");
        assert!(!own.contains("text-brand"), "{own}");
        // .pad too (padding-left later), and nothing is copied twice.
        assert!(shared.contains(".pad{"), "{shared}");
        assert!(own.is_empty(), "{own}");
        // A page-only rule with nothing after it to lose to stays in the page file.
        let out = optimize(
            ".x{color:red}.only{color:blue}",
            &[set(&["x", "only"]), set(&["x"])],
            &[set(&[]), set(&[])],
            &BTreeMap::new(),
            &Options::default(),
        )
        .unwrap();
        assert!(
            out.pages[0].own.contains(".only{"),
            "{:?}",
            out.pages[0].own
        );
        assert!(!out.shared.contains(".only"), "{}", out.shared);
    }

    #[test]
    fn renames_classes_in_css() {
        let names = class_names(CSS).unwrap();
        assert!(names.contains("home-hero") && names.contains("member"));
        let counts: Vec<(String, usize)> =
            [("btn", 5), ("card", 3), ("home-hero", 1), ("primary", 2)]
                .iter()
                .map(|(c, n)| (c.to_string(), *n))
                .collect();
        let map = short_names(&counts, &set(&["a"]));
        assert_eq!(map["btn"], "b", "most used first; `a` is taken");
        assert_eq!(map["card"], "c");
        assert!(!map.contains_key("taken"));
        let classes = [set(&["b", "d", "c", "e"])];
        let out = optimize(
            CSS,
            &classes,
            &[set(&[])],
            &map,
            &Options {
                aggressive: true,
                ..Options::default()
            },
        )
        .unwrap();
        assert!(
            out.shared.contains(".b{padding:4px 8px}")
                && out.shared.contains(".b.d{")
                && out.shared.contains(".c{")
                && out.shared.contains(".e{font-size:48px}"),
            "{}",
            out.shared
        );
        assert!(!out.shared.contains("btn"), "{}", out.shared);
    }

    #[test]
    fn short_names_go_to_two_letters() {
        let counts: Vec<(String, usize)> = (0..60)
            .map(|i| (format!("class-number-{i:02}"), 100 - i))
            .collect();
        let map = short_names(&counts, &BTreeSet::new());
        assert_eq!(map["class-number-00"], "a");
        assert_eq!(map["class-number-51"], "Z");
        assert_eq!(map["class-number-52"].len(), 2);
        let unique: BTreeSet<&String> = map.values().collect();
        assert_eq!(unique.len(), 60);
    }

    #[test]
    fn presets() {
        assert!(preset("bootstrap").unwrap().contains(&"show"));
        assert!(matches(&["bs-tooltip-*".to_string()], "bs-tooltip-top"));
    }
}
