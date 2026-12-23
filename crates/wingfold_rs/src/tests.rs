use super::*;

struct NoWorld;
impl World for NoWorld {
    fn struct_def(&self, _: &str) -> Option<&StructDef> {
        None
    }
    fn import_type(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn import_component(&self, _: &str) -> Option<(String, Signature)> {
        None
    }
}

fn rs(src: &str) -> String {
    let o = compile(src, &NoWorld);
    assert!(o.diagnostics.is_empty(), "{:#?}", o.diagnostics);
    o.code
}

#[test]
fn counter() {
    let code = rs("<script lang=\"ts\">\n  let { start = 0 }: { start?: number } = $props()\n  let count = $state(start)\n  let double = $derived(count * 2)\n</script>\n<button onclick={() => count++}>Clicked: {count}</button><p>{double}</p>");
    assert!(code.contains("pub start: Option<f64>"), "{code}");
    assert!(code.contains("r.text(&count_)"), "{code}");
}

#[test]
fn reports_what_it_cannot_translate() {
    let o = compile("<script lang=\"ts\">\n  import { format } from \"date-fns\"\n  let { d }: { d: string } = $props()\n</script>\n<p>{format(d)}</p>", &NoWorld);
    assert_eq!(o.diagnostics.len(), 1, "{:#?}", o.diagnostics);
    assert_eq!(o.diagnostics[0].code, "WF601");
    assert!(
        o.diagnostics[0].message.contains("format"),
        "{:#?}",
        o.diagnostics
    );
}

#[test]
fn event_handlers_are_left_to_the_browser() {
    let code = rs("<script lang=\"ts\">\n  import { track } from \"analytics\"\n  let n = $state(0)\n  function bump() { track(n); n++ }\n</script>\n<button onclick={bump}>{n}</button>");
    assert!(!code.contains("track"), "{code}");
}
