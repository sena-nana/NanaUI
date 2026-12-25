// What an application imports from `@nanaui/script`.
import { invoke as run } from "./runtime.js";

/** Call a capability the Rust host registered; rejects with its error. */
export const invoke = (name, args = null) => run(name, args);
