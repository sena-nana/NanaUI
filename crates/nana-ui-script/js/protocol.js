// What JS and Rust agree on by number: `nana_ui_script_engine::protocol` has
// the same, and a test compares the two.

// The kinds of entry in the outbox, each with three parts.
export const COMMIT = 0;
export const CALL = 1;
export const TIMER = 2;
export const LOG = 3;
export const FETCH = 4;
export const CANCEL = 5;
export const COMMAND = 6;
export const TICK = 7;

/** A slot that picks what shows holds `1 + site` (0 for none) plus this times
 * the drops. */
export const BRANCHES = 4096;
