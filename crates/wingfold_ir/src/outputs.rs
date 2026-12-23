//! Where a build writes: two sources of one output (`Card.wf` and `Card.ts` are both
//! `Card.js`) would silently leave only the last. Names that differ in case alone count as
//! one: they are the same file on macOS and Windows.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Outputs {
    /// Output in lower case → the output and its source.
    taken: HashMap<String, (PathBuf, PathBuf)>,
}

impl Outputs {
    /// Notes that `source` is written to `dest`; an error where another source is already.
    pub fn claim(&mut self, dest: &Path, source: &Path) -> Result<(), String> {
        let key = dest.to_string_lossy().replace('\\', "/").to_lowercase();
        let Some((other_dest, other)) = self.taken.get(&key) else {
            self.taken
                .insert(key, (dest.to_path_buf(), source.to_path_buf()));
            return Ok(());
        };
        // (The same file given twice: `wingfold build app app/Card.wf`.)
        if other == source {
            return Ok(());
        }
        let both = if other_dest == dest {
            format!("both are written to {}", dest.display())
        } else {
            format!(
                "{} and {} are one file on macOS and Windows",
                other_dest.display(),
                dest.display()
            )
        };
        Err(format!(
            "{} and {}: {both}. Rename one of them",
            other.display(),
            source.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_source_for_each_output() {
        let mut o = Outputs::default();
        let mut claim = |d: &str, s: &str| o.claim(Path::new(d), Path::new(s));
        assert!(claim("out/Card.js", "app/Card.wf").is_ok());
        assert!(claim("out/Card.js", "app/Card.wf").is_ok(), "given twice");
        assert!(claim("out/lib/Card.js", "app/lib/Card.wf").is_ok());
        assert_eq!(
            claim("out/Card.js", "app/Card.wf.ts").unwrap_err(),
            "app/Card.wf and app/Card.wf.ts: both are written to out/Card.js. Rename one of them"
        );
        let case = claim("out/card.js", "app/card.ts").unwrap_err();
        assert!(
            case.contains("out/Card.js and out/card.js are one file on macOS and Windows"),
            "{case}"
        );
    }
}
