// Events that come from Rust, and template refs.
import { callWithAsyncErrorHandling, isReadonly, isRef, markRaw, toRaw } from "@vue/runtime-core";
import { command, plain } from "./outbox.js";
import { args } from "./scopes.js";

// ---- Events ----

// The bits of `held`, as `sender` in src/bind.rs sets them.
const HELD = ["ctrl", "shift", "alt", "meta"];
// The keys held at the event that runs now: a component's `emit` does not
// carry them.
let held = 0;

/** Run `call` for an event that came with `keys` held. */
export function withKeys(keys, call) {
  held = keys;
  try {
    call();
  } finally {
    held = 0;
  }
}

export const holds = (wanted) => {
  const exact = wanted.includes("exact");
  return HELD.every((key, bit) => ((held >> bit) & 1 ? !exact || wanted.includes(key) : !wanted.includes(key)));
};

/** Whether an event passes its modifiers. As in a browser, `.once` is over
 * with the first event even if the keys held were the wrong ones. */
function passes(scope, handler, wanted) {
  if (wanted.includes("once")) {
    if (scope.heard?.has(handler)) return false;
    (scope.heard ??= new Set()).add(handler);
  }
  return holds(wanted);
}

const CASTS = {
  trim: (value) => (typeof value === "string" ? value.trim() : value),
  number: (value) => (Number.isNaN(parseFloat(value)) ? value : parseFloat(value)),
};

/** What a field with `v-model.number` shows: `1.` while it is typed. */
export function typed(scope, slot, value) {
  const last = scope.typed?.get(slot);
  if (last && Object.is(last.value, value)) return last.text;
  scope.typed?.delete(slot);
  return value;
}

export function heard(scope, handler, payload) {
  const { block, inst } = scope;
  const own = block.h.length;
  if (handler >= own) {
    const [slot, name] = scope.listeners[handler - own];
    if (name.endsWith("Once") && !passes(scope, handler, ["once"])) return;
    const fn = scope.handlers?.get(slot)?.[name];
    if (fn) callWithAsyncErrorHandling(fn, inst, 5, [payload]);
    return;
  }
  const wanted = block.m?.[handler];
  if (Array.isArray(wanted)) {
    if (!passes(scope, handler, wanted)) return;
  } else if (wanted) {
    const value = wanted.casts.reduce((given, name) => CASTS[name](given), payload);
    (scope.typed ??= new Map()).set(wanted.slot, { text: payload, value });
    payload = value;
  }
  const fn = block.h[handler](...args(scope));
  if (typeof fn === "function") callWithAsyncErrorHandling(fn, inst, 5, [payload]);
}

// ---- Template refs ----

/** What a control's `ref` holds. Rust runs a command when what JS changed
 * before it has been applied. */
export function handle(id, at) {
  const run = (name) => (...sent) => command(id, at, [name, ...sent.map((v) => plain(v, 0))]);
  const names = ["focus", "blur", "select", "scrollIntoView", "scrollTo"];
  const commands = Object.fromEntries(names.map((name) => [name, run(name)]));
  // `node`: where Rust finds it, for `<Teleport>`.
  return markRaw({ ...commands, node: [id, at] });
}

/** Give `value` to a template ref, and take it back when the scope of the
 * component it is, or else its own, is over. */
export function setRef(scope, ref, value, shown = null) {
  const { inst } = scope;
  const undo = shown ? (shown.leave ??= []) : (scope.unref ??= []);
  const to = ref.n(...args(scope));
  if (typeof to === "function") {
    const tell = (given) => callWithAsyncErrorHandling(to, inst, 12, [given, inst.refs]);
    tell(value);
    undo.push(() => tell(null));
    return;
  }
  const state = toRaw(inst.setupState);
  const own = isRef(to) ? to : typeof to === "string" && Object.hasOwn(state, to) ? state[to] : null;
  const write = (given) => {
    if (typeof to === "string") inst.refs[to] = given;
    // `useTemplateRef` is written through `refs`.
    if (isRef(own) && !isReadonly(own)) own.value = given;
  };
  if (!ref.l) {
    write(value);
    const now = () => (isRef(own) ? own.value : inst.refs[to]);
    undo.push(() => toRaw(now()) === toRaw(value) && write(null));
    return;
  }
  // Through the ref, so that who reads the array hears of it.
  const all = () => (isRef(own) ? own.value : inst.refs[to]);
  if (!Array.isArray(all())) write([]);
  all().push(value);
  undo.push(() => {
    const now = all();
    const at = Array.isArray(now) ? now.indexOf(value) : -1;
    if (at >= 0) now.splice(at, 1);
  });
}

