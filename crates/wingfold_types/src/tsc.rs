//! Runs the project's own `tsc` over the shadows and moves its messages back
//! onto the `.wf` files.
//!
//! The shadows go to `<root>/.wf/types/<same path>.wf.ts`, so `import X from
//! "./X.wf"` finds them the way TypeScript looks for `./X.wf.ts`. `rootDirs`
//! merges that directory with the project, so other relative imports (`.ts`,
//! `.wf.ts` modules) resolve to the real files. Works with any tsc that takes
//! a tsconfig (TypeScript 5 or the native TypeScript 7).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{shadow, shadow_path, Shadow, ENV_DTS};

pub struct CheckOptions {
    /// Project root: where `.wf/types` is written and paths are relative to.
    pub root: PathBuf,
    /// The `tsc` to run. Default: `node_modules/.bin/tsc` in the root or a
    /// parent directory, then `tsc` on the PATH.
    pub tsc: Option<PathBuf>,
    /// Also write `<Name>.d.wf.ts` next to each component: its default export
    /// with the props type, for `.ts` files and editors (TypeScript finds these
    /// with `allowArbitraryExtensions`).
    pub emit_dts: bool,
}

/// A TypeScript error, placed in the file the user wrote.
#[derive(Debug, Clone)]
pub struct TsDiagnostic {
    /// The `.wf` or `.ts` file (as tsc or the caller named it), if any.
    pub file: Option<PathBuf>,
    /// Byte offset in a `.wf` file.
    pub wf_offset: Option<usize>,
    /// 1-based line and column, as tsc gave them, for other files.
    pub line_col: Option<(usize, usize)>,
    pub code: String,
    pub message: String,
}

fn find_tsc(root: &Path) -> PathBuf {
    let exe = if cfg!(windows) { "tsc.cmd" } else { "tsc" };
    for dir in root.ancestors() {
        let p = dir.join("node_modules/.bin").join(exe);
        if p.exists() {
            return p;
        }
    }
    PathBuf::from(exe)
}

fn rel_to(root: &Path, p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    abs.strip_prefix(root).map(Path::to_path_buf).unwrap_or(abs)
}

/// Type-checks `.wf` and `.wf.ts` files with tsc.
pub fn check(files: &[PathBuf], opts: &CheckOptions) -> Result<Vec<TsDiagnostic>, String> {
    let root = opts
        .root
        .canonicalize()
        .map_err(|e| format!("cannot open {}: {e}", opts.root.display()))?;
    let mirror = root.join(".wf/types");
    let _ = std::fs::remove_dir_all(&mirror);
    std::fs::create_dir_all(&mirror)
        .map_err(|e| format!("cannot create {}: {e}", mirror.display()))?;
    let env = mirror.join("wf-env.d.ts");
    std::fs::write(&env, ENV_DTS).map_err(|e| e.to_string())?;

    let mut roots = vec![env.clone()];
    // shadow path → (the .wf as given, its source, its shadow)
    let mut shadows: HashMap<PathBuf, (PathBuf, String, Shadow)> = HashMap::new();
    for f in files {
        let name = f.to_string_lossy();
        if name.ends_with(".wf") {
            let source =
                std::fs::read_to_string(f).map_err(|e| format!("cannot read {name}: {e}"))?;
            // Syntax errors are reported by the normal check.
            let Ok(doc) = wingfold_syntax::parse(&source) else {
                continue;
            };
            let sh = shadow(&source, &doc);
            let rel = rel_to(&root, &f.canonicalize().unwrap_or_else(|_| f.clone()));
            if rel.is_absolute() {
                return Err(format!(
                    "{name} is outside the project root ({})",
                    root.display()
                ));
            }
            let out = shadow_path(&mirror, &rel);
            if root.join(format!("{}.ts", rel.display())).exists() {
                return Err(format!(
                    "with both {name} and {name}.ts, the type of `import \"./…wf\"` is ambiguous"
                ));
            }
            std::fs::create_dir_all(out.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::write(&out, &sh.code).map_err(|e| e.to_string())?;
            roots.push(out.clone());
            shadows.insert(out, (f.clone(), source, sh));
        } else {
            roots.push(f.canonicalize().unwrap_or_else(|_| f.clone()));
        }
    }

    let mut config = String::from("{\n");
    if root.join("tsconfig.json").exists() {
        config.push_str(&format!(
            "  \"extends\": {},\n",
            json_str(&root.join("tsconfig.json"))
        ));
    }
    let emit = if opts.emit_dts {
        format!(
            "\"noEmit\": false,\n    \"declaration\": true,\n    \"emitDeclarationOnly\": true,\n    \"rootDir\": {},\n    \"outDir\": {}",
            json_str(&root),
            json_str(&mirror.join("dts"))
        )
    } else {
        "\"noEmit\": true".to_string()
    };
    config.push_str(&format!(
        "  \"compilerOptions\": {{\n    \"strict\": true,\n    {emit},\n    \"target\": \"ES2022\",\n    \"module\": \"ESNext\",\n    \"moduleResolution\": \"Bundler\",\n    \"allowImportingTsExtensions\": true,\n    \"lib\": [\"ES2023\", \"DOM\", \"DOM.Iterable\"],\n    \"skipLibCheck\": true,\n    \"types\": [],\n    \"rootDirs\": [{}, {}]\n  }},\n",
        json_str(&root),
        json_str(&mirror)
    ));
    let list: Vec<String> = roots.iter().map(|p| json_str(p)).collect();
    config.push_str(&format!(
        "  \"include\": [],\n  \"files\": [\n    {}\n  ]\n}}\n",
        list.join(",\n    ")
    ));
    let tsconfig = mirror.join("tsconfig.json");
    std::fs::write(&tsconfig, config).map_err(|e| e.to_string())?;

    // A path given by the caller is relative to where they ran the command, not to the root.
    let tsc = match &opts.tsc {
        Some(t) if t.components().count() > 1 => t.canonicalize().unwrap_or_else(|_| t.clone()),
        Some(t) => t.clone(),
        None => find_tsc(&root),
    };
    let out = Command::new(&tsc)
        .arg("-p")
        .arg(&tsconfig)
        .arg("--pretty")
        .arg("false")
        .current_dir(&root)
        .output()
        .map_err(|e| {
            format!(
                "cannot run tsc ({}): {e}. Install TypeScript or give its path with --tsc",
                tsc.display()
            )
        })?;
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);

    let mut diags: Vec<TsDiagnostic> = Vec::new();
    for line in text.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            // Continuation of the previous message (elaborations).
            if let Some(d) = diags.last_mut() {
                d.message.push('\n');
                d.message.push_str(line.trim_end());
            }
            continue;
        }
        let Some(d) = parse_line(line) else { continue };
        diags.push(place(d, &root, &shadows));
    }
    // The props type is checked twice (in the script and in the default export).
    let mut seen = std::collections::HashSet::new();
    diags.retain(|d| {
        seen.insert((
            d.file.clone(),
            d.wf_offset,
            d.line_col,
            d.code.clone(),
            d.message.clone(),
        ))
    });
    if !out.status.success() && diags.is_empty() {
        return Err(format!("tsc failed:\n{}", text.trim_end()));
    }
    if opts.emit_dts {
        // `.wf/types/a/B.wf.ts` was emitted as `dts/.wf/types/a/B.wf.d.ts` → `a/B.d.wf.ts`.
        for (shadow_file, (wf, _, _)) in &shadows {
            let rel = shadow_file.strip_prefix(&root).unwrap_or(shadow_file);
            let emitted = mirror.join("dts").join(rel.with_extension("d.ts"));
            let stem = wf
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".wf"))
                .unwrap_or("out");
            let dest = wf.with_file_name(format!("{stem}.d.wf.ts"));
            let body = std::fs::read_to_string(&emitted).map_err(|e| {
                format!(
                    "no type declarations were written for {}: {e}",
                    wf.display()
                )
            })?;
            let head = "// Generated by wingfold check --types --emit-dts (do not edit)\n/// <reference types=\"@wingfold/runtime/env\" />\n";
            std::fs::write(&dest, format!("{head}{body}"))
                .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        }
    }
    Ok(diags)
}

/// Where (path, line, column), code, message.
type Line = (Option<(String, usize, usize)>, String, String);

/// `path(12,5): error TS2322: message` or `error TS5023: message`.
fn parse_line(line: &str) -> Option<Line> {
    let (head, rest) = line
        .split_once(": error TS")
        .or_else(|| line.strip_prefix("error TS").map(|r| ("", r)))?;
    let (code, message) = rest.split_once(": ")?;
    let loc = if head.is_empty() {
        None
    } else {
        let open = head.rfind('(')?;
        let (l, c) = head[open + 1..head.len() - 1].split_once(',')?;
        Some((head[..open].to_string(), l.parse().ok()?, c.parse().ok()?))
    };
    Some((loc, format!("TS{code}"), message.to_string()))
}

fn place(
    (loc, code, message): (Option<(String, usize, usize)>, String, String),
    root: &Path,
    shadows: &HashMap<PathBuf, (PathBuf, String, Shadow)>,
) -> TsDiagnostic {
    let Some((path, line, col)) = loc else {
        return TsDiagnostic {
            file: None,
            wf_offset: None,
            line_col: None,
            code,
            message,
        };
    };
    let abs = root.join(&path);
    let abs = abs.canonicalize().unwrap_or(abs);
    match shadows.get(&abs) {
        Some((wf, _, sh)) => {
            let at = sh.source_offset(sh.gen_offset(line, col));
            TsDiagnostic {
                file: Some(wf.clone()),
                wf_offset: Some(at),
                line_col: None,
                code,
                message: message.replace(".wf.ts", ".wf"),
            }
        }
        None => TsDiagnostic {
            file: Some(PathBuf::from(path)),
            wf_offset: None,
            line_col: Some((line, col)),
            code,
            message,
        },
    }
}

fn json_str(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsc_lines() {
        let (loc, code, msg) = parse_line(
            "src/App.wf.ts(3,14): error TS2322: Type 'string' is not assignable to type 'number'.",
        )
        .unwrap();
        assert_eq!(loc, Some(("src/App.wf.ts".into(), 3, 14)));
        assert_eq!(code, "TS2322");
        assert!(msg.starts_with("Type 'string'"));
        let (loc, code, _) = parse_line("error TS5023: Unknown compiler option 'x'.").unwrap();
        assert_eq!((loc, code.as_str()), (None, "TS5023"));
        assert!(parse_line("Found 2 errors.").is_none());
    }
}
