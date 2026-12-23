//! Replacements over a source text (what magic-string does): what is not
//! replaced comes out exactly as written. Replacements do not overlap; an
//! insertion is an empty range.

#[derive(Default)]
pub struct Edits {
    list: Vec<(usize, usize, String)>,
}

impl Edits {
    pub fn replace(&mut self, start: usize, end: usize, text: impl Into<String>) {
        self.list.push((start, end, text.into()));
    }
    pub fn insert(&mut self, at: usize, text: impl Into<String>) {
        self.list.push((at, at, text.into()));
    }
    /// `src[start..end]` with the replacements inside it applied.
    pub fn render(&self, src: &str, start: usize, end: usize) -> String {
        let mut list: Vec<&(usize, usize, String)> = self
            .list
            .iter()
            .filter(|(s, e, _)| *s >= start && *e <= end)
            .collect();
        list.sort_by_key(|(s, e, _)| (*s, *e));
        let mut out = String::new();
        let mut at = start;
        for (s, e, t) in list {
            if *s < at {
                continue; // overlaps an earlier replacement: the outer one wins
            }
            out.push_str(&src[at..*s]);
            out.push_str(t);
            at = *e;
        }
        out.push_str(&src[at..end]);
        out
    }
}
