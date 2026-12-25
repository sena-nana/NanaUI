// The way out of the engine. JS never calls into Rust: what it wants done
// (new slot values, capability calls, timers, console lines) waits in
// `outbox`, which Rust takes after each call, once the microtasks have run.
import { handleError, isRef, normalizeStyle } from "@vue/runtime-core";

const COMMIT = 0;
const CALL = 1;
const TIMER = 2;
const LOG = 3;
export const FETCH = 4;
const CANCEL = 5;
const COMMAND = 6;
const TICK = 7;

let outbox = [];
export function take() {
  const taken = outbox;
  outbox = [];
  return taken;
}
/** A slot of an open block has another value. */
export const commit = (scope, slot, value) => void outbox.push(COMMIT, scope, slot, value);
/** Run a command on the control with a template ref. */
export const command = (scope, at, sent) => void outbox.push(COMMAND, scope, at, sent);

// ---- What the engine lacks of a browser's globals ----

const show = (value) => {
  if (typeof value === "string") return value;
  if (value instanceof Error) return `${value.name}: ${value.message}\n${value.stack ?? ""}`;
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
};
const log = (level) => (...args) => outbox.push(LOG, level, args.map(show).join(" "), null);
globalThis.console = {
  debug: log("debug"),
  log: log("info"),
  info: log("info"),
  warn: log("warn"),
  error: log("error"),
};

/** Tell Vue of an error of what `inst` shows. A development build of Vue
 * throws one that nobody takes; here it ends with a line, as in a release. */
export function report(error, inst, type) {
  try {
    handleError(error, inst, type, false);
  } catch (again) {
    console.error(again);
  }
}

// Of everything Rust answers later, so that one CANCEL drops any of it.
let nextAnswer = 1;

const timers = new Map();
const arm = (fn, ms, args, every) => {
  const id = nextAnswer++;
  const wait = Math.max(0, Number(ms) || 0);
  timers.set(id, { fn, args, wait, every });
  outbox.push(TIMER, id, wait, null);
  return id;
};
globalThis.setTimeout = (fn, ms, ...args) => arm(fn, ms, args, false);
globalThis.setInterval = (fn, ms, ...args) => arm(fn, ms, args, true);
globalThis.clearTimeout = globalThis.clearInterval = (id) => {
  if (timers.delete(id)) outbox.push(CANCEL, id, null, null);
};

const calls = new Map();
/**
 * A promise of Rust's answer. It rejects with `failure`, which the caller
 * makes so that its stack says who asked, or as `signal` does.
 */
export function ask(kind, first, second, failure, signal) {
  return new Promise((resolve, reject) => {
    const id = nextAnswer++;
    const abort = () => {
      calls.delete(id);
      outbox.push(CANCEL, id, null, null);
      reject(signal.reason);
    };
    signal?.addEventListener("abort", abort, { once: true });
    calls.set(id, { resolve, reject, failure, over: () => signal?.removeEventListener("abort", abort) });
    outbox.push(kind, id, first, second);
  });
}
export const invoke = (name, args) => ask(CALL, String(name), plain(args, 0), new Error(""));

/** Rust's answer to an `ask`. */
export function settle(id, ok, value) {
  const call = calls.get(id);
  if (!call) return;
  calls.delete(id);
  call.over();
  if (ok) return void call.resolve(value);
  call.failure.message = value;
  call.reject(call.failure);
}

/** A timer is due. */
export function due(id) {
  const timer = timers.get(id);
  if (!timer) return;
  if (timer.every) outbox.push(TIMER, id, timer.wait, null);
  else timers.delete(id);
  timer.fn(...timer.args);
}

// ---- Values that cross ----

/** `value` as data: what it reads is tracked by the running effect. */
export function plain(value, depth) {
  switch (typeof value) {
    case "string":
    case "number":
    case "boolean":
      return value;
    case "bigint":
      return Number(value);
    case "object":
      break;
    default:
      return null;
  }
  if (value === null || depth > 16) return null;
  if (isRef(value)) return plain(value.value, depth);
  if (Array.isArray(value)) return value.map((item) => plain(item, depth + 1));
  if (value instanceof Date) return value.toISOString();
  if (value instanceof Uint8Array) return value;
  const out = {};
  for (const key of Object.keys(value)) out[key] = plain(value[key], depth + 1);
  return out;
}

export const hyphenate = (name) => name.replace(/\B([A-Z])/g, "-$1").toLowerCase();
export const snake = (name) => name.replace(/[-:]/g, "_").replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
export const isOn = (name) => /^on[^a-z]/.test(name);

/** A `:style` as `{ "font-size": … }`, without what it leaves out. */
export function styleOf(value) {
  const style = normalizeStyle(value);
  const out = {};
  if (typeof style === "string") {
    // Between declarations, not in `url(data:…;…)`.
    for (const one of style.split(/;(?![^(]*\))/)) {
      const colon = one.indexOf(":");
      if (colon > 0) out[one.slice(0, colon).trim()] = one.slice(colon + 1).trim();
    }
    return out;
  }
  for (const [name, set] of Object.entries(style ?? {})) {
    if (set !== null && set !== undefined && set !== false && set !== "") out[hyphenate(name)] = set;
  }
  return out;
}

// ---- After Rust applied it ----

let waiting = [];
/** Call `fn` when Rust has applied everything said so far. */
export function afterApply(fn) {
  if (!waiting.length) outbox.push(TICK, null, null, null);
  waiting.push(fn);
}

/** Vue's `nextTick`: what changed is in the tree, so a ref's `focus()` works. */
export function nextTick(fn) {
  const applied = new Promise((resolve) => afterApply(resolve));
  return fn ? applied.then(this ? fn.bind(this) : fn) : applied;
}

export function ticked() {
  const now = waiting;
  waiting = [];
  for (const fn of now) fn();
}
