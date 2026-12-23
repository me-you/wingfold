//! Image optimization in `wingfold kit build`. An `<img src="/photo.jpg">` in a
//! `.wf` file whose `src` is a JPEG / PNG / WebP in `app/static` gets, at
//! build time:
//!
//! - WebP copies at several widths (`/_wf/img/photo-640.<hash>.webp`, …) in
//!   `srcset`, with `sizes` (the `width` attribute's, else `100vw`)
//! - `width` / `height` from the image (no layout shift while it loads)
//! - `loading="lazy" decoding="async"` (unless `loading` or `fetchpriority` is set)
//! - an AVIF copy of each, which Node / Bun / Deno send instead of the WebP when
//!   the browser takes AVIF (`Accept`)
//!
//! The element stays an `<img>` (no `<picture>`): CSS and the DOM do not change.
//! Encoded files are kept in `.wf-cache/img` next to `app/`. Settings in
//! `app/wf.json`: `{ "images": { "widths": [640, 960, 1280, 1920], "quality": 78, "avif": true } }`
//! (`"images": false` turns it off).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wingfold_syntax::ast::{Attr, Fragment, Node};

pub struct Config {
    pub enabled: bool,
    pub widths: Vec<u32>,
    /// WebP quality (0–100).
    pub quality: f32,
    pub avif: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            widths: vec![640, 960, 1280, 1920],
            quality: 78.0,
            avif: true,
        }
    }
}

pub fn config(app: &Path) -> Result<Config, String> {
    let mut c = Config::default();
    let path = app.join("wf.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(c);
    };
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    match &v["images"] {
        serde_json::Value::Null => {}
        serde_json::Value::Bool(b) => c.enabled = *b,
        serde_json::Value::Object(o) => {
            if let Some(w) = o.get("widths").and_then(|w| w.as_array()) {
                c.widths = w
                    .iter()
                    .filter_map(|x| x.as_u64())
                    .map(|x| x as u32)
                    .filter(|x| *x > 0)
                    .collect();
                c.widths.sort_unstable();
                if c.widths.is_empty() {
                    return Err(format!(
                        "{}: images.widths needs at least one width (px)",
                        path.display()
                    ));
                }
            }
            if let Some(q) = o.get("quality").and_then(|q| q.as_f64()) {
                c.quality = q.clamp(1.0, 100.0) as f32;
            }
            if let Some(a) = o.get("avif").and_then(|a| a.as_bool()) {
                c.avif = a;
            }
        }
        _ => return Err(format!("{}: images is an object or false", path.display())),
    }
    Ok(c)
}

/// One width of one image: where it is served and where its bytes are.
pub struct Output {
    /// Under `/_wf/` (`img/photo-640.<hash>.webp`).
    pub rel: String,
    pub file: PathBuf,
}

#[derive(Default)]
pub struct Images {
    /// `.wf` file → its source with the `<img>` attributes added.
    pub sources: BTreeMap<PathBuf, String>,
    pub outputs: Vec<Output>,
    /// Images optimized, bytes of the originals, bytes of the largest WebP of each.
    pub count: usize,
    pub before: u64,
    pub after: u64,
}

impl Images {
    pub fn source(&self, rel: &Path, source: String) -> String {
        self.sources.get(rel).cloned().unwrap_or(source)
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// An `<img>` with a static `src` in app/static: (span of `src="…"`, the path, attribute names present, `width` value).
struct Found {
    src_span: (usize, usize),
    path: String,
    has: Vec<String>,
    width: Option<u32>,
}

fn find(f: &Fragment, out: &mut Vec<Found>) {
    for n in &f.nodes {
        match n {
            Node::Element(e) => {
                if e.name == "img" {
                    let mut src = None;
                    let mut has = Vec::new();
                    let mut width = None;
                    for a in &e.attrs {
                        match a {
                            Attr::Static { name, value, span } => {
                                has.push(name.to_ascii_lowercase());
                                if name == "src" {
                                    if let Some(v) = value {
                                        src = Some((
                                            (span.start as usize, span.end as usize),
                                            v.clone(),
                                        ));
                                    }
                                }
                                if name == "width" {
                                    width = value.as_deref().and_then(|v| v.trim().parse().ok());
                                }
                            }
                            Attr::Dynamic { name, .. } | Attr::Interpolated { name, .. } => {
                                has.push(name.to_ascii_lowercase())
                            }
                            _ => has.push("{spread}".into()),
                        }
                    }
                    if let Some((span, path)) = src {
                        out.push(Found {
                            src_span: span,
                            path,
                            has,
                            width,
                        });
                    }
                }
                find(&e.children, out);
            }
            Node::If(b) => {
                for br in &b.branches {
                    find(&br.body, out);
                }
                if let Some(a) = &b.alternate {
                    find(a, out);
                }
            }
            Node::Each(b) => {
                find(&b.body, out);
                if let Some(x) = &b.fallback {
                    find(x, out);
                }
            }
            Node::Await(b) => {
                for x in [
                    b.pending.as_ref(),
                    b.then.as_ref().map(|t| &t.body),
                    b.catch.as_ref().map(|c| &c.body),
                ]
                .into_iter()
                .flatten()
                {
                    find(x, out);
                }
            }
            Node::Snippet(b) => find(&b.body, out),
            _ => {}
        }
    }
}

/// What one source image becomes: its variants and the attributes for its `<img>`.
struct Done {
    width: u32,
    height: u32,
    /// (width, url) of each WebP, smallest first.
    variants: Vec<(u32, String)>,
}

fn encode(
    cfg: &Config,
    bytes: &[u8],
    (w, h): (u32, u32),
    name: &str,
    cache: &Path,
    widths: &[u32],
    out: &mut Vec<Output>,
) -> Result<Done, String> {
    std::fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    // Each width: (width, cache key); encoded in parallel when not in the cache.
    let jobs: Vec<(u32, String)> = widths
        .iter()
        .map(|&tw| {
            (
                tw,
                format!(
                    "{:016x}",
                    fnv(&[
                        bytes,
                        format!("{tw}:{}:{}", cfg.quality, cfg.avif).as_bytes()
                    ]
                    .concat())
                ),
            )
        })
        .collect();
    let cached = jobs.iter().all(|(_, k)| {
        cache.join(format!("{k}.webp")).exists()
            && (!cfg.avif || cache.join(format!("{k}.avif")).exists())
    });
    // Decoded only when something is to be encoded.
    let img = if cached {
        image::DynamicImage::new_rgb8(1, 1)
    } else {
        image::load_from_memory(bytes).map_err(|e| format!("cannot read the image: {e}"))?
    };
    let results: Vec<Result<(), String>> = std::thread::scope(|sc| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|(tw, key)| {
                let img = &img;
                sc.spawn(move || -> Result<(), String> {
                    let webp_file = cache.join(format!("{key}.webp"));
                    let avif_file = cache.join(format!("{key}.avif"));
                    let need_webp = !webp_file.exists();
                    let need_avif = cfg.avif && !avif_file.exists();
                    if !need_webp && !need_avif {
                        return Ok(());
                    }
                    let th = ((h as u64 * *tw as u64 + w as u64 / 2) / w as u64).max(1) as u32;
                    let small = if *tw == w {
                        img.clone()
                    } else {
                        img.resize_exact(*tw, th, image::imageops::FilterType::Lanczos3)
                    };
                    let rgba = small.to_rgba8();
                    // Written under a temporary name, then renamed: an interrupted build leaves no half file.
                    let put = |to: &Path, data: &[u8]| -> Result<(), String> {
                        let tmp = to.with_extension(format!("tmp{}", std::process::id()));
                        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
                        std::fs::rename(&tmp, to).map_err(|e| e.to_string())
                    };
                    if need_webp {
                        let data = webp::Encoder::from_rgba(&rgba, rgba.width(), rgba.height())
                            .encode(cfg.quality);
                        put(&webp_file, &data)?;
                    }
                    if need_avif {
                        let px: Vec<ravif::RGBA8> = rgba
                            .pixels()
                            .map(|p| ravif::RGBA8::new(p[0], p[1], p[2], p[3]))
                            .collect();
                        let q = (cfg.quality - 18.0).clamp(1.0, 100.0);
                        let a = ravif::Encoder::new()
                            .with_quality(q)
                            .with_speed(6)
                            .encode_rgba(ravif::Img::new(
                                &px[..],
                                rgba.width() as usize,
                                rgba.height() as usize,
                            ))
                            .map_err(|e| format!("cannot encode AVIF: {e}"))?;
                        put(&avif_file, &a.avif_file)?;
                    }
                    Ok(())
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("the image conversion stopped".into()))
            })
            .collect()
    });
    for r in results {
        r?;
    }
    let mut variants = Vec::new();
    for (tw, key) in &jobs {
        let stem = format!("{name}-{tw}.{}", &key[..10]);
        out.push(Output {
            rel: format!("img/{stem}.webp"),
            file: cache.join(format!("{key}.webp")),
        });
        if cfg.avif {
            out.push(Output {
                rel: format!("img/{stem}.avif"),
                file: cache.join(format!("{key}.avif")),
            });
        }
        variants.push((*tw, format!("/_wf/img/{stem}.webp")));
    }
    Ok(Done {
        width: w,
        height: h,
        variants,
    })
}

/// The widths to make: the configured ones below the image's own width, and
/// its own width (at most the largest configured). With a `width` attribute
/// (display width W): W and 2W (for 2x screens).
fn widths_for(cfg: &Config, own: u32, display: Option<u32>) -> Vec<u32> {
    let max = *cfg.widths.last().unwrap();
    let mut ws: Vec<u32> = match display {
        Some(d) => vec![d, d * 2],
        None => cfg.widths.clone(),
    };
    let cap = match display {
        Some(d) => (d * 2).min(own),
        None => own.min(max),
    };
    ws.retain(|w| *w < cap);
    ws.push(cap);
    ws.sort_unstable();
    ws.dedup();
    ws
}

fn attr_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;")
}

/// Finds the `<img>`s to optimize in every `.wf` file, encodes their images
/// (or takes them from the cache) and rewrites their attributes.
pub fn prepare(app: &Path, files: &[PathBuf], cfg: &Config, dev: bool) -> Result<Images, String> {
    let mut out = Images::default();
    if !cfg.enabled || dev {
        return Ok(out);
    }
    let static_dir = app.join("static");
    let cache = app.parent().unwrap_or(app).join(".wf-cache/img");
    let mut done: BTreeMap<(String, Option<u32>), Done> = BTreeMap::new();
    for rel in files
        .iter()
        .filter(|r| r.extension().is_some_and(|e| e == "wf"))
    {
        let src = std::fs::read_to_string(app.join(rel))
            .map_err(|e| format!("{}: {e}", rel.display()))?;
        if !src.contains("<img") {
            continue;
        }
        let Ok(doc) = wingfold_syntax::parse(&src) else {
            continue;
        };
        let mut found = Vec::new();
        find(&doc.fragment, &mut found);
        let mut edits: Vec<((usize, usize), String)> = Vec::new();
        for f in found {
            if !f.path.starts_with('/')
                || f.path.starts_with("//")
                || f.has.iter().any(|a| a == "srcset" || a == "{spread}")
            {
                continue;
            }
            let clean = f.path.split(['?', '#']).next().unwrap_or("");
            let ext = Path::new(clean)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            if !matches!(ext.as_deref(), Some("jpg" | "jpeg" | "png" | "webp")) {
                continue;
            }
            let file = static_dir.join(clean.trim_start_matches('/'));
            if file
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(&file) else {
                continue;
            };
            let key = (clean.to_string(), f.width);
            if !done.contains_key(&key) {
                let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
                    .with_guessed_format()
                    .ok()
                    .and_then(|r| r.into_dimensions().ok())
                    .ok_or_else(|| format!("{}: cannot read the image size", file.display()))?;
                let name: String = Path::new(clean)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("img")
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                let ws = widths_for(cfg, w, f.width);
                let d = encode(cfg, &bytes, (w, h), &name, &cache, &ws, &mut out.outputs)
                    .map_err(|e| format!("{}: {e}", file.display()))?;
                out.count += 1;
                out.before += bytes.len() as u64;
                if let Some(last) = out.outputs.iter().rev().find(|o| o.rel.ends_with(".webp")) {
                    out.after += std::fs::metadata(&last.file).map(|m| m.len()).unwrap_or(0);
                }
                done.insert(key.clone(), d);
            }
            let d = &done[&key];
            let fallback = &d
                .variants
                .iter()
                .find(|(w, _)| Some(*w) >= f.width.or(Some(960)))
                .unwrap_or(d.variants.last().unwrap())
                .1;
            let srcset = d
                .variants
                .iter()
                .map(|(w, u)| format!("{u} {w}w"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut text = format!(
                "src=\"{}\" srcset=\"{}\"",
                attr_escape(fallback),
                attr_escape(&srcset)
            );
            let has = |n: &str| f.has.iter().any(|a| a == n);
            if !has("sizes") {
                let sizes = f.width.map_or("100vw".to_string(), |w| format!("{w}px"));
                text.push_str(&format!(" sizes=\"{sizes}\""));
            }
            match (has("width"), has("height"), f.width) {
                (false, false, _) => {
                    text.push_str(&format!(" width=\"{}\" height=\"{}\"", d.width, d.height))
                }
                (true, false, Some(w)) => text.push_str(&format!(
                    " height=\"{}\"",
                    (d.height as u64 * w as u64 + d.width as u64 / 2) / d.width as u64
                )),
                _ => {}
            }
            if !has("loading") && !has("fetchpriority") {
                text.push_str(" loading=\"lazy\"");
            }
            if !has("decoding") {
                text.push_str(" decoding=\"async\"");
            }
            edits.push((f.src_span, text));
        }
        if edits.is_empty() {
            continue;
        }
        edits.sort_by_key(|e| e.0 .0);
        let mut new = String::with_capacity(src.len() + 256);
        let mut at = 0;
        for ((s, e), t) in edits {
            new.push_str(&src[at..s]);
            new.push_str(&t);
            at = e;
        }
        new.push_str(&src[at..]);
        out.sources.insert(rel.clone(), new);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths() {
        let c = Config::default();
        assert_eq!(widths_for(&c, 3000, None), [640, 960, 1280, 1920]);
        assert_eq!(widths_for(&c, 1000, None), [640, 960, 1000]);
        assert_eq!(widths_for(&c, 500, None), [500]);
        assert_eq!(widths_for(&c, 3000, Some(300)), [300, 600]);
        assert_eq!(widths_for(&c, 450, Some(300)), [300, 450]);
    }
}
