// `<KeepAlive>`: views that stay while others show.
import { unref } from "@vue/runtime-core";
import { afterApply } from "./outbox.js";
import { BRANCHES, args, hooks, kill, sleep } from "./scopes.js";

/** The name `include` and `exclude` know the component below `scope` by. */
function nameBelow(scope) {
  for (const child of scope.children) {
    const type = child.component?.type;
    const name = type ? (type.name ?? type.__name) : nameBelow(child);
    if (name) return name;
  }
  return null;
}

const matches = (pattern, name) => {
  if (Array.isArray(pattern)) return pattern.some((one) => matches(one, name));
  if (typeof pattern === "string") return pattern.split(",").includes(name);
  return pattern instanceof RegExp && new RegExp(pattern.source, pattern.flags.replace(/[gy]/g, "")).test(name);
};

/** Whether `<KeepAlive>` wants the view `child` of its slot. */
function wanted(scope, child) {
  const [include, exclude] = scope.block.c[child.slot](...args(scope)).map(unref);
  if (!include && !exclude) return true;
  const name = nameBelow(child);
  return !(include && !(name && matches(include, name))) && !(exclude && name && matches(exclude, name));
}

/**
 * As `chosen`, for a slot whose views stay when others show: each identity
 * has a number of its own. After it come the numbers Rust shall not keep.
 */
export function alive(scope, slot, identity, index) {
  const all = (scope.alive ??= new Map());
  if (!all.has(slot)) all.set(slot, { numbers: new Map(), next: 0, gone: [] });
  const views = all.get(slot);
  const shown = (scope.shown ??= new Map());
  const before = shown.get(slot);
  if (before && Object.is(before.identity, identity)) return [before.number, ...views.gone];
  const child = before?.number && [...scope.children].find((one) => one.number === before.number && one.slot === slot);
  if (child) {
    if (wanted(scope, child)) rest(child, true);
    else {
      views.numbers.delete(before.identity);
      views.gone.push(before.number);
      kill(child);
    }
  }
  let number = 0;
  if (index) {
    number = views.numbers.get(identity) ?? index + views.next++ * BRANCHES;
    views.numbers.set(identity, number);
    for (const one of scope.children) if (one.slot === slot && one.number === number) rest(one, false);
  }
  shown.set(slot, { identity, number });
  return [number, ...views.gone];
}

/** Put a view aside or take it back, and tell its components. */
function rest(scope, asleep) {
  if (scope.dead || scope.asleep === asleep) return;
  sleep(scope, asleep);
  const tell = (one) => {
    for (const child of one.children) if (!child.asleep) tell(child);
    const { component: inst } = one;
    if (inst?.isMounted) activate(inst, !asleep);
  };
  // What it is told of showing, it hears when it does.
  if (asleep) tell(scope);
  else afterApply(() => scope.dead || scope.asleep || tell(scope));
}

/** Tell `inst` that it shows (`onActivated`) or does not any more. */
export function activate(inst, active) {
  if (Boolean(inst.active) === active) return;
  inst.active = active;
  hooks(active ? inst.a : inst.da);
}

/** Rust let go of `scope`, which `<KeepAlive>` kept or did not want. */
export function forget(scope) {
  const views = scope.parent?.alive?.get(scope.slot);
  if (!views || scope.number === undefined) return;
  views.gone = views.gone.filter((number) => number !== scope.number);
  for (const [identity, number] of views.numbers) if (number === scope.number) views.numbers.delete(identity);
}

/** Whether a `<KeepAlive>` keeps what is in `scope`. */
export function isKept(scope) {
  for (let at = scope; at; at = at.parent) if (at.number !== undefined) return wanted(at.parent, at);
  return false;
}
