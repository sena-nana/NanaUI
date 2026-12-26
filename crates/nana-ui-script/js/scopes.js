// Scopes: a scope is one open block of a template (see `Template` in
// compiler/template.mjs). Each expression of the block is an effect of its scope, and
// its value is a slot that Rust holds.
import { ReactiveEffect, queuePostFlushCb } from "@vue/runtime-core";
import { hooks, leave } from "./lifecycle.js";
import { afterApply, report } from "./outbox.js";

export const scopes = new Map();
let templates = {};
let nextScope = 1;

export const setTemplates = (next) => void (templates = next);
export const templateOf = (id) => templates[id];
export const eachTemplate = () => Object.entries(templates);

// ---- Bindings ----

const dirty = new Set();
let flushing = false;
function flush() {
  // A parent's block opened before its children's: lower ids first, so a
  // branch that is going away is dropped before its bindings run again.
  flushing = true;
  const updated = new Set();
  try {
    while (dirty.size) {
      const batch = [...dirty].sort((a, b) => a.scope.id - b.scope.id);
      dirty.clear();
      for (const job of batch) {
        const { scope } = job;
        if (scope.dead) continue;
        if (scope.asleep) {
          (scope.missed ??= new Set()).add(job);
          continue;
        }
        const { inst } = scope;
        // Nothing may leave this loop: Vue would never call `flush` again.
        try {
          // Asks the `computed` it reads, which may throw.
          if (!job.effect.dirty) continue;
          if ((inst.bu || inst.u) && inst.isMounted && !updated.has(inst)) {
            updated.add(inst);
            hooks(inst.bu);
          }
          job.update();
        } catch (error) {
          report(error, scope.host, 1);
        }
      }
    }
  } finally {
    flushing = false;
  }
  // Children first, as a browser's are patched.
  const told = [...updated].filter((inst) => inst.u).sort((a, b) => b.uid - a.uid);
  if (told.length) afterApply(() => told.forEach((inst) => inst.isUnmounted || hooks(inst.u)));
}

function queue(job) {
  dirty.add(job);
  if (!flushing) queuePostFlushCb(flush);
}

const NONE = Symbol();

/**
 * Run `read` now and, when what it read changes, again before `apply`. The
 * first run may throw, and the binding still follows what it read by then.
 */
export function bind(scope, read, apply) {
  if (scope.once) return read();
  const effect = new ReactiveEffect(read);
  let last = NONE;
  const job = {
    scope,
    effect,
    update() {
      const value = effect.run();
      if (Object.is(value, last) && (typeof value !== "object" || value === null)) return;
      last = value;
      apply(value);
    },
  };
  effect.scheduler = () => scope.dead || queue(job);
  scope.effects.push(effect);
  return (last = effect.run());
}

/** What `open` binds in `scope` ends with the block it opens there. */
export function owned(scope, open) {
  const from = scope.effects.length;
  let opened = null;
  try {
    opened = open();
  } finally {
    const bound = scope.effects.splice(from);
    if (opened) scopes.get(opened[0]).effects.push(...bound);
    else for (const effect of bound) effect.stop();
  }
  return opened;
}

/** Put a view aside or take it back. What its parent gives it waits. */
export function sleep(scope, asleep) {
  scope.asleep = asleep;
  if (asleep || !scope.missed) return;
  for (const job of scope.missed) queue(job);
  scope.missed = null;
}

export function args(scope, locals = scope.locals) {
  const { inst } = scope;
  return [inst.proxy, [], inst.props, inst.setupState, inst.data, inst.ctx, locals];
}

// ---- The tree ----

/**
 * A scope for a block. `inst` is the component whose template it is written
 * in; `host` the component it is shown in, which its components have as
 * parent. `once`: under `v-once`, where nothing is read again.
 */
export function newScope(inst, host, template, index, locals, parent, path, once = false) {
  const scope = {
    id: nextScope++,
    inst,
    host,
    template,
    index,
    block: templates[template].blocks[index],
    locals,
    path,
    once,
    parent,
    effects: [],
    children: new Set(),
    dead: false,
    // The component whose outermost block it is, and the one whose template
    // it shows, which Rust says is in the tree.
    component: null,
    shows: null,
    // Undo for the template refs in it, and for the one to its component.
    unref: null,
    leave: null,
    // Which row it is, or the slot it is what shows of.
    slot: undefined,
    key: undefined,
    row: null,
    // As a view of `<KeepAlive>`: its number, whether it waits, and what it
    // missed.
    number: undefined,
    asleep: false,
    missed: null,
    // By slot: what shows and its number, the rows of a list, the views of
    // `<KeepAlive>`, the listeners that came with an object, and text whose
    // `.number` or `.trim` is the model.
    shown: null,
    rows: null,
    alive: null,
    handlers: null,
    typed: null,
    // How often a branch or row was dropped: one that comes back before Rust
    // looked must not pass for the one that was there.
    drops: null,
    // The names of the listeners, whose place is their number.
    listeners: null,
    // Handlers of `.once` events that came.
    heard: null,
  };
  scopes.set(scope.id, scope);
  parent?.children.add(scope);
  return scope;
}

// ---- The end ----

/** Nothing in `scope` runs or is reachable any more. */
export function stop(scope) {
  if (scope.dead) return;
  scope.dead = true;
  for (const effect of scope.effects) effect.stop();
  scope.unref?.forEach((undo) => undo());
  for (const child of scope.children) stop(child);
}

/** `stop`, for good: its components are told, a parent before its children
 * and while its template refs still hold. */
export function kill(scope) {
  if (scope.dead) return;
  scope.leave?.forEach((undo) => undo());
  if (scope.component) leave(scope.component);
  scope.dead = true;
  for (const effect of scope.effects) effect.stop();
  scope.unref?.forEach((undo) => undo());
  for (const child of scope.children) kill(child);
}
