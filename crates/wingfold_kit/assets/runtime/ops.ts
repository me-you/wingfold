/**
 * Commands the WASM core writes, in the ByteMod command format
 * (github.com/me-you/bytemod). The compiler takes these values from the
 * `bytemod-proto` crate (`crates/wingfold_wasm/src/lib.rs`, `mod op`); the
 * runtime keeps this small copy instead of importing `@bytemod/applier`, and
 * `e2e/bytemod.test.mjs` checks it against that package.
 *
 * Linear memory starts with two lanes:
 *   [0, 64 KiB)        u32 command lane: header {magic, version, —}, then
 *                      commands (a head word and its arguments); `cmd_len()`
 *                      gives the number of command words
 *   [64 KiB, 96 KiB)   f64 number lane: numbers the commands refer to
 * The JS side reads them once per transaction and applies them.
 *
 * Core commands have the opcode alone in the head word. Wingfold's own (host)
 * commands, 0xC0–0xEF, also carry their argument count in bits 8–31, so every
 * head word below is a constant the applier can switch on.
 */
export const Op = {
  /** `node, text`: text from string-table entry `text`. */
  SetText: 0x20,
  /** `node, value`: text from number-lane entry `value`. */
  SetTextNum: 0x21,
  /** `node, name, value`: attribute from string-table entries. */
  SetAttr: 0x22,
  /** `node, value`: text "true" / "false". */
  SetTextBool: 0x2b,
  /** `node, name, value`: attribute from number-lane entry `value`. */
  SetAttrNum: 0x2c,
  /** `node, name, value`: add (≠ 0, empty value) or remove the attribute. */
  SetAttrBool: 0x2d,
  /** `slot`: changed, so refresh its JS proxy and wake JS readers. */
  Notify: 0xc0 | (1 << 8),
  /** `slot, row`: record number-lane entry `row` of the array was written in place. */
  RowChanged: 0xc1 | (2 << 8),
  /** `slot`: the array gained, lost or reordered records, or was replaced. */
  ArrayReshaped: 0xc2 | (1 << 8),
  /** `node, ref`: puts `node` (a fragment: its contents) in front of `ref`, in `ref`'s parent at that moment. */
  Place: 0xc3 | (2 << 8),
  /** `node, type, handler`: on `type` events (string-table entry) at `node`, runs compiled handler `handler`. */
  Event: 0xc4 | (3 << 8),
  /** `node, type, handler, key`: as Event, the handler called with number-lane entry `key` (a list row's key). */
  EventKey: 0xc6 | (4 << 8),
  /** `node, ids, roots`: a list row goes: takes out nodes `node + 1` … (`roots` of them) and releases IDs `node` … `node + ids - 1`. */
  Drop: 0xc5 | (3 << 8),
} as const;

export type Op = (typeof Op)[keyof typeof Op];

/** Command-lane header: "BMOD" and the format version. */
export const MAGIC = 0x444f4d42;
export const FORMAT_VERSION = 1;
/** Words of the header. */
export const HEADER_WORDS = 3;
/** Byte offset of the number lane. */
export const NUM_LANE = 65536;
