// Hot reload: what stays when templates or scripts change.
import { isReactive, isReadonly, isRef, toRaw } from "@vue/runtime-core";
import { gone, leave } from "./lifecycle.js";
import { scopes, stop } from "./scopes.js";

/** Instances whose templates changed, by path, until they are shown again. */
const kept = new Map();
/** What the engine before this one had. */
let saved = null;

export const resume = (state) => void (saved = state);

/** The instance of `type` that was shown at `path` before. */
export function reopened(type, path) {
  const pool = kept.get(path);
  const at = pool ? pool.findIndex((inst) => inst.type === type) : -1;
  return at >= 0 ? pool.splice(at, 1)[0] : null;
}

/** All that is there now is shown: what was not taken up again goes. */
export function reloaded() {
  for (const inst of [...kept.values()].flat()) {
    leave(inst);
    gone(inst);
  }
  kept.clear();
  saved = null;
}

/** New templates, same scripts: instances stay and their views reopen. */
export function detach() {
  for (const scope of [...scopes.values()].sort((a, b) => a.id - b.id)) {
    stop(scope);
    const inst = scope.component;
    if (!inst) continue;
    scope.leave?.forEach((undo) => undo());
    if (kept.has(inst.path)) kept.get(inst.path).push(inst);
    else kept.set(inst.path, [inst]);
  }
  scopes.clear();
}

const eachState = (inst, visit) => {
  const state = toRaw(inst.setupState);
  for (const name of Object.keys(state)) {
    const value = state[name];
    // `props` is readonly, and a computed follows from the rest.
    if (isReadonly(value)) continue;
    if (isRef(value) ? !value.effect && !("_dirty" in value) : isReactive(value)) {
      visit(name, value);
    }
  }
};

export function restore(inst) {
  const state = saved?.components[inst.path]?.shift();
  if (!state) return;
  eachState(inst, (name, value) => {
    if (!Object.hasOwn(state, name)) return;
    if (isRef(value)) value.value = state[name];
    else Object.assign(value, state[name]);
  });
}

/** `value` as JSON if that is all of it: a component in a `ref`, a `Date` or
 * a `Map` would come back as something else. */
const json = (value) => {
  try {
    return JSON.stringify(value, function (key, _text) {
      const own = this[key];
      const made = typeof own === "object" && own !== null && !Array.isArray(own) && Object.getPrototypeOf(own);
      if (typeof own === "function" || (made && made !== Object.prototype)) throw new TypeError("not data");
      return own;
    });
  } catch {
    return undefined;
  }
};

/** What the next engine starts from after a script change. */
export function snapshot(pinia) {
  const components = {};
  for (const { component: inst } of scopes.values()) {
    if (!inst) continue;
    const state = {};
    eachState(inst, (name, value) => {
      const text = json(isRef(value) ? value.value : value);
      if (text !== undefined) state[name] = JSON.parse(text);
    });
    (components[inst.path] ??= []).push(state);
  }
  return JSON.stringify({ components, pinia: pinia?.state.value });
}
