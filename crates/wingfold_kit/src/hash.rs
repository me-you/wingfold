//! Content-hashed file names for the client build: `+page.js` →
//! `+page.3f9c0a1b2d.js`, so the files can be cached for a year
//! (`immutable`) and a new build is fetched under new names.
//!
//! A module's hash covers its text after its own references were renamed, so
//! a change anywhere below it renames it too. References are string literals
//! (in `"…"`, `'…'` or a plain template) that name another client file: `"/_wf/…"`, or `"./…"` / `"../…"` relative
//! to the file (imports, `new URL("./x.wasm", import.meta.url)`, the module
//! lists of routes.js), or a list of them the minifier wrote as one string and
//! `.split(",")`. Modules that import each other in a cycle are named by
//! their own text alone.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// FNV-1a, 64 bits: for telling builds apart, not for security.
fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn hashed(url: &str, bytes: &[u8]) -> String {
    let (dir, file) = url.rsplit_once('/').unwrap_or(("", url));
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    format!("{dir}/{stem}.{:010x}.{ext}", fnv(bytes) & 0xff_ffff_ffff)
}

/// `/_wf/a/b.js` + `../c/d.js` → `/_wf/c/d.js`
fn resolve(from: &str, spec: &str) -> Option<String> {
    if spec.starts_with("/_wf/") {
        return Some(spec.to_string());
    }
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for seg in spec.split('/') {
        match seg {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// The separator of a `.split(",")` that `rest` starts with.
fn split_by(rest: &str) -> Option<&str> {
    let arg = rest.strip_prefix(".split(")?;
    let q = arg
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let (by, after) = arg[1..].split_once(q)?;
    (!by.is_empty() && after.starts_with(')')).then_some(by)
}

/// String literals in `text` (or their parts, if they are split at once) that name client files: (start, end, target url), the quotes excluded.
fn references(
    url: &str,
    text: &str,
    files: &BTreeMap<String, PathBuf>,
) -> Vec<(usize, usize, String)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // `"…"`, `'…'`, and `` `…` `` without `${`: minified code writes some strings as templates.
        let q = b[i];
        if matches!(q, b'"' | b'\'' | b'`') {
            // Templates can span lines (a minifier turns a string with "\n" into one); quotes can't.
            let end = if q == b'`' {
                text[i + 1..].find('`')
            } else {
                text[i + 1..].find([q as char, '\n'])
            };
            if let Some(len) = end {
                let lit = &text[i + 1..i + 1 + len];
                if q == b'`' && lit.contains("${") {
                    // A template with substitutions names no file; skip it whole, so its closing
                    // backtick isn't taken for the start of another literal.
                    i += len + 2;
                    continue;
                }
                if let Some(t) = resolve(url, lit).filter(|t| files.contains_key(t)) {
                    out.push((i + 1, i + 1 + len, t));
                } else if let Some(by) = split_by(&text[i + 2 + len..]) {
                    let mut at = i + 1;
                    for part in lit.split(by) {
                        if let Some(t) = resolve(url, part).filter(|t| files.contains_key(t)) {
                            out.push((at, at + part.len(), t));
                        }
                        at += part.len() + by.len();
                    }
                }
                i += len + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Renames every .js, .wasm and .css file under `dir` (served at `/_wf/`) to its
/// content-hashed name and rewrites the references between them.
/// Returns the old URL → new URL of each file.
pub fn hash_client(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    collect(dir, dir, &mut files)?;
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut busy = HashSet::new();
    let urls: Vec<String> = files.keys().cloned().collect();
    for url in &urls {
        visit(url, &files, &mut names, &mut out, &mut busy)?;
    }
    for (url, path) in &files {
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let new = dir.join(names[url].trim_start_matches("/_wf/"));
        std::fs::write(&new, &out[url]).map_err(|e| format!("{}: {e}", new.display()))?;
    }
    Ok(names)
}

fn collect(root: &Path, dir: &Path, files: &mut BTreeMap<String, PathBuf>) -> Result<(), String> {
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.is_dir() {
            collect(root, &p, files)?;
        } else if matches!(
            p.extension().and_then(|x| x.to_str()),
            Some("js" | "wasm" | "css")
        ) {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            files.insert(format!("/_wf/{rel}"), p);
        }
    }
    Ok(())
}

fn visit(
    url: &str,
    files: &BTreeMap<String, PathBuf>,
    names: &mut BTreeMap<String, String>,
    out: &mut BTreeMap<String, Vec<u8>>,
    busy: &mut HashSet<String>,
) -> Result<(), String> {
    if out.contains_key(url) {
        return Ok(());
    }
    let bytes = std::fs::read(&files[url]).map_err(|e| format!("{}: {e}", files[url].display()))?;
    if !url.ends_with(".js") {
        names.insert(url.to_string(), hashed(url, &bytes));
        out.insert(url.to_string(), bytes);
        return Ok(());
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("{url}: {e}"))?;
    busy.insert(url.to_string());
    let refs = references(url, &text, files);
    for (_, _, t) in &refs {
        if busy.contains(t) {
            // A cycle: that module is named by its own text.
            if !names.contains_key(t) {
                let raw = std::fs::read(&files[t]).map_err(|e| e.to_string())?;
                names.insert(t.clone(), hashed(t, &raw));
            }
        } else {
            visit(t, files, names, out, busy)?;
        }
    }
    // Each reference keeps its form (absolute or relative); only the file name changes.
    let mut new = String::with_capacity(text.len());
    let mut at = 0;
    for (s, e, t) in &refs {
        new.push_str(&text[at..*s]);
        let lit = &text[*s..*e];
        let file = names[t].rsplit('/').next().unwrap();
        new.push_str(&format!(
            "{}{file}",
            &lit[..lit.rfind('/').map_or(0, |i| i + 1)]
        ));
        at = *e;
    }
    new.push_str(&text[at..]);
    busy.remove(url);
    names
        .entry(url.to_string())
        .or_insert_with(|| hashed(url, new.as_bytes()));
    out.insert(url.to_string(), new.into_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_spanning_lines_do_not_hide_later_references() {
        let dir = std::env::temp_dir().join(format!("wf-hash-tpl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("runtime")).unwrap();
        std::fs::write(dir.join("runtime/worker.js"), "1").unwrap();
        std::fs::write(
            dir.join("runtime/index.js"),
            "const b = `\nline`; const w = new URL(`./worker.js`, import.meta.url);",
        )
        .unwrap();
        let names = hash_client(&dir).unwrap();
        let w = names["/_wf/runtime/worker.js"]
            .rsplit('/')
            .next()
            .unwrap()
            .to_string();
        let index = std::fs::read_to_string(
            dir.join(names["/_wf/runtime/index.js"].trim_start_matches("/_wf/")),
        )
        .unwrap();
        assert!(index.contains(&format!("new URL(`./{w}`")), "{index}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A minifier writes long lists of strings as one string and `.split(…)`.
    #[test]
    fn lists_written_as_one_string_and_split() {
        let dir = std::env::temp_dir().join(format!("wf-hash-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        for f in ["a.js", "b.js", "lib/c,d.js", "e.wasm", "f.css"] {
            std::fs::write(dir.join(f), f).unwrap();
        }
        std::fs::write(
            dir.join("routes.js"),
            "f(`/_wf/a.js,/_wf/b.js`.split(`,`));\
             f(\"/_wf/lib/c,d.js(./e.wasm(/_wf/f.css\".split('('));\
             f('/_wf/a.js no/file.js ./b.js'.split(' '));\
             f(`/_wf/a.js,/_wf/b.js`, `one,two`.split(`,`), `/_wf/a.js,`.split(x), `ab`.split(``));\
             f(`/_wf/b.js`);",
        )
        .unwrap();
        let m = hash_client(&dir).unwrap();
        let routes =
            std::fs::read_to_string(dir.join(m["/_wf/routes.js"].trim_start_matches("/_wf/")))
                .unwrap();
        let new = |f: &str| m[&format!("/_wf/{f}")].clone();
        let rel = |f: &str| new(f).replace("/_wf/", "./");
        assert_eq!(
            routes,
            format!(
                "f(`{a},{b}`.split(`,`));\
                 f(\"{cd}({e}({f}\".split('('));\
                 f('{a} no/file.js {rb}'.split(' '));\
                 f(`/_wf/a.js,/_wf/b.js`, `one,two`.split(`,`), `/_wf/a.js,`.split(x), `ab`.split(``));\
                 f(`{b}`);",
                a = new("a.js"),
                b = new("b.js"),
                cd = new("lib/c,d.js"),
                e = rel("e.wasm"),
                f = new("f.css"),
                rb = rel("b.js"),
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renames_and_rewrites() {
        let dir = std::env::temp_dir().join(format!("wf-hash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app/lib")).unwrap();
        std::fs::create_dir_all(dir.join("runtime")).unwrap();
        std::fs::write(dir.join("runtime/index.js"), "export const x = 1;").unwrap();
        std::fs::write(dir.join("app/lib/C.js"), "import * as $ from '/_wf/runtime/index.js'; const w = new URL(`./C.wasm`, import.meta.url), t = `${a}./C.wasm`;").unwrap();
        std::fs::write(dir.join("app/lib/C.wasm"), [0u8, 97, 115, 109]).unwrap();
        std::fs::write(
            dir.join("app/page.js"),
            "import C from \"./lib/C.js\"; const s = \"not a file\";",
        )
        .unwrap();
        std::fs::write(
            dir.join("routes.js"),
            "export const routes = [{ page: \"/_wf/app/page.js\" }];",
        )
        .unwrap();
        let m = hash_client(&dir).unwrap();
        assert_eq!(m.len(), 5);
        let page =
            std::fs::read_to_string(dir.join(m["/_wf/app/page.js"].trim_start_matches("/_wf/")))
                .unwrap();
        let c = m["/_wf/app/lib/C.js"]
            .rsplit('/')
            .next()
            .unwrap()
            .to_string();
        assert_eq!(
            page,
            format!("import C from \"./lib/{c}\"; const s = \"not a file\";")
        );
        let cjs =
            std::fs::read_to_string(dir.join(m["/_wf/app/lib/C.js"].trim_start_matches("/_wf/")))
                .unwrap();
        let w = m["/_wf/app/lib/C.wasm"]
            .rsplit('/')
            .next()
            .unwrap()
            .to_string();
        assert!(
            cjs.contains(&format!("new URL(`./{w}`"))
                && cjs.contains("'/_wf/runtime/index.")
                && cjs.contains("`${a}./C.wasm`"),
            "{cjs}"
        );
        let routes =
            std::fs::read_to_string(dir.join(m["/_wf/routes.js"].trim_start_matches("/_wf/")))
                .unwrap();
        assert!(routes.contains(&m["/_wf/app/page.js"]), "{routes}");
        assert!(!dir.join("app/page.js").exists());
        // A change below renames everything above it.
        let before = m["/_wf/routes.js"].clone();
        for (old, new) in &m {
            let _ = std::fs::rename(
                dir.join(new.trim_start_matches("/_wf/")),
                dir.join(old.trim_start_matches("/_wf/")),
            );
        }
        for old in m.keys() {
            let p = dir.join(old.trim_start_matches("/_wf/"));
            let t = std::fs::read(&p).unwrap();
            let s = String::from_utf8_lossy(&t).to_string();
            // undo the rewrites so the original references resolve again
            let s = m.iter().fold(s, |s, (o, n)| {
                s.replace(n.rsplit('/').next().unwrap(), o.rsplit('/').next().unwrap())
            });
            std::fs::write(
                &p,
                if old.ends_with(".js") {
                    s.into_bytes()
                } else {
                    t
                },
            )
            .unwrap();
        }
        std::fs::write(dir.join("runtime/index.js"), "export const x = 2;").unwrap();
        let m2 = hash_client(&dir).unwrap();
        assert_ne!(
            m2["/_wf/routes.js"], before,
            "routes.js → page.js → C.js → runtime: all renamed"
        );
        assert_eq!(
            m2["/_wf/app/lib/C.wasm"], m["/_wf/app/lib/C.wasm"],
            "unchanged bytes keep their name"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
