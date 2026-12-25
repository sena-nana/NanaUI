// Scopes: a scope is one open block of a template (see `Template` in
// compile.mjs). Each expression of the block is an effect of its scope, and
// its value is a slot that Rust holds.
import { ReactiveEffect, queuePostFlushCb, toRaw } from "@vue/runtime-core";
import { given, leave } from "./components.js";
import { handle, setRef, typed } from "./events.js";
import { alive } from "./keep-alive.js";
import { afterApply, commit, plain, report } from "./outbox.js";

// A slot that picks what shows holds `1 + site` (0 for none) plus this times
// the drops.
export const BRANCHES = 4096;

export const scopes = new Map();
let templates = {};
let nextScope = 1;

export const setTemplates = (next) => void (templates = next);
export const templateOf = (id) => templates[id];
export const eachTemplate = () => Object.entries(templates);

/** Call lifecycle hooks. Vue told whom it may of an error in one; where it
 * throws it again, the others run all the same. */
export const hooks = (list) =>
  list?.forEach((hook) => {
    try {
      hook();
    } catch (error) {
      console.error(error);
    }
  });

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

// ---- Slots of a block ----

/**
 * What a slot of a block does besides holding a value (`k` of a block):
 * `read` runs in the slot's effect and what it answers is compared, `take`
 * makes what Rust gets of it.
 */
const KINDS = {
  // Which branch of a `v-if`.
  branch: { read: (_scope, value) => value, take: (scope, slot, value) => choose(scope, slot, value, value) },
  // The same site for each `:key`.
  key: { read: (_scope, value) => value, take: (scope, slot, value) => choose(scope, slot, value, 1) },
  // The same site for each component of `:is`; none for none.
  is: { read: (_scope, value) => value, take: (scope, slot, value) => choose(scope, slot, value, value ? 1 : 0) },
  // What `<slot>` shows: the content given, or its own (`null`).
  outlet: {
    read: (scope, name) => contentOf(scope.inst, name),
    take: (scope, slot, content, [, named, own]) => {
      const shown = chosen(scope, slot, content, content || own ? 1 : 0);
      // Yes or no: it never changes, and Rust watches nothing.
      return named || contentVaries(scope.inst, scope.block.o[slot]) ? shown : shown > 0;
    },
  },
  list: { read: (_scope, value) => value, take: list },
  spread: {
    read: given,
    take: (scope, slot, value) => ((scope.handlers ??= new Map()).set(slot, value.on), value.out),
  },
  typed: { read: (_scope, value) => plain(value, 0), take: typed },
};
const VALUE = { read: (_scope, value) => plain(value, 0), take: (_scope, _slot, value) => value };

/** The `<slot>` that `content` only passes on, by name. */
const passedOn = ({ scope, block }) => templates[scope.template].blocks[block].f;

/** What `inst` is given for its slot `name`. Content that only passes on
 * a `<slot>` for which nothing is given has nothing to show. */
function contentOf(inst, name) {
  const content = inst.contents[name] ?? null;
  const on = content && passedOn(content);
  return on && !contentOf(content.scope.inst, on) ? null : content;
}

function contentVaries(inst, name) {
  if (inst.contentsVary) return true;
  const content = inst.contents[name];
  const on = content && passedOn(content);
  return Boolean(on) && contentVaries(content.scope.inst, on);
}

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

/** Read the slots of a new scope: what Rust builds the block with. */
export function openScope(scope) {
  const { block, inst } = scope;
  const values = block.e.map((read, slot) => {
    const extra = block.k?.[slot];
    // Most components are given nothing for their root.
    if (extra?.[0] === "spread" && !read && !mayBeGiven(inst)) return null;
    const kind = extra ? KINDS[extra[0]] : VALUE;
    try {
      const get = () => kind.read(scope, read?.(...args(scope)), slot, extra);
      const first = bind(scope, get, (value) => commit(scope.id, slot, kind.take(scope, slot, value, extra)));
      return kind.take(scope, slot, first, extra);
    } catch (error) {
      report(error, scope.host, 1);
      return null;
    }
  });
  block.r?.forEach((ref, at) => ref.c || setRef(scope, ref, handle(scope.id, at)));
  return [scope.id, scope.template, scope.index, values];
}

const mayBeGiven = (inst) => inst.varies || inst.shown || Object.keys(toRaw(inst.attrs)).length > 0;

const NOTHING = "nana:wait";
/** Templates that no component has. */
export const OWN = {
  // Nothing, and then what `open` of its local opens once `ready`.
  [NOTHING]: {
    blocks: [
      {
        e: [(_ctx, _cache, _props, _setup, _data, _options, locals) => (locals[0].ready() ? 1 : 0)],
        s: [{ i: 0, w: true }],
        k: { 0: ["branch"] },
        n: [{ t: "$if", v: 0, s: [0] }],
      },
    ],
  },
};

/** A scope that shows nothing until `ready()`, and then what `open` opens in it. */
export const waiting = (inst, host, parent, path, ready, open) =>
  newScope(inst, host, NOTHING, 0, [{ ready, open }], parent, path);

// ---- What shows ----

const drops = (scope, at) => scope.drops?.get(at) ?? 0;
const dropped = (scope, at) => (scope.drops ??= new Map()).set(at, drops(scope, at) + 1);

const rowId = (scope, slot, key) => {
  // Most lists have dropped nothing that is still in them.
  if (!scope.drops?.size) return key;
  const before = drops(scope, `${slot}:${key}`);
  return before ? `${key}\0${before}` : key;
};
/** The key a row was given, without the drops. */
export const rowKey = (id) => (typeof id === "string" ? id.split("\0")[0] : id);

/** The keys of a `v-for`; rows already open get their new item. */
function list(scope, slot, entries) {
  const rows = new Map();
  const keys = [];
  for (const [key, row] of entries) {
    const id = rowId(scope, slot, typeof key === "number" ? key : String(key));
    if (rows.has(id)) {
      if (process.env.NODE_ENV !== "production") {
        console.warn(`${scope.template}: two rows of a v-for have the key ${rowKey(id)}; only the first is shown`);
      }
      continue;
    }
    rows.set(id, row);
    keys.push(id);
  }
  (scope.rows ??= new Map()).set(slot, rows);
  for (const child of scope.children) {
    if (child.slot !== slot) continue;
    const row = rows.get(child.key);
    if (row) refill(child.row, row);
    else if (!child.dead) {
      dropped(scope, `${slot}:${rowKey(child.key)}`);
      kill(child);
    }
  }
  return keys;
}

/** Rust closed the row `child`: how often its key was dropped matters only
 * while the key is in the list. */
function forgetRow({ parent, slot, key }) {
  const at = `${slot}:${rowKey(key)}`;
  if (parent?.drops?.has(at) && !parent.rows.get(slot)?.has(rowId(parent, slot, rowKey(key)))) parent.drops.delete(at);
}

export function refill(ref, row) {
  if (row.some((part, at) => !Object.is(part, ref.value[at]))) ref.value = row;
}

const choose = (scope, slot, identity, index) =>
  (scope.block.c?.[slot] ? alive : chosen)(scope, slot, identity, index);

/**
 * The number of what `slot` shows now: `index`, 0 for nothing, and the
 * drops. What it showed as another `identity` stops, and Rust closes it.
 */
function chosen(scope, slot, identity, index) {
  const shown = (scope.shown ??= new Map());
  const before = shown.get(slot);
  if (before && !Object.is(before.identity, identity)) {
    for (const child of scope.children) {
      if (child.slot !== slot || child.dead) continue;
      kill(child);
      dropped(scope, slot);
    }
  }
  const number = index + drops(scope, slot) * BRANCHES;
  shown.set(slot, { identity, number });
  return number;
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

/** Rust closed `scope`. */
export function remove(scope) {
  if (scope.row) forgetRow(scope);
  scope.parent?.children.delete(scope);
  scopes.delete(scope.id);
}
